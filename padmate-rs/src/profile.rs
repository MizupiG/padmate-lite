//! padmate profile/config/state files and the wheel-layer editing helpers.
//! The JSON value itself is kept, so fields this lite app does not understand
//! (scripts, extensions, other layers) are preserved when the UI saves.

use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::SystemTime;

pub const CONTROLS: [&str; 36] = [
    "south",
    "east",
    "west",
    "north",
    "leftshoulder",
    "rightshoulder",
    "lt",
    "rt",
    "back",
    "start",
    "leftstick",
    "rightstick",
    "dpad.up",
    "dpad.down",
    "dpad.left",
    "dpad.right",
    "ls.up",
    "ls.down",
    "ls.left",
    "ls.right",
    "ls.upleft",
    "ls.upright",
    "ls.downleft",
    "ls.downright",
    "ls.cw",
    "ls.ccw",
    "rs.up",
    "rs.down",
    "rs.left",
    "rs.right",
    "rs.upleft",
    "rs.upright",
    "rs.downleft",
    "rs.downright",
    "rs.cw",
    "rs.ccw",
];

pub const BUTTON_CONTROLS: [&str; 16] = [
    "south",
    "east",
    "west",
    "north",
    "leftshoulder",
    "rightshoulder",
    "lt",
    "rt",
    "back",
    "start",
    "leftstick",
    "rightstick",
    "dpad.up",
    "dpad.down",
    "dpad.left",
    "dpad.right",
];

pub const WHEEL_DIRS: [&str; 4] = ["up", "down", "left", "right"];
pub const WHEEL_DIAGONAL_DIRS: [&str; 4] = ["upleft", "upright", "downleft", "downright"];

/// Frosted-glass treatment for the native radial menu. The two options follow
/// the light frosted and smoky frosted effect mockups; both remove the outer
/// shadow and use a stronger blurred backdrop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RadialMaterial {
    Light,
    Dark,
}

impl RadialMaterial {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }
}

/// How transparent the acrylic tint may be, as a percentage. The upper bound
/// keeps the card visible even over very bright or very dark backgrounds.
pub const RADIAL_TRANSPARENCY_MIN: f64 = 0.0;
pub const RADIAL_TRANSPARENCY_MAX: f64 = 92.0;
pub const RADIAL_TRANSPARENCY_DEFAULT: f64 = 69.0;

/// Direct-push trigger range as a fraction of the stick's full travel.
pub const WHEEL_DIRECT_THRESHOLD_MIN: f64 = 0.3;
pub const WHEEL_DIRECT_THRESHOLD_MAX: f64 = 1.0;
pub const WHEEL_DIRECT_THRESHOLD_DEFAULT: f64 = 0.8;

/// How one stick is allowed to open the radial menu.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WheelSideMode {
    #[default]
    Function,
    Direct,
    Off,
}

impl WheelSideMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Function => "function",
            Self::Direct => "direct",
            Self::Off => "off",
        }
    }

    pub fn parse(value: Option<&str>) -> Self {
        match value {
            Some("direct") => Self::Direct,
            Some("off") => Self::Off,
            _ => Self::Function,
        }
    }
}

/// Visual settings for the native radial menu. Stored separately from
/// config.json so saving a profile/config from the original renderer never
/// drops these options.
#[derive(Clone, Debug, PartialEq)]
pub struct RadialConfig {
    /// Whether holding the function key opens the radial menu. When off the
    /// function key behaves like any other physical control.
    pub enabled: bool,
    /// Horizontal position of the menu inside the primary work area, as a
    /// fraction of the available travel (0 = left edge, 1 = right edge).
    pub x: f64,
    /// Vertical position, as a fraction of the available travel
    /// (0 = top edge, 1 = bottom edge). The default (0.5, 0.5) is centred.
    pub y: f64,
    /// Clockwise controller rotation in degrees. While the radial menu is
    /// open, stick readings are rotated by this amount so pushing "up" still
    /// selects the top slot when the controller is held turned sideways.
    pub rotation: i32,
    /// Scale of the radial menu relative to its 312x340 logical design.
    pub size: f64,
    /// Frosted-glass material: "light" (the default) or "dark".
    pub material: RadialMaterial,
    /// Acrylic tint transparency in percent (higher = more see-through).
    pub transparency: f64,
    /// How the left and right sticks open their own wheels.
    pub left_mode: WheelSideMode,
    pub right_mode: WheelSideMode,
    /// How far a direct-push stick must travel before its wheel opens.
    pub left_direct_threshold: f64,
    pub right_direct_threshold: f64,
}

impl Default for RadialConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            x: 0.5,
            y: 0.5,
            rotation: 0,
            size: 0.7,
            material: RadialMaterial::Light,
            transparency: RADIAL_TRANSPARENCY_DEFAULT,
            left_mode: WheelSideMode::Function,
            right_mode: WheelSideMode::Function,
            left_direct_threshold: WHEEL_DIRECT_THRESHOLD_DEFAULT,
            right_direct_threshold: WHEEL_DIRECT_THRESHOLD_DEFAULT,
        }
    }
}

impl RadialConfig {
    pub fn from_value(v: &Value) -> Self {
        let mut cfg = Self::default();
        if let Some(enabled) = v.get("enabled").and_then(|x| x.as_bool()) {
            cfg.enabled = enabled;
        }
        if let Some(x) = v.get("x").and_then(|x| x.as_f64()) {
            if x.is_finite() {
                cfg.x = x.clamp(0.0, 1.0);
            }
        }
        if let Some(y) = v.get("y").and_then(|x| x.as_f64()) {
            if y.is_finite() {
                cfg.y = y.clamp(0.0, 1.0);
            }
        }
        if let Some(r) = v.get("rotation").and_then(|x| x.as_i64()) {
            cfg.rotation = r.rem_euclid(360) as i32;
        }
        if let Some(size) = v.get("size").and_then(|x| x.as_f64()) {
            if size.is_finite() {
                cfg.size = size.clamp(0.6, 1.5);
            }
        }
        if let Some(material) = v.get("material").and_then(|x| x.as_str()) {
            cfg.material = match material {
                "dark" => RadialMaterial::Dark,
                "light" => RadialMaterial::Light,
                _ => cfg.material,
            };
        }
        if let Some(transparency) = v.get("transparency").and_then(|x| x.as_f64()) {
            if transparency.is_finite() {
                cfg.transparency =
                    transparency.clamp(RADIAL_TRANSPARENCY_MIN, RADIAL_TRANSPARENCY_MAX);
            }
        }
        cfg.left_mode =
            WheelSideMode::parse(v.get("leftMode").and_then(Value::as_str));
        cfg.right_mode =
            WheelSideMode::parse(v.get("rightMode").and_then(Value::as_str));
        if let Some(t) = v.get("leftDirectThreshold").and_then(|x| x.as_f64()) {
            if t.is_finite() {
                cfg.left_direct_threshold =
                    t.clamp(WHEEL_DIRECT_THRESHOLD_MIN, WHEEL_DIRECT_THRESHOLD_MAX);
            }
        }
        if let Some(t) = v.get("rightDirectThreshold").and_then(|x| x.as_f64()) {
            if t.is_finite() {
                cfg.right_direct_threshold =
                    t.clamp(WHEEL_DIRECT_THRESHOLD_MIN, WHEEL_DIRECT_THRESHOLD_MAX);
            }
        }
        cfg
    }

    pub fn to_json(&self) -> Value {
        json!({
            "enabled": self.enabled,
            "x": self.x,
            "y": self.y,
            "rotation": self.rotation,
            "size": self.size,
            "material": self.material.as_str(),
            "transparency": self.transparency,
            "leftMode": self.left_mode.as_str(),
            "rightMode": self.right_mode.as_str(),
            "leftDirectThreshold": self.left_direct_threshold,
            "rightDirectThreshold": self.right_direct_threshold,
        })
    }

    pub fn wheel_modes(&self) -> [WheelSideMode; 2] {
        [self.left_mode, self.right_mode]
    }

    pub fn wheel_direct_thresholds(&self) -> [f64; 2] {
        [self.left_direct_threshold, self.right_direct_threshold]
    }
}

pub fn radial_path(data: &Path) -> PathBuf {
    data.join("radial.json")
}

pub fn read_radial_config(data: &Path) -> RadialConfig {
    std::fs::read_to_string(radial_path(data))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .map(|v| RadialConfig::from_value(&v))
        .unwrap_or_default()
}

pub fn write_radial_config(data: &Path, cfg: &RadialConfig) -> std::io::Result<()> {
    std::fs::create_dir_all(data)?;
    std::fs::write(
        radial_path(data),
        serde_json::to_string_pretty(&cfg.to_json()).unwrap_or_default(),
    )
}

pub fn control_label(control: &str) -> &'static str {
    match control {
        "south" => "A",
        "east" => "B",
        "west" => "X",
        "north" => "Y",
        "leftshoulder" => "LB",
        "rightshoulder" => "RB",
        "lt" => "LT",
        "rt" => "RT",
        "back" => "View",
        "start" => "Menu",
        "leftstick" => "LS 按下",
        "rightstick" => "RS 按下",
        "dpad.up" => "方向键 ↑",
        "dpad.down" => "方向键 ↓",
        "dpad.left" => "方向键 ←",
        "dpad.right" => "方向键 →",
        "ls.up" => "左摇杆 ↑",
        "ls.down" => "左摇杆 ↓",
        "ls.left" => "左摇杆 ←",
        "ls.right" => "左摇杆 →",
        "ls.upleft" => "左摇杆 ↖",
        "ls.upright" => "左摇杆 ↗",
        "ls.downleft" => "左摇杆 ↙",
        "ls.downright" => "左摇杆 ↘",
        "ls.cw" => "左摇杆 顺时针",
        "ls.ccw" => "左摇杆 逆时针",
        "rs.up" => "右摇杆 ↑",
        "rs.down" => "右摇杆 ↓",
        "rs.left" => "右摇杆 ←",
        "rs.right" => "右摇杆 →",
        "rs.upleft" => "右摇杆 ↖",
        "rs.upright" => "右摇杆 ↗",
        "rs.downleft" => "右摇杆 ↙",
        "rs.downright" => "右摇杆 ↘",
        "rs.cw" => "右摇杆 顺时针",
        "rs.ccw" => "右摇杆 逆时针",
        _ => "未知控件",
    }
}

pub fn stick_of_direction(control: &str) -> Option<&'static str> {
    if control.starts_with("ls.") {
        Some("ls")
    } else if control.starts_with("rs.") {
        Some("rs")
    } else {
        None
    }
}

pub fn wheel_layer_name(stick: &str) -> String {
    format!("__wheel_{stick}")
}

pub fn is_wheel_layer(name: &str) -> bool {
    name == "__wheel_ls" || name == "__wheel_rs"
}

pub fn wheel_control_name(stick: &str, dir: &str) -> String {
    format!("{stick}.{dir}")
}

/// Small helper: look up a nested object's string field.
pub fn str_at<'a>(value: &'a Value, path: &[&str]) -> Option<&'a str> {
    let mut cur = value;
    for part in path {
        cur = cur.get(*part)?;
    }
    cur.as_str()
}

pub fn layer_binding<'a>(profile: &'a Value, layer: &str, control: &str) -> Option<&'a Value> {
    profile
        .get("layers")?
        .get(layer)?
        .get(control)
        .filter(|v| v.is_object())
}

fn ensure_layer<'a>(profile: &'a mut Value, layer: &str) -> &'a mut Map<String, Value> {
    if !profile.get("layers").map(|v| v.is_object()).unwrap_or(false) {
        profile["layers"] = json!({});
    }
    let layers = profile["layers"].as_object_mut().expect("layers object");
    layers
        .entry(layer.to_string())
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .expect("layer object")
}

/// Set (or replace) one binding. The Value has to be an object.
pub fn set_binding_raw(profile: &mut Value, layer: &str, control: &str, binding: Value) {
    ensure_layer(profile, layer).insert(control.to_string(), binding);
}

pub fn set_binding(profile: &mut Value, layer: &str, control: &str, binding: Value) {
    if binding.as_object().map(|o| o.is_empty()).unwrap_or(true) {
        remove_binding(profile, layer, control);
    } else {
        set_binding_raw(profile, layer, control, binding);
    }
}

pub fn remove_binding(profile: &mut Value, layer: &str, control: &str) {
    if let Some(layers) = profile.get_mut("layers").and_then(|v| v.as_object_mut()) {
        if let Some(map) = layers.get_mut(layer).and_then(|v| v.as_object_mut()) {
            map.remove(control);
            if map.is_empty() && layer != "base" {
                layers.remove(layer);
            }
        }
    }
}

fn opens_wheel(binding: &Value, layer: &str) -> bool {
    let hold = &binding["hold"];
    hold.get("type").and_then(|v| v.as_str()) == Some("layer")
        && hold.get("layer").and_then(|v| v.as_str()) == Some(layer)
        && hold.get("op").and_then(|v| v.as_str()) == Some("hold")
}

/// The control whose long press opens a stick's wheel, if any.
pub fn wheel_trigger(profile: &Value, stick: &str) -> Option<String> {
    let layer = wheel_layer_name(stick);
    let base = profile.get("layers")?.get("base")?.as_object()?;
    for (control, binding) in base {
        if control == "color" {
            continue;
        }
        if opens_wheel(binding, &layer) {
            return Some(control.clone());
        }
    }
    None
}

/// Drop the old per-control wheel triggers on both sticks. The function-key
/// wheel replaces them: saving from the wheel page should leave no other
/// button silently opening the same radial layer.
pub fn detach_wheel_triggers(profile: &mut Value) {
    for stick in ["ls", "rs"] {
        if let Some(trigger) = wheel_trigger(profile, stick) {
            remove_wheel_trigger_from(profile, &trigger);
        }
    }
}

pub fn wheel_shortcut(profile: &Value, stick: &str, dir: &str) -> String {
    let layer = wheel_layer_name(stick);
    let control = wheel_control_name(stick, dir);
    if let Some(binding) = layer_binding(profile, &layer, &control) {
        let press = &binding["press"];
        if press.get("type").and_then(|v| v.as_str()) == Some("keys") {
            if let Some(keys) = press.get("keys").and_then(|v| v.as_str()) {
                return keys.to_string();
            }
        }
    }
    String::new()
}

/// Optional custom name shown in the radial menu instead of the raw chord.
pub fn wheel_label(profile: &Value, stick: &str, dir: &str) -> String {
    let layer = wheel_layer_name(stick);
    let control = wheel_control_name(stick, dir);
    layer_binding(profile, &layer, &control)
        .and_then(|binding| binding.get("label"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string()
}

/// Give a configured wheel direction a display name. Empty text removes the
/// name and lets the HUD fall back to the shortcut. A direction without a
/// shortcut cannot carry a name: labels must never make an empty, blocked
/// slot look configured (that would also switch the HUD to eight sectors).
pub fn set_wheel_label(profile: &mut Value, stick: &str, dir: &str, label: &str) {
    let label = label.trim();
    let layer = wheel_layer_name(stick);
    let control = wheel_control_name(stick, dir);
    if label.is_empty() {
        // Clearing is allowed even for a stale block in old data.
        if let Some(binding) = profile
            .get_mut("layers")
            .and_then(|l| l.get_mut(&layer))
            .and_then(|l| l.get_mut(&control))
            .and_then(|b| b.as_object_mut())
        {
            binding.remove("label");
        }
        return;
    }
    if wheel_shortcut(profile, stick, dir).is_empty() {
        return;
    }
    let Some(binding) = profile
        .get_mut("layers")
        .and_then(|l| l.get_mut(&layer))
        .and_then(|l| l.get_mut(&control))
        .and_then(|b| b.as_object_mut())
    else {
        return;
    };
    binding.insert("label".into(), json!(label));
}

fn remove_wheel_trigger_from(profile: &mut Value, control: &str) {
    let mut empty = false;
    if let Some(base) = profile
        .get_mut("layers")
        .and_then(|l| l.get_mut("base"))
        .and_then(|v| v.as_object_mut())
    {
        if let Some(binding) = base.get_mut(control).and_then(|v| v.as_object_mut()) {
            binding.remove("hold");
            empty = binding.is_empty();
        }
        if empty {
            base.remove(control);
        }
    }
}

fn drop_empty_wheel_layer(profile: &mut Value, stick: &str) {
    let layer = wheel_layer_name(stick);
    if profile.get("layers").and_then(|l| l.get(&layer)).is_none() {
        return;
    }
    if !WHEEL_DIRS
        .iter()
        .chain(WHEEL_DIAGONAL_DIRS.iter())
        .any(|dir| !wheel_shortcut(profile, stick, dir).is_empty())
    {
        if let Some(layers) = profile.get_mut("layers").and_then(|v| v.as_object_mut()) {
            layers.remove(&layer);
        }
    }
}

fn ensure_wheel_layer(profile: &mut Value, stick: &str) {
    let layer = wheel_layer_name(stick);
    let entries = ensure_layer(profile, &layer);
    for dir in WHEEL_DIRS.iter().chain(WHEEL_DIAGONAL_DIRS.iter()) {
        let control = wheel_control_name(stick, dir);
        if !entries.contains_key(&control) {
            entries.insert(control, json!({ "block": true }));
        }
    }
}

/// Point a stick's wheel at a control (None removes the trigger). Other
/// gestures on the trigger's base binding are preserved; the wheel owns the
/// stick's eight directions and blocks any it leaves empty.
pub fn set_wheel_trigger(profile: &mut Value, stick: &str, control: Option<&str>) {
    let layer = wheel_layer_name(stick);
    if let Some(existing) = wheel_trigger(profile, stick) {
        remove_wheel_trigger_from(profile, &existing);
        drop_empty_wheel_layer(profile, stick);
    }
    let Some(control) = control.filter(|c| !c.is_empty()) else {
        return;
    };
    if control == "guide" {
        return;
    }
    let other = if stick == "ls" { "rs" } else { "ls" };
    if wheel_trigger(profile, other).as_deref() == Some(control) {
        remove_wheel_trigger_from(profile, control);
        drop_empty_wheel_layer(profile, other);
    }
    let mut binding = layer_binding(profile, "base", control)
        .cloned()
        .unwrap_or_else(|| json!({}));
    if !binding.is_object() {
        binding = json!({});
    }
    binding["hold"] = json!({"type": "layer", "layer": layer, "op": "hold"});
    set_binding_raw(profile, "base", control, binding);
    ensure_wheel_layer(profile, stick);
}

/// Write one direction of a wheel (empty chord clears it). A cleared
/// direction becomes {block:true}. With no shortcuts left, the layer and its
/// trigger's hold action are removed.
pub fn set_wheel_shortcut(profile: &mut Value, stick: &str, dir: &str, chord: &str) {
    let layer = wheel_layer_name(stick);
    let control = wheel_control_name(stick, dir);
    if chord.is_empty() {
        if wheel_shortcut(profile, stick, dir).is_empty() {
            return;
        }
        set_binding_raw(profile, &layer, &control, json!({"block": true}));
    } else {
        // Replacing a chord keeps the user's custom name.
        let label = wheel_label(profile, stick, dir);
        let mut binding = json!({"press": {"type": "keys", "keys": chord, "mode": "tap"}});
        if !label.is_empty() {
            binding["label"] = json!(label);
        }
        set_binding_raw(profile, &layer, &control, binding);
        ensure_wheel_layer(profile, stick);
    }
    let has_shortcut = WHEEL_DIRS
        .iter()
        .chain(WHEEL_DIAGONAL_DIRS.iter())
        .any(|d| !wheel_shortcut(profile, stick, d).is_empty());
    if !has_shortcut {
        if let Some(trigger) = wheel_trigger(profile, stick) {
            remove_wheel_trigger_from(profile, &trigger);
        }
        if let Some(layers) = profile.get_mut("layers").and_then(|v| v.as_object_mut()) {
            layers.remove(&layer);
        }
    }
}

#[derive(Clone, Debug)]
pub struct Rule {
    pub exe: String,
    pub profile: String,
    pub enabled: bool,
}

#[derive(Clone, Debug)]
pub struct Config {
    pub enabled: bool,
    /// Whether any profile is allowed to send input at all. This is a master
    /// switch separate from profile auto-switching (`enabled`) and from the
    /// temporary pause in the tray/top bar. It defaults to off on purpose.
    pub mapping_enabled: bool,
    pub default_profile: String,
    pub function_key: String,
    pub rules: Vec<Rule>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: false,
            mapping_enabled: false,
            default_profile: "default".to_string(),
            function_key: "start".to_string(),
            rules: Vec::new(),
        }
    }
}

impl Config {
    pub fn from_value(v: &Value) -> Self {
        let mut cfg = Config::default();
        if let Some(b) = v.get("enabled").and_then(|x| x.as_bool()) {
            cfg.enabled = b;
        }
        if let Some(b) = v.get("mappingEnabled").and_then(|x| x.as_bool()) {
            cfg.mapping_enabled = b;
        }
        // padmate 1.2 retired defaultProfile: applications no rule binds always
        // use the fixed "default" profile (ADR-0008). Keep our field fixed too.
        cfg.default_profile = "default".to_string();
        if let Some(s) = v.get("functionKey").and_then(|x| x.as_str()) {
            cfg.function_key = s.to_string();
        }
        if let Some(rules) = v.get("rules").and_then(|x| x.as_array()) {
            for r in rules {
                let exe = r.get("exe").and_then(|x| x.as_str()).unwrap_or("");
                let profile = r.get("profile").and_then(|x| x.as_str()).unwrap_or("");
                if !exe.is_empty() && !profile.is_empty() {
                    cfg.rules.push(Rule {
                        exe: exe.to_string(),
                        profile: profile.to_string(),
                        enabled: r
                            .get("enabled")
                            .and_then(|x| x.as_bool())
                            .unwrap_or(true),
                    });
                }
            }
        }
        cfg
    }
}

fn normalize_path(s: &str) -> String {
    s.replace('\\', "/").to_ascii_lowercase()
}

/// padmate's Select: in file order, the first enabled rule whose exe matches
/// wins; a bare file name matches the exe base name, a path matches the whole
/// normalized path. With automatic selection on, an application no rule binds
/// returns None: the caller pauses mapping instead of borrowing another app's
/// profile (or an unrequested default). Disabled automatic selection also
/// returns None; the caller keeps its current profile in that case.
pub fn exe_matches(pattern: &str, exe_path: &str) -> bool {
    if exe_path.is_empty() || pattern.is_empty() {
        return false;
    }
    let pat = normalize_path(pattern);
    let exe = normalize_path(exe_path);
    if !pat.contains('/') {
        exe.rsplit('/').next() == Some(pat.as_str())
    } else {
        pat == exe
    }
}

pub fn pick_profile_id(
    cfg: &Config,
    profiles: &[ProfileEntry],
    exe_path: &str,
) -> Option<String> {
    if !cfg.enabled {
        return None;
    }
    let exists = |id: &str| profiles.iter().any(|p| p.id == id);
    for rule in &cfg.rules {
        if rule.enabled && exe_matches(&rule.exe, exe_path) && exists(&rule.profile) {
            return Some(rule.profile.clone());
        }
    }
    None
}

fn normalize_exe(exe: &str) -> String {
    exe.rsplit(['\\', '/']).next().unwrap_or(exe).to_ascii_lowercase()
}

pub fn exe_stem(exe: &str) -> String {
    let n = normalize_exe(exe);
    n.strip_suffix(".exe").unwrap_or(&n).to_string()
}

#[derive(Clone, Copy, Debug)]
pub struct Timing {
    pub tap_press_ms: u64,
    pub tap_gap_ms: u64,
    pub multi_tap_ms: u64,
    pub repeat_delay_ms: u64,
    pub hold_ms: u64,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            tap_press_ms: 20,
            tap_gap_ms: 20,
            multi_tap_ms: 220,
            repeat_delay_ms: 350,
            hold_ms: 250,
        }
    }
}

pub fn timing_from_value(v: &Value) -> Timing {
    let mut t = Timing::default();
    if let Some(tv) = v.get("timing").and_then(|x| x.as_object()) {
        let get = |k: &str| tv.get(k).and_then(|x| x.as_u64());
        if let Some(x) = get("tapPressMs") {
            t.tap_press_ms = x;
        }
        if let Some(x) = get("tapGapMs") {
            t.tap_gap_ms = x;
        }
        if let Some(x) = get("multiTapMs") {
            t.multi_tap_ms = x;
        }
        if let Some(x) = get("repeatDelayMs") {
            t.repeat_delay_ms = x;
        }
        if let Some(x) = get("holdMs") {
            t.hold_ms = x;
        }
    }
    t
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StickMode {
    Standard,
    EightWay,
    FourWay,
    FourWayDiagonal,
    Knob,
}

impl StickMode {
    pub fn from_value(v: &str) -> Self {
        match v {
            "eightWay" => StickMode::EightWay,
            "fourWay" => StickMode::FourWay,
            "fourWayDiagonal" => StickMode::FourWayDiagonal,
            "knob" => StickMode::Knob,
            // The pointer-moving stick was never implemented by the lite
            // engine. Old profiles that selected it fall back to the useful
            // four-way direction mapping instead of becoming dead controls.
            "mouse" => StickMode::FourWay,
            _ => StickMode::Standard,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct AnalogInfo {
    pub mode: StickMode,
    pub knob_step_deg: f64,
    pub direction_threshold: f64,
    pub deadzone: f64,
    pub saturation: f64,
    pub diagonal_width: f64,
    pub hysteresis_deg: f64,
}

pub fn analog_info(profile: &Value, stick: &str) -> AnalogInfo {
    let def = AnalogInfo {
        mode: StickMode::Standard,
        knob_step_deg: 30.0,
        direction_threshold: 0.30,
        deadzone: 0.15,
        saturation: 0.95,
        diagonal_width: 45.0,
        hysteresis_deg: 8.0,
    };
    let Some(a) = profile.get("analog").and_then(|a| a.get(stick)) else {
        return def;
    };
    let mode = a
        .get("mode")
        .and_then(|m| m.as_str())
        .map(StickMode::from_value)
        .unwrap_or(def.mode);
    AnalogInfo {
        mode,
        knob_step_deg: a
            .get("knobStepDeg")
            .and_then(|x| x.as_f64())
            .unwrap_or(def.knob_step_deg),
        direction_threshold: a
            .get("directionThreshold")
            .and_then(|x| x.as_f64())
            .unwrap_or(def.direction_threshold),
        deadzone: a
            .get("deadzone")
            .and_then(|x| x.as_f64())
            .unwrap_or(def.deadzone),
        saturation: a
            .get("saturation")
            .and_then(|x| x.as_f64())
            .unwrap_or(def.saturation),
        diagonal_width: a
            .get("diagonalWidth")
            .and_then(|x| x.as_f64())
            .unwrap_or(def.diagonal_width),
        hysteresis_deg: a
            .get("hysteresisDeg")
            .and_then(|x| x.as_f64())
            .unwrap_or(def.hysteresis_deg),
    }
}

/// Force a stick's analog mode to fourWay, preserving the other analog fields.
pub fn set_stick_four_way(profile: &mut Value, stick: &str) {
    if !profile.get("analog").map(|a| a.is_object()).unwrap_or(false) {
        profile["analog"] = json!({});
    }
    let analog = profile["analog"].as_object_mut().expect("analog object");
    let stick_entry = analog
        .entry(stick.to_string())
        .or_insert_with(|| json!({}));
    if let Some(obj) = stick_entry.as_object_mut() {
        obj.insert("mode".to_string(), json!("fourWay"));
    }
}

#[derive(Clone, Debug)]
pub struct ProfileEntry {
    pub id: String,
    pub path: PathBuf,
    pub name: String,
}

/// User data files copied from the shared padmate data dir on first run.
const MIGRATED_DATA: [&str; 8] = [
    "config.json",
    "state.json",
    "radial.json",
    "language.json",
    "profiles",
    "bundled.json",
    "macros",
    "scripts",
];

fn has_padmate_data(dir: &Path) -> bool {
    MIGRATED_DATA.iter().any(|name| dir.join(name).exists())
}

fn copy_missing_dir(src: &Path, dst: &Path) -> std::io::Result<()> {
    // Never overwrite anything already in the installation folder.
    if dst.exists() {
        return Ok(());
    }
    if src.is_dir() {
        std::fs::create_dir_all(dst)?;
        for entry in std::fs::read_dir(src)? {
            let entry = entry?;
            copy_missing_dir(&entry.path(), &dst.join(entry.file_name()))?;
        }
    } else {
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(src, dst)?;
    }
    Ok(())
}

fn ensure_default_config(dir: &Path) {
    let path = dir.join("config.json");
    if path.exists() {
        return;
    }
    let _ = std::fs::create_dir_all(dir);
    // Auto-switching profiles is opt-in now. A fresh install (or one whose
    // config was deleted) starts with a real config.json next to the exe.
    let _ = std::fs::write(&path, "{\n  \"enabled\": false\n}\n");
}

const DEFAULT_PROFILE_JSON: &str = "{\n  \"schemaVersion\": 1,\n  \"name\": \"默认\",\n  \"layers\": {\n    \"base\": {}\n  }\n}\n";

/// padmate's fixed `default` profile, used for apps that no rule selects.
/// The upstream app creates it on first run; without it an auto-switching
/// profile can only fall back to whatever profile happened to be active last,
/// leaking that app's shortcuts into unrelated apps and games.
fn ensure_default_profile(dir: &Path) -> std::io::Result<()> {
    let path = dir.join("profiles").join("default").join("profile.json");
    if path.is_file() || dir.join("bundled.json").is_file() {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, DEFAULT_PROFILE_JSON)
}

/// Prepare `dir` as the user data dir: on first use, copy the user data from
/// padmate's shared `%APPDATA%\padmate` folder, then make sure config.json
/// exists. Browser cache and logs are deliberately not copied; the language
/// file from the old `ui\language.json` location moves beside the exe.
fn prepare_data_dir_with_legacy(dir: &Path, legacy: Option<&Path>) {
    if let Some(legacy) = legacy {
        if dir != legacy && !has_padmate_data(dir) && has_padmate_data(legacy) {
            if let Ok(entries) = std::fs::read_dir(legacy) {
                for entry in entries.flatten() {
                    let name = entry.file_name();
                    if matches!(
                        name.to_string_lossy().as_ref(),
                        "webview" | "logs" | "startup" | "ui"
                    ) {
                        continue;
                    }
                    let _ = copy_missing_dir(&entry.path(), &dir.join(name));
                }
            }
            let old_language = legacy.join("ui").join("language.json");
            let language = dir.join("language.json");
            if old_language.is_file() && !language.exists() {
                let _ = std::fs::copy(&old_language, &language);
            }
        }
    }
    ensure_default_config(dir);
    let _ = ensure_default_profile(dir);
}

/// The lite app keeps its own data beside the executable, so cleaning or
/// removing the original padmate (which uses `%APPDATA%\padmate`) does not
/// take padmate lite's profiles or settings with it. `PADMATE_DATA_DIR`
/// remains an explicit override for development and tests.
pub fn data_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("PADMATE_DATA_DIR") {
        let dir = PathBuf::from(d);
        ensure_default_config(&dir);
        let _ = ensure_default_profile(&dir);
        return dir;
    }
    static DATA_DIR: OnceLock<PathBuf> = OnceLock::new();
    DATA_DIR
        .get_or_init(|| {
            let dir = std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(Path::to_path_buf))
                .unwrap_or_else(|| PathBuf::from("."));
            let legacy = std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("padmate"));
            prepare_data_dir_with_legacy(&dir, legacy.as_deref());
            dir
        })
        .clone()
}

pub fn profiles_dir() -> PathBuf {
    data_dir().join("profiles")
}

pub fn list_profiles(data: &Path) -> Vec<ProfileEntry> {
    // A library that only has profiles for specific apps still needs the
    // fixed default that unmatched foreground programs select.
    let _ = ensure_default_profile(data);
    let mut out = Vec::new();
    let dir = data.join("profiles");
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            let path = e.path().join("profile.json");
            if path.is_file() {
                let id = e.file_name().to_string_lossy().to_string();
                let name = std::fs::read_to_string(&path)
                    .ok()
                    .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                    .and_then(|v| v.get("name").and_then(|n| n.as_str()).map(String::from))
                    .unwrap_or_else(|| id.clone());
                out.push(ProfileEntry { id, path, name });
            }
        }
    }
    let bundled = data.join("bundled.json");
    // The real padmate data dir has both profiles/default/profile.json and a
    // 20-byte bundled.json (a built-in fallback template). Prefer the real
    // profile; only fall back to the bundled one when no default exists.
    if bundled.is_file() && !out.iter().any(|p| p.id == "default") {
        let name = std::fs::read_to_string(&bundled)
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .and_then(|v| v.get("name").and_then(|n| n.as_str()).map(String::from))
            .unwrap_or_else(|| "默认配置".to_string());
        out.push(ProfileEntry {
            id: "default".to_string(),
            path: bundled,
            name,
        });
    }
    out.sort_by(|a, b| {
        let ka = if a.id == "default" { 0 } else { 1 };
        let kb = if b.id == "default" { 0 } else { 1 };
        ka.cmp(&kb).then_with(|| a.id.cmp(&b.id))
    });
    out
}

pub fn load_json(path: &Path) -> Result<Value, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("读取 {} 失败: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("解析 {} 失败: {e}", path.display()))
}

pub fn read_config(data: &Path) -> Config {
    match load_json(&data.join("config.json")) {
        Ok(v) => Config::from_value(&v),
        Err(_) => Config::default(),
    }
}

pub fn read_state(data: &Path) -> Value {
    load_json(&data.join("state.json")).unwrap_or_else(|_| json!({}))
}

pub fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Atomic-ish save: write a temp file next to the profile, then replace.
pub fn save_json(path: &Path, value: &Value) -> Result<(), String> {
    let parent = path.parent().ok_or_else(|| "无父目录".to_string())?;
    std::fs::create_dir_all(parent).map_err(|e| format!("创建目录失败: {e}"))?;
    let text = serde_json::to_string_pretty(value).map_err(|e| format!("序列化失败: {e}"))?;
    let tmp = parent.join(format!(
        ".{}.tmp",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("profile.json")
    ));
    std::fs::write(&tmp, text.as_bytes()).map_err(|e| format!("写入失败: {e}"))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("保存 {} 失败: {e}", path.display())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wheel_trigger_and_shortcuts_round_trip() {
        let mut p = json!({"layers": {"base": {"rightshoulder": {"press": {"type": "keys", "keys": "Space"}}}}});
        set_wheel_trigger(&mut p, "ls", Some("rightshoulder"));
        assert_eq!(wheel_trigger(&p, "ls").as_deref(), Some("rightshoulder"));
        assert_eq!(p["layers"]["__wheel_ls"]["ls.up"]["block"], json!(true));
        assert_eq!(p["layers"]["__wheel_ls"]["ls.downright"]["block"], json!(true));
        set_wheel_shortcut(&mut p, "ls", "up", "LCtrl+Z");
        assert_eq!(wheel_shortcut(&p, "ls", "up"), "LCtrl+Z");
        assert_eq!(p["layers"]["base"]["rightshoulder"]["hold"]["layer"], "__wheel_ls");
        set_wheel_shortcut(&mut p, "ls", "up", "Space");
        assert_eq!(wheel_shortcut(&p, "ls", "up"), "Space");
        set_wheel_shortcut(&mut p, "ls", "up", "");
        assert!(p["layers"].get("__wheel_ls").is_none());
        assert!(p["layers"]["base"]["rightshoulder"].get("hold").is_none());
        assert_eq!(p["layers"]["base"]["rightshoulder"]["press"]["keys"], "Space");
    }

    #[test]
    fn wheel_trigger_moves_between_sticks() {
        let mut p = json!({"layers": {"base": {"south": {}}}});
        set_wheel_trigger(&mut p, "ls", Some("south"));
        set_wheel_trigger(&mut p, "rs", Some("south"));
        assert_eq!(wheel_trigger(&p, "ls"), None);
        assert_eq!(wheel_trigger(&p, "rs").as_deref(), Some("south"));
        assert!(p["layers"].get("__wheel_ls").is_none());
        assert!(p["layers"].get("__wheel_rs").is_some());
    }

    #[test]
    fn wheel_labels_round_trip_and_follow_shortcut_lifetime() {
        let mut p = json!({"layers": {"base": {}}});
        // A name without a shortcut is ignored.
        set_wheel_label(&mut p, "ls", "up", "撤销");
        assert!(p["layers"].get("__wheel_ls").is_none());
        set_wheel_shortcut(&mut p, "ls", "up", "LCtrl+Z");
        set_wheel_label(&mut p, "ls", "up", "  撤销  ");
        assert_eq!(wheel_label(&p, "ls", "up"), "撤销");
        assert_eq!(wheel_label(&p, "ls", "down"), "");
        // Changing the chord preserves the name; clearing it drops both.
        set_wheel_shortcut(&mut p, "ls", "up", "Space");
        assert_eq!(wheel_shortcut(&p, "ls", "up"), "Space");
        assert_eq!(wheel_label(&p, "ls", "up"), "撤销");
        set_wheel_label(&mut p, "ls", "up", "");
        assert_eq!(wheel_label(&p, "ls", "up"), "");
        assert_eq!(p["layers"]["__wheel_ls"]["ls.up"].get("label"), None);
        set_wheel_label(&mut p, "ls", "up", "撤销");
        set_wheel_shortcut(&mut p, "ls", "up", "");
        assert!(p["layers"].get("__wheel_ls").is_none());
    }

    #[test]
    fn wheel_layer_with_shortcuts_survives_trigger_move() {
        // Mirrors wheel.ts: moving the trigger only drops a layer that has no
        // shortcuts left; a configured wheel keeps its layer (detached).
        let mut p = json!({"layers": {"base": {"south": {}}}});
        set_wheel_trigger(&mut p, "ls", Some("south"));
        set_wheel_shortcut(&mut p, "ls", "up", "A");
        set_wheel_trigger(&mut p, "rs", Some("south"));
        assert_eq!(wheel_trigger(&p, "ls"), None);
        assert_eq!(wheel_trigger(&p, "rs").as_deref(), Some("south"));
        assert!(p["layers"].get("__wheel_ls").is_some());
        assert_eq!(wheel_shortcut(&p, "ls", "up"), "A");
    }

    #[test]
    fn detach_wheel_triggers_removes_both_sticks_and_keeps_other_gestures() {
        let mut p = json!({"layers": {"base": {
            "south": {"hold": {"type": "layer", "layer": "__wheel_ls", "op": "hold"}},
            "east": {"press": {"type": "keys", "keys": "B"}, "label": "keep"},
            "rt": {"hold": {"type": "layer", "layer": "__wheel_rs", "op": "hold"}}
        }}});
        set_wheel_trigger(&mut p, "ls", Some("south"));
        set_wheel_trigger(&mut p, "rs", Some("rt"));
        detach_wheel_triggers(&mut p);
        assert!(p["layers"]["base"].get("south").is_none());
        assert_eq!(p["layers"]["base"]["rt"]["hold"], json!(null));
        assert_eq!(p["layers"]["base"]["east"]["press"]["keys"], "B");
        assert_eq!(p["layers"]["base"]["east"]["label"], "keep");
        // A detached layer with shortcuts remains usable by holding functionKey.
        assert!(p["layers"]["__wheel_ls"]["ls.up"]["block"].is_boolean());
        assert!(p["layers"]["__wheel_rs"]["rs.up"]["block"].is_boolean());
    }

    #[test]
    fn pick_rule_first_enabled_match() {
        let cfg = Config::from_value(&json!({"enabled": true, "rules": [
            {"exe": "a.exe", "profile": "one", "enabled": false},
            {"exe": "A.exe", "profile": "two"},
            {"exe": "a.exe", "profile": "three"}
        ]}));
        let profiles = vec![
            ProfileEntry { id: "default".into(), path: PathBuf::new(), name: "d".into() },
            ProfileEntry { id: "one".into(), path: PathBuf::new(), name: "o".into() },
            ProfileEntry { id: "two".into(), path: PathBuf::new(), name: "t".into() },
            ProfileEntry { id: "three".into(), path: PathBuf::new(), name: "h".into() },
        ];
        assert_eq!(
            pick_profile_id(&cfg, &profiles, r"D:\Apps\A.EXE").as_deref(),
            Some("two")
        );
        assert_eq!(
            pick_profile_id(&cfg, &profiles, r"C:\Windows\other.exe").as_deref(),
            None
        );
    }

    #[test]
    fn pick_path_rule_and_disabled_selection() {
        let cfg = Config::from_value(&json!({"enabled": true, "rules": [
            {"exe": r"D:\B\A.exe", "profile": "one"},
            {"exe": "A.exe", "profile": "two"}
        ]}));
        let profiles = vec![
            ProfileEntry { id: "default".into(), path: PathBuf::new(), name: "d".into() },
            ProfileEntry { id: "one".into(), path: PathBuf::new(), name: "o".into() },
            ProfileEntry { id: "two".into(), path: PathBuf::new(), name: "t".into() },
        ];
        assert_eq!(pick_profile_id(&cfg, &profiles, r"d:\b\a.exe").as_deref(), Some("one"));
        assert_eq!(pick_profile_id(&cfg, &profiles, r"D:\C\A.exe").as_deref(), Some("two"));
        let off = Config::from_value(&json!({"enabled": false}));
        assert_eq!(pick_profile_id(&off, &profiles, r"D:\b\a.exe"), None);
    }

    #[test]
    fn radial_size_clamps_and_roundtrips() {
        let cfg = RadialConfig::from_value(&json!({"x": 2.0, "y": -1.0, "rotation": -90, "size": 2.4}));
        assert_eq!(cfg.x, 1.0);
        assert_eq!(cfg.y, 0.0);
        assert_eq!(cfg.rotation, 270);
        assert_eq!(cfg.size, 1.5);
        let small = RadialConfig::from_value(&json!({"size": 0.1}));
        assert_eq!(small.size, 0.6);
        let defaults = RadialConfig::from_value(&json!({}));
        assert!((defaults.size - 0.7).abs() < 1e-9);
        assert!(defaults.enabled);
        let disabled = RadialConfig::from_value(&json!({"enabled": false}));
        assert!(!disabled.enabled);
        assert!(!RadialConfig::from_value(&disabled.to_json()).enabled);
        assert_eq!(RadialConfig::from_value(&defaults.to_json()), defaults);
        assert_eq!(defaults.material, RadialMaterial::Light);
        let dark = RadialConfig::from_value(&json!({"material": "dark"}));
        assert_eq!(dark.material, RadialMaterial::Dark);
        assert_eq!(RadialConfig::from_value(&dark.to_json()), dark);
        assert_eq!(
            RadialConfig::from_value(&json!({"material": "unknown"})).material,
            RadialMaterial::Light
        );
        assert_eq!(defaults.transparency, RADIAL_TRANSPARENCY_DEFAULT);
        assert_eq!(defaults.left_mode, WheelSideMode::Function);
        assert_eq!(defaults.right_mode, WheelSideMode::Function);
        let direct = RadialConfig::from_value(&json!({"leftMode": "direct", "rightMode": "off"}));
        assert_eq!(direct.left_mode, WheelSideMode::Direct);
        assert_eq!(direct.right_mode, WheelSideMode::Off);
        assert_eq!(direct.wheel_modes(), [WheelSideMode::Direct, WheelSideMode::Off]);
        assert_eq!(RadialConfig::from_value(&direct.to_json()), direct);
        let unknown = RadialConfig::from_value(&json!({"leftMode": "bogus"}));
        assert_eq!(unknown.left_mode, WheelSideMode::Function);
        assert_eq!(
            RadialConfig::from_value(&json!({"transparency": 99.0})).transparency,
            RADIAL_TRANSPARENCY_MAX
        );
        assert_eq!(
            RadialConfig::from_value(&json!({"transparency": -4.0})).transparency,
            RADIAL_TRANSPARENCY_MIN
        );
        let clearer = RadialConfig::from_value(&json!({"transparency": 42.0}));
        assert_eq!(clearer.transparency, 42.0);
        assert_eq!(
            RadialConfig::from_value(&clearer.to_json()).transparency,
            42.0
        );
        assert_eq!(defaults.left_direct_threshold, 0.8);
        assert_eq!(defaults.right_direct_threshold, 0.8);
        assert_eq!(defaults.wheel_direct_thresholds(), [0.8, 0.8]);
        assert_eq!(
            RadialConfig::from_value(&json!({"leftDirectThreshold": 2.0}))
                .left_direct_threshold,
            1.0
        );
        assert_eq!(
            RadialConfig::from_value(&json!({"rightDirectThreshold": 0.1}))
                .right_direct_threshold,
            0.3
        );
        let tuned = RadialConfig::from_value(
            &json!({"leftDirectThreshold": 0.55, "rightDirectThreshold": 0.9}),
        );
        assert_eq!(tuned.wheel_direct_thresholds(), [0.55, 0.9]);
        let back = RadialConfig::from_value(&tuned.to_json());
        assert_eq!(back.wheel_direct_thresholds(), [0.55, 0.9]);
    }

    #[test]
    fn mouse_stick_mode_reads_as_four_way() {
        assert_eq!(StickMode::from_value("mouse"), StickMode::FourWay);
        assert_eq!(StickMode::from_value("knob"), StickMode::Knob);
        assert!(!Config::default().enabled);
        assert!(!Config::from_value(&json!({})).enabled);
        assert!(Config::from_value(&json!({"enabled": true})).enabled);
        assert!(!Config::default().mapping_enabled);
        assert!(!Config::from_value(&json!({})).mapping_enabled);
        assert!(Config::from_value(&json!({"mappingEnabled": true})).mapping_enabled);
        assert!(!Config::from_value(&json!({"mappingEnabled": false})).mapping_enabled);
    }

    fn temp_data_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "padmate-profile-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn first_run_migrates_old_data_but_not_caches() {
        let root = temp_data_dir("migrate");
        let legacy = root.join("legacy");
        let target = root.join("install");
        std::fs::create_dir_all(legacy.join("profiles").join("1")).unwrap();
        std::fs::create_dir_all(legacy.join("ui")).unwrap();
        std::fs::create_dir_all(legacy.join("webview")).unwrap();
        std::fs::create_dir_all(legacy.join("logs")).unwrap();
        std::fs::create_dir_all(legacy.join("macros")).unwrap();
        std::fs::create_dir_all(target.join("ui")).unwrap();
        std::fs::write(legacy.join("config.json"), "{\"enabled\":true}\n").unwrap();
        std::fs::write(legacy.join("profiles/1/profile.json"), "{\"name\":\"1\"}").unwrap();
        std::fs::write(legacy.join("ui/language.json"), "{\"language\":\"en\"}").unwrap();
        std::fs::write(legacy.join("webview/cache.bin"), b"cache").unwrap();
        std::fs::write(legacy.join("logs/padmated.log"), b"log").unwrap();
        std::fs::write(legacy.join("macros/a.js"), "// macro").unwrap();
        std::fs::write(target.join("ui/index.html"), "installer ui").unwrap();

        prepare_data_dir_with_legacy(&target, Some(&legacy));

        assert_eq!(
            std::fs::read_to_string(target.join("config.json")).unwrap(),
            "{\"enabled\":true}\n"
        );
        assert!(target.join("profiles/1/profile.json").is_file());
        assert!(target.join("profiles/default/profile.json").is_file());
        assert!(target.join("macros/a.js").is_file());
        assert!(target.join("language.json").is_file());
        assert!(!target.join("webview").exists());
        assert!(!target.join("logs").exists());
        assert_eq!(
            std::fs::read_to_string(target.join("ui/index.html")).unwrap(),
            "installer ui"
        );

        // A later run never overwrites edits made inside the installation.
        std::fs::write(target.join("config.json"), "{\"enabled\":false}\n").unwrap();
        prepare_data_dir_with_legacy(&target, Some(&legacy));
        assert_eq!(
            std::fs::read_to_string(target.join("config.json")).unwrap(),
            "{\"enabled\":false}\n"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn fresh_install_gets_a_disabled_default_config() {
        let root = temp_data_dir("fresh");
        let target = root.join("install");
        std::fs::create_dir_all(&target).unwrap();

        prepare_data_dir_with_legacy(&target, None);

        let cfg = read_config(&target);
        assert!(!cfg.enabled);
        assert!(target.join("config.json").is_file());
        assert!(target.join("profiles/default/profile.json").is_file());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn unmatched_apps_pause_instead_of_borrowing_a_profile() {
        let root = temp_data_dir("unmatched");
        let target = root.join("install");
        std::fs::create_dir_all(target.join("profiles/1")).unwrap();
        std::fs::write(target.join("profiles/1/profile.json"), "{\"name\":\"1\"}").unwrap();
        let cfg = Config::from_value(&json!({
            "enabled": true,
            "rules": [{"exe": "UDMPaintPRO.exe", "profile": "1"}]
        }));

        prepare_data_dir_with_legacy(&target, None);
        let profiles = list_profiles(&target);

        assert!(profiles.iter().any(|p| p.id == "default"));
        assert_eq!(
            pick_profile_id(&cfg, &profiles, r"D:\Apps\UDMPaintPRO.exe").as_deref(),
            Some("1")
        );
        assert_eq!(
            pick_profile_id(&cfg, &profiles, r"C:\Games\game.exe").as_deref(),
            None
        );
        let default = load_json(&target.join("profiles/default/profile.json")).unwrap();
        assert_eq!(default["schemaVersion"], 1);
        assert!(default["layers"]["base"].is_object());

        // Never replace a default the user has already customised.
        std::fs::write(
            target.join("profiles/default/profile.json"),
            "{\"name\":\"我的默认\",\"layers\":{\"base\":{}}}",
        )
        .unwrap();
        ensure_default_profile(&target).unwrap();
        let after = load_json(&target.join("profiles/default/profile.json")).unwrap();
        assert_eq!(after["name"], "我的默认");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn existing_install_data_wins_over_legacy_copy() {
        let root = temp_data_dir("existing");
        let legacy = root.join("legacy");
        let target = root.join("install");
        std::fs::create_dir_all(&legacy).unwrap();
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(legacy.join("config.json"), "{\"enabled\":true}\n").unwrap();
        std::fs::write(target.join("config.json"), "{\"enabled\":false}\n").unwrap();

        prepare_data_dir_with_legacy(&target, Some(&legacy));

        assert_eq!(
            std::fs::read_to_string(target.join("config.json")).unwrap(),
            "{\"enabled\":false}\n"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
