//! Custom-drawn controller picture for the Keys page.
//!
//! The static illustration is `assets/controller.bmp`, rendered by
//! `tools/make_controller.py`.  This module blits it, paints hover / selection
//! outlines and "configured" markers on top, and reports the control under the
//! mouse to the main window with posted messages (no extra thread, no timer,
//! one cached HBITMAP while the Keys page exists).
//!
//! Keep the geometry in this file in sync with tools/make_controller.py.

use std::ffi::c_void;
use std::mem::size_of;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreatePen, CreateSolidBrush,
    DeleteDC, DeleteObject, Ellipse, EndPaint, FillRect, GetStockObject, GetSysColorBrush,
    InvalidateRect, Polygon, RoundRect, SelectObject, SetDIBits, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, COLOR_BTNFACE, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ, HPEN, NULL_BRUSH, NULL_PEN,
    PAINTSTRUCT, PS_SOLID, SRCCOPY,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetDoubleClickTime, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub const WIDTH: i32 = 580;
pub const HEIGHT: i32 = 400;
pub const NONE: usize = usize::MAX;

const CLASS_NAME: &str = "PadmateLiteControllerView";
const WM_MOUSELEAVE: u32 = 0x02A3;
pub const CLICK_MSG: u32 = WM_APP + 2;
pub const HOVER_MSG: u32 = WM_APP + 3;
pub const DBLCLICK_MSG: u32 = WM_APP + 4;

const ART: &[u8] = include_bytes!("../assets/controller.bmp");

// ---- geometry (logical pixels, must match tools/make_controller.py) ---------
const FACE: [(i32, i32); 4] = [(410, 187), (445, 152), (375, 152), (410, 117)];
const STICKS: [(i32, i32); 2] = [(192, 146), (358, 230)];
/// For each stick and for the 8 arrows starting at up going clockwise:
/// up, up-right, right, down-right, down, down-left, left, up-left.
const STICK_DIRS: [[usize; 8]; 2] = [
    [16, 21, 19, 23, 17, 22, 18, 20],
    [26, 31, 29, 33, 27, 32, 28, 30],
];
const ARROW_R_BASE: f32 = 35.0;
const ARROW_R_TIP: f32 = 46.0;
const ARROW_HALF: f32 = 5.5;
/// (control index, left, top, right, bottom)
const DPAD_RECTS: [(usize, i32, i32, i32, i32); 4] = [
    (12, 167, 198, 185, 219),
    (13, 167, 237, 185, 258),
    (14, 146, 219, 167, 237),
    (15, 185, 219, 206, 237),
];
const DPAD_DOTS: [(i32, i32); 4] = [(176, 206), (176, 250), (152, 228), (200, 228)];

const ACCENT: COLORREF = rgb(47, 111, 237);

const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

fn in_rect(x: i32, y: i32, l: i32, t: i32, r: i32, b: i32) -> bool {
    x >= l && x < r && y >= t && y < b
}

fn dir_points(stick: usize, k: usize, grow: f32) -> [POINT; 3] {
    let (cx, cy) = STICKS[stick];
    let ang = (k as f32) * std::f32::consts::FRAC_PI_4;
    let dx = ang.sin();
    let dy = -ang.cos();
    let px = ang.cos();
    let py = ang.sin();
    let tip_r = ARROW_R_TIP + grow;
    let base_r = ARROW_R_BASE - grow * 0.4;
    let half = ARROW_HALF + grow * 0.8;
    [
        POINT {
            x: (cx as f32 + dx * tip_r).round() as i32,
            y: (cy as f32 + dy * tip_r).round() as i32,
        },
        POINT {
            x: (cx as f32 + dx * base_r + px * half).round() as i32,
            y: (cy as f32 + dy * base_r + py * half).round() as i32,
        },
        POINT {
            x: (cx as f32 + dx * base_r - px * half).round() as i32,
            y: (cy as f32 + dy * base_r - py * half).round() as i32,
        },
    ]
}

fn dir_k(idx: usize) -> Option<(usize, usize)> {
    for (s, row) in STICK_DIRS.iter().enumerate() {
        for (k, c) in row.iter().enumerate() {
            if *c == idx {
                return Some((s, k));
            }
        }
    }
    None
}

/// Which control (index in `profile::CONTROLS`) is at logical point (x, y)?
pub fn hit_test(x: i32, y: i32) -> Option<usize> {
    for (i, (cx, cy)) in FACE.iter().enumerate() {
        let dx = x - cx;
        let dy = y - cy;
        if dx * dx + dy * dy <= 19 * 19 {
            return Some(i);
        }
    }
    // Shoulders are drawn above triggers, so they win where the two overlap.
    if in_rect(x, y, 106, 58, 232, 98) {
        return Some(4);
    }
    if in_rect(x, y, 348, 58, 474, 98) {
        return Some(5);
    }
    if in_rect(x, y, 94, 16, 176, 68) {
        return Some(6);
    }
    if in_rect(x, y, 404, 16, 486, 68) {
        return Some(7);
    }
    if in_rect(x, y, 236, 158, 270, 178) {
        return Some(8);
    }
    if in_rect(x, y, 312, 158, 348, 178) {
        return Some(9);
    }
    for &(idx, l, t, r, b) in DPAD_RECTS.iter() {
        if in_rect(x, y, l, t, r, b) {
            return Some(idx);
        }
    }
    for s in 0..2 {
        let (cx, cy) = STICKS[s];
        let dx = (x - cx) as f32;
        let dy = (y - cy) as f32;
        let r2 = dx * dx + dy * dy;
        if r2 <= 26.0 * 26.0 {
            return Some(10 + s);
        }
        if r2 <= 48.0 * 48.0 {
            let k = ((dx.atan2(-dy)) / std::f32::consts::FRAC_PI_4).round() as i32;
            return Some(STICK_DIRS[s][k.rem_euclid(8) as usize]);
        }
    }
    None
}

// ---- GDI helpers -----------------------------------------------------------

unsafe fn new_pen(width: i32, color: COLORREF) -> HPEN {
    CreatePen(PS_SOLID, width, color)
}

unsafe fn badge(hdc: HDC, x: i32, y: i32) {
    let null_pen = GetStockObject(NULL_PEN);
    let white = CreateSolidBrush(rgb(255, 255, 255));
    let blue = CreateSolidBrush(ACCENT);
    let oldp = SelectObject(hdc, null_pen);
    let oldb = SelectObject(hdc, white);
    Ellipse(hdc, x - 5, y - 5, x + 5, y + 5);
    SelectObject(hdc, blue);
    Ellipse(hdc, x - 4, y - 4, x + 4, y + 4);
    SelectObject(hdc, oldb);
    SelectObject(hdc, oldp);
    DeleteObject(white);
    DeleteObject(blue);
}

unsafe fn fill_direction(hdc: HDC, idx: usize, color: COLORREF) {
    let Some((s, k)) = dir_k(idx) else { return };
    let pts = dir_points(s, k, 0.6);
    let pen = new_pen(2, color);
    let brush = CreateSolidBrush(color);
    let oldp = SelectObject(hdc, pen);
    let oldb = SelectObject(hdc, brush);
    Polygon(hdc, pts.as_ptr(), pts.len() as i32);
    SelectObject(hdc, oldb);
    SelectObject(hdc, oldp);
    DeleteObject(brush);
    DeleteObject(pen);
}

unsafe fn draw_marker(hdc: HDC, idx: usize) {
    match idx {
        0..=3 => {
            let (cx, cy) = FACE[idx];
            badge(hdc, cx + 12, cy - 12);
        }
        4 | 5 => {
            let (t, r) = if idx == 4 { (58, 232) } else { (58, 474) };
            badge(hdc, r - 12, t + 12);
        }
        6 | 7 => {
            let (t, r) = if idx == 6 { (16, 176) } else { (16, 486) };
            badge(hdc, r - 11, t + 11);
        }
        8 | 9 => {
            let (t, r) = if idx == 8 { (158, 270) } else { (158, 348) };
            badge(hdc, r - 8, t + 8);
        }
        10 | 11 => {
            let (cx, cy) = STICKS[idx - 10];
            badge(hdc, cx + 14, cy - 14);
        }
        12..=15 => {
            let (x, y) = DPAD_DOTS[idx - 12];
            badge(hdc, x, y);
        }
        16..=23 | 26..=33 => fill_direction(hdc, idx, ACCENT),
        _ => {}
    }
}

unsafe fn outline_shape(hdc: HDC, idx: usize, width: i32) {
    if idx >= 36 {
        return;
    }
    let pen = new_pen(width, ACCENT);
    let null_brush = GetStockObject(NULL_BRUSH);
    let oldp = SelectObject(hdc, pen);
    let oldb = SelectObject(hdc, null_brush);
    match idx {
        0..=3 => {
            let (cx, cy) = FACE[idx];
            Ellipse(hdc, cx - 18, cy - 18, cx + 18, cy + 18);
        }
        4 => {
            RoundRect(hdc, 105, 57, 233, 99, 32, 32);
        }
        5 => {
            RoundRect(hdc, 347, 57, 475, 99, 32, 32);
        }
        6 => {
            RoundRect(hdc, 93, 15, 177, 69, 36, 36);
        }
        7 => {
            RoundRect(hdc, 403, 15, 487, 69, 36, 36);
        }
        8 => {
            RoundRect(hdc, 235, 157, 271, 179, 20, 20);
        }
        9 => {
            RoundRect(hdc, 311, 157, 349, 179, 20, 20);
        }
        10 | 11 => {
            let (cx, cy) = STICKS[idx - 10];
            Ellipse(hdc, cx - 24, cy - 24, cx + 24, cy + 24);
        }
        12..=15 => {
            if let Some(&(_, l, t, r, b)) = DPAD_RECTS.iter().find(|x| x.0 == idx) {
                RoundRect(hdc, l - 1, t - 1, r + 1, b + 1, 8, 8);
            }
        }
        16..=23 | 26..=33 => {
            if let Some((s, k)) = dir_k(idx) {
                let pts = dir_points(s, k, 1.7);
                Polygon(hdc, pts.as_ptr(), pts.len() as i32);
            }
        }
        _ => {}
    }
    SelectObject(hdc, oldb);
    SelectObject(hdc, oldp);
    DeleteObject(pen);
}

// ---- view state and cache --------------------------------------------------

struct Cache {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
}

struct ViewState {
    selected: usize,
    mapped: u64,
    hover: Option<usize>,
    last_down: Option<(usize, Instant)>,
    cache: Option<Cache>,
    hand: HCURSOR,
}

impl Drop for ViewState {
    fn drop(&mut self) {
        if let Some(c) = self.cache.take() {
            unsafe {
                SelectObject(c.dc, c.old);
                DeleteObject(c.bmp);
                DeleteDC(c.dc);
            }
        }
    }
}

unsafe fn ensure_cache(st: &mut ViewState, hdc: HDC) -> bool {
    if st.cache.is_some() {
        return true;
    }
    if ART.len() < 54 || u16::from_le_bytes([ART[0], ART[1]]) != 0x4D42 {
        return false;
    }
    let off = u32::from_le_bytes([ART[10], ART[11], ART[12], ART[13]]) as usize;
    let w = i32::from_le_bytes([ART[18], ART[19], ART[20], ART[21]]);
    let h = i32::from_le_bytes([ART[22], ART[23], ART[24], ART[25]]);
    let bpp = u16::from_le_bytes([ART[28], ART[29]]);
    let stride = ((WIDTH * 3 + 3) / 4 * 4) as usize;
    if w != WIDTH || h != HEIGHT || bpp != 24 || off + stride * HEIGHT as usize > ART.len() {
        return false;
    }
    let dc = CreateCompatibleDC(hdc);
    if dc.is_null() {
        return false;
    }
    let bmp = CreateCompatibleBitmap(hdc, WIDTH, HEIGHT);
    if bmp.is_null() {
        DeleteDC(dc);
        return false;
    }
    let mut bi: BITMAPINFO = std::mem::zeroed();
    bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = WIDTH;
    bi.bmiHeader.biHeight = HEIGHT; // bottom-up, same as the on-disk BMP
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 24;
    bi.bmiHeader.biCompression = BI_RGB;
    let ok = SetDIBits(
        dc,
        bmp,
        0,
        HEIGHT as u32,
        ART[off..].as_ptr() as *const c_void,
        &bi,
        DIB_RGB_COLORS,
    );
    if ok == 0 {
        DeleteObject(bmp);
        DeleteDC(dc);
        return false;
    }
    let old = SelectObject(dc, bmp);
    st.cache = Some(Cache { dc, bmp, old });
    true
}

unsafe fn paint(hwnd: HWND, hdc: HDC, st: &mut ViewState) {
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut rc);
    let w = rc.right - rc.left;
    let h = rc.bottom - rc.top;
    if w <= 0 || h <= 0 {
        return;
    }
    let mem = CreateCompatibleDC(hdc);
    if mem.is_null() {
        return;
    }
    let bmp = CreateCompatibleBitmap(hdc, w, h);
    if bmp.is_null() {
        DeleteDC(mem);
        return;
    }
    let old = SelectObject(mem, bmp);
    if ensure_cache(st, hdc) {
        if let Some(c) = &st.cache {
            BitBlt(mem, 0, 0, w, h, c.dc, 0, 0, SRCCOPY);
        }
        for idx in 0..36 {
            if st.mapped & (1u64 << idx) != 0 {
                draw_marker(mem, idx);
            }
        }
        if st.selected < 36 {
            outline_shape(mem, st.selected, 2);
        }
        if let Some(hov) = st.hover {
            outline_shape(mem, hov, 3);
        }
    } else {
        let full = RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        };
        FillRect(mem, &full, GetSysColorBrush(COLOR_BTNFACE));
    }
    BitBlt(hdc, 0, 0, w, h, mem, 0, 0, SRCCOPY);
    SelectObject(mem, old);
    DeleteObject(bmp);
    DeleteDC(mem);
}

// ---- window procedure ------------------------------------------------------

unsafe extern "system" fn view_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ViewState;
    match msg {
        WM_NCCREATE => {
            let cs = &*(lparam as *const CREATESTRUCTW);
            let p = cs.lpCreateParams as *mut ViewState;
            if !p.is_null() {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, p as isize);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_NCDESTROY => {
            if !ptr.is_null() {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(ptr));
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            if !ptr.is_null() {
                paint(hwnd, hdc, &mut *ptr);
            }
            EndPaint(hwnd, &ps);
            0
        }
        WM_MOUSEMOVE => {
            if !ptr.is_null() {
                let x = (lparam & 0xFFFF) as i16 as i32;
                let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
                let hit = hit_test(x, y);
                let st = &mut *ptr;
                if st.hover != hit {
                    st.hover = hit;
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                    PostMessageW(GetParent(hwnd), HOVER_MSG, hit.unwrap_or(NONE), 0);
                }
                let mut tme: TRACKMOUSEEVENT = std::mem::zeroed();
                tme.cbSize = size_of::<TRACKMOUSEEVENT>() as u32;
                tme.dwFlags = TME_LEAVE;
                tme.hwndTrack = hwnd;
                tme.dwHoverTime = 0;
                TrackMouseEvent(&mut tme);
            }
            0
        }
        WM_MOUSELEAVE => {
            if !ptr.is_null() {
                let st = &mut *ptr;
                if st.hover.is_some() {
                    st.hover = None;
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                    PostMessageW(GetParent(hwnd), HOVER_MSG, NONE, 0);
                }
            }
            0
        }
        WM_LBUTTONDOWN => {
            if !ptr.is_null() {
                let x = (lparam & 0xFFFF) as i16 as i32;
                let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
                if let Some(hit) = hit_test(x, y) {
                    let st = &mut *ptr;
                    let now = Instant::now();
                    // The system converts real double clicks into WM_LBUTTONDBLCLK,
                    // but some input tools post two WM_LBUTTONDOWN messages instead.
                    // Detect that case here so double click works either way.
                    let is_double = matches!(
                        st.last_down,
                        Some((h, t)) if h == hit
                            && now.duration_since(t) <= Duration::from_millis(GetDoubleClickTime() as u64)
                    );
                    if is_double {
                        st.last_down = None;
                        PostMessageW(GetParent(hwnd), DBLCLICK_MSG, hit, 0);
                    } else {
                        st.last_down = Some((hit, now));
                        PostMessageW(GetParent(hwnd), CLICK_MSG, hit, 0);
                    }
                }
            }
            0
        }
        WM_LBUTTONDBLCLK => {
            if !ptr.is_null() {
                (*ptr).last_down = None;
                let x = (lparam & 0xFFFF) as i16 as i32;
                let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
                if let Some(hit) = hit_test(x, y) {
                    PostMessageW(GetParent(hwnd), DBLCLICK_MSG, hit, 0);
                }
            }
            0
        }
        WM_SETCURSOR => {
            if (lparam & 0xFFFF) as u32 == HTCLIENT && !ptr.is_null() && (*ptr).hover.is_some() {
                let hand = (*ptr).hand;
                if !hand.is_null() {
                    SetCursor(hand);
                    return 1;
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub unsafe fn register_class(hinst: HINSTANCE) -> bool {
    let cname = wide(CLASS_NAME);
    let mut wc: WNDCLASSEXW = std::mem::zeroed();
    wc.cbSize = size_of::<WNDCLASSEXW>() as u32;
    wc.style = CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS;
    wc.lpfnWndProc = Some(view_wndproc);
    wc.cbClsExtra = 0;
    wc.cbWndExtra = 0;
    wc.hInstance = hinst;
    wc.hIcon = std::ptr::null_mut();
    wc.hCursor = LoadCursorW(std::ptr::null_mut(), IDC_ARROW);
    wc.hbrBackground = GetSysColorBrush(COLOR_BTNFACE);
    wc.lpszMenuName = std::ptr::null();
    wc.lpszClassName = cname.as_ptr();
    wc.hIconSm = std::ptr::null_mut();
    let atom = RegisterClassExW(&wc);
    atom != 0 || GetLastError() == ERROR_CLASS_ALREADY_EXISTS
}

/// Create the child view.  `selected` is an index into `profile::CONTROLS`;
/// `mapped` has bit i set when CONTROLS[i] has a binding in the current layer.
pub unsafe fn create(
    parent: HWND,
    hinst: HINSTANCE,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    selected: usize,
    mapped: u64,
) -> HWND {
    let st = Box::into_raw(Box::new(ViewState {
        selected,
        mapped,
        hover: None,
        last_down: None,
        cache: None,
        hand: LoadCursorW(std::ptr::null_mut(), IDC_HAND),
    }));
    let cname = wide(CLASS_NAME);
    let empty = wide("");
    let hwnd = CreateWindowExW(
        0,
        cname.as_ptr(),
        empty.as_ptr(),
        WS_CHILD | WS_VISIBLE,
        x,
        y,
        w,
        h,
        parent,
        std::ptr::null_mut(),
        hinst,
        st as *const c_void,
    );
    // If CreateWindowExW fails the state is intentionally left alone: the
    // OS may already have sent WM_NCDESTROY (which frees it) or not at all.
    hwnd
}

pub unsafe fn set_selected(hwnd: HWND, selected: usize) {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ViewState;
    if !ptr.is_null() {
        (*ptr).selected = selected;
        InvalidateRect(hwnd, std::ptr::null(), 0);
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn main_buttons_and_pills_hit() {
        assert_eq!(hit_test(410, 187), Some(0)); // south / A
        assert_eq!(hit_test(445, 152), Some(1)); // east / B
        assert_eq!(hit_test(375, 152), Some(2)); // west / X
        assert_eq!(hit_test(410, 117), Some(3)); // north / Y
        assert_eq!(hit_test(150, 78), Some(4)); // LB
        assert_eq!(hit_test(400, 78), Some(5)); // RB
        assert_eq!(hit_test(135, 40), Some(6)); // LT
        assert_eq!(hit_test(445, 40), Some(7)); // RT
        assert_eq!(hit_test(250, 168), Some(8)); // View
        assert_eq!(hit_test(330, 168), Some(9)); // Menu
    }

    #[test]
    fn dpad_arms_and_center() {
        assert_eq!(hit_test(176, 208), Some(12));
        assert_eq!(hit_test(176, 248), Some(13));
        assert_eq!(hit_test(156, 228), Some(14));
        assert_eq!(hit_test(196, 228), Some(15));
        assert_eq!(hit_test(176, 228), None);
    }

    #[test]
    fn stick_press_and_directions() {
        assert_eq!(hit_test(192, 146), Some(10));
        assert_eq!(hit_test(358, 230), Some(11));
        assert_eq!(hit_test(192, 146 - 40), Some(16)); // ls.up
        assert_eq!(hit_test(192, 146 + 40), Some(17)); // ls.down
        assert_eq!(hit_test(192 - 40, 146), Some(18)); // ls.left
        assert_eq!(hit_test(192 + 40, 146), Some(19)); // ls.right
        assert_eq!(hit_test(192 - 28, 146 - 28), Some(20)); // ls.upleft
        assert_eq!(hit_test(192 + 28, 146 - 28), Some(21)); // ls.upright
        assert_eq!(hit_test(192 - 28, 146 + 28), Some(22)); // ls.downleft
        assert_eq!(hit_test(192 + 28, 146 + 28), Some(23)); // ls.downright
        assert_eq!(hit_test(358, 230 - 40), Some(26)); // rs.up
        assert_eq!(hit_test(358, 230 + 40), Some(27)); // rs.down
        assert_eq!(hit_test(358 - 40, 230), Some(28)); // rs.left
        assert_eq!(hit_test(358 + 40, 230), Some(29)); // rs.right
        assert_eq!(hit_test(358 - 28, 230 - 28), Some(30)); // rs.upleft
        assert_eq!(hit_test(358 + 28, 230 - 28), Some(31)); // rs.upright
        assert_eq!(hit_test(358 - 28, 230 + 28), Some(32)); // rs.downleft
        assert_eq!(hit_test(358 + 28, 230 + 28), Some(33)); // rs.downright
    }

    #[test]
    fn background_and_edge_are_not_controls() {
        assert_eq!(hit_test(5, 5), None);
        assert_eq!(hit_test(290, 300), None);
        assert_eq!(hit_test(579, 399), None);
    }
}
