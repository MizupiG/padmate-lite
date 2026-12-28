//! Output side: a small RawSink abstraction over SendInput plus reference
//! counted held keys so overlapping chords never leave a key down.

use crate::keys::{is_modifier, Chord, ChordKey};
use std::collections::HashMap;

pub trait RawSink {
    fn key(&mut self, vk: u16, down: bool);
    fn wheel(&mut self, horizontal: bool, delta: i32);
    fn mouse_button(&mut self, button: u8, down: bool);
}

pub struct WinSink;

impl RawSink for WinSink {
    fn key(&mut self, vk: u16, down: bool) {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
        let mut input: INPUT = unsafe { std::mem::zeroed() };
        input.r#type = INPUT_KEYBOARD;
        input.Anonymous.ki = KEYBDINPUT {
            wVk: vk,
            wScan: 0,
            dwFlags: if down { 0 } else { KEYEVENTF_KEYUP },
            time: 0,
            dwExtraInfo: 0,
        };
        unsafe {
            SendInput(1, &input, std::mem::size_of::<INPUT>() as i32);
        }
    }

    fn wheel(&mut self, horizontal: bool, delta: i32) {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
        let mut input: INPUT = unsafe { std::mem::zeroed() };
        input.r#type = INPUT_MOUSE;
        input.Anonymous.mi = MOUSEINPUT {
            dx: 0,
            dy: 0,
            mouseData: delta as u32,
            dwFlags: if horizontal {
                MOUSEEVENTF_HWHEEL
            } else {
                MOUSEEVENTF_WHEEL
            },
            time: 0,
            dwExtraInfo: 0,
        };
        unsafe {
            SendInput(1, &input, std::mem::size_of::<INPUT>() as i32);
        }
    }

    fn mouse_button(&mut self, button: u8, down: bool) {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
        let mut input: INPUT = unsafe { std::mem::zeroed() };
        input.r#type = INPUT_MOUSE;
        let flags: u32;
        let mut data = 0u32;
        match button {
            0 => {
                flags = if down {
                    MOUSEEVENTF_LEFTDOWN
                } else {
                    MOUSEEVENTF_LEFTUP
                }
            }
            1 => {
                flags = if down {
                    MOUSEEVENTF_RIGHTDOWN
                } else {
                    MOUSEEVENTF_RIGHTUP
                }
            }
            2 => {
                flags = if down {
                    MOUSEEVENTF_MIDDLEDOWN
                } else {
                    MOUSEEVENTF_MIDDLEUP
                }
            }
            _ => {
                flags = if down {
                    MOUSEEVENTF_XDOWN
                } else {
                    MOUSEEVENTF_XUP
                };
                // XBUTTON1 = 1, XBUTTON2 = 2 in MOUSEINPUT.mouseData.
                data = if button == 3 { 1 } else { 2 };
            }
        }
        input.Anonymous.mi = MOUSEINPUT {
            dx: 0,
            dy: 0,
            mouseData: data,
            dwFlags: flags,
            time: 0,
            dwExtraInfo: 0,
        };
        unsafe {
            SendInput(1, &input, std::mem::size_of::<INPUT>() as i32);
        }
    }
}

/// Holds the key/mouse-button state produced by the engine.
#[derive(Default)]
pub struct Output {
    held: HashMap<u16, u32>,
    held_mouse: HashMap<u8, u32>,
}

impl Output {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn press_chord<S: RawSink + ?Sized>(&mut self, sink: &mut S, chord: &Chord) {
        for key in &chord.keys {
            match key {
                ChordKey::Vk(vk) => {
                    let count = self.held.entry(*vk).or_insert(0);
                    if *count == 0 {
                        sink.key(*vk, true);
                    }
                    *count += 1;
                }
                ChordKey::Wheel { delta, horizontal } => {
                    sink.wheel(*horizontal, *delta);
                }
                ChordKey::Mouse(button) => {
                    let count = self.held_mouse.entry(*button).or_insert(0);
                    if *count == 0 {
                        sink.mouse_button(*button, true);
                    }
                    *count += 1;
                }
            }
        }
    }

    pub fn release_chord<S: RawSink + ?Sized>(&mut self, sink: &mut S, chord: &Chord) {
        for key in chord.keys.iter().rev() {
            match key {
                ChordKey::Vk(vk) => {
                    if let Some(count) = self.held.get_mut(vk) {
                        if *count > 0 {
                            *count -= 1;
                            if *count == 0 {
                                sink.key(*vk, false);
                                self.held.remove(vk);
                            }
                        }
                    }
                }
                ChordKey::Wheel { .. } => {}
                ChordKey::Mouse(button) => {
                    if let Some(count) = self.held_mouse.get_mut(button) {
                        if *count > 0 {
                            *count -= 1;
                            if *count == 0 {
                                sink.mouse_button(*button, false);
                                self.held_mouse.remove(button);
                            }
                        }
                    }
                }
            }
        }
    }

    pub fn tap_chord<S: RawSink + ?Sized>(&mut self, sink: &mut S, chord: &Chord) {
        self.press_chord(sink, chord);
        self.release_chord(sink, chord);
    }

    pub fn release_all<S: RawSink + ?Sized>(&mut self, sink: &mut S) {
        let mut keys: Vec<u16> = self.held.keys().copied().collect();
        keys.sort_by_key(|vk| if is_modifier(*vk) { 1 } else { 0 });
        for vk in keys {
            sink.key(vk, false);
        }
        self.held.clear();
        let buttons: Vec<u8> = self.held_mouse.keys().copied().collect();
        for button in buttons {
            sink.mouse_button(button, false);
        }
        self.held_mouse.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.held.is_empty() && self.held_mouse.is_empty()
    }
}
