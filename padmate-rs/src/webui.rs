//! Original padmate renderer inside a tiny WebView2 host.
//!
//! The original Electron renderer bundle (HTML/JS/CSS from app/out/renderer)
//! is served through a private `padmate://localhost/` protocol. Its preload
//! API (`window.padmate`) is supplied by `web_shim.js`; the handful of calls
//! that touch the daemon become JSON RPC handled by `Bridge`, which edits
//! the same profile/config files the native UI edits.
//!
//! To keep background memory low the webview is destroyed when the window
//! is closed to the tray (`WM_CLOSE`) and rebuilt when the tray icon opens
//! the window again, exactly like the browser's own background throttling
//! would eventually do but immediately.

use crate::apps;
use crate::importer;
use crate::profile;
use crate::radial::RadialHud;
use crate::runtime::{self, Runtime};
use crate::startup;
use crate::update;
use serde_json::{json, Value};
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::fs;
use std::num::NonZeroIsize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Instant, UNIX_EPOCH};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::{GetSysColorBrush, UpdateWindow, COLOR_BTNFACE};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::ProcessStatus::EmptyWorkingSet;
use windows_sys::Win32::System::Threading::{CreateMutexW, GetCurrentProcess};
use windows_sys::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, ShellExecuteW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE,
    NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use wry::raw_window_handle::{
    HandleError, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle,
};
use wry::{WebContext, WebView, WebViewBuilder};

const HOST_CLASS: &str = "PadmateLiteWebHost";
const SHIM_JS: &str = include_str!("../web_shim.js");

const TRAY_MSG: u32 = WM_APP + 1;
const SHOW_MSG: u32 = WM_APP + 2;
const QUIT_MSG: u32 = WM_APP + 3;
const TICK_TIMER: usize = 1;

const IDM_SHOW: u32 = 9101;
const IDM_PAUSE: u32 = 9102;
const IDM_RELOAD: u32 = 9103;
const IDM_EXIT: u32 = 9104;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

// ---------------------------------------------------------------------------
// small helpers shared by the bridge
// ---------------------------------------------------------------------------

fn rev_of(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
        h ^= h >> 32;
    }
    format!("{:016x}", h)
}

/// `UpdateState` in app/src/shared/update.ts. The lite updater is prompt-only:
/// the available dialog opens the GitHub release page, never downloads.
fn update_state(phase: &str, dialog: &str, version: &str, error_code: &str) -> Value {
    json!({
        "supported": true,
        "autoCheck": true,
        "phase": phase,
        "version": version,
        "percent": 0,
        "dialog": dialog,
        "errorCode": error_code,
    })
}

fn file_rev(path: &Path) -> String {
    match fs::read(path) {
        Ok(bytes) => rev_of(&bytes),
        Err(_) => String::new(),
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

struct RpcError {
    code: i32,
    message: String,
    data: Option<Value>,
}

impl RpcError {
    fn new(code: i32, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }
    fn data(mut self, data: Value) -> Self {
        self.data = Some(data);
        self
    }
    fn to_json(&self) -> Value {
        let mut obj = serde_json::Map::new();
        obj.insert("code".into(), json!(self.code));
        obj.insert("message".into(), json!(self.message));
        if let Some(d) = &self.data {
            obj.insert("data".into(), d.clone());
        }
        Value::Object(obj)
    }
}

fn arg_str(args: &[Value], i: usize, what: &str) -> Result<String, RpcError> {
    match args.get(i) {
        Some(Value::String(s)) => Ok(s.clone()),
        _ => Err(RpcError::new(
            -32602,
            format!("参数 {what} 必须是字符串"),
        )),
    }
}

fn valid_profile_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn mime_of(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("html") => "text/html; charset=utf-8",
        Some("js") | Some("mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("ico") => "image/x-icon",
        Some("woff") => "font/woff",
        Some("woff2") => "font/woff2",
        Some("ttf") => "font/ttf",
        _ => "application/octet-stream",
    }
}

fn percent_decode(input: &str) -> Vec<u8> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (hi, lo) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

fn http_response(status: u16, mime: &str, body: Vec<u8>) -> wry::http::Response<Cow<'static, [u8]>> {
    wry::http::Response::builder()
        .status(status)
        .header(wry::http::header::CONTENT_TYPE, mime)
        .header(wry::http::header::CACHE_CONTROL, "no-store")
        .body(Cow::Owned(body))
        .unwrap_or_else(|_| {
            wry::http::Response::builder()
                .status(500)
                .body(Cow::Borrowed(&b""[..]))
                .unwrap()
        })
}

fn serve_ui(ui: &Path, request: &wry::http::Request<Vec<u8>>) -> wry::http::Response<Cow<'static, [u8]>> {
    let raw_path = request.uri().path();
    let decoded = String::from_utf8_lossy(&percent_decode(raw_path)).into_owned();
    let mut rel = decoded.trim_start_matches('/').to_string();
    if rel.is_empty() {
        rel = "index.html".to_string();
    }
    if rel.split('/').any(|s| s == ".." || s == "") || rel.contains('\\') || rel.contains(':') {
        return http_response(400, "text/plain; charset=utf-8", b"bad path".to_vec());
    }
    let path = ui.join(&rel);
    match fs::read(&path) {
        Ok(bytes) => http_response(200, mime_of(&path), bytes),
        Err(_) => http_response(
            404,
            "text/plain; charset=utf-8",
            format!("not found: {rel}").into_bytes(),
        ),
    }
}

// ---------------------------------------------------------------------------
// JSON RPC bridge
// ---------------------------------------------------------------------------

struct Bridge {
    rt: Arc<Runtime>,
    data: PathBuf,
    outbox: Mutex<Vec<String>>,
    hwnd: AtomicIsize,
    /// PNG data URLs already read from an executable, by path.
    icons: Mutex<HashMap<String, String>>,
    /// The Start Menu scan, shared by list calls and path lookups.
    installed: Mutex<Option<(Instant, Vec<apps::InstalledApp>)>>,
    /// Last update state pushed to the window (UpdateState in the renderer).
    update: Mutex<Value>,
    update_checking: AtomicBool,
    update_auto_started: AtomicBool,
    update_manual: AtomicBool,
}

impl Bridge {
    fn new(rt: Arc<Runtime>, data: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            rt,
            data,
            outbox: Mutex::new(Vec::new()),
            hwnd: AtomicIsize::new(0),
            icons: Mutex::new(HashMap::new()),
            installed: Mutex::new(None),
            update: Mutex::new(update_state("idle", "none", "", "")),
            update_checking: AtomicBool::new(false),
            update_auto_started: AtomicBool::new(false),
            update_manual: AtomicBool::new(false),
        })
    }

    fn push_raw(&self, s: String) {
        if let Ok(mut q) = self.outbox.lock() {
            q.push(s);
        }
    }

    fn push_event(&self, topic: &str, data: Value) {
        let msg = json!({"event": "event", "topic": topic, "data": data});
        self.push_raw(msg.to_string());
    }

    fn take_outbox(&self) -> Vec<String> {
        self.outbox
            .lock()
            .map(|mut q| std::mem::take(&mut *q))
            .unwrap_or_default()
    }

    fn clear_outbox(&self) {
        if let Ok(mut q) = self.outbox.lock() {
            q.clear();
        }
    }

    fn current_update(&self) -> Value {
        self.update
            .lock()
            .map(|state| state.clone())
            .unwrap_or_else(|_| update_state("idle", "none", "", ""))
    }

    fn set_update(&self, state: Value) {
        if let Ok(mut current) = self.update.lock() {
            *current = state.clone();
        }
        self.push_event("update", state);
    }

    /// Ask GitHub for the latest release on a worker thread, so neither the
    /// UI message loop nor the mapping thread waits for the network. Only one
    /// check runs at a time; a manual click that arrives during the automatic
    /// start still gets its result dialog.
    fn begin_update_check(self: &Arc<Self>, manual: bool) {
        if manual {
            self.update_manual.store(true, Ordering::SeqCst);
        }
        if self.update_checking.swap(true, Ordering::SeqCst) {
            return;
        }
        let mut checking = self.current_update();
        checking["phase"] = json!("checking");
        checking["dialog"] = json!("none");
        self.set_update(checking);
        let bridge = Arc::clone(self);
        std::thread::spawn(move || {
            let manual = bridge.update_manual.swap(false, Ordering::SeqCst);
            let next = match update::check_latest() {
                Ok(result) if result.available => {
                    update_state("available", "available", &result.latest, "")
                }
                Ok(_) if manual => update_state("idle", "upToDate", "", ""),
                Ok(_) => update_state("idle", "none", "", ""),
                Err(_) if manual => {
                    update_state("idle", "checkFailed", "", "ERR_UPDATE_CHECK")
                }
                Err(_) => update_state("idle", "none", "", ""),
            };
            bridge.update_checking.store(false, Ordering::SeqCst);
            bridge.set_update(next);
        });
    }

    fn open_release_page(&self) {
        let operation = wide("open");
        let url = wide(update::RELEASES_PAGE);
        unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                operation.as_ptr(),
                url.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            );
        }
    }

    fn handle(self: &Arc<Self>, body: &str) {
        let Ok(v) = serde_json::from_str::<Value>(body) else {
            return;
        };
        let id = v.get("id").cloned().unwrap_or(Value::Null);
        let method = v.get("method").and_then(|m| m.as_str()).unwrap_or("");
        let empty: Vec<Value> = Vec::new();
        let args: &Vec<Value> = v.get("args").and_then(|a| a.as_array()).unwrap_or(&empty);
        let msg = match self.dispatch(method, args) {
            Ok(result) => json!({"id": id, "ok": true, "result": result}),
            Err(e) => json!({"id": id, "ok": false, "error": e.to_json()}),
        };
        self.push_raw(msg.to_string());
    }

    fn dispatch(self: &Arc<Self>, method: &str, args: &[Value]) -> Result<Value, RpcError> {
        match method {
            "getConnection" => Ok(self.connection()),
            "getStatus" => Ok(self.status()),
            "pause" => {
                self.rt.paused.store(true, Ordering::SeqCst);
                self.rt.request_release_all();
                Ok(json!({"paused": true, "capturing": false}))
            }
            "resume" => {
                self.rt.paused.store(false, Ordering::SeqCst);
                Ok(json!({"paused": false, "capturing": false}))
            }
            "releaseAll" => {
                self.rt.request_release_all();
                Ok(json!({"paused": self.rt.paused.load(Ordering::Relaxed), "capturing": false}))
            }
            "quit" => {
                let hwnd = self.hwnd.load(Ordering::SeqCst);
                if hwnd != 0 {
                    unsafe {
                        PostMessageW(hwnd as HWND, QUIT_MSG, 0, 0);
                    }
                }
                Ok(Value::Null)
            }
            "getConfig" => self.get_config(),
            "putConfig" => {
                let text = arg_str(args, 0, "text")?;
                let revision = arg_str(args, 1, "revision")?;
                self.put_config(&text, &revision)
            }
            "listProfiles" => Ok(self.list_profiles()),
            "getProfile" => {
                let id = arg_str(args, 0, "id")?;
                self.get_profile(&id)
            }
            "putProfile" => {
                let id = arg_str(args, 0, "id")?;
                let text = arg_str(args, 1, "text")?;
                let revision = arg_str(args, 2, "revision")?;
                self.put_profile(&id, &text, &revision)
            }
            "deleteProfile" => {
                let id = arg_str(args, 0, "id")?;
                let revision = args
                    .get(1)
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
                    .unwrap_or_default();
                self.delete_profile(&id, &revision)
            }
            "activateProfile" => {
                let id = arg_str(args, 0, "id")?;
                self.activate_profile(&id)
            }
            "copyProfile" => {
                let from = arg_str(args, 0, "from")?;
                let to = arg_str(args, 1, "to")?;
                self.copy_profile(&from, &to)
            }
            "importProfile" => self.import_profile(),
            "validateProfile" => {
                let text = arg_str(args, 0, "text")?;
                match serde_json::from_str::<Value>(&text) {
                    Ok(Value::Object(_)) => {
                        Ok(json!({"valid": true, "diagnostics": []}))
                    }
                    Ok(_) => Ok(json!({
                        "valid": false,
                        "diagnostics": [{
                            "severity": "error", "pointer": "", "offset": 0,
                            "line": 1, "col": 1,
                            "message": "profile must be a JSON object"
                        }]
                    })),
                    Err(e) => Ok(json!({
                        "valid": false,
                        "diagnostics": [{
                            "severity": "error", "pointer": "", "offset": 0,
                            "line": e.line(), "col": e.column(),
                            "message": e.to_string()
                        }]
                    })),
                }
            }
            "resolveProfile" => {
                let id = arg_str(args, 0, "id")?;
                self.resolve_profile(&id)
            }
            "getLanguage" => Ok(self.get_language()),
            "setLanguage" => {
                let lang = arg_str(args, 0, "language")?;
                self.set_language(&lang)
            }
            "getRadial" => Ok(profile::read_radial_config(&self.data).to_json()),
            "putRadial" => {
                let value = args.first().cloned().unwrap_or(Value::Null);
                if !value.is_object() {
                    return Err(RpcError::new(-32602, "radial 设置必须是 JSON 对象"));
                }
                let cfg = profile::RadialConfig::from_value(&value);
                profile::write_radial_config(&self.data, &cfg)
                    .map_err(|e| RpcError::new(-32603, format!("写入 radial.json 失败: {e}")))?;
                Ok(cfg.to_json())
            }
            "getStartup" => crate::startup::get()
                .map_err(|code| RpcError::new(-32603, format!("读取开机自启动失败（错误 {code}）"))),
            "setStartup" => {
                let enabled = args.first().and_then(|value| value.as_bool()).ok_or_else(|| {
                    RpcError::new(-32602, "setStartup 需要一个布尔值")
                })?;
                crate::startup::set(enabled)
                    .map_err(|code| RpcError::new(-32603, format!("修改开机自启动失败（错误 {code}）")))
            }
            "getUpdateState" => {
                if !self.update_auto_started.swap(true, Ordering::SeqCst) {
                    self.begin_update_check(false);
                }
                Ok(self.current_update())
            }
            "checkForUpdate" => {
                self.begin_update_check(true);
                Ok(self.current_update())
            }
            "dismissUpdate" => {
                let choice = args.first().and_then(Value::as_str).unwrap_or("later");
                let mut state = self.current_update();
                let dialog = state
                    .get("dialog")
                    .and_then(Value::as_str)
                    .unwrap_or("none")
                    .to_string();
                if matches!(dialog.as_str(), "available" | "upToDate" | "checkFailed") {
                    state["dialog"] = json!("none");
                    if dialog != "available" || choice == "skip" {
                        state["phase"] = json!("idle");
                    }
                    self.set_update(state.clone());
                }
                Ok(state)
            }
            "setAutoUpdate" => {
                let enabled = args.first().and_then(Value::as_bool).unwrap_or(true);
                let mut state = self.current_update();
                state["autoCheck"] = json!(enabled);
                self.set_update(state.clone());
                Ok(state)
            }
            "openManualDownload" => {
                self.open_release_page();
                Ok(Value::Null)
            }
            "getRecentApps" => Ok(json!(self.rt.recent_apps())),
            "listInstalledApps" => Ok(json!(self.list_installed())),
            "getAppIcon" => {
                let path = arg_str(args, 0, "path")?;
                Ok(json!(self.app_icon(&path)))
            }
            "browseApp" => self.browse_app(),
            "resolveAppPath" => {
                let exe = arg_str(args, 0, "exe")?;
                Ok(json!(self.resolve_installed(&exe)))
            }
            _ => Err(RpcError::new(
                -32601,
                format!("lite host 不支持的方法: {method}"),
            )),
        }
    }

    /// Read the Start Menu and remember the list for `resolveAppPath`.
    fn list_installed(&self) -> Vec<apps::InstalledApp> {
        let list = apps::list_installed();
        if let Ok(mut cache) = self.installed.lock() {
            *cache = Some((Instant::now(), list.clone()));
        }
        list
    }

    /// Installed list for an executable name, using a scan less than a minute
    /// old when there is one.  An empty answer is normal: the caller then
    /// tries the icon path on disk instead.
    fn resolve_installed(&self, exe: &str) -> String {
        let from_cache = self
            .installed
            .lock()
            .ok()
            .and_then(|cache| cache.as_ref().cloned())
            .filter(|(at, _)| at.elapsed().as_secs() < 60)
            .map(|(_, list)| list);
        let list = match from_cache {
            Some(list) => list,
            None => self.list_installed(),
        };
        apps::resolve_installed(exe, &list)
    }

    fn app_icon(&self, path: &str) -> String {
        if let Ok(cache) = self.icons.lock() {
            if let Some(cached) = cache.get(path) {
                return cached.clone();
            }
        }
        let icon = apps::app_icon(path);
        if let Ok(mut cache) = self.icons.lock() {
            cache.insert(path.to_string(), icon.clone());
        }
        icon
    }

    fn browse_app(&self) -> Result<Value, RpcError> {
        let owner = self.hwnd.load(Ordering::SeqCst) as HWND;
        match apps::browse_exe(owner) {
            Ok(Some(app)) => Ok(json!(app)),
            Ok(None) => Ok(Value::Null),
            Err(()) => Err(RpcError::new(-32602, "请选择本机上的 .exe 文件")
                .data(json!({"reason": "path"}))),
        }
    }

    fn connection(&self) -> Value {
        json!({
            "phase": "connected",
            "pid": std::process::id(),
            "protocol": 3,
            "startedByUI": false,
        })
    }

    fn status(&self) -> Value {
        let (connected, profile_id, auto_paused) = {
            let st = self.rt.status.lock().unwrap();
            (st.connected, st.current_profile.clone(), st.auto_paused)
        };
        let paused = self.rt.paused.load(Ordering::Relaxed);
        // The original renderer draws the controller workspace only when the
        // status lists a device. The lite core uses XInput slot 0; report it
        // as the Xbox 360 pad XInput describes (VID 045E, PID 028E).
        let (devices, slots) = if connected {
            let info = json!({
                "id": 0,
                "name": "Xbox 360 Controller",
                "type": "xbox360",
                "vendor": 0x045e,
                "product": 0x028e,
                "version": 0,
                "guid": "",
                "driver": "xinput",
                "path": "",
                "serial": "",
                "gamepad": true,
                "virtual": false,
            });
            (
                json!([{
                    "info": info,
                    "key": "",
                    "slot": 0,
                    "status": "active",
                    "disabled": false,
                }]),
                json!([{
                    "slot": 0,
                    "device": 0,
                    "key": "",
                    "name": "Xbox 360 Controller",
                    "profile": profile_id,
                    "generation": 1,
                    "layers": {"base": "base", "overlays": [], "color": ""},
                    "latches": [],
                    "mode": 0,
                }]),
            )
        } else {
            (json!([]), json!([]))
        };
        json!({
            "version": env!("CARGO_PKG_VERSION"),
            "protocol": 3,
            "dryRun": false,
            "fakeInput": false,
            "paused": paused,
            "autoPaused": auto_paused,
            "capturing": false,
            "suspended": "",
            "profileId": profile_id,
            "slots": slots,
            "devices": devices,
            "localDryRun": false,
            "sendToOwnWindow": false,
        })
    }

    fn config_path(&self) -> PathBuf {
        self.data.join("config.json")
    }

    fn get_config(&self) -> Result<Value, RpcError> {
        let path = self.config_path();
        let text = match fs::read(&path) {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(_) => "{}".to_string(),
        };
        Ok(json!({"text": text, "revision": file_rev(&path)}))
    }

    fn put_config(&self, text: &str, revision: &str) -> Result<Value, RpcError> {
        let path = self.config_path();
        let current = file_rev(&path);
        if revision != current {
            return Err(RpcError::new(-32009, "config.json revision conflict")
                .data(json!({"revision": current})));
        }
        let parsed: Value = serde_json::from_str(text)
            .map_err(|e| RpcError::new(-32602, format!("config.json 不是有效 JSON: {e}")))?;
        if !parsed.is_object() {
            return Err(RpcError::new(-32602, "config.json 必须是 JSON 对象"));
        }
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        fs::write(&path, text)
            .map_err(|e| RpcError::new(-32603, format!("写入 config.json 失败: {e}")))?;
        let new_rev = rev_of(text.as_bytes());
        self.rt.request_reload();
        self.push_event(
            "profile.changed",
            json!({"kind": "config", "revision": new_rev}),
        );
        Ok(json!({"revision": new_rev, "applied": true, "restartRequired": false}))
    }

    fn list_profiles(&self) -> Value {
        let entries = profile::list_profiles(&self.data);
        let mut arr = Vec::new();
        for e in entries {
            let rev = file_rev(&e.path);
            let created = fs::metadata(e.path.parent().unwrap_or(Path::new(".")))
                .ok()
                .and_then(|m| m.created().ok())
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64);
            arr.push(json!({
                "id": e.id,
                "name": e.name,
                "default": e.id == "default",
                "revision": rev,
                "created": created,
            }));
        }
        Value::Array(arr)
    }

    fn profile_dir(&self, id: &str) -> Result<PathBuf, RpcError> {
        if !valid_profile_id(id) {
            return Err(RpcError::new(-32004, format!("无效的配置 ID: {id}")));
        }
        Ok(self.data.join("profiles").join(id))
    }

    fn profile_file(&self, id: &str) -> Result<PathBuf, RpcError> {
        Ok(self.profile_dir(id)?.join("profile.json"))
    }

    fn get_profile(&self, id: &str) -> Result<Value, RpcError> {
        let path = self.profile_file(id)?;
        let bytes = fs::read(&path)
            .map_err(|_| RpcError::new(-32004, format!("找不到配置 {id}")))?;
        let text = String::from_utf8_lossy(&bytes).into_owned();
        Ok(json!({
            "id": id,
            "text": text,
            "revision": rev_of(&bytes),
            "diagnostics": [],
        }))
    }

    fn resolve_profile(&self, id: &str) -> Result<Value, RpcError> {
        let doc = self.get_profile(id)?;
        let mut out = doc;
        if let Some(obj) = out.as_object_mut() {
            obj.insert("inherited".into(), json!([]));
        }
        Ok(out)
    }

    fn put_profile(&self, id: &str, text: &str, revision: &str) -> Result<Value, RpcError> {
        let path = self.profile_file(id)?;
        let exists = path.exists();
        let current = if exists { file_rev(&path) } else { String::new() };
        if revision != current {
            return Err(
                RpcError::new(-32009, format!("profile {id} revision conflict"))
                    .data(json!({"revision": current})),
            );
        }
        let parsed: Value = serde_json::from_str(text)
            .map_err(|e| RpcError::new(-32602, format!("profile 不是有效 JSON: {e}")))?;
        if !parsed.is_object() {
            return Err(RpcError::new(-32602, "profile 必须是 JSON 对象"));
        }
        if !exists {
            let dir = self.profile_dir(id)?;
            fs::create_dir_all(&dir)
                .map_err(|e| RpcError::new(-32603, format!("创建配置目录失败: {e}")))?;
        }
        fs::write(&path, text)
            .map_err(|e| RpcError::new(-32603, format!("写入 profile 失败: {e}")))?;
        let new_rev = rev_of(text.as_bytes());
        self.rt.request_reload();
        self.push_event(
            "profile.changed",
            json!({"kind": "saved", "revision": new_rev}),
        );
        Ok(json!({"revision": new_rev, "applied": true}))
    }

    fn delete_profile(&self, id: &str, revision: &str) -> Result<Value, RpcError> {
        if id == "default" {
            return Err(RpcError::new(-32018, "默认配置不能删除").data(json!({"op": "delete"})));
        }
        let dir = self.profile_dir(id)?;
        let path = dir.join("profile.json");
        if !path.exists() {
            return Err(RpcError::new(-32004, format!("找不到配置 {id}")));
        }
        let active = self.rt.status.lock().unwrap().current_profile.clone();
        if active == id {
            return Err(RpcError::new(-32012, "这个配置正在使用，不能删除"));
        }
        let current = file_rev(&path);
        if revision != current {
            return Err(RpcError::new(-32009, "profile revision conflict")
                .data(json!({"revision": current})));
        }
        // config.json rules that still refer to the profile: the UI cleans
        // them up and retries, like it does with the real daemon.
        let cfg_text = fs::read_to_string(self.config_path()).unwrap_or_default();
        if let Ok(Value::Object(cfg)) = serde_json::from_str::<Value>(&cfg_text) {
            if let Some(Value::Array(rules)) = cfg.get("rules") {
                let refs: Vec<String> = rules
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| r.get("profile").and_then(|p| p.as_str()) == Some(id))
                    .map(|(i, _)| format!("rules/{i}"))
                    .collect();
                if !refs.is_empty() {
                    return Err(
                        RpcError::new(-32013, "config.json 还有规则引用这个配置")
                            .data(json!({"references": refs})),
                    );
                }
            }
        }
        fs::remove_dir_all(&dir)
            .map_err(|e| RpcError::new(-32603, format!("删除配置失败: {e}")))?;
        self.rt.request_reload();
        self.push_event("profile.changed", json!({"kind": "deleted"}));
        Ok(Value::Null)
    }

    fn activate_profile(&self, id: &str) -> Result<Value, RpcError> {
        let path = self.profile_file(id)?;
        if !path.exists() {
            return Err(RpcError::new(-32004, format!("找不到配置 {id}")));
        }
        if let Ok(mut st) = self.rt.status.lock() {
            st.current_profile = id.to_string();
        }
        self.rt.activate_profile(id);
        self.push_event("profile.changed", json!({"kind": "active"}));
        Ok(json!({"profileId": id, "generation": 1}))
    }

    fn copy_dir(src: &Path, dst: &Path) -> std::io::Result<()> {
        fs::create_dir_all(dst)?;
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            let ty = entry.file_type()?;
            let to = dst.join(entry.file_name());
            if ty.is_dir() {
                Self::copy_dir(&entry.path(), &to)?;
            } else {
                fs::copy(entry.path(), to)?;
            }
        }
        Ok(())
    }

    fn copy_profile(&self, from: &str, to: &str) -> Result<Value, RpcError> {
        let src = self.profile_dir(from)?;
        let dst = self.profile_dir(to)?;
        if !src.join("profile.json").exists() {
            return Err(RpcError::new(-32004, format!("找不到配置 {from}")));
        }
        if dst.exists() {
            return Err(RpcError::new(-32014, "同名配置已存在"));
        }
        Self::copy_dir(&src, &dst)
            .map_err(|e| RpcError::new(-32603, format!("复制配置失败: {e}")))?;
        self.rt.request_reload();
        self.push_event("profile.changed", json!({"kind": "saved"}));
        Ok(json!({"id": to}))
    }

    /// Import an original padmate export into the fixed default profile.
    /// The renderer only asks for this operation; it never sees a path.
    fn import_profile(&self) -> Result<Value, RpcError> {
        let owner = self.hwnd.load(Ordering::SeqCst) as HWND;
        let path = match importer::pick_import_file(owner) {
            Ok(Some(path)) => path,
            Ok(None) => return Ok(json!({"canceled": true})),
            Err(message) => return Err(RpcError::new(-32603, message)),
        };
        let profile = importer::read_profile_file(&path)
            .map_err(|message| RpcError::new(-32602, message))?;
        let prompt = wide(
            "导入后会替换当前的默认配置（默认配置里的原有快捷键会被覆盖）。继续导入吗？",
        );
        let title = wide("导入原版配置");
        let answer = unsafe {
            MessageBoxW(
                owner,
                prompt.as_ptr(),
                title.as_ptr(),
                MB_OKCANCEL | MB_ICONQUESTION,
            )
        };
        if answer != IDOK {
            return Ok(json!({"canceled": true}));
        }
        let name = profile
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("默认")
            .to_string();
        let text = importer::write_default_profile(&self.data, &profile)
            .map_err(|message| RpcError::new(-32603, message))?;
        let revision = rev_of(text.as_bytes());
        self.rt.request_reload();
        self.push_event(
            "profile.changed",
            json!({"kind": "saved", "revision": revision}),
        );
        Ok(json!({
            "id": "default",
            "name": name,
            "revision": revision,
            "applied": true,
        }))
    }

    fn language_path(&self) -> PathBuf {
        // The data directory is the installation folder now, whose `ui`
        // subfolder holds the renderer files. Keep the language preference
        // beside config.json so an update that replaces `ui` preserves it.
        self.data.join("language.json")
    }

    fn get_language(&self) -> Value {
        let text = fs::read_to_string(self.language_path()).unwrap_or_default();
        let Ok(v) = serde_json::from_str::<Value>(&text) else {
            return Value::Null;
        };
        let lang = v.get("language").and_then(|x| x.as_str()).unwrap_or("");
        let set_by = v.get("setBy").and_then(|x| x.as_str()).unwrap_or("");
        if (lang == "zh-CN" || lang == "en") && (set_by == "settings" || set_by == "installer") {
            json!({"language": lang, "setBy": set_by})
        } else {
            Value::Null
        }
    }

    fn set_language(&self, lang: &str) -> Result<Value, RpcError> {
        if lang != "zh-CN" && lang != "en" {
            return Err(RpcError::new(-32602, "无效的语言"));
        }
        let path = self.language_path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let text = format!("{{\"language\":\"{lang}\",\"setBy\":\"settings\"}}\n");
        fs::write(&path, text)
            .map_err(|e| RpcError::new(-32603, format!("写入语言文件失败: {e}")))?;
        Ok(Value::Null)
    }
}

// ---------------------------------------------------------------------------
// window host
// ---------------------------------------------------------------------------

struct Host {
    hwnd: Cell<isize>,
    hinst: isize,
    rt: Arc<Runtime>,
    bridge: Arc<Bridge>,
    web: RefCell<Option<WebView>>,
    /// Native radial overlay, created only while a wheel is held open.
    radial: RefCell<Option<RadialHud>>,
    tray_icon: isize,
    tray_added: Cell<bool>,
    tray_retry_ticks: Cell<u32>,
    taskbar_created: u32,
    data: PathBuf,
    ui_dir: PathBuf,
    web_data: PathBuf,
    last_conn: Cell<bool>,
    last_paused: Cell<bool>,
    last_auto_paused: Cell<bool>,
    last_profile: RefCell<String>,
    /// True when the webview was unloaded because the window was minimized,
    /// so restoring the window knows it has to recreate the UI.
    minimized_unloaded: Cell<bool>,
}

struct RawWindow {
    hwnd: HWND,
}

impl HasWindowHandle for RawWindow {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let mut handle = Win32WindowHandle::new(
            NonZeroIsize::new(self.hwnd as isize).ok_or(HandleError::Unavailable)?,
        );
        let hinst = unsafe { GetWindowLongPtrW(self.hwnd, GWLP_HINSTANCE) };
        if let Some(h) = NonZeroIsize::new(hinst) {
            handle.hinstance = Some(h);
        }
        Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::Win32(handle)) })
    }
}

impl Host {
    fn hwnd(&self) -> HWND {
        self.hwnd.get() as HWND
    }

    fn create_web(&self) -> Result<(), String> {
        let hwnd = self.hwnd();
        if hwnd.is_null() {
            return Err("no host window".into());
        }
        let raw = RawWindow { hwnd };
        let ui_dir = self.ui_dir.clone();
        let bridge = self.bridge.clone();
        let mut context = WebContext::new(Some(self.web_data.clone()));
        let mut builder = WebViewBuilder::new_with_web_context(&mut context)
            .with_custom_protocol("padmate".into(), move |_id, request| {
                serve_ui(&ui_dir, &request)
            })
            .with_initialization_script(SHIM_JS)
            .with_ipc_handler(move |request| {
                if cfg!(debug_assertions) {
                    eprintln!("[padmate-web] ipc: {}", request.body());
                }
                bridge.handle(request.body());
            })
            .with_url("padmate://localhost/index.html");
        if std::env::var_os("PADMATE_WEBVIEW_DEVTOOLS").is_some() {
            builder = builder.with_devtools(true);
        }
        let web = builder
            .build_as_child(&raw)
            .map_err(|e| format!("创建 WebView2 失败: {e}"))?;
        // Fill the parent's client area right away; wry auto-resizes on
        // WM_SIZE for a child webview on Windows.
        let mut rc: RECT = unsafe { std::mem::zeroed() };
        unsafe {
            GetClientRect(hwnd, &mut rc);
        }
        let width = (rc.right - rc.left).max(1) as u32;
        let height = (rc.bottom - rc.top).max(1) as u32;
        let rect = wry::Rect {
            position: wry::dpi::Position::Physical(wry::dpi::PhysicalPosition::new(0, 0)),
            size: wry::dpi::Size::Physical(wry::dpi::PhysicalSize::new(width, height)),
        };
        let _ = web.set_bounds(rect);
        *self.web.borrow_mut() = Some(web);
        Ok(())
    }

    fn show_ui(&self) {
        let hwnd = self.hwnd();
        if hwnd.is_null() {
            return;
        }
        unsafe {
            ShowWindow(hwnd, SW_SHOW);
            ShowWindow(hwnd, SW_RESTORE);
            SetForegroundWindow(hwnd);
        }
        if self.web.borrow().is_none() {
            if let Err(e) = self.create_web() {
                let text = wide(&format!("无法启动界面：{e}"));
                let cap = wide("padmate lite");
                unsafe {
                    MessageBoxW(hwnd, text.as_ptr(), cap.as_ptr(), MB_OK | MB_ICONERROR);
                }
            }
        }
    }

    fn hide_ui(&self) {
        let hwnd = self.hwnd();
        if !hwnd.is_null() {
            unsafe {
                ShowWindow(hwnd, SW_HIDE);
            }
        }
        self.minimized_unloaded.set(false);
        let _ = self.radial.borrow_mut().take();
        // Let the WebView2 browser processes exit: the window hidden in the
        // tray only keeps the small tray host alive.
        let _ = self.web.borrow_mut().take();
        self.bridge.clear_outbox();
        unsafe {
            let _ = EmptyWorkingSet(GetCurrentProcess());
        }
    }

    fn exit(&self) {
        self.rt.paused.store(true, Ordering::SeqCst);
        self.rt.request_release_all();
        self.rt.exit.store(true, Ordering::SeqCst);
        let hwnd = self.hwnd();
        if !hwnd.is_null() {
            unsafe {
                DestroyWindow(hwnd);
            }
        }
    }

    fn tray_add(&self) {
        if self.hwnd().is_null() {
            return;
        }
        unsafe {
            let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
            nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = self.hwnd();
            nid.uID = 1;
            nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
            nid.uCallbackMessage = TRAY_MSG;
            nid.hIcon = self.tray_icon as HICON;
            let tip = wide("padmate lite — 手柄映射");
            let n = tip.len().min(127);
            nid.szTip[..n].copy_from_slice(&tip[..n]);
            if Shell_NotifyIconW(NIM_ADD, &nid) != 0 {
                self.tray_added.set(true);
            }
        }
    }

    fn tray_remove(&self) {
        if !self.tray_added.get() || self.hwnd().is_null() {
            return;
        }
        unsafe {
            let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
            nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = self.hwnd();
            nid.uID = 1;
            Shell_NotifyIconW(NIM_DELETE, &nid);
        }
        self.tray_added.set(false);
    }

    fn toggle_pause(&self) {
        let now = !self.rt.paused.load(Ordering::Relaxed);
        self.rt.paused.store(now, Ordering::Relaxed);
        if now {
            self.rt.request_release_all();
        }
    }

    fn show_tray_menu(&self) {
        unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return;
            }
            let paused = self.rt.paused.load(Ordering::Relaxed);
            let a = wide("打开设置");
            let b = wide(if paused { "恢复映射" } else { "暂停映射" });
            let c = wide("重新载入配置");
            let d = wide("退出");
            AppendMenuW(menu, MF_STRING, IDM_SHOW as usize, a.as_ptr());
            AppendMenuW(
                menu,
                MF_STRING | if paused { MF_CHECKED } else { 0 },
                IDM_PAUSE as usize,
                b.as_ptr(),
            );
            AppendMenuW(menu, MF_STRING, IDM_RELOAD as usize, c.as_ptr());
            AppendMenuW(menu, MF_STRING, IDM_EXIT as usize, d.as_ptr());
            let mut pt: POINT = std::mem::zeroed();
            GetCursorPos(&mut pt);
            SetForegroundWindow(self.hwnd());
            let cmd = TrackPopupMenuEx(
                menu,
                TPM_RIGHTBUTTON | TPM_RETURNCMD,
                pt.x,
                pt.y,
                self.hwnd(),
                std::ptr::null(),
            ) as u32;
            PostMessageW(self.hwnd(), 0, 0, 0);
            DestroyMenu(menu);
            match cmd {
                IDM_SHOW => self.show_ui(),
                IDM_PAUSE => self.toggle_pause(),
                IDM_RELOAD => self.rt.request_reload(),
                IDM_EXIT => self.exit(),
                _ => {}
            }
        }
    }

    fn tick(&self) {
        // Explorer may not be ready yet when autostart launches us at login.
        // Retry the notification-area icon periodically until the shell accepts
        // it; WM_TASKBARCREATED below handles an Explorer restart after that.
        if !self.tray_added.get() {
            let n = self.tray_retry_ticks.get().wrapping_add(1);
            self.tray_retry_ticks.set(n);
            if n % 100 == 0 {
                self.tray_add();
            }
        }
        let input_events = self.rt.take_input_events();
        let (conn, profile, auto_paused) = {
            let st = self.rt.status.lock().unwrap();
            (st.connected, st.current_profile.clone(), st.auto_paused)
        };
        let paused = self.rt.paused.load(Ordering::Relaxed);
        let mut changed = false;
        if conn != self.last_conn.get() {
            self.last_conn.set(conn);
            changed = true;
        }
        if paused != self.last_paused.get() {
            self.last_paused.set(paused);
            changed = true;
        }
        if auto_paused != self.last_auto_paused.get() {
            self.last_auto_paused.set(auto_paused);
            changed = true;
        }
        if profile != *self.last_profile.borrow() {
            *self.last_profile.borrow_mut() = profile;
            changed = true;
        }
        if changed {
            self.bridge
                .push_event("profile.changed", json!({"kind": "active"}));
        }
        for data in input_events {
            self.bridge.push_event("input", data);
        }
        for data in self.rt.take_app_events() {
            self.bridge.push_event("app.foreground", data);
        }

        // The radial overlay is independent of WebView2: keep updating it
        // even when the main window is hidden in the tray.
        let hud = self.rt.wheel_hud_snapshot();
        let mut radial = self.radial.borrow_mut();
        let showing = radial.as_ref().is_some_and(|window| window.is_visible());
        if hud.open || showing {
            if radial.is_none() {
                *radial = RadialHud::new();
            }
            if let Some(hud_window) = radial.as_mut() {
                hud_window.update(&hud);
            }
        }

        if self.web.borrow().is_none() {
            self.bridge.clear_outbox();
            return;
        }
        let batch = self.bridge.take_outbox();
        if batch.is_empty() {
            return;
        }
        if cfg!(debug_assertions) {
            eprintln!("[padmate-web] tick flush {} messages", batch.len());
        }
        // `batch` already holds serialized JSON objects. Joining them keeps
        // the array elements as objects; serializing the Vec<String> would
        // double-encode them into strings the shim cannot understand.
        let arr = format!("[{}]", batch.join(","));
        let js = format!("window.__padmateShimPush({arr});");
        if let Some(web) = self.web.borrow().as_ref() {
            if let Err(e) = web.evaluate_script(&js) {
                if cfg!(debug_assertions) {
                    eprintln!("[padmate-web] evaluate_script failed: {e}");
                }
            }
        }
    }
}

unsafe extern "system" fn host_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_CREATE {
        let cs = &*(lparam as *const CREATESTRUCTW);
        let host = cs.lpCreateParams as *const Host;
        if !host.is_null() {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, host as isize);
            (*host).hwnd.set(hwnd as isize);
        }
        return 0;
    }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Host;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let host = &*ptr;
    if host.taskbar_created != 0 && msg == host.taskbar_created {
        // The taskbar was (re)created, which discards all notification icons.
        host.tray_added.set(false);
        host.tray_add();
        return 0;
    }
    match msg {
        WM_TIMER => {
            if wparam == TICK_TIMER {
                host.tick();
            }
            0
        }
        WM_SIZE => {
            if wparam == SIZE_MINIMIZED as usize {
                // Minimizing is the other way users leave the app in the
                // background. Drop the whole WebView2 tree here too and
                // recreate it when the window is restored (below).
                if host.web.borrow().is_some() {
                    let _ = host.web.borrow_mut().take();
                    host.bridge.clear_outbox();
                    host.minimized_unloaded.set(true);
                    unsafe {
                        let _ = EmptyWorkingSet(GetCurrentProcess());
                    }
                }
                return 0;
            }
            if host.minimized_unloaded.get() && IsWindowVisible(hwnd) != 0 {
                host.minimized_unloaded.set(false);
                if let Err(e) = host.create_web() {
                    eprintln!("[padmate-web] failed to recreate UI after restore: {e}");
                }
            }
            if let Some(web) = host.web.borrow().as_ref() {
                let mut rc: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut rc);
                let width = (rc.right - rc.left).max(1) as u32;
                let height = (rc.bottom - rc.top).max(1) as u32;
                let rect = wry::Rect {
                    position: wry::dpi::Position::Physical(wry::dpi::PhysicalPosition::new(0, 0)),
                    size: wry::dpi::Size::Physical(wry::dpi::PhysicalSize::new(width, height)),
                };
                let _ = web.set_bounds(rect);
            }
            0
        }
        WM_CLOSE => {
            host.hide_ui();
            0
        }
        TRAY_MSG => {
            let event = (lparam as u32) & 0xFFFF;
            match event {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => host.show_ui(),
                WM_RBUTTONUP => host.show_tray_menu(),
                _ => {}
            }
            0
        }
        SHOW_MSG => {
            host.show_ui();
            0
        }
        QUIT_MSG => {
            host.exit();
            0
        }
        WM_QUERYENDSESSION => 1,
        WM_ENDSESSION => {
            if wparam != 0 {
                host.exit();
            }
            0
        }
        WM_COMMAND => 0,
        WM_DESTROY => {
            let h = host.hwnd();
            if !h.is_null() {
                KillTimer(h, TICK_TIMER);
            }
            let _ = host.web.borrow_mut().take();
            let _ = host.radial.borrow_mut().take();
            host.tray_remove();
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn find_ui_dir(exe_dir: &Path) -> PathBuf {
    if let Some(dir) = std::env::var_os("PADMATE_UI_DIR") {
        return PathBuf::from(dir);
    }
    let candidates = [
        exe_dir.join("ui"),
        exe_dir.join("..").join("ui"),
        PathBuf::from("ui"),
    ];
    for c in &candidates {
        if c.join("index.html").is_file() {
            return c.clone();
        }
    }
    candidates[0].clone()
}

/// Load the icon group embedded by tools/icon-embed.cjs at the requested
/// window/tray size. Development builds without a stamped icon fall back to
/// the system's generic application icon.
fn load_app_icon(hinst: HINSTANCE, cx: i32, cy: i32) -> HICON {
    unsafe {
        let image = LoadImageW(
            hinst,
            1usize as *const u16,
            IMAGE_ICON,
            cx.max(1),
            cy.max(1),
            LR_SHARED,
        );
        if image.is_null() {
            LoadIconW(hinst, IDI_APPLICATION)
        } else {
            image as HICON
        }
    }
}

/// Run the original padmate renderer in a WebView2 host window.
pub fn run() {
    unsafe {
        startup::migrate_legacy_entry();
        let start_in_tray = startup::launched_in_tray();
        let dbg = |m: &str| {
            if cfg!(debug_assertions) {
                eprintln!("[padmate-web] {m}");
            }
        };
        dbg("run enter");
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // The default D3D11 ANGLE path on this GPU grew the WebView2 tree
        // to ~1.8 GB with the old 3D controller. ANGLE Vulkan still measured
        // lower for the 2D picture UI (~125-140 MB private working set vs
        // ~171 MB for D3D11); the hidden tray host is a couple of MB. Respect
        // user-provided args (e.g. --remote-debugging-port for testing).
        let mut browser_args =
            std::env::var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS").unwrap_or_default();
        if !browser_args.contains("use-angle") {
            if !browser_args.trim().is_empty() {
                browser_args.push(' ');
            }
            browser_args.push_str("--use-angle=vulkan");
            std::env::set_var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS", &browser_args);
        }
        let hinst = GetModuleHandleW(std::ptr::null());
        let icon = load_app_icon(
            hinst,
            GetSystemMetrics(SM_CXICON),
            GetSystemMetrics(SM_CYICON),
        );
        let tray_icon = load_app_icon(
            hinst,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
        );
        let cursor = LoadCursorW(std::ptr::null_mut(), IDC_ARROW);
        let hbr = GetSysColorBrush(COLOR_BTNFACE);

        let class_name = wide(HOST_CLASS);
        let single = wide("Local\\PadmateLiteWebHostSingleInstance");
        let mutex = CreateMutexW(std::ptr::null(), 1, single.as_ptr());
        dbg("mutex created");
        if !mutex.is_null() && GetLastError() == ERROR_ALREADY_EXISTS {
            dbg("another instance exists");
            let existing = FindWindowW(class_name.as_ptr(), std::ptr::null());
            // A sign-in launch must stay quiet when the app is already
            // running. A normal launch brings the existing window forward.
            if !existing.is_null() && !start_in_tray {
                PostMessageW(existing, SHOW_MSG, 0, 0);
                SetForegroundWindow(existing);
            }
            CloseHandle(mutex);
            return;
        }

        let mut wc: WNDCLASSEXW = std::mem::zeroed();
        wc.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
        wc.style = 0;
        wc.lpfnWndProc = Some(host_wndproc);
        wc.hInstance = hinst;
        wc.hIcon = icon;
        wc.hCursor = cursor;
        wc.hbrBackground = hbr;
        wc.lpszClassName = class_name.as_ptr();
        wc.hIconSm = tray_icon;
        let atom = RegisterClassExW(&wc);
        dbg(&format!("class registered atom={atom} err={}", GetLastError()));

        let rt = Runtime::new();
        dbg("runtime made");
        let thread = match runtime::spawn(&rt) {
            Ok(t) => t,
            Err(_) => {
                if !mutex.is_null() {
                    CloseHandle(mutex);
                }
                return;
            }
        };
        dbg("runtime spawned");
        let data = profile::data_dir();
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|p| p.to_path_buf()))
            .unwrap_or_else(|| PathBuf::from("."));
        let ui_dir = find_ui_dir(&exe_dir);
        let web_data = data.join("webview");
        let _ = fs::create_dir_all(&web_data);
        let _ = fs::create_dir_all(&data);

        let bridge = Bridge::new(rt.clone(), data.clone());
        let host = Box::new(Host {
            hwnd: Cell::new(0),
            hinst: hinst as isize,
            rt: rt.clone(),
            bridge: bridge.clone(),
            web: RefCell::new(None),
            radial: RefCell::new(None),
            tray_icon: tray_icon as isize,
            tray_added: Cell::new(false),
            tray_retry_ticks: Cell::new(0),
            taskbar_created: RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
            data,
            ui_dir,
            web_data,
            last_conn: Cell::new(false),
            last_paused: Cell::new(false),
            last_auto_paused: Cell::new(false),
            last_profile: RefCell::new(String::new()),
            minimized_unloaded: Cell::new(false),
        });
        let host_ptr: *const Host = &*host;
        let title = wide("padmate");
        let style = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN;
        dbg("creating window");
        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1300,
            900,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            host_ptr as *const c_void,
        );
        dbg(&format!("window created hwnd={hwnd:?} err={}", GetLastError()));
        if hwnd.is_null() {
            rt.exit.store(true, Ordering::SeqCst);
            let _ = thread.join();
            if !mutex.is_null() {
                CloseHandle(mutex);
            }
            return;
        }
        bridge.hwnd.store(hwnd as isize, Ordering::SeqCst);
        host.tray_add();
        if !start_in_tray {
            ShowWindow(hwnd, SW_SHOW);
            UpdateWindow(hwnd);
            host.show_ui();
        }
        // 16 ms keeps the wheel highlight within one 60 Hz frame of the
        // controller polling loop while the idle tick itself is very cheap.
        SetTimer(hwnd, TICK_TIMER, 16, None);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let _ = host.web.borrow_mut().take();
        rt.exit.store(true, Ordering::SeqCst);
        let _ = thread.join();
        if !mutex.is_null() {
            CloseHandle(mutex);
        }
        drop(host);
    }
}
