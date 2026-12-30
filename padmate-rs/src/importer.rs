//! Import a profile exported by the original padmate as this app's fixed
//! `default` profile.
//!
//! The original app exports a `.padmate` file: a zip with `manifest.json` at
//! the root and the profile folder below `profile/`. We only need
//! `profile/profile.json`; Windows' built-in bsdtar can print that single
//! entry without extracting anything to disk. A plain `profile.json` is
//! accepted too so people can copy a profile out of an existing data folder.

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
use windows_sys::Win32::Foundation::HWND;
#[cfg(windows)]
use windows_sys::Win32::System::Com::{
    CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED,
};
#[cfg(windows)]
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
#[cfg(windows)]
use windows_sys::Win32::UI::Controls::Dialogs::{
    CommDlgExtendedError, GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY,
    OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};

/// Same ceiling as the original app's `.padmate` files (4 MiB).
const MAX_IMPORT_BYTES: u64 = 4 << 20;
const MAX_PROFILE_BYTES: usize = 4 << 20;
const MAX_MANIFEST_BYTES: usize = 64 << 10;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Show the native file picker. `Ok(None)` means the user cancelled.
#[cfg(windows)]
pub fn pick_import_file(owner: HWND) -> Result<Option<PathBuf>, String> {
    unsafe {
        let hr = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
        let initialized = hr == 0 || hr == 1;
        let mut file = [0u16; 32768];
        let filter: Vec<u16> =
            "padmate 配置 (*.padmate;*.json)\0*.padmate;*.json\0所有文件 (*.*)\0*.*\0\0"
                .encode_utf16()
                .collect();
        let title = wide("导入原版 padmate 配置");
        let extension = wide("padmate");
        let mut dialog: OPENFILENAMEW = std::mem::zeroed();
        dialog.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        dialog.hwndOwner = owner;
        dialog.lpstrFilter = filter.as_ptr();
        dialog.nFilterIndex = 1;
        dialog.lpstrFile = file.as_mut_ptr();
        dialog.nMaxFile = file.len() as u32;
        dialog.lpstrTitle = title.as_ptr();
        dialog.lpstrDefExt = extension.as_ptr();
        dialog.Flags = OFN_EXPLORER
            | OFN_FILEMUSTEXIST
            | OFN_PATHMUSTEXIST
            | OFN_NOCHANGEDIR
            | OFN_HIDEREADONLY;
        let ok = GetOpenFileNameW(&mut dialog);
        let answer = if ok == 0 {
            if CommDlgExtendedError() == 0 {
                Ok(None)
            } else {
                Err("无法打开文件选择框".to_string())
            }
        } else {
            let len = file.iter().position(|&c| c == 0).unwrap_or(0);
            let path = PathBuf::from(String::from_utf16_lossy(&file[..len]));
            if path.is_file() {
                Ok(Some(path))
            } else {
                Err("找不到选择的文件".to_string())
            }
        };
        if initialized {
            CoUninitialize();
        }
        answer
    }
}

/// Read one entry from a zip archive using the bsdtar shipped with Windows.
/// `-O` writes the entry to stdout, so no files are extracted.
#[cfg(windows)]
fn tar_entry(archive: &Path, entry: &str, limit: usize) -> Result<Vec<u8>, String> {
    let tar = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()))
        .join("System32")
        .join("tar.exe");
    if !tar.is_file() {
        return Err("系统里找不到 tar.exe，无法读取 .padmate 文件；可以改选 profile.json".to_string());
    }
    let output = Command::new(&tar)
        .arg("-xOf")
        .arg(archive)
        .arg(entry)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|_| "无法启动系统 tar.exe 来读取 .padmate 文件".to_string())?;
    if !output.status.success() {
        return Err(format!("这个 .padmate 文件里找不到 {entry}"));
    }
    if output.stdout.len() > limit {
        return Err("文件里的配置内容过大，无法导入".to_string());
    }
    Ok(output.stdout)
}

fn validate_profile(value: Value) -> Result<Value, String> {
    let Some(object) = value.as_object() else {
        return Err("这个文件不是 padmate 配置（不是 JSON 对象）".to_string());
    };
    if !object.get("layers").is_some_and(Value::is_object) {
        return Err("这个文件不是 padmate 配置（缺少 layers）".to_string());
    }
    Ok(value)
}

fn parse_profile(bytes: &[u8]) -> Result<Value, String> {
    let value: Value =
        serde_json::from_slice(bytes).map_err(|e| format!("配置不是有效的 JSON：{e}"))?;
    validate_profile(value)
}

/// Read a `.padmate` export (zip) or a plain `profile.json` and validate the
/// profile enough that it is safe to put into the default profile slot.
#[cfg(windows)]
pub fn read_profile_file(path: &Path) -> Result<Value, String> {
    let metadata = fs::metadata(path).map_err(|_| "无法读取选择的文件".to_string())?;
    if !metadata.is_file() {
        return Err("请选择文件，而不是文件夹".to_string());
    }
    if metadata.len() > MAX_IMPORT_BYTES {
        return Err("文件超过 4 MiB，无法导入".to_string());
    }
    let bytes = fs::read(path).map_err(|_| "无法读取选择的文件".to_string())?;
    let is_zip = bytes.starts_with(b"PK\x03\x04")
        || bytes.starts_with(b"PK\x05\x06")
        || bytes.starts_with(b"PK\x07\x08");
    if is_zip {
        let manifest = tar_entry(path, "manifest.json", MAX_MANIFEST_BYTES)?;
        let manifest: Value = serde_json::from_slice(&manifest)
            .map_err(|_| "这个 .padmate 的清单不是有效的 JSON".to_string())?;
        if manifest.get("type").and_then(Value::as_str) != Some("padmate-profile") {
            return Err("这不是 padmate 导出的配置（清单类型不符）".to_string());
        }
        let format = manifest.get("format").and_then(Value::as_u64).unwrap_or(0);
        if format > 1 {
            return Err("这个 .padmate 由更新版本的 padmate 导出，当前版本还读不了".to_string());
        }
        let profile = tar_entry(path, "profile/profile.json", MAX_PROFILE_BYTES)?;
        parse_profile(&profile)
    } else {
        if bytes.len() > MAX_PROFILE_BYTES {
            return Err("配置文件过大，无法导入".to_string());
        }
        parse_profile(&bytes)
    }
}

/// Replace `profiles/default/profile.json` with the imported profile.
/// Returns the exact text written to disk.
pub fn write_default_profile(data: &Path, profile: &Value) -> Result<String, String> {
    let dir = data.join("profiles").join("default");
    fs::create_dir_all(&dir).map_err(|_| "无法创建默认配置目录".to_string())?;
    let mut text = serde_json::to_string_pretty(profile)
        .map_err(|_| "无法把配置转换成 JSON".to_string())?;
    text.push('\n');
    fs::write(dir.join("profile.json"), text.as_bytes())
        .map_err(|_| "写入默认配置失败".to_string())?;
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "padmate-lite-importer-{}-{}-{}",
            tag,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn imports_a_plain_profile_json() {
        let dir = temp_dir("json");
        let file = dir.join("profile.json");
        fs::write(
            &file,
            r#"{"schemaVersion":1,"name":"原版配置","layers":{"base":{"south":{"press":{"type":"keys","keys":"Space"}}}}}"#,
        )
        .unwrap();
        let value = read_profile_file(&file).unwrap();
        assert_eq!(value["name"], "原版配置");
        assert_eq!(value["layers"]["base"]["south"]["press"]["keys"], "Space");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rejects_json_without_layers() {
        let dir = temp_dir("bad");
        let file = dir.join("profile.json");
        fs::write(&file, r#"{"hello":"world"}"#).unwrap();
        let err = read_profile_file(&file).unwrap_err();
        assert!(err.contains("layers"), "{err}");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn writes_the_default_profile() {
        let dir = temp_dir("write");
        let old = dir.join("profiles/default/profile.json");
        fs::create_dir_all(old.parent().unwrap()).unwrap();
        fs::write(&old, r#"{"layers":{"base":{}}}"#).unwrap();
        let value = serde_json::json!({
            "schemaVersion": 1,
            "name": "导入的",
            "layers": {"base": {"south": {"press": {"type": "keys", "keys": "Space"}}}}
        });
        let text = write_default_profile(&dir, &value).unwrap();
        assert_eq!(fs::read_to_string(&old).unwrap(), text);
        let saved: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(saved["name"], "导入的");
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn imports_a_padmate_archive() {
        let dir = temp_dir("archive");
        let src = dir.join("src");
        fs::create_dir_all(src.join("profile")).unwrap();
        fs::write(
            src.join("manifest.json"),
            r#"{"type":"padmate-profile","format":1,"name":"原版配置","padmate":"1.2.0"}"#,
        )
        .unwrap();
        fs::write(
            src.join("profile/profile.json"),
            r#"{"schemaVersion":1,"name":"原版配置","layers":{"base":{}}}"#,
        )
        .unwrap();
        let archive = dir.join("original.padmate");
        let zip = dir.join("original.zip");
        let tar = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()))
            .join("System32")
            .join("tar.exe");
        let status = Command::new(&tar)
            .current_dir(&src)
            .args(["-a", "-cf"])
            .arg(&zip)
            .args(["manifest.json", "profile/profile.json"])
            .status()
            .unwrap();
        assert!(status.success(), "tar could not create the test archive");
        // bsdtar only selects zip for a known extension; the original export
        // uses .padmate, which is a zip archive too.
        fs::rename(&zip, &archive).unwrap();
        let value = read_profile_file(&archive).unwrap();
        assert_eq!(value["name"], "原版配置");
        assert_eq!(value["layers"]["base"], serde_json::json!({}));
        fs::remove_dir_all(dir).unwrap();
    }
}
