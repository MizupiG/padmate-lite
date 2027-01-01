//! Native Win32 settings window + tray icon for padmate lite.
//! Everything is plain user32/gdi32 controls: no web view, no runtime, no
//! external UI toolkit. The window is built in code; a page switch destroys and
//! recreates its child controls from the profile JSON on disk.

use crate::keys::{self, ChordKey};
use crate::profile::{
    self, analog_info, control_label, detach_wheel_triggers, layer_binding, list_profiles, load_json,
    read_config, read_radial_config, remove_binding, save_json, set_binding_raw, set_wheel_label,
    set_wheel_shortcut, wheel_label, wheel_shortcut, write_radial_config, RadialConfig, StickMode,
    CONTROLS,
};
use crate::runtime::{self, Runtime};
use serde_json::{json, Map, Value};
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreatePen, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint,
    FillRect, GetSysColorBrush, InvalidateRect, RoundRect, ScreenToClient, SelectObject, SetBkColor,
    SetBkMode, SetTextColor, UpdateWindow, COLOR_BTNFACE, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT,
    DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, HBRUSH, HDC, HFONT, HGDIOBJ, PAINTSTRUCT, PS_SOLID,
    TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::ProcessStatus::EmptyWorkingSet;
use windows_sys::Win32::System::Threading::{CreateMutexW, GetCurrentProcess};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows_sys::Win32::UI::Shell::{
    ShellExecuteW, Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE,
    NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::Controls::{
    DRAWITEMSTRUCT, MEASUREITEMSTRUCT, ODS_DISABLED, ODS_SELECTED, ODT_BUTTON, ODT_COMBOBOX,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

static mut UI: *mut Ui = std::ptr::null_mut();

const MAIN_CLASS: &str = "PadmateLiteMainWnd";
const DLG_CLASS: &str = "PadmateLiteDlg";

// ---- control ids -----------------------------------------------------------
const IDC_PROFILE_COMBO: usize = 101;
const IDC_BTN_NEW_PROFILE: usize = 102;
const IDC_BTN_RELOAD: usize = 103;
const IDC_TAB_KEYS: usize = 110; // ..=115
const IDC_TAB_SETTINGS: usize = 115;
const IDC_STATUS: usize = 120;

const IDC_KEY_VIEW: usize = 202;
const IDC_KEY_EDIT: usize = 203;
const IDC_KEY_CLEAR: usize = 204;
const IDC_KEY_EXTRA: usize = 205;
const IDC_KEY_HOVER: usize = 206;
const IDC_KEY_TITLE: usize = 207;
const IDC_KEY_META: usize = 208;
const IDC_KEY_DETAIL: usize = 209;

const IDC_STICK_BASE: usize = 300; // 300..318, +10 per stick
const IDC_WHEEL_SHORTCUT_BASE: usize = 330; // +20 per stick: +0..7 chords, +8..15 names
const IDC_WHEEL_SAVE: usize = 370;

const IDC_APP_LIST: usize = 401;
const IDC_APP_EXE: usize = 402;
const IDC_APP_PROFILE: usize = 403;
const IDC_APP_ADD: usize = 404;
const IDC_APP_DEL: usize = 405;

const IDC_SET_ENABLED: usize = 501;
const IDC_SET_FUNCKEY: usize = 503;
const IDC_SET_NAME: usize = 504;
const IDC_SET_SAVE: usize = 505;
const IDC_SET_OPEN: usize = 506;

const IDC_LOOK_X: usize = 601;
const IDC_LOOK_Y: usize = 602;
const IDC_LOOK_SIZE: usize = 603;
const IDC_LOOK_ROTATION: usize = 604;
const IDC_LOOK_SAVE: usize = 605;
const IDC_LOOK_RESET: usize = 606;

// dialog ids
const DLG_LABEL: usize = 1031;
const DLG_BLOCK: usize = 1032;
const DLG_PREFIX_P: usize = 1010;
const DLG_PREFIX_H: usize = 1020;
const DLG_PREFIX_T: usize = 1040;

// menu ids
const IDM_SHOW: u32 = 9001;
const IDM_PAUSE: u32 = 9002;
const IDM_EXIT: u32 = 9003;
const IDM_RELOAD: u32 = 9004;

const TIMER_ID: usize = 1;
const TRIM_TIMER_ID: usize = 2;
const HUD_TIMER_ID: usize = 3;
const TRAY_MSG: u32 = WM_APP + 1;

const MODES: [&str; 5] = [
    "standard",
    "eightWay",
    "fourWay",
    "fourWayDiagonal",
    "knob",
];
const MODE_LABELS: [&str; 5] = [
    "standard（标准：任意方向）",
    "eightWay（八向：斜向只走对角）",
    "fourWay（四向：只有正方向）",
    "fourWayDiagonal（四向斜向）",
    "knob（旋钮：全局缩放/旋转）",
];

// Display order used by the native wheel editor (clockwise, starting at up).
// The profile/engine order is different, so always save by the name string.
const WHEEL_UI_DIRS: [&str; 8] = [
    "up", "upright", "right", "downright", "down", "downleft", "left", "upleft",
];
const WHEEL_UI_LABELS: [&str; 8] = ["上", "右上", "右", "右下", "下", "左下", "左", "左上"];

// ---- the dark shell -------------------------------------------------------
// The native shell deliberately follows the old renderer's theme tokens.
// COLORREF is 0x00BBGGRR, so build it from the familiar RRGGBB triplets.
const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}
const C_BG: u32 = rgb(0x0f, 0x10, 0x13);
const C_RAIL: u32 = rgb(0x0b, 0x0c, 0x0e);
const C_LINE: u32 = rgb(0x1c, 0x1f, 0x25);
const C_SURFACE: u32 = rgb(0x15, 0x17, 0x1c);
const C_SURFACE2: u32 = rgb(0x1b, 0x1e, 0x24);
const C_SURFACE3: u32 = rgb(0x26, 0x2a, 0x31);
const C_FIELD: u32 = rgb(0x0f, 0x10, 0x13);
const C_BORDER: u32 = rgb(0x2a, 0x2e, 0x36);
const C_BORDER_STRONG: u32 = rgb(0x34, 0x39, 0x44);
const C_TEXT: u32 = rgb(0xec, 0xee, 0xf2);
const C_TEXT2: u32 = rgb(0xa6, 0xac, 0xb7);
const C_TEXT3: u32 = rgb(0x99, 0x9f, 0xab);
const C_TEXT4: u32 = rgb(0x8c, 0x92, 0x9e);
const C_ACCENT: u32 = rgb(0x4c, 0xc2, 0xff);
const C_ACCENT_BG: u32 = rgb(0x10, 0x22, 0x30);
const C_GREEN: u32 = rgb(0x5f, 0xd3, 0xa0);
const C_AMBER: u32 = rgb(0xf2, 0xb3, 0x5b);
const C_NAV_ACTIVE: u32 = rgb(0x1e, 0x21, 0x27);

const RAIL_W: i32 = 64;
const TOP_H: i32 = 60;
const PAGE_DX: i32 = 84;
const PAGE_DY: i32 = 20;
const NAV_TEXT: [&str; 6] = ["映射", "摇杆", "轮盘", "程序", "外观", "设置"];
const NAV_ICON: [&str; 6] = [
    "\u{e7fc}", "\u{e7c9}", "\u{e8a1}", "\u{e71d}", "\u{e790}", "\u{e713}",
];

unsafe fn paint_fill(hdc: HDC, x: i32, y: i32, w: i32, h: i32, color: u32) {
    let brush = CreateSolidBrush(color);
    if brush.is_null() {
        return;
    }
    let rc = RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    };
    FillRect(hdc, &rc, brush);
    DeleteObject(brush as HGDIOBJ);
}

unsafe fn paint_round(hdc: HDC, x: i32, y: i32, w: i32, h: i32, r: i32, color: u32) {
    let brush = CreateSolidBrush(color);
    let pen = CreatePen(PS_SOLID, 1, color);
    if brush.is_null() || pen.is_null() {
        if !brush.is_null() {
            DeleteObject(brush as HGDIOBJ);
        }
        if !pen.is_null() {
            DeleteObject(pen as HGDIOBJ);
        }
        return;
    }
    let old_brush = SelectObject(hdc, brush as HGDIOBJ);
    let old_pen = SelectObject(hdc, pen as HGDIOBJ);
    RoundRect(hdc, x, y, x + w, y + h, r * 2, r * 2);
    SelectObject(hdc, old_brush);
    SelectObject(hdc, old_pen);
    DeleteObject(brush as HGDIOBJ);
    DeleteObject(pen as HGDIOBJ);
}

unsafe fn paint_panel(
    hdc: HDC,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    r: i32,
    fill: u32,
    border: u32,
) {
    if border != 0 {
        paint_round(hdc, x, y, w, h, r, border);
        paint_round(hdc, x + 1, y + 1, w - 2, h - 2, (r - 1).max(0), fill);
    } else {
        paint_round(hdc, x, y, w, h, r, fill);
    }
}

unsafe fn paint_text(
    hdc: HDC,
    font: HFONT,
    color: u32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    text: &str,
    flags: u32,
) {
    let old_font = SelectObject(hdc, font as HGDIOBJ);
    SetBkMode(hdc, TRANSPARENT as i32);
    SetTextColor(hdc, color);
    let mut rc = RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    };
    let ws = wide(text);
    DrawTextW(
        hdc,
        ws.as_ptr(),
        -1,
        &mut rc,
        flags | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
    );
    SelectObject(hdc, old_font);
}

unsafe fn paint_dot(hdc: HDC, x: i32, y: i32, d: i32, color: u32) {
    paint_round(hdc, x, y, d, d, d / 2, color);
}

fn pause_rect(client_width: i32) -> RECT {
    RECT {
        left: client_width - 48,
        top: 14,
        right: client_width - 16,
        bottom: 44,
    }
}

// dwmapi and uxtheme are not present in every MinGW import library set, so
// resolve the two optional entry points at runtime. Both are absent-feature
// no-ops on older Windows versions.
unsafe fn apply_dark_titlebar(hwnd: HWND) {
    let lib = LoadLibraryW(wide("dwmapi.dll").as_ptr());
    if lib.is_null() {
        return;
    }
    if let Some(proc) = GetProcAddress(lib, b"DwmSetWindowAttribute\0".as_ptr()) {
        let f: unsafe extern "system" fn(HWND, u32, *const c_void, u32) -> i32 =
            std::mem::transmute(proc);
        let one: u32 = 1;
        let p = &one as *const u32 as *const c_void;
        let size = std::mem::size_of::<u32>() as u32;
        f(hwnd, 20, p, size);
        f(hwnd, 19, p, size);
    }
}

unsafe fn untheme_control(hwnd: HWND) {
    let lib = LoadLibraryW(wide("uxtheme.dll").as_ptr());
    if lib.is_null() {
        return;
    }
    if let Some(proc) = GetProcAddress(lib, b"SetWindowTheme\0".as_ptr()) {
        let f: unsafe extern "system" fn(HWND, *const u16, *const u16) -> i32 =
            std::mem::transmute(proc);
        let empty = wide("");
        f(hwnd, empty.as_ptr(), empty.as_ptr());
    }
}

unsafe fn theme_control(hwnd: HWND, name: &str) {
    let lib = LoadLibraryW(wide("uxtheme.dll").as_ptr());
    if lib.is_null() {
        return;
    }
    if let Some(proc) = GetProcAddress(lib, b"SetWindowTheme\0".as_ptr()) {
        let f: unsafe extern "system" fn(HWND, *const u16, *const u16) -> i32 =
            std::mem::transmute(proc);
        let n = wide(name);
        f(hwnd, n.as_ptr(), std::ptr::null());
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Keys = 0,
    Sticks = 1,
    Wheel = 2,
    Apps = 3,
    Look = 4,
    Settings = 5,
}

impl Page {
    fn from_index(i: usize) -> Page {
        match i {
            1 => Page::Sticks,
            2 => Page::Wheel,
            3 => Page::Apps,
            4 => Page::Look,
            5 => Page::Settings,
            _ => Page::Keys,
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn fmt_num(v: f64) -> String {
    if (v.fract()).abs() < 1e-9 {
        format!("{}", v as i64)
    } else {
        let s = format!("{:.4}", v);
        let s = s.trim_end_matches('0').trim_end_matches('.');
        s.to_string()
    }
}

fn mode_index(m: StickMode) -> usize {
    match m {
        StickMode::Standard => 0,
        StickMode::EightWay => 1,
        StickMode::FourWay => 2,
        StickMode::FourWayDiagonal => 3,
        StickMode::Knob => 4,
    }
}

fn mode_from_index(i: usize) -> StickMode {
    match i {
        1 => StickMode::EightWay,
        2 => StickMode::FourWay,
        3 => StickMode::FourWayDiagonal,
        4 => StickMode::Knob,
        _ => StickMode::Standard,
    }
}

fn mode_notice(mode: StickMode, label: &str) -> String {
    let body = match mode {
        StickMode::Standard => "标准模式：任意方向（斜推可能同时触发相邻两个方向）",
        StickMode::EightWay => "八向模式：斜推只走斜向",
        StickMode::FourWay => "四向模式：只有上下左右正方向",
        StickMode::FourWayDiagonal => "四向斜向模式：只产生斜向",
        StickMode::Knob => "旋钮模式：全局缩放/旋转",
    };
    format!("{label}：{body}。按住功能键时临时进入轮盘选择（可用斜向），松开即恢复。")
}

unsafe fn ctrl(parent: HWND, id: usize) -> HWND {
    GetDlgItem(parent, id as i32)
}

unsafe fn ctrl_text(parent: HWND, id: usize) -> String {
    get_text(ctrl(parent, id))
}

unsafe fn get_text(h: HWND) -> String {
    if h.is_null() {
        return String::new();
    }
    let len = GetWindowTextLengthW(h);
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; len as usize + 1];
    let n = GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32);
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

unsafe fn set_text(h: HWND, s: &str) {
    if !h.is_null() {
        let w = wide(s);
        SetWindowTextW(h, w.as_ptr());
    }
}

unsafe fn combo_idx(h: HWND) -> usize {
    let v = SendMessageW(h, CB_GETCURSEL, 0, 0);
    if v < 0 {
        0
    } else {
        v as usize
    }
}

unsafe fn combo_add(h: HWND, s: &str) {
    let w = wide(s);
    SendMessageW(h, CB_ADDSTRING, 0, w.as_ptr() as isize);
}

unsafe fn combo_set(h: HWND, idx: usize) {
    SendMessageW(h, CB_SETCURSEL, idx, 0);
}

unsafe fn combo_item_text(h: HWND, item_id: u32) -> String {
    if item_id == u32::MAX {
        return get_text(h);
    }
    let len = SendMessageW(h, CB_GETLBTEXTLEN, item_id as usize, 0);
    if len < 0 {
        return String::new();
    }
    let mut buf = vec![0u16; len as usize + 1];
    let n = SendMessageW(h, CB_GETLBTEXT, item_id as usize, buf.as_mut_ptr() as isize);
    if n < 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..n as usize])
}

unsafe fn list_add(h: HWND, s: &str) {
    let w = wide(s);
    SendMessageW(h, LB_ADDSTRING, 0, w.as_ptr() as isize);
}

unsafe fn is_checked(h: HWND) -> bool {
    SendMessageW(h, BM_GETCHECK, 0, 0) == 1
}

unsafe fn msgbox(hwnd: HWND, text: &str, flags: u32) -> i32 {
    MessageBoxW(
        hwnd,
        wide(text).as_ptr(),
        wide("padmate lite").as_ptr(),
        flags,
    )
}

fn canonical_chord(text: &str) -> Result<String, String> {
    let chord = keys::parse_chord(text).map_err(|e| format!("按键格式无效（{text}）：{e}"))?;
    let mut parts = Vec::new();
    for k in &chord.keys {
        let t = match k {
            ChordKey::Vk(v) => keys::vk_to_token(*v),
            ChordKey::Wheel { delta, horizontal } => {
                if *horizontal {
                    if *delta < 0 {
                        "WheelLeft"
                    } else {
                        "WheelRight"
                    }
                } else if *delta < 0 {
                    "WheelDown"
                } else {
                    "WheelUp"
                }
                .to_string()
            }
            ChordKey::Mouse(b) => match b {
                0 => "MouseLeft",
                1 => "MouseRight",
                2 => "MouseMiddle",
                3 => "Mouse4",
                _ => "Mouse5",
            }
            .to_string(),
        };
        parts.push(t);
    }
    if parts.is_empty() {
        Err("按键不能为空".to_string())
    } else {
        Ok(parts.join("+"))
    }
}

fn action_summary(a: &Value) -> String {
    match a.get("type").and_then(|v| v.as_str()) {
        Some("keys") => {
            let keys = a.get("keys").and_then(|v| v.as_str()).unwrap_or("?");
            let mode = match a.get("mode").and_then(|v| v.as_str()) {
                Some("tap") => "点按",
                Some("hold") => "长按",
                _ => "自动",
            };
            format!("按键 {keys}（{mode}）")
        }
        Some("layer") => {
            let layer = a.get("layer").and_then(|v| v.as_str()).unwrap_or("?");
            let is_hold = a.get("op").and_then(|v| v.as_str()) == Some("hold");
            if is_hold {
                if layer == "__wheel_ls" || layer == "__wheel_rs" {
                    "长按呼出轮盘".to_string()
                } else {
                    format!("长按后打开层 {layer}")
                }
            } else {
                format!("按住时打开层 {layer}")
            }
        }
        Some("script") => "脚本动作（保留但不执行）".to_string(),
        Some(other) => format!("未支持的动作 {other}"),
        None => "（空）".to_string(),
    }
}

/// Multi-line detail for the side panel next to the controller picture.
fn binding_detail(b: &Value) -> String {
    if b.get("block").and_then(|v| v.as_bool()).unwrap_or(false) {
        return "已屏蔽：这个按键在此范围内不触发动作，也不透传下层。".to_string();
    }
    let mut lines: Vec<String> = Vec::new();
    if let Some(label) = b.get("label").and_then(|v| v.as_str()) {
        if !label.is_empty() {
            lines.push(format!("标签：{label}"));
        }
    }
    let mut any = false;
    for (name, slot) in [
        ("轻按 press", b.get("press")),
        ("点按 tap", b.get("tap")),
        ("长按 hold", b.get("hold")),
    ] {
        if let Some(a) = slot {
            if !a.is_null() {
                lines.push(format!("{name}：{}", action_summary(a)));
                any = true;
            }
        }
    }
    if !any {
        lines.push("（未设置）".to_string());
    }
    lines.join("\n")
}

/// Controls that the drawn controller does not show (stick rotation knobs).
/// They are still selectable through a combo box under the side panel.
const UNPICTURED_CONTROLS: [&str; 4] = ["ls.cw", "ls.ccw", "rs.cw", "rs.ccw"];

fn unpictured_controls() -> Vec<usize> {
    UNPICTURED_CONTROLS
        .iter()
        .filter_map(|name| CONTROLS.iter().position(|c| c == name))
        .collect()
}

// ---- binding dialog forms -------------------------------------------------

#[derive(Clone, Default)]
struct ActionForm {
    typ: usize,
    keys: String,
    mode: usize,
    layer: String,
    op: usize,
}

impl ActionForm {
    fn from_value(a: Option<&Value>) -> Self {
        let Some(a) = a else {
            return Self::default();
        };
        let typ = match a.get("type").and_then(|v| v.as_str()) {
            Some("keys") => 1usize,
            Some("layer") => 2,
            _ => 0,
        };
        Self {
            typ,
            keys: a.get("keys").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            mode: match a.get("mode").and_then(|v| v.as_str()) {
                Some("tap") => 1,
                Some("hold") => 2,
                _ => 0,
            },
            layer: a.get("layer").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            op: if a.get("op").and_then(|v| v.as_str()) == Some("hold") {
                1
            } else {
                0
            },
        }
    }
}

#[derive(Clone, Default)]
struct BindForm {
    label: String,
    block: bool,
    press: ActionForm,
    tap: ActionForm,
    hold: ActionForm,
}

impl BindForm {
    fn from_value(v: &Value) -> Self {
        Self {
            label: v.get("label").and_then(|x| x.as_str()).unwrap_or("").to_string(),
            block: v.get("block").and_then(|x| x.as_bool()).unwrap_or(false),
            press: ActionForm::from_value(v.get("press")),
            tap: ActionForm::from_value(v.get("tap")),
            hold: ActionForm::from_value(v.get("hold")),
        }
    }
}

struct BindCtx {
    hinst: HINSTANCE,
    font: HFONT,
    form: BindForm,
    saved: bool,
}

const ACTION_TYPES: [&str; 3] = ["无（不映射这个手势）", "按键组合（keys）", "切换层（layer）"];
const ACTION_MODES: [&str; 3] = ["自动（默认规则）", "点按（tap）", "长按（hold）"];
const ACTION_OPS: [&str; 2] = ["按住时打开（press）", "长按后打开（hold）"];

unsafe fn dlg_child(
    hwnd: HWND,
    hinst: HINSTANCE,
    font: HFONT,
    class: &str,
    text: &str,
    style: u32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: usize,
) -> HWND {
    let hc = CreateWindowExW(
        0,
        wide(class).as_ptr(),
        wide(text).as_ptr(),
        style,
        x,
        y,
        w,
        h,
        hwnd,
        id as HMENU,
        hinst,
        std::ptr::null(),
    );
    if !hc.is_null() {
        SendMessageW(hc, WM_SETFONT, font as usize, 1);
    }
    hc
}

unsafe fn dlg_update_enabled(hwnd: HWND) {
    for prefix in [DLG_PREFIX_P, DLG_PREFIX_T, DLG_PREFIX_H] {
        let typ = combo_idx(ctrl(hwnd, prefix + 0));
        EnableWindow(ctrl(hwnd, prefix + 1), (typ == 1) as i32);
        EnableWindow(ctrl(hwnd, prefix + 2), (typ == 1) as i32);
        EnableWindow(ctrl(hwnd, prefix + 3), (typ == 2) as i32);
        EnableWindow(ctrl(hwnd, prefix + 4), (typ == 2) as i32);
    }
}

unsafe fn dlg_read_form(hwnd: HWND) -> BindForm {
    let mut f = BindForm::default();
    f.label = ctrl_text(hwnd, DLG_LABEL);
    f.block = is_checked(ctrl(hwnd, DLG_BLOCK));
    for (prefix, dest) in [
        (DLG_PREFIX_P, &mut f.press as *mut ActionForm),
        (DLG_PREFIX_T, &mut f.tap as *mut ActionForm),
        (DLG_PREFIX_H, &mut f.hold as *mut ActionForm),
    ] {
        let a = &mut *dest;
        a.typ = combo_idx(ctrl(hwnd, prefix + 0));
        a.keys = ctrl_text(hwnd, prefix + 1);
        a.mode = combo_idx(ctrl(hwnd, prefix + 2));
        a.layer = ctrl_text(hwnd, prefix + 3);
        a.op = combo_idx(ctrl(hwnd, prefix + 4));
    }
    f
}

unsafe fn dlg_build(hwnd: HWND, ctx: &BindCtx) {
    let hinst = ctx.hinst;
    let font = ctx.font;
    let f = &ctx.form;
    let lbl_style = WS_CHILD | WS_VISIBLE | 0x80u32;
    let btn_style = WS_CHILD | WS_VISIBLE | WS_TABSTOP;
    let edit_style = WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL as u32;
    let combo_style = WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST as u32;

    dlg_child(hwnd, hinst, font, "STATIC", "标签（可选）", lbl_style, 16, 38, 80, 20, 0);
    dlg_child(hwnd, hinst, font, "EDIT", &f.label, edit_style, 104, 34, 260, 24, DLG_LABEL);
    let chk = dlg_child(
        hwnd,
        hinst,
        font,
        "BUTTON",
        "屏蔽此输入（block）",
        btn_style | BS_AUTOCHECKBOX as u32,
        384,
        36,
        180,
        22,
        DLG_BLOCK,
    );
    SendMessageW(chk, BM_SETCHECK, f.block as usize, 0);

    for (group_index, (prefix, title, gtop, form)) in [
        (DLG_PREFIX_P, "轻按 press（按下立即触发）", 68i32, &f.press),
        (DLG_PREFIX_T, "点按 tap（松手时触发）", 200i32, &f.tap),
        (DLG_PREFIX_H, "长按 hold（按住达到阈值触发）", 332i32, &f.hold),
    ]
    .into_iter()
    .enumerate()
    {
        let _ = group_index;
        dlg_child(
            hwnd,
            hinst,
            font,
            "BUTTON",
            title,
            WS_CHILD | WS_VISIBLE | BS_GROUPBOX as u32,
            16,
            gtop,
            552,
            128,
            0,
        );
        let r1 = gtop + 16;
        dlg_child(hwnd, hinst, font, "STATIC", "动作", lbl_style, 30, r1 + 4, 40, 20, 0);
        let cb = dlg_child(
            hwnd,
            hinst,
            font,
            "COMBOBOX",
            "",
            combo_style,
            74,
            r1,
            170,
            120,
            prefix,
        );
        for t in ACTION_TYPES {
            combo_add(cb, t);
        }
        combo_set(cb, form.typ.min(2));
        dlg_child(hwnd, hinst, font, "STATIC", "方式", lbl_style, 254, r1 + 4, 40, 20, 0);
        let mc = dlg_child(
            hwnd,
            hinst,
            font,
            "COMBOBOX",
            "",
            combo_style,
            298,
            r1,
            130,
            160,
            prefix + 2,
        );
        for t in ACTION_MODES {
            combo_add(mc, t);
        }
        combo_set(mc, form.mode.min(2));

        let r2 = gtop + 44;
        dlg_child(hwnd, hinst, font, "STATIC", "按键", lbl_style, 30, r2 + 4, 40, 20, 0);
        dlg_child(hwnd, hinst, font, "EDIT", &form.keys, edit_style, 72, r2, 260, 24, prefix + 1);
        dlg_child(
            hwnd,
            hinst,
            font,
            "STATIC",
            "例: LCtrl+Z / Space / F13",
            lbl_style,
            342,
            r2 + 4,
            220,
            20,
            0,
        );

        let r3 = gtop + 72;
        dlg_child(hwnd, hinst, font, "STATIC", "层名", lbl_style, 30, r3 + 4, 40, 20, 0);
        dlg_child(hwnd, hinst, font, "EDIT", &form.layer, edit_style, 72, r3, 230, 24, prefix + 3);
        dlg_child(hwnd, hinst, font, "STATIC", "打开", lbl_style, 320, r3 + 4, 40, 20, 0);
        let oc = dlg_child(
            hwnd,
            hinst,
            font,
            "COMBOBOX",
            "",
            combo_style,
            366,
            r3,
            190,
            140,
            prefix + 4,
        );
        for t in ACTION_OPS {
            combo_add(oc, t);
        }
        combo_set(oc, form.op.min(1));

        let r4 = gtop + 100;
        dlg_child(
            hwnd,
            hinst,
            font,
            "STATIC",
            "“无”=删除手势；层名须在 layers 中存在。",
            lbl_style,
            30,
            r4,
            520,
            20,
            0,
        );
    }

    dlg_child(
        hwnd,
        hinst,
        font,
        "BUTTON",
        "保存",
        btn_style | BS_DEFPUSHBUTTON as u32,
            350,
            470,
        90,
        30,
        IDOK as usize,
    );
    dlg_child(
        hwnd,
        hinst,
        font,
        "BUTTON",
        "取消",
        btn_style | BS_PUSHBUTTON as u32,
        454,
        470,
        90,
        30,
        IDCANCEL as usize,
    );
    dlg_update_enabled(hwnd);
}

unsafe extern "system" fn dlg_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CREATE => {
            let cs = &*(lparam as *const CREATESTRUCTW);
            let p = cs.lpCreateParams as *mut BindCtx;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, p as isize);
            if !p.is_null() {
                dlg_build(hwnd, &*p);
            }
            0
        }
        WM_COMMAND => {
            let id = (wparam & 0xFFFF) as usize;
            let code = ((wparam >> 16) & 0xFFFF) as u16;
            if id == IDOK as usize && code == BN_CLICKED as u16 {
                let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut BindCtx;
                if !p.is_null() {
                    (*p).form = dlg_read_form(hwnd);
                    (*p).saved = true;
                }
                DestroyWindow(hwnd);
            } else if id == IDCANCEL as usize && code == BN_CLICKED as u16 {
                DestroyWindow(hwnd);
            } else if (id == DLG_PREFIX_P || id == DLG_PREFIX_T || id == DLG_PREFIX_H)
                && code == CBN_SELCHANGE as u16
            {
                dlg_update_enabled(hwnd);
            }
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

// ---- main window state ----------------------------------------------------

struct Ui {
    hwnd: HWND,
    hinst: HINSTANCE,
    rt: Arc<Runtime>,
    font: HFONT,
    font_title: HFONT,
    font_small: HFONT,
    font_icon: HFONT,
    brush_bg: HBRUSH,
    brush_field: HBRUSH,
    brush_list: HBRUSH,
    children: Vec<HWND>,
    status_hwnd: HWND,
    tray_icon: HICON,
    tray_added: bool,
    page: Page,
    edit_profile: Option<String>,
    key_sel: usize,
    last_status: String,
    flash: String,
    flash_until: Option<Instant>,
    last_flash: String,
    radial: Option<crate::radial::RadialHud>,
    last_connected: bool,
}

impl Ui {
    unsafe fn new(
        rt: Arc<Runtime>,
        hinst: HINSTANCE,
        font: HFONT,
        font_title: HFONT,
        font_small: HFONT,
        font_icon: HFONT,
    ) -> *mut Ui {
        Box::into_raw(Box::new(Ui {
            hwnd: std::ptr::null_mut(),
            hinst,
            rt,
            font,
            font_title,
            font_small,
            font_icon,
            brush_bg: CreateSolidBrush(C_BG),
            brush_field: CreateSolidBrush(C_FIELD),
            brush_list: CreateSolidBrush(C_SURFACE2),
            children: Vec::new(),
            status_hwnd: std::ptr::null_mut(),
            tray_icon: LoadIconW(hinst, IDI_APPLICATION),
            tray_added: false,
            page: Page::Keys,
            edit_profile: None,
            key_sel: 0,
            last_status: String::new(),
            flash: String::new(),
            flash_until: None,
            last_flash: String::new(),
            radial: None,
            last_connected: false,
        }))
    }

    unsafe fn add_child(
        &mut self,
        class: &str,
        text: &str,
        style: u32,
        ex: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        id: usize,
        font: HFONT,
    ) -> HWND {
        let child = CreateWindowExW(
            ex,
            wide(class).as_ptr(),
            wide(text).as_ptr(),
            style,
            x,
            y,
            w,
            h,
            self.hwnd,
            id as HMENU,
            self.hinst,
            std::ptr::null(),
        );
        if !child.is_null() {
            SendMessageW(child, WM_SETFONT, font as usize, 1);
        }
        self.children.push(child);
        child
    }

    unsafe fn label(&mut self, x: i32, y: i32, w: i32, h: i32, text: &str) -> HWND {
        let f = self.font;
        self.add_child(
            "STATIC",
            text,
            WS_CHILD | WS_VISIBLE | 0x80u32,
            0,
            x,
            y,
            w,
            h,
            0,
            f,
        )
    }

    unsafe fn button(&mut self, x: i32, y: i32, w: i32, h: i32, text: &str, id: usize) -> HWND {
        let f = self.font;
        self.add_child(
            "BUTTON",
            text,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW as u32,
            0,
            x,
            y,
            w,
            h,
            id,
            f,
        )
    }

    unsafe fn checkbox(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        text: &str,
        checked: bool,
        id: usize,
    ) -> HWND {
        let f = self.font;
        let c = self.add_child(
            "BUTTON",
            text,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX as u32,
            0,
            x,
            y,
            w,
            h,
            id,
            f,
        );
        SendMessageW(c, BM_SETCHECK, checked as usize, 0);
        theme_control(c, "DarkMode_CFD");
        c
    }

    unsafe fn edit(&mut self, x: i32, y: i32, w: i32, h: i32, text: &str, id: usize) -> HWND {
        let f = self.font;
        self.add_child(
            "EDIT",
            text,
            WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL as u32,
            0,
            x,
            y,
            w,
            h,
            id,
            f,
        )
    }

    unsafe fn combo(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        list_h: i32,
        items: &[String],
        sel: Option<usize>,
        id: usize,
    ) -> HWND {
        let f = self.font;
        let c = self.add_child(
            "COMBOBOX",
            "",
            WS_CHILD
                | WS_VISIBLE
                | WS_TABSTOP
                | WS_VSCROLL
                | CBS_DROPDOWNLIST as u32
                | CBS_OWNERDRAWFIXED as u32
                | CBS_HASSTRINGS as u32,
            0,
            x,
            y,
            w,
            list_h,
            id,
            f,
        );
        untheme_control(c);
        for it in items {
            combo_add(c, it);
        }
        if let Some(s) = sel {
            if s < items.len() {
                combo_set(c, s);
            }
        }
        c
    }

    unsafe fn listbox(&mut self, x: i32, y: i32, w: i32, h: i32, id: usize) -> HWND {
        let f = self.font;
        self.add_child(
            "LISTBOX",
            "",
            WS_CHILD
                | WS_VISIBLE
                | WS_BORDER
                | WS_VSCROLL
                | WS_TABSTOP
                | (LBS_NOTIFY as u32)
                | (LBS_NOINTEGRALHEIGHT as u32)
                | (LBS_HASSTRINGS as u32),
            0,
            x,
            y,
            w,
            h,
            id,
            f,
        )
    }

    // ---- tray -------------------------------------------------------------

    unsafe fn tray_add(&mut self) {
        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = self.hwnd;
        nid.uID = 1;
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = TRAY_MSG;
        nid.hIcon = self.tray_icon;
        let tip = wide("padmate lite — 手柄映射");
        let n = tip.len().min(127);
        nid.szTip[..n].copy_from_slice(&tip[..n]);
        Shell_NotifyIconW(NIM_ADD, &nid);
        self.tray_added = true;
    }

    unsafe fn tray_remove(&mut self) {
        if self.tray_added {
            let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
            nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = self.hwnd;
            nid.uID = 1;
            Shell_NotifyIconW(NIM_DELETE, &nid);
            self.tray_added = false;
        }
    }

    unsafe fn show_window(&self) {
        ShowWindow(self.hwnd, SW_SHOW);
        SetForegroundWindow(self.hwnd);
    }

    // ---- data helpers ----------------------------------------------------

    fn data_dir(&self) -> PathBuf {
        profile::data_dir()
    }

    fn profile(&self) -> Option<Value> {
        let id = self.edit_profile.as_ref()?;
        let data = self.data_dir();
        let profiles = list_profiles(&data);
        let e = profiles.iter().find(|p| &p.id == id)?;
        load_json(&e.path).ok()
    }

    fn profile_path(&self) -> Option<PathBuf> {
        let id = self.edit_profile.as_ref()?;
        let data = self.data_dir();
        list_profiles(&data)
            .into_iter()
            .find(|p| &p.id == id)
            .map(|p| p.path)
    }

    unsafe fn message(&self, text: &str, flags: u32) -> i32 {
        msgbox(self.hwnd, text, flags)
    }

    unsafe fn save_profile_value(&mut self, value: &Value) -> bool {
        let Some(path) = self.profile_path() else {
            self.message("没有选中的配置", MB_OK | MB_ICONERROR);
            return false;
        };
        match save_json(&path, value) {
            Ok(_) => {
                self.rt.request_reload();
                true
            }
            Err(e) => {
                self.message(&format!("保存失败：{e}"), MB_OK | MB_ICONERROR);
                false
            }
        }
    }

    // ---- building --------------------------------------------------------

    unsafe fn destroy_children(&mut self) {
        for h in self.children.drain(..) {
            if !h.is_null() {
                DestroyWindow(h);
            }
        }
    }

    unsafe fn on_create(&mut self) {
        apply_dark_titlebar(self.hwnd);
        SetTimer(self.hwnd, TIMER_ID, 300, None);
        SetTimer(self.hwnd, HUD_TIMER_ID, 16, None);
        self.tray_add();
        self.build();
    }

    unsafe fn build(&mut self) {
        self.destroy_children();
        self.status_hwnd = std::ptr::null_mut();
        self.build_header();
        let page_first = self.children.len();
        match self.page {
            Page::Keys => self.build_keys_page(),
            Page::Sticks => self.build_sticks_page(),
            Page::Wheel => self.build_wheel_page(),
            Page::Apps => self.build_programs_page(),
            Page::Look => self.build_look_page(),
            Page::Settings => self.build_settings_page(),
        }
        // The native pages were laid out for a 940x700 client area starting at
        // the left edge. The dark shell adds a 64px rail and a 60px top bar, so
        // move the freshly-created page controls as a group instead of
        // rewriting every page's coordinates.
        let page_children: Vec<HWND> = self.children[page_first..].to_vec();
        for h in page_children {
            if h.is_null() {
                continue;
            }
            let mut r: RECT = std::mem::zeroed();
            GetWindowRect(h, &mut r);
            let mut p = POINT {
                x: r.left,
                y: r.top,
            };
            ScreenToClient(self.hwnd, &mut p);
            SetWindowPos(
                h,
                std::ptr::null_mut(),
                p.x + PAGE_DX,
                p.y + PAGE_DY,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        let mut cr: RECT = std::mem::zeroed();
        GetClientRect(self.hwnd, &mut cr);
        let cw = cr.right - cr.left;
        let ch = cr.bottom - cr.top;
        self.status_hwnd = self.add_child(
            "STATIC",
            "",
            WS_CHILD | WS_VISIBLE | 0x80u32,
            0,
            RAIL_W + 20,
            ch - 27,
            cw - RAIL_W - 40,
            20,
            IDC_STATUS,
            self.font,
        );
        self.last_status.clear();
        self.refresh_status();
        InvalidateRect(self.hwnd, std::ptr::null(), 1);
        // Repaint needs a few protected pages after this build; trim once the
        // page has actually painted instead of trimming before the first
        // WM_PAINT (which just lets the working set grow straight back).
        if !self.hwnd.is_null() {
            SetTimer(self.hwnd, TRIM_TIMER_ID, 500, None);
        }
    }

    unsafe fn build_header(&mut self) {
        let data = self.data_dir();
        let profiles = list_profiles(&data);
        if self
            .edit_profile
            .as_ref()
            .map_or(true, |id| !profiles.iter().any(|p| &p.id == id))
        {
            self.edit_profile = profiles.first().map(|p| p.id.clone());
        }
        let items: Vec<String> = profiles
            .iter()
            .map(|p| format!("{}  ({})", p.name, p.id))
            .collect();
        let sel = profiles
            .iter()
            .position(|p| Some(&p.id) == self.edit_profile.as_ref());
        let combo = self.combo(124, 10, 230, 220, &items, sel, IDC_PROFILE_COMBO);
        if profiles.is_empty() {
            combo_add(combo, "（没有配置文件）");
            combo_set(combo, 0);
        }
        self.button(372, 15, 82, 28, "新建配置", IDC_BTN_NEW_PROFILE);
        self.button(462, 15, 82, 28, "重新载入", IDC_BTN_RELOAD);
    }

    // ---- keys page -------------------------------------------------------

    unsafe fn build_keys_page(&mut self) {
        let Some(profile) = self.profile() else {
            self.label(16, 134, 860, 24, "没有可编辑的配置。请点击上方“新建配置”。");
            return;
        };
        let data = self.data_dir();
        let cfg = read_config(&data);
        let fk = cfg.function_key.clone();
        let fk_label = control_label(&fk).to_string();
        let layer = "base";

        self.label(16, 128, 58, 20, "编辑范围");
        self.label(80, 128, 180, 20, "平时按键（layers.base）");
        let note = format!(
            "功能键 {fk_label}（{fk}）：按住时推动摇杆选择轮盘方向（先推动的一只接管本轮），其他按键仍按平时映射。"
        );
        self.label(266, 126, 680, 20, &note);

        if self.key_sel >= CONTROLS.len() {
            self.key_sel = 0;
        }

        // Bit i is set when CONTROLS[i] has a mapping in the current scope.
        let mut mapped: u64 = 0;
        for (i, control) in CONTROLS.iter().enumerate() {
            if *control != fk.as_str() && layer_binding(&profile, layer, control).is_some() {
                mapped |= 1u64 << i;
            }
        }
        let view = crate::controller_view::create(
            self.hwnd,
            self.hinst,
            16,
            152,
            crate::controller_view::WIDTH,
            crate::controller_view::HEIGHT,
            self.key_sel,
            mapped,
        );
        if view.is_null() {
            self.label(16, 300, 580, 24, "手柄图片暂时无法显示。");
        } else {
            SetWindowLongPtrW(view, GWLP_ID, IDC_KEY_VIEW as isize);
            self.children.push(view);
        }

        // ---- right-hand side panel --------------------------------------
        const RX: i32 = 612;
        const RW: i32 = 312;
        let control = CONTROLS[self.key_sel.min(CONTROLS.len() - 1)].to_string();
        let is_fk = control == fk;
        let detail = if is_fk {
            "功能键：按住时摇杆临时进入轮盘选择（可用斜向），本身不触发映射；松开后恢复平时摇杆行为。".to_string()
        } else {
            match layer_binding(&profile, layer, &control) {
                Some(b) => binding_detail(b),
                None => "（未设置）".to_string(),
            }
        };
        self.label(RX, 154, RW, 18, "当前选中（单击左图或双击编辑）");
        let title_text = control_label(&control).to_string();
        self.add_child(
            "STATIC",
            &title_text,
            WS_CHILD | WS_VISIBLE | 0x80u32,
            0,
            RX,
            170,
            RW,
            34,
            IDC_KEY_TITLE,
            self.font_title,
        );
        let meta_text = if is_fk {
                format!("控制名：{control} · 功能键")
            } else {
                format!("控制名：{control}")
            };
        self.add_child(
            "STATIC",
            &meta_text,
            WS_CHILD | WS_VISIBLE | 0x80u32,
            0,
            RX,
            206,
            RW,
            20,
            IDC_KEY_META,
            self.font,
        );
        self.add_child(
            "STATIC",
            &detail,
            WS_CHILD | WS_VISIBLE | 0x80u32,
            0,
            RX,
            228,
            RW,
            56,
            IDC_KEY_DETAIL,
            self.font,
        );
        let h_edit = self.button(RX, 288, 198, 32, "编辑此按键…", IDC_KEY_EDIT);
        let h_clear = self.button(RX + 206, 288, 106, 32, "清除映射", IDC_KEY_CLEAR);
        if is_fk {
            EnableWindow(h_edit, 0);
            EnableWindow(h_clear, 0);
        }

        self.label(RX, 332, RW, 18, "图片上没有的按键（旋钮等）");
        let extras = unpictured_controls();
        let mut extra_items = vec!["— 旋钮 / 其它 —".to_string()];
        for idx in extras.iter() {
            let c = CONTROLS[*idx];
            extra_items.push(format!("{}（{c}）", control_label(c)));
        }
        let extra_sel = extras.iter().position(|i| *i == self.key_sel).map_or(0, |j| j + 1);
        self.combo(RX, 352, RW, 220, &extra_items, Some(extra_sel), IDC_KEY_EXTRA);
        self.add_child(
            "STATIC",
            "鼠标指向：—",
            WS_CHILD | WS_VISIBLE | 0x80u32,
            0,
            RX,
            386,
            RW,
            18,
            IDC_KEY_HOVER,
            self.font,
        );
        self.label(
            RX,
            410,
            RW,
            120,
            "单击手柄图上的按键即可选中，双击图片可直接编辑。\n摇杆：中心=按下，外圈箭头=方向（含 4 个斜向）。\n每个按键可设 轻按 press / 点按 tap / 长按 hold。\n保存后立即写入 profile.json 并热重载；\n脚本类动作保留在 JSON 中但不执行。",
        );
    }

    /// Update the side panel in place after a click on the picture.  Keeping
    /// the same child windows alive (instead of rebuilding the page) is what
    /// lets the view detect a double click and lets the user click repeatedly
    /// without the controls flickering.
    unsafe fn select_key_control(&mut self, sel: usize) {
        if self.page != Page::Keys || sel >= CONTROLS.len() {
            return;
        }
        let Some(profile) = self.profile() else {
            return;
        };
        let layer = "base";
        let fk = read_config(&self.data_dir()).function_key;
        let control = CONTROLS[sel].to_string();
        let is_fk = control == fk;
        let detail = if is_fk {
            "功能键：按住时摇杆临时进入轮盘选择（可用斜向），本身不触发映射；松开后恢复平时摇杆行为。".to_string()
        } else {
            match layer_binding(&profile, layer, &control) {
                Some(b) => binding_detail(b),
                None => "（未设置）".to_string(),
            }
        };
        self.key_sel = sel;
        let h_title = self.ctrl(IDC_KEY_TITLE);
        if !h_title.is_null() {
            set_text(h_title, control_label(&control));
        }
        let h_meta = self.ctrl(IDC_KEY_META);
        if !h_meta.is_null() {
            set_text(
                h_meta,
                &if is_fk {
                    format!("控制名：{control} · 功能键")
                } else {
                    format!("控制名：{control}")
                },
            );
        }
        let h_detail = self.ctrl(IDC_KEY_DETAIL);
        if !h_detail.is_null() {
            set_text(h_detail, &detail);
        }
        let h_view = self.ctrl(IDC_KEY_VIEW);
        if !h_view.is_null() {
            crate::controller_view::set_selected(h_view, sel);
        }
        let h_edit = self.ctrl(IDC_KEY_EDIT);
        if !h_edit.is_null() {
            EnableWindow(h_edit, if is_fk { 0 } else { 1 });
        }
        let h_clear = self.ctrl(IDC_KEY_CLEAR);
        if !h_clear.is_null() {
            EnableWindow(h_clear, if is_fk { 0 } else { 1 });
        }
        let h_extra = self.ctrl(IDC_KEY_EXTRA);
        if !h_extra.is_null() {
            let extras = unpictured_controls();
            let idx = extras.iter().position(|i| *i == sel).map_or(0, |j| j + 1);
            SendMessageW(h_extra, CB_SETCURSEL, idx, 0);
        }
    }

    unsafe fn open_binding_dialog(&mut self) -> bool {
        let Some(profile) = self.profile() else {
            return false;
        };
        let control = CONTROLS[self.key_sel.min(CONTROLS.len() - 1)].to_string();
        let data = self.data_dir();
        if control == read_config(&data).function_key {
            self.message(
                "功能键用于按住时呼出轮盘，本身不能绑定映射。\n要更换功能键，请到“设置”页修改。",
                MB_OK | MB_ICONINFORMATION,
            );
            return false;
        }
        let layer = "base";
        let existing = layer_binding(&profile, layer, &control).cloned().unwrap_or_else(|| json!({}));
        let form = BindForm::from_value(&existing);
        let ctx = Box::new(BindCtx {
            hinst: self.hinst,
            font: self.font,
            form,
            saved: false,
        });
        let mut rect: RECT = std::mem::zeroed();
        GetWindowRect(self.hwnd, &mut rect);
        let w = 610i32;
        let h = 570i32;
        let x = rect.left + ((rect.right - rect.left) - w) / 2;
        let y = rect.top + ((rect.bottom - rect.top) - h) / 2;
        let title = format!("编辑按键 — {}（{}）", control_label(&control), control);
        let dlg = CreateWindowExW(
            WS_EX_DLGMODALFRAME,
            wide(DLG_CLASS).as_ptr(),
            wide(&title).as_ptr(),
            WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_VISIBLE,
            x,
            y,
            w,
            h,
            self.hwnd,
            std::ptr::null_mut(),
            self.hinst,
            &*ctx as *const BindCtx as *const c_void,
        );
        if dlg.is_null() {
            return false;
        }
        EnableWindow(self.hwnd, 0);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            if IsDialogMessageW(dlg, &mut msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        EnableWindow(self.hwnd, 1);
        SetForegroundWindow(self.hwnd);
        if ctx.saved {
            let form = ctx.form.clone();
            drop(ctx);
            self.apply_binding_form(&control, layer, &form);
            true
        } else {
            false
        }
    }

    unsafe fn apply_binding_form(&mut self, control: &str, layer: &str, form: &BindForm) {
        let Some(mut profile) = self.profile() else {
            return;
        };
        let mut new_map: Map<String, Value> = layer_binding(&profile, layer, control)
            .and_then(|v| v.as_object())
            .cloned()
            .unwrap_or_default();

        let mut press_action: Option<Value> = None;
        let mut tap_action: Option<Value> = None;
        let mut hold_action: Option<Value> = None;
        if form.press.typ != 0 {
            match build_action(&form.press, &profile) {
                Ok(v) => press_action = v,
                Err(e) => {
                    self.message(&format!("轻按动作无效：{e}"), MB_OK | MB_ICONERROR);
                    return;
                }
            }
        }
        if form.tap.typ != 0 {
            match build_action(&form.tap, &profile) {
                Ok(v) => tap_action = v,
                Err(e) => {
                    self.message(&format!("点按动作无效：{e}"), MB_OK | MB_ICONERROR);
                    return;
                }
            }
        }
        if form.hold.typ != 0 {
            match build_action(&form.hold, &profile) {
                Ok(v) => hold_action = v,
                Err(e) => {
                    self.message(&format!("长按动作无效：{e}"), MB_OK | MB_ICONERROR);
                    return;
                }
            }
        }
        let label = form.label.trim();
        if !form.block
            && label.is_empty()
            && press_action.is_none()
            && tap_action.is_none()
            && hold_action.is_none()
        {
            remove_binding(&mut profile, layer, control);
        } else {
            new_map.remove("label");
            new_map.remove("block");
            new_map.remove("press");
            new_map.remove("tap");
            new_map.remove("hold");
            if form.block {
                new_map.insert("block".to_string(), json!(true));
            }
            if !label.is_empty() {
                new_map.insert("label".to_string(), json!(label));
            }
            if let Some(a) = press_action {
                new_map.insert("press".to_string(), a);
            }
            if let Some(a) = tap_action {
                new_map.insert("tap".to_string(), a);
            }
            if let Some(a) = hold_action {
                new_map.insert("hold".to_string(), a);
            }
            set_binding_raw(&mut profile, layer, control, Value::Object(new_map));
        }
        if self.save_profile_value(&profile) {
            self.flash = "按键已保存".to_string();
            self.build();
        }
    }

    unsafe fn clear_selected_binding(&mut self) {
        let Some(mut profile) = self.profile() else {
            return;
        };
        let control = CONTROLS[self.key_sel.min(CONTROLS.len() - 1)].to_string();
        let layer = "base";
        let existing = layer_binding(&profile, layer, &control).is_some();
        if !existing {
            self.message("当前范围里这个按键没有映射。", MB_OK | MB_ICONINFORMATION);
            return;
        }
        let text = format!(
            "确定清除 {}（{}）在平时按键 base 里的整条映射吗？\n（轮盘方向快捷键在“轮盘”页单独设置。）",
            control_label(&control),
            control,
        );
        if self.message(&text, MB_YESNO | MB_ICONQUESTION) != IDYES {
            return;
        }
        remove_binding(&mut profile, layer, &control);
        if self.save_profile_value(&profile) {
            self.flash = "已清除映射".to_string();
            self.build();
        }
    }

    // ---- sticks page -----------------------------------------------------

    unsafe fn build_sticks_page(&mut self) {
        let Some(profile) = self.profile() else {
            self.label(16, 134, 860, 24, "没有可编辑的配置。请先“新建配置”。");
            return;
        };
        for i in 0..2 {
            let stick = if i == 0 { "ls" } else { "rs" };
            let title = if i == 0 { "左摇杆（ls）" } else { "右摇杆（rs）" };
            let gx = if i == 0 { 16 } else { 452 };
            let gy = 118;
            let f = self.font;
            self.add_child(
                "BUTTON",
                title,
                WS_CHILD | WS_VISIBLE | BS_GROUPBOX as u32,
                0,
                gx,
                gy,
                430,
                450,
                0,
                f,
            );
            let info = analog_info(&profile, stick);
            let base = IDC_STICK_BASE + i * 10;
            self.label(gx + 18, gy + 27, 40, 20, "模式");
            let mitems: Vec<String> = MODE_LABELS.iter().map(|s| s.to_string()).collect();
            self.combo(gx + 62, gy + 20, 350, 260, &mitems, Some(mode_index(info.mode)), base);
            let rows: [(&str, f64); 6] = [
                ("方向阈值（0~1）", info.direction_threshold),
                ("旋钮步进（度/格）", info.knob_step_deg),
                ("死区（0~1）", info.deadzone),
                ("饱和（0~1）", info.saturation),
                ("斜向宽度（度）", info.diagonal_width),
                ("滞回角（度）", info.hysteresis_deg),
            ];
            for (j, (name, val)) in rows.iter().enumerate() {
                let yy = gy + 70 + (j as i32) * 34;
                self.label(gx + 18, yy + 4, 180, 20, name);
                self.edit(gx + 206, yy, 120, 24, &fmt_num(*val), base + 1 + j);
            }
            self.button(gx + 18, gy + 294, 130, 30, "应用摇杆设置", base + 8);
            let stick_name = if i == 0 { "左摇杆" } else { "右摇杆" };
            let tip = format!(
                "提示：{}\n阈值/死区/饱和是 0~1 的比例，且死区应小于方向阈值；斜向宽度、滞回角单位为度。\n旋钮步进是摇杆每转一格的角度（度），范围 1~180。",
                mode_notice(info.mode, stick_name)
            );
            self.label(gx + 18, gy + 336, 396, 100, &tip);
        }
        self.label(
            16,
            574,
            876,
            26,
            "六种模式：standard 标准 / eightWay 八向 / fourWay 四向 / fourWayDiagonal 四向斜向 / knob 旋钮 / mouse 鼠标。轮盘快捷键在按住功能键时临时进入轮盘选择（可用斜向），无需为轮盘改模式。修改后点“应用摇杆设置”保存并立即生效。",
        );
    }

    unsafe fn apply_stick(&mut self, i: usize) {
        let Some(mut profile) = self.profile() else {
            return;
        };
        let stick = if i == 0 { "ls" } else { "rs" };
        let base = IDC_STICK_BASE + i * 10;
        let mode = mode_from_index(combo_idx(self.ctrl(base)));
        let mut vals = [0f64; 6];
        let names = [
            "方向阈值",
            "旋钮步进",
            "死区",
            "饱和",
            "斜向宽度",
            "滞回角",
        ];
        for (j, name) in names.iter().enumerate() {
            let text = ctrl_text(self.hwnd, base + 1 + j);
            let t = text.trim();
            match t.parse::<f64>() {
                Ok(v) if v.is_finite() => vals[j] = v,
                _ => {
                    self.message(&format!("{name} 不是有效数字：{text}"), MB_OK | MB_ICONERROR);
                    return;
                }
            }
        }
        let [thresh, knob, deadzone, saturation, diag_width, hysteresis] = vals;
        let mut err = String::new();
        if !(0.0..=1.0).contains(&thresh) {
            err = "方向阈值必须在 0~1 之间".to_string();
        } else if !(0.0..=1.0).contains(&deadzone) {
            err = "死区必须在 0~1 之间".to_string();
        } else if deadzone >= thresh {
            err = "死区必须小于方向阈值".to_string();
        } else if !(0.0..=1.0).contains(&saturation) {
            err = "饱和必须在 0~1 之间".to_string();
        } else if !(1.0..=180.0).contains(&knob) {
            err = "旋钮步进必须在 1~180 度之间".to_string();
        } else if !(0.0..=45.0).contains(&diag_width) {
            err = "斜向宽度必须在 0~45 度之间".to_string();
        } else if !(0.0..=45.0).contains(&hysteresis) {
            err = "滞回角必须在 0~45 度之间".to_string();
        }
        if !err.is_empty() {
            self.message(&err, MB_OK | MB_ICONERROR);
            return;
        }
        if !profile.get("analog").map(|v| v.is_object()).unwrap_or(false) {
            profile["analog"] = json!({});
        }
        let analog = profile["analog"].as_object_mut().unwrap();
        let entry = analog.entry(stick.to_string()).or_insert_with(|| json!({}));
        if !entry.is_object() {
            *entry = json!({});
        }
        let obj = entry.as_object_mut().unwrap();
        obj.insert("mode".to_string(), json!(MODES[mode_index(mode)]));
        obj.insert("directionThreshold".to_string(), json!(thresh));
        obj.insert("knobStepDeg".to_string(), json!(knob));
        obj.insert("deadzone".to_string(), json!(deadzone));
        obj.insert("saturation".to_string(), json!(saturation));
        obj.insert("diagonalWidth".to_string(), json!(diag_width));
        obj.insert("hysteresisDeg".to_string(), json!(hysteresis));
        if self.save_profile_value(&profile) {
            self.flash = "摇杆设置已保存".to_string();
            self.build();
        }
    }

    // ---- wheel page ------------------------------------------------------

    unsafe fn build_wheel_page(&mut self) {
        let Some(profile) = self.profile() else {
            self.label(16, 134, 860, 24, "没有可编辑的配置。请先“新建配置”。");
            return;
        };
        let data = self.data_dir();
        let fk = read_config(&data).function_key;
        let fk_label = control_label(&fk).to_string();
        for i in 0..2 {
            let stick = if i == 0 { "ls" } else { "rs" };
            let title = if i == 0 { "左摇杆轮盘（ls）" } else { "右摇杆轮盘（rs）" };
            let gx = if i == 0 { 16 } else { 452 };
            let gy = 116;
            let f = self.font;
            self.add_child(
                "BUTTON",
                title,
                WS_CHILD | WS_VISIBLE | BS_GROUPBOX as u32,
                0,
                gx,
                gy,
                430,
                360,
                0,
                f,
            );
            let base = IDC_WHEEL_SHORTCUT_BASE + i * 20;
            let sname = if i == 0 { "左摇杆" } else { "右摇杆" };
            let hold_line = format!("按住 {fk_label}（{fk}）呼出轮盘；方向快捷键可设 4 个或 8 个。");
            self.label(gx + 16, gy + 22, 398, 20, &hold_line);
            let info = analog_info(&profile, stick);
            self.label(gx + 16, gy + 44, 402, 40, &mode_notice(info.mode, sname));
            self.label(gx + 16, gy + 88, 60, 20, "方向");
            self.label(gx + 88, gy + 88, 110, 20, "名称（选填）");
            self.label(gx + 208, gy + 88, 200, 20, "快捷键（如 Ctrl+Z）");
            for (j, dir) in WHEEL_UI_DIRS.iter().enumerate() {
                let yy = gy + 112 + (j as i32) * 28;
                self.label(gx + 16, yy + 4, 70, 20, WHEEL_UI_LABELS[j]);
                let name_h = self.edit(
                    gx + 88,
                    yy,
                    116,
                    24,
                    &wheel_label(&profile, stick, dir),
                    base + 8 + j,
                );
                SendMessageW(name_h, 0x00C5, 24, 0); // EM_SETLIMITTEXT
                self.edit(
                    gx + 208,
                    yy,
                    206,
                    24,
                    &wheel_shortcut(&profile, stick, dir),
                    base + j,
                );
            }
        }
        self.button(16, 482, 130, 30, "保存轮盘设置", IDC_WHEEL_SAVE);
        self.label(
            158,
            478,
            762,
            46,
            "名称只影响显示，留空则显示快捷键。未设快捷键的方向在呼出期间不触发；任一斜向设置了快捷键，该轮盘即显示 8 向。快捷键可填 LCtrl+Z、Space、F13、WheelUp 等。",
        );
    }

    unsafe fn save_wheel_page(&mut self) {
        let Some(mut profile) = self.profile() else {
            return;
        };
        let sticks = ["ls", "rs"];
        let mut shortcuts: [[String; 8]; 2] = Default::default();
        let mut names: [[String; 8]; 2] = Default::default();
        for i in 0..2 {
            let base = IDC_WHEEL_SHORTCUT_BASE + i * 20;
            for j in 0..8 {
                let text = ctrl_text(self.hwnd, base + j);
                let name = ctrl_text(self.hwnd, base + 8 + j);
                names[i][j] = name.trim().chars().take(24).collect();
                let t = text.trim();
                if t.is_empty() {
                    continue;
                }
                match canonical_chord(t) {
                    Ok(c) => shortcuts[i][j] = c,
                    Err(e) => {
                        self.message(
                            &format!(
                                "{}摇杆 {}方向：{e}",
                                if i == 0 { "左" } else { "右" },
                                WHEEL_UI_LABELS[j]
                            ),
                            MB_OK | MB_ICONERROR,
                        );
                        return;
                    }
                }
            }
        }
        // The wheel is now opened only by holding the configured function
        // key. Remove leftovers from the old per-button trigger design so a
        // save here does not keep a second, hidden way to open the wheel.
        detach_wheel_triggers(&mut profile);
        for i in 0..2 {
            for j in 0..8 {
                let dir = WHEEL_UI_DIRS[j];
                set_wheel_shortcut(&mut profile, sticks[i], dir, &shortcuts[i][j]);
                set_wheel_label(&mut profile, sticks[i], dir, &names[i][j]);
            }
        }
        if self.save_profile_value(&profile) {
            self.flash = "轮盘设置已保存".to_string();
            self.build();
        }
    }

    // ---- radial appearance page ------------------------------------------

    unsafe fn build_look_page(&mut self) {
        let cfg = read_radial_config(&self.data_dir());
        self.label(
            16,
            128,
            876,
            20,
            "径向菜单外观：保存后立即生效；本页只写 radial.json，不改动轮盘快捷键和映射。",
        );
        self.label(16, 170, 194, 20, "水平位置 X（0 左 ~ 1 右）");
        self.edit(210, 164, 110, 24, &fmt_num(cfg.x), IDC_LOOK_X);
        self.label(350, 170, 194, 20, "垂直位置 Y（0 上 ~ 1 下）");
        self.edit(545, 164, 110, 24, &fmt_num(cfg.y), IDC_LOOK_Y);
        self.label(16, 214, 300, 20, "大小（0.6 最小 ~ 1.5 最大，默认 0.7）");
        self.edit(340, 208, 100, 24, &fmt_num(cfg.size), IDC_LOOK_SIZE);
        self.label(480, 214, 150, 20, "旋转（0–359 度）");
        self.edit(640, 208, 100, 24, &cfg.rotation.to_string(), IDC_LOOK_ROTATION);
        self.button(16, 252, 130, 30, "保存外观", IDC_LOOK_SAVE);
        self.button(158, 252, 130, 30, "恢复默认外观", IDC_LOOK_RESET);
        self.label(
            16,
            302,
            876,
            252,
            "说明：\n· X / Y 是轮盘左上角在工作区中的位置比例（不会跟随鼠标）：0 在最左/最上，1 在最右/最下，默认 0.5, 0.5 居中；菜单会自动避开屏幕边缘。\n· 大小 0.6–1.5（默认 0.7）；旋转 0–359 度，顺时针修正手柄方向。\n· 轮盘每个方向的名称在“轮盘”页填写；名称只用于显示，实际快捷键保持不变。\n· 修改外观不影响正在使用的配置，也不会重新载入映射。",
        );
    }

    unsafe fn save_look_page(&mut self) {
        let x = match ctrl_text(self.hwnd, IDC_LOOK_X).trim().parse::<f64>() {
            Ok(v) if v.is_finite() => v,
            _ => {
                self.message("水平位置 X 必须是 0 到 1 之间的数字", MB_OK | MB_ICONERROR);
                return;
            }
        };
        let y = match ctrl_text(self.hwnd, IDC_LOOK_Y).trim().parse::<f64>() {
            Ok(v) if v.is_finite() => v,
            _ => {
                self.message("垂直位置 Y 必须是 0 到 1 之间的数字", MB_OK | MB_ICONERROR);
                return;
            }
        };
        let size = match ctrl_text(self.hwnd, IDC_LOOK_SIZE).trim().parse::<f64>() {
            Ok(v) if v.is_finite() => v,
            _ => {
                self.message("大小必须是数字", MB_OK | MB_ICONERROR);
                return;
            }
        };
        let rotation = match ctrl_text(self.hwnd, IDC_LOOK_ROTATION).trim().parse::<i32>() {
            Ok(v) => v.rem_euclid(360),
            Err(_) => {
                self.message("旋转角度必须是整数（0–359）", MB_OK | MB_ICONERROR);
                return;
            }
        };
        if !(0.0..=1.0).contains(&x) || !(0.0..=1.0).contains(&y) {
            self.message("X 和 Y 必须在 0 到 1 之间（例如 0.5 表示居中）", MB_OK | MB_ICONERROR);
            return;
        }
        if !(0.6..=1.5).contains(&size) {
            self.message("大小必须在 0.6 到 1.5 之间", MB_OK | MB_ICONERROR);
            return;
        }
        let current = read_radial_config(&self.data_dir());
        let cfg = RadialConfig {
            enabled: current.enabled,
            material: current.material,
            transparency: current.transparency,
            left_mode: current.left_mode,
            right_mode: current.right_mode,
            left_direct_threshold: current.left_direct_threshold,
            right_direct_threshold: current.right_direct_threshold,
            x,
            y,
            rotation,
            size,
        };
        match write_radial_config(&self.data_dir(), &cfg) {
            Ok(_) => {
                self.flash = format!(
                    "径向菜单外观已保存：X {:.2}，Y {:.2}，大小 {:.2}，旋转 {}°",
                    x, y, size, rotation
                );
                self.build();
            }
            Err(e) => {
                self.message(&format!("保存 radial.json 失败：{e}"), MB_OK | MB_ICONERROR);
            }
        }
    }

    unsafe fn reset_look_page(&mut self) {
        if self.message(
            "把径向菜单外观恢复为默认值（居中、大小 0.7、旋转 0°）？",
            MB_YESNO | MB_ICONQUESTION,
        ) != IDYES
        {
            return;
        }
        match write_radial_config(&self.data_dir(), &RadialConfig::default()) {
            Ok(_) => {
                self.flash = "径向菜单外观已恢复默认".to_string();
                self.build();
            }
            Err(e) => {
                self.message(&format!("保存 radial.json 失败：{e}"), MB_OK | MB_ICONERROR);
            }
        }
    }

    // ---- programs page ---------------------------------------------------

    unsafe fn build_programs_page(&mut self) {
        self.label(
            16,
            124,
            876,
            20,
            "按前台程序匹配配置：从上到下，第一条匹配的规则生效；没有规则匹配时使用 default 配置。",
        );
        let data = self.data_dir();
        let raw = load_json(&data.join("config.json")).unwrap_or_else(|_| json!({}));
        let lb = self.listbox(16, 150, 876, 336, IDC_APP_LIST);
        let mut n = 0usize;
        if let Some(arr) = raw.get("rules").and_then(|v| v.as_array()) {
            for r in arr {
                let exe = r.get("exe").and_then(|v| v.as_str()).unwrap_or("?");
                let pr = r.get("profile").and_then(|v| v.as_str()).unwrap_or("?");
                let on = r.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true);
                let suffix = if on { "" } else { "   （已禁用）" };
                list_add(lb, &format!("{exe}   →   {pr}{suffix}"));
                n += 1;
            }
        }
        if n == 0 {
            list_add(lb, "（暂无规则：没有匹配的 exe 时使用 default 配置）");
        }

        self.label(16, 504, 80, 20, "程序 exe");
        self.edit(100, 500, 220, 24, "", IDC_APP_EXE);
        self.label(336, 504, 40, 20, "配置");
        let profiles = list_profiles(&data);
        let items: Vec<String> = profiles
            .iter()
            .map(|p| format!("{}  ({})", p.name, p.id))
            .collect();
        self.combo(
            384,
            494,
            210,
            220,
            &items,
            Some(0),
            IDC_APP_PROFILE,
        );
        self.button(610, 496, 100, 28, "添加规则", IDC_APP_ADD);
        self.button(718, 496, 130, 28, "删除选中规则", IDC_APP_DEL);
        self.label(
            16,
            546,
            876,
            44,
            "提示：exe 填文件名即可（如 CLIPStudioPaint.exe），也可填完整路径；不区分大小写。\n新规则加在末尾，优先级低于前面的规则。修改立即写入 config.json 并生效。",
        );
    }

    unsafe fn add_rule(&mut self) {
        let data = self.data_dir();
        let profiles = list_profiles(&data);
        if profiles.is_empty() {
            self.message("没有可用的配置。请先“新建配置”。", MB_OK | MB_ICONERROR);
            return;
        }
        let exe_raw = ctrl_text(self.hwnd, IDC_APP_EXE);
        let exe_trim = exe_raw.trim();
        if exe_trim.is_empty() {
            self.message("请填写程序 exe 文件名，例如 CLIPStudioPaint.exe", MB_OK | MB_ICONERROR);
            return;
        }
        let exe = exe_trim
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or(exe_trim)
            .to_string();
        if exe.is_empty() {
            self.message("exe 文件名无效", MB_OK | MB_ICONERROR);
            return;
        }
        let idx = combo_idx(self.ctrl(IDC_APP_PROFILE));
        let Some(profile_id) = profiles.get(idx).map(|p| p.id.clone()) else {
            return;
        };
        let cfg_path = data.join("config.json");
        let mut raw = load_json(&cfg_path).unwrap_or_else(|_| json!({}));
        if !raw.is_object() {
            raw = json!({});
        }
        if !raw.get("rules").map(|v| v.is_array()).unwrap_or(false) {
            raw["rules"] = json!([]);
        }
        if let Some(arr) = raw["rules"].as_array_mut() {
            arr.push(json!({"exe": exe, "profile": profile_id, "enabled": true}));
        }
        match save_json(&cfg_path, &raw) {
            Ok(_) => {
                self.rt.request_reload();
                self.flash = format!("已添加规则：{exe} → {profile_id}");
                self.build();
            }
            Err(e) => {
                self.message(&format!("保存 config.json 失败：{e}"), MB_OK | MB_ICONERROR);
            }
        }
    }

    unsafe fn delete_rule(&mut self) {
        let data = self.data_dir();
        let cfg_path = data.join("config.json");
        let mut raw = load_json(&cfg_path).unwrap_or_else(|_| json!({}));
        let lb = self.ctrl(IDC_APP_LIST);
        let sel = SendMessageW(lb, LB_GETCURSEL, 0, 0);
        let count = raw
            .get("rules")
            .and_then(|v| v.as_array())
            .map(|a| a.len())
            .unwrap_or(0);
        if sel < 0 || (sel as usize) >= count {
            self.message("请先在列表中选中一条规则（不是顶部/底部的提示行）。", MB_OK | MB_ICONINFORMATION);
            return;
        }
        let idx = sel as usize;
        let label = raw["rules"][idx]
            .get("exe")
            .and_then(|v| v.as_str())
            .unwrap_or("?")
            .to_string();
        if self.message(
            &format!("确定删除规则：{label} 吗？"),
            MB_YESNO | MB_ICONQUESTION,
        ) != IDYES
        {
            return;
        }
        if let Some(arr) = raw.get_mut("rules").and_then(|v| v.as_array_mut()) {
            if idx < arr.len() {
                arr.remove(idx);
            }
        }
        match save_json(&cfg_path, &raw) {
            Ok(_) => {
                self.rt.request_reload();
                self.flash = "已删除规则".to_string();
                self.build();
            }
            Err(e) => {
                self.message(&format!("保存 config.json 失败：{e}"), MB_OK | MB_ICONERROR);
            }
        }
    }

    // ---- settings page ---------------------------------------------------

    fn func_options(current: &str) -> (Vec<String>, Vec<String>, usize) {
        let mut funcs = vec!["start".to_string(), "back".to_string()];
        if !funcs.iter().any(|f| f == current) {
            funcs.push(current.to_string());
        }
        let display: Vec<String> = funcs
            .iter()
            .map(|f| match f.as_str() {
                "start" => "start — Menu 键（默认）".to_string(),
                "back" => "back — View 键".to_string(),
                other => format!("{other}（当前）"),
            })
            .collect();
        let sel = funcs.iter().position(|f| f == current).unwrap_or(0);
        (funcs, display, sel)
    }

    unsafe fn build_settings_page(&mut self) {
        let data = self.data_dir();
        let cfg = read_config(&data);
        self.checkbox(
            16,
            128,
            800,
            24,
            "启用前台程序自动切换配置（关闭后保持当前配置，映射不停止）",
            cfg.enabled,
            IDC_SET_ENABLED,
        );

        self.label(16, 174, 326, 20, "未匹配到程序时：使用固定的 default 配置");
        self.label(346, 174, 60, 20, "功能键");
        let (funcs, fdisp, fsel) = Self::func_options(&cfg.function_key);
        let fc = self.combo(410, 166, 240, 200, &fdisp, Some(fsel), IDC_SET_FUNCKEY);
        if funcs.is_empty() {
            combo_add(fc, "start");
        }

        self.label(16, 216, 92, 20, "当前配置名称");
        let name = self
            .profile()
            .and_then(|v| v.get("name").and_then(|n| n.as_str()).map(String::from))
            .unwrap_or_default();
        self.edit(112, 210, 260, 24, &name, IDC_SET_NAME);
        self.button(390, 208, 120, 30, "保存设置", IDC_SET_SAVE);

        let dir = data.to_string_lossy().to_string();
        self.label(16, 268, 860, 20, &format!("数据目录：{dir}"));
        self.button(16, 300, 130, 28, "打开数据目录", IDC_SET_OPEN);

        self.label(
            16,
            350,
            876,
            150,
            "说明：\n· 功能键本身不参与映射；按住它时推动摇杆选择轮盘（先推动的一只接管本轮，可用斜向），其他按键仍按平时映射，松开后恢复原来的摇杆模式。\n· 空闲时游戏或程序在前台才输出；本程序窗口在前台、锁屏（LockApp/LogonUI）或暂停时，会释放所有按键并暂停输出。\n· “前台程序自动切换配置”关闭后仍按当前配置输出；暂停/恢复请用托盘图标右键。关闭窗口只是隐藏到托盘。\n· 所有写入都保留 padmate JSON 中本程序不认识的字段（脚本动作会保留但不执行）；旧的 functionSet 数据保留但不再生效。",
        );
        self.label(16, 500, 876, 44, "关于：padmate lite 是独立的低内存原生重写版（Rust + Win32），默认使用 padmate 的数据目录；它不启动 Electron，也不联网。");
    }

    unsafe fn save_settings(&mut self) {
        let data = self.data_dir();
        let cfg_path = data.join("config.json");
        let mut raw = load_json(&cfg_path).unwrap_or_else(|_| json!({}));
        if !raw.is_object() {
            raw = json!({});
        }
        let enabled = is_checked(self.ctrl(IDC_SET_ENABLED));
        let (funcs, _, _) = Self::func_options(&read_config(&data).function_key);
        let fidx = combo_idx(self.ctrl(IDC_SET_FUNCKEY));
        let func_key = funcs.get(fidx).cloned().unwrap_or_else(|| "start".to_string());
        raw["enabled"] = json!(enabled);
        raw["functionKey"] = json!(func_key);

        let name = ctrl_text(self.hwnd, IDC_SET_NAME).trim().to_string();
        if self.edit_profile.is_some() && name.is_empty() {
            self.message("配置名称不能为空", MB_OK | MB_ICONERROR);
            return;
        }
        if let Err(e) = save_json(&cfg_path, &raw) {
            self.message(&format!("保存 config.json 失败：{e}"), MB_OK | MB_ICONERROR);
            return;
        }
        if self.edit_profile.is_some() && !name.is_empty() {
            if let Some(mut profile) = self.profile() {
                profile["name"] = json!(name);
                if let Some(path) = self.profile_path() {
                    if let Err(e) = save_json(&path, &profile) {
                        self.message(&format!("保存配置名称失败：{e}"), MB_OK | MB_ICONERROR);
                        return;
                    }
                }
            }
        }
        self.rt.request_reload();
        self.flash = "设置已保存".to_string();
        self.build();
    }

    unsafe fn open_data_dir(&self) {
        let dir = self.data_dir().to_string_lossy().to_string();
        let op = wide("open");
        let path = wide(&dir);
        ShellExecuteW(
            self.hwnd,
            op.as_ptr(),
            path.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
    }

    unsafe fn create_new_profile(&mut self) {
        let data = self.data_dir();
        let profiles = list_profiles(&data);
        let mut n = 1usize;
        let id;
        loop {
            let candidate = format!("profile{n}");
            if !profiles.iter().any(|p| p.id == candidate)
                && !data.join("profiles").join(&candidate).exists()
            {
                id = candidate;
                break;
            }
            n += 1;
        }
        let name = format!("新配置 {n}");
        let value = json!({
            "schemaVersion": 1,
            "name": name,
            "layers": { "base": {} },
        });
        let dir = data.join("profiles").join(&id);
        if let Err(e) = std::fs::create_dir_all(&dir) {
            self.message(
                &format!("创建配置目录失败：{e}"),
                MB_OK | MB_ICONERROR,
            );
            return;
        }
        if let Err(e) = save_json(&dir.join("profile.json"), &value) {
            self.message(&format!("创建配置失败：{e}"), MB_OK | MB_ICONERROR);
            return;
        }
        self.edit_profile = Some(id);
        self.key_sel = 0;
        self.rt.request_reload();
        self.flash = format!("已新建配置：{name}");
        self.build();
    }

    // ---- status ----------------------------------------------------------

    unsafe fn refresh_radial(&mut self) {
        let hud = self.rt.wheel_hud_snapshot();
        if hud.open {
            if self.radial.is_none() {
                self.radial = crate::radial::RadialHud::new();
            }
            if let Some(radial) = self.radial.as_mut() {
                radial.update(&hud);
            }
        } else if self.radial.is_some() {
            self.radial = None;
        }
    }

    // ---- dark shell painting and hit-testing -----------------------------

    unsafe fn paint_shell(&self, hdc: HDC) {
        let mut cr: RECT = std::mem::zeroed();
        GetClientRect(self.hwnd, &mut cr);
        let w = cr.right - cr.left;
        let h = cr.bottom - cr.top;
        let paused = self.rt.paused.load(Ordering::Relaxed);
        let connected = match self.rt.status.lock() {
            Ok(st) => st.connected,
            Err(_) => false,
        };

        paint_fill(hdc, 0, 0, w, h, C_BG);
        paint_fill(hdc, 0, 0, RAIL_W, h, C_RAIL);
        paint_fill(hdc, RAIL_W - 1, 0, 1, h, C_LINE);
        paint_fill(hdc, RAIL_W, TOP_H - 1, w - RAIL_W, 1, C_LINE);

        // Brand tile, like the old white rounded logo.
        paint_panel(hdc, 14, 16, 36, 36, 10, C_TEXT, 0);
        paint_text(
            hdc,
            self.font_icon,
            C_RAIL,
            14,
            19,
            36,
            30,
            "\u{e7fc}",
            DT_CENTER | DT_VCENTER,
        );

        // Left navigation rail.
        for (i, label) in NAV_TEXT.iter().enumerate() {
            let y = 74 + (i as i32) * 58;
            let active = i == self.page as usize;
            if active {
                paint_round(hdc, 6, y, 52, 52, 10, C_NAV_ACTIVE);
            }
            let ink = if active { C_TEXT } else { C_TEXT3 };
            paint_text(
                hdc,
                self.font_icon,
                ink,
                6,
                y + 5,
                52,
                26,
                NAV_ICON[i],
                DT_CENTER | DT_VCENTER,
            );
            paint_text(
                hdc,
                self.font_small,
                ink,
                6,
                y + 30,
                52,
                16,
                label,
                DT_CENTER | DT_VCENTER,
            );
        }
        let conn_text = if connected { "已连接" } else { "未连接" };
        paint_dot(
            hdc,
            28,
            h - 52,
            8,
            if connected { C_GREEN } else { C_TEXT4 },
        );
        paint_text(
            hdc,
            self.font_small,
            C_TEXT4,
            2,
            h - 40,
            60,
            16,
            conn_text,
            DT_CENTER | DT_VCENTER,
        );

        // Top bar: small profile tile + device caption under the profile combo.
        paint_panel(hdc, 82, 14, 32, 32, 9, C_SURFACE2, 0);
        paint_text(
            hdc,
            self.font_icon,
            C_TEXT2,
            82,
            16,
            32,
            28,
            "\u{e7fc}",
            DT_CENTER | DT_VCENTER,
        );
        paint_text(
            hdc,
            self.font_small,
            C_TEXT3,
            126,
            35,
            232,
            16,
            "Xbox 360 Controller · XInput",
            DT_LEFT | DT_VCENTER,
        );

        // Running-state pill and pause/resume button.
        let pill_x = w - 158;
        let pill_y = 14;
        let (status_text, status_color) = if paused {
            ("已暂停", C_AMBER)
        } else if connected {
            ("运行中", C_GREEN)
        } else {
            ("等待手柄", C_TEXT3)
        };
        paint_panel(hdc, pill_x, pill_y, 100, 30, 15, C_SURFACE, C_BORDER);
        paint_dot(hdc, pill_x + 12, pill_y + 11, 8, status_color);
        paint_text(
            hdc,
            self.font_small,
            C_TEXT,
            pill_x + 26,
            pill_y,
            70,
            30,
            status_text,
            DT_LEFT | DT_VCENTER,
        );
        let pb = pause_rect(w);
        paint_panel(
            hdc,
            pb.left,
            pb.top,
            pb.right - pb.left,
            pb.bottom - pb.top,
            8,
            C_SURFACE,
            C_BORDER,
        );
        paint_text(
            hdc,
            self.font_icon,
            if paused { C_GREEN } else { C_TEXT2 },
            pb.left,
            pb.top - 1,
            pb.right - pb.left,
            pb.bottom - pb.top + 2,
            if paused { "\u{e768}" } else { "\u{e769}" },
            DT_CENTER | DT_VCENTER,
        );
    }

    unsafe fn on_paint(&mut self) {
        let mut ps: PAINTSTRUCT = std::mem::zeroed();
        let hdc = BeginPaint(self.hwnd, &mut ps);
        if !hdc.is_null() {
            self.paint_shell(hdc);
        }
        EndPaint(self.hwnd, &ps);
    }

    unsafe fn draw_button_item(&self, dis: &DRAWITEMSTRUCT) {
        if dis.CtlType != ODT_BUTTON || dis.hDC.is_null() {
            return;
        }
        let text = get_text(dis.hwndItem);
        let rc = dis.rcItem;
        let w = rc.right - rc.left;
        let h = rc.bottom - rc.top;
        let pressed = dis.itemState & ODS_SELECTED != 0;
        let disabled = dis.itemState & ODS_DISABLED != 0;
        let primary = text.starts_with("保存");
        let (fill, border, ink) = if primary {
            (
                C_ACCENT_BG,
                C_ACCENT,
                if disabled { C_TEXT4 } else { C_ACCENT },
            )
        } else if pressed {
            (C_SURFACE3, C_ACCENT, C_TEXT)
        } else {
            (
                C_SURFACE2,
                C_BORDER_STRONG,
                if disabled { C_TEXT4 } else { C_TEXT },
            )
        };
        paint_panel(dis.hDC, rc.left, rc.top, w, h, 8, fill, border);
        paint_text(
            dis.hDC,
            self.font,
            ink,
            rc.left,
            rc.top,
            w,
            h,
            &text,
            DT_CENTER | DT_VCENTER,
        );
    }

    unsafe fn draw_combo_item(&self, dis: &DRAWITEMSTRUCT) {
        if dis.hDC.is_null() {
            return;
        }
        let closed = dis.itemID == u32::MAX;
        let selected = dis.itemState & ODS_SELECTED != 0;
        let bg = if !closed && selected {
            C_SURFACE3
        } else {
            C_SURFACE2
        };
        let text = combo_item_text(dis.hwndItem, dis.itemID);
        let rc = dis.rcItem;
        paint_fill(dis.hDC, rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top, bg);
        paint_text(
            dis.hDC,
            self.font,
            C_TEXT,
            rc.left + 7,
            rc.top,
            (rc.right - rc.left - 7).max(0),
            rc.bottom - rc.top,
            &text,
            DT_LEFT | DT_VCENTER,
        );
    }

    unsafe fn toggle_pause(&mut self) {
        let now = !self.rt.paused.load(Ordering::Relaxed);
        self.rt.paused.store(now, Ordering::Relaxed);
        self.flash = if now { "已暂停" } else { "已恢复" }.to_string();
        self.refresh_status();
        InvalidateRect(self.hwnd, std::ptr::null(), 0);
    }

    unsafe fn handle_shell_click(&mut self, x: i32, y: i32) {
        if x < RAIL_W {
            for i in 0..NAV_TEXT.len() {
                let top = 74 + (i as i32) * 58;
                if y >= top && y < top + 52 {
                    let page = Page::from_index(i);
                    if page != self.page {
                        self.page = page;
                        self.build();
                    }
                    return;
                }
            }
        }
        let mut cr: RECT = std::mem::zeroed();
        GetClientRect(self.hwnd, &mut cr);
        let pb = pause_rect(cr.right - cr.left);
        if x >= pb.left && x < pb.right && y >= pb.top && y < pb.bottom {
            self.toggle_pause();
        }
    }

    unsafe fn refresh_status(&mut self) {
        let st = match self.rt.status.lock() {
            Ok(g) => g.clone(),
            Err(_) => return,
        };
        if st.connected != self.last_connected {
            self.last_connected = st.connected;
            InvalidateRect(self.hwnd, std::ptr::null(), 0);
        }
        let paused = self.rt.paused.load(Ordering::Relaxed);
        let mut parts = Vec::new();
        parts.push(format!(
            "手柄: {}",
            if st.connected { "已连接" } else { "未连接" }
        ));
        parts.push(format!(
            "当前生效配置: {}",
            if st.current_profile.is_empty() {
                "-"
            } else {
                &st.current_profile
            }
        ));
        parts.push(format!(
            "前台: {}",
            if st.fg_exe.is_empty() { "-" } else { &st.fg_exe }
        ));
        if paused {
            parts.push("已暂停".to_string());
        }
        if !st.message.is_empty() {
            parts.push(format!("⚠ {}", st.message));
        }
        if self.flash != self.last_flash {
            self.last_flash = self.flash.clone();
            self.flash_until = Some(Instant::now() + Duration::from_secs(3));
        }
        if let Some(t) = self.flash_until {
            if Instant::now() >= t {
                self.flash.clear();
                self.last_flash.clear();
                self.flash_until = None;
            }
        }
        let prefix = if self.flash.is_empty() {
            String::new()
        } else {
            format!("{} · ", self.flash)
        };
        let text = format!("{prefix}{}", parts.join("  |  "));
        if text != self.last_status && !self.status_hwnd.is_null() {
            if text.is_empty() {
                set_text(self.status_hwnd, " ");
            } else {
                set_text(self.status_hwnd, &text);
            }
            self.last_status = text;
        }
    }

    // ---- message handling ------------------------------------------------

    unsafe fn show_tray_menu(&mut self) {
        let hmenu = CreatePopupMenu();
        if hmenu.is_null() {
            return;
        }
        let paused = self.rt.paused.load(Ordering::Relaxed);
        AppendMenuW(hmenu, MF_STRING, IDM_SHOW as usize, wide("打开设置").as_ptr());
        AppendMenuW(
            hmenu,
            MF_STRING | if paused { MF_CHECKED } else { 0 },
            IDM_PAUSE as usize,
            wide(if paused { "恢复映射" } else { "暂停映射" }).as_ptr(),
        );
        AppendMenuW(hmenu, MF_STRING, IDM_RELOAD as usize, wide("重新载入配置").as_ptr());
        AppendMenuW(hmenu, MF_STRING, IDM_EXIT as usize, wide("退出").as_ptr());
        let mut pt: POINT = std::mem::zeroed();
        GetCursorPos(&mut pt);
        SetForegroundWindow(self.hwnd);
        let cmd = TrackPopupMenuEx(
            hmenu,
            TPM_RIGHTBUTTON | TPM_RETURNCMD,
            pt.x,
            pt.y,
            self.hwnd,
            std::ptr::null(),
        ) as u32;
        PostMessageW(self.hwnd, 0, 0, 0);
        DestroyMenu(hmenu);
        match cmd {
            IDM_SHOW => self.show_window(),
            IDM_PAUSE => {
                self.toggle_pause();
            }
            IDM_RELOAD => {
                self.rt.request_reload();
                self.build();
            }
            IDM_EXIT => {
                self.rt.exit.store(true, Ordering::SeqCst);
                DestroyWindow(self.hwnd);
            }
            _ => {}
        }
    }

    unsafe fn on_command(&mut self, id: usize, code: u16) {
        if id == IDC_PROFILE_COMBO && code == CBN_SELCHANGE as u16 {
            let data = self.data_dir();
            let profiles = list_profiles(&data);
            let idx = combo_idx(self.ctrl(IDC_PROFILE_COMBO));
            if let Some(p) = profiles.get(idx) {
                self.edit_profile = Some(p.id.clone());
                self.key_sel = 0;
                self.build();
            }
            return;
        }
        match id {
            IDC_BTN_NEW_PROFILE => {
                if code == BN_CLICKED as u16 {
                    self.create_new_profile();
                }
            }
            IDC_BTN_RELOAD => {
                if code == BN_CLICKED as u16 {
                    self.rt.request_reload();
                    self.build();
                }
            }
            id if id >= IDC_TAB_KEYS && id <= IDC_TAB_SETTINGS => {
                if code == BN_CLICKED as u16 {
                    let idx = id - IDC_TAB_KEYS;
                    self.page = Page::from_index(idx);
                    self.build();
                }
            }
            IDC_KEY_EXTRA => {
                if code == CBN_SELCHANGE as u16 {
                    let idx = combo_idx(self.ctrl(IDC_KEY_EXTRA));
                    if idx >= 1 {
                        if let Some(c) = unpictured_controls().get(idx - 1) {
                            self.key_sel = *c;
                        }
                        self.build();
                    }
                }
            }
            IDC_KEY_EDIT => {
                if code == BN_CLICKED as u16 {
                    let _ = self.open_binding_dialog();
                }
            }
            IDC_KEY_CLEAR => {
                if code == BN_CLICKED as u16 {
                    self.clear_selected_binding();
                }
            }
            IDC_WHEEL_SAVE => {
                if code == BN_CLICKED as u16 {
                    self.save_wheel_page();
                }
            }
            IDC_LOOK_SAVE => {
                if code == BN_CLICKED as u16 {
                    self.save_look_page();
                }
            }
            IDC_LOOK_RESET => {
                if code == BN_CLICKED as u16 {
                    self.reset_look_page();
                }
            }
            IDC_APP_ADD => {
                if code == BN_CLICKED as u16 {
                    self.add_rule();
                }
            }
            IDC_APP_DEL => {
                if code == BN_CLICKED as u16 {
                    self.delete_rule();
                }
            }
            IDC_SET_SAVE => {
                if code == BN_CLICKED as u16 {
                    self.save_settings();
                }
            }
            IDC_SET_OPEN => {
                if code == BN_CLICKED as u16 {
                    self.open_data_dir();
                }
            }
            _ => {
                if (IDC_STICK_BASE + 8..IDC_STICK_BASE + 20).contains(&id)
                    && (id == IDC_STICK_BASE + 8 || id == IDC_STICK_BASE + 18)
                    && code == BN_CLICKED as u16
                {
                    let i = if id == IDC_STICK_BASE + 8 { 0 } else { 1 };
                    self.apply_stick(i);
                }
            }
        }
    }

    unsafe fn ctrl(&self, id: usize) -> HWND {
        GetDlgItem(self.hwnd, id as i32)
    }
}

fn build_action(form: &ActionForm, profile: &Value) -> Result<Option<Value>, String> {
    match form.typ {
        0 => Ok(None),
        1 => {
            let text = form.keys.trim();
            if text.is_empty() {
                return Err("请填写按键，例如 LCtrl+Z、Space 或 F13".to_string());
            }
            let norm = canonical_chord(text)?;
            let mut m = Map::new();
            m.insert("type".to_string(), json!("keys"));
            m.insert("keys".to_string(), json!(norm));
            match form.mode {
                1 => {
                    m.insert("mode".to_string(), json!("tap"));
                }
                2 => {
                    m.insert("mode".to_string(), json!("hold"));
                }
                _ => {}
            }
            Ok(Some(Value::Object(m)))
        }
        2 => {
            let name = form.layer.trim();
            if name.is_empty() {
                return Err("请填写层名".to_string());
            }
            let exists = profile
                .get("layers")
                .and_then(|l| l.get(name))
                .map(|v| v.is_object())
                .unwrap_or(false);
            if !exists {
                let mut names: Vec<String> = profile
                    .get("layers")
                    .and_then(|l| l.as_object())
                    .map(|m| m.keys().cloned().collect())
                    .unwrap_or_default();
                names.sort();
                return Err(format!(
                    "层不存在：{name}。已有层：{}",
                    if names.is_empty() {
                        "（无）".to_string()
                    } else {
                        names.join(", ")
                    }
                ));
            }
            let op = if form.op == 1 { "hold" } else { "press" };
            Ok(Some(json!({"type": "layer", "layer": name, "op": op})))
        }
        _ => Ok(None),
    }
}

// ---- window procedures -----------------------------------------------------

unsafe extern "system" fn main_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CREATE => {
            let cs = &*(lparam as *const CREATESTRUCTW);
            let p = cs.lpCreateParams as *mut Ui;
            if p.is_null() {
                return -1;
            }
            UI = p;
            (*p).hwnd = hwnd;
            (*p).on_create();
            0
        }
        WM_TIMER => {
            if wparam == TIMER_ID && !UI.is_null() {
                (*UI).refresh_status();
            } else if wparam == HUD_TIMER_ID && !UI.is_null() {
                (*UI).refresh_radial();
            } else if wparam == TRIM_TIMER_ID && !UI.is_null() {
                KillTimer(hwnd, TRIM_TIMER_ID);
                EmptyWorkingSet(GetCurrentProcess());
            }
            0
        }
        WM_CTLCOLORSTATIC => {
            let hdc = wparam as HDC;
            SetBkMode(hdc, TRANSPARENT as i32);
            SetTextColor(hdc, C_TEXT);
            if !UI.is_null() {
                (*UI).brush_bg as LRESULT
            } else {
                GetSysColorBrush(COLOR_BTNFACE) as LRESULT
            }
        }
        WM_CTLCOLOREDIT => {
            let hdc = wparam as HDC;
            SetTextColor(hdc, C_TEXT);
            SetBkColor(hdc, C_FIELD);
            if !UI.is_null() {
                (*UI).brush_field as LRESULT
            } else {
                GetSysColorBrush(COLOR_BTNFACE) as LRESULT
            }
        }
        WM_CTLCOLORLISTBOX => {
            let hdc = wparam as HDC;
            SetTextColor(hdc, C_TEXT);
            SetBkColor(hdc, C_SURFACE2);
            if !UI.is_null() {
                (*UI).brush_list as LRESULT
            } else {
                GetSysColorBrush(COLOR_BTNFACE) as LRESULT
            }
        }
        WM_CTLCOLORBTN => {
            let hdc = wparam as HDC;
            SetBkMode(hdc, TRANSPARENT as i32);
            SetTextColor(hdc, C_TEXT);
            if !UI.is_null() {
                (*UI).brush_bg as LRESULT
            } else {
                GetSysColorBrush(COLOR_BTNFACE) as LRESULT
            }
        }
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            if !UI.is_null() {
                (*UI).on_paint();
                0
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        // PrintWindow sends WM_PRINT to the frame and WM_PRINTCLIENT to the
        // client area without going through WM_PAINT. Repaint the custom shell
        // here too so off-screen screenshots show what the user sees.
        0x0318 => {
            if !UI.is_null() {
                (*UI).paint_shell(wparam as HDC);
                0
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_MEASUREITEM => {
            if lparam != 0 {
                let mis = &mut *(lparam as *mut MEASUREITEMSTRUCT);
                if mis.CtlType == ODT_COMBOBOX {
                    mis.itemHeight = 24;
                    return 1;
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_DRAWITEM => {
            if !UI.is_null() && lparam != 0 {
                let dis = &*(lparam as *const DRAWITEMSTRUCT);
                match dis.CtlType {
                    ODT_BUTTON => (*UI).draw_button_item(dis),
                    ODT_COMBOBOX => (*UI).draw_combo_item(dis),
                    _ => {}
                }
                1
            } else {
                0
            }
        }
        WM_LBUTTONDOWN => {
            if !UI.is_null() {
                let x = (lparam & 0xFFFF) as i16 as i32;
                let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
                (*UI).handle_shell_click(x, y);
            }
            0
        }
        WM_COMMAND => {
            if !UI.is_null() {
                let id = (wparam & 0xFFFF) as usize;
                let code = ((wparam >> 16) & 0xFFFF) as u16;
                (*UI).on_command(id, code);
            }
            0
        }
        TRAY_MSG => {
            if !UI.is_null() {
                let ev = (lparam & 0xFFFF) as u32;
                if ev == WM_LBUTTONUP || ev == WM_LBUTTONDBLCLK {
                    (*UI).show_window();
                } else if ev == WM_RBUTTONUP {
                    (*UI).show_tray_menu();
                }
            }
            0
        }
        crate::controller_view::CLICK_MSG => {
            if !UI.is_null() {
                let ui = &mut *UI;
                if ui.page == Page::Keys && (wparam as usize) < CONTROLS.len() {
                    ui.select_key_control(wparam as usize);
                }
            }
            0
        }
        crate::controller_view::DBLCLICK_MSG => {
            if !UI.is_null() {
                let ui = &mut *UI;
                if ui.page == Page::Keys && (wparam as usize) < CONTROLS.len() {
                    ui.key_sel = wparam as usize;
                    let _ = ui.open_binding_dialog();
                }
            }
            0
        }
        crate::controller_view::HOVER_MSG => {
            if !UI.is_null() {
                let ui = &mut *UI;
                if ui.page == Page::Keys {
                    let h = ui.ctrl(IDC_KEY_HOVER);
                    if !h.is_null() {
                        let text = if (wparam as usize) < CONTROLS.len() {
                            let c = CONTROLS[wparam as usize];
                            format!("鼠标指向：{}（{c}）", control_label(c))
                        } else {
                            "鼠标指向：—".to_string()
                        };
                        set_text(h, &text);
                    }
                }
            }
            0
        }
        WM_CLOSE => {
            ShowWindow(hwnd, SW_HIDE);
            EmptyWorkingSet(GetCurrentProcess());
            0
        }
        WM_SIZE => {
            if wparam == SIZE_MINIMIZED as usize {
                EmptyWorkingSet(GetCurrentProcess());
            }
            0
        }
        WM_QUERYENDSESSION => 1,
        WM_ENDSESSION => {
            if wparam != 0 {
                if !UI.is_null() {
                    (&(*UI).rt).exit.store(true, Ordering::SeqCst);
                }
                DestroyWindow(hwnd);
            }
            0
        }
        WM_DESTROY => {
            if !UI.is_null() {
                let ui = &mut *UI;
                ui.tray_remove();
                KillTimer(hwnd, TIMER_ID);
                KillTimer(hwnd, HUD_TIMER_ID);
            }
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub fn run() {
    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let icon = LoadIconW(hinst, IDI_APPLICATION);
        let cursor = LoadCursorW(std::ptr::null_mut(), IDC_ARROW);
        let hbr = GetSysColorBrush(COLOR_BTNFACE);
        let main_bg = CreateSolidBrush(C_BG);

        let main_class = wide(MAIN_CLASS);
        // One mapper per desktop session: a second launch just reveals the
        // running window instead of polling the pad twice.
        let single = wide("Local\\PadmateLiteSingleInstance");
        let mutex = CreateMutexW(std::ptr::null(), 1, single.as_ptr());
        if !mutex.is_null() && GetLastError() == ERROR_ALREADY_EXISTS {
            let existing = FindWindowW(main_class.as_ptr(), std::ptr::null());
            if !existing.is_null() {
                ShowWindow(existing, SW_RESTORE);
                ShowWindow(existing, SW_SHOW);
                SetForegroundWindow(existing);
            }
            CloseHandle(mutex);
            return;
        }
        let dlg_class = wide(DLG_CLASS);
        let mut wc: WNDCLASSEXW = std::mem::zeroed();
        wc.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
        wc.style = CS_HREDRAW | CS_VREDRAW;
        wc.lpfnWndProc = Some(main_wndproc);
        wc.cbClsExtra = 0;
        wc.cbWndExtra = 0;
        wc.hInstance = hinst;
        wc.hIcon = icon;
        wc.hCursor = cursor;
        wc.hbrBackground = main_bg;
        wc.lpszMenuName = std::ptr::null();
        wc.lpszClassName = main_class.as_ptr();
        wc.hIconSm = icon;
        RegisterClassExW(&wc);
        crate::controller_view::register_class(hinst);

        let mut dc: WNDCLASSEXW = std::mem::zeroed();
        dc.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
        dc.style = 0;
        dc.lpfnWndProc = Some(dlg_wndproc);
        dc.cbClsExtra = 0;
        dc.cbWndExtra = 0;
        dc.hInstance = hinst;
        dc.hIcon = icon;
        dc.hCursor = cursor;
        dc.hbrBackground = hbr;
        dc.lpszMenuName = std::ptr::null();
        dc.lpszClassName = dlg_class.as_ptr();
        dc.hIconSm = icon;
        RegisterClassExW(&dc);

        let face = wide("Microsoft YaHei UI");
        let font = CreateFontW(
            -13,
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            1,
            0,
            0,
            5,
            0,
            face.as_ptr(),
        );
        let font_title = CreateFontW(
            -26,
            0,
            0,
            0,
            700,
            0,
            0,
            0,
            1,
            0,
            0,
            5,
            0,
            face.as_ptr(),
        );
        let font_small = CreateFontW(
            -11,
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            1,
            0,
            0,
            5,
            0,
            face.as_ptr(),
        );
        let icon_face = wide("Segoe MDL2 Assets");
        let font_icon = CreateFontW(
            -22,
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            1,
            0,
            0,
            5,
            0,
            icon_face.as_ptr(),
        );

        let rt = Runtime::new();
        let thread = match runtime::spawn(&rt) {
            Ok(t) => t,
            Err(_) => return,
        };
        let ptr = Ui::new(rt.clone(), hinst, font, font_title, font_small, font_icon);
        let title = wide("padmate lite — 手柄映射");
        let style = (WS_OVERLAPPEDWINDOW & !WS_THICKFRAME & !WS_MAXIMIZEBOX) | 0;
        let hwnd = CreateWindowExW(
            0,
            main_class.as_ptr(),
            title.as_ptr(),
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1240,
            840,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            ptr as *const c_void,
        );
        if hwnd.is_null() {
            rt.exit.store(true, Ordering::SeqCst);
            let _ = thread.join();
            if !UI.is_null() {
                drop(Box::from_raw(UI));
                UI = std::ptr::null_mut();
            }
            return;
        }
        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        rt.exit.store(true, Ordering::SeqCst);
        let _ = thread.join();
        if !UI.is_null() {
            drop(Box::from_raw(UI));
            UI = std::ptr::null_mut();
        }
        DeleteObject(font as HGDIOBJ);
        DeleteObject(font_title as HGDIOBJ);
        DeleteObject(font_small as HGDIOBJ);
        DeleteObject(font_icon as HGDIOBJ);
    }
}
