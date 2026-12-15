//! Headless decode of the clips in `testdata/` through the Media Foundation decoder MFT on a
//! real D3D11 device: the Windows twin of `tests/decode.rs`. Counters are asserted exactly;
//! timings are only printed.
//!
//! `held_frames_*` is the check the design hinges on (`docs/windows-video-backend.md`, "Biggest
//! risk"): in low-latency mode the frame for access unit n must come out before n + 1 goes in.
#![cfg(target_os = "windows")]

use std::path::PathBuf;
use std::time::Instant;

use media::windows::{MfSink, decoder_caps};
use media::{Codec, ColorSpace, Error, SinkStats, VideoSink, annexb};

const CLIP_FRAMES: u64 = 60;
const GOP: usize = 30;
const NV12: u32 = u32::from_be_bytes(*b"NV12");
const P010: u32 = u32::from_be_bytes(*b"P010");

fn clip(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("testdata")
        .join(name);
    std::fs::read(&path)
        .unwrap_or_else(|e| panic!("{}: {e} (run testdata/make_clips.sh)", path.display()))
}

/// True (after saying so) when this machine has no decoder MFT or no D3D11 video device.
fn skip_without_hardware(codec: Codec) -> bool {
    let caps = decoder_caps();
    let have = if codec.is_hevc() {
        caps.hevc
    } else {
        caps.h264
    };
    if !have {
        eprintln!("SKIP: no {codec:?} decoder MFT ({:?})", caps.hint());
        return true;
    }
    if let Err(e) = MfSink::headless() {
        eprintln!("SKIP: no D3D11 video device: {e}");
        return true;
    }
    false
}

fn submit_all(sink: &mut MfSink, aus: &[&[u8]]) {
    for (i, au) in aus.iter().enumerate() {
        sink.submit(au, i as u16, None, Instant::now())
            .unwrap_or_else(|e| panic!("frame {i}: {e}"));
    }
    sink.flush();
}

fn report(name: &str, s: &SinkStats) {
    eprintln!(
        "{name}: {} frames {}x{} {}  decode avg {} us (last {})  submit avg {} us max {} us  \
         buffers {}  software {}",
        s.frames_decoded,
        s.width,
        s.height,
        s.pixel_format_fourcc().iter().collect::<String>(),
        s.avg_decode_us(),
        s.last_decode_us,
        s.avg_submit_us(),
        s.max_submit_us,
        s.input_buffers,
        s.software_decode_samples,
    );
}

fn decodes_cleanly(name: &str, codec: Codec, bit_depth: u8, fourcc: u32) {
    if skip_without_hardware(codec) {
        return;
    }
    let data = clip(name);
    let aus: Vec<&[u8]> = annexb::access_units(codec.is_hevc(), &data).collect();
    assert_eq!(aus.len() as u64, CLIP_FRAMES, "access unit split");

    let mut sink = MfSink::headless().expect("sink");
    assert_eq!(
        sink.submit(aus[0], 0, Some(true), Instant::now()),
        Err(Error::NotConfigured)
    );
    assert!(!sink.request_idr(), "nothing to request before configure");
    let format = sink.configure(codec, aus[0]).expect("configure");
    assert_eq!(
        (format.width, format.height, format.bit_depth),
        (320, 180, bit_depth)
    );
    assert_eq!(sink.format(), Some(format));
    assert!(sink.request_idr(), "a fresh stream needs an IDR");

    submit_all(&mut sink, &aus);
    let s = sink.stats();
    report(name, &s);
    assert_eq!(s.frames_submitted, CLIP_FRAMES);
    assert_eq!(s.frames_decoded, CLIP_FRAMES);
    assert_eq!((s.decode_errors, s.frames_dropped), (0, 0));
    assert_eq!(s.frames_presented, 0, "headless");
    assert_eq!((s.frame_copies, s.gpu_copies), (0, 0));
    assert_eq!(
        s.software_decode_samples, 0,
        "decoder fell back to software"
    );
    assert_eq!(s.sessions_created, 1);
    assert_eq!((s.width, s.height), (320, 180));
    assert_eq!(s.pixel_format, fourcc, "{:?}", s.pixel_format_fourcc());
    assert!(!sink.request_idr());

    submit_all(&mut sink, &aus);
    let s2 = sink.stats();
    assert_eq!((s2.frames_decoded, s2.decode_errors), (2 * CLIP_FRAMES, 0));
    assert_eq!(s2.sessions_created, 1);
    assert_eq!(
        s2.input_buffers, s.input_buffers,
        "steady state must not allocate input buffers (MFT without DOES_NOT_ADDREF?)"
    );
}

#[test]
fn h264_8bit_decodes_to_nv12() {
    decodes_cleanly("h264_8bit.h264", Codec::H264, 8, NV12);
}

#[test]
fn hevc_8bit_decodes_to_nv12() {
    decodes_cleanly("hevc_8bit.h265", Codec::H265, 8, NV12);
}

#[test]
fn hevc_10bit_decodes_to_p010() {
    decodes_cleanly("hevc_10bit.h265", Codec::H265, 10, P010);
}

#[test]
fn hevc_hdr_codec_accepts_10bit() {
    if skip_without_hardware(Codec::H265Hdr) {
        return;
    }
    let data = clip("hevc_10bit.h265");
    let aus: Vec<&[u8]> = annexb::access_units(true, &data).collect();
    let mut sink = MfSink::headless().expect("sink");
    let format = sink.configure(Codec::H265Hdr, aus[0]).expect("configure");
    assert_eq!(
        (format.color, format.bit_depth),
        (ColorSpace::HdrPq2020, 10)
    );
    submit_all(&mut sink, &aus);
    let s = sink.stats();
    assert_eq!((s.frames_decoded, s.decode_errors), (CLIP_FRAMES, 0));
    assert_eq!(s.pixel_format, P010);
}

/// The output for each access unit is out before the next one is submitted.
fn held_frames(name: &str, codec: Codec) {
    if skip_without_hardware(codec) {
        return;
    }
    let data = clip(name);
    let aus: Vec<&[u8]> = annexb::access_units(codec.is_hevc(), &data).collect();
    let mut sink = MfSink::headless().expect("sink");
    sink.configure(codec, aus[0]).expect("configure");
    let mut ms = Vec::new();
    for (i, au) in aus.iter().enumerate() {
        sink.submit(au, i as u16, None, Instant::now())
            .unwrap_or_else(|e| panic!("frame {i}: {e}"));
        let s = sink.stats();
        assert_eq!(
            s.frames_decoded,
            i as u64 + 1,
            "{name}: the decoder held frame {i} (low-latency mode not honoured)"
        );
        ms.push(s.last_decode_us as f64 / 1000.0);
    }
    let avg = ms.iter().sum::<f64>() / ms.len() as f64;
    let max = ms.iter().copied().fold(0.0, f64::max);
    eprintln!("{name}: per-frame decode ms avg {avg:.2} max {max:.2}: {ms:.2?}");
}

#[test]
fn held_frames_h264() {
    held_frames("h264_8bit.h264", Codec::H264);
}

#[test]
fn held_frames_hevc() {
    held_frames("hevc_8bit.h265", Codec::H265);
}

#[test]
fn waits_for_an_idr() {
    if skip_without_hardware(Codec::H265) {
        return;
    }
    let data = clip("hevc_8bit.h265");
    let aus: Vec<&[u8]> = annexb::access_units(true, &data).collect();
    let mut sink = MfSink::headless().expect("sink");
    sink.configure(Codec::H265, aus[0]).expect("configure");
    submit_all(&mut sink, &aus[1..5]);
    let s = sink.stats();
    assert_eq!((s.frames_submitted, s.frames_decoded), (4, 0));
    assert_eq!(
        (s.dropped_waiting_idr, s.frames_dropped, s.decode_errors),
        (4, 4, 0)
    );
    assert_eq!(s.sessions_created, 1, "configure builds the decoder");
    assert!(sink.request_idr());
    submit_all(&mut sink, &aus[GOP..]);
    let s = sink.stats();
    assert_eq!(s.frames_decoded, (aus.len() - GOP) as u64);
    assert_eq!((s.dropped_waiting_idr, s.decode_errors), (4, 0));
    assert!(!sink.request_idr());
}

#[test]
fn rejects_bad_headers() {
    let Ok(mut sink) = MfSink::headless() else {
        eprintln!("SKIP: no D3D11 video device");
        return;
    };
    assert_eq!(
        sink.configure(Codec::H264, &[]),
        Err(Error::MissingParameterSets)
    );
    assert_eq!(
        sink.configure(Codec::H265, b"not a header"),
        Err(Error::MissingParameterSets)
    );
    let data = clip("hevc_8bit.h265");
    let first = annexb::access_units(true, &data).next().expect("frames");
    assert!(sink.configure(Codec::H264, first).is_err());
    assert_eq!(sink.format(), None);
    assert!(!sink.request_idr());
    if skip_without_hardware(Codec::H265) {
        return;
    }
    let aus: Vec<&[u8]> = annexb::access_units(true, &data).collect();
    let format = sink.configure(Codec::H265, aus[0]).expect("configure");
    assert!(sink.configure(Codec::H265, &[0, 0, 0, 1]).is_err());
    assert_eq!(sink.format(), Some(format));
    submit_all(&mut sink, &aus);
    assert_eq!(sink.stats().frames_decoded, CLIP_FRAMES);
}

#[test]
fn follows_in_band_format_change() {
    if skip_without_hardware(Codec::H265) {
        return;
    }
    let (a, b) = (clip("hevc_8bit.h265"), clip("hevc_10bit.h265"));
    let first: Vec<&[u8]> = annexb::access_units(true, &a).collect();
    let second: Vec<&[u8]> = annexb::access_units(true, &b).collect();
    let mut sink = MfSink::headless().expect("sink");
    sink.configure(Codec::H265, first[0]).expect("configure");
    submit_all(&mut sink, &first);
    assert_eq!(sink.stats().pixel_format, NV12);
    submit_all(&mut sink, &second);
    let s = sink.stats();
    assert_eq!(s.frames_decoded, 2 * CLIP_FRAMES);
    assert_eq!((s.decode_errors, s.frames_dropped), (0, 0));
    assert_eq!(s.sessions_created, 2);
    assert_eq!(s.pixel_format, P010);
    assert_eq!(sink.format().map(|f| f.bit_depth), Some(10));
    assert!(!sink.request_idr());
}

#[test]
fn reconfigures_across_codecs() {
    if skip_without_hardware(Codec::H264) || skip_without_hardware(Codec::H265) {
        return;
    }
    let (a, b) = (clip("h264_8bit.h264"), clip("hevc_8bit.h265"));
    let first: Vec<&[u8]> = annexb::access_units(false, &a).collect();
    let second: Vec<&[u8]> = annexb::access_units(true, &b).collect();
    let mut sink = MfSink::headless().expect("sink");
    sink.configure(Codec::H264, first[0])
        .expect("configure h264");
    submit_all(&mut sink, &first);
    sink.configure(Codec::H265, second[0])
        .expect("configure hevc");
    assert!(sink.request_idr());
    submit_all(&mut sink, &second);
    let s = sink.stats();
    assert_eq!((s.frames_decoded, s.decode_errors), (2 * CLIP_FRAMES, 0));
    assert_eq!(s.sessions_created, 2);
}

#[test]
fn sink_moves_to_a_worker_thread() {
    if skip_without_hardware(Codec::H264) {
        return;
    }
    let data = clip("h264_8bit.h264");
    let mut sink = MfSink::headless().expect("sink");
    let worker = std::thread::spawn(move || {
        let aus: Vec<&[u8]> = annexb::access_units(false, &data).collect();
        sink.configure(Codec::H264, aus[0]).expect("configure");
        submit_all(&mut sink, &aus);
        sink
    });
    let sink = worker.join().expect("worker");
    assert_eq!(sink.stats().frames_decoded, CLIP_FRAMES);
    assert!(!sink.request_idr());
}

#[test]
fn hidden_sink_decodes_without_presenting() {
    if skip_without_hardware(Codec::H265) {
        return;
    }
    let data = clip("hevc_8bit.h265");
    let aus: Vec<&[u8]> = annexb::access_units(true, &data).collect();
    let mut sink = MfSink::headless().expect("sink");
    sink.configure(Codec::H265, aus[0]).expect("configure");
    sink.set_presenting(false);
    submit_all(&mut sink, &aus);
    let hidden = sink.stats();
    assert_eq!(hidden.frames_decoded, hidden.frames_submitted);
    assert_eq!(hidden.skipped_hidden, hidden.frames_decoded);
    assert_eq!(hidden.frames_dropped, 0);
    sink.set_presenting(true);
    submit_all(&mut sink, &aus);
    let shown = sink.stats();
    assert!(shown.frames_decoded > hidden.frames_decoded);
    assert_eq!(shown.skipped_hidden, hidden.skipped_hidden);
}

#[test]
fn caps_are_consistent() {
    let caps = decoder_caps();
    eprintln!("caps: {caps:?} hint: {:?}", caps.hint());
    assert_eq!(caps, decoder_caps(), "probed once");
    if caps.media_foundation {
        assert!(caps.h264, "the H.264 decoder ships with Windows");
    }
}
