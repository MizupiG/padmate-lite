//! Optional launch at Windows sign-in through the current user's Run key.

use serde_json::{json, Value};
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SAM_FLAGS, REG_SZ, REG_VALUE_TYPE,
};

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "padmate-lite";
/// Sign-in launches use this flag so the app only adds its tray icon.
pub const TRAY_ARG: &str = "--tray";

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn open_run(access: REG_SAM_FLAGS) -> Result<HKEY, u32> {
    let mut key: HKEY = std::ptr::null_mut();
    let code = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            wide(RUN_KEY).as_ptr(),
            0,
            access,
            &mut key,
        )
    };
    if code == ERROR_SUCCESS {
        Ok(key)
    } else {
        Err(code)
    }
}

fn read_entry() -> Result<Option<String>, u32> {
    let key = open_run(KEY_QUERY_VALUE)?;
    let name = wide(RUN_VALUE);
    let mut kind: REG_VALUE_TYPE = 0;
    let mut size = 0u32;
    let mut code = unsafe {
        RegQueryValueExW(
            key,
            name.as_ptr(),
            std::ptr::null(),
            &mut kind,
            std::ptr::null_mut(),
            &mut size,
        )
    };
    if code == ERROR_FILE_NOT_FOUND {
        unsafe { RegCloseKey(key) };
        return Ok(None);
    }
    if code != ERROR_SUCCESS {
        unsafe { RegCloseKey(key) };
        return Err(code);
    }
    let mut data = vec![0u8; size as usize];
    code = unsafe {
        RegQueryValueExW(
            key,
            name.as_ptr(),
            std::ptr::null(),
            &mut kind,
            data.as_mut_ptr(),
            &mut size,
        )
    };
    unsafe { RegCloseKey(key) };
    if code != ERROR_SUCCESS {
        return Err(code);
    }
    data.truncate(size as usize);
    let mut units: Vec<u16> = data
        .chunks_exact(2)
        .map(|bytes| u16::from_le_bytes([bytes[0], bytes[1]]))
        .collect();
    while units.last() == Some(&0) {
        units.pop();
    }
    Ok(Some(String::from_utf16_lossy(&units)))
}

fn launch_command(exe: &str) -> String {
    format!("\"{exe}\" {TRAY_ARG}")
}

fn command_exe(command: &str) -> &str {
    let trimmed = command.trim();
    if let Some(rest) = trimmed.strip_prefix('"') {
        if let Some(end) = rest.find('"') {
            return &rest[..end];
        }
    }
    trimmed.split_whitespace().next().unwrap_or(trimmed)
}

fn same_path(left: &str, right: &str) -> bool {
    left.replace('/', "\\").to_lowercase() == right.replace('/', "\\").to_lowercase()
}

fn command_has_tray_arg(command: &str) -> bool {
    command
        .split_whitespace()
        .skip(1)
        .any(|arg| arg.eq_ignore_ascii_case(TRAY_ARG))
}

fn state_value(entry: Option<&str>, exe: Option<&str>) -> Value {
    let enabled = entry.is_some();
    let current = entry
        .zip(exe)
        .is_some_and(|(command, exe)| same_path(command_exe(command), exe));
    json!({
        "available": true,
        "enabled": enabled,
        "current": current,
        "mode": "inject",
    })
}

fn current_exe() -> Option<String> {
    std::env::current_exe()
        .ok()
        .map(|path| path.to_string_lossy().into_owned())
}

fn write_entry(exe: &str) -> Result<(), u32> {
    let key = open_run(KEY_SET_VALUE)?;
    let name = wide(RUN_VALUE);
    let command = wide(&launch_command(exe));
    let code = unsafe {
        RegSetValueExW(
            key,
            name.as_ptr(),
            0,
            REG_SZ,
            command.as_ptr() as *const u8,
            (command.len() * 2) as u32,
        )
    };
    unsafe { RegCloseKey(key) };
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(code)
    }
}

/// Whether this process was started by the sign-in entry.
pub fn launched_in_tray() -> bool {
    std::env::args_os()
        .skip(1)
        .any(|arg| arg.to_string_lossy().eq_ignore_ascii_case(TRAY_ARG))
}

/// Older versions wrote the executable path without the tray flag. Update
/// such an entry in place so the next sign-in stays in the tray as well.
/// Entries that point at a different executable are left untouched.
pub fn migrate_legacy_entry() {
    let Ok(Some(entry)) = read_entry() else {
        return;
    };
    let Some(exe) = current_exe() else {
        return;
    };
    if !same_path(command_exe(&entry), &exe) || command_has_tray_arg(&entry) {
        return;
    }
    let _ = write_entry(&exe);
}

/// Read the current user's sign-in entry without modifying the registry.
pub fn get() -> Result<Value, u32> {
    let entry = read_entry()?;
    Ok(state_value(entry.as_deref(), current_exe().as_deref()))
}

/// Create or remove our Run entry. Removal is idempotent.
pub fn set(enabled: bool) -> Result<Value, u32> {
    if enabled {
        let exe = current_exe().ok_or(ERROR_FILE_NOT_FOUND)?;
        write_entry(&exe)?;
    } else {
        let key = open_run(KEY_SET_VALUE)?;
        let name = wide(RUN_VALUE);
        let code = unsafe { RegDeleteValueW(key, name.as_ptr()) };
        unsafe { RegCloseKey(key) };
        if code != ERROR_SUCCESS && code != ERROR_FILE_NOT_FOUND {
            return Err(code);
        }
    }
    get()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_is_quoted_and_its_exe_is_extracted() {
        let command = launch_command(r"C:\Program Files\Pad Mate\padmate-lite.exe");
        assert_eq!(
            command,
            r#""C:\Program Files\Pad Mate\padmate-lite.exe" --tray"#
        );
        assert_eq!(
            command_exe(&command),
            r"C:\Program Files\Pad Mate\padmate-lite.exe"
        );
        assert!(command_has_tray_arg(&command));
        assert!(!command_has_tray_arg(
            r#""C:\Program Files\Pad Mate\padmate-lite.exe""#
        ));
    }

    #[test]
    fn paths_compare_without_case_or_slashes() {
        assert!(same_path(r"C:\Tools\PadMate\padmate-lite.exe", "c:/tools/padmate/PADMATE-LITE.EXE"));
        let state = state_value(Some(r#""C:\Tools\padmate-lite.exe""#), Some(r"C:\Tools\padmate-lite.exe"));
        assert_eq!(state["enabled"], true);
        assert_eq!(state["current"], true);
        let missing = state_value(None, Some(r"C:\Tools\padmate-lite.exe"));
        assert_eq!(missing["enabled"], false);
        assert_eq!(missing["current"], false);
        let legacy = state_value(
            Some(r#""C:\Tools\padmate-lite.exe""#),
            Some(r"C:\Tools\padmate-lite.exe"),
        );
        assert_eq!(legacy["enabled"], true);
        assert_eq!(legacy["current"], true);
    }
}
