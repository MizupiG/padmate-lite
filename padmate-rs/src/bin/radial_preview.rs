use padmate_lite::engine::{WheelHud, WheelStickHud};
use padmate_lite::radial::RadialHud;
use std::time::{Duration, Instant};
use windows_sys::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};

fn stick(eight: bool) -> WheelStickHud {
    if eight {
        WheelStickHud {
            open: true,
            direct: true,
            dirs: [true, false, false, false, false, false, false, false],
            labels: [
                "LCtrl+Z".into(),
                "Space".into(),
                "Tab".into(),
                "F13".into(),
                "Q".into(),
                String::new(),
                "Shift+F1".into(),
                "Num5".into(),
            ],
        }
    } else {
        WheelStickHud {
            open: true,
            direct: true,
            dirs: [true, false, false, false, false, false, false, false],
            labels: [
                "LCtrl+Z".into(),
                "Space".into(),
                "Tab".into(),
                "F13".into(),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
            ],
        }
    }
}

fn main() {
    // The real app runs per-monitor DPI aware. Without the same context, a
    // 96-DPI preview window gets bitmap-scaled by DWM, which makes font edges
    // and compositor effects look different from the installed overlay.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let mode = std::env::args().nth(1).unwrap_or_else(|| "left".into());
    let mut hud = WheelHud {
        open: true,
        function_label: "Start".into(),
        sticks: [WheelStickHud::default(), WheelStickHud::default()],
    };
    match mode.as_str() {
        "right" => hud.sticks[1] = stick(false),
        "eight" => hud.sticks[0] = stick(true),
        "both" => {
            hud.sticks[0] = stick(false);
            hud.sticks[1] = stick(false);
        }
        "names" => {
            let mut s = stick(false);
            s.labels = [
                "撤销".into(),
                "播放".into(),
                "音量+".into(),
                "全屏".into(),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
            ];
            hud.sticks[0] = s;
        }
        "idle" => {
            let mut s = stick(false);
            s.dirs = [false; 8];
            hud.sticks[0] = s;
        }
        _ => hud.sticks[0] = stick(false),
    }
    let mut view = RadialHud::new().expect("radial HUD");
    let seconds = std::env::var("PADMATE_RADIAL_PREVIEW_SECS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(20);
    let end = Instant::now() + Duration::from_secs(seconds);
    let cycle = std::env::var_os("PADMATE_RADIAL_PREVIEW_CYCLE").is_some();
    let mut shown = true;
    let mut last_toggle = Instant::now();
    while Instant::now() < end {
        if cycle && last_toggle.elapsed() >= Duration::from_millis(1800) {
            shown = !shown;
            hud.open = shown;
            last_toggle = Instant::now();
        }
        view.update(&hud);
        std::thread::sleep(Duration::from_millis(120));
    }
}
