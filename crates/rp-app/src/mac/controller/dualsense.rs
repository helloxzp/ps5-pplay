//! A DualSense's charge. Over Bluetooth the pad sends a short report without it until the
//! calibration report is read, and GameController doesn't read it: it reported the battery as
//! unknown, level 0 (2026-12-13), and the pad is classic Bluetooth, out of CoreBluetooth's
//! reach. Here the calibration report is read as SDL and Linux's hid-playstation do, which turns
//! the full report on (GameController then reads the charge too), and the charge is taken from
//! the full reports. The device is opened without seizing it, so GameController keeps it.

use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::Mutex;

use objc2_core_foundation::{CFDictionary, CFIndex, CFNumber, CFRunLoop, CFString, kCFRunLoopDefaultMode};
use objc2_io_kit::{IOHIDDevice, IOHIDManager, IOHIDReportType, IOReturn, kIOHIDOptionsTypeNone};

/// Charge 0...1 and whether it is charging, from the last report of any DualSense.
static LAST: Mutex<Option<(f32, bool)>> = Mutex::new(None);

/// The charge the last report carried, if a DualSense has sent one.
pub fn battery() -> Option<(f32, bool)> {
    *LAST.lock().unwrap_or_else(|e| e.into_inner())
}

/// Reads every DualSense's input reports from now on, on a thread of its own (they come at up
/// to 1 kHz over USB; not on the main thread).
pub fn watch() {
    std::thread::Builder::new()
        .name("rp-app-dualsense".into())
        .spawn(|| {
            let manager = IOHIDManager::new(None, 0);
            // Sony's DualSense and DualSense Edge.
            let matching: Vec<_> = [0x0CE6, 0x0DF2]
                .iter()
                .map(|&product| {
                    let keys = [CFString::from_static_str("VendorID"), CFString::from_static_str("ProductID")];
                    let values = [CFNumber::new_i32(0x054C), CFNumber::new_i32(product)];
                    CFDictionary::<CFString, CFNumber>::from_slices(&[&*keys[0], &*keys[1]], &[&*values[0], &*values[1]])
                })
                .collect();
            let refs: Vec<&CFDictionary> = matching.iter().map(|d| d.as_opaque()).collect();
            let array = objc2_core_foundation::CFArray::from_objects(&refs);
            // SAFETY: an array of matching dictionaries; the callback has the signature IOKit
            // expects and uses no context; the run loop is this thread's, run below for good.
            unsafe {
                manager.set_device_matching_multiple(Some(array.as_opaque()));
                manager.register_input_report_callback(Some(report), std::ptr::null_mut());
                manager.register_device_matching_callback(Some(matched), std::ptr::null_mut());
                let Some(mode) = kCFRunLoopDefaultMode else { return };
                let Some(run_loop) = CFRunLoop::current() else { return };
                manager.schedule_with_run_loop(&run_loop, mode);
                if manager.open(kIOHIDOptionsTypeNone) != 0 {
                    eprintln!("rp-app: could not open the DualSense's reports");
                }
                CFRunLoop::run();
            }
        })
        .ok();
}

/// A DualSense came (or was there at open). Over Bluetooth it sends a short report, without the
/// charge, until the calibration feature report (0x05) is read: that turns the full one (0x31)
/// on, as SDL and hid-playstation do. Over USB the full report comes from the start.
unsafe extern "C-unwind" fn matched(_context: *mut c_void, _result: IOReturn, _sender: *mut c_void, device: NonNull<IOHIDDevice>) {
    let mut buffer = [0u8; 64];
    buffer[0] = 0x05;
    let mut length = buffer.len() as CFIndex;
    // SAFETY: IOKit's live device; the buffer and its length outlive the call.
    let got = unsafe {
        device.as_ref().report(
            IOHIDReportType::Feature,
            0x05,
            NonNull::new_unchecked(buffer.as_mut_ptr()),
            NonNull::from(&mut length),
        )
    };
    if got != 0 {
        eprintln!("rp-app: could not turn the DualSense's full report on: {got:#x}");
    }
}

unsafe extern "C-unwind" fn report(
    _context: *mut c_void,
    _result: IOReturn,
    _sender: *mut c_void,
    _kind: IOHIDReportType,
    _id: u32,
    bytes: NonNull<u8>,
    length: CFIndex,
) {
    // SAFETY: IOKit hands the report's bytes and their length.
    let bytes = unsafe { std::slice::from_raw_parts(bytes.as_ptr(), length.max(0) as usize) };
    if let Some(charge) = charge(bytes) {
        *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some(charge);
    }
}

/// The charge in an input report, its id first: USB's 0x01 (the state from byte 1) or
/// Bluetooth's 0x31 (from byte 2). The state's byte 52 holds the level in tenths below and the
/// charging state above (hid-playstation: 0 discharging, 1 charging, 2 full).
fn charge(report: &[u8]) -> Option<(f32, bool)> {
    let status = match (report.first()?, report.len()) {
        (0x01, 64) => report[53],
        (0x31, n) if n >= 78 => report[54],
        _ => return None,
    };
    let tenths = f32::from(status & 0x0F);
    let level = ((tenths * 10.0 + 5.0) / 100.0).min(1.0);
    match status >> 4 {
        0 => Some((level, false)),
        1 => Some((level, true)),
        2 => Some((1.0, false)),
        _ => None, // an error state: no charge to show
    }
}

#[cfg(test)]
mod tests {
    use super::charge;

    #[test]
    fn the_charge_is_read_from_usb_and_bluetooth_reports() {
        let mut usb = [0u8; 64];
        usb[0] = 0x01;
        usb[53] = 0x05; // half, discharging
        assert_eq!(charge(&usb), Some((0.55, false)));
        let mut bluetooth = [0u8; 78];
        bluetooth[0] = 0x31;
        bluetooth[54] = 0x18; // 80 %, charging
        assert_eq!(charge(&bluetooth), Some((0.85, true)));
        bluetooth[54] = 0x2A; // full
        assert_eq!(charge(&bluetooth), Some((1.0, false)));
        // The short report a pad sends before GameController turns the full one on.
        assert_eq!(charge(&[0x01; 10]), None);
    }
}
