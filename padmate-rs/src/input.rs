//! XInput polling via a dynamically loaded xinput DLL, so the app runs on
//! every Windows install without a link-time XInput import library.

use crate::engine::RawController;
use windows_sys::Win32::Foundation::HMODULE;
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct XInputGamepad {
    buttons: u16,
    left_trigger: u8,
    right_trigger: u8,
    thumb_lx: i16,
    thumb_ly: i16,
    thumb_rx: i16,
    thumb_ry: i16,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct XInputState {
    packet_number: u32,
    gamepad: XInputGamepad,
}

type XInputGetStateFn = unsafe extern "system" fn(u32, *mut XInputState) -> u32;

pub struct XInput {
    get_state: Option<XInputGetStateFn>,
    _module: Option<HMODULE>,
    current: Option<u32>,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

impl XInput {
    pub fn load() -> Self {
        let mut get_state = None;
        let mut module = None;
        for dll in ["xinput1_4.dll", "xinput1_3.dll", "xinput9_1_0.dll"] {
            let w = wide(dll);
            let h = unsafe { LoadLibraryW(w.as_ptr()) };
            if h.is_null() {
                continue;
            }
            let name = std::ffi::CString::new("XInputGetState").unwrap();
            let p = unsafe { GetProcAddress(h, name.as_ptr() as *const u8) };
            if let Some(f) = p {
                let f: XInputGetStateFn = unsafe { std::mem::transmute(f) };
                get_state = Some(f);
                module = Some(h as HMODULE);
                break;
            }
        }
        Self {
            get_state,
            _module: module,
            current: None,
        }
    }

    pub fn available(&self) -> bool {
        self.get_state.is_some()
    }

    /// Poll one controller (the previously used slot first, then scan all).
    pub fn poll(&mut self) -> Option<RawController> {
        let f = self.get_state?;
        let mut order: Vec<u32> = Vec::with_capacity(4);
        if let Some(c) = self.current {
            order.push(c);
        }
        for i in 0..4 {
            if Some(i) != self.current {
                order.push(i);
            }
        }
        let mut connected = None;
        let mut state: XInputState = Default::default();
        for slot in order {
            let r = unsafe { f(slot, &mut state) };
            if r == 0 {
                connected = Some(slot);
                break;
            }
        }
        let slot = connected?;
        self.current = Some(slot);
        Some(controller_from_state(&state))
    }
}

fn controller_from_state(s: &XInputState) -> RawController {
    let g = &s.gamepad;
    let lx = g.thumb_lx as f32 / 32767.0;
    // XInput's thumb sticks use +y = up, which matches the engine's raw
    // controller convention. Do not negate here; SDL-facing consumers flip
    // the axis when they build SDL's +y = down events.
    let ly = g.thumb_ly as f32 / 32767.0;
    let rx = g.thumb_rx as f32 / 32767.0;
    let ry = g.thumb_ry as f32 / 32767.0;
    RawController {
        buttons: g.buttons,
        lt: g.left_trigger as f32 / 255.0,
        rt: g.right_trigger as f32 / 255.0,
        ls: [lx.clamp(-1.0, 1.0), ly.clamp(-1.0, 1.0)],
        rs: [rx.clamp(-1.0, 1.0), ry.clamp(-1.0, 1.0)],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xinput_stick_y_keeps_up_positive() {
        let mut state = XInputState::default();
        state.gamepad.thumb_ly = 32767;
        state.gamepad.thumb_ry = -32768;
        let raw = controller_from_state(&state);
        assert!(raw.ls[1] > 0.99, "up on the left stick must be +y");
        assert!(raw.rs[1] <= -1.0, "down on the right stick must be -y");
    }
}
