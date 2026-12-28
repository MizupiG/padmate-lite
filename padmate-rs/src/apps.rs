//! Choosing the program a profile belongs to.
//!
//! The original Electron main process supplies this page from the Start Menu,
//! a native open dialog and PNG icons read from executables.  The lite build
//! has no Electron or Node: this module reads `.lnk` files itself and uses the
//! Win32 common dialog and GDI+ for the rest.  It never reads window titles.

use serde::Serialize;
use std::collections::HashSet;
use std::fs;
use std::mem::{size_of, zeroed};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::{BOOL, HWND};
use windows_sys::Win32::Globalization::{MultiByteToWideChar, CP_ACP};
use windows_sys::Win32::Graphics::GdiPlus::{
    GdipCreateBitmapFromHICON, GdipDisposeImage, GdipGetImageEncoders, GdipGetImageEncodersSize,
    GdipSaveImageToFile, GdiplusShutdown, GdiplusStartup, GdiplusStartupInput, GpBitmap, GpImage,
    ImageCodecInfo,
};
use windows_sys::Win32::System::Com::{
    CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED,
};
use windows_sys::Win32::UI::Controls::Dialogs::{
    CommDlgExtendedError, GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY,
    OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows_sys::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON};
use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, HICON};

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct InstalledApp {
    pub name: String,
    pub exe: String,
    pub path: String,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct BrowsedApp {
    pub exe: String,
    pub path: String,
}

const MAX_DEPTH: usize = 4;
const MAX_SHORTCUTS: usize = 2000;
const MAX_APPS: usize = 600;
const SCAN_TIMEOUT: Duration = Duration::from_millis(3000);

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn base_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

/// A local drive path to an `.exe`; nothing on a network or relative to the cwd.
pub fn local_exe(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 5
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
        && !path.contains('\0')
        && path.to_ascii_lowercase().ends_with(".exe")
}

fn path_parts(path: &str) -> Vec<String> {
    let mut s = path.replace('/', "\\");
    if let Some(rest) = s.strip_prefix("\\\\?\\") {
        s = rest.to_string();
    }
    let mut parts: Vec<String> = Vec::new();
    for part in s.to_ascii_lowercase().split('\\') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other.to_string()),
        }
    }
    parts
}

/// Whether `path` is a file below `dir`, resolved without touching disk.
fn is_below(path: &str, dir: &str) -> bool {
    let p = path_parts(path);
    let d = path_parts(dir);
    d.len() > 0 && p.len() > d.len() && p[..d.len()] == d[..]
}

fn windows_dirs() -> Vec<String> {
    let mut dirs = Vec::new();
    for name in ["SystemRoot", "WINDIR"] {
        if let Some(dir) = std::env::var_os(name) {
            let dir = dir.to_string_lossy().into_owned();
            if !dir.is_empty() && !dirs.iter().any(|d: &String| d.eq_ignore_ascii_case(&dir)) {
                dirs.push(dir);
            }
        }
    }
    dirs
}

fn split_words(name: &str) -> Vec<String> {
    let chars: Vec<char> = name.chars().collect();
    let mut words = Vec::new();
    let mut word = String::new();
    for (i, &c) in chars.iter().enumerate() {
        let prev = if i > 0 { Some(chars[i - 1]) } else { None };
        let next = chars.get(i + 1).copied();
        let camel = c.is_ascii_uppercase()
            && matches!(prev, Some(p) if p.is_ascii_lowercase())
            || c.is_ascii_uppercase()
                && matches!(prev, Some(p) if p.is_ascii_uppercase())
                && matches!(next, Some(n) if n.is_ascii_lowercase());
        if camel && !word.is_empty() {
            words.push(std::mem::take(&mut word));
        }
        if c.is_ascii_alphanumeric() {
            word.push(c.to_ascii_lowercase());
        } else if !word.is_empty() {
            words.push(std::mem::take(&mut word));
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}

/// The original app's rule for leaving setup, update and helper tools out of
/// the installed list.  A few suffixes (`unins000`, `AutoUpdate`) need the
/// special cases below because they are not separate words.
fn is_setup_tool(name: &str) -> bool {
    let base = if name.len() >= 4 && name.as_bytes()[name.len() - 4..].eq_ignore_ascii_case(b".exe") {
        &name[..name.len() - 4]
    } else {
        name
    };
    let lower = base.to_ascii_lowercase();
    if lower.starts_with("unins") {
        return true;
    }
    if lower.chars().all(|c| c.is_ascii_alphanumeric())
        && (lower.contains("update") || lower.contains("upgrade"))
    {
        return true;
    }
    if ["安装", "卸载", "更新", "升级", "修复", "恢复", "错误报告", "崩溃报告", "遥测", "テレメトリ"]
        .iter()
        .any(|term| base.contains(term))
    {
        return true;
    }
    for raw in split_words(base) {
        let word = raw.trim_end_matches(|c: char| c.is_ascii_digit());
        if matches!(
            word,
            "setup"
                | "install"
                | "installer"
                | "installers"
                | "installation"
                | "uninstall"
                | "uninstaller"
                | "update"
                | "updater"
                | "updates"
                | "upgrade"
                | "upgrader"
                | "patcher"
                | "repair"
                | "recovery"
                | "helper"
                | "telemetry"
                | "report"
                | "reporter"
                | "reporting"
        ) {
            return true;
        }
    }
    false
}

fn begin_with_lnk(data: &[u8]) -> bool {
    data.len() >= 0x4C
        && u32_at(data, 0) == Some(0x4C)
        && u32_at(data, 20).is_some()
}

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    data.get(at..at + 2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    data.get(at..at + 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// The shell writes older LinkInfo fields in the active ANSI code page (it is
/// GBK on a Chinese Windows), so UTF-8-lossy would mangle paths with Chinese
/// folder names.  Ask Windows to decode them instead.
fn ansi_string(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    unsafe {
        let len = MultiByteToWideChar(CP_ACP, 0, bytes.as_ptr(), bytes.len() as i32, null_mut(), 0);
        if len > 0 {
            let mut wide = vec![0u16; len as usize];
            let wrote = MultiByteToWideChar(
                CP_ACP,
                0,
                bytes.as_ptr(),
                bytes.len() as i32,
                wide.as_mut_ptr(),
                len,
            );
            if wrote > 0 {
                return String::from_utf16_lossy(&wide[..wrote as usize]);
            }
        }
    }
    String::from_utf8_lossy(bytes).into_owned()
}

fn c_string(slice: &[u8]) -> Option<String> {
    let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
    if end == 0 {
        return None;
    }
    Some(ansi_string(&slice[..end]))
}

fn utf16_string(slice: &[u8]) -> Option<String> {
    let mut units = Vec::new();
    let mut i = 0;
    while i + 1 < slice.len() {
        let u = u16::from_le_bytes([slice[i], slice[i + 1]]);
        if u == 0 {
            break;
        }
        units.push(u);
        i += 2;
    }
    if units.is_empty() {
        return None;
    }
    Some(String::from_utf16_lossy(&units))
}

fn link_info_target(data: &[u8], start: usize) -> Option<String> {
    let size = u32_at(data, start)? as usize;
    if size < 0x1C || start.checked_add(size)? > data.len() {
        return None;
    }
    let header = u32_at(data, start + 4)? as usize;
    let flags = u32_at(data, start + 8)?;
    if flags & 1 == 0 {
        return None;
    }
    let end = start + size;
    let read = |base_off: usize, unicode: bool| -> Option<String> {
        let off = u32_at(data, start + base_off)? as usize;
        if off == 0 || start + off >= end {
            return None;
        }
        if unicode {
            utf16_string(&data[start + off..end])
        } else {
            c_string(&data[start + off..end])
        }
    };
    let mut base_path = None;
    let mut suffix = None;
    if header >= 0x24 {
        base_path = read(28, true);
        suffix = read(32, true);
    }
    if base_path.is_none() {
        base_path = read(16, false);
    }
    if suffix.is_none() {
        suffix = read(24, false);
    }
    let base = base_path?;
    Some(format!("{base}{}", suffix.unwrap_or_default()))
}

/// Walk StringData and return the relative-path entry (if any) and where the
/// trailing ExtraData blocks begin.
fn shortcut_strings(data: &[u8], mut pos: usize, flags: u32) -> Option<(Option<String>, usize)> {
    let unicode = flags & 0x80 != 0;
    let mut relative = None;
    for (flag, is_relative) in [(0x04, false), (0x08, true), (0x10, false), (0x20, false), (0x40, false)] {
        if flags & flag == 0 {
            continue;
        }
        let count = u16_at(data, pos)? as usize;
        pos += 2;
        let bytes = if unicode { count.checked_mul(2)? } else { count };
        let end = pos.checked_add(bytes)?;
        if end > data.len() {
            return None;
        }
        if is_relative {
            relative = if unicode {
                Some(String::from_utf16_lossy(
                    &data[pos..end]
                        .chunks_exact(2)
                        .map(|b| u16::from_le_bytes([b[0], b[1]]))
                        .collect::<Vec<_>>(),
                ))
            } else {
                Some(ansi_string(&data[pos..end]))
            };
        }
        pos = end;
    }
    Some((relative, pos))
}

fn expand_env(value: &str) -> String {
    let mut out = String::new();
    let mut rest = value;
    while let Some(i) = rest.find('%') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        if let Some(j) = after.find('%') {
            let name = &after[..j];
            if !name.is_empty() {
                if let Some(v) = std::env::var_os(name) {
                    out.push_str(&v.to_string_lossy());
                    rest = &after[j + 1..];
                    continue;
                }
            }
            out.push('%');
            out.push_str(name);
            out.push('%');
            rest = &after[j + 1..];
        } else {
            out.push('%');
            out.push_str(after);
            rest = "";
        }
    }
    out.push_str(rest);
    out
}

/// ExtraData's EnvironmentVariableDataBlock (signature 0xA0000001), used by
/// shortcuts that store %ProgramFiles%-style targets.
fn environment_target(data: &[u8], mut pos: usize) -> Option<String> {
    while pos.checked_add(8)? <= data.len() {
        let size = u32_at(data, pos)? as usize;
        let signature = u32_at(data, pos + 4)?;
        if size < 8 || pos.checked_add(size)? > data.len() {
            break;
        }
        if signature == 0xA0000001 && size >= 8 + 260 + 520 {
            let body = pos + 8;
            let ansi = c_string(&data[body..body + 260]);
            let unicode = utf16_string(&data[body + 260..body + 780]);
            let raw = unicode.or(ansi)?;
            return Some(expand_env(&raw));
        }
        pos += size;
    }
    None
}

fn normalize_path(path: &str) -> String {
    let mut out = String::new();
    let mut rest = path.replace('/', "\\");
    if let Some(r) = rest.strip_prefix("\\\\?\\") {
        rest = r.to_string();
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in rest.split('\\') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    if let Some((first, rest)) = parts.split_first() {
        out.push_str(first);
        for p in rest {
            out.push('\\');
            out.push_str(p);
        }
    }
    out
}

fn target_of_shortcut(data: &[u8], link_dir: &Path) -> Option<String> {
    if !begin_with_lnk(data) {
        return None;
    }
    let flags = u32_at(data, 20)?;
    let mut pos = 0x4Cusize;
    if flags & 0x1 != 0 {
        let size = u16_at(data, pos)? as usize;
        pos = pos.checked_add(2)?.checked_add(size)?;
        if pos > data.len() {
            return None;
        }
    }
    let mut link_target = None;
    if flags & 0x2 != 0 {
        let size = u32_at(data, pos)? as usize;
        if size < 0x1C || pos.checked_add(size)? > data.len() {
            return None;
        }
        link_target = link_info_target(data, pos);
        pos += size;
    }
    let (relative, extra_start) = shortcut_strings(data, pos, flags)?;
    let mut candidates: Vec<String> = Vec::new();
    if let Some(t) = link_target {
        candidates.push(normalize_path(&t));
    }
    if let Some(rel) = relative {
        candidates.push(normalize_path(&link_dir.join(rel).to_string_lossy()));
    }
    if let Some(env) = environment_target(data, extra_start) {
        candidates.push(normalize_path(&env));
    }
    candidates.into_iter().find(|p| local_exe(p))
}

fn installed_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for name in ["APPDATA", "PROGRAMDATA"] {
        if let Some(base) = std::env::var_os(name) {
            let root = PathBuf::from(base)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs");
            if root.is_dir() {
                roots.push(root);
            }
        }
    }
    roots
}

struct Scan {
    found: Vec<InstalledApp>,
    seen: HashSet<String>,
    links: usize,
    windows: Vec<String>,
    started: Instant,
}

impl Scan {
    fn full(&self) -> bool {
        self.seen.len() >= MAX_APPS
            || self.links >= MAX_SHORTCUTS
            || self.started.elapsed() >= SCAN_TIMEOUT
    }

    fn walk(&mut self, dir: &Path, depth: usize) {
        if self.full() {
            return;
        }
        let Ok(read) = fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<_> = read.filter_map(Result::ok).collect();
        entries.sort_by(|a, b| {
            a.file_name()
                .to_string_lossy()
                .to_ascii_lowercase()
                .cmp(&b.file_name().to_string_lossy().to_ascii_lowercase())
        });
        for entry in entries {
            if self.full() {
                return;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                if depth < MAX_DEPTH {
                    self.walk(&entry.path(), depth + 1);
                }
                continue;
            }
            if !kind.is_file() {
                continue;
            }
            let file_name = entry.file_name().to_string_lossy().into_owned();
            if !file_name.to_ascii_lowercase().ends_with(".lnk") {
                continue;
            }
            let label = file_name[..file_name.len() - 4].to_string();
            if is_setup_tool(&label) {
                continue;
            }
            self.links += 1;
            let path = entry.path();
            let Some(data) = fs::read(&path).ok() else {
                continue;
            };
            let Some(parent) = path.parent() else {
                continue;
            };
            let Some(target) = target_of_shortcut(&data, parent) else {
                continue;
            };
            if self.windows.iter().any(|w| is_below(&target, w)) {
                continue;
            }
            if path_parts(&target)
                .windows(2)
                .any(|w| w[0] == "microsoft" && w[1] == "installer")
            {
                continue;
            }
            let exe = base_name(&target).to_string();
            if is_setup_tool(&exe) || !Path::new(&target).is_file() {
                continue;
            }
            let key = path_parts(&target).join("\\");
            if self.seen.insert(key) {
                self.found.push(InstalledApp {
                    name: label,
                    exe,
                    path: target,
                });
            }
        }
    }
}

/// Programs of both Start Menu Programs folders whose shortcuts lead to an
/// existing local `.exe`, named by the shortcut and once per executable.
pub fn list_installed() -> Vec<InstalledApp> {
    let mut scan = Scan {
        found: Vec::new(),
        seen: HashSet::new(),
        links: 0,
        windows: windows_dirs(),
        started: Instant::now(),
    };
    for root in installed_roots() {
        if scan.full() {
            break;
        }
        scan.walk(&root, 0);
    }
    scan.found.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.path.to_ascii_lowercase().cmp(&b.path.to_ascii_lowercase()))
    });
    scan.found.truncate(MAX_APPS);
    scan.found
}

/// Find an installed program by the bare executable name used in a rule.
pub fn resolve_installed(exe: &str, apps: &[InstalledApp]) -> String {
    let wanted = exe.trim();
    if wanted.is_empty() || wanted.contains(['\\', '/', ':']) {
        return String::new();
    }
    apps.iter()
        .find(|app| app.exe.eq_ignore_ascii_case(wanted))
        .map(|app| app.path.clone())
        .unwrap_or_default()
}

/// Show the native open dialog for an `.exe`.  `Ok(None)` means the user
/// cancelled; `Err(())` is a chosen path the page must refuse.
pub fn browse_exe(owner: HWND) -> Result<Option<BrowsedApp>, ()> {
    unsafe {
        let hr = CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32);
        let initialized = hr == 0 || hr == 1;
        let mut file = [0u16; 32768];
        let filter: Vec<u16> = "可执行文件 (*.exe)\0*.exe\0所有文件 (*.*)\0*.*\0\0"
            .encode_utf16()
            .collect();
        let title = wide("选择软件");
        let extension = wide("exe");
        let mut dialog: OPENFILENAMEW = zeroed();
        dialog.lStructSize = size_of::<OPENFILENAMEW>() as u32;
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
        let ok: BOOL = GetOpenFileNameW(&mut dialog);
        let answer = if ok == 0 {
            if CommDlgExtendedError() == 0 {
                Ok(None)
            } else {
                Err(())
            }
        } else {
            let len = file.iter().position(|&c| c == 0).unwrap_or(0);
            let path = String::from_utf16_lossy(&file[..len]);
            if local_exe(&path) && Path::new(&path).is_file() {
                Ok(Some(BrowsedApp {
                    exe: base_name(&path).to_string(),
                    path,
                }))
            } else {
                Err(())
            }
        };
        if initialized {
            CoUninitialize();
        }
        answer
    }
}

fn png_encoder() -> Option<GUID> {
    unsafe {
        let mut count = 0u32;
        let mut size = 0u32;
        if GdipGetImageEncodersSize(&mut count, &mut size) != 0 || size == 0 {
            return None;
        }
        let mut buffer = vec![0u8; size as usize];
        if GdipGetImageEncoders(count, size, buffer.as_mut_ptr() as *mut ImageCodecInfo) != 0 {
            return None;
        }
        let encoders = std::slice::from_raw_parts(
            buffer.as_ptr() as *const ImageCodecInfo,
            count as usize,
        );
        for encoder in encoders {
            if !encoder.MimeType.is_null() {
                let mime: Vec<u16> = "image/png".encode_utf16().collect();
                let mut equal = true;
                for (i, want) in mime.iter().enumerate() {
                    if *encoder.MimeType.add(i) != *want {
                        equal = false;
                        break;
                    }
                }
                if equal && *encoder.MimeType.add(mime.len()) == 0 {
                    return Some(encoder.Clsid);
                }
            }
        }
        None
    }
}

fn base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let a = chunk[0];
        let b = chunk.get(1).copied().unwrap_or(0);
        let c = chunk.get(2).copied().unwrap_or(0);
        out.push(TABLE[(a >> 2) as usize] as char);
        out.push(TABLE[(((a & 3) << 4) | (b >> 4)) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(((b & 15) << 2) | (c >> 6)) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(c & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

static ICON_SEQ: AtomicU64 = AtomicU64::new(0);

/// A PNG data URL of the executable's large icon; "" when it has none.
pub fn app_icon(path: &str) -> String {
    if !local_exe(path) || !Path::new(path).is_file() {
        return String::new();
    }
    unsafe {
        let wide_path = wide(path);
        let mut info: SHFILEINFOW = zeroed();
        let ok = SHGetFileInfoW(
            wide_path.as_ptr(),
            0,
            &mut info,
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        );
        if ok == 0 || info.hIcon.is_null() {
            return String::new();
        }
        let hicon: HICON = info.hIcon;
        let mut input: GdiplusStartupInput = zeroed();
        input.GdiplusVersion = 1;
        let mut token = 0usize;
        if GdiplusStartup(&mut token, &input, null_mut()) != 0 {
            DestroyIcon(hicon);
            return String::new();
        }
        let mut bitmap: *mut GpBitmap = null_mut();
        let created = GdipCreateBitmapFromHICON(hicon, &mut bitmap) == 0 && !bitmap.is_null();
        let mut answer = String::new();
        if created {
            if let Some(clsid) = png_encoder() {
                let temp = std::env::temp_dir().join(format!(
                    "padmate-lite-icon-{}-{}.png",
                    std::process::id(),
                    ICON_SEQ.fetch_add(1, Ordering::Relaxed)
                ));
                let temp_wide = wide(&temp.to_string_lossy());
                if GdipSaveImageToFile(
                    bitmap as *mut GpImage,
                    temp_wide.as_ptr(),
                    &clsid,
                    null(),
                ) == 0
                {
                    if let Ok(bytes) = fs::read(&temp) {
                        if !bytes.is_empty() {
                            answer = format!("data:image/png;base64,{}", base64(&bytes));
                        }
                    }
                }
                let _ = fs::remove_file(&temp);
            }
            GdipDisposeImage(bitmap as *mut GpImage);
        }
        GdiplusShutdown(token);
        DestroyIcon(hicon);
        answer
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16_bytes(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(|u| u.to_le_bytes()).collect()
    }

    #[test]
    fn local_exe_paths() {
        assert!(local_exe(r"C:\Apps\Game.exe"));
        assert!(local_exe("D:/Tools/A.exe"));
        assert!(!local_exe(r"\Apps\game.exe"));
        assert!(!local_exe(r"\\server\share\game.exe"));
        assert!(!local_exe(r"C:\Apps\game.txt"));
    }

    #[test]
    fn below_windows_directory_is_case_insensitive() {
        assert!(is_below(r"C:\Windows\SystemApps\x.exe", r"c:\windows"));
        assert!(is_below(
            r"C:\Apps\..\Windows\x.exe",
            r"C:\Windows"
        ));
        assert!(!is_below(r"C:\WindowsApps\x.exe", r"C:\Windows"));
        assert!(!is_below(r"C:\Apps\x.exe", r"C:\Windows"));
    }

    #[test]
    fn setup_tools_are_left_out() {
        assert!(is_setup_tool("unins000"));
        assert!(is_setup_tool("EAUpdater"));
        assert!(is_setup_tool("AutoUpdate"));
        assert!(is_setup_tool("软件安装向导"));
        assert!(!is_setup_tool("Telegram"));
        assert!(!is_setup_tool("Unison"));
        assert!(!is_setup_tool("Instagram"));
    }

    #[test]
    fn parses_a_local_link_info_target() {
        let target = r"C:\Tools\Demo.exe";
        let mut data = vec![0u8; 0x4C];
        data[0] = 0x4C;
        data[20] = 0x02; // HasLinkInfo
        let mut base = target.as_bytes().to_vec();
        base.push(0);
        let mut info = vec![0u8; 0x24];
        info[0..4].copy_from_slice(&(0x24u32 + base.len() as u32).to_le_bytes());
        info[4..8].copy_from_slice(&0x24u32.to_le_bytes());
        info[8..12].copy_from_slice(&1u32.to_le_bytes());
        info[16..20].copy_from_slice(&0x24u32.to_le_bytes());
        data.extend_from_slice(&info);
        data.extend_from_slice(&base);
        let mut pos = 0x4C;
        let size = u32_at(&data, pos).unwrap() as usize;
        assert_eq!(
            link_info_target(&data, pos).as_deref(),
            Some(target)
        );
        pos += size;
        assert!(shortcut_strings(&data, pos, 0x02).is_some());
        assert_eq!(
            target_of_shortcut(&data, Path::new(r"C:\temp")),
            Some(target.to_string())
        );
    }

    #[test]
    fn parses_relative_string_data() {
        let mut data = vec![0u8; 0x4C];
        data[0] = 0x4C;
        data[20] = 0x88; // HasRelativePath | IsUnicode
        let rel = utf16_bytes(r"..\Tools\Demo.exe");
        data.extend_from_slice(&((rel.len() / 2) as u16).to_le_bytes());
        data.extend_from_slice(&rel);
        assert_eq!(
            target_of_shortcut(&data, Path::new(r"C:\Apps\Shortcuts")),
            Some(r"C:\Apps\Tools\Demo.exe".to_string())
        );
    }

    #[test]
    fn base64_standard_vectors() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
    }

}
