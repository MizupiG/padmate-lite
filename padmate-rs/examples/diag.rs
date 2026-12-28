use padmate_lite::engine::{Engine, RawController, RuntimeProfile, XI_A, XI_START, XI_DPAD_UP};
use padmate_lite::output::RawSink;
use serde_json::Value;
#[derive(Default)]
struct Log(Vec<String>);
impl RawSink for Log {
    fn key(&mut self, vk: u16, down: bool) { self.0.push(format!("key {vk} {}", if down {"down"} else {"up"})); }
    fn wheel(&mut self, horizontal: bool, delta: i32) { self.0.push(format!("wheel h={horizontal} {delta}")); }
    fn mouse_button(&mut self, button: u8, down: bool) { self.0.push(format!("mouse {button} {down}")); }
}
fn main() {
    let path = std::env::var("APPDATA").unwrap() + "\\padmate\\profiles\\csp\\profile.json";
    let raw = std::fs::read_to_string(&path).unwrap();
    let v: Value = serde_json::from_str(&raw).unwrap();
    let rp = RuntimeProfile::from_value(&v, "start");
    println!("warnings: {:?}; function_idx={:?}; analog0={:?} analog1={:?}", rp.warnings, rp.function_idx, rp.analog[0], rp.analog[1]);
    let mut eng = Engine::new(rp);
    let mut sink = Log::default();
    let empty = RawController::default();
    eng.tick(&mut sink, &empty, 0, true);
    println!("-- press A --");
    let a = RawController { buttons: XI_A, ..Default::default() };
    eng.tick(&mut sink, &a, 10, true);
    eng.tick(&mut sink, &empty, 40, true);
    println!("events after A: {:?} output_empty={}", sink.0, eng.output.is_empty());
    sink.0.clear();
    println!("-- press dpad up --");
    let dp = RawController { buttons: XI_DPAD_UP, ..Default::default() };
    eng.tick(&mut sink, &dp, 100, true);
    eng.tick(&mut sink, &empty, 130, true);
    println!("events after dpad up: {:?}", sink.0);
    sink.0.clear();
    println!("-- hold Start and push right stick up --");
    let start = RawController { buttons: XI_START, ..Default::default() };
    eng.tick(&mut sink, &start, 200, true);
    let s = RawController { buttons: XI_START, rs: [0.0, 0.95], ..Default::default() };
    eng.tick(&mut sink, &s, 250, true);
    eng.tick(&mut sink, &s, 300, true);
    eng.tick(&mut sink, &start, 350, true);
    eng.tick(&mut sink, &empty, 400, true);
    println!("events after Start+rs up: {:?}", sink.0);
    sink.0.clear();
    println!("-- hold Start, push left stick right 0.95 (knob ls) --");
    let ls = RawController { buttons: XI_START, ls: [0.95, 0.0], ..Default::default() };
    eng.tick(&mut sink, &start, 500, true);
    for i in 0..20 { eng.tick(&mut sink, &ls, 510 + i * 5, true); }
    eng.tick(&mut sink, &empty, 700, true);
    println!("events after Start+ls right: {:?}", sink.0);
}
