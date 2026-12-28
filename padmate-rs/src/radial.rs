//! Native radial menu HUD.
//!
//! The overlay is a click-through, non-activating, top-most layered window
//! painted with GDI+ into a 32-bit premultiplied DIB. It deliberately lives
//! outside the WebView: the main window may be hidden to the tray while a
//! controller shortcut is held, and the HUD must still appear.
//!
//! The visual language follows the "C · 双圆角磨砂" mockup: one glass tile per
//! visible stick, dark translucent glass over a blurred snapshot of the desktop
//! behind it, and mint highlights. The snapshot gives the transient overlay a
//! real frosted-glass feel without asking DWM for acrylic (which is fragile
//! with per-pixel layered windows).

use crate::engine::{WheelHud, WheelStickHud};
use crate::profile::{self, RadialConfig};
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, EndPaint, GetDC,
    GetMonitorInfoW, InvalidateRect, MonitorFromPoint, MonitorFromWindow, ReleaseDC, SelectObject,
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, DIB_RGB_COLORS,
    HBITMAP, HDC, HGDIOBJ, MONITORINFO, MONITOR_DEFAULTTOPRIMARY, MONITOR_DEFAULTTONEAREST, SRCCOPY,
};
use windows_sys::Win32::Graphics::GdiPlus::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::GetDpiForSystem;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetSystemMetrics, LoadCursorW, RegisterClassExW,
    SetWindowPos, ShowWindow, UpdateLayeredWindow, HWND_TOPMOST, HTTRANSPARENT, IDC_ARROW,
    MA_NOACTIVATE, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA,
    WM_ERASEBKGND, WM_MOUSEACTIVATE, WM_NCHITTEST, WM_PAINT, WNDCLASSEXW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

// One compact glass tile, exactly the proportions of mockup C. Only one
// stick's wheel is ever drawn. The surrounding margin leaves room for the
// soft shadow and sits outside the card's own bounds.
const HUD_W: f32 = 206.0;
const HUD_H: f32 = 222.0;
const CARD_X: f32 = 16.0;
const CARD_Y: f32 = 16.0;
const CARD_W: f32 = 174.0;
const CARD_H: f32 = 190.0;
const CARD_RADIUS: f32 = 20.0;
const WHEEL_CX: f32 = CARD_X + CARD_W / 2.0;
const WHEEL_CY: f32 = CARD_Y + 102.5;
const WHEEL_R: f32 = 72.0;
const WHEEL_INNER_R: f32 = 33.0;
const HUB_R: f32 = 27.0;
const LABEL_R: f32 = 52.0;
const HUD_CLASS: &str = "PadmateLiteRadialHud";
const PIXEL_FORMAT_PARGB: i32 = 0x000E200B;
// Per-pixel alpha used by the frosted glass. The blurred desktop is kept at
// 25% and the tint gradient adds 34-52%, so the tile stays see-through.
const BACKDROP_ALPHA: u32 = 0x40;

// "C · 双圆角磨砂" active wedge and its saturated ink.
const ACTIVE_STOPS: [u32; 2] = [0xFFD4FFE9, 0xFF40D59B];
const ACTIVE_INK: u32 = 0xFF042017;

struct Palette {
    card_stops: [u32; 3],
    card_border: u32,
    tile_label: u32,
    label: u32,
    wedge_fill: u32,
    wedge_border: u32,
    guide: u32,
    hub: u32,
    hub_border: u32,
    hub_text: u32,
    active_border: u32,
    top_highlight: u32,
}

// Sector centers in GDI+ degrees (0 = right, 90 = down, 270 = up). The index
// order matches the engine's direction order.
const DIR_ANGLES: [f32; 8] = [-90.0, 90.0, 180.0, 0.0, -135.0, -45.0, 135.0, 45.0];

struct Surface {
    hdc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    width: i32,
    height: i32,
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.hdc, self.old);
            DeleteObject(self.bitmap);
            DeleteDC(self.hdc);
        }
    }
}

impl Surface {
    fn new(width: i32, height: i32) -> Option<Self> {
        if width <= 0 || height <= 0 {
            return None;
        }
        unsafe {
            let hdc = CreateCompatibleDC(null_mut());
            if hdc.is_null() {
                return None;
            }
            let mut bmi: BITMAPINFO = zeroed();
            bmi.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            };
            let mut bits: *mut c_void = null_mut();
            let bitmap = CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bitmap.is_null() || bits.is_null() {
                DeleteDC(hdc);
                return None;
            }
            let old = SelectObject(hdc, bitmap);
            Some(Self {
                hdc,
                bitmap,
                old,
                bits: bits.cast::<u8>(),
                width,
                height,
            })
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Layout {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    scale: f32,
}

pub struct RadialHud {
    hwnd: HWND,
    token: usize,
    surface: Option<Surface>,
    layout: Option<Layout>,
    backdrop: Option<Vec<u32>>,
    last: Option<(WheelHud, RadialConfig)>,
    shown: bool,
}

impl RadialHud {
    pub fn new() -> Option<Self> {
        unsafe {
            let mut input: GdiplusStartupInput = zeroed();
            input.GdiplusVersion = 1;
            let mut token: usize = 0;
            if GdiplusStartup(&mut token, &input, null_mut()) != 0 {
                return None;
            }
            let hinst = GetModuleHandleW(std::ptr::null());
            let class = wide(HUD_CLASS);
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                style: 0,
                lpfnWndProc: Some(radial_wndproc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinst,
                hIcon: null_mut(),
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                hbrBackground: null_mut(),
                lpszMenuName: std::ptr::null(),
                lpszClassName: class.as_ptr(),
                hIconSm: null_mut(),
            };
            // RegisterClassExW fails harmlessly if the class already exists.
            RegisterClassExW(&wc);
            let title = wide("padmate径向菜单");
            let ex_style = WS_EX_LAYERED
                | WS_EX_TRANSPARENT
                | WS_EX_TOPMOST
                | WS_EX_TOOLWINDOW
                | WS_EX_NOACTIVATE;
            let hwnd = CreateWindowExW(
                ex_style,
                class.as_ptr(),
                title.as_ptr(),
                WS_POPUP,
                0,
                0,
                100,
                100,
                null_mut(),
                null_mut(),
                hinst,
                null_mut(),
            );
            if hwnd.is_null() {
                GdiplusShutdown(token);
                return None;
            }
            Some(Self {
                hwnd,
                token,
                surface: None,
                layout: None,
                backdrop: None,
                last: None,
                shown: false,
            })
        }
    }

    fn hide(&mut self) {
        if self.shown {
            unsafe {
                ShowWindow(self.hwnd, SW_HIDE);
            }
            self.shown = false;
        }
        self.last = None;
        self.layout = None;
        self.surface = None;
        self.backdrop = None;
    }

    /// Paint or hide the overlay to match the latest engine snapshot.
    pub fn update(&mut self, hud: &WheelHud) {
        let cfg = profile::read_radial_config(&profile::data_dir());
        let visible = visible_wheels(hud);
        if visible.is_empty() {
            self.hide();
            return;
        }
        unsafe {
            let layout = compute_layout(&cfg);
            let relayout = self.layout != Some(layout);
            if relayout {
                if self.shown {
                    ShowWindow(self.hwnd, SW_HIDE);
                    self.shown = false;
                }
                self.surface = Surface::new(layout.width, layout.height);
                self.backdrop = None;
                if let Some(surface) = self.surface.as_ref() {
                    if let Some(pixels) = capture_screen(&surface, layout.x, layout.y) {
                        let radius = ((13.0 * layout.scale) as usize).max(2);
                        self.backdrop = Some(blur_backdrop(pixels, surface.width as usize, surface.height as usize, radius));
                    }
                }
                self.layout = Some(layout);
                if self.surface.is_some() {
                    SetWindowPos(
                        self.hwnd,
                        HWND_TOPMOST,
                        layout.x,
                        layout.y,
                        layout.width,
                        layout.height,
                        SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    );
                }
            }
            let Some(surface) = self.surface.as_ref() else { return };
            if !self.shown {
                ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                self.shown = true;
            }
            let changed = self.last.as_ref() != Some(&(hud.clone(), cfg.clone()));
            if !relayout && !changed && self.shown {
                return;
            }
            if render(surface, layout.scale, hud, &visible, self.backdrop.as_deref()) {
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                // `UpdateLayeredWindow` also positions the window when `pptDst`
                // is non-null, so it must carry the computed placement.
                let pt_dst = POINT {
                    x: layout.x,
                    y: layout.y,
                };
                let pt_src = POINT { x: 0, y: 0 };
                let size = SIZE {
                    cx: surface.width,
                    cy: surface.height,
                };
                UpdateLayeredWindow(
                    self.hwnd,
                    null_mut(),
                    &pt_dst,
                    &size,
                    surface.hdc,
                    &pt_src,
                    0,
                    &blend,
                    ULW_ALPHA,
                );
                self.last = Some((hud.clone(), cfg));
                InvalidateRect(self.hwnd, std::ptr::null(), 0);
            }
        }
    }
}

impl Drop for RadialHud {
    fn drop(&mut self) {
        unsafe {
            if self.shown {
                ShowWindow(self.hwnd, SW_HIDE);
            }
            DestroyWindow(self.hwnd);
            self.surface = None;
            GdiplusShutdown(self.token);
        }
    }
}

unsafe extern "system" fn radial_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCHITTEST => HTTRANSPARENT as LRESULT,
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps = zeroed();
            BeginPaint(hwnd, &mut ps);
            EndPaint(hwnd, &ps);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Which stick's wheel should be drawn. Only one wheel is ever visible: the
/// stick that is currently pushing takes priority, otherwise the left wheel is
/// used as the idle preview.
fn visible_wheels(hud: &WheelHud) -> Vec<usize> {
    if !hud.open {
        return Vec::new();
    }
    let ready = |i: usize| hud.sticks[i].open;
    let active = (0..2).find(|&i| ready(i) && hud.sticks[i].dirs.iter().any(|&d| d));
    active
        .or_else(|| (0..2).find(|&i| ready(i)))
        .into_iter()
        .collect()
}

fn compute_layout(cfg: &RadialConfig) -> Layout {
    unsafe {
        // The position setting is relative to the primary monitor's work
        // area, matching the preview shown in the settings page.
        let mut monitor = MonitorFromPoint(
            POINT { x: 0, y: 0 },
            MONITOR_DEFAULTTOPRIMARY,
        );
        if monitor.is_null() {
            monitor = MonitorFromWindow(null_mut(), MONITOR_DEFAULTTONEAREST);
        }
        let mut info: MONITORINFO = zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        let work = if !monitor.is_null() && GetMonitorInfoW(monitor, &mut info) != 0 {
            info.rcWork
        } else {
            RECT {
                left: 0,
                top: 0,
                right: GetSystemMetrics(0).max(1024),
                bottom: GetSystemMetrics(1).max(720),
            }
        };
        let dpi = GetDpiForSystem();
        let dpi = if dpi == 0 { 96 } else { dpi };
        let work_w = (work.right - work.left).max(1) as f32;
        let work_h = (work.bottom - work.top).max(1) as f32;
        let mut scale = dpi as f32 / 96.0 * cfg.size.clamp(0.6, 1.5) as f32;
        let fit = (work_w * 0.94 / (HUD_W * scale))
            .min(work_h * 0.94 / (HUD_H * scale))
            .min(1.0);
        scale *= fit;
        let width = (HUD_W * scale).round().max(1.0) as i32;
        let height = (HUD_H * scale).round().max(1.0) as i32;
        // x/y are fractions of the travel inside the work area: 0 = flush
        // with the left/top edge, 1 = flush with the right/bottom edge, 0.5 =
        // centred. This stays useful across resolutions and DPI scales.
        let travel_x = (work_w - width as f32).max(0.0);
        let travel_y = (work_h - height as f32).max(0.0);
        let x = work.left + (travel_x * cfg.x.clamp(0.0, 1.0) as f32).round() as i32;
        let y = work.top + (travel_y * cfg.y.clamp(0.0, 1.0) as f32).round() as i32;
        Layout {
            x,
            y,
            width,
            height,
            scale,
        }
    }
}

fn capture_screen(surface: &Surface, x: i32, y: i32) -> Option<Vec<u32>> {
    unsafe {
        let screen = GetDC(null_mut());
        if screen.is_null() {
            return None;
        }
        let ok = BitBlt(
            surface.hdc,
            0,
            0,
            surface.width,
            surface.height,
            screen,
            x,
            y,
            SRCCOPY,
        );
        ReleaseDC(null_mut(), screen);
        if ok == 0 {
            return None;
        }
        let count = (surface.width as usize) * (surface.height as usize);
        let raw = surface.bits as *const u32;
        let mut out = Vec::with_capacity(count);
        for i in 0..count {
            // GDI DIB is 0x00RRGGBB; GDI+ PARGB needs 0xAARRGGBB.
            out.push(0xFF00_0000 | raw.add(i).read_unaligned() & 0x00FF_FFFF);
        }
        Some(out)
    }
}

/// Blur a captured BGRX backdrop with an O(n) box blur and convert it to a
/// premultiplied, semi-transparent ARGB snapshot. GDI+ blends it into the
/// layered surface with `AC_SRC_ALPHA`, which is what makes the glass actually
/// translucent on screen.
fn blur_backdrop(mut pixels: Vec<u32>, width: usize, height: usize, radius: usize) -> Vec<u32> {
    if width == 0 || height == 0 || pixels.len() != width * height {
        return pixels;
    }
    let r = radius.min(width / 2).min(height / 2).max(1);
    let mut tmp = vec![0u32; pixels.len()];
    for y in 0..height {
        let row = &pixels[y * width..(y + 1) * width];
        let (mut sr, mut sg, mut sb) = (0u32, 0u32, 0u32);
        for p in row.iter().take((r + 1).min(width)) {
            sr += (p >> 16) & 0xFF;
            sg += (p >> 8) & 0xFF;
            sb += p & 0xFF;
        }
        for x in 0..width {
            let lo = x.saturating_sub(r);
            let hi = (x + r + 1).min(width);
            let count = (hi - lo) as u32;
            tmp[y * width + x] =
                0xFF00_0000 | ((sr / count) << 16) | ((sg / count) << 8) | (sb / count);
            if x >= r {
                let p = row[x - r];
                sr -= (p >> 16) & 0xFF;
                sg -= (p >> 8) & 0xFF;
                sb -= p & 0xFF;
            }
            if x + r + 1 < width {
                let p = row[x + r + 1];
                sr += (p >> 16) & 0xFF;
                sg += (p >> 8) & 0xFF;
                sb += p & 0xFF;
            }
        }
    }
    for x in 0..width {
        let (mut sr, mut sg, mut sb) = (0u32, 0u32, 0u32);
        for y in 0..(r + 1).min(height) {
            let p = tmp[y * width + x];
            sr += (p >> 16) & 0xFF;
            sg += (p >> 8) & 0xFF;
            sb += p & 0xFF;
        }
        for y in 0..height {
            let lo = y.saturating_sub(r);
            let hi = (y + r + 1).min(height);
            let count = (hi - lo) as u32;
            let cr = sr / count;
            let cg = sg / count;
            let cb = sb / count;
            let a = BACKDROP_ALPHA;
            pixels[y * width + x] = (a << 24)
                | ((((cr * a) + 127) / 255) << 16)
                | ((((cg * a) + 127) / 255) << 8)
                | (((cb * a) + 127) / 255);
            if y >= r {
                let p = tmp[(y - r) * width + x];
                sr -= (p >> 16) & 0xFF;
                sg -= (p >> 8) & 0xFF;
                sb -= p & 0xFF;
            }
            if y + r + 1 < height {
                let p = tmp[(y + r + 1) * width + x];
                sr += (p >> 16) & 0xFF;
                sg += (p >> 8) & 0xFF;
                sb += p & 0xFF;
            }
        }
    }
    pixels
}

/// Average brightness of the un-premultiplied desktop snapshot under the HUD.
/// The glass picks a light or dark palette from this so text stays legible on
/// both bright and dark desktops.
fn backdrop_is_light(pixels: &[u32]) -> bool {
    if pixels.is_empty() {
        return false;
    }
    let step = (pixels.len() / 4096).max(1);
    let mut sum = 0u64;
    let mut count = 0u64;
    for p in pixels.iter().step_by(step) {
        let a = (p >> 24) & 0xFF;
        if a == 0 {
            continue;
        }
        let r = ((((p >> 16) & 0xFF) * 255 / a).min(255)) as u64;
        let g = ((((p >> 8) & 0xFF) * 255 / a).min(255)) as u64;
        let b = ((((p & 0xFF) * 255 / a).min(255))) as u64;
        sum += r * 299 + g * 587 + b * 114;
        count += 1;
    }
    count > 0 && sum / (count * 1000) > 150
}

// ---------------------------------------------------------------------------
// GDI+ painting helpers
// ---------------------------------------------------------------------------

fn argb(a: u32, r: u32, g: u32, b: u32) -> u32 {
    (a << 24) | (r << 16) | (g << 8) | b
}

fn round_rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> *mut GpPath {
    unsafe {
        let mut path: *mut GpPath = null_mut();
        if GdipCreatePath(FillModeWinding, &mut path) != 0 || path.is_null() {
            return null_mut();
        }
        let rr = r.min(w / 2.0).min(h / 2.0);
        GdipAddPathArc(path, x, y, rr * 2.0, rr * 2.0, 180.0, 90.0);
        GdipAddPathLine(path, x + rr, y, x + w - rr, y);
        GdipAddPathArc(path, x + w - rr * 2.0, y, rr * 2.0, rr * 2.0, 270.0, 90.0);
        GdipAddPathLine(path, x + w, y + rr, x + w, y + h - rr);
        GdipAddPathArc(path, x + w - rr * 2.0, y + h - rr * 2.0, rr * 2.0, rr * 2.0, 0.0, 90.0);
        GdipAddPathLine(path, x + w - rr, y + h, x + rr, y + h);
        GdipAddPathArc(path, x, y + h - rr * 2.0, rr * 2.0, rr * 2.0, 90.0, 90.0);
        GdipAddPathLine(path, x, y + h - rr, x, y + rr);
        GdipClosePathFigure(path);
        path
    }
}

unsafe fn fill_brush(_g: *mut GpGraphics, color: u32, draw: impl FnOnce(*mut GpSolidFill)) {
    let mut brush: *mut GpSolidFill = null_mut();
    if GdipCreateSolidFill(color, &mut brush) == 0 && !brush.is_null() {
        draw(brush);
        GdipDeleteBrush(brush as *mut GpBrush);
    }
}

unsafe fn with_pen(_g: *mut GpGraphics, color: u32, width: f32, draw: impl FnOnce(*mut GpPen)) {
    let mut pen: *mut GpPen = null_mut();
    if GdipCreatePen1(color, width, UnitPixel, &mut pen) == 0 && !pen.is_null() {
        draw(pen);
        GdipDeletePen(pen);
    }
}

unsafe fn fill_round_rect(g: *mut GpGraphics, color: u32, x: f32, y: f32, w: f32, h: f32, r: f32) {
    let path = round_rect_path(x, y, w, h, r);
    if path.is_null() {
        return;
    }
    fill_brush(g, color, |brush| {
        GdipFillPath(g, brush as *mut GpBrush, path);
    });
    GdipDeletePath(path);
}

unsafe fn fill_path_gradient(
    g: *mut GpGraphics,
    path: *mut GpPath,
    rect: RectF,
    colors: &[u32],
    positions: &[f32],
) {
    if colors.len() < 2 || colors.len() != positions.len() || path.is_null() {
        return;
    }
    let mut brush: *mut GpLineGradient = null_mut();
    if GdipCreateLineBrushFromRect(
        &rect,
        colors[0],
        colors[colors.len() - 1],
        LinearGradientModeForwardDiagonal,
        WrapModeTileFlipXY,
        &mut brush,
    ) != 0
        || brush.is_null()
    {
        return;
    }
    if colors.len() > 2 {
        // `GdipSetLinePresetBlend` carries intermediate stops (colours include
        // alpha), which is how the CSS 3-stop glass gradients are reproduced.
        GdipSetLinePresetBlend(brush, colors.as_ptr(), positions.as_ptr(), colors.len() as i32);
    }
    GdipFillPath(g, brush as *mut GpBrush, path);
    GdipDeleteBrush(brush as *mut GpBrush);
}

#[allow(clippy::too_many_arguments)]
unsafe fn fill_round_rect_gradient(
    g: *mut GpGraphics,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    colors: &[u32],
    positions: &[f32],
) {
    let path = round_rect_path(x, y, w, h, r);
    if path.is_null() {
        return;
    }
    fill_path_gradient(
        g,
        path,
        RectF {
            X: x,
            Y: y,
            Width: w,
            Height: h,
        },
        colors,
        positions,
    );
    GdipDeletePath(path);
}

unsafe fn stroke_round_rect(g: *mut GpGraphics, color: u32, width: f32, x: f32, y: f32, w: f32, h: f32, r: f32) {
    let path = round_rect_path(x, y, w, h, r);
    if path.is_null() {
        return;
    }
    with_pen(g, color, width, |pen| {
        GdipDrawPath(g, pen, path);
    });
    GdipDeletePath(path);
}

/// An annular sector (wedge) between `ri` and `ro`, matching the SVG wedge in
/// mockup C. GDI+ angles are clockwise degrees: 0 = right, 90 = down.
fn wedge_path(cx: f32, cy: f32, ri: f32, ro: f32, start: f32, sweep: f32) -> *mut GpPath {
    unsafe {
        let mut path: *mut GpPath = null_mut();
        if GdipCreatePath(FillModeWinding, &mut path) != 0 || path.is_null() {
            return null_mut();
        }
        let end = start + sweep;
        let end_rad = end.to_radians();
        GdipAddPathArc(path, cx - ro, cy - ro, ro * 2.0, ro * 2.0, start, sweep);
        GdipAddPathLine(
            path,
            cx + ro * end_rad.cos(),
            cy + ro * end_rad.sin(),
            cx + ri * end_rad.cos(),
            cy + ri * end_rad.sin(),
        );
        GdipAddPathArc(path, cx - ri, cy - ri, ri * 2.0, ri * 2.0, end, -sweep);
        GdipClosePathFigure(path);
        path
    }
}

unsafe fn stroke_line(
    g: *mut GpGraphics,
    color: u32,
    width: f32,
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
) {
    with_pen(g, color, width, |pen| {
        GdipDrawLine(g, pen, x1, y1, x2, y2);
    });
}

unsafe fn fill_circle(g: *mut GpGraphics, color: u32, cx: f32, cy: f32, r: f32) {
    fill_brush(g, color, |brush| {
        GdipFillEllipse(g, brush as *mut GpBrush, cx - r, cy - r, r * 2.0, r * 2.0);
    });
}

unsafe fn stroke_circle(g: *mut GpGraphics, color: u32, width: f32, cx: f32, cy: f32, r: f32) {
    with_pen(g, color, width, |pen| {
        GdipDrawEllipse(g, pen, cx - r, cy - r, r * 2.0, r * 2.0);
    });
}

unsafe fn font_family(name: &str) -> *mut GpFontFamily {
    let w = wide(name);
    let mut family: *mut GpFontFamily = null_mut();
    if GdipCreateFontFamilyFromName(w.as_ptr(), null_mut(), &mut family) != 0 {
        null_mut()
    } else {
        family
    }
}

fn is_light_text(color: u32) -> bool {
    let r = (color >> 16) & 0xFF;
    let g = (color >> 8) & 0xFF;
    let b = color & 0xFF;
    r * 299 + g * 587 + b * 114 > 140 * 1000
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_text_aligned(
    g: *mut GpGraphics,
    family: *mut GpFontFamily,
    text: &str,
    size: f32,
    bold: bool,
    color: u32,
    cx: f32,
    cy: f32,
    max_w: f32,
    min_size: f32,
    align: i32,
) {
    if text.is_empty() || family.is_null() {
        return;
    }
    let w: Vec<u16> = text.encode_utf16().collect();
    let mut fmt: *mut GpStringFormat = null_mut();
    if GdipCreateStringFormat(0, 0, &mut fmt) != 0 || fmt.is_null() {
        return;
    }
    GdipSetStringFormatAlign(fmt, align);
    GdipSetStringFormatLineAlign(fmt, StringAlignmentCenter);
    let style = if bold { FontStyleBold } else { FontStyleRegular };
    let mut font: *mut GpFont = null_mut();
    if GdipCreateFont(family, size, style, UnitPixel, &mut font) != 0 || font.is_null() {
        GdipDeleteStringFormat(fmt);
        return;
    }
    let measure_rect = RectF {
        X: cx - 500.0,
        Y: cy - 200.0,
        Width: 1000.0,
        Height: 400.0,
    };
    let mut bbox: RectF = zeroed();
    let mut chars = 0i32;
    let mut lines = 0i32;
    if GdipMeasureString(
        g,
        w.as_ptr(),
        w.len() as i32,
        font,
        &measure_rect,
        fmt,
        &mut bbox,
        &mut chars,
        &mut lines,
    ) == 0
        && bbox.Width > max_w
        && bbox.Width > 0.0
    {
        let fitted = (size * max_w / bbox.Width).max(min_size);
        if fitted < size - 0.1 {
            GdipDeleteFont(font);
            font = null_mut();
            GdipCreateFont(family, fitted, style, UnitPixel, &mut font);
        }
    }
    if !font.is_null() {
        let (bx, bw) = if align == StringAlignmentNear {
            (cx, max_w)
        } else {
            (cx - (max_w + 8.0) / 2.0, max_w + 8.0)
        };
        let layout = RectF {
            X: bx,
            Y: cy - 26.0,
            Width: bw,
            Height: 52.0,
        };
        // A single soft drop shadow instead of a dark outline. An eight-way
        // rim made the small text look smudged and completely swallowed the
        // hub glyph; the old radial menu had clean white lettering.
        if is_light_text(color) {
            fill_brush(g, argb(0x66, 3, 7, 12), |brush| {
                let shadow = RectF {
                    X: layout.X,
                    Y: layout.Y + 1.0,
                    Width: layout.Width,
                    Height: layout.Height,
                };
                GdipDrawString(
                    g,
                    w.as_ptr(),
                    w.len() as i32,
                    font,
                    &shadow,
                    fmt,
                    brush as *mut GpBrush,
                );
            });
        }
        fill_brush(g, color, |brush| {
            GdipDrawString(
                g,
                w.as_ptr(),
                w.len() as i32,
                font,
                &layout,
                fmt,
                brush as *mut GpBrush,
            );
        });
        GdipDeleteFont(font);
    }
    GdipDeleteStringFormat(fmt);
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_text(
    g: *mut GpGraphics,
    family: *mut GpFontFamily,
    text: &str,
    size: f32,
    bold: bool,
    color: u32,
    cx: f32,
    cy: f32,
    max_w: f32,
    min_size: f32,
) {
    draw_text_aligned(g, family, text, size, bold, color, cx, cy, max_w, min_size, StringAlignmentCenter);
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_text_left(
    g: *mut GpGraphics,
    family: *mut GpFontFamily,
    text: &str,
    size: f32,
    bold: bool,
    color: u32,
    x: f32,
    cy: f32,
    max_w: f32,
    min_size: f32,
) {
    draw_text_aligned(g, family, text, size, bold, color, x, cy, max_w, min_size, StringAlignmentNear);
}

#[allow(clippy::too_many_arguments)]
fn render(
    surface: &Surface,
    scale: f32,
    hud: &WheelHud,
    visible: &[usize],
    backdrop: Option<&[u32]>,
) -> bool {
    unsafe {
        let mut bitmap: *mut GpBitmap = null_mut();
        if GdipCreateBitmapFromScan0(
            surface.width,
            surface.height,
            surface.width * 4,
            PIXEL_FORMAT_PARGB,
            surface.bits,
            &mut bitmap,
        ) != 0
            || bitmap.is_null()
        {
            return false;
        }
        let mut g: *mut GpGraphics = null_mut();
        if GdipGetImageGraphicsContext(bitmap as *mut GpImage, &mut g) != 0 || g.is_null() {
            GdipDisposeImage(bitmap as *mut GpImage);
            return false;
        }
        let Some(&which) = visible.first() else {
            GdipDeleteGraphics(g);
            GdipDisposeImage(bitmap as *mut GpImage);
            return false;
        };
        let light = backdrop.map(backdrop_is_light).unwrap_or(false);
        // Idle glass is neutral: no colour until a direction is chosen. Only
        // the selected wedge is mint (ACTIVE_STOPS / ACTIVE_INK below). Over a
        // bright wallpaper the card becomes more opaque and slightly deeper
        // instead of switching to a milky white theme.
        let pal = Palette {
            card_stops: if light {
                [
                    argb(0xE8, 34, 36, 39),
                    argb(0xD8, 24, 26, 29),
                    argb(0xE0, 17, 19, 22),
                ]
            } else {
                // linear-gradient(150deg, rgba(50,53,57,.52) 0%,
                //   rgba(27,29,32,.34) 56%, rgba(19,21,24,.44) 100%)
                [
                    argb(0x85, 50, 53, 57),
                    argb(0x57, 27, 29, 32),
                    argb(0x70, 19, 21, 24),
                ]
            },
            card_border: if light {
                argb(0x3C, 255, 255, 255)
            } else {
                argb(0x24, 255, 255, 255)
            },
            tile_label: argb(0xCC, 241, 243, 245),
            label: argb(0xEE, 255, 255, 255),
            wedge_fill: argb(0x12, 255, 255, 255),
            wedge_border: argb(0x1C, 255, 255, 255),
            guide: argb(0x18, 255, 255, 255),
            hub: argb(0x8A, 5, 9, 13),
            hub_border: argb(0x24, 255, 255, 255),
            hub_text: argb(0xF2, 255, 255, 255),
            active_border: argb(0x52, 255, 255, 255),
            top_highlight: if light {
                argb(0x40, 255, 255, 255)
            } else {
                argb(0x2E, 255, 255, 255)
            },
        };
        GdipGraphicsClear(g, 0);
        GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
        GdipSetTextRenderingHint(g, TextRenderingHintAntiAliasGridFit);
        GdipScaleWorldTransform(g, scale, scale, MatrixOrderPrepend);

        let mut bg: *mut GpBitmap = null_mut();
        if let Some(pixels) = backdrop {
            if pixels.len() == (surface.width as usize) * (surface.height as usize) {
                if GdipCreateBitmapFromScan0(
                    surface.width,
                    surface.height,
                    surface.width * 4,
                    PIXEL_FORMAT_PARGB,
                    pixels.as_ptr() as *const u8,
                    &mut bg,
                ) != 0
                {
                    bg = null_mut();
                }
            }
        }

        let family = {
            let f = font_family("Microsoft YaHei UI");
            if f.is_null() {
                font_family("Segoe UI")
            } else {
                f
            }
        };

        let clip = round_rect_path(CARD_X, CARD_Y, CARD_W, CARD_H, CARD_RADIUS);
        // Soft shadow, only outside the tile. `box-shadow` should never show
        // through the translucent glass.
        if !clip.is_null() {
            GdipSetClipPath(g, clip, CombineModeExclude);
        }
        for i in (0..8).rev() {
            let grow = 1.0 + i as f32 * 1.25;
            fill_round_rect(
                g,
                argb(0x07, 0, 0, 0),
                CARD_X - grow,
                CARD_Y - grow + 2.0 + grow * 0.3,
                CARD_W + grow * 2.0,
                CARD_H + grow * 2.0,
                CARD_RADIUS + grow,
            );
        }
        GdipResetClip(g);
        if !clip.is_null() {
            GdipSetClipPath(g, clip, CombineModeReplace);
        }
        if !bg.is_null() {
            // Blurred desktop snapshot, then the mint-tinted glass gradient on
            // top. `BACKDROP_ALPHA` is baked into the premultiplied snapshot.
            GdipDrawImageRectI(g, bg as *mut GpImage, 0, 0, HUD_W as i32, HUD_H as i32);
        } else {
            fill_round_rect(g, argb(0xE6, 11, 15, 22), CARD_X, CARD_Y, CARD_W, CARD_H, CARD_RADIUS);
        }
        fill_round_rect_gradient(
            g,
            CARD_X,
            CARD_Y,
            CARD_W,
            CARD_H,
            CARD_RADIUS,
            &pal.card_stops,
            &[0.0, 0.56, 1.0],
        );
        GdipResetClip(g);
        if !clip.is_null() {
            GdipDeletePath(clip);
        }
        stroke_round_rect(
            g,
            pal.card_border,
            1.0,
            CARD_X + 0.5,
            CARD_Y + 0.5,
            CARD_W - 1.0,
            CARD_H - 1.0,
            CARD_RADIUS - 0.5,
        );
        // The inset 1px top highlight from `box-shadow: inset 0 1px 0 ...`.
        stroke_line(
            g,
            pal.top_highlight,
            1.0,
            CARD_X + CARD_RADIUS,
            CARD_Y + 1.5,
            CARD_X + CARD_W - CARD_RADIUS,
            CARD_Y + 1.5,
        );

        let cx = WHEEL_CX;
        let cy = WHEEL_CY;
        let stick: &WheelStickHud = &hud.sticks[which];
        let open = stick.open;

        let tile_label = if which == 0 { "左摇杆" } else { "右摇杆" };
        // Tile label: 10px semibold, top-left. GDI+ renders the label as one
        // string so the glyphs keep their natural stroke weight (splitting it
        // into 11px-wide per-glyph boxes made the small text look washed out).
        draw_text_left(
            g,
            family,
            tile_label,
            10.0,
            true,
            pal.tile_label,
            CARD_X + 14.0,
            CARD_Y + 18.0,
            70.0,
            8.0,
        );
        stroke_circle(g, pal.guide, 1.0, cx, cy, WHEEL_R + 3.0);

        let eight = stick.labels[4..].iter().any(|label| !label.is_empty());
        let dirs: &[usize] = if eight {
            &[0, 1, 2, 3, 4, 5, 6, 7]
        } else {
            &[0, 1, 2, 3]
        };
        let half = if eight { 22.5 } else { 45.0 };
        // Mockup C: 6 degree gaps for four directions; tighter gaps for eight
        // so the smaller wedges keep a useful label area.
        let gap = if eight { 2.2 } else { 6.0 };
        for &dir in dirs {
            // Logical directions: top = up. The engine applies the rotation
            // setting to stick input; the menu is always drawn unrotated.
            let angle = DIR_ANGLES[dir];
            let sweep = half * 2.0 - gap;
            let start = angle - half + gap / 2.0;
            let active = open && stick.dirs[dir];
            let configured = !stick.labels[dir].is_empty();
            let path = wedge_path(cx, cy, WHEEL_INNER_R, WHEEL_R, start, sweep);
            if path.is_null() {
                continue;
            }

            if active {
                // Soft mint glow around the selected wedge. GDI+ has no blur
                // filter, so a couple of wider translucent copies approximate
                // the mockup's `drop-shadow(0 0 7px rgba(100,231,178,.42))`.
                for (extra, alpha) in [(4.0_f32, 0x10_u32), (2.0, 0x1E)] {
                    let halo =
                        wedge_path(cx, cy, WHEEL_INNER_R, WHEEL_R + extra, start - 0.6, sweep + 1.2);
                    if !halo.is_null() {
                        fill_brush(g, argb(alpha, 100, 231, 178), |brush| {
                            GdipFillPath(g, brush as *mut GpBrush, halo);
                        });
                        GdipDeletePath(halo);
                    }
                }
                fill_path_gradient(
                    g,
                    path,
                    RectF {
                        X: cx - WHEEL_R,
                        Y: cy - WHEEL_R,
                        Width: WHEEL_R * 2.0,
                        Height: WHEEL_R * 2.0,
                    },
                    &ACTIVE_STOPS,
                    &[0.0, 1.0],
                );
            } else {
                fill_brush(g, pal.wedge_fill, |brush| {
                    GdipFillPath(g, brush as *mut GpBrush, path);
                });
            }
            with_pen(
                g,
                if active { pal.active_border } else { pal.wedge_border },
                0.8,
                |pen| {
                    GdipDrawPath(g, pen, path);
                },
            );
            GdipDeletePath(path);

            let rad = angle.to_radians();
            let (text, color, size, bold) = if configured {
                (
                    stick.labels[dir].as_str(),
                    if active { ACTIVE_INK } else { pal.label },
                    if eight { 8.5 } else { 10.0 },
                    true,
                )
            } else {
                (
                    "未设置",
                    if active { ACTIVE_INK } else { pal.label },
                    if eight { 7.6 } else { 9.0 },
                    false,
                )
            };
            draw_text(
                g,
                family,
                text,
                size,
                bold,
                color,
                cx + rad.cos() * LABEL_R,
                cy + rad.sin() * LABEL_R,
                if eight { 36.0 } else { 64.0 },
                6.0,
            );
        }

        fill_circle(g, pal.hub, cx, cy, HUB_R);
        stroke_circle(g, pal.hub_border, 1.0, cx, cy, HUB_R);
        // Mockup C keeps only the stick glyph in the hub ("左"/"右"); the
        // selected direction is already visible as the highlighted wedge.
        draw_text(
            g,
            family,
            if which == 0 { "左" } else { "右" },
            10.0,
            true,
            pal.hub_text,
            cx,
            cy,
            32.0,
            7.0,
        );

        if !family.is_null() {
            GdipDeleteFontFamily(family);
        }
        if !bg.is_null() {
            GdipDisposeImage(bg as *mut GpImage);
        }
        GdipDeleteGraphics(g);
        GdipDisposeImage(bitmap as *mut GpImage);
        true
    }
}
