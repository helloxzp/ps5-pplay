//! Headless decode of the clips in `testdata/` through `AMediaCodec`: the Android twin of
//! `tests/decode.rs`. Runs on a device or emulator (`cargo ndk-test`, see `apps/android/README.md`).
//! Counters are asserted exactly once the output thread has caught up; timings are only printed.
//! The emulator's decoders are software ones, so `software_decode_samples` is printed, not asserted.
#![cfg(target_os = "android")]

use std::time::{Duration, Instant};

use media::android::McSink;
use media::{Codec, ColorSpace, Error, SinkStats, VideoSink, annexb};

const CLIP_FRAMES: u64 = 60;
const NV12: u32 = u32::from_be_bytes(*b"NV12");
const P010: u32 = u32::from_be_bytes(*b"P010");

const H264_8: &[u8] = include_bytes!("../testdata/h264_8bit.h264");
const HEVC_8: &[u8] = include_bytes!("../testdata/hevc_8bit.h265");
const HEVC_10: &[u8] = include_bytes!("../testdata/hevc_10bit.h265");

/// Submits at the stream's 60 fps pace, then drains the decoder: decoders may hold frames for
/// reordering (the emulator's hold 8), and a burst would only measure how many input buffers the
/// decoder has.
fn submit_all(sink: &mut McSink, aus: &[&[u8]]) {
    for (i, au) in aus.iter().enumerate() {
        sink.submit(au, i as u16, None, Instant::now())
            .unwrap_or_else(|e| panic!("frame {i}: {e}"));
        std::thread::sleep(Duration::from_micros(16_667));
    }
    sink.flush();
}

/// True (after saying so) for a 10-bit clip on Google's software HEVC decoder, which decodes
/// 8-bit only (the emulator has nothing else); phones decode Main10 in hardware.
fn no_10bit(sink: &McSink, bit_depth: u8) -> bool {
    let name = sink.decoder_name().unwrap_or_default();
    let skip = bit_depth > 8 && name.starts_with("c2.android.");
    if skip {
        eprintln!("skipped: {name} has no 10-bit decode");
    }
    skip
}

/// True (after saying so) when the decoder ran out of input buffers: on an emulator under host
/// load the decoder thread starves and the exact counts depend on timing. Accounting is still
/// asserted by the caller; the rest of the test needs an unstarved decoder.
fn starved(name: &str, s: &SinkStats) -> bool {
    let starved = s.dropped_by_decoder > 0;
    if starved {
        eprintln!("{name}: decoder starved ({} frames had no input buffer in time); exact counts skipped", s.dropped_by_decoder);
    }
    starved
}

fn report(name: &str, s: &SinkStats) {
    eprintln!(
        "{name}: {}x{} {} decode avg {} us, submit avg {} us max {} us, software {}, dropped by decoder {} superseded {}",
        s.width,
        s.height,
        s.pixel_format_fourcc().iter().collect::<String>(),
        s.avg_decode_us(),
        s.avg_submit_us(),
        s.max_submit_us,
        s.software_decode_samples,
        s.dropped_by_decoder,
        s.dropped_superseded,
    );
}

fn decodes_cleanly(name: &str, data: &[u8], codec: Codec, bit_depth: u8, fourcc: u32) {
    let aus: Vec<&[u8]> = annexb::access_units(codec.is_hevc(), data).collect();
    assert_eq!(aus.len() as u64, CLIP_FRAMES, "access unit split");

    let mut sink = McSink::headless();
    assert_eq!(sink.submit(aus[0], 0, Some(true), Instant::now()), Err(Error::NotConfigured));
    assert!(!sink.request_idr(), "nothing to request before configure");
    let format = sink.configure(codec, aus[0]).expect("configure");
    assert_eq!((format.width, format.height, format.bit_depth), (320, 180, bit_depth));
    if no_10bit(&sink, bit_depth) {
        return;
    }
    assert!(sink.request_idr(), "a fresh stream needs an IDR");

    submit_all(&mut sink, &aus);
    let s = sink.stats();
    report(name, &s);
    assert_eq!(s.frames_submitted, CLIP_FRAMES);
    assert_eq!(s.decode_errors, 0);
    assert_eq!(s.dropped_superseded, 0, "headless never supersedes");
    // Every frame is accounted for: decoded, or dropped because the decoder had no input buffer
    // free in time and the sink then waited for the next IDR.
    assert_eq!(s.frames_decoded + s.dropped_by_decoder + s.dropped_waiting_idr, CLIP_FRAMES);
    if starved(name, &s) {
        return;
    }
    assert_eq!(s.frames_decoded, CLIP_FRAMES);
    assert_eq!(s.frames_presented, 0, "headless");
    assert_eq!(s.frame_copies, 0);
    assert_eq!(s.sessions_created, 1);
    assert_eq!(s.pixel_format, fourcc, "{:?}", s.pixel_format_fourcc());
    assert!(sink.request_idr(), "a flushed decoder needs an IDR");

    submit_all(&mut sink, &aus);
    let s2 = sink.stats();
    if starved(name, &s2) {
        return;
    }
    assert_eq!((s2.frames_decoded, s2.decode_errors), (2 * CLIP_FRAMES, 0));
    assert_eq!(s2.sessions_created, 2, "flush closes the codec; the IDR opens a new one");
}

#[test]
fn h264_8bit_decodes() {
    decodes_cleanly("h264_8bit", H264_8, Codec::H264, 8, NV12);
}

#[test]
fn hevc_8bit_decodes() {
    decodes_cleanly("hevc_8bit", HEVC_8, Codec::H265, 8, NV12);
}

#[test]
fn hevc_10bit_decodes() {
    decodes_cleanly("hevc_10bit", HEVC_10, Codec::H265, 10, P010);
}

#[test]
fn hevc_hdr_configures_as_pq() {
    let aus: Vec<&[u8]> = annexb::access_units(true, HEVC_10).collect();
    let mut sink = McSink::headless();
    let format = sink.configure(Codec::H265Hdr, aus[0]).expect("configure");
    assert_eq!((format.color, format.bit_depth), (ColorSpace::HdrPq2020, 10));
    if no_10bit(&sink, 10) {
        return;
    }
    submit_all(&mut sink, &aus);
    let s = sink.stats();
    assert_eq!(s.decode_errors, 0);
    if !starved("hevc_hdr", &s) {
        assert_eq!(s.frames_decoded, CLIP_FRAMES);
    }
}

#[test]
fn waits_for_an_idr() {
    let aus: Vec<&[u8]> = annexb::access_units(true, HEVC_8).collect();
    let mut sink = McSink::headless();
    sink.configure(Codec::H265, aus[0]).expect("configure");
    // Frames 1..5 are not IDRs: dropped and counted until the IDR at 0 comes round again.
    submit_all(&mut sink, &aus[1..5]);
    let s = sink.stats();
    assert_eq!((s.frames_submitted, s.dropped_waiting_idr, s.frames_decoded), (4, 4, 0));
    assert!(sink.request_idr());
    sink.submit(aus[0], 0, None, Instant::now()).expect("IDR");
    assert!(!sink.request_idr(), "an IDR that went in clears the request");
    sink.flush();
    assert_eq!(sink.stats().frames_decoded, 1);
}
