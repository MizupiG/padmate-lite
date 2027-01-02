//! The mapping engine: gesture state machine, layer stack, function set and
//! analog direction/knob processing. It is pure Rust: it only sees a
//! RawController snapshot and a millisecond clock, so tests need no Windows.

use crate::keys::{default_mode, Chord, KeyMode};
use crate::output::{Output, RawSink};
use crate::profile::{
    control_label, AnalogInfo, StickMode, Timing, WheelSideMode, CONTROLS,
    WHEEL_DIAGONAL_DIRS, WHEEL_DIRECT_THRESHOLD_DEFAULT, WHEEL_DIRECT_THRESHOLD_MAX,
    WHEEL_DIRECT_THRESHOLD_MIN,
};
use serde_json::Value;
use std::collections::HashMap;

pub const N: usize = 36;

/// Parsed form of a padmate profile, ready for per-frame lookups.
#[derive(Clone)]
pub struct RuntimeProfile {
    pub name: String,
    pub timing: Timing,
    pub analog: [AnalogInfo; 2],
    pub base: HashMap<String, Binding>,
    pub common: HashMap<String, Binding>,
    pub function_set: HashMap<String, Binding>,
    pub layers: HashMap<String, HashMap<String, Binding>>,
    pub function_key: String,
    pub function_idx: Option<usize>,
    pub warnings: Vec<String>,
}

impl RuntimeProfile {
    pub fn from_value(value: &Value, function_key: &str) -> Self {
        let timing = crate::profile::timing_from_value(value);
        let analog = [
            crate::profile::analog_info(value, "ls"),
            crate::profile::analog_info(value, "rs"),
        ];
        let layers_val = value.get("layers").and_then(|x| x.as_object());
        let base = parse_map(layers_val.and_then(|m| m.get("base")));
        let common = match value.get("common") {
            Some(c) if c.is_object() => parse_map(Some(c)),
            _ => parse_map(layers_val.and_then(|m| m.get("common"))),
        };
        let mut layers = HashMap::new();
        if let Some(map) = layers_val {
            for (name, layer) in map {
                if name == "base" || name == "common" {
                    continue;
                }
                layers.insert(name.clone(), parse_map(Some(layer)));
            }
        }
        let function_set = parse_map(value.get("functionSet"));
        let function_idx = CONTROLS.iter().position(|c| *c == function_key);
        let mut warnings = Vec::new();
        let mut check = |bindings: &HashMap<String, Binding>, place: &str| {
            for (control, b) in bindings {
            for action in [b.press.as_ref(), b.tap.as_ref(), b.hold.as_ref()]
                .into_iter()
                .flatten()
            {
                    if let Action::Unsupported(what) = action {
                        warnings.push(format!("{place}/{control}: 不支持的动作 {what}"));
                    }
                }
            }
        };
        check(&base, "base");
        check(&function_set, "functionSet");
        for (name, layer) in &layers {
            check(layer, name);
        }
        let name = value
            .get("name")
            .and_then(|x| x.as_str())
            .unwrap_or("default")
            .to_string();
        Self {
            name,
            timing,
            analog,
            base,
            common,
            function_set,
            layers,
            function_key: function_key.to_string(),
            function_idx,
            warnings,
        }
    }
}

/// Physical controller snapshot. Sticks are -1..1 with +y = up; triggers 0..1.
#[derive(Clone, Copy, Debug, Default)]
pub struct RawController {
    pub buttons: u16,
    pub lt: f32,
    pub rt: f32,
    pub ls: [f32; 2],
    pub rs: [f32; 2],
}

pub const XI_DPAD_UP: u16 = 0x0001;
pub const XI_DPAD_DOWN: u16 = 0x0002;
pub const XI_DPAD_LEFT: u16 = 0x0004;
pub const XI_DPAD_RIGHT: u16 = 0x0008;
pub const XI_START: u16 = 0x0010;
pub const XI_BACK: u16 = 0x0020;
pub const XI_LEFT_THUMB: u16 = 0x0040;
pub const XI_RIGHT_THUMB: u16 = 0x0080;
pub const XI_LEFT_SHOULDER: u16 = 0x0100;
pub const XI_RIGHT_SHOULDER: u16 = 0x0200;
pub const XI_A: u16 = 0x1000;
pub const XI_B: u16 = 0x2000;
pub const XI_X: u16 = 0x4000;
pub const XI_Y: u16 = 0x8000;

#[derive(Clone, Debug)]
pub struct KeysAction {
    pub chords: Vec<Chord>,
    /// None means the padmate default: modifiers-only / Space / mouse => hold.
    pub mode: Option<KeyMode>,
    /// A key list is a quick sequence: every chord is tapped in order. Like
    /// padmate, a sequence is always a tap and never holds its keys down.
    pub sequence: bool,
    pub raw: String,
}

impl KeysAction {
    pub fn effective_mode(&self, chord: &Chord) -> KeyMode {
        if self.sequence {
            KeyMode::Tap
        } else {
            self.mode.unwrap_or_else(|| default_mode(chord))
        }
    }
}

#[derive(Clone, Debug)]
pub enum Action {
    Keys(KeysAction),
    Layer { layer: String, op: Op },
    Unsupported(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Press,
    Hold,
}

#[derive(Clone, Debug, Default)]
pub struct Binding {
    pub block: bool,
    pub press: Option<Action>,
    /// Action for a short press: runs on release when the control was released
    /// before the hold threshold. When a binding has both tap and hold, the
    /// hold is committed after holdMs; otherwise hold starts on the down edge,
    /// matching padmate's gesture state machine.
    pub tap: Option<Action>,
    pub hold: Option<Action>,
    pub label: String,
}

/// One stick's shortcut slots, ready to paint in the radial HUD. The order is
/// the engine's direction order: up, down, left, right, up-left, up-right,
/// down-left, down-right.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WheelStickHud {
    pub open: bool,
    /// True when this side opens by pushing the stick. The HUD can then show
    /// the function-key cancel hint.
    pub direct: bool,
    pub dirs: [bool; 8],
    pub labels: [String; 8],
}

/// Snapshot of the radial menu while a function key or a wheel layer is open.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WheelHud {
    pub open: bool,
    pub function_label: String,
    pub sticks: [WheelStickHud; 2],
}

/// If `idx` is one of the eight direction controls of a stick, return
/// `(stick, direction)`.
fn wheel_dir_of(idx: usize) -> Option<(usize, usize)> {
    match idx {
        16..=23 => Some((0, idx - 16)),
        26..=33 => Some((1, idx - 26)),
        _ => None,
    }
}

const WHEEL_DIR_NAMES: [&str; 8] = [
    "up",
    "down",
    "left",
    "right",
    "upleft",
    "upright",
    "downleft",
    "downright",
];

fn wheel_layer_name(which: usize) -> &'static str {
    if which == 0 {
        "__wheel_ls"
    } else {
        "__wheel_rs"
    }
}

fn wheel_binding_has_action(binding: &Binding) -> bool {
    binding.press.is_some() || binding.tap.is_some() || binding.hold.is_some()
}

/// Whether a stick has at least one real key shortcut in its wheel layer.
/// Direct mode uses this to leave an unconfigured wheel as ordinary mapping.
fn wheel_has_shortcuts(rt: &RuntimeProfile, which: usize) -> bool {
    let Some(layer) = rt.layers.get(wheel_layer_name(which)) else {
        return false;
    };
    let stick = if which == 0 { "ls" } else { "rs" };
    WHEEL_DIR_NAMES.iter().any(|dir| {
        let key = format!("{stick}.{dir}");
        let Some(binding) = layer.get(&key) else {
            return false;
        };
        [binding.press.as_ref(), binding.tap.as_ref(), binding.hold.as_ref()]
            .into_iter()
            .flatten()
            .any(|action| matches!(action, Action::Keys(keys) if !keys.chords.is_empty()))
    })
}

fn wheel_has_diagonal(rt: &RuntimeProfile, which: usize) -> bool {
    let Some(layer) = rt.layers.get(wheel_layer_name(which)) else {
        return false;
    };
    let stick = if which == 0 { "ls" } else { "rs" };
    WHEEL_DIAGONAL_DIRS.iter().any(|dir| {
        layer
            .get(&format!("{stick}.{dir}"))
            .is_some_and(wheel_binding_has_action)
    })
}

fn parse_action(v: &Value) -> Option<Action> {
    if !v.is_object() {
        return None;
    }
    let ty = v.get("type").and_then(|x| x.as_str()).unwrap_or("");
    match ty {
        "keys" => {
            let keys = &v["keys"];
            let mut chords = Vec::new();
            let mut raw = String::new();
            let mut unsupported = false;
            let mut sequence = false;
            if let Some(s) = keys.as_str() {
                raw = s.to_string();
                match crate::keys::parse_chord(s) {
                    Ok(c) => chords.push(c),
                    Err(_) => unsupported = true,
                }
            } else if let Some(items) = keys.as_array() {
                // padmate's quick sequence: each entry is a complete chord,
                // tapped one after another. The original project only allows
                // tap mode for these, which `effective_mode` enforces.
                let mut parts = Vec::with_capacity(items.len());
                for item in items {
                    let Some(text) = item.as_str() else {
                        unsupported = true;
                        break;
                    };
                    match crate::keys::parse_chord(text) {
                        Ok(chord) => {
                            chords.push(chord);
                            parts.push(text.trim().to_string());
                        }
                        Err(_) => {
                            unsupported = true;
                            break;
                        }
                    }
                }
                sequence = true;
                raw = parts.join(", ");
            }
            let mode = match v.get("mode").and_then(|x| x.as_str()) {
                Some("tap") => Some(KeyMode::Tap),
                Some("hold") => Some(KeyMode::Hold),
                _ => None,
            };
            if unsupported || chords.is_empty() {
                Some(Action::Unsupported(format!("keys:{raw}")))
            } else {
                Some(Action::Keys(KeysAction {
                    chords,
                    mode,
                    sequence,
                    raw: raw.clone(),
                }))
            }
        }
        "layer" => {
            let layer = v.get("layer").and_then(|x| x.as_str()).unwrap_or("").to_string();
            let op = if v.get("op").and_then(|x| x.as_str()) == Some("hold") {
                Op::Hold
            } else {
                Op::Press
            };
            Some(Action::Layer { layer, op })
        }
        other => Some(Action::Unsupported(other.to_string())),
    }
}

impl Binding {
    pub fn from_value(v: &Value) -> Self {
        let mut b = Binding::default();
        if !v.is_object() {
            return b;
        }
        b.block = v.get("block").and_then(|x| x.as_bool()).unwrap_or(false);
        b.label = v.get("label").and_then(|x| x.as_str()).unwrap_or("").to_string();
        if let Some(p) = v.get("press") {
            b.press = parse_action(p);
        }
        if let Some(t) = v.get("tap") {
            b.tap = parse_action(t);
        }
        if let Some(h) = v.get("hold") {
            b.hold = parse_action(h);
        }
        b
    }
}

fn parse_map(v: Option<&Value>) -> HashMap<String, Binding> {
    let mut out = HashMap::new();
    if let Some(map) = v.and_then(|x| x.as_object()) {
        for (control, binding) in map {
            if control == "color" {
                continue;
            }
            if binding.is_object() {
                out.insert(control.clone(), Binding::from_value(binding));
            }
        }
    }
    out
}

/// Summary shown in the flat list UI.
#[derive(Clone, Debug, Default)]
pub struct FlatBinding {
    pub keys: String,
    pub mode: Option<KeyMode>,
    pub unsupported: bool,
    pub label: String,
}

/// Parse the press action of a raw binding for display in the flat list.
pub fn flat_binding(binding: Option<&Value>, _timing: &Timing) -> FlatBinding {
    let Some(v) = binding else {
        return FlatBinding::default();
    };
    let mut out = FlatBinding::default();
    out.label = v.get("label").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let parsed = Binding::from_value(v);
    if let Some(action) = parsed.press.as_ref().or(parsed.tap.as_ref()).or(parsed.hold.as_ref()) {
        match action {
            Action::Keys(ka) => {
                if let Some(c) = ka.chords.first() {
                    out.mode = Some(ka.effective_mode(c));
                }
                out.keys = ka.raw.clone();
            }
            Action::Layer { layer, .. } => {
                out.keys = format!("层:{layer}");
            }
            Action::Unsupported(_) => {
                out.unsupported = true;
                out.keys = "不支持的映射".to_string();
            }
        }
    }
    out
}

#[derive(Clone)]
struct LayerEntry {
    layer: String,
    owner: usize,
    /// true = opened by the owner's hold gesture, false = its press gesture.
    from_hold: bool,
}

#[derive(Clone, Default)]
struct Gesture {
    press_held: Option<Chord>,
    press_layer: bool,
    /// Tap action waiting for release. Cleared when a pending hold commits.
    tap_pending: Option<Action>,
    hold_pending: Option<(u64, Action)>,
    hold_held: Option<Chord>,
    hold_layer: bool,
}

#[derive(Clone, Copy, Default)]
struct StickRuntime {
    /// Direction indices [up,down,left,right,upleft,upright,downleft,downright]
    /// of the last evaluation, kept for angle hysteresis.
    dirs: [bool; 8],
    knob_on: bool,
    knob_ref: f64,
    knob_ticks: i32,
    knob_next: u64,
}

pub struct Engine {
    pub profile: RuntimeProfile,
    pub output: Output,
    prev: [bool; N],
    gestures: [Gesture; N],
    layers: Vec<LayerEntry>,
    sticks: [StickRuntime; 2],
    trigger_on: [bool; 2],
    function_held: bool,
    /// Whether the function key was held on the previous tick. Releasing it
    /// fires the chosen wheel direction and closes the menu.
    function_was_held: bool,
    /// Physical function-key state on the previous tick, used to detect a
    /// fresh press that cancels an already-open Direct-mode wheel.
    function_key_was_down: bool,
    /// Direction index selected while the function key holds the wheel open.
    wheel_choice: [Option<usize>; 2],
    /// Stick that claimed the current function-key hold. The other stick is
    /// ignored until the menu closes, so both sticks cannot fire at once.
    wheel_stick: Option<usize>,
    /// True after a radial slot fired; the rest of this function-key hold is
    /// ignored until the key is released and pressed again.
    wheel_closed: bool,
    /// Clockwise controller rotation in degrees, applied to wheel readings.
    wheel_rotation: i32,
    /// When false, the function key is an ordinary control and the radial
    /// layers/HUD are never opened.
    wheel_enabled: bool,
    /// Per-stick opener: function key, direct stick push, or disabled.
    wheel_modes: [WheelSideMode; 2],
    /// Sticks whose directions are currently owned by a wheel layer.
    wheel_controls: [bool; 2],
    /// A stick currently pushed open in Direct mode.
    direct_active: [bool; 2],
    /// Direction latched by a Direct-mode stick once it reaches its trigger
    /// travel; still fired when the stick returns to centre.
    direct_choice: [Option<usize>; 2],
    /// Direct-mode sticks that were cancelled with the function key. They
    /// stay captured until centred so the wheel cannot reopen immediately.
    direct_cancelled: [bool; 2],
    /// True while the current function-key hold is consumed by a cancel.
    /// Releasing the key clears it; until then neither wheel can open.
    wheel_cancel_hold: bool,
    /// Per-stick travel needed to arm a Direct-mode choice.
    wheel_direct_thresholds: [f64; 2],
    suspended: bool,
}

fn slot_action(binding: &Binding, slot: Slot) -> Option<&Action> {
    match slot {
        Slot::Press => binding.press.as_ref(),
        Slot::Tap => binding.tap.as_ref(),
        Slot::Hold => binding.hold.as_ref(),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Slot {
    Press,
    Tap,
    Hold,
}

fn lookup<'a>(
    rt: &'a RuntimeProfile,
    layers: &[LayerEntry],
    wheel_controls: &[bool; 2],
    control: &str,
    slot: Slot,
) -> Option<&'a Action> {
    // A wheel takes over only the direction controls of the stick that owns
    // it in this tick. A wheel layer defines all eight directions (empty ones
    // as {block:true}), so a missing entry is blocked too.
    let wheel_layer = if control.starts_with("ls.") {
        wheel_controls[0].then_some("__wheel_ls")
    } else if control.starts_with("rs.") {
        wheel_controls[1].then_some("__wheel_rs")
    } else {
        None
    };
    if let Some(layer) = wheel_layer {
        return rt
            .layers
            .get(layer)
            .and_then(|map| map.get(control))
            .and_then(|binding| slot_action(binding, slot));
    }
    for entry in layers.iter().rev() {
        // The old per-stick trigger layers are inert. Only the modes above
        // may open a wheel.
        if entry.layer == "__wheel_ls" || entry.layer == "__wheel_rs" {
            continue;
        }
        if let Some(map) = rt.layers.get(&entry.layer) {
            if let Some(b) = map.get(control) {
                return slot_action(b, slot);
            }
        }
    }
    if let Some(b) = rt.base.get(control) {
        return slot_action(b, slot);
    }
    if let Some(b) = rt.common.get(control) {
        return slot_action(b, slot);
    }
    None
}

#[derive(Clone, Copy, Default)]
struct StickReading {
    angle: f64,
    active: bool,
}

fn angle_distance(a: f64, b: f64) -> f64 {
    let d = (a - b).abs() % 360.0;
    d.min(360.0 - d)
}

fn angle_delta(from: f64, to: f64) -> f64 {
    let mut d = (to - from) - 360.0 * ((to - from) / 360.0).round();
    if d <= -180.0 {
        d += 360.0;
    }
    d
}

fn direction_center(d: &[bool; 8]) -> Option<f64> {
    let pairs: [[usize; 2]; 4] = [[0, 3], [1, 3], [1, 2], [0, 2]];
    let centers = [45.0f64, 135.0, 225.0, 315.0];
    for (i, pair) in pairs.iter().enumerate() {
        if d[pair[0]] && d[pair[1]] {
            return Some(centers[i]);
        }
    }
    let card_centers = [0.0f64, 180.0, 270.0, 90.0];
    for i in 0..4 {
        if d[i] {
            return Some(card_centers[i]);
        }
    }
    let diag_centers = [315.0f64, 45.0, 225.0, 135.0];
    for i in 0..4 {
        if d[i + 4] {
            return Some(diag_centers[i]);
        }
    }
    None
}

fn standard_diagonal(d: &[bool; 8]) -> bool {
    (d[0] && d[3]) || (d[1] && d[3]) || (d[1] && d[2]) || (d[0] && d[2])
}

fn read_stick(axes: [f32; 2], a: &AnalogInfo) -> StickReading {
    let x = axes[0] as f64;
    let y = axes[1] as f64;
    let mag = (x * x + y * y).sqrt();
    if mag <= a.deadzone {
        return StickReading::default();
    }
    let sat = a.saturation.max(a.deadzone + 1e-6);
    let clamped = mag.min(sat);
    let norm = (clamped - a.deadzone) / (sat - a.deadzone);
    let active = norm >= a.direction_threshold;
    if !active {
        return StickReading::default();
    }
    let mut angle = x.atan2(y).to_degrees();
    if angle < 0.0 {
        angle += 360.0;
    }
    StickReading { angle, active }
}

/// Normalised travel (0 at the deadzone, 1 at saturation). Used only to arm a
/// Direct-mode wheel choice; ordinary direction math keeps using read_stick().
fn stick_travel(axes: [f32; 2], a: &AnalogInfo) -> f64 {
    let x = axes[0] as f64;
    let y = axes[1] as f64;
    let mag = (x * x + y * y).sqrt();
    if mag <= a.deadzone {
        return 0.0;
    }
    let sat = a.saturation.max(a.deadzone + 1e-6);
    ((mag.min(sat) - a.deadzone) / (sat - a.deadzone)).clamp(0.0, 1.0)
}

fn directions_for(a: &AnalogInfo, rd: &StickReading, prev: &mut [bool; 8]) -> [bool; 8] {
    let mut want = [false; 8];
    if !rd.active || a.mode == StickMode::Knob {
        *prev = want;
        return want;
    }
    let angle = rd.angle;
    let raw_card = (((angle + 45.0) / 90.0).floor() as i32).rem_euclid(4) as usize;
    let card = [0usize, 3, 1, 2][raw_card];
    let diag = ((angle / 90.0).floor() as i32).rem_euclid(4) as usize;
    let diag_ctl = [5usize, 7, 6, 4][diag];
    let pair = [[0usize, 3], [1, 3], [1, 2], [0, 2]][diag];
    let near_diag = angle_distance(angle, diag as f64 * 90.0 + 45.0) <= a.diagonal_width / 2.0;
    if near_diag {
        match a.mode {
            StickMode::FourWayDiagonal | StickMode::EightWay => want[diag_ctl] = true,
            StickMode::Standard => {
                want[pair[0]] = true;
                want[pair[1]] = true;
            }
            _ => want[card] = true,
        }
    } else {
        match a.mode {
            StickMode::FourWayDiagonal => want[diag_ctl] = true,
            _ => want[card] = true,
        }
    }
    if a.hysteresis_deg > 0.0 && !same_dirs(prev, &want) {
        if let Some(center) = direction_center(prev) {
            let sector = match a.mode {
                StickMode::Standard => {
                    if standard_diagonal(prev) {
                        a.diagonal_width / 2.0
                    } else {
                        (90.0 - a.diagonal_width) / 2.0
                    }
                }
                StickMode::EightWay | StickMode::FourWayDiagonal => 22.5,
                _ => 45.0,
            };
            if angle_distance(angle, center) <= sector + a.hysteresis_deg {
                want = *prev;
            }
        }
    }
    *prev = want;
    want
}

fn same_dirs(a: &[bool; 8], b: &[bool; 8]) -> bool {
    a == b
}

impl Engine {
    pub fn new(profile: RuntimeProfile) -> Self {
        Self {
            profile,
            output: Output::new(),
            prev: [false; N],
            gestures: std::array::from_fn(|_| Gesture::default()),
            layers: Vec::new(),
            sticks: [StickRuntime::default(); 2],
            trigger_on: [false; 2],
            function_held: false,
            function_was_held: false,
            function_key_was_down: false,
            wheel_choice: [None; 2],
            wheel_stick: None,
            wheel_closed: false,
            wheel_rotation: 0,
            wheel_enabled: true,
            wheel_modes: [WheelSideMode::Function; 2],
            wheel_controls: [false; 2],
            direct_active: [false; 2],
            direct_choice: [None; 2],
            direct_cancelled: [false; 2],
            wheel_cancel_hold: false,
            wheel_direct_thresholds: [WHEEL_DIRECT_THRESHOLD_DEFAULT; 2],
            suspended: false,
        }
    }

    /// Replace the active profile. Every key/layer held under the old profile
    /// is released first. The previous physical-control snapshot is kept so a
    /// control still held across the switch does not fire again.
    pub fn set_profile<S: RawSink + ?Sized>(&mut self, sink: &mut S, profile: RuntimeProfile) {
        self.reset_session(sink);
        self.profile = profile;
    }

    pub fn reset_session<S: RawSink + ?Sized>(&mut self, sink: &mut S) {
        for i in 0..N {
            let g = std::mem::take(&mut self.gestures[i]);
            if let Some(chord) = g.press_held {
                self.output.release_chord(sink, &chord);
            }
            if let Some(chord) = g.hold_held {
                self.output.release_chord(sink, &chord);
            }
        }
        self.layers.clear();
        for s in &mut self.sticks {
            s.knob_on = false;
            s.knob_ref = 0.0;
            s.knob_ticks = 0;
            s.knob_next = 0;
            s.dirs = [false; 8];
        }
        self.wheel_choice = [None; 2];
        self.wheel_stick = None;
        self.wheel_controls = [false; 2];
        self.direct_active = [false; 2];
        self.direct_choice = [None; 2];
        self.function_was_held = false;
        self.function_key_was_down = false;
        self.direct_cancelled = [false; 2];
        self.wheel_cancel_hold = false;
        self.wheel_closed = false;
        self.output.release_all(sink);
    }

    /// Rotate how stick directions are read while the radial menu is open.
    /// Positive values compensate a controller held rotated clockwise.
    pub fn set_wheel_rotation(&mut self, degrees: i32) {
        self.wheel_rotation = degrees.rem_euclid(360);
    }

    /// Enable or disable the function-key radial menu. Turning it off leaves
    /// the function key to its normal mapping and suppresses the wheel HUD.
    pub fn set_wheel_enabled(&mut self, enabled: bool) {
        self.wheel_enabled = enabled;
    }

    /// Choose how each stick opens its wheel. Changing the choice cancels any
    /// wheel in progress instead of letting a stale choice fire under the new
    /// layout.
    pub fn set_wheel_modes(&mut self, modes: [WheelSideMode; 2]) {
        if self.wheel_modes == modes {
            return;
        }
        self.wheel_modes = modes;
        self.wheel_choice = [None; 2];
        self.wheel_stick = None;
        self.wheel_closed = false;
        self.direct_active = [false; 2];
        self.direct_choice = [None; 2];
        self.direct_cancelled = [false; 2];
    }

    /// Set how far each stick must travel before a Direct-mode wheel choice is
    /// armed. The wheel itself opens at the stick's normal direction threshold;
    /// once armed, the choice stays latched as the stick eases back toward
    /// centre and is fired on release.
    pub fn set_wheel_direct_thresholds(&mut self, thresholds: [f64; 2]) {
        let clamped = thresholds.map(|t| {
            if t.is_finite() {
                t.clamp(WHEEL_DIRECT_THRESHOLD_MIN, WHEEL_DIRECT_THRESHOLD_MAX)
            } else {
                WHEEL_DIRECT_THRESHOLD_DEFAULT
            }
        });
        if self.wheel_direct_thresholds == clamped {
            return;
        }
        self.wheel_direct_thresholds = clamped;
        self.direct_active = [false; 2];
        self.direct_choice = [None; 2];
        self.direct_cancelled = [false; 2];
    }

    /// One polling tick. `active` is false while paused, while the settings
    /// window is in front, or the session is locked: outputs are released and
    /// held controls stay suppressed until they are released and pressed again.
    pub fn tick<S: RawSink + ?Sized>(
        &mut self,
        sink: &mut S,
        raw: &RawController,
        now: u64,
        active: bool,
    ) {
        if !active {
            if !self.suspended {
                self.reset_session(sink);
            }
            self.suspended = true;
            let want = self.compute_want(raw, now);
            for s in &mut self.sticks {
                s.knob_on = false;
                s.knob_ref = 0.0;
                s.knob_ticks = 0;
                s.dirs = [false; 8];
            }
            self.prev = want;
            return;
        }
        self.suspended = false;
        let mut want = self.compute_want(raw, now);
        // In Direct mode the push opens the wheel, a further trigger travel
        // arms the highlighted slot, and centring the stick fires it.
        // compute_want leaves an armed choice behind on the closing tick;
        // consume it once here.
        for which in 0..2 {
            if self.wheel_modes[which] == WheelSideMode::Direct && !self.direct_active[which] {
                if let Some(dir) = self.direct_choice[which].take() {
                    self.fire_wheel_choice(which, dir, sink);
                }
            }
        }
        if self
            .wheel_stick
            .is_some_and(|which| self.wheel_modes[which] != WheelSideMode::Function)
        {
            self.wheel_stick = None;
        }
        if self.function_held {
            if !self.wheel_closed {
                // Directions only select a slot. The first stick that moves
                // claims the menu; the other stick stays ignored for the
                // rest of this hold. Letting the chosen stick return to
                // centre fires that slot and closes the menu.
                if self.wheel_stick.is_none() {
                    self.wheel_stick = (0..2).find(|&which| {
                        if self.wheel_modes[which] != WheelSideMode::Function {
                            return false;
                        }
                        let base = 16 + which * 10;
                        (0..8).any(|j| want[base + j])
                    });
                }
                if let Some(which) = self.wheel_stick {
                    // Drop the other stick's directions before edge handling
                    // so it can neither fire nor show an active sector.
                    let other = 1 - which;
                    if self.wheel_modes[other] == WheelSideMode::Function {
                        let other_base = 16 + other * 10;
                        for j in 0..8 {
                            want[other_base + j] = false;
                        }
                        self.sticks[other].dirs = [false; 8];
                    }
                    let base = 16 + which * 10;
                    if let Some(dir) = (0..8).find(|&j| want[base + j]) {
                        // Track the direction that is actually highlighted.
                        // Using a rising-edge-only update keeps a stale slot
                        // when the stick was already deflected in its normal
                        // mode when the function key went down.
                        self.wheel_choice[which] = Some(dir);
                    } else if let Some(dir) = self.wheel_choice[which] {
                        self.wheel_choice = [None; 2];
                        self.wheel_stick = None;
                        self.wheel_closed = true;
                        self.fire_wheel_choice(which, dir, sink);
                    } else {
                        // The direction vanished before it was recorded; let
                        // the other stick claim the still-open menu.
                        self.wheel_stick = None;
                    }
                }
            }
        } else {
            self.wheel_choice = [None; 2];
            self.wheel_stick = None;
            self.wheel_closed = false;
        }
        // A hold whose deadline passed before this tick's edges belongs to the
        // input order before those edges (a press of a tap+hold binding after
        // holdMs is a hold, not a tap).
        self.fire_due_holds(now, sink);
        for i in 0..N {
            if want[i] && !self.prev[i] {
                if let Some((which, _)) = wheel_dir_of(i) {
                    if self.wheel_controls[which] {
                        continue;
                    }
                }
                self.handle_down(i, now, sink);
            }
        }
        for i in 0..N {
            if !want[i] && self.prev[i] {
                self.handle_up(i, now, sink);
            }
        }
        self.prev = want;
        self.fire_due_holds(now, sink);
        self.emit_knob(now, sink);
    }

    fn compute_want(&mut self, raw: &RawController, now: u64) -> [bool; N] {
        let mut want = [false; N];
        let b = raw.buttons;
        want[0] = b & XI_A != 0;
        want[1] = b & XI_B != 0;
        want[2] = b & XI_X != 0;
        want[3] = b & XI_Y != 0;
        want[4] = b & XI_LEFT_SHOULDER != 0;
        want[5] = b & XI_RIGHT_SHOULDER != 0;
        want[8] = b & XI_BACK != 0;
        want[9] = b & XI_START != 0;
        want[10] = b & XI_LEFT_THUMB != 0;
        want[11] = b & XI_RIGHT_THUMB != 0;
        want[12] = b & XI_DPAD_UP != 0;
        want[13] = b & XI_DPAD_DOWN != 0;
        want[14] = b & XI_DPAD_LEFT != 0;
        want[15] = b & XI_DPAD_RIGHT != 0;
        // Triggers have press/release hysteresis.
        let trig_on = if self.trigger_on[0] {
            raw.lt > 0.20
        } else {
            raw.lt >= 0.30
        };
        let trig_on2 = if self.trigger_on[1] {
            raw.rt > 0.20
        } else {
            raw.rt >= 0.30
        };
        self.trigger_on = [trig_on, trig_on2];
        want[6] = trig_on;
        want[7] = trig_on2;

        let wheel_on = self.wheel_enabled && !self.suspended;
        let uses_function = self
            .wheel_modes
            .iter()
            .any(|mode| *mode == WheelSideMode::Function);
        let function_idx = self
            .profile
            .function_idx
            .filter(|idx| CONTROLS.get(*idx).is_some());
        let function_raw = function_idx.is_some_and(|idx| want[idx]);
        let function_pressed = function_raw && !self.function_key_was_down;
        self.function_key_was_down = function_raw;
        if !wheel_on || !function_raw {
            self.wheel_cancel_hold = false;
        }
        // A fresh function-key press cancels an already-open Direct wheel.
        // That press is consumed: it neither opens a Function-mode wheel nor
        // falls through to the key's ordinary mapping. The cancelled stick
        // stays captured until centred, and the key has to be released too,
        // so the wheel cannot reopen on the next tick.
        if wheel_on && function_pressed && self.direct_active.iter().any(|open| *open) {
            self.wheel_cancel_hold = true;
            for which in 0..2 {
                if self.direct_active[which] {
                    self.direct_active[which] = false;
                    self.direct_choice[which] = None;
                    self.direct_cancelled[which] = true;
                    let s = &mut self.sticks[which];
                    s.knob_on = false;
                    s.knob_ticks = 0;
                    s.dirs = [false; 8];
                }
            }
        }
        let function_cancelled = self.wheel_cancel_hold && function_raw;
        if let Some(idx) = function_idx {
            if function_cancelled {
                want[idx] = false;
            }
        }
        // The function key belongs to the wheel only while a stick is set to
        // open with it. With no Function-mode side it keeps its ordinary job,
        // except that a fresh press that cancelled a Direct wheel is consumed.
        // While the wheel is on, even an empty Function-mode wheel opens: its
        // unset directions are blocked, so ordinary stick bindings cannot leak.
        let function_held = if wheel_on && uses_function && !function_cancelled {
            match function_idx {
                Some(idx) => {
                    let held = want[idx];
                    want[idx] = false;
                    held
                }
                None => false,
            }
        } else {
            false
        };
        self.function_held = function_held;
        // `function_was_held` is the value from the previous tick. Remember
        // the transition before updating it so a new wheel hold can drop the
        // normal-mode direction/hysteresis state instead of letting a stale
        // diagonal pair leak into the radial selection.
        let wheel_started = function_held && !self.function_was_held;
        self.function_was_held = function_held;
        self.wheel_controls = [false; 2];

        let a0 = self.profile.analog[0];
        let a1 = self.profile.analog[1];
        let analog = [a0, a1];
        let axes = [raw.ls, raw.rs];
        for which in 0..2 {
            let a = analog[which];
            let reading = read_stick(axes[which], &a);
            let mode = self.wheel_modes[which];

            if mode == WheelSideMode::Direct {
                if !wheel_on || !wheel_has_shortcuts(&self.profile, which) {
                    // An unconfigured Direct wheel is just ordinary mapping.
                    self.direct_active[which] = false;
                    self.direct_choice[which] = None;
                    self.direct_cancelled[which] = false;
                    let s = &mut self.sticks[which];
                    s.knob_on = false;
                    s.knob_ticks = 0;
                    s.dirs = [false; 8];
                } else if function_held {
                    // A Function-mode wheel is already open from the key. Let
                    // it own the HUD until the key is released instead of
                    // stacking a Direct wheel on the other stick; also keep
                    // this stick's ordinary mapping quiet while it is held.
                    self.direct_active[which] = false;
                    self.direct_choice[which] = None;
                    self.direct_cancelled[which] = false;
                    let s = &mut self.sticks[which];
                    s.knob_on = false;
                    s.knob_ticks = 0;
                    s.dirs = [false; 8];
                    self.wheel_controls[which] = reading.active;
                } else if self.wheel_cancel_hold || self.direct_cancelled[which] {
                    // The function key cancelled this Direct wheel. Keep the
                    // stick captured until it returns to centre and the key is
                    // released; only then can the ordinary mapping or a new
                    // Direct wheel take over again.
                    self.direct_active[which] = false;
                    self.direct_choice[which] = None;
                    let s = &mut self.sticks[which];
                    s.knob_on = false;
                    s.knob_ticks = 0;
                    s.dirs = [false; 8];
                    self.wheel_controls[which] = reading.active;
                    if !reading.active && !self.wheel_cancel_hold {
                        self.direct_cancelled[which] = false;
                    }
                } else {
                    let threshold = self.wheel_direct_thresholds[which];
                    if reading.active {
                        let was_active = self.direct_active[which];
                        self.direct_active[which] = true;
                        self.wheel_controls[which] = true;
                        let armed = stick_travel(axes[which], &a) >= threshold;
                        let mut wheel_mode = a;
                        wheel_mode.mode = if wheel_has_diagonal(&self.profile, which) {
                            StickMode::EightWay
                        } else {
                            StickMode::FourWay
                        };
                        let s = &mut self.sticks[which];
                        s.knob_on = false;
                        s.knob_ticks = 0;
                        if !was_active {
                            s.dirs = [false; 8];
                        }
                        if armed {
                            let wheel_reading = StickReading {
                                angle: (reading.angle + self.wheel_rotation as f64)
                                    .rem_euclid(360.0),
                                active: reading.active,
                            };
                            let dirs =
                                directions_for(&wheel_mode, &wheel_reading, &mut s.dirs);
                            let base = 16 + which * 10;
                            for j in 0..8 {
                                want[base + j] = dirs[j];
                            }
                            self.direct_choice[which] = dirs.iter().position(|d| *d);
                        } else if self.direct_choice[which].is_some() {
                            // A normal release crosses the trigger threshold on
                            // its way back to centre. Keep the latched choice
                            // (and its highlight) until the stick is actually
                            // released instead of depending on release speed.
                            let base = 16 + which * 10;
                            for j in 0..8 {
                                want[base + j] = s.dirs[j];
                            }
                        } else {
                            // The wheel is visible as soon as the stick reaches
                            // its direction threshold, but nothing is selected
                            // until the trigger travel is reached. Releasing
                            // before that cancels.
                            s.dirs = [false; 8];
                        }
                    } else {
                        // The tick that observes the stick at rest keeps the
                        // armed direction: tick() fires it right after this.
                        self.direct_active[which] = false;
                        let s = &mut self.sticks[which];
                        s.knob_on = false;
                        s.knob_ticks = 0;
                        s.dirs = [false; 8];
                    }
                    continue;
                }
            } else {
                self.direct_active[which] = false;
                self.direct_choice[which] = None;
                self.direct_cancelled[which] = false;
            }

            if self.wheel_cancel_hold {
                // The same function-key hold is cancelling a Direct wheel on
                // the other stick. Do not let the other side open its wheel or
                // fall through to ordinary stick mappings until release.
                self.wheel_controls[which] = reading.active;
                let s = &mut self.sticks[which];
                s.knob_on = false;
                s.knob_ticks = 0;
                s.dirs = [false; 8];
                continue;
            }

            if mode == WheelSideMode::Function && function_held {
                if self.wheel_closed || self.wheel_stick.is_some_and(|w| w != which) {
                    // The menu already fired or another stick claimed it. Stay
                    // silent until the function key is released.
                    let s = &mut self.sticks[which];
                    s.knob_on = false;
                    s.knob_ticks = 0;
                    s.dirs = [false; 8];
                    continue;
                }
                self.wheel_controls[which] = true;
                let mut wheel_mode = a;
                wheel_mode.mode = if wheel_has_diagonal(&self.profile, which) {
                    StickMode::EightWay
                } else {
                    StickMode::FourWay
                };
                let s = &mut self.sticks[which];
                s.knob_on = false;
                s.knob_ticks = 0;
                if wheel_started {
                    s.dirs = [false; 8];
                }
                let wheel_reading = StickReading {
                    angle: (reading.angle + self.wheel_rotation as f64).rem_euclid(360.0),
                    active: reading.active,
                };
                let dirs = directions_for(&wheel_mode, &wheel_reading, &mut s.dirs);
                let base = 16 + which * 10;
                for j in 0..8 {
                    want[base + j] = dirs[j];
                }
                continue;
            }

            if a.mode == StickMode::Knob {
                let s = &mut self.sticks[which];
                if !reading.active {
                    s.knob_on = false;
                } else if !s.knob_on {
                    s.knob_on = true;
                    s.knob_ref = reading.angle;
                } else {
                    let step = a.knob_step_deg.max(0.01);
                    let limit = (360.0 / step).ceil() as i32;
                    loop {
                        let d = angle_delta(s.knob_ref, reading.angle);
                        if d >= step {
                            s.knob_ref = (s.knob_ref + step) % 360.0;
                            if s.knob_ticks < limit {
                                s.knob_ticks += 1;
                            }
                        } else if d <= -step {
                            s.knob_ref = (s.knob_ref - step).rem_euclid(360.0);
                            if s.knob_ticks > -limit {
                                s.knob_ticks -= 1;
                            }
                        } else {
                            break;
                        }
                    }
                }
            } else {
                let dirs = {
                    let s = &mut self.sticks[which];
                    directions_for(&a, &reading, &mut s.dirs)
                };
                let base = 16 + which * 10;
                for j in 0..8 {
                    want[base + j] = dirs[j];
                }
            }
        }

        let _ = now;
        want
    }

    /// Whether the radial menu is currently held open. The HUD stays hidden
    /// while the engine is suspended (unfocused, paused or locked).
    pub fn wheel_hud_open(&self) -> bool {
        if self.suspended || !self.wheel_enabled {
            return false;
        }
        (self.function_held
            && !self.wheel_closed
            && self
                .wheel_modes
                .iter()
                .any(|mode| *mode == WheelSideMode::Function))
            || self.direct_active.iter().any(|active| *active)
    }

    /// Build the data-only radial HUD snapshot. Pure: no window or Win32 calls.
    /// `labels` are read from the active profile's two wheel layers; a missing
    /// or blocked direction has an empty label and is shown as unconfigured.
    pub fn wheel_hud(&self) -> WheelHud {
        if !self.wheel_hud_open() {
            return WheelHud::default();
        }
        let function_label = control_label(&self.profile.function_key).to_string();
        let sticks = std::array::from_fn(|which| {
            let layer_name = if which == 0 { "__wheel_ls" } else { "__wheel_rs" };
            let open = !self.suspended
                && match self.wheel_modes[which] {
                    WheelSideMode::Function => self.function_held && !self.wheel_closed,
                    WheelSideMode::Direct => self.direct_active[which],
                    WheelSideMode::Off => false,
                };
            let dirs = self.sticks[which].dirs;
            let labels = std::array::from_fn(|i| {
                let control = ["up", "down", "left", "right", "upleft", "upright", "downleft", "downright"]
                    [i.min(7)];
                let key = format!("{}.{control}", if which == 0 { "ls" } else { "rs" });
                self.profile
                    .layers
                    .get(layer_name)
                    .and_then(|layer| layer.get(&key))
                    .map(|binding| {
                        let custom = binding.label.trim();
                        if !custom.is_empty() {
                            return custom.to_string();
                        }
                        let action = binding
                            .press
                            .as_ref()
                            .or(binding.tap.as_ref())
                            .or(binding.hold.as_ref());
                        match action {
                            Some(Action::Keys(keys)) => keys.raw.trim().to_string(),
                            Some(Action::Layer { .. }) => "层切换".to_string(),
                            Some(Action::Unsupported(_)) => "不支持".to_string(),
                            None => String::new(),
                        }
                    })
                    .unwrap_or_default()
            });
            WheelStickHud {
                open,
                direct: self.wheel_modes[which] == WheelSideMode::Direct,
                dirs,
                labels,
            }
        });
        WheelHud {
            open: true,
            function_label,
            sticks,
        }
    }

    /// Fire the wheel slot selected under a held function key. This is a
    /// deliberate one-shot tap: the user picked the slot while holding the
    /// function key and released it to trigger.
    fn fire_wheel_choice<S: RawSink + ?Sized>(&mut self, which: usize, dir: usize, sink: &mut S) {
        let layer_name = if which == 0 { "__wheel_ls" } else { "__wheel_rs" };
        let control = [ "up", "down", "left", "right", "upleft", "upright", "downleft", "downright" ]
            [dir.min(7)];
        let key = format!("{}.{control}", if which == 0 { "ls" } else { "rs" });
        let Some(binding) = self.profile.layers.get(layer_name).and_then(|l| l.get(&key)) else {
            return;
        };
        let action = binding
            .press
            .as_ref()
            .or(binding.tap.as_ref())
            .or(binding.hold.as_ref());
        if let Some(Action::Keys(ka)) = action {
            for chord in &ka.chords {
                self.output.tap_chord(sink, chord);
            }
        }
    }

    fn handle_down<S: RawSink + ?Sized>(&mut self, idx: usize, now: u64, sink: &mut S) {
        let control = CONTROLS[idx];
        let wheel_controls = self.wheel_controls;
        let press = lookup(
            &self.profile,
            &self.layers,
            &wheel_controls,
            control,
            Slot::Press,
        )
        .cloned();
        let tap = lookup(
            &self.profile,
            &self.layers,
            &wheel_controls,
            control,
            Slot::Tap,
        )
        .cloned();
        let hold = lookup(
            &self.profile,
            &self.layers,
            &wheel_controls,
            control,
            Slot::Hold,
        )
        .cloned();
        let mut g = Gesture::default();
        match press {
            Some(Action::Keys(ka)) => {
                if let Some(chord) = ka.chords.first() {
                    if ka.effective_mode(chord) == KeyMode::Tap {
                        for chord in &ka.chords {
                            self.output.tap_chord(sink, chord);
                        }
                    } else {
                        self.output.press_chord(sink, chord);
                        g.press_held = Some(chord.clone());
                    }
                }
            }
            Some(Action::Layer { layer, .. }) => {
                self.layers.push(LayerEntry {
                    layer,
                    owner: idx,
                    from_hold: false,
                });
                g.press_layer = true;
            }
            _ => {}
        }
        g.tap_pending = tap;
        if let Some(action) = hold {
            match &action {
                Action::Unsupported(_) => {}
                Action::Keys(ka) if ka.chords.is_empty() => {}
                _ => {
                    if g.tap_pending.is_some() {
                        let due = now + self.profile.timing.hold_ms;
                        g.hold_pending = Some((due, action));
                    } else {
                        // padmate starts a hold immediately when there is no
                        // tap to disambiguate on release.
                        self.begin_hold(&mut g, idx, action, sink);
                    }
                }
            }
        }
        self.gestures[idx] = g;
    }

    fn handle_up<S: RawSink + ?Sized>(&mut self, idx: usize, _now: u64, sink: &mut S) {
        let mut g = std::mem::take(&mut self.gestures[idx]);
        g.hold_pending = None;
        if let Some(tap) = g.tap_pending.take() {
            if let Action::Keys(ka) = tap {
                // A tap action runs after release and always taps once.
                for chord in &ka.chords {
                    self.output.tap_chord(sink, chord);
                }
            }
        }
        if let Some(chord) = g.press_held.take() {
            self.output.release_chord(sink, &chord);
        }
        if let Some(chord) = g.hold_held.take() {
            self.output.release_chord(sink, &chord);
        }
        if g.press_layer {
            self.layers.retain(|e| !(e.owner == idx && !e.from_hold));
        }
        if g.hold_layer {
            self.layers.retain(|e| !(e.owner == idx && e.from_hold));
        }
        self.gestures[idx] = g;
    }

    fn begin_hold<S: RawSink + ?Sized>(
        &mut self,
        g: &mut Gesture,
        idx: usize,
        action: Action,
        sink: &mut S,
    ) {
        // A committed hold replaces the pending tap: releasing later only ends
        // the hold.
        g.tap_pending = None;
        g.hold_pending = None;
        match action {
            Action::Keys(ka) => {
                if let Some(chord) = ka.chords.first() {
                    if ka.effective_mode(chord) == KeyMode::Tap {
                        for chord in &ka.chords {
                            self.output.tap_chord(sink, chord);
                        }
                    } else {
                        self.output.press_chord(sink, chord);
                        g.hold_held = Some(chord.clone());
                    }
                }
            }
            Action::Layer { layer, .. } => {
                self.layers.push(LayerEntry {
                    layer,
                    owner: idx,
                    from_hold: true,
                });
                g.hold_layer = true;
            }
            Action::Unsupported(_) => {}
        }
    }

    fn fire_due_holds<S: RawSink + ?Sized>(&mut self, now: u64, sink: &mut S) {
        for idx in 0..N {
            let pending = match &self.gestures[idx].hold_pending {
                Some((due, _)) if *due <= now => self.gestures[idx].hold_pending.take(),
                _ => None,
            };
            let Some((_, action)) = pending else { continue };
            let mut g = std::mem::take(&mut self.gestures[idx]);
            self.begin_hold(&mut g, idx, action, sink);
            self.gestures[idx] = g;
        }
    }

    fn pulse<S: RawSink + ?Sized>(&mut self, idx: usize, now: u64, sink: &mut S) {
        self.handle_down(idx, now, sink);
        self.handle_up(idx, now, sink);
    }

    fn emit_knob<S: RawSink + ?Sized>(&mut self, now: u64, sink: &mut S) {
        let timing = self.profile.timing;
        for which in 0..2 {
            let ticks = self.sticks[which].knob_ticks;
            if ticks == 0 || now < self.sticks[which].knob_next {
                continue;
            }
            let base = 16 + which * 10;
            let idx = if ticks > 0 { base + 8 } else { base + 9 };
            if ticks > 0 {
                self.sticks[which].knob_ticks -= 1;
            } else {
                self.sticks[which].knob_ticks += 1;
            }
            let period = (timing.tap_press_ms + timing.tap_gap_ms).max(1);
            self.sticks[which].knob_next = now + period;
            self.pulse(idx, now, sink);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[derive(Default)]
    struct MockSink {
        events: Vec<(u16, bool)>,
        wheels: Vec<(bool, i32)>,
    }

    impl RawSink for MockSink {
        fn key(&mut self, vk: u16, down: bool) {
            self.events.push((vk, down));
        }
        fn wheel(&mut self, horizontal: bool, delta: i32) {
            self.wheels.push((horizontal, delta));
        }
        fn mouse_button(&mut self, _button: u8, _down: bool) {}
    }

    fn rt(v: Value) -> RuntimeProfile {
        RuntimeProfile::from_value(&v, "start")
    }

    #[test]
    fn press_keys_tap_and_default_hold() {
        let p = json!({"layers": {"base": {
            "south": {"press": {"type": "keys", "keys": "A"}},
            "east": {"press": {"type": "keys", "keys": "Space"}}
        }}});
        let mut e = Engine::new(rt(p));
        let mut s = MockSink::default();
        let mut raw = RawController::default();
        raw.buttons = XI_A;
        e.tick(&mut s, &raw, 0, true);
        // A is a tap: down and up in the same tick.
        assert_eq!(s.events, vec![(0x41, true), (0x41, false)]);
        raw.buttons = XI_B;
        e.tick(&mut s, &raw, 10, true);
        // Space is held while B is down.
        assert_eq!(s.events[2..], [(0x20, true)]);
        raw.buttons = 0;
        e.tick(&mut s, &raw, 20, true);
        assert_eq!(s.events.last(), Some(&(0x20, false)));
        assert!(e.output.is_empty());
    }

    #[test]
    fn keys_array_taps_each_shortcut_in_order() {
        let p = json!({"layers": {"base": {
            "south": {"press": {"type": "keys", "keys": ["6", "Enter"], "mode": "hold"}}
        }}});
        let mut e = Engine::new(rt(p));
        let mut s = MockSink::default();
        let mut raw = RawController::default();
        raw.buttons = XI_A;
        e.tick(&mut s, &raw, 0, true);
        assert_eq!(
            s.events,
            vec![
                (0x36, true),
                (0x36, false),
                (0x0D, true),
                (0x0D, false)
            ],
            "a key list taps every chord in order, even if it asks for hold"
        );
        e.tick(&mut s, &raw, 100, true);
        assert_eq!(s.events.len(), 4, "a sequence never stays held");
        raw.buttons = 0;
        e.tick(&mut s, &raw, 120, true);
        assert!(e.output.is_empty());
    }

    #[test]
    fn tap_waits_for_release_and_hold_opens_after_threshold() {
        let p = json!({
            "timing": {"holdMs": 250},
            "analog": {"ls": {"mode": "fourWay"}},
            "layers": {
                "base": {"south": {
                    "tap": {"type": "keys", "keys": "A"},
                    "hold": {"type": "layer", "layer": "extra", "op": "hold"}
                }},
                "extra": {"ls.up": {"press": {"type": "keys", "keys": "Z", "mode": "tap"}}}
            }
        });
        let mut e = Engine::new(rt(p));
        let mut s = MockSink::default();
        let mut raw = RawController::default();
        raw.buttons = XI_A;
        e.tick(&mut s, &raw, 0, true);
        assert!(s.events.is_empty(), "tap waits for release");
        raw.ls = [0.0, 1.0];
        e.tick(&mut s, &raw, 100, true);
        assert!(s.events.is_empty(), "layer must not be open before holdMs");
        raw.ls = [0.0, 0.0];
        raw.buttons = 0;
        e.tick(&mut s, &raw, 120, true);
        assert_eq!(s.events, vec![(0x41, true), (0x41, false)], "released before holdMs = tap");
        // Second press: the hold deadline passes and opens the layer.
        raw.buttons = XI_A;
        e.tick(&mut s, &raw, 200, true);
        e.tick(&mut s, &raw, 450, true);
        raw.ls = [0.0, 1.0];
        e.tick(&mut s, &raw, 460, true);
        assert_eq!(s.events[2..], [(0x5a, true), (0x5a, false)]);
        raw.ls = [0.0, 0.0];
        e.tick(&mut s, &raw, 470, true);
        raw.buttons = 0;
        e.tick(&mut s, &raw, 480, true);
        raw.ls = [0.0, 1.0];
        e.tick(&mut s, &raw, 490, true);
        assert_eq!(s.events.len(), 4, "layer must be closed after trigger release");
        assert!(
            !s.events[2..].contains(&(0x41, true)),
            "a committed hold never runs the tap"
        );
        assert!(e.output.is_empty());
    }

    #[test]
    fn hold_without_tap_starts_immediately() {
        let p = json!({
            "timing": {"holdMs": 250},
            "analog": {"ls": {"mode": "fourWay"}},
            "layers": {
                "base": {"south": {
                    "hold": {"type": "layer", "layer": "extra", "op": "hold"}
                }},
                "extra": {"ls.up": {"press": {"type": "keys", "keys": "Z", "mode": "tap"}}}
            }
        });
        let mut e = Engine::new(rt(p));
        let mut s = MockSink::default();
        let mut raw = RawController::default();
        raw.buttons = XI_A;
        e.tick(&mut s, &raw, 0, true);
        raw.ls = [0.0, 1.0];
        e.tick(&mut s, &raw, 10, true);
        assert_eq!(s.events, vec![(0x5a, true), (0x5a, false)]);
        raw.ls = [0.0, 0.0];
        raw.buttons = 0;
        e.tick(&mut s, &raw, 20, true);
        raw.ls = [0.0, 1.0];
        e.tick(&mut s, &raw, 30, true);
        assert_eq!(s.events.len(), 2, "layer closed on release");
        assert!(e.output.is_empty());
    }

    #[test]
    fn function_key_opens_wheel_and_replaces_function_set() {
        let mut p = json!({
            "layers": {"base": {
                "south": {"press": {"type": "keys", "keys": "A"}},
                "ls.up": {"press": {"type": "keys", "keys": "W"}}
            }},
            "functionSet": {"south": {"press": {"type": "keys", "keys": "B"}}}
        });
        crate::profile::set_wheel_shortcut(&mut p, "ls", "up", "Z");
        let mut e = Engine::new(rt(p));
        let mut s = MockSink::default();
        let mut raw = RawController::default();
        raw.buttons = XI_START;
        e.tick(&mut s, &raw, 0, true);
        assert!(s.events.is_empty(), "the function key itself is never mapped");
        raw.buttons = XI_START | XI_A;
        e.tick(&mut s, &raw, 10, true);
        assert_eq!(s.events, vec![(0x41, true), (0x41, false)]);
        raw.buttons = XI_START;
        e.tick(&mut s, &raw, 20, true);
        raw.ls = [0.0, 1.0];
        e.tick(&mut s, &raw, 30, true);
        assert_eq!(
            s.events.len(),
            2,
            "choosing a wheel direction does not fire while the stick is held"
        );
        raw.ls = [0.0, 0.0];
        e.tick(&mut s, &raw, 40, true);
        assert_eq!(
            s.events[2..],
            [(0x5a, true), (0x5a, false)],
            "returning the stick to centre fires the chosen wheel shortcut"
        );
        assert!(!e.wheel_hud_open(), "the menu closes after firing");
        raw.ls = [0.0, 1.0];
        e.tick(&mut s, &raw, 50, true);
        assert_eq!(s.events.len(), 4, "the menu is closed for this hold");
        raw.buttons = 0;
        e.tick(&mut s, &raw, 60, true);
        assert_eq!(
            s.events[4..],
            [(0x57, true), (0x57, false)],
            "the usual stick binding returns after the function key is released"
        );
        raw.ls = [0.0, 0.0];
        e.tick(&mut s, &raw, 70, true);
        raw.buttons = XI_START;
        e.tick(&mut s, &raw, 80, true);
        raw.ls = [0.0, 0.0];
        raw.ls = [0.0, 1.0];
        e.tick(&mut s, &raw, 90, true);
        raw.ls = [0.0, 0.0];
        e.tick(&mut s, &raw, 100, true);
        assert_eq!(
            s.events[6..],
            [(0x5a, true), (0x5a, false)],
            "a new function-key hold reopens the menu"
        );
        assert!(!s.events.iter().any(|(key, _)| *key == 0x42));
    }

    #[test]
    fn wheel_switch_restores_function_key_and_stick_mapping() {
        let mut p = json!({
            "layers": {"base": {
                "start": {"press": {"type": "keys", "keys": "T", "mode": "tap"}},
                "ls.up": {"press": {"type": "keys", "keys": "W", "mode": "tap"}}
            }}
        });
        crate::profile::set_wheel_shortcut(&mut p, "ls", "up", "Z");
        let mut e = Engine::new(rt(p));
        let mut s = MockSink::default();
        let mut raw = RawController::default();
        e.set_wheel_enabled(false);
        raw.buttons = XI_START;
        e.tick(&mut s, &raw, 0, true);
        assert_eq!(s.events, vec![(0x54, true), (0x54, false)]);
        assert!(!e.wheel_hud_open(), "the disabled wheel never opens the HUD");
        raw.buttons = 0;
        e.tick(&mut s, &raw, 10, true);
        raw.ls = [0.0, 1.0];
        e.tick(&mut s, &raw, 20, true);
        assert_eq!(
            s.events[2..],
            [(0x57, true), (0x57, false)],
            "the ordinary stick mapping returns while the wheel is off"
        );

        e.set_wheel_enabled(true);
        raw.ls = [0.0, 0.0];
        raw.buttons = XI_START;
        e.tick(&mut s, &raw, 30, true);
        raw.ls = [0.0, 1.0];
        e.tick(&mut s, &raw, 40, true);
        raw.ls = [0.0, 0.0];
        e.tick(&mut s, &raw, 50, true);
        assert_eq!(
            s.events[4..],
            [(0x5a, true), (0x5a, false)],
            "turning the wheel back on restores the radial shortcut"
        );
        assert!(!s.events.iter().any(|(key, _)| *key == 0x43));
    }

    #[test]
    fn function_key_opens_an_empty_wheel_without_shortcuts() {
        let p = json!({
            "layers": {"base": {
                "start": {"press": {"type": "keys", "keys": "T", "mode": "tap"}},
                "ls.up": {"press": {"type": "keys", "keys": "W", "mode": "tap"}}
            }}
        });
        let mut e = Engine::new(rt(p));
        let mut s = MockSink::default();
        let mut raw = RawController::default();

        // With no directions assigned, holding the function key still shows
        // the wheel so the user can discover it and fill in shortcuts.
        raw.buttons = XI_START;
        e.tick(&mut s, &raw, 0, true);
        assert!(s.events.is_empty(), "the function key belongs to the wheel");
        assert!(e.wheel_hud_open());

        raw.ls = [0.0, 1.0];
        e.tick(&mut s, &raw, 10, true);
        assert!(s.events.is_empty(), "empty wheel directions do not leak the stick mapping");

        raw.ls = [0.0, 0.0];
        e.tick(&mut s, &raw, 20, true);
        raw.buttons = 0;
        e.tick(&mut s, &raw, 30, true);
        assert!(!e.wheel_hud_open());
        assert!(
            s.events.is_empty(),
            "a function-key tap that only opened and closed the wheel sends nothing"
        );
    }

    #[test]
    fn wheel_choice_follows_highlight_after_standard_diagonal() {
        let mut p = json!({"layers": {"base": {}}});
        crate::profile::set_wheel_shortcut(&mut p, "ls", "up", "Z");
        crate::profile::set_wheel_shortcut(&mut p, "ls", "right", "C");
        let mut e = Engine::new(rt(p));
        let mut s = MockSink::default();
        let mut raw = RawController::default();
        // Standard mode normally treats this diagonal as up+right. The radial
        // wheel has no diagonal shortcut, so it must highlight only the right
        // sector and, on release, fire right -- not remember up merely because
        // up was the first active control before the function key went down.
        raw.ls = [0.7, 0.7];
        e.tick(&mut s, &raw, 0, true);
        raw.buttons = XI_START;
        e.tick(&mut s, &raw, 10, true);
        assert!(s.events.is_empty());
        let hud = e.wheel_hud();
        assert_eq!(
            hud.sticks[0].dirs,
            [false, false, false, true, false, false, false, false]
        );
        raw.ls = [0.0, 0.0];
        e.tick(&mut s, &raw, 20, true);
        assert_eq!(
            s.events,
            vec![(0x43, true), (0x43, false)],
            "the fired shortcut must match the highlighted sector"
        );
    }

    #[test]
    fn wheel_hud_reports_open_state_directions_and_labels() {
        let mut p = json!({
            "layers": {"base": {
                "ls.up": {"press": {"type": "keys", "keys": "W"}}
            }}
        });
        crate::profile::set_wheel_shortcut(&mut p, "ls", "up", "Ctrl+Z");
        crate::profile::set_wheel_shortcut(&mut p, "rs", "right", "F13");
        let mut e = Engine::new(rt(p));
        let mut s = MockSink::default();
        let mut raw = RawController::default();
        e.tick(&mut s, &raw, 0, true);
        assert!(!e.wheel_hud_open());
        assert_eq!(e.wheel_hud(), WheelHud::default());

        raw.buttons = XI_START;
        e.tick(&mut s, &raw, 10, true);
        assert!(e.wheel_hud_open());
        let hud = e.wheel_hud();
        assert!(hud.open);
        assert_eq!(hud.function_label, "Menu");
        assert!(hud.sticks[0].open && hud.sticks[1].open);
        assert_eq!(
            hud.sticks[0].labels,
            ["Ctrl+Z", "", "", "", "", "", "", ""]
        );
        assert_eq!(
            hud.sticks[1].labels,
            ["", "", "", "F13", "", "", "", ""]
        );
        assert!(!hud.sticks[0].dirs.iter().any(|d| *d));

        raw.ls = [0.0, 1.0];
        raw.rs = [1.0, 0.0];
        e.tick(&mut s, &raw, 20, true);
        let hud = e.wheel_hud();
        assert_eq!(
            hud.sticks[0].dirs,
            [true, false, false, false, false, false, false, false]
        );
        assert!(
            !hud.sticks[1].dirs.iter().any(|d| *d),
            "once the left stick claims the menu, the right stick is ignored"
        );

        raw.buttons = 0;
        e.tick(&mut s, &raw, 30, true);
        assert!(!e.wheel_hud_open());
        assert_eq!(e.wheel_hud(), WheelHud::default());
    }

    #[test]
    fn wheel_hud_prefers_custom_names_without_changing_actions() {
        let mut p = json!({"layers": {"base": {}}});
        crate::profile::set_wheel_shortcut(&mut p, "ls", "up", "Z");
        crate::profile::set_wheel_label(&mut p, "ls", "up", "撤销");
        crate::profile::set_wheel_shortcut(&mut p, "rs", "right", "F13");
        let mut e = Engine::new(rt(p));
        let mut s = MockSink::default();
        let mut raw = RawController::default();
        raw.buttons = XI_START;
        e.tick(&mut s, &raw, 10, true);
        let hud = e.wheel_hud();
        assert_eq!(hud.sticks[0].labels[0], "撤销");
        assert_eq!(hud.sticks[1].labels[3], "F13");
        // A custom name is only presentation: the configured shortcut still fires.
        raw.ls = [0.0, 1.0];
        e.tick(&mut s, &raw, 15, true);
        raw.ls = [0.0, 0.0];
        e.tick(&mut s, &raw, 20, true);
        assert_eq!(s.events, vec![(0x5A, true), (0x5A, false)]);
    }

    #[test]
    fn function_key_wheel_works_with_knob_stick() {
        let mut p = json!({
            "analog": {"ls": {"mode": "knob", "knobStepDeg": 90, "directionThreshold": 0.16}},
            "layers": {"base": {
                "ls.cw": {"press": {"type": "keys", "keys": "WheelUp"}}
            }}
        });
        crate::profile::set_wheel_shortcut(&mut p, "ls", "up", "Z");
        let mut e = Engine::new(rt(p));
        let mut s = MockSink::default();
        let mut raw = RawController::default();
        raw.buttons = XI_START;
        e.tick(&mut s, &raw, 0, true);
        raw.ls = [0.0, 1.0];
        e.tick(&mut s, &raw, 10, true);
        assert!(s.events.is_empty());
        assert!(
            s.wheels.is_empty(),
            "the knob must not tick out a shortcut while the function key is held"
        );
        raw.ls = [0.0, 0.0];
        e.tick(&mut s, &raw, 20, true);
        assert_eq!(s.events, vec![(0x5a, true), (0x5a, false)]);
        assert!(s.wheels.is_empty());
        raw.buttons = 0;
        e.tick(&mut s, &raw, 30, true);
        raw.ls = [0.0, 1.0];
        e.tick(&mut s, &raw, 40, true);
        raw.ls = [1.0, 0.0];
        e.tick(&mut s, &raw, 50, true);
        assert_eq!(
            s.wheels,
            vec![(false, 120)],
            "releasing the function key restores the knob binding"
        );
    }

    #[test]
    fn legacy_wheel_trigger_is_inert() {
        let mut p = json!({"layers": {"base": {
            "rightshoulder": {"press": {"type": "keys", "keys": "Space"}},
            "ls.up": {"press": {"type": "keys", "keys": "W"}}
        }}});
        crate::profile::set_wheel_trigger(&mut p, "ls", Some("rightshoulder"));
        crate::profile::set_wheel_shortcut(&mut p, "ls", "up", "Z");
        let mut e = Engine::new(rt(p));
        let mut s = MockSink::default();
        let mut raw = RawController::default();
        raw.buttons = XI_RIGHT_SHOULDER;
        e.tick(&mut s, &raw, 0, true);
        assert_eq!(s.events, vec![(0x20, true)]);
        assert!(!e.wheel_hud_open());
        e.tick(&mut s, &raw, 250, true);
        assert!(!e.wheel_hud_open());
        raw.ls = [0.0, 1.0];
        e.tick(&mut s, &raw, 260, true);
        assert_eq!(
            s.events[1..],
            [(0x57, true), (0x57, false)],
            "an old wheel trigger layer must not take over the stick"
        );
        assert!(!e.wheel_hud_open());
        raw.ls = [0.0, 0.0];
        e.tick(&mut s, &raw, 270, true);
        raw.buttons = 0;
        e.tick(&mut s, &raw, 280, true);
        assert_eq!(s.events.last(), Some(&(0x20, false)));
        assert!(e.output.is_empty());
    }

    #[test]
    fn standard_mode_diagonal_fires_adjacent_directions() {
        let a = crate::profile::analog_info(&json!({"analog": {"ls": {}}}), "ls");
        let mut prev = [false; 8];
        let w = directions_for(&a, &StickReading { angle: 45.0, active: true }, &mut prev);
        assert!(w[0] && w[3]);
        assert_eq!(w.iter().filter(|x| **x).count(), 2);
    }

    #[test]
    fn eight_way_diagonal_fires_diagonal_control_only() {
        let a = crate::profile::analog_info(
            &json!({"analog": {"ls": {"mode": "eightWay"}}}),
            "ls",
        );
        let mut prev = [false; 8];
        let w = directions_for(&a, &StickReading { angle: 45.0, active: true }, &mut prev);
        assert!(w[5]);
        assert_eq!(w.iter().filter(|x| **x).count(), 1);
    }

    #[test]
    fn function_key_wheel_supports_diagonal_shortcuts() {
        let mut p = json!({"layers": {"base": {
            "ls.up": {"press": {"type": "keys", "keys": "W"}}
        }}});
        // A wheel with only a diagonal shortcut must keep its layer alive.
        crate::profile::set_wheel_shortcut(&mut p, "ls", "upleft", "Q");
        assert!(p["layers"].get("__wheel_ls").is_some());
        let mut e = Engine::new(rt(p));
        let mut s = MockSink::default();
        let mut raw = RawController::default();
        raw.buttons = XI_START;
        e.tick(&mut s, &raw, 0, true);
        raw.ls = [-0.7, 0.7];
        e.tick(&mut s, &raw, 10, true);
        assert!(s.events.is_empty(), "diagonal selection waits for release");
        let hud = e.wheel_hud();
        assert_eq!(hud.sticks[0].labels[4], "Q");
        assert!(hud.sticks[0].dirs[4]);
        raw.ls = [0.0, 0.0];
        e.tick(&mut s, &raw, 20, true);
        assert_eq!(s.events, vec![(0x51, true), (0x51, false)]);
        raw.buttons = 0;
        e.tick(&mut s, &raw, 30, true);
    }

    #[test]
    fn function_key_release_cancels_without_firing() {
        let mut p = json!({"layers": {"base": {}}});
        crate::profile::set_wheel_shortcut(&mut p, "ls", "up", "Z");
        let mut e = Engine::new(rt(p));
        let mut s = MockSink::default();
        let mut raw = RawController::default();
        raw.buttons = XI_START;
        e.tick(&mut s, &raw, 0, true);
        raw.ls = [0.0, 1.0];
        e.tick(&mut s, &raw, 10, true);
        raw.buttons = 0;
        e.tick(&mut s, &raw, 20, true);
        assert!(s.events.is_empty(), "releasing the function key only cancels");
        raw.ls = [0.0, 0.0];
        e.tick(&mut s, &raw, 30, true);
        assert!(s.events.is_empty());
        // A fresh hold works again.
        raw.buttons = XI_START;
        e.tick(&mut s, &raw, 40, true);
        raw.ls = [0.0, 1.0];
        e.tick(&mut s, &raw, 50, true);
        raw.ls = [0.0, 0.0];
        e.tick(&mut s, &raw, 60, true);
        assert_eq!(s.events, vec![(0x5a, true), (0x5a, false)]);
    }

    #[test]
    fn wheel_rotation_compensates_a_rotated_controller() {
        let mut p = json!({"layers": {"base": {}}});
        crate::profile::set_wheel_shortcut(&mut p, "ls", "up", "Z");
        crate::profile::set_wheel_shortcut(&mut p, "ls", "left", "X");
        let mut e = Engine::new(rt(p));
        e.set_wheel_rotation(90);
        let mut s = MockSink::default();
        let mut raw = RawController::default();
        raw.buttons = XI_START;
        e.tick(&mut s, &raw, 0, true);
        // Controller turned 90 degrees clockwise: pushing "up" reads as left.
        raw.ls = [-1.0, 0.0];
        e.tick(&mut s, &raw, 10, true);
        let hud = e.wheel_hud();
        assert_eq!(
            hud.sticks[0].dirs,
            [true, false, false, false, false, false, false, false],
            "left must be read as the up slot after rotation"
        );
        raw.ls = [0.0, 0.0];
        e.tick(&mut s, &raw, 20, true);
        assert_eq!(s.events, vec![(0x5a, true), (0x5a, false)]);
    }

    #[test]
    fn only_the_first_stick_claims_a_radial_hold() {
        let mut p = json!({"layers": {"base": {}}});
        crate::profile::set_wheel_shortcut(&mut p, "ls", "up", "Z");
        crate::profile::set_wheel_shortcut(&mut p, "rs", "right", "X");
        let mut e = Engine::new(rt(p));
        let mut s = MockSink::default();
        let mut raw = RawController::default();
        raw.buttons = XI_START;
        e.tick(&mut s, &raw, 0, true);
        // The right stick claims this hold first.
        raw.rs = [1.0, 0.0];
        e.tick(&mut s, &raw, 10, true);
        assert!(e.wheel_hud().sticks[1].dirs[3]);
        assert!(s.events.is_empty());
        // Pushing the left stick afterwards must not select another slot.
        raw.ls = [0.0, 1.0];
        e.tick(&mut s, &raw, 20, true);
        assert!(
            !e.wheel_hud().sticks[0].dirs.iter().any(|d| *d),
            "the unclaimed stick must stay silent"
        );
        assert!(s.events.is_empty());
        raw.ls = [0.0, 0.0];
        e.tick(&mut s, &raw, 30, true);
        assert!(s.events.is_empty());
        // Centre the claimed stick: exactly its slot fires, once.
        raw.rs = [0.0, 0.0];
        e.tick(&mut s, &raw, 40, true);
        assert_eq!(s.events, vec![(0x58, true), (0x58, false)]);
        assert!(!e.wheel_hud_open());
        // Moving either stick while the function key is still down is ignored.
        raw.ls = [0.0, 1.0];
        e.tick(&mut s, &raw, 50, true);
        assert_eq!(s.events.len(), 2);
        raw.buttons = 0;
        raw.ls = [0.0, 0.0];
        e.tick(&mut s, &raw, 60, true);

        // A fresh hold where both sticks start moving in the same tick is
        // deterministic too: the left stick claims the menu, the right one is
        // discarded, and only the left slot can fire.
        raw.buttons = XI_START;
        e.tick(&mut s, &raw, 70, true);
        raw.ls = [0.0, 1.0];
        raw.rs = [1.0, 0.0];
        e.tick(&mut s, &raw, 80, true);
        assert!(s.events.len() == 2);
        assert!(e.wheel_hud().sticks[0].dirs[0]);
        assert!(!e.wheel_hud().sticks[1].dirs.iter().any(|d| *d));
        raw.ls = [0.0, 0.0];
        raw.rs = [0.0, 0.0];
        e.tick(&mut s, &raw, 90, true);
        assert_eq!(
            s.events[2..],
            [(0x5a, true), (0x5a, false)],
            "only the claimed left stick fires"
        );
        raw.buttons = 0;
        e.tick(&mut s, &raw, 100, true);
        assert!(e.output.is_empty());
    }

    #[test]
    fn knob_rotates_and_fires_its_binding() {
        let p = json!({
            "analog": {"ls": {"mode": "knob", "knobStepDeg": 90, "directionThreshold": 0.16}},
            "layers": {"base": {"ls.cw": {"press": {"type": "keys", "keys": "WheelUp"}}}}
        });
        let mut e = Engine::new(rt(p));
        let mut s = MockSink::default();
        let mut raw = RawController::default();
        raw.ls = [0.0, 1.0];
        e.tick(&mut s, &raw, 0, true);
        raw.ls = [1.0, 0.0];
        e.tick(&mut s, &raw, 20, true);
        assert_eq!(s.wheels, vec![(false, 120)]);
    }

    #[test]
    fn direct_wheel_is_independent_from_other_stick_and_function_key() {
        let mut p = json!({"layers": {"base": {
            "start": {"press": {"type": "keys", "keys": "T", "mode": "tap"}},
            "ls.up": {"press": {"type": "keys", "keys": "W", "mode": "tap"}},
            "rs.right": {"press": {"type": "keys", "keys": "D", "mode": "tap"}}
        }}});
        crate::profile::set_wheel_shortcut(&mut p, "ls", "up", "Z");
        crate::profile::set_wheel_shortcut(&mut p, "rs", "right", "C");
        let mut e = Engine::new(rt(p));
        e.set_wheel_modes([WheelSideMode::Direct, WheelSideMode::Off]);
        let mut s = MockSink::default();
        let mut raw = RawController::default();

        raw.ls = [0.0, 1.0];
        e.tick(&mut s, &raw, 0, true);
        assert!(s.events.is_empty());
        let hud = e.wheel_hud();
        assert!(hud.open && hud.sticks[0].open && !hud.sticks[1].open);
        assert!(hud.sticks[0].direct && !hud.sticks[1].direct);
        assert!(hud.sticks[0].dirs[0]);

        // The other stick keeps its ordinary mapping while the left wheel
        // waits for the left stick to return to centre.
        raw.rs = [1.0, 0.0];
        e.tick(&mut s, &raw, 10, true);
        assert_eq!(s.events, vec![(0x44, true), (0x44, false)]);
        assert!(e.wheel_hud_open());
        raw.rs = [0.0, 0.0];
        e.tick(&mut s, &raw, 20, true);

        // A fresh function-key press cancels the open Direct wheel instead of
        // firing its latched direction or the key's ordinary mapping.
        raw.buttons = XI_START;
        e.tick(&mut s, &raw, 30, true);
        assert_eq!(s.events.len(), 2);
        assert!(!e.wheel_hud_open());
        // Holding the key and the stick keeps the wheel cancelled and does
        // not reopen it or leak the stick's ordinary mapping.
        e.tick(&mut s, &raw, 40, true);
        assert_eq!(s.events.len(), 2);
        assert!(!e.wheel_hud_open());
        raw.ls = [0.0, 0.0];
        e.tick(&mut s, &raw, 50, true);
        assert_eq!(s.events.len(), 2);
        assert!(!e.wheel_hud_open());
        // Releasing both returns Start to its ordinary mapping. The cancelled
        // press itself never produced the Start binding.
        raw.buttons = 0;
        e.tick(&mut s, &raw, 60, true);
        assert_eq!(s.events.len(), 2);

        // No stick uses Function mode, so after a fresh press Start is ordinary.
        raw.buttons = XI_START;
        e.tick(&mut s, &raw, 70, true);
        assert_eq!(s.events[2..], [(0x54, true), (0x54, false)]);
        assert!(!e.wheel_hud_open());
        raw.buttons = 0;
        e.tick(&mut s, &raw, 80, true);
        assert_eq!(s.events.len(), 4);

        // Direct mode re-arms without the function key once the stick centred.
        raw.ls = [0.0, 1.0];
        e.tick(&mut s, &raw, 90, true);
        assert_eq!(s.events.len(), 4);
        assert!(e.wheel_hud().sticks[0].open);
        raw.ls = [0.0, 0.0];
        e.tick(&mut s, &raw, 100, true);
        assert_eq!(s.events[4..], [(0x5a, true), (0x5a, false)]);
        assert!(e.output.is_empty());
    }

    #[test]
    fn function_key_cancels_direct_wheel_instead_of_opening_the_other_one() {
        let mut p = json!({"layers": {"base": {
            "start": {"press": {"type": "keys", "keys": "T", "mode": "tap"}},
            "ls.up": {"press": {"type": "keys", "keys": "W", "mode": "tap"}},
            "rs.right": {"press": {"type": "keys", "keys": "D", "mode": "tap"}}
        }}});
        crate::profile::set_wheel_shortcut(&mut p, "ls", "up", "Z");
        crate::profile::set_wheel_shortcut(&mut p, "rs", "right", "C");
        let mut e = Engine::new(rt(p));
        e.set_wheel_modes([WheelSideMode::Direct, WheelSideMode::Function]);
        let mut s = MockSink::default();
        let mut raw = RawController::default();
        raw.ls = [0.0, 1.0];
        e.tick(&mut s, &raw, 0, true);
        assert!(e.wheel_hud().sticks[0].open && !e.wheel_hud().sticks[1].open);
        assert!(e.wheel_hud().sticks[0].direct);

        // Start cancels the Direct wheel. It must not open the Function wheel
        // on the right, fire the latched Z, or fall through to Start -> T.
        raw.buttons = XI_START;
        e.tick(&mut s, &raw, 10, true);
        assert!(s.events.is_empty());
        assert!(!e.wheel_hud_open());

        // While that press is held, the right stick also stays silent: no
        // Function wheel and no ordinary D until the key is released.
        raw.rs = [1.0, 0.0];
        e.tick(&mut s, &raw, 20, true);
        assert!(s.events.is_empty());
        assert!(!e.wheel_hud_open());
        raw.rs = [0.0, 0.0];
        raw.ls = [0.0, 0.0];
        e.tick(&mut s, &raw, 30, true);
        assert!(s.events.is_empty());
        raw.buttons = 0;
        e.tick(&mut s, &raw, 40, true);
        assert!(s.events.is_empty());

        // A fresh Start press now opens the right Function wheel normally.
        raw.buttons = XI_START;
        e.tick(&mut s, &raw, 50, true);
        let hud = e.wheel_hud();
        assert!(hud.open && !hud.sticks[0].open && hud.sticks[1].open);
        assert!(!hud.sticks[1].direct);
        // While the Function wheel owns the HUD, the Direct side cannot stack
        // a second wheel or leak its ordinary W binding.
        raw.ls = [0.0, 1.0];
        e.tick(&mut s, &raw, 52, true);
        assert!(s.events.is_empty());
        assert!(!e.wheel_hud().sticks[0].open && e.wheel_hud().sticks[1].open);
        raw.ls = [0.0, 0.0];
        e.tick(&mut s, &raw, 54, true);
        assert!(s.events.is_empty());
        raw.rs = [1.0, 0.0];
        e.tick(&mut s, &raw, 60, true);
        assert!(s.events.is_empty());
        assert!(e.wheel_hud().sticks[1].dirs[3]);
        raw.rs = [0.0, 0.0];
        e.tick(&mut s, &raw, 70, true);
        assert_eq!(s.events, vec![(0x43, true), (0x43, false)]);
        assert!(!e.wheel_hud_open());
        raw.buttons = 0;
        e.tick(&mut s, &raw, 80, true);
        assert_eq!(s.events.len(), 2);

        // Left is Direct again; pushing it opens immediately and centre fires Z.
        raw.ls = [0.0, 1.0];
        e.tick(&mut s, &raw, 90, true);
        assert!(e.wheel_hud().sticks[0].open);
        assert_eq!(s.events.len(), 2);
        raw.ls = [0.0, 0.0];
        e.tick(&mut s, &raw, 100, true);
        assert_eq!(s.events[2..], [(0x5a, true), (0x5a, false)]);
        assert!(e.output.is_empty());
    }

    #[test]
    fn direct_wheel_without_shortcuts_keeps_normal_mapping() {
        let p = json!({"layers": {"base": {
            "ls.up": {"press": {"type": "keys", "keys": "W", "mode": "tap"}},
            "rs.right": {"press": {"type": "keys", "keys": "D", "mode": "tap"}}
        }}});
        let mut e = Engine::new(rt(p));
        e.set_wheel_modes([WheelSideMode::Direct, WheelSideMode::Direct]);
        let mut s = MockSink::default();
        let mut raw = RawController::default();
        raw.ls = [0.0, 1.0];
        e.tick(&mut s, &raw, 0, true);
        assert_eq!(s.events, vec![(0x57, true), (0x57, false)]);
        assert!(!e.wheel_hud_open());
        raw.ls = [0.0, 0.0];
        e.tick(&mut s, &raw, 10, true);
        raw.rs = [1.0, 0.0];
        e.tick(&mut s, &raw, 20, true);
        assert_eq!(s.events[2..], [(0x44, true), (0x44, false)]);
        assert!(!e.wheel_hud_open());
    }

    #[test]
    fn direct_wheel_fires_on_centre_and_rearms() {
        let mut p = json!({"layers": {"base": {
            "ls.up": {"press": {"type": "keys", "keys": "W", "mode": "tap"}}
        }}});
        crate::profile::set_wheel_shortcut(&mut p, "ls", "up", "Z");
        let mut e = Engine::new(rt(p));
        e.set_wheel_modes([WheelSideMode::Direct, WheelSideMode::Off]);
        let mut s = MockSink::default();
        let mut raw = RawController::default();
        raw.ls = [0.0, 1.0];
        e.tick(&mut s, &raw, 0, true);
        assert!(s.events.is_empty());
        assert!(e.wheel_hud().sticks[0].dirs[0]);
        e.tick(&mut s, &raw, 10, true);
        assert!(s.events.is_empty(), "the wheel fires when the stick centres");
        raw.ls = [0.0, 0.0];
        e.tick(&mut s, &raw, 20, true);
        assert_eq!(s.events, vec![(0x5a, true), (0x5a, false)]);
        assert!(!e.wheel_hud_open());
        raw.ls = [0.0, 1.0];
        e.tick(&mut s, &raw, 30, true);
        assert!(e.wheel_hud_open());
        raw.ls = [0.0, 0.0];
        e.tick(&mut s, &raw, 40, true);
        assert_eq!(s.events[2..], [(0x5a, true), (0x5a, false)]);
        assert!(e.output.is_empty());
    }

    #[test]
    fn function_mode_only_takes_over_its_own_side() {
        let mut p = json!({"layers": {"base": {
            "ls.up": {"press": {"type": "keys", "keys": "W", "mode": "tap"}},
            "rs.right": {"press": {"type": "keys", "keys": "D", "mode": "tap"}}
        }}});
        crate::profile::set_wheel_shortcut(&mut p, "ls", "up", "Z");
        crate::profile::set_wheel_shortcut(&mut p, "rs", "right", "C");
        let mut e = Engine::new(rt(p));
        e.set_wheel_modes([WheelSideMode::Function, WheelSideMode::Off]);
        let mut s = MockSink::default();
        let mut raw = RawController::default();
        raw.buttons = XI_START;
        e.tick(&mut s, &raw, 0, true);
        let hud = e.wheel_hud();
        assert!(hud.open && hud.sticks[0].open && !hud.sticks[1].open);

        raw.rs = [1.0, 0.0];
        e.tick(&mut s, &raw, 10, true);
        assert_eq!(
            s.events,
            vec![(0x44, true), (0x44, false)],
            "an Off side keeps its normal mapping during another side's wheel"
        );
        assert!(!e.wheel_hud().sticks[1].open);

        raw.ls = [0.0, 1.0];
        e.tick(&mut s, &raw, 20, true);
        assert!(e.wheel_hud().sticks[0].dirs[0]);
        assert_eq!(s.events.len(), 2);
        raw.buttons = 0;
        e.tick(&mut s, &raw, 30, true);
        assert_eq!(s.events.len(), 2, "releasing the function key cancels");
        raw.ls = [0.0, 0.0];
        raw.rs = [0.0, 0.0];
        e.tick(&mut s, &raw, 40, true);
        assert_eq!(s.events.len(), 2);
    }

    #[test]
    fn direct_wheel_opens_early_and_fires_only_after_trigger_travel() {
        let mut p = json!({"layers": {"base": {
            "ls.up": {"press": {"type": "keys", "keys": "W", "mode": "tap"}}
        }}});
        crate::profile::set_wheel_shortcut(&mut p, "ls", "up", "Z");
        let mut e = Engine::new(rt(p));
        e.set_wheel_modes([WheelSideMode::Direct, WheelSideMode::Off]);
        e.set_wheel_direct_thresholds([0.8, 0.8]);
        let mut s = MockSink::default();
        let mut raw = RawController::default();

        // 0.60 raw is 56% travel: past the normal direction threshold, so the
        // wheel opens, but below the 80% trigger, so nothing is selected yet.
        raw.ls = [0.0, 0.6];
        e.tick(&mut s, &raw, 0, true);
        assert!(s.events.is_empty());
        let hud = e.wheel_hud();
        assert!(hud.open && hud.sticks[0].open);
        assert!(!hud.sticks[0].dirs.iter().any(|d| *d));

        // Releasing below the trigger cancels the open wheel without firing
        // either the wheel shortcut or the ordinary mapping.
        raw.ls = [0.0, 0.0];
        e.tick(&mut s, &raw, 10, true);
        assert!(s.events.is_empty());
        assert!(!e.wheel_hud_open());

        // Pushing past the trigger arms the highlighted direction, but does
        // not fire until the stick centres.
        raw.ls = [0.0, 0.9];
        e.tick(&mut s, &raw, 20, true);
        assert!(s.events.is_empty());
        let hud = e.wheel_hud();
        assert!(hud.open && hud.sticks[0].open && hud.sticks[0].dirs[0]);

        // Once armed, easing back below the trigger on the way to centre
        // keeps both the highlight and the latched choice. A release always
        // passes through this region, so it must not cancel.
        raw.ls = [0.0, 0.5];
        e.tick(&mut s, &raw, 30, true);
        assert!(s.events.is_empty());
        assert!(e.wheel_hud().sticks[0].open);
        assert!(e.wheel_hud().sticks[0].dirs[0]);

        raw.ls = [0.0, 0.0];
        e.tick(&mut s, &raw, 40, true);
        assert_eq!(s.events, vec![(0x5a, true), (0x5a, false)]);
        assert!(!e.wheel_hud_open());

        // A fresh push that never reaches the trigger still cancels on release.
        raw.ls = [0.0, 0.6];
        e.tick(&mut s, &raw, 50, true);
        raw.ls = [0.0, 0.0];
        e.tick(&mut s, &raw, 60, true);
        assert_eq!(s.events.len(), 2);

        // A fresh push past the trigger, followed by a release, fires Z again.
        raw.ls = [0.0, 0.9];
        e.tick(&mut s, &raw, 70, true);
        assert!(e.wheel_hud().sticks[0].dirs[0]);
        raw.ls = [0.0, 0.0];
        e.tick(&mut s, &raw, 80, true);
        assert_eq!(
            s.events,
            vec![
                (0x5a, true),
                (0x5a, false),
                (0x5a, true),
                (0x5a, false)
            ]
        );
        assert!(e.output.is_empty());
    }
}
