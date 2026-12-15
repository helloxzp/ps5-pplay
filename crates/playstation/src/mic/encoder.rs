//! Microphone Opus encoder for party voice chat.
//!
//! Settings: 48 kHz, 480-sample (10 ms)
//! frames, `OPUS_APPLICATION_RESTRICTED_LOWDELAY`, constant bitrate `40 * 8 * rate / frame_size`
//! = 32 kbit/s, `OPUS_SIGNAL_MUSIC`, phase inversion off. At that bitrate every 10 ms frame is
//! exactly [`FRAME_BYTES`], which is the only size the console accepts
//! (`crate::proto::mic::MicPacketizer::push`). Frames of any other size are dropped.
//!
//! Channel count is the capture's.
//! Which one the console prefers is UNVERIFIED; both produce 40-byte frames.

use opus::{Application, Bitrate, Channels, Encoder, Signal};
use crate::proto::mic::BITRATE;

pub use crate::proto::mic::{FRAME_BYTES, FRAME_SAMPLES, SAMPLE_RATE};

#[derive(Debug)]
pub struct MicEncoder {
    enc: Encoder,
    channels: usize,
    /// Interleaved samples waiting for a full frame.
    pending: Vec<f32>,
    out: [u8; 256],
    /// Frames whose size wasn't [`FRAME_BYTES`] (should stay 0).
    pub dropped: u64,
}

impl MicEncoder {
    /// `stereo`: whether input is interleaved L/R. Input is 48 kHz float PCM in -1...1.
    pub fn new(stereo: bool) -> Result<Self, opus::Error> {
        let channels = if stereo { Channels::Stereo } else { Channels::Mono };
        let mut enc = Encoder::new(SAMPLE_RATE, channels, Application::LowDelay)?;
        enc.set_bitrate(Bitrate::Bits(BITRATE as i32))?;
        enc.set_vbr(false)?;
        enc.set_signal(Signal::Music)?;
        enc.set_phase_inversion_disabled(true)?;
        let n = channels as usize;
        // Room for a large capture callback (8192 frames) so the audio thread doesn't reallocate.
        let pending = Vec::with_capacity((FRAME_SAMPLES + 8192) * n);
        Ok(Self { enc, channels: n, pending, out: [0; 256], dropped: 0 })
    }

    /// Adds captured audio of any length (whole interleaved frames) and calls `frame` for each
    /// encoded 10 ms frame. A block that fails to encode is discarded, not retried.
    pub fn push(&mut self, pcm: &[f32], mut frame: impl FnMut(&[u8; FRAME_BYTES])) -> Result<(), opus::Error> {
        debug_assert_eq!(pcm.len() % self.channels, 0, "partial interleaved frame would swap L/R");
        let block = FRAME_SAMPLES * self.channels;
        self.pending.extend_from_slice(pcm);
        let mut start = 0;
        while self.pending.len() - start >= block {
            let r = self.enc.encode_float(&self.pending[start..start + block], &mut self.out);
            start += block;
            let n = match r {
                Ok(n) => n,
                Err(e) => {
                    self.pending.drain(..start);
                    return Err(e);
                }
            };
            match <&[u8; FRAME_BYTES]>::try_from(&self.out[..n]) {
                Ok(f) => frame(f),
                Err(_) => self.dropped += 1,
            }
        }
        self.pending.drain(..start);
        Ok(())
    }

    /// Discards buffered audio, e.g. when the person mutes.
    pub fn reset(&mut self) -> Result<(), opus::Error> {
        self.pending.clear();
        self.enc.reset_state()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(samples: usize, channels: usize) -> Vec<f32> {
        (0..samples)
            .flat_map(|i| {
                let v = (i as f32 * 440.0 * std::f32::consts::TAU / SAMPLE_RATE as f32).sin() * 0.5;
                std::iter::repeat_n(v, channels)
            })
            .collect()
    }

    fn encode(stereo: bool, pcm: &[f32], chunk: usize) -> (Vec<[u8; FRAME_BYTES]>, u64) {
        let mut e = MicEncoder::new(stereo).unwrap();
        let mut frames = Vec::new();
        for c in pcm.chunks(chunk) {
            e.push(c, |f| frames.push(*f)).unwrap();
        }
        (frames, e.dropped)
    }

    #[test]
    fn bitrate_matches_default() {
        assert_eq!(BITRATE, 32_000);
    }

    #[test]
    fn every_frame_is_40_bytes() {
        for stereo in [false, true] {
            let ch = if stereo { 2 } else { 1 };
            // One second of tone, then silence: both must stay at the fixed size.
            let mut pcm = tone(SAMPLE_RATE as usize, ch);
            pcm.extend(std::iter::repeat_n(0.0, SAMPLE_RATE as usize * ch));
            // Odd-sized callbacks (333 frames), always whole interleaved frames.
            let (frames, dropped) = encode(stereo, &pcm, 333 * ch);
            assert_eq!(dropped, 0, "stereo={stereo}");
            assert_eq!(frames.len(), 200, "100 frames per second");
        }
    }

    #[test]
    fn buffers_partial_frames() {
        let pcm = tone(FRAME_SAMPLES * 3 + 100, 1);
        let mut e = MicEncoder::new(false).unwrap();
        let mut n = 0;
        e.push(&pcm[..479], |_| n += 1).unwrap();
        assert_eq!(n, 0);
        e.push(&pcm[479..], |_| n += 1).unwrap();
        assert_eq!((n, e.pending.len()), (3, 100));
        e.reset().unwrap();
        assert!(e.pending.is_empty());
    }

    #[test]
    fn frames_decode_back() {
        let (frames, _) = encode(true, &tone(FRAME_SAMPLES * 10, 2), FRAME_SAMPLES * 2);
        let mut d = opus::Decoder::new(SAMPLE_RATE, Channels::Stereo).unwrap();
        let mut out = vec![0f32; FRAME_SAMPLES * 2];
        for f in &frames {
            assert_eq!(d.decode_float(f, &mut out, false).unwrap(), FRAME_SAMPLES);
        }
    }
}
