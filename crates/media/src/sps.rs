//! Just enough SPS parsing to learn what the decoder will output: coded size (after cropping),
//! bit depth and chroma format. Stops before the VUI; colour range and primaries are left to the
//! platform decoder, which parses the whole thing anyway.
//!
//! References: ITU-T H.264 (7.3.2.1.1, 7.4.2.1.1) and ITU-T H.265 (7.3.2.2, 7.3.3).

use crate::{Error, Result};

/// The fields of a sequence parameter set that decide the output surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpsInfo {
    /// Displayed width in luma samples (cropping / conformance window applied).
    pub width: u32,
    /// Displayed height in luma samples.
    pub height: u32,
    /// Luma bit depth: 8 or 10 for everything Remote Play sends.
    pub bit_depth: u8,
    /// 0 = monochrome, 1 = 4:2:0, 2 = 4:2:2, 3 = 4:4:4.
    pub chroma_format_idc: u8,
}

/// Parses an H.264 SPS NAL unit (header byte included, emulation prevention bytes in place).
pub fn parse_h264_sps(nal: &[u8]) -> Result<SpsInfo> {
    if nal.first().map(|b| b & 0x1f) != Some(7) {
        return Err(Error::InvalidSps("not an H.264 SPS NAL"));
    }
    let mut r = Bits::new(&nal[1..]);
    let profile_idc = r.bits(8)?;
    r.skip(16)?; // constraint flags, level_idc
    r.ue()?; // seq_parameter_set_id
    let mut chroma_format_idc = 1;
    let mut bit_depth = 8;
    let mut separate_colour_plane = false;
    if matches!(
        profile_idc,
        100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135
    ) {
        chroma_format_idc = r.ue()?;
        if chroma_format_idc > 3 {
            return Err(Error::InvalidSps("chroma_format_idc out of range"));
        }
        if chroma_format_idc == 3 {
            separate_colour_plane = r.bit()?;
        }
        bit_depth = bit_depth_from(r.ue()?)?;
        r.ue()?; // bit_depth_chroma_minus8
        r.skip(1)?; // qpprime_y_zero_transform_bypass_flag
        if r.bit()? {
            // seq_scaling_matrix_present_flag
            let lists = if chroma_format_idc == 3 { 12 } else { 8 };
            for i in 0..lists {
                if r.bit()? {
                    skip_h264_scaling_list(&mut r, if i < 6 { 16 } else { 64 })?;
                }
            }
        }
    }
    r.ue()?; // log2_max_frame_num_minus4
    match r.ue()? {
        0 => {
            r.ue()?; // log2_max_pic_order_cnt_lsb_minus4
        }
        1 => {
            r.skip(1)?; // delta_pic_order_always_zero_flag
            r.se()?; // offset_for_non_ref_pic
            r.se()?; // offset_for_top_to_bottom_field
            let n = r.ue()?;
            if n > 255 {
                return Err(Error::InvalidSps("num_ref_frames_in_pic_order_cnt_cycle"));
            }
            for _ in 0..n {
                r.se()?;
            }
        }
        _ => {}
    }
    r.ue()?; // max_num_ref_frames
    r.skip(1)?; // gaps_in_frame_num_value_allowed_flag
    let width_mbs = r.ue()?.checked_add(1).ok_or(Error::InvalidSps("width"))?;
    let height_units = r.ue()?.checked_add(1).ok_or(Error::InvalidSps("height"))?;
    let frame_mbs_only = r.bit()?;
    if !frame_mbs_only {
        r.skip(1)?; // mb_adaptive_frame_field_flag
    }
    r.skip(1)?; // direct_8x8_inference_flag
    let (mut left, mut right, mut top, mut bottom) = (0, 0, 0, 0);
    if r.bit()? {
        left = r.ue()?;
        right = r.ue()?;
        top = r.ue()?;
        bottom = r.ue()?;
    }
    let field_factor = if frame_mbs_only { 1 } else { 2 };
    // Table 6-1: SubWidthC / SubHeightC; crop units are 1 without subsampled chroma planes.
    let (sub_w, sub_h) = match (chroma_format_idc, separate_colour_plane) {
        (1, _) => (2, 2),
        (2, _) => (2, 1),
        _ => (1, 1),
    };
    let width = cropped(width_mbs, 16, sub_w, left, right)?;
    let height = cropped(
        height_units,
        16 * field_factor,
        sub_h * field_factor,
        top,
        bottom,
    )?;
    Ok(SpsInfo {
        width,
        height,
        bit_depth: depth(bit_depth)?,
        chroma_format_idc: chroma_format_idc as u8,
    })
}

/// Parses an HEVC SPS NAL unit (2-byte header included, emulation prevention bytes in place).
pub fn parse_hevc_sps(nal: &[u8]) -> Result<SpsInfo> {
    if nal.len() < 2 || (nal[0] >> 1) & 0x3f != 33 {
        return Err(Error::InvalidSps("not an HEVC SPS NAL"));
    }
    let mut r = Bits::new(&nal[2..]);
    r.skip(4)?; // sps_video_parameter_set_id
    let max_sub_layers_minus1 = r.bits(3)?;
    r.skip(1)?; // sps_temporal_id_nesting_flag

    // profile_tier_level(1, max_sub_layers_minus1): 88 bits of general profile + 8 of level.
    r.skip(96)?;
    let mut sub_layer = [(false, false); 8];
    for flags in sub_layer.iter_mut().take(max_sub_layers_minus1 as usize) {
        *flags = (r.bit()?, r.bit()?);
    }
    if max_sub_layers_minus1 > 0 {
        r.skip(2 * (8 - max_sub_layers_minus1))?; // reserved_zero_2bits
    }
    for &(profile_present, level_present) in sub_layer.iter().take(max_sub_layers_minus1 as usize) {
        if profile_present {
            r.skip(88)?;
        }
        if level_present {
            r.skip(8)?;
        }
    }

    r.ue()?; // sps_seq_parameter_set_id
    let chroma_format_idc = r.ue()?;
    if chroma_format_idc > 3 {
        return Err(Error::InvalidSps("chroma_format_idc out of range"));
    }
    let mut separate_colour_plane = false;
    if chroma_format_idc == 3 {
        separate_colour_plane = r.bit()?;
    }
    let width = r.ue()?;
    let height = r.ue()?;
    let (mut left, mut right, mut top, mut bottom) = (0, 0, 0, 0);
    if r.bit()? {
        left = r.ue()?;
        right = r.ue()?;
        top = r.ue()?;
        bottom = r.ue()?;
    }
    let bit_depth = bit_depth_from(r.ue()?)?;
    let (sub_w, sub_h) = match (chroma_format_idc, separate_colour_plane) {
        (1, _) => (2, 2),
        (2, _) => (2, 1),
        _ => (1, 1),
    };
    Ok(SpsInfo {
        width: cropped(width, 1, sub_w, left, right)?,
        height: cropped(height, 1, sub_h, top, bottom)?,
        bit_depth: depth(bit_depth)?,
        chroma_format_idc: chroma_format_idc as u8,
    })
}

fn cropped(units: u32, unit_size: u32, crop_unit: u32, a: u32, b: u32) -> Result<u32> {
    let full = units.checked_mul(unit_size);
    let crop = a.checked_add(b).and_then(|c| c.checked_mul(crop_unit));
    match (full, crop) {
        (Some(full), Some(crop)) if crop < full && full <= 16384 => Ok(full - crop),
        _ => Err(Error::InvalidSps("picture size out of range")),
    }
}

fn depth(bits: u32) -> Result<u8> {
    if (8..=16).contains(&bits) {
        Ok(bits as u8)
    } else {
        Err(Error::InvalidSps("bit depth out of range"))
    }
}

/// `bit_depth_*_minus8` as a bit depth; both codecs stop at 16 bits.
fn bit_depth_from(minus8: u32) -> Result<u32> {
    if minus8 > 8 {
        return Err(Error::InvalidSps("bit depth out of range"));
    }
    Ok(8 + minus8)
}

fn skip_h264_scaling_list(r: &mut Bits<'_>, size: usize) -> Result<()> {
    let (mut last, mut next) = (8i32, 8i32);
    for _ in 0..size {
        if next != 0 {
            let delta = r.se()?;
            if !(-128..=127).contains(&delta) {
                return Err(Error::InvalidSps("scaling list delta out of range"));
            }
            next = (last + delta + 256).rem_euclid(256);
        }
        if next != 0 {
            last = next;
        }
    }
    Ok(())
}

/// MSB-first bit reader over NAL payload bytes that drops emulation prevention bytes
/// (the `03` in `00 00 03`) as it goes.
struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
    zeros: u8,
    cur: u8,
    left: u8,
}

const TRUNCATED: Error = Error::InvalidSps("truncated");

impl<'a> Bits<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            zeros: 0,
            cur: 0,
            left: 0,
        }
    }

    fn bit(&mut self) -> Result<bool> {
        if self.left == 0 {
            let mut b = *self.data.get(self.pos).ok_or(TRUNCATED)?;
            if self.zeros >= 2 && b == 3 {
                self.pos += 1;
                self.zeros = 0;
                b = *self.data.get(self.pos).ok_or(TRUNCATED)?;
            }
            self.zeros = if b == 0 {
                self.zeros.saturating_add(1)
            } else {
                0
            };
            self.pos += 1;
            self.cur = b;
            self.left = 8;
        }
        self.left -= 1;
        Ok((self.cur >> self.left) & 1 != 0)
    }

    fn bits(&mut self, n: u32) -> Result<u32> {
        debug_assert!(n <= 32);
        let mut v = 0u32;
        for _ in 0..n {
            v = (v << 1) | u32::from(self.bit()?);
        }
        Ok(v)
    }

    fn skip(&mut self, n: u32) -> Result<()> {
        for _ in 0..n {
            self.bit()?;
        }
        Ok(())
    }

    /// Exp-Golomb unsigned, ue(v).
    fn ue(&mut self) -> Result<u32> {
        let mut zeros = 0;
        while !self.bit()? {
            zeros += 1;
            if zeros > 31 {
                return Err(Error::InvalidSps("exp-golomb code too long"));
            }
        }
        Ok((1u32 << zeros) - 1 + self.bits(zeros)?)
    }

    /// Exp-Golomb signed, se(v).
    fn se(&mut self) -> Result<i32> {
        let k = self.ue()?;
        let magnitude = k.div_ceil(2) as i32;
        Ok(if k % 2 == 1 { magnitude } else { -magnitude })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Parameter sets of the clips in testdata/ (see make_clips.sh).
    const H264_HIGH_320X180: &[u8] = &[
        0x67, 0x64, 0x00, 0x0d, 0xac, 0xb4, 0x0a, 0x0c, 0xfc, 0xf8, 0x08, 0x80, 0x00, 0x00, 0x03,
        0x00, 0x80, 0x00, 0x00, 0x1e, 0x47, 0x8a, 0x15, 0x50,
    ];
    const HEVC_MAIN_320X180: &[u8] = &[
        0x42, 0x01, 0x01, 0x01, 0x60, 0x00, 0x00, 0x03, 0x00, 0x90, 0x00, 0x00, 0x03, 0x00, 0x00,
        0x03, 0x00, 0x3c, 0xa0, 0x0a, 0x08, 0x0b, 0x9f, 0x79, 0x6e, 0xa4, 0x93, 0x2b, 0xc0, 0x5a,
        0x02, 0x00, 0x00, 0x03, 0x00, 0x02, 0x00, 0x00, 0x03, 0x00, 0x3c, 0x10,
    ];
    const HEVC_MAIN10_320X180: &[u8] = &[
        0x42, 0x01, 0x01, 0x02, 0x20, 0x00, 0x00, 0x03, 0x00, 0x90, 0x00, 0x00, 0x03, 0x00, 0x00,
        0x03, 0x00, 0x3c, 0xa0, 0x0a, 0x08, 0x0b, 0x9f, 0x6d, 0x96, 0xea, 0x49, 0x32, 0xbc, 0x05,
        0xa0, 0x20, 0x00, 0x00, 0x03, 0x00, 0x20, 0x00, 0x00, 0x03, 0x03, 0xc1,
    ];
    // Coded 1920x1088 with a conformance window that crops it to 1080.
    const HEVC_MAIN_1920X1080: &[u8] = &[
        0x42, 0x01, 0x01, 0x01, 0x60, 0x00, 0x00, 0x03, 0x00, 0x90, 0x00, 0x00, 0x03, 0x00, 0x00,
        0x03, 0x00, 0x7b, 0xa0, 0x03, 0xc0, 0x80, 0x10, 0xe5, 0x96, 0x4a, 0x92, 0x4c, 0xaf, 0x01,
        0x68, 0x08, 0x00, 0x00, 0x03, 0x00, 0x08, 0x00, 0x00, 0x03, 0x01, 0xe0, 0x40,
    ];

    fn info(width: u32, height: u32, bit_depth: u8) -> SpsInfo {
        SpsInfo {
            width,
            height,
            bit_depth,
            chroma_format_idc: 1,
        }
    }

    #[test]
    fn h264_high_profile_with_cropping() {
        // 320x180 is coded as 320x192 (12 macroblock rows) and cropped by 6 chroma rows.
        assert_eq!(
            parse_h264_sps(H264_HIGH_320X180).unwrap(),
            info(320, 180, 8)
        );
    }

    #[test]
    fn h264_baseline_without_high_profile_fields() {
        // Hand-assembled: profile 66, level 3.0, sps_id 0, log2_max_frame_num 4, poc type 2,
        // 1 ref frame, 40x30 macroblocks (640x480), frame_mbs_only, no cropping, no VUI.
        //   ue(0)=1 ue(0)=1 ue(2)=011 ue(1)=010 u(0) ue(39)=00000101000 ue(29)=000011110
        //   u(1) u(1) u(0) u(0) + stop bit
        let bits = "1 1 011 010 0 00000101000 000011110 1 1 0 0 1";
        let mut nal = vec![0x67, 66, 0x00, 30];
        nal.extend(pack(bits));
        assert_eq!(parse_h264_sps(&nal).unwrap(), info(640, 480, 8));
    }

    #[test]
    fn hevc_main_main10_and_conformance_window() {
        assert_eq!(
            parse_hevc_sps(HEVC_MAIN_320X180).unwrap(),
            info(320, 180, 8)
        );
        assert_eq!(
            parse_hevc_sps(HEVC_MAIN10_320X180).unwrap(),
            info(320, 180, 10)
        );
        assert_eq!(
            parse_hevc_sps(HEVC_MAIN_1920X1080).unwrap(),
            info(1920, 1080, 8)
        );
    }

    #[test]
    fn rejects_wrong_nal_and_truncation() {
        assert!(parse_h264_sps(HEVC_MAIN_320X180).is_err());
        assert!(parse_hevc_sps(H264_HIGH_320X180).is_err());
        assert!(parse_h264_sps(&[]).is_err());
        assert!(parse_hevc_sps(&[0x42]).is_err());
        for cut in 1..10 {
            assert!(
                parse_h264_sps(&H264_HIGH_320X180[..cut]).is_err(),
                "cut {cut}"
            );
        }
        for cut in 2..22 {
            assert!(
                parse_hevc_sps(&HEVC_MAIN_320X180[..cut]).is_err(),
                "cut {cut}"
            );
        }
    }

    #[test]
    fn bit_reader_skips_emulation_prevention() {
        // 00 00 03 01 carries the bits of 00 00 01.
        let mut r = Bits::new(&[0x00, 0x00, 0x03, 0x01, 0xff]);
        assert_eq!(r.bits(24).unwrap(), 1);
        assert_eq!(r.bits(8).unwrap(), 0xff);
        assert!(r.bit().is_err());
        // Exp-Golomb: 1 -> 0, 010 -> 1, 011 -> 2, 00100 -> 3; signed 010 -> +1, 011 -> -1.
        let mut r = Bits::new(&[0b1010_0110, 0b0100_0100, 0b1100_0000]);
        assert_eq!(
            [
                r.ue().unwrap(),
                r.ue().unwrap(),
                r.ue().unwrap(),
                r.ue().unwrap()
            ],
            [0, 1, 2, 3]
        );
        assert_eq!((r.se().unwrap(), r.se().unwrap()), (1, -1));
    }

    fn pack(bits: &str) -> Vec<u8> {
        let bits: Vec<u8> = bits
            .bytes()
            .filter(|b| *b != b' ')
            .map(|b| b - b'0')
            .collect();
        bits.chunks(8)
            .map(|c| {
                c.iter()
                    .enumerate()
                    .fold(0u8, |acc, (i, b)| acc | (b << (7 - i)))
            })
            .collect()
    }

    /// Packs a string of '0' / '1' (anything else is ignored) into bytes, zero-padded.
    fn pack_bits(bits: &str) -> Vec<u8> {
        let bits: Vec<u8> = bits.bytes().filter(|b| matches!(b, b'0' | b'1')).collect();
        let mut out: Vec<u8> = bits
            .chunks(8)
            .map(|c| {
                c.iter()
                    .enumerate()
                    .fold(0, |byte, (i, b)| byte | ((b - b'0') << (7 - i)))
            })
            .collect();
        out.extend_from_slice(&[0; 8]);
        out
    }

    #[test]
    fn hostile_exp_golomb_values_are_errors_not_overflows() {
        // NAL header, profile_idc 100, constraint flags, level, sps_id = ue(0), chroma_format_idc = ue(1).
        let head = format!("01100111 {:08b} {:08b} {:08b} 1 010", 100, 0, 31);
        // bit_depth_luma_minus8 = 2^32 - 2: `8 + ue` used to overflow.
        let huge_ue = format!("{}1{}", "0".repeat(31), "1".repeat(31));
        assert!(parse_h264_sps(&pack_bits(&format!("{head} {huge_ue}"))).is_err());
        // Bit depths 8, qpprime 0, scaling matrix present, first list present, then a delta of
        // 2^31 - 1 (ue = 2^32 - 3): `last + delta + 256` used to overflow.
        let huge_se = format!("{}1{}0", "0".repeat(31), "1".repeat(30));
        assert!(parse_h264_sps(&pack_bits(&format!("{head} 1 1 0 1 1 {huge_se}"))).is_err());
        // A bit depth beyond 16 is refused even when it does not overflow (ue(9) = 0001010).
        assert!(parse_h264_sps(&pack_bits(&format!("{head} 0001010"))).is_err());
    }
}
