//! Background mapping thread: polls XInput, selects a profile from the
//! foreground program, and drives the pure engine. No windowing here so the
//! same loop can be tested without the UI.

use crate::engine::{Engine, RawController, RuntimeProfile, WheelHud};
use crate::input::XInput;
use crate::output::WinSink;
use crate::profile::{self, Config, ProfileEntry};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::Media::{timeBeginPeriod, timeEndPeriod};
use windows_sys::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowThreadProcessId,
};

#[derive(Clone, Default)]
pub struct Status {
    pub connected: bool,
    pub current_profile: String,
    pub fg_exe: String,
    pub message: String,
    /// True when automatic app switching is on, the foreground app has no
    /// matching `Used for` rule, and global mapping is off. The default
    /// profile is still selected and shown; only output is suspended.
    pub auto_paused: bool,
}

/// A foreground executable remembered for the app picker.  Identity only:
/// never a window title.
#[derive(Clone, Debug, serde::Serialize)]
pub struct RecentApp {
    pub exe: String,
    pub path: String,
    pub elevated: bool,
}

pub struct Runtime {
    pub paused: AtomicBool,
    pub exit: AtomicBool,
    pub reload: AtomicU64,
    pub release_all: AtomicBool,
    pub force_profile: Mutex<Option<String>>,
    pub status: Mutex<Status>,
    /// Live physical-input changes for the renderer's controller view.  The
    /// UI thread drains this queue and forwards the events to WebView2.
    pub input_events: Mutex<Vec<Value>>,
    /// Data-only snapshot of the radial menu painted by the native HUD.
    pub wheel_hud: Mutex<WheelHud>,
    /// Distinct non-padmate, non-system foreground programs, newest first.
    pub recent_apps: Mutex<Vec<RecentApp>>,
    /// Foreground changes for the renderer's window picker.  The UI thread
    /// drains this queue and forwards `app.foreground` events to WebView2.
    pub app_events: Mutex<Vec<Value>>,
}

impl Runtime {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            paused: AtomicBool::new(false),
            exit: AtomicBool::new(false),
            reload: AtomicU64::new(0),
            release_all: AtomicBool::new(false),
            force_profile: Mutex::new(None),
            status: Mutex::new(Status::default()),
            input_events: Mutex::new(Vec::new()),
            wheel_hud: Mutex::new(WheelHud::default()),
            recent_apps: Mutex::new(Vec::new()),
            app_events: Mutex::new(Vec::new()),
        })
    }

    /// Ask the mapping thread to re-read config/state/profiles and reload the
    /// active profile. Called after every edit from the settings UI.
    pub fn request_reload(&self) {
        self.reload.fetch_add(1, Ordering::SeqCst);
    }

    /// Release every held key immediately (the web UI's "release all" button).
    pub fn request_release_all(&self) {
        self.release_all.store(true, Ordering::SeqCst);
    }

    /// Use `id` for the program that is in the foreground right now, until the
    /// foreground program changes. The file watcher/config rules resume after.
    pub fn activate_profile(&self, id: &str) {
        if let Ok(mut f) = self.force_profile.lock() {
            *f = Some(id.to_string());
        }
        self.request_reload();
    }

    /// Take the live input events collected since the last UI tick.
    pub fn take_input_events(&self) -> Vec<Value> {
        self.input_events
            .lock()
            .map(|mut q| std::mem::take(&mut *q))
            .unwrap_or_default()
    }

    /// Latest radial menu snapshot for the HUD thread. Cheap when closed.
    pub fn wheel_hud_snapshot(&self) -> WheelHud {
        self.wheel_hud
            .lock()
            .map(|hud| hud.clone())
            .unwrap_or_default()
    }

    /// Newest first, at most twelve, excluding padmate itself and Windows'
    /// own shell programs.  Memory only, like the original daemon.
    pub fn recent_apps(&self) -> Vec<RecentApp> {
        self.recent_apps
            .lock()
            .map(|apps| apps.clone())
            .unwrap_or_default()
    }

    /// Take foreground changes collected since the last UI tick.
    pub fn take_app_events(&self) -> Vec<Value> {
        self.app_events
            .lock()
            .map(|mut q| std::mem::take(&mut *q))
            .unwrap_or_default()
    }

    /// Record one foreground executable.  The event is published for every
    /// accepted program, with `own` and (when true) `system` flags; only real
    /// programs enter `recent_apps`.
    fn note_foreground(&self, path: &str, own_stem: &str, system_dirs: &[String]) {
        let exe = base_name(path).to_string();
        let own = !own_stem.is_empty() && profile::exe_stem(path) == own_stem;
        let system = system_dirs.iter().any(|dir| path_is_below(path, dir));
        if !own && !system {
            if let Ok(mut recent) = self.recent_apps.lock() {
                recent.retain(|app| !app.path.eq_ignore_ascii_case(path));
                recent.insert(
                    0,
                    RecentApp {
                        exe: exe.clone(),
                        path: path.to_string(),
                        elevated: false,
                    },
                );
                recent.truncate(12);
            }
        }
        let mut event = json!({
            "exe": exe,
            "path": path,
            "elevated": false,
            "own": own,
        });
        if system {
            event["system"] = json!(true);
        }
        if let Ok(mut q) = self.app_events.lock() {
            q.push(event);
            let len = q.len();
            if len > 256 {
                q.drain(..len - 256);
            }
        }
    }
}

/// Button bits and SDL control names the original renderer listens for.
const INPUT_BUTTONS: &[(u16, &str)] = &[
    (0x1000, "south"),
    (0x2000, "east"),
    (0x4000, "west"),
    (0x8000, "north"),
    (0x0100, "leftshoulder"),
    (0x0200, "rightshoulder"),
    (0x0020, "back"),
    (0x0010, "start"),
    (0x0040, "leftstick"),
    (0x0080, "rightstick"),
    (0x0001, "dpad.up"),
    (0x0002, "dpad.down"),
    (0x0004, "dpad.left"),
    (0x0008, "dpad.right"),
];

fn scaled_axis(v: f32) -> i32 {
    (v.clamp(-1.0, 1.0) * 32767.0).round() as i32
}

/// SDL-style axis values for the input events: sticks -32768..32767 with
/// +y down, triggers 0..32767.  RawController stores sticks with +y up.
fn sdl_axes(raw: &RawController) -> [i32; 6] {
    [
        scaled_axis(raw.ls[0]),
        scaled_axis(-raw.ls[1]),
        scaled_axis(raw.rs[0]),
        scaled_axis(-raw.rs[1]),
        (raw.lt.clamp(0.0, 1.0) * 32767.0).round() as i32,
        (raw.rt.clamp(0.0, 1.0) * 32767.0).round() as i32,
    ]
}

const INPUT_AXES: [&str; 6] = [
    "leftx",
    "lefty",
    "rightx",
    "righty",
    "lefttrigger",
    "righttrigger",
];

/// Turns polled controller snapshots into the edge-style "input" events the
/// original padmate UI consumes.  Without these the controller diagram never
/// lights up or moves when the physical pad is used.
struct InputEdges {
    buttons: Option<u16>,
    axes: [i32; 6],
    axes_ready: bool,
}

impl InputEdges {
    fn new() -> Self {
        Self {
            buttons: None,
            axes: [0; 6],
            axes_ready: false,
        }
    }

    fn reset(&mut self) {
        self.buttons = None;
        self.axes_ready = false;
    }

    fn events(&mut self, raw: &RawController, time_ns: u64) -> Vec<Value> {
        let mut events = Vec::new();
        let mask = raw.buttons;
        match self.buttons {
            None => {
                for &(bit, name) in INPUT_BUTTONS {
                    if mask & bit != 0 {
                        events.push(json!({"timeNs": time_ns, "kind": "down", "device": 0, "control": name}));
                    }
                }
            }
            Some(prev) => {
                for &(bit, name) in INPUT_BUTTONS {
                    let now = mask & bit != 0;
                    let was = prev & bit != 0;
                    if now && !was {
                        events.push(json!({"timeNs": time_ns, "kind": "down", "device": 0, "control": name}));
                    } else if was && !now {
                        events.push(json!({"timeNs": time_ns, "kind": "up", "device": 0, "control": name}));
                    }
                }
            }
        }
        self.buttons = Some(mask);

        let cur = sdl_axes(raw);
        for i in 0..INPUT_AXES.len() {
            let report = if !self.axes_ready {
                cur[i] != 0
            } else {
                let old = self.axes[i];
                let new = cur[i];
                new != old && (new == 0 || old == 0 || (new - old).abs() >= 256)
            };
            if report {
                events.push(json!({
                    "timeNs": time_ns, "kind": "axis", "device": 0,
                    "control": INPUT_AXES[i], "value": cur[i]
                }));
            }
        }
        self.axes = cur;
        self.axes_ready = true;
        events
    }
}

/// Foreground window's process image path, via QueryFullProcessImageNameW.
fn foreground_exe_path() -> Option<String> {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return None;
        }
        let mut pid: u32 = 0;
        let tid = GetWindowThreadProcessId(hwnd, &mut pid);
        if tid == 0 || pid == 0 {
            return None;
        }
        let h: HANDLE = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(h);
        if ok == 0 || len == 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

fn base_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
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

/// Whether `path` is below `dir`, case-insensitively, with separators and
/// `.`/`..` resolved.  Used to leave Windows' own shell programs out.
fn path_is_below(path: &str, dir: &str) -> bool {
    let p = path_parts(path);
    let d = path_parts(dir);
    d.len() > 0 && p.len() > d.len() && p[..d.len()] == d[..]
}

fn system_dirs() -> Vec<String> {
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

pub fn spawn(rt: &Arc<Runtime>) -> std::io::Result<JoinHandle<()>> {
    let rt = rt.clone();
    std::thread::Builder::new()
        .name("mapper".to_string())
        .stack_size(512 * 1024)
        .spawn(move || run(rt))
}

fn run(rt: Arc<Runtime>) {
    unsafe {
        timeBeginPeriod(1);
    }
    let data: PathBuf = profile::data_dir();
    let mut cfg: Config = profile::read_config(&data);
    let mut state: Value = profile::read_state(&data);
    let mut profiles: Vec<ProfileEntry> = profile::list_profiles(&data);
    let mut gen: u64 = rt.reload.load(Ordering::SeqCst);
    let mut force_reload = false;

    let own_stem = std::env::current_exe()
        .ok()
        .map(|p| profile::exe_stem(&p.to_string_lossy()))
        .unwrap_or_default();

    let mut xinput = XInput::load();
    let mut sink = WinSink;
    let mut engine: Option<Engine> = None;
    let mut current_id: Option<String> = None;
    let mut fg_path = String::new();
    let mut fg_name = String::new();
    let mut last_noted_fg = String::new();
    let system = system_dirs();
    let mut last_fg_check = 0u64;
    let mut last_status = 0u64;
    let mut last_connected = false;
    let mut last_radial = 0u64;
    let mut input_edges = InputEdges::new();
    // A profile the user picked in the UI while an app was in the foreground;
    // it lasts only while that foreground program stays the same.
    let mut forced_id: Option<String> = None;
    let mut forced_fg = String::new();

    let start = Instant::now();
    let state_path = data.join("state.json");

    loop {
        if rt.exit.load(Ordering::SeqCst) {
            if let Some(e) = engine.as_mut() {
                e.reset_session(&mut sink);
            }
            break;
        }
        let now = start.elapsed().as_millis() as u64;

        if now >= last_radial {
            last_radial = now + 250;
            let radial = profile::read_radial_config(&data);
            if let Some(e) = engine.as_mut() {
                e.set_wheel_rotation(radial.rotation);
                e.set_wheel_enabled(radial.enabled);
                e.set_wheel_modes(radial.wheel_modes());
                e.set_wheel_direct_thresholds(radial.wheel_direct_thresholds());
            }
        }

        // Pick up edits from the settings window (or external file edits via
        // the UI's reload button).
        let cur_gen = rt.reload.load(Ordering::SeqCst);
        if cur_gen != gen {
            gen = cur_gen;
            cfg = profile::read_config(&data);
            state = profile::read_state(&data);
            profiles = profile::list_profiles(&data);
            force_reload = true;
        }

        if now >= last_fg_check {
            last_fg_check = now + 120;
            let new_path = foreground_exe_path().unwrap_or_default();
            if new_path != last_noted_fg {
                last_noted_fg = new_path.clone();
                if !new_path.is_empty() {
                    rt.note_foreground(&new_path, &own_stem, &system);
                }
            }
            fg_path = new_path;
            fg_name = base_name(&fg_path).to_string();
        }
        {
            let mut want = rt.force_profile.lock().unwrap();
            match want.clone() {
                Some(id) => {
                    if forced_id.as_deref() != Some(id.as_str()) {
                        forced_id = Some(id);
                        forced_fg = fg_path.clone();
                    } else if forced_fg != fg_path {
                        *want = None;
                        forced_id = None;
                        forced_fg.clear();
                    }
                }
                None => forced_id = None,
            }
        }

        let fg_stem = profile::exe_stem(&fg_path);
        let suspended_by_fg = fg_path.is_empty()
            || fg_stem == own_stem
            || fg_stem == "lockapp"
            || fg_stem == "logonui";
        // Clicking the padmate window itself must not make the active profile
        // flip to the default (or auto-pause): use the most recent real
        // foreground program for rule selection while padmate is focused.
        // Output is still suspended by `suspended_by_fg`; shortcuts are never
        // typed into padmate's own controls.
        let recent = if !own_stem.is_empty() && fg_stem == own_stem {
            rt.recent_apps()
        } else {
            Vec::new()
        };
        let selector_path = preferred_profile_path(&fg_path, &own_stem, &recent);
        // `enabled` is per-app automatic profile selection. `mappingEnabled`
        // is the global-mapping override: when on, an unmatched app keeps
        // mapping with the default profile instead of being auto-paused.
        // Turning automatic selection off also opts out of per-app pausing.
        // Neither is the temporary pause button.
        let rule_matched = profile::pick_profile_id(&cfg, &profiles, selector_path).is_some();
        let auto_paused = is_auto_paused(&cfg, forced_id.is_some(), rule_matched);
        let active = mapping_active(rt.paused.load(Ordering::Relaxed), suspended_by_fg, auto_paused);

        // ---- profile selection ----
        let desired = desired_profile_id(
            &cfg,
            &profiles,
            &state,
            current_id.as_deref(),
            forced_id.as_deref(),
            selector_path,
        );

        if let Some(id) = desired {
            if force_reload || current_id.as_deref() != Some(id.as_str()) {
                force_reload = false;
                if let Some(entry) = profiles.iter().find(|p| p.id == id) {
                    match profile::load_json(&entry.path) {
                        Ok(value) => {
                            let rp = RuntimeProfile::from_value(&value, &cfg.function_key);
                            match engine.as_mut() {
                                Some(e) => e.set_profile(&mut sink, rp),
                                None => {
                                    let radial = profile::read_radial_config(&data);
                                    let mut created = Engine::new(rp);
                                    created.set_wheel_rotation(radial.rotation);
                                    created.set_wheel_enabled(radial.enabled);
                                    created.set_wheel_modes(radial.wheel_modes());
                                    created.set_wheel_direct_thresholds(
                                        radial.wheel_direct_thresholds(),
                                    );
                                    engine = Some(created);
                                }
                            }
                            current_id = Some(id.clone());
                            if let Ok(mut st) = rt.status.lock() {
                                st.message.clear();
                            }
                            if state.get("lastProfile").and_then(|v| v.as_str())
                                != Some(id.as_str())
                                || state.get("lastProfileSet").and_then(|v| v.as_bool())
                                    != Some(true)
                            {
                                state["lastProfile"] = json!(id);
                                state["lastProfileSet"] = json!(true);
                                let _ = profile::save_json(&state_path, &state);
                            }
                        }
                        Err(e) => {
                            // Never keep the previous app's mapping alive when
                            // the profile selected for the current app cannot
                            // be loaded.
                            if let Some(mut old) = engine.take() {
                                old.reset_session(&mut sink);
                            }
                            current_id = None;
                            if let Ok(mut st) = rt.status.lock() {
                                st.message = format!("读取配置 {id} 失败: {e}");
                            }
                        }
                    }
                }
            }
        } else {
            force_reload = false;
            // No matched profile (or no usable profile at all): release held
            // inputs and pause mapping instead of leaving the previous app's
            // engine running.
            if let Some(mut old) = engine.take() {
                old.reset_session(&mut sink);
            }
            current_id = None;
            if let Ok(mut st) = rt.status.lock() {
                st.message = format!("找不到配置文件（数据目录 {}）", data.display());
            }
        }

        // ---- controller poll + engine tick ----
        let raw = xinput.poll();
        let connected = raw.is_some();
        let now2 = start.elapsed().as_millis() as u64;
        let input_events = match raw {
            Some(r) => input_edges.events(&r, now2 * 1_000_000),
            None => {
                input_edges.reset();
                Vec::new()
            }
        };
        if !input_events.is_empty() {
            if let Ok(mut q) = rt.input_events.lock() {
                q.extend(input_events);
                let len = q.len();
                if len > 2000 {
                    q.drain(..len - 2000);
                }
            }
        }
        let raw = raw.unwrap_or_default();
        if let Some(e) = engine.as_mut() {
            if rt.release_all.swap(false, Ordering::SeqCst) {
                e.reset_session(&mut sink);
            }
            e.tick(&mut sink, &raw, now2, active && connected);
        }
        let hud = match engine.as_ref() {
            Some(e) if e.wheel_hud_open() => e.wheel_hud(),
            _ => WheelHud::default(),
        };
        if let Ok(mut slot) = rt.wheel_hud.lock() {
            if *slot != hud {
                *slot = hud;
            }
        }
        if connected != last_connected {
            last_connected = connected;
            if let Ok(mut st) = rt.status.lock() {
                st.connected = connected;
            }
        }

        if now >= last_status {
            last_status = now + 250;
            if let Ok(mut st) = rt.status.lock() {
                st.connected = connected;
                st.fg_exe = fg_name.clone();
                st.current_profile = current_id.clone().unwrap_or_default();
                st.auto_paused = auto_paused;
            }
        }

        std::thread::sleep(Duration::from_millis(if connected { 4 } else { 40 }));
    }
    drop(engine);
    unsafe {
        timeEndPeriod(1);
    }
}

/// Path used by the settings UI for the active data directory.
pub fn data_dir() -> PathBuf {
    profile::data_dir()
}

/// Pick the profile for the current foreground program.
///
/// With automatic selection on, a matching rule selects its profile and any
/// unmatched app falls back to the default profile. Whether that fallback is
/// allowed to send input is decided separately by `is_auto_paused` (global
/// mapping on, or a manually forced profile, lifts the automatic pause).
/// With automatic selection off, the current (or last manually chosen) profile
/// is kept as before.
fn desired_profile_id(
    cfg: &Config,
    profiles: &[ProfileEntry],
    state: &Value,
    current_id: Option<&str>,
    forced_id: Option<&str>,
    fg_path: &str,
) -> Option<String> {
    let exists = |id: &str| profiles.iter().any(|p| p.id == id);
    if let Some(id) = forced_id {
        return exists(id).then(|| id.to_string());
    }
    if cfg.enabled {
        if let Some(id) = profile::pick_profile_id(cfg, profiles, fg_path) {
            return Some(id);
        }
        if exists(&cfg.default_profile) {
            return Some(cfg.default_profile.clone());
        }
        return exists("default").then(|| "default".to_string());
    }
    if let Some(id) = current_id.filter(|id| exists(id)) {
        return Some(id.to_string());
    }
    if let Some(last) = state.get("lastProfile").and_then(Value::as_str) {
        if exists(last) {
            return Some(last.to_string());
        }
    }
    if exists(&cfg.default_profile) {
        return Some(cfg.default_profile.clone());
    }
    exists("default").then(|| "default".to_string())
}

/// Auto-pause applies only while automatic app switching is on, global mapping
/// is off, and no rule (nor a manual profile pick) chose a profile for the
/// current foreground program. The default profile stays selected for display.
fn is_auto_paused(cfg: &Config, forced: bool, rule_matched: bool) -> bool {
    cfg.enabled && !cfg.mapping_enabled && !forced && !rule_matched
}

fn mapping_active(paused: bool, suspended_by_fg: bool, auto_paused: bool) -> bool {
    !paused && !suspended_by_fg && !auto_paused
}

/// A program whose rules decide the profile while padmate itself has focus.
///
/// Windows has only one foreground window, so while the user is looking at
/// padmate we remember the newest non-padmate program instead. This keeps the
/// profile card on the app the user came from until they actually switch to
/// another program; focus protection still blocks all output while padmate is
/// in front.
fn preferred_profile_path<'a>(
    fg_path: &'a str,
    own_stem: &str,
    recent: &'a [RecentApp],
) -> &'a str {
    if !own_stem.is_empty() && profile::exe_stem(fg_path) == own_stem {
        recent.first().map(|a| a.path.as_str()).unwrap_or(fg_path)
    } else {
        fg_path
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find<'a>(events: &'a [Value], kind: &str, control: &str) -> Option<&'a Value> {
        events
            .iter()
            .find(|e| e["kind"] == kind && e["control"] == control)
    }

    #[test]
    fn auto_pause_only_applies_without_global_mapping_or_a_matched_rule() {
        let mut cfg = Config::default();
        assert!(!cfg.mapping_enabled);
        assert!(mapping_active(false, false, false));
        assert!(!mapping_active(true, false, false));
        assert!(!mapping_active(false, true, false));
        assert!(!mapping_active(false, false, true));

        cfg.enabled = true;
        assert!(is_auto_paused(&cfg, false, false));
        assert!(!is_auto_paused(&cfg, true, false));
        assert!(!is_auto_paused(&cfg, false, true));
        cfg.mapping_enabled = true;
        assert!(!is_auto_paused(&cfg, false, false));
        assert!(!is_auto_paused(&cfg, true, false));
        assert!(!is_auto_paused(&cfg, false, true));
        cfg.enabled = false;
        cfg.mapping_enabled = false;
        assert!(!is_auto_paused(&cfg, false, false));
    }

    #[test]
    fn padmate_foreground_uses_the_last_real_program_for_profile_selection() {
        assert_eq!(
            preferred_profile_path(
                r"C:\Programs\padmate-lite\padmate-lite.exe",
                "padmate-lite",
                &[]
            ),
            r"C:\Programs\padmate-lite\padmate-lite.exe"
        );
        let recent = [RecentApp {
            exe: "UDMPaintPRO.exe".to_string(),
            path: r"C:\Apps\UDMPaintPRO.exe".to_string(),
            elevated: false,
        }];
        assert_eq!(
            preferred_profile_path(
                r"C:\Programs\padmate-lite\padmate-lite.exe",
                "padmate-lite",
                &recent
            ),
            r"C:\Apps\UDMPaintPRO.exe"
        );
        assert_eq!(
            preferred_profile_path(r"C:\Games\my-game.exe", "padmate-lite", &recent),
            r"C:\Games\my-game.exe"
        );
    }

    #[test]
    fn input_events_report_button_edges_once() {
        let mut edges = InputEdges::new();
        let mut raw = RawController::default();
        raw.buttons = 0x1000; // A / south
        let first = edges.events(&raw, 1);
        assert!(find(&first, "down", "south").is_some());
        assert!(edges.events(&raw, 2).is_empty());

        raw.buttons = 0;
        let up = edges.events(&raw, 3);
        assert!(find(&up, "up", "south").is_some());
        assert!(find(&up, "down", "south").is_none());
        assert!(edges.events(&raw, 4).is_empty());
    }

    #[test]
    fn input_events_use_sdl_axis_names_and_units() {
        let mut edges = InputEdges::new();
        let mut raw = RawController::default();
        raw.ls = [0.5, 1.0]; // +y is up in RawController
        raw.lt = 0.5;
        let events = edges.events(&raw, 10);
        let leftx = find(&events, "axis", "leftx").expect("leftx");
        let lefty = find(&events, "axis", "lefty").expect("lefty");
        assert_eq!(leftx["value"], 16384);
        assert_eq!(lefty["value"], -32767);
        assert_eq!(find(&events, "axis", "lefttrigger").unwrap()["value"], 16384);
        assert!(find(&events, "axis", "rightx").is_none());
    }

    #[test]
    fn input_events_throttle_axis_noise_and_reset_on_reconnect() {
        let mut edges = InputEdges::new();
        let mut raw = RawController::default();
        raw.ls[0] = 0.5;
        edges.events(&raw, 1);
        assert!(edges.events(&raw, 2).is_empty());

        raw.ls[0] = 0.501; // about 33 units: below the 256 deadband
        assert!(edges.events(&raw, 3).is_empty());
        let moved = edges.events(&RawController { ls: [0.6, 0.0], ..raw }, 4);
        assert!(find(&moved, "axis", "leftx").is_some());

        edges.reset();
        raw.buttons = 0x1000;
        let reconnect = edges.events(&raw, 5);
        assert!(find(&reconnect, "down", "south").is_some());
    }

    #[test]
    fn foreground_events_flag_own_and_system_and_note_only_real_apps() {
        let rt = Runtime::new();
        let windows = vec![r"C:\Windows".to_string()];
        rt.note_foreground(r"C:\Windows\SystemApps\SearchHost.exe", "padmate-lite", &windows);
        rt.note_foreground(r"C:\Apps\padmate-lite.exe", "padmate-lite", &windows);
        rt.note_foreground(r"C:\Apps\Game.exe", "padmate-lite", &windows);
        rt.note_foreground(r"C:\Apps\Game.exe", "padmate-lite", &windows);
        rt.note_foreground(r"C:\Apps\Paint.exe", "padmate-lite", &windows);

        let events = rt.take_app_events();
        assert_eq!(events.len(), 5);
        assert_eq!(events[0]["system"], true);
        assert_eq!(events[1]["own"], true);
        assert_eq!(events[2]["own"], false);
        assert!(events[2].get("system").is_none());

        let recent = rt.recent_apps();
        assert_eq!(
            recent.iter().map(|a| a.exe.as_str()).collect::<Vec<_>>(),
            vec!["Paint.exe", "Game.exe"]
        );
        assert_eq!(recent[0].path, r"C:\Apps\Paint.exe");
        assert!(!recent[0].elevated);
    }

    #[test]
    fn recent_apps_are_bounded_to_twelve() {
        let rt = Runtime::new();
        for i in 0..14 {
            let path = format!(r"C:\Apps\App{i}.exe");
            rt.note_foreground(&path, "padmate-lite", &[]);
        }
        let recent = rt.recent_apps();
        assert_eq!(recent.len(), 12);
        assert_eq!(recent[0].exe, "App13.exe");
        assert_eq!(recent[11].exe, "App2.exe");
    }

    #[test]
    fn unmatched_apps_use_default_and_only_pause_without_global_mapping() {
        let profile = |id: &str| ProfileEntry {
            id: id.to_string(),
            path: PathBuf::from(format!("{id}.json")),
            name: id.to_string(),
        };
        let profiles = vec![profile("1"), profile("default")];
        let cfg = Config::from_value(&json!({
            "enabled": true,
            "rules": [{"exe": "UDMPaintPRO.exe", "profile": "1"}]
        }));
        let state = json!({"lastProfile": "1", "lastProfileSet": true});

        assert_eq!(
            desired_profile_id(
                &cfg,
                &profiles,
                &state,
                Some("1"),
                None,
                r"C:\Apps\UDMPaintPRO.exe",
            )
            .as_deref(),
            Some("1")
        );
        assert_eq!(
            desired_profile_id(
                &cfg,
                &profiles,
                &state,
                Some("1"),
                None,
                r"C:\Games\my-game.exe",
            )
            .as_deref(),
            Some("default")
        );
        assert!(is_auto_paused(&cfg, false, false));
        assert!(!is_auto_paused(&cfg, false, true));

        // Without a default profile there is nothing safe to fall back to.
        let only_one = vec![profile("1")];
        assert_eq!(
            desired_profile_id(
                &cfg,
                &only_one,
                &state,
                Some("1"),
                None,
                r"C:\Games\my-game.exe",
            ),
            None
        );

        // A rule whose profile was deleted is skipped; unmatched apps fall
        // back to the default profile.
        let default_only = vec![profile("default")];
        assert_eq!(
            desired_profile_id(
                &cfg,
                &default_only,
                &state,
                Some("1"),
                None,
                r"C:\Apps\UDMPaintPRO.exe",
            )
            .as_deref(),
            Some("default")
        );

        // Turning global mapping on lifts the automatic pause for unmatched
        // apps, while explicitly pausing still stops output.
        let mut global = cfg.clone();
        global.mapping_enabled = true;
        assert_eq!(
            desired_profile_id(
                &global,
                &profiles,
                &state,
                Some("1"),
                None,
                r"C:\Games\my-game.exe",
            )
            .as_deref(),
            Some("default")
        );
        assert!(!is_auto_paused(&global, false, false));
        assert!(!mapping_active(true, false, false));
        assert!(!mapping_active(false, true, false));

        // Auto-selection off keeps the current profile across apps.
        let off = Config::from_value(&json!({"enabled": false}));
        assert_eq!(
            desired_profile_id(
                &off,
                &profiles,
                &state,
                Some("1"),
                None,
                r"C:\Games\my-game.exe",
            )
            .as_deref(),
            Some("1")
        );
    }
}
