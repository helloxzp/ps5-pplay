//! Gyroscope Calibration (`GyroCalibrationView`, `GyroCalibration` in ControllerOptions.swift): a
//! small window of its own with the pad's name, what to do, and one button. Calibrating samples
//! the pad's rotation for two seconds while it lies still and keeps the average as the drift
//! that Gyroscope Feedback › Corrected takes off.

use std::cell::RefCell;
use std::time::{Duration, Instant};

use egui::{Color32, pos2};
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_game_controller::{GCController, GCMotion};
use rp_media::apple::window::run_on_main;

use super::host::HostWindow;
use super::ui::{self, CALLOUT, SECONDARY, TITLE3};
use crate::tr::tr;

const SECONDS: f64 = 2.0;
const GYRO_BIAS: &str = "controls.gyro.bias";

struct Calibration {
    window: HostWindow,
    running: bool,
    result: Option<String>,
    /// The rotation summed while sampling, and how many readings.
    sum: [f64; 3],
    count: u32,
}

thread_local! {
    static CALIBRATION: RefCell<Option<Calibration>> = const { RefCell::new(None) };
}

/// The first pad with a gyroscope's motion.
fn motion() -> Option<(Retained<GCController>, Retained<GCMotion>)> {
    // SAFETY: GameController on the main thread.
    unsafe {
        GCController::controllers().iter().find_map(|c| {
            let m = c.motion()?;
            m.hasRotationRate().then_some((c.clone(), m))
        })
    }
}

/// Opens Gyroscope Calibration, or brings it to the front.
pub(super) fn open(mtm: MainThreadMarker) {
    if CALIBRATION.with_borrow(|c| c.as_ref().map(|c| c.window.show()).is_some()) {
        return;
    }
    let draw = Box::new(|ui: &mut egui::Ui| {
        CALIBRATION.with(|c| {
            if let Ok(mut c) = c.try_borrow_mut()
                && let Some(c) = c.as_mut()
            {
                draw(ui, c);
            }
        });
    });
    let Some(window) = HostWindow::open(mtm, &tr("Gyroscope Calibration"), (420.0, 260.0), (420.0, 260.0), false, false, draw) else {
        return;
    };
    window.window.setContentMaxSize(objc2_core_foundation::CGSize::new(420.0, 260.0));
    window.show();
    CALIBRATION.set(Some(Calibration { window, running: false, result: None, sum: [0.0; 3], count: 0 }));
}

fn draw(ui: &mut egui::Ui, c: &mut Calibration) {
    let rect = ui.max_rect();
    let painter = ui.painter().clone();
    painter.rect_filled(rect, 0.0, Color32::from_rgb(30, 30, 30));
    let x = rect.center().x;
    // SAFETY: GameController on the main thread.
    let name = motion()
        .and_then(|(c, _)| unsafe { objc2_game_controller::GCDevice::vendorName(&*c) })
        .map_or_else(|| tr("No controller with a gyroscope"), |n| n.to_string());
    let title = ui::galley(ui, &name, TITLE3, 400.0, Color32::WHITE, rect.width() - 48.0);
    ui::centred(&painter, &title, x, rect.top() + 28.0 + 24.0);
    let words = c.result.clone().unwrap_or_else(|| {
        tr("Connect the DualSense controller and lay it still on a flat surface, then click Calibrate to calibrate the controller's gyroscope.")
    });
    let words = ui::galley(ui, &words, CALLOUT, 400.0, SECONDARY, 340.0);
    let below = rect.top() + 28.0 + 24.0 + title.size().y + 14.0;
    ui::centred(&painter, &words, x, below);
    let calibrate = tr("Calibrate");
    let size = ui::button_size(ui, &[&calibrate]);
    let button = egui::Rect::from_min_size(pos2(x - size.x / 2.0, rect.bottom() - 24.0 - size.y), size);
    if c.running {
        // The wait in the middle, the button where it stays.
        let middle = (below + words.size().y + button.top()) / 2.0;
        crate::overlay::switching::spinner(&painter, pos2(x, middle), ui.input(|i| i.time), 0.5);
        ui.ctx().request_repaint();
    }
    let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
    if (ui::capsule(ui, button, &calibrate, true, if c.running { 0.5 } else { 1.0 }, !c.running) || enter) && !c.running {
        start(c);
    }
}

/// `GyroCalibration.run`: the sensors on, a moment to settle, then readings every 10 ms.
fn start(c: &mut Calibration) {
    let Some((_, sensors)) = motion() else {
        c.result = Some(tr("No controller with a gyroscope is connected."));
        return;
    };
    // SAFETY: GameController on the main thread.
    let was_active = unsafe { sensors.sensorsActive() };
    // SAFETY: as above.
    unsafe { sensors.setSensorsActive(true) };
    c.running = true;
    c.result = Some(tr("Calibrating… Keep the controller still."));
    (c.sum, c.count) = ([0.0; 3], 0);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        let end = Instant::now() + Duration::from_secs_f64(SECONDS);
        while Instant::now() < end {
            run_on_main(|| {
                let Some((_, m)) = motion() else { return };
                // SAFETY: GameController on the main thread.
                let r = unsafe { m.rotationRate() };
                CALIBRATION.with_borrow_mut(|c| {
                    if let Some(c) = c {
                        c.sum = [c.sum[0] + r.x, c.sum[1] + r.y, c.sum[2] + r.z];
                        c.count += 1;
                    }
                });
            });
            std::thread::sleep(Duration::from_millis(10));
        }
        run_on_main(move || finish(was_active));
    });
}

fn finish(was_active: bool) {
    if let Some((_, m)) = motion() {
        // SAFETY: GameController on the main thread.
        unsafe { m.setSensorsActive(was_active) };
    }
    CALIBRATION.with_borrow_mut(|c| {
        let Some(c) = c else { return };
        c.running = false;
        if c.count == 0 {
            c.result = Some(tr("The gyroscope didn't answer. Try again."));
        } else {
            let n = f64::from(c.count);
            super::settings::set_floats(GYRO_BIAS, &c.sum.map(|s| (s / n) as f32));
            super::settings::set_string(super::pad::GYRO, "corrected");
            super::pad::reload_options();
            c.result = Some(tr("Gyroscope calibrated. Corrected motion is on."));
        }
        c.window.redraw();
    });
}
