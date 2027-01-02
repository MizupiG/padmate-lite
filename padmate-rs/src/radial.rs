//! Native radial menu HUD.
//!
//! The overlay is a click-through, non-activating, top-most layered window
//! painted with GDI+ into a 32-bit premultiplied DIB. It deliberately lives
//! outside the WebView: the main window may be hidden to the tray while a
//! controller shortcut is held, and the HUD must still appear.
//!
//! Each visible stick gets one DWM-acrylic tile with native Windows 11
//! rounded corners, with mint highlights. The material can be switched
//! between light frosted glass and smoky frosted glass. There is intentionally
//! no outer drop shadow. A second, non-layered window under the click-through
//! UI layer supplies the live backdrop blur; DWM composites it, so the HUD
//! stays cheap even on slow machines while its background keeps changing.

use crate::engine::{WheelHud, WheelStickHud};
use crate::profile::{self, RadialConfig, RadialMaterial};
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmFlush, DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUND,
};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, EndPaint, GetDC,
    GetMonitorInfoW, InvalidateRect, MonitorFromPoint, MonitorFromWindow, ReleaseDC, SelectObject,
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, DIB_RGB_COLORS,
    HBITMAP, HDC, HGDIOBJ, MONITORINFO, MONITOR_DEFAULTTOPRIMARY, MONITOR_DEFAULTTONEAREST, SRCCOPY,
};
use windows_sys::Win32::Graphics::GdiPlus::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::GetDpiForSystem;
use windows_sys::Win32::UI::Controls::MARGINS;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetSystemMetrics, GetWindowLongW,
    LoadCursorW, RegisterClassExW, SetWindowLongW, SetWindowPos, ShowWindow, UpdateLayeredWindow,
    GWL_STYLE, HWND_TOPMOST, HTTRANSPARENT, IDC_ARROW, MA_NOACTIVATE, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA,
    WM_ERASEBKGND, WM_MOUSEACTIVATE, WM_NCHITTEST, WM_PAINT, WNDCLASSEXW, WS_BORDER, WS_EX_LAYERED,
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
// Figma-style continuous corner (the shape behind Apple's iOS squircles):
// 0 is a plain circular corner, 0.6 smoothly joins the straight edges.
const CARD_CORNER_SMOOTHING: f32 = 0.6;
const WHEEL_CX: f32 = CARD_X + CARD_W / 2.0;
const WHEEL_CY: f32 = CARD_Y + 102.5;
const WHEEL_R: f32 = 72.0;
const WHEEL_INNER_R: f32 = 33.0;
const HUB_R: f32 = 27.0;
const LABEL_R: f32 = 52.0;
const HUD_CLASS: &str = "PadmateLiteRadialHud";
const PIXEL_FORMAT_PARGB: i32 = 0x000E200B;

// Active wedge picks up the padmate lite icon gradient (blue → violet) and
// white lettering, matching the blue-violet app icon.
const ACTIVE_STOPS: [u32; 2] = [0xFF2F7BFF, 0xFF7C4DFF];
const ACTIVE_INK: u32 = 0xFFFFFFFF;

struct Palette {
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
    halo: [(f32, u32); 2],
}

struct GlassSpec {
    tint: [f32; 3],
    gradient: [f32; 3],
    sheen: f32,
    grain: f32,
}

fn glass_spec(material: RadialMaterial) -> GlassSpec {
    match material {
        RadialMaterial::Light => GlassSpec {
            tint: [245.0, 251.0, 255.0],
            gradient: [0.62, 0.50, 0.56],
            sheen: 0.10,
            grain: 1.8,
        },
        RadialMaterial::Dark => GlassSpec {
            tint: [10.0, 20.0, 33.0],
            gradient: [0.44, 0.32, 0.42],
            sheen: 0.06,
            grain: 1.5,
        },
    }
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

#[repr(C)]
struct AccentPolicy {
    accent_state: i32,
    accent_flags: i32,
    gradient_color: u32,
    animation_id: i32,
}

#[repr(C)]
struct WindowCompositionAttributeData {
    attribute: i32,
    data: *mut c_void,
    size_of_data: usize,
}

#[link(name = "user32")]
extern "system" {
    fn SetWindowCompositionAttribute(
        hwnd: HWND,
        data: *mut WindowCompositionAttributeData,
    ) -> i32;
}

/// Ask DWM to paint live acrylic behind a plain, non-layered popup. The accent
/// is applied only after that window is on screen; a layered ULW surface on
/// top would otherwise hide it.
fn apply_acrylic(hwnd: HWND, material: RadialMaterial, transparency: f64) -> bool {
    let transparency = transparency.clamp(
        profile::RADIAL_TRANSPARENCY_MIN,
        profile::RADIAL_TRANSPARENCY_MAX,
    );
    let alpha = ((1.0 - transparency / 100.0) * 255.0).round() as u32;
    // Baseline tint per material; the alpha byte is the user's transparency.
    let rgb = match material {
        RadialMaterial::Light => 0x00F4F7FB,
        RadialMaterial::Dark => 0x00202020,
    };
    let gradient_color = (alpha << 24) | rgb;
    let mut policy = AccentPolicy {
        accent_state: 4, // ACCENT_ENABLE_ACRYLICBLURBEHIND
        // Flags=2 makes DWM add an extra darkening pass on top of the tint;
        // 0 keeps the blur transparent and lets the selected material tint it.
        accent_flags: 0,
        gradient_color,
        animation_id: 0,
    };
    let mut data = WindowCompositionAttributeData {
        attribute: 19, // WCA_ACCENT_POLICY
        data: &mut policy as *mut AccentPolicy as *mut c_void,
        size_of_data: size_of::<AccentPolicy>(),
    };
    unsafe { SetWindowCompositionAttribute(hwnd, &mut data) != 0 }
}

fn windows_11() -> bool {
    #[repr(C)]
    struct OsVersionInfo {
        size: u32,
        major: u32,
        minor: u32,
        build: u32,
        platform: u32,
        service_pack: [u16; 128],
    }
    #[link(name = "ntdll")]
    extern "system" {
        fn RtlGetVersion(info: *mut OsVersionInfo) -> i32;
    }
    let mut info = OsVersionInfo {
        size: size_of::<OsVersionInfo>() as u32,
        major: 0,
        minor: 0,
        build: 0,
        platform: 0,
        service_pack: [0; 128],
    };
    unsafe { RtlGetVersion(&mut info) == 0 && info.build >= 22000 }
}

/// DWM only clips a legacy accent to its native rounded corners when the
/// popup carries WS_BORDER and an extended frame. With that switch set it
/// rounds the window and clips the acrylic instead of filling a square.
unsafe fn configure_acrylic_chrome(hwnd: HWND) {
    // The accent must already be active on a plain popup. Adding the border
    // afterwards is what makes DWM apply its native rounded clip to it.
    let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
    SetWindowLongW(hwnd, GWL_STYLE, (style | WS_BORDER) as i32);
    let round = DWMWCP_ROUND;
    DwmSetWindowAttribute(
        hwnd,
        DWMWA_WINDOW_CORNER_PREFERENCE as u32,
        &round as *const i32 as *const c_void,
        size_of::<i32>() as u32,
    );
    let margins = MARGINS {
        cxLeftWidth: 0,
        cxRightWidth: 0,
        cyTopHeight: 0,
        cyBottomHeight: 0,
    };
    DwmExtendFrameIntoClientArea(hwnd, &margins);
    SetWindowPos(
        hwnd,
        null_mut(),
        0,
        0,
        0,
        0,
        SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
    );
}

/// Bounding rectangle of the glass card in screen pixels. The acrylic
/// underlay sits exactly here while the layered UI window keeps the full HUD
/// surface (with its transparent margins).
fn acrylic_bounds(layout: Layout) -> (i32, i32, i32, i32) {
    let scale = layout.scale;
    let left = (CARD_X * scale).floor() as i32;
    let top = (CARD_Y * scale).floor() as i32;
    let right = ((CARD_X + CARD_W) * scale).ceil() as i32;
    let bottom = ((CARD_Y + CARD_H) * scale).ceil() as i32;
    (
        layout.x + left,
        layout.y + top,
        (right - left).max(1),
        (bottom - top).max(1),
    )
}

pub struct RadialHud {
    hwnd: HWND,
    acrylic: HWND,
    token: usize,
    surface: Option<Surface>,
    layout: Option<Layout>,
    last: Option<(WheelHud, RadialConfig)>,
    shown: bool,
    acrylic_look: Option<(RadialMaterial, f64)>,
}

/// Create the non-layered window that carries the DWM acrylic accent. A fresh
/// window is needed for every show: once an accented window has been hidden,
/// re-applying the accent to the same WS_BORDER window leaves it solid white.
unsafe fn create_acrylic_window() -> HWND {
    let hinst = GetModuleHandleW(std::ptr::null());
    let class = wide(HUD_CLASS);
    let title = wide("padmate径向菜单");
    CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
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
    )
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
            let acrylic = create_acrylic_window();
            if acrylic.is_null() {
                DestroyWindow(hwnd);
                GdiplusShutdown(token);
                return None;
            }
            Some(Self {
                hwnd,
                acrylic,
                token,
                surface: None,
                layout: None,
                last: None,
                shown: false,
                acrylic_look: None,
            })
        }
    }

    fn hide(&mut self) {
        let was_shown = self.shown;
        if self.shown {
            unsafe {
                ShowWindow(self.hwnd, SW_HIDE);
                ShowWindow(self.acrylic, SW_HIDE);
            }
            self.shown = false;
        }
        if was_shown {
            unsafe {
                DestroyWindow(self.acrylic);
                self.acrylic = create_acrylic_window();
            }
        }
        self.last = None;
        self.layout = None;
        self.surface = None;
        self.acrylic_look = None;
    }

    pub fn is_visible(&self) -> bool {
        self.shown
    }

    /// Paint or hide the overlay to match the latest engine snapshot.
    pub fn update(&mut self, hud: &WheelHud) {
        let cfg = profile::read_radial_config(&profile::data_dir());
        let visible = visible_wheels(hud);
        if visible.is_empty() {
            self.hide();
            return;
        }
        if self.acrylic.is_null() {
            unsafe {
                self.acrylic = create_acrylic_window();
            }
            if self.acrylic.is_null() {
                return;
            }
        }
        unsafe {
            let layout = compute_layout(&cfg);
            let relayout = self.layout != Some(layout);
            if relayout {
                if self.shown {
                    ShowWindow(self.hwnd, SW_HIDE);
                    ShowWindow(self.acrylic, SW_HIDE);
                    self.shown = false;
                }
                self.surface = Surface::new(layout.width, layout.height);
                self.layout = Some(layout);
                self.last = None;
                self.acrylic_look = None;
                if self.surface.is_some() {
                    let (ax, ay, aw, ah) = acrylic_bounds(layout);
                    SetWindowPos(self.acrylic, HWND_TOPMOST, ax, ay, aw, ah, SWP_NOACTIVATE);
                    SetWindowPos(
                        self.hwnd,
                        HWND_TOPMOST,
                        layout.x,
                        layout.y,
                        layout.width,
                        layout.height,
                        SWP_NOACTIVATE,
                    );
                }
            }
            let Some(surface) = self.surface.as_ref() else { return };
            let changed = self.last.as_ref() != Some(&(hud.clone(), cfg.clone()));
            if !relayout && !changed && self.shown {
                return;
            }
            if render(surface, layout.scale, hud, &visible, None, cfg.material) {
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
                self.last = Some((hud.clone(), cfg.clone()));
                InvalidateRect(self.hwnd, std::ptr::null(), 0);
            }
            if !self.shown {
                ShowWindow(self.acrylic, SW_SHOWNOACTIVATE);
                if self.acrylic_look != Some((cfg.material, cfg.transparency)) {
                    apply_acrylic(self.acrylic, cfg.material, cfg.transparency);
                    self.acrylic_look = Some((cfg.material, cfg.transparency));
                }
                // Let DWM compose the acrylic once before adding WS_BORDER;
                // applying the border in the same beat makes the accent fall
                // back to the solid default surface.
                DwmFlush();
                if windows_11() {
                    configure_acrylic_chrome(self.acrylic);
                }
                ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    layout.x,
                    layout.y,
                    layout.width,
                    layout.height,
                    SWP_NOACTIVATE,
                );
                // Keep the acrylic underlay directly beneath the UI layer.
                SetWindowPos(
                    self.acrylic,
                    self.hwnd,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                );
                self.shown = true;
            } else if self.acrylic_look != Some((cfg.material, cfg.transparency)) {
                apply_acrylic(self.acrylic, cfg.material, cfg.transparency);
                self.acrylic_look = Some((cfg.material, cfg.transparency));
            }
        }
    }
}

impl Drop for RadialHud {
    fn drop(&mut self) {
        unsafe {
            if self.shown {
                ShowWindow(self.hwnd, SW_HIDE);
                ShowWindow(self.acrylic, SW_HIDE);
            }
            DestroyWindow(self.hwnd);
            DestroyWindow(self.acrylic);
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

/// Blur a captured BGRX backdrop with two separable box-blur passes. The
/// result is an opaque RGB snapshot (alpha 0xFF): the material pass below then
/// mixes a tint gradient and sheen over it, exactly like the effect mockups.
fn blur_backdrop(mut pixels: Vec<u32>, width: usize, height: usize, radius: usize) -> Vec<u32> {
    if width == 0 || height == 0 || pixels.len() != width * height {
        return pixels;
    }
    if radius == 0 {
        return pixels;
    }
    let r = radius.min(width / 2).min(height / 2).max(1);
    let mut tmp = vec![0u32; pixels.len()];
    // Precompute the fixed-point reciprocal for every window width (most
    // pixels use 2r+1); a 64-bit division per pixel was a measurable cost.
    let invs: Vec<u64> = (0..=2 * r + 1)
        .map(|count| {
            if count == 0 {
                0
            } else {
                (1u64 << 32) / count as u64
            }
        })
        .collect();
    for _ in 0..2 {
        box_blur_horizontal(&pixels, &mut tmp, width, height, r, &invs);
        box_blur_vertical(&tmp, &mut pixels, width, height, r, &invs);
    }
    pixels
}

fn box_blur_horizontal(
    src: &[u32],
    dst: &mut [u32],
    width: usize,
    height: usize,
    r: usize,
    invs: &[u64],
) {
    for y in 0..height {
        let row = &src[y * width..(y + 1) * width];
        let out = &mut dst[y * width..(y + 1) * width];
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
            let inv = invs[count as usize];
            out[x] = 0xFF00_0000
                | (((sr as u64 * inv) >> 32) as u32) << 16
                | (((sg as u64 * inv) >> 32) as u32) << 8
                | (((sb as u64 * inv) >> 32) as u32);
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
}

fn box_blur_vertical(
    src: &[u32],
    dst: &mut [u32],
    width: usize,
    height: usize,
    r: usize,
    invs: &[u64],
) {
    for x in 0..width {
        let (mut sr, mut sg, mut sb) = (0u32, 0u32, 0u32);
        for y in 0..(r + 1).min(height) {
            let p = src[y * width + x];
            sr += (p >> 16) & 0xFF;
            sg += (p >> 8) & 0xFF;
            sb += p & 0xFF;
        }
        for y in 0..height {
            let lo = y.saturating_sub(r);
            let hi = (y + r + 1).min(height);
            let count = (hi - lo) as u32;
            let inv = invs[count as usize];
            dst[y * width + x] = 0xFF00_0000
                | (((sr as u64 * inv) >> 32) as u32) << 16
                | (((sg as u64 * inv) >> 32) as u32) << 8
                | (((sb as u64 * inv) >> 32) as u32);
            if y >= r {
                let p = src[(y - r) * width + x];
                sr -= (p >> 16) & 0xFF;
                sg -= (p >> 8) & 0xFF;
                sb -= p & 0xFF;
            }
            if y + r + 1 < height {
                let p = src[(y + r + 1) * width + x];
                sr += (p >> 16) & 0xFF;
                sg += (p >> 8) & 0xFF;
                sb += p & 0xFF;
            }
        }
    }
}

fn grain_noise(x: usize, y: usize, seed: u32) -> f32 {
    let mut n = seed ^ (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77);
    n ^= n >> 16;
    n = n.wrapping_mul(0x7FEB_352D);
    n ^= n >> 15;
    n = n.wrapping_mul(0x846C_A68B);
    n ^= n >> 16;
    (n & 0xFFFF) as f32 / 65535.0
}

/// Geometry of one continuous corner. With `smoothing = 0` this collapses to
/// a plain circular arc. Positive smoothing is the Figma/iOS-style transition:
/// two cubic Béziers whose curvature leaves the straight edge at zero, joined
/// by a shorter central arc.
#[derive(Clone, Copy)]
struct CornerMetrics {
    p: f32,
    a: f32,
    b: f32,
    c: f32,
    d: f32,
    arc_len: f32,
    arc_start: f32,
    arc_sweep: f32,
    radius: f32,
}

fn corner_metrics(width: f32, height: f32, radius: f32, smoothing: f32) -> Option<CornerMetrics> {
    let budget = width.min(height) / 2.0;
    let radius = radius.min(budget);
    if radius <= 0.0 || !radius.is_finite() {
        return None;
    }
    let smoothing = smoothing
        .clamp(0.0, 1.0)
        .min((budget / radius - 1.0).max(0.0));
    let p = (1.0 + smoothing) * radius;
    let arc_sweep = 90.0 * (1.0 - smoothing);
    let alpha = (90.0 - arc_sweep) / 2.0;
    let arc_len =
        (arc_sweep * 0.5).to_radians().sin() * radius * std::f32::consts::SQRT_2;
    let p3_to_p4 = radius * (alpha.to_radians() / 2.0).tan();
    let beta = 45.0 * smoothing;
    let c = p3_to_p4 * beta.to_radians().cos();
    let d = c * beta.to_radians().tan();
    let b = (p - arc_len - c - d) / 3.0;
    Some(CornerMetrics {
        p,
        a: 2.0 * b,
        b,
        c,
        d,
        arc_len,
        arc_start: 270.0 + alpha,
        arc_sweep,
        radius,
    })
}

fn push_cubic(
    points: &mut Vec<(f32, f32)>,
    p0: (f32, f32),
    p1: (f32, f32),
    p2: (f32, f32),
    p3: (f32, f32),
    steps: usize,
) {
    for i in 1..=steps {
        let t = i as f32 / steps as f32;
        let u = 1.0 - t;
        points.push((
            u * u * u * p0.0 + 3.0 * u * u * t * p1.0 + 3.0 * u * t * t * p2.0 + t * t * t * p3.0,
            u * u * u * p0.1 + 3.0 * u * u * t * p1.1 + 3.0 * u * t * t * p2.1 + t * t * t * p3.1,
        ));
    }
}

/// Clockwise samples of the top-right corner, from the top edge to the right
/// edge. The other three corners are mirrored copies of this curve.
fn top_right_corner(x: f32, y: f32, w: f32, h: f32, m: &CornerMetrics) -> Vec<(f32, f32)> {
    const CURVE_STEPS: usize = 24;
    const ARC_STEPS: usize = 16;
    let right = x + w;
    let mut points = Vec::with_capacity(CURVE_STEPS * 2 + ARC_STEPS + 1);
    let start = (right - m.p, y);
    points.push(start);
    push_cubic(
        &mut points,
        start,
        (start.0 + m.a, y),
        (start.0 + m.a + m.b, y),
        (right - m.arc_len - m.d, y + m.d),
        CURVE_STEPS,
    );
    let center_x = right - m.radius;
    let center_y = y + m.radius;
    for i in 1..=ARC_STEPS {
        let angle = (m.arc_start + m.arc_sweep * i as f32 / ARC_STEPS as f32).to_radians();
        points.push((
            center_x + m.radius * angle.cos(),
            center_y + m.radius * angle.sin(),
        ));
    }
    let last = *points.last().unwrap();
    let end = (right, y + m.p);
    push_cubic(
        &mut points,
        last,
        (right, last.1 + m.c),
        (right, last.1 + m.b + m.c),
        end,
        CURVE_STEPS,
    );
    points
}

/// Clockwise outline of a rectangle with four continuous corners.
fn rounded_rect_outline(x: f32, y: f32, w: f32, h: f32, radius: f32, smoothing: f32) -> Vec<(f32, f32)> {
    let Some(m) = corner_metrics(w, h, radius, smoothing) else {
        return vec![(x, y), (x + w, y), (x + w, y + h), (x, y + h)];
    };
    let tr = top_right_corner(x, y, w, h, &m);
    let mid_x = x + w / 2.0;
    let mid_y = y + h / 2.0;
    let mut outline = Vec::with_capacity(tr.len() * 4);
    // Top-left: mirror horizontally and reverse (left edge -> top edge).
    for &(px, py) in tr.iter().rev() {
        outline.push((2.0 * mid_x - px, py));
    }
    outline.extend_from_slice(&tr);
    // Bottom-right: mirror vertically and reverse (right edge -> bottom edge).
    for &(px, py) in tr.iter().rev() {
        outline.push((px, 2.0 * mid_y - py));
    }
    // Bottom-left: mirror both (bottom edge -> left edge).
    for &(px, py) in &tr {
        outline.push((2.0 * mid_x - px, 2.0 * mid_y - py));
    }
    outline
}

/// Anti-aliased coverage mask for the continuous-corner glass card.
///
/// Straight edges get exact one-pixel analytic coverage; the four corner
/// regions use 4x4 supersampling against the same polygon that strokes the
/// card border, so the bitmap cutout can never diverge from the GDI+ outline.
struct CardMask {
    outline: Vec<(f32, f32)>,
    corner: f32,
}

impl CardMask {
    fn new() -> Self {
        let corner = corner_metrics(
            CARD_W,
            CARD_H,
            CARD_RADIUS,
            CARD_CORNER_SMOOTHING,
        )
        .map_or(0.0, |m| m.p);
        Self {
            outline: rounded_rect_outline(
                CARD_X,
                CARD_Y,
                CARD_W,
                CARD_H,
                CARD_RADIUS,
                CARD_CORNER_SMOOTHING,
            ),
            corner,
        }
    }

    fn contains(&self, x: f32, y: f32) -> bool {
        let mut inside = false;
        let n = self.outline.len();
        let mut j = n.saturating_sub(1);
        for i in 0..n {
            let (xi, yi) = self.outline[i];
            let (xj, yj) = self.outline[j];
            if (yi > y) != (yj > y) && x < (xj - xi) * (y - yi) / (yj - yi) + xi {
                inside = !inside;
            }
            j = i;
        }
        inside
    }

    fn coverage(&self, px: usize, py: usize, scale: f32) -> f32 {
        if scale <= 0.0 {
            return 0.0;
        }
        let x = (px as f32 + 0.5) / scale;
        let y = (py as f32 + 0.5) / scale;
        let left = CARD_X;
        let top = CARD_Y;
        let right = CARD_X + CARD_W;
        let bottom = CARD_Y + CARD_H;
        let margin = 1.0 / scale;
        let near_left = x < left + self.corner + margin;
        let near_right = x > right - self.corner - margin;
        let near_top = y < top + self.corner + margin;
        let near_bottom = y > bottom - self.corner - margin;
        if (near_left || near_right) && (near_top || near_bottom) {
            const SAMPLES: usize = 4;
            let mut hits = 0usize;
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let dx = (px as f32 + (sx as f32 + 0.5) / SAMPLES as f32) / scale;
                    let dy = (py as f32 + (sy as f32 + 0.5) / SAMPLES as f32) / scale;
                    if self.contains(dx, dy) {
                        hits += 1;
                    }
                }
            }
            return hits as f32 / (SAMPLES * SAMPLES) as f32;
        }
        if x < left - margin || x > right + margin || y < top - margin || y > bottom + margin {
            return 0.0;
        }
        if !near_left && !near_right && !near_top && !near_bottom {
            return 1.0;
        }
        let mut coverage = 1.0f32;
        if near_left {
            coverage = coverage.min(((x - left) * scale + 0.5).clamp(0.0, 1.0));
        }
        if near_right {
            coverage = coverage.min(((right - x) * scale + 0.5).clamp(0.0, 1.0));
        }
        if near_top {
            coverage = coverage.min(((y - top) * scale + 0.5).clamp(0.0, 1.0));
        }
        if near_bottom {
            coverage = coverage.min(((bottom - y) * scale + 0.5).clamp(0.0, 1.0));
        }
        coverage
    }

    /// Rasterise only the four corner regions with scanline sampling. The
    /// corner polygons have ~260 edges, so testing every sub-pixel against all
    /// edges costs tens of milliseconds per glass tile (and every D-pad change
    /// redraws the tile). Scanning each sub-row once and counting the four
    /// horizontal samples per pixel gives the same 4x4 coverage far cheaper.
    /// Non-corner pixels keep the exact analytic straight-edge coverage and
    /// are marked with `-1.0` in the returned map.
    fn corner_coverage_map(&self, width: usize, height: usize, scale: f32) -> Vec<f32> {
        let mut map = vec![-1.0f32; width * height];
        if scale <= 0.0 || self.corner <= 0.0 || width == 0 || height == 0 {
            return map;
        }
        const SAMPLES: usize = 4;
        let inv = 1.0 / scale;
        let margin = inv;
        let left = CARD_X;
        let top = CARD_Y;
        let right = CARD_X + CARD_W;
        let bottom = CARD_Y + CARD_H;
        let mut counts = vec![0u16; width];
        for py in 0..height {
            let y_center = (py as f32 + 0.5) * inv;
            if !(y_center < top + self.corner + margin
                || y_center > bottom - self.corner - margin)
            {
                continue;
            }
            counts.fill(0);
            for sy in 0..SAMPLES {
                let y = (py as f32 + (sy as f32 + 0.5) / SAMPLES as f32) * inv;
                let n = self.outline.len();
                let mut intersections: Vec<f32> = Vec::with_capacity(8);
                let mut j = n.saturating_sub(1);
                for i in 0..n {
                    let (xi, yi) = self.outline[i];
                    let (xj, yj) = self.outline[j];
                    if (yi > y) != (yj > y) {
                        intersections.push((xj - xi) * (y - yi) / (yj - yi) + xi);
                    }
                    j = i;
                }
                if intersections.len() < 2 {
                    continue;
                }
                intersections.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                for span in intersections.chunks_exact(2) {
                    let (x0, x1) = (span[0], span[1]);
                    for px in 0..width {
                        let x_center = (px as f32 + 0.5) * inv;
                        if !(x_center < left + self.corner + margin
                            || x_center > right - self.corner - margin)
                        {
                            continue;
                        }
                        let mut hits = 0u16;
                        for sx in 0..SAMPLES {
                            let x = (px as f32 + (sx as f32 + 0.5) / SAMPLES as f32) * inv;
                            if x >= x0 && x <= x1 {
                                hits += 1;
                            }
                        }
                        counts[px] += hits;
                    }
                }
            }
            for px in 0..width {
                let x_center = (px as f32 + 0.5) * inv;
                if x_center < left + self.corner + margin
                    || x_center > right - self.corner - margin
                {
                    map[py * width + px] =
                        counts[px] as f32 / (SAMPLES * SAMPLES) as f32;
                }
            }
        }
        map
    }
}

#[cfg(test)]
fn rounded_card_coverage(x: usize, y: usize, scale: f32) -> f32 {
    CardMask::new().coverage(x, y, scale)
}

#[derive(Clone, Copy, Default)]
struct GlassPixel {
    coverage: f32,
    mul: f32,
    add_r: f32,
    add_g: f32,
    add_b: f32,
}

/// Everything in the glass tile that does not depend on the backdrop. Building
/// the continuous-corner mask and the expensive per-pixel tint/sheen/noise
/// terms once per (size, material) leaves only a multiply-add per pixel for
/// each live backdrop refresh.
struct GlassTemplate {
    count: usize,
    pixels: Vec<GlassPixel>,
    active: Vec<usize>,
}

impl GlassTemplate {
    fn new(width: usize, height: usize, scale: f32, material: RadialMaterial) -> Self {
        let count = width.saturating_mul(height);
        let mut pixels = vec![GlassPixel::default(); count];
        let mut active = Vec::new();
        if count == 0 {
            return Self {
                count,
                pixels,
                active,
            };
        }
        let spec = glass_spec(material);
        let seed = match material {
            RadialMaterial::Light => 0x2026_1229_u32,
            RadialMaterial::Dark => 0x2026_1230_u32,
        };
        let inv = if scale > 0.0 { 1.0 / scale } else { 1.0 };
        let mask = CardMask::new();
        let corner_coverage = mask.corner_coverage_map(width, height, scale);
        for y in 0..height {
            let ly = (y as f32 + 0.5) * inv - CARD_Y;
            for x in 0..width {
                let idx = y * width + x;
                let sampled = corner_coverage[idx];
                let coverage = if sampled >= 0.0 {
                    sampled
                } else {
                    mask.coverage(x, y, scale)
                };
                if coverage <= 0.0 || (coverage * 255.0).round() as u32 == 0 {
                    continue;
                }
                let lx = (x as f32 + 0.5) * inv - CARD_X;
                let mut alpha = 0.0f32;
                let mut sheen = 0.0f32;
                let mut noise = 0.0f32;
                if lx >= 0.0 && lx <= CARD_W && ly >= 0.0 && ly <= CARD_H {
                    let u = lx / CARD_W;
                    let v = ly / CARD_H;
                    let t = ((u * 0.5 + v * 0.866_025_4) / 1.366_025_4).clamp(0.0, 1.0);
                    alpha = if t <= 0.56 {
                        spec.gradient[0] + (spec.gradient[1] - spec.gradient[0]) * (t / 0.56)
                    } else {
                        spec.gradient[1]
                            + (spec.gradient[2] - spec.gradient[1]) * ((t - 0.56) / 0.44)
                    };
                    if spec.sheen > 0.0 {
                        let sx = (lx - 0.17 * CARD_W) / (0.52 * CARD_W);
                        let sy = (ly - 0.12 * CARD_H) / (0.48 * CARD_H);
                        sheen = spec.sheen * (-(sx * sx + sy * sy)).exp();
                    }
                    if spec.grain > 0.0 {
                        noise = (grain_noise(x, y, seed) - 0.5) * 3.464_101_6 * spec.grain;
                    }
                }
                let keep = 1.0 - alpha;
                let uncovered = 1.0 - sheen;
                pixels[idx] = GlassPixel {
                    coverage,
                    mul: keep * uncovered,
                    add_r: spec.tint[0] * alpha * uncovered + 255.0 * sheen + noise,
                    add_g: spec.tint[1] * alpha * uncovered + 255.0 * sheen + noise,
                    add_b: spec.tint[2] * alpha * uncovered + 255.0 * sheen + noise,
                };
                active.push(idx);
            }
        }
        Self {
            count,
            pixels,
            active,
        }
    }

    fn blend(&self, source: &[u32]) -> Vec<u32> {
        if self.count == 0 || source.len() != self.count {
            return Vec::new();
        }
        let mut out = vec![0u32; self.count];
        for &idx in &self.active {
            let p = &self.pixels[idx];
            let s = source[idx];
            let r = ((((s >> 16) & 0xFF) as f32 * p.mul + p.add_r).clamp(0.0, 255.0)
                * p.coverage)
                .round() as u32;
            let g = ((((s >> 8) & 0xFF) as f32 * p.mul + p.add_g).clamp(0.0, 255.0)
                * p.coverage)
                .round() as u32;
            let b = (((s & 0xFF) as f32 * p.mul + p.add_b).clamp(0.0, 255.0) * p.coverage)
                .round() as u32;
            let a = (p.coverage * 255.0).round() as u32;
            out[idx] = (a << 24) | (r << 16) | (g << 8) | b;
        }
        out
    }
}

/// Turn a blurred, opaque backdrop into the finished glass tile for one
/// material. This follows the mockup pipeline: tint gradient along the
/// diagonal, soft top-left sheen, then a subtle luminance grain.
fn frosted_glass(
    pixels: &[u32],
    width: usize,
    height: usize,
    scale: f32,
    material: RadialMaterial,
) -> Vec<u32> {
    let count = width.saturating_mul(height);
    if count == 0 || pixels.len() != count {
        return Vec::new();
    }
    let spec = glass_spec(material);
    let seed = match material {
        RadialMaterial::Light => 0x2026_1229_u32,
        RadialMaterial::Dark => 0x2026_1230_u32,
    };
    let inv = if scale > 0.0 { 1.0 / scale } else { 1.0 };
    let mask = CardMask::new();
    let corner_coverage = mask.corner_coverage_map(width, height, scale);
    let mut out = vec![0u32; count];
    for y in 0..height {
        let ly = (y as f32 + 0.5) * inv - CARD_Y;
        for x in 0..width {
            let idx = y * width + x;
            let base = pixels[idx];
            let (mut r, mut g, mut b) = (
                ((base >> 16) & 0xFF) as f32,
                ((base >> 8) & 0xFF) as f32,
                (base & 0xFF) as f32,
            );
            let lx = (x as f32 + 0.5) * inv - CARD_X;
            if lx >= 0.0 && lx <= CARD_W && ly >= 0.0 && ly <= CARD_H {
                let u = lx / CARD_W;
                let v = ly / CARD_H;
                let t = ((u * 0.5 + v * 0.866_025_4) / 1.366_025_4).clamp(0.0, 1.0);
                let alpha = if t <= 0.56 {
                    spec.gradient[0] + (spec.gradient[1] - spec.gradient[0]) * (t / 0.56)
                } else {
                    spec.gradient[1]
                        + (spec.gradient[2] - spec.gradient[1]) * ((t - 0.56) / 0.44)
                };
                r = r * (1.0 - alpha) + spec.tint[0] * alpha;
                g = g * (1.0 - alpha) + spec.tint[1] * alpha;
                b = b * (1.0 - alpha) + spec.tint[2] * alpha;
                if spec.sheen > 0.0 {
                    let sx = (lx - 0.17 * CARD_W) / (0.52 * CARD_W);
                    let sy = (ly - 0.12 * CARD_H) / (0.48 * CARD_H);
                    let sheen = spec.sheen * (-(sx * sx + sy * sy)).exp();
                    r = r * (1.0 - sheen) + 255.0 * sheen;
                    g = g * (1.0 - sheen) + 255.0 * sheen;
                    b = b * (1.0 - sheen) + 255.0 * sheen;
                }
                if spec.grain > 0.0 {
                    // Uniform noise in ±√3·σ has standard deviation σ.
                    let noise =
                        (grain_noise(x, y, seed) - 0.5) * 3.464_101_6 * spec.grain;
                    r += noise;
                    g += noise;
                    b += noise;
                }
            }
            let sampled = corner_coverage[idx];
            let coverage = if sampled >= 0.0 {
                sampled
            } else {
                mask.coverage(x, y, scale)
            };
            let alpha = (coverage * 255.0).round() as u32;
            out[idx] = if alpha == 0 {
                0
            } else {
                let r = (r.clamp(0.0, 255.0) * coverage).round() as u32;
                let g = (g.clamp(0.0, 255.0) * coverage).round() as u32;
                let b = (b.clamp(0.0, 255.0) * coverage).round() as u32;
                (alpha << 24) | (r << 16) | (g << 8) | b
            };
        }
    }
    out
}

// ---------------------------------------------------------------------------
// GDI+ painting helpers
// ---------------------------------------------------------------------------

fn argb(a: u32, r: u32, g: u32, b: u32) -> u32 {
    (a << 24) | (r << 16) | (g << 8) | b
}

fn with_alpha(color: u32, alpha: u32) -> u32 {
    (color & 0x00FF_FFFF) | (alpha << 24)
}

fn palette_for(material: RadialMaterial) -> Palette {
    match material {
        // A · light frosted glass: dark ink on a milky ice tint, white edges.
        RadialMaterial::Light => Palette {
            card_border: argb(0x98, 255, 255, 255),
            tile_label: argb(0xE8, 8, 28, 43),
            label: argb(0xF6, 8, 27, 41),
            wedge_fill: argb(0x36, 255, 255, 255),
            wedge_border: argb(0x8A, 255, 255, 255),
            guide: argb(0x70, 255, 255, 255),
            hub: argb(0xCC, 6, 19, 31),
            hub_border: argb(0x5C, 255, 255, 255),
            hub_text: argb(0xF6, 255, 255, 255),
            active_border: argb(0x88, 255, 255, 255),
            top_highlight: argb(0xB2, 255, 255, 255),
            halo: [(4.0, 0x13), (2.0, 0x22)],
        },
        // B · smoky frosted glass: white ink on a deep blue-black tint.
        RadialMaterial::Dark => Palette {
            card_border: argb(0x48, 255, 255, 255),
            tile_label: argb(0xE2, 246, 249, 253),
            label: argb(0xF2, 255, 255, 255),
            wedge_fill: argb(0x1E, 255, 255, 255),
            wedge_border: argb(0x37, 255, 255, 255),
            guide: argb(0x2A, 255, 255, 255),
            hub: argb(0xB9, 4, 9, 15),
            hub_border: argb(0x34, 255, 255, 255),
            hub_text: argb(0xF6, 255, 255, 255),
            active_border: argb(0x5C, 255, 255, 255),
            top_highlight: argb(0x5A, 255, 255, 255),
            halo: [(4.0, 0x14), (2.0, 0x24)],
        },
    }
}

fn round_rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> *mut GpPath {
    unsafe {
        let mut path: *mut GpPath = null_mut();
        if GdipCreatePath(FillModeWinding, &mut path) != 0 || path.is_null() {
            return null_mut();
        }
        let outline =
            rounded_rect_outline(x, y, w, h, r, CARD_CORNER_SMOOTHING);
        for i in 0..outline.len() {
            let a = outline[i];
            let b = outline[(i + 1) % outline.len()];
            GdipAddPathLine(path, a.0, a.1, b.0, b.1);
        }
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
        } else if align == StringAlignmentFar {
            (cx - max_w, max_w)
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
unsafe fn draw_text_right(
    g: *mut GpGraphics,
    family: *mut GpFontFamily,
    text: &str,
    size: f32,
    bold: bool,
    color: u32,
    right: f32,
    cy: f32,
    max_w: f32,
    min_size: f32,
) {
    draw_text_aligned(g, family, text, size, bold, color, right, cy, max_w, min_size, StringAlignmentFar);
}

/// Text shown at the top-right of a Direct-mode card, opposite the stick
/// label. The function key only cancels the menu while a Direct wheel is
/// actually open.
fn wheel_cancel_hint(hud: &WheelHud, stick: &WheelStickHud) -> Option<String> {
    (stick.open && stick.direct && !hud.function_label.is_empty())
        .then(|| format!("按 {} 取消", hud.function_label))
}

#[allow(clippy::too_many_arguments)]
/// Composite the cached UI layer over the glass tile. Both inputs are
/// premultiplied ARGB; this is source-over and avoids repainting all the GDI+
/// paths and text every time the backdrop refreshes.
unsafe fn compose_layers(surface: &Surface, glass: &[u32], ui: &Surface) -> bool {
    let count = (surface.width as usize).saturating_mul(surface.height as usize);
    if glass.len() != count
        || ui.width != surface.width
        || ui.height != surface.height
        || ui.bits.is_null()
        || surface.bits.is_null()
    {
        return false;
    }
    let dst = std::slice::from_raw_parts_mut(surface.bits as *mut u32, count);
    let top = std::slice::from_raw_parts(ui.bits as *const u32, count);
    for i in 0..count {
        let u = top[i];
        let ua = u >> 24;
        let g = glass[i];
        dst[i] = if ua == 0 {
            g
        } else if ua == 255 {
            u
        } else {
            let inv = 255 - ua;
            let ga = g >> 24;
            let a = (ua + (ga * inv + 127) / 255).min(255);
            let r = ((u >> 16) & 0xFF) + (((g >> 16) & 0xFF) * inv + 127) / 255;
            let gg = ((u >> 8) & 0xFF) + (((g >> 8) & 0xFF) * inv + 127) / 255;
            let b = (u & 0xFF) + ((g & 0xFF) * inv + 127) / 255;
            (a << 24) | (r.min(255) << 16) | (gg.min(255) << 8) | b.min(255)
        };
    }
    true
}

fn render(
    surface: &Surface,
    scale: f32,
    hud: &WheelHud,
    visible: &[usize],
    glass: Option<&[u32]>,
    material: RadialMaterial,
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
        // The material is an explicit setting (not derived from wallpaper
        // brightness), so the light and smoky frosted looks stay stable.
        let pal = palette_for(material);
        GdipGraphicsClear(g, 0);
        GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
        GdipSetTextRenderingHint(g, TextRenderingHintAntiAliasGridFit);
        GdipScaleWorldTransform(g, scale, scale, MatrixOrderPrepend);

        let family = {
            let f = font_family("Microsoft YaHei UI");
            if f.is_null() {
                font_family("Segoe UI")
            } else {
                f
            }
        };
        // Frosted glass, with NO outer shadow: the tile is a composite of the
        // blurred desktop + tint gradient + sheen + fine grain. Its rounded
        // outline is an anti-aliased coverage mask in the bitmap's alpha
        // channel (GDI+ clip paths themselves are pixel-aligned, which left a
        // jagged border).
        let count = (surface.width as usize).saturating_mul(surface.height as usize);
        let mut glass_bmp: *mut GpBitmap = null_mut();
        let mut has_glass = false;
        if let Some(pixels) = glass.filter(|pixels| pixels.len() == count) {
            if !pixels.is_empty()
                && GdipCreateBitmapFromScan0(
                    surface.width,
                    surface.height,
                    surface.width * 4,
                    PIXEL_FORMAT_PARGB,
                    pixels.as_ptr() as *const u8,
                    &mut glass_bmp,
                ) == 0
                && !glass_bmp.is_null()
            {
                GdipDrawImageRectI(
                    g,
                    glass_bmp as *mut GpImage,
                    0,
                    0,
                    HUD_W as i32,
                    HUD_H as i32,
                );
                GdipDisposeImage(glass_bmp as *mut GpImage);
                has_glass = true;
            }
        }
        if !has_glass && !glass_bmp.is_null() {
            GdipDisposeImage(glass_bmp as *mut GpImage);
        }
        if has_glass {
            // Software-glass fallback keeps the anti-aliased custom outline.
            // With DWM acrylic the visible card comes from the rounded
            // underlay, so this UI layer just paints the controls and text.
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
            stroke_line(
                g,
                pal.top_highlight,
                1.0,
                CARD_X + CARD_RADIUS,
                CARD_Y + 1.5,
                CARD_X + CARD_W - CARD_RADIUS,
                CARD_Y + 1.5,
            );
        }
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
                // Soft blue-violet glow around the selected wedge, using the
                // same icon gradient as the wedge itself. GDI+ has no blur
                // filter, so a couple of wider translucent copies approximate
                // a drop shadow.
                for (extra, alpha) in pal.halo {
                    let halo =
                        wedge_path(cx, cy, WHEEL_INNER_R, WHEEL_R + extra, start - 0.6, sweep + 1.2);
                    if !halo.is_null() {
                        let halo_stops = [
                            with_alpha(ACTIVE_STOPS[0], alpha),
                            with_alpha(ACTIVE_STOPS[1], alpha),
                        ];
                        fill_path_gradient(
                            g,
                            halo,
                            RectF {
                                X: cx - WHEEL_R,
                                Y: cy - WHEEL_R,
                                Width: WHEEL_R * 2.0,
                                Height: WHEEL_R * 2.0,
                            },
                            &halo_stops,
                            &[0.0, 1.0],
                        );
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

        if let Some(hint) = wheel_cancel_hint(hud, stick) {
            // Right-aligned on the title row, with the card's 14px inset.
            draw_text_right(
                g,
                family,
                &hint,
                8.5,
                false,
                pal.tile_label,
                CARD_X + CARD_W - 14.0,
                CARD_Y + 18.0,
                108.0,
                6.0,
            );
        }

        if !family.is_null() {
            GdipDeleteFontFamily(family);
        }
        GdipDeleteGraphics(g);
        GdipDisposeImage(bitmap as *mut GpImage);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_wheel_shows_a_function_key_cancel_hint() {
        let mut hud = WheelHud {
            open: true,
            function_label: "Start".to_string(),
            sticks: std::array::from_fn(|_| WheelStickHud {
                open: true,
                direct: true,
                dirs: [false; 8],
                labels: std::array::from_fn(|_| String::new()),
            }),
        };
        assert_eq!(
            wheel_cancel_hint(&hud, &hud.sticks[0]).as_deref(),
            Some("按 Start 取消")
        );

        hud.sticks[0].direct = false;
        assert_eq!(wheel_cancel_hint(&hud, &hud.sticks[0]), None);
        hud.sticks[0].direct = true;
        hud.sticks[0].open = false;
        assert_eq!(wheel_cancel_hint(&hud, &hud.sticks[0]), None);
        hud.sticks[0].open = true;
        hud.function_label.clear();
        assert_eq!(wheel_cancel_hint(&hud, &hud.sticks[0]), None);
    }

    fn luminance(p: u32) -> u32 {
        let r = (p >> 16) & 0xFF;
        let g = (p >> 8) & 0xFF;
        let b = p & 0xFF;
        (r * 299 + g * 587 + b * 114) / 1000
    }

    #[test]
    fn light_and_dark_materials_tint_the_same_backdrop_differently() {
        let (width, height) = (100usize, 100usize);
        let src = vec![0xFF80_8080u32; width * height];
        let light = frosted_glass(&src, width, height, 1.0, RadialMaterial::Light);
        let dark = frosted_glass(&src, width, height, 1.0, RadialMaterial::Dark);
        let center = 50 * width + 50;
        assert!(luminance(light[center]) > 170, "light glass should be milky");
        assert!(luminance(dark[center]) < 120, "dark glass should be smoky");
        assert!(luminance(light[center]) > luminance(dark[center]) + 70);
    }

    #[test]
    fn glass_composite_is_transparent_outside_the_rounded_card() {
        let (width, height) = (100usize, 100usize);
        let src = vec![0xFF40_5060u32; width * height];
        for material in [RadialMaterial::Light, RadialMaterial::Dark] {
            let out = frosted_glass(&src, width, height, 1.0, material);
            assert_eq!(out[10 * width + 10], 0);
            assert_eq!(out[50 * width + 50] >> 24, 0xFF);
        }
    }

    #[test]
    fn reusable_glass_template_matches_the_reference_blend() {
        let (width, height) = (100usize, 100usize);
        let src: Vec<u32> = (0..width * height)
            .map(|i| 0xFF00_0000 | ((i * 37) as u32 & 0x00FF_FFFF))
            .collect();
        for material in [RadialMaterial::Light, RadialMaterial::Dark] {
            let expected = frosted_glass(&src, width, height, 1.0, material);
            let template = GlassTemplate::new(width, height, 1.0, material);
            let actual = template.blend(&src);
            for (i, (&want, &got)) in expected.iter().zip(actual.iter()).enumerate() {
                assert_eq!(want >> 24, got >> 24, "alpha at pixel {i}");
                for shift in [16, 8, 0] {
                    let a = ((want >> shift) & 0xFF) as i32;
                    let b = ((got >> shift) & 0xFF) as i32;
                    assert!(
                        (a - b).abs() <= 2,
                        "pixel {i} channel {shift}: {want:08X} vs {got:08X}"
                    );
                }
            }
        }
    }

    #[test]
    fn rounded_card_edges_have_soft_coverage() {
        // At 1.2x the left edge lands between device pixels, so the boundary
        // pixel must be partially transparent rather than hard-cut.
        let edge = rounded_card_coverage(19, 120, 1.2);
        assert!(edge > 0.0 && edge < 1.0, "edge coverage was {edge}");
        assert_eq!(rounded_card_coverage(245, 245, 1.2), 0.0);
        assert!(rounded_card_coverage(70, 100, 1.2) > 0.999);
    }

    #[test]
    fn zero_blur_radius_leaves_the_backdrop_untouched() {
        let src = vec![0xFF12_3456u32; 9];
        let out = blur_backdrop(src.clone(), 3, 3, 0);
        assert_eq!(out, src);
        for radius in [1usize, 3] {
            let out = blur_backdrop(vec![0xFF12_3456u32; 25], 5, 5, radius);
            assert_eq!(out.len(), 25);
        }
    }

    #[test]
    fn continuous_corner_extends_gently_onto_the_straight_edges() {
        let smooth = corner_metrics(CARD_W, CARD_H, CARD_RADIUS, CARD_CORNER_SMOOTHING).unwrap();
        let circle = corner_metrics(CARD_W, CARD_H, CARD_RADIUS, 0.0).unwrap();
        // At smoothing 0.6 the tangent leaves the straight edge 12 logical
        // pixels earlier than a plain circular corner (32 vs 20).
        assert!((smooth.p - 32.0).abs() < 0.01, "p was {}", smooth.p);
        assert!((circle.p - CARD_RADIUS).abs() < 0.01);
        assert!(smooth.a > 0.0 && smooth.b > 0.0);

        let outline = rounded_rect_outline(CARD_X, CARD_Y, CARD_W, CARD_H, CARD_RADIUS, CARD_CORNER_SMOOTHING);
        assert!(outline.iter().any(|&(x, y)| {
            (x - (CARD_X + smooth.p)).abs() < 0.01 && (y - CARD_Y).abs() < 0.01
        }));
        assert_eq!(
            outline.iter().fold((f32::MAX, f32::MAX), |m, &(x, y)| (m.0.min(x), m.1.min(y))),
            (CARD_X, CARD_Y)
        );
    }

    #[test]
    fn scanline_corner_coverage_matches_point_sampling() {
        let mask = CardMask::new();
        for scale in [0.6, 1.2, 1.5] {
            let (width, height) = (240usize, 260usize);
            let map = mask.corner_coverage_map(width, height, scale);
            for y in 0..height {
                for x in 0..width {
                    let fast = map[y * width + x];
                    if fast >= 0.0 {
                        let expected = mask.coverage(x, y, scale);
                        assert!(
                            (fast - expected).abs() < 0.001,
                            "coverage mismatch at ({x},{y}) scale {scale}: {fast} vs {expected}"
                        );
                    }
                }
            }
        }
    }
}
