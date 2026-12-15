//! Annex-B byte streams: NAL splitting, parameter-set extraction, access-unit splitting and
//! conversion to the 4-byte length-prefixed form (AVCC / HVCC) that hardware decoders take.
//!
//! Nothing here allocates per frame: [`convert_au`] writes into a caller-owned buffer and
//! [`ParamSets::update`] only copies when a parameter set actually changed.

/// One NAL unit inside an Annex-B stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Nal<'a> {
    /// Offset of the NAL's start code in the stream (the 4-byte form when a zero precedes it).
    pub offset: usize,
    /// NAL header + payload: no start code, trailing zero bytes removed. Never empty.
    pub data: &'a [u8],
}

/// Iterator over the NAL units of an Annex-B stream. Accepts 3- and 4-byte start codes and
/// zero padding after a NAL (`trailing_zero_8bits`, or the padding some senders append).
#[derive(Debug, Clone)]
pub struct NalIter<'a> {
    data: &'a [u8],
    /// Index of the next `00 00 01`, or `data.len()` when there is none.
    next_start: usize,
}

pub fn nals(data: &[u8]) -> NalIter<'_> {
    NalIter {
        data,
        next_start: find_start_code(data, 0),
    }
}

/// Index of the first `00 00 01` at or after `from`, or `data.len()`.
fn find_start_code(data: &[u8], from: usize) -> usize {
    // Search the payload in vector-sized chunks on supported targets.
    memchr::memmem::find(&data[from..], &[0, 0, 1]).map_or(data.len(), |i| from + i)
}

impl<'a> Iterator for NalIter<'a> {
    type Item = Nal<'a>;

    fn next(&mut self) -> Option<Nal<'a>> {
        loop {
            let sc = self.next_start;
            if sc >= self.data.len() {
                return None;
            }
            let begin = sc + 3;
            let next = find_start_code(self.data, begin);
            self.next_start = next;
            let mut end = next;
            while end > begin && self.data[end - 1] == 0 {
                end -= 1;
            }
            if end == begin {
                continue; // empty NAL (start code followed by padding only)
            }
            let offset = if sc > 0 && self.data[sc - 1] == 0 {
                sc - 1
            } else {
                sc
            };
            return Some(Nal {
                offset,
                data: &self.data[begin..end],
            });
        }
    }
}

/// What a NAL unit is, as far as the sink cares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NalKind {
    Vps,
    Sps,
    Pps,
    /// Access unit delimiter.
    Aud,
    /// SEI that precedes the slices of its access unit.
    PrefixSei,
    /// A coded slice. `irap`: IDR (H.264 type 5) or any HEVC IRAP picture (types 16..=21), i.e.
    /// decoding can start here. `first`: first slice of its picture.
    Slice {
        irap: bool,
        first: bool,
    },
    Other,
}

/// Classifies a NAL unit (`nal` = header + payload, as yielded by [`nals`]).
pub fn classify(hevc: bool, nal: &[u8]) -> NalKind {
    let Some(&b0) = nal.first() else {
        return NalKind::Other;
    };
    if hevc {
        match (b0 >> 1) & 0x3f {
            t @ (0..=9 | 16..=21) => NalKind::Slice {
                irap: t >= 16,
                // first_slice_segment_in_pic_flag: first bit after the 2-byte NAL header.
                first: nal.get(2).is_some_and(|b| b & 0x80 != 0),
            },
            32 => NalKind::Vps,
            33 => NalKind::Sps,
            34 => NalKind::Pps,
            35 => NalKind::Aud,
            39 => NalKind::PrefixSei,
            _ => NalKind::Other,
        }
    } else {
        match b0 & 0x1f {
            t @ (1 | 5) => NalKind::Slice {
                irap: t == 5,
                // first_mb_in_slice is ue(v); it is 0 exactly when its first bit is 1.
                first: nal.get(1).is_some_and(|b| b & 0x80 != 0),
            },
            6 => NalKind::PrefixSei,
            7 => NalKind::Sps,
            8 => NalKind::Pps,
            9 => NalKind::Aud,
            _ => NalKind::Other,
        }
    }
}

/// The active parameter sets of a stream, as raw NAL units (header + payload, with emulation
/// prevention bytes, no start code). One of each: Remote Play sends a single SPS/PPS (and VPS).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParamSets {
    /// Empty for H.264.
    pub vps: Vec<u8>,
    pub sps: Vec<u8>,
    pub pps: Vec<u8>,
}

impl ParamSets {
    /// Stores `nal` if it is a parameter set. Returns true when it differs from the stored one.
    /// Does not allocate when nothing changed.
    pub fn update(&mut self, kind: NalKind, nal: &[u8]) -> bool {
        let slot = match kind {
            NalKind::Vps => &mut self.vps,
            NalKind::Sps => &mut self.sps,
            NalKind::Pps => &mut self.pps,
            _ => return false,
        };
        if slot.as_slice() == nal {
            return false;
        }
        slot.clear();
        slot.extend_from_slice(nal);
        true
    }

    /// Scans an Annex-B blob (STREAMINFO header, or any access unit) for parameter sets.
    /// Returns true when any of them changed.
    pub fn update_from_stream(&mut self, hevc: bool, stream: &[u8]) -> bool {
        let mut changed = false;
        for nal in nals(stream) {
            changed |= self.update(classify(hevc, nal.data), nal.data);
        }
        changed
    }

    pub fn is_complete(&self, hevc: bool) -> bool {
        !self.sps.is_empty() && !self.pps.is_empty() && (!hevc || !self.vps.is_empty())
    }

    pub fn clear(&mut self) {
        self.vps.clear();
        self.sps.clear();
        self.pps.clear();
    }
}

/// What [`convert_au`] found in an access unit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AuInfo {
    /// Contains an IDR / IRAP slice: decoding can start at this access unit.
    pub irap: bool,
    /// Number of slice NAL units.
    pub slices: u32,
    /// An in-band parameter set differed from the one in `params` (which is now updated).
    pub params_changed: bool,
}

/// Rewrites one Annex-B access unit as 4-byte big-endian length-prefixed NAL units into `out`
/// (cleared first; its capacity is reused, so a warm buffer means no allocation).
///
/// Parameter sets are diverted into `params` instead of the output (they belong in the decoder's
/// format description) and access unit delimiters are dropped; every other NAL is kept in order.
pub fn convert_au(hevc: bool, au: &[u8], params: &mut ParamSets, out: &mut Vec<u8>) -> AuInfo {
    let mut info = AuInfo::default();
    out.clear();
    // A 4-byte length replaces a start code of at least 3 bytes: one extra byte per NAL at most.
    // Each 3-byte start code grows by one byte when it becomes a 4-byte length.
    out.reserve(au.len() + au.len() / 4 + 4);
    for nal in nals(au) {
        let kind = classify(hevc, nal.data);
        match kind {
            NalKind::Vps | NalKind::Sps | NalKind::Pps => {
                info.params_changed |= params.update(kind, nal.data);
                continue;
            }
            NalKind::Aud => continue,
            NalKind::Slice { irap, .. } => {
                info.irap |= irap;
                info.slices += 1;
            }
            NalKind::PrefixSei | NalKind::Other => {}
        }
        let Ok(len) = u32::try_from(nal.data.len()) else {
            continue; // a >4 GiB NAL cannot be length-prefixed; not a real stream
        };
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(nal.data);
    }
    info
}

/// Splits a raw Annex-B elementary stream (a dump: header first, then frames in order) into
/// access units. Each item is a sub-slice of `stream`, start codes included, with the parameter
/// sets, AUD and SEI that precede a picture attached to that picture's access unit.
///
/// The live path never needs this (the frame assembler emits whole access units); it exists for
/// replaying dumps in tests, benchmarks and the `play_clip` example.
pub fn access_units(hevc: bool, stream: &[u8]) -> AccessUnits<'_> {
    AccessUnits {
        hevc,
        stream,
        nals: nals(stream),
        start: 0,
        seen_slice: false,
    }
}

#[derive(Debug, Clone)]
pub struct AccessUnits<'a> {
    hevc: bool,
    stream: &'a [u8],
    nals: NalIter<'a>,
    start: usize,
    seen_slice: bool,
}

impl<'a> Iterator for AccessUnits<'a> {
    type Item = &'a [u8];

    fn next(&mut self) -> Option<&'a [u8]> {
        for nal in self.nals.by_ref() {
            // A new access unit begins at the first slice of a picture, or at the first
            // AUD / parameter set / prefix SEI that follows a slice.
            let boundary = match classify(self.hevc, nal.data) {
                NalKind::Slice { first, .. } => {
                    let b = self.seen_slice && first;
                    self.seen_slice = true;
                    b
                }
                NalKind::Aud | NalKind::Vps | NalKind::Sps | NalKind::Pps | NalKind::PrefixSei => {
                    std::mem::take(&mut self.seen_slice)
                }
                NalKind::Other => false,
            };
            if boundary && nal.offset > self.start {
                let au = &self.stream[self.start..nal.offset];
                self.start = nal.offset;
                return Some(au);
            }
        }
        if self.seen_slice && self.start < self.stream.len() {
            self.seen_slice = false;
            let au = &self.stream[self.start..];
            self.start = self.stream.len();
            return Some(au);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const H264_SPS: &[u8] = &[0x67, 0x64, 0x00, 0x0d, 0xac];
    const H264_PPS: &[u8] = &[0x68, 0xef, 0x3c, 0xb0];
    const H264_IDR: &[u8] = &[0x65, 0x88, 0x84, 0x00, 0x33, 0xff];
    const H264_P: &[u8] = &[0x41, 0x9a, 0x24, 0x6c];
    const HEVC_VPS: &[u8] = &[0x40, 0x01, 0x0c, 0x01];
    const HEVC_SPS: &[u8] = &[0x42, 0x01, 0x01, 0x01];
    const HEVC_PPS: &[u8] = &[0x44, 0x01, 0xc1, 0x72];
    const HEVC_IDR: &[u8] = &[0x26, 0x01, 0xaf, 0x08];
    const HEVC_P: &[u8] = &[0x02, 0x01, 0xd0, 0x09];

    fn annexb(parts: &[(&[u8], usize)]) -> Vec<u8> {
        let mut v = Vec::new();
        for (nal, sc) in parts {
            v.extend(std::iter::repeat_n(0u8, sc - 1));
            v.push(1);
            v.extend_from_slice(nal);
        }
        v
    }

    #[test]
    fn start_codes_across_vector_boundaries_and_escaped_payloads() {
        for offset in 0..64 {
            let mut bytes = vec![0x80; offset];
            bytes.extend_from_slice(&[0, 0, 3, 1, 0, 0, 0, 1]);
            bytes.extend_from_slice(HEVC_P);
            bytes.extend_from_slice(&[0, 0]);
            for from in 0..=bytes.len() {
                let expected = bytes[from..].windows(3).position(|w| w == [0, 0, 1]);
                assert_eq!(find_start_code(&bytes, from), expected.map_or(bytes.len(), |i| from + i));
            }
        }
    }

    #[test]
    fn splits_three_and_four_byte_start_codes() {
        let s = annexb(&[(H264_SPS, 4), (H264_PPS, 3), (H264_IDR, 4), (H264_P, 3)]);
        let got: Vec<_> = nals(&s).collect();
        assert_eq!(got.len(), 4);
        assert_eq!(
            got[0],
            Nal {
                offset: 0,
                data: H264_SPS
            }
        );
        assert_eq!(
            got[1],
            Nal {
                offset: 4 + 5,
                data: H264_PPS
            }
        );
        assert_eq!(got[2].data, H264_IDR);
        // 4-byte start code: the offset points at its leading zero.
        assert_eq!(got[2].offset, 4 + 5 + 3 + 4);
        assert_eq!(got[3].data, H264_P);
    }

    #[test]
    fn tolerates_padding_garbage_and_empty_input() {
        assert_eq!(nals(&[]).count(), 0);
        assert_eq!(nals(&[0, 0]).count(), 0);
        assert_eq!(nals(&[0, 0, 1]).count(), 0);
        assert_eq!(nals(&[0xde, 0xad, 0xbe, 0xef]).count(), 0);
        // Leading junk before the first start code is skipped; zero padding after the last NAL
        // (as some senders append) is not part of it.
        let mut s = vec![0xaa, 0xbb];
        s.extend(annexb(&[(H264_SPS, 3), (H264_PPS, 4)]));
        s.extend([0u8; 64]);
        let got: Vec<_> = nals(&s).map(|n| n.data).collect();
        assert_eq!(got, [H264_SPS, H264_PPS]);
        // A NAL whose payload contains 00 00 03 (emulation prevention) is not split.
        let epb = [0x67, 0x00, 0x00, 0x03, 0x00, 0x80];
        let s = annexb(&[(&epb, 4)]);
        assert_eq!(nals(&s).map(|n| n.data).collect::<Vec<_>>(), [&epb[..]]);
    }

    #[test]
    fn classifies_both_codecs() {
        assert_eq!(classify(false, H264_SPS), NalKind::Sps);
        assert_eq!(classify(false, H264_PPS), NalKind::Pps);
        assert_eq!(classify(false, &[0x09, 0x10]), NalKind::Aud);
        assert_eq!(
            classify(false, H264_IDR),
            NalKind::Slice {
                irap: true,
                first: true
            }
        );
        assert_eq!(
            classify(false, H264_P),
            NalKind::Slice {
                irap: false,
                first: true
            }
        );
        assert_eq!(
            classify(false, &[0x41, 0x05]),
            NalKind::Slice {
                irap: false,
                first: false
            }
        );
        assert_eq!(classify(true, HEVC_VPS), NalKind::Vps);
        assert_eq!(classify(true, HEVC_SPS), NalKind::Sps);
        assert_eq!(classify(true, HEVC_PPS), NalKind::Pps);
        assert_eq!(classify(true, &[0x46, 0x01, 0x10]), NalKind::Aud);
        assert_eq!(classify(true, &[0x4e, 0x01, 0x05]), NalKind::PrefixSei);
        assert_eq!(
            classify(true, HEVC_IDR),
            NalKind::Slice {
                irap: true,
                first: true
            }
        );
        assert_eq!(
            classify(true, HEVC_P),
            NalKind::Slice {
                irap: false,
                first: true
            }
        );
        assert_eq!(classify(true, &[]), NalKind::Other);
    }

    #[test]
    fn extracts_h264_parameter_sets() {
        let header = annexb(&[(H264_SPS, 4), (H264_PPS, 4)]);
        let mut p = ParamSets::default();
        assert!(!p.is_complete(false));
        assert!(p.update_from_stream(false, &header));
        assert!(p.is_complete(false));
        assert_eq!((p.sps.as_slice(), p.pps.as_slice()), (H264_SPS, H264_PPS));
        assert!(p.vps.is_empty());
        // Same sets again: no change. A different SPS: change.
        assert!(!p.update_from_stream(false, &header));
        let other = annexb(&[(&[0x67, 0x64, 0x00, 0x1f, 0xac], 3)]);
        assert!(p.update_from_stream(false, &other));
        assert_eq!(p.pps, H264_PPS);
    }

    #[test]
    fn extracts_hevc_parameter_sets() {
        let header = annexb(&[(HEVC_VPS, 4), (HEVC_SPS, 4), (HEVC_PPS, 3)]);
        let mut p = ParamSets::default();
        assert!(p.update_from_stream(true, &annexb(&[(HEVC_SPS, 4), (HEVC_PPS, 4)])));
        assert!(!p.is_complete(true), "HEVC needs a VPS");
        assert!(p.update_from_stream(true, &header));
        assert!(p.is_complete(true));
        assert_eq!(p.vps, HEVC_VPS);
        assert_eq!(p.sps, HEVC_SPS);
        assert_eq!(p.pps, HEVC_PPS);
    }

    #[test]
    fn converts_idr_au_and_diverts_parameter_sets() {
        let sei: &[u8] = &[0x06, 0x05, 0x01, 0xaa, 0x80];
        let au = annexb(&[
            (&[0x09, 0x10], 4),
            (H264_SPS, 4),
            (H264_PPS, 4),
            (sei, 3),
            (H264_IDR, 3),
        ]);
        let mut p = ParamSets::default();
        let mut out = Vec::new();
        let info = convert_au(false, &au, &mut p, &mut out);
        assert_eq!(
            info,
            AuInfo {
                irap: true,
                slices: 1,
                params_changed: true
            }
        );
        assert!(p.is_complete(false));
        let mut want = Vec::new();
        for nal in [sei, H264_IDR] {
            want.extend((nal.len() as u32).to_be_bytes());
            want.extend(nal);
        }
        assert_eq!(out, want);

        // Second pass with the same sets: nothing changed, buffer reused without growing.
        let (ptr, cap) = (out.as_ptr(), out.capacity());
        let info = convert_au(false, &au, &mut p, &mut out);
        assert!(!info.params_changed);
        assert_eq!((out.as_ptr(), out.capacity()), (ptr, cap));
        assert_eq!(out, want);
    }

    #[test]
    fn converts_hevc_multi_slice_p_frame() {
        let slice2: &[u8] = &[0x02, 0x01, 0x50, 0x09];
        let au = annexb(&[(&[0x46, 0x01, 0x10], 4), (HEVC_P, 4), (slice2, 3)]);
        let mut p = ParamSets::default();
        let mut out = Vec::new();
        let info = convert_au(true, &au, &mut p, &mut out);
        assert_eq!(
            info,
            AuInfo {
                irap: false,
                slices: 2,
                params_changed: false
            }
        );
        assert_eq!(out.len(), 4 + HEVC_P.len() + 4 + slice2.len());
        assert_eq!(&out[..4], &[0, 0, 0, 4]);
    }

    #[test]
    fn splits_access_units() {
        let aud: &[u8] = &[0x46, 0x01, 0x10];
        let idr2: &[u8] = &[0x26, 0x01, 0x2f, 0x08]; // second slice segment of the IDR
        let au0 = annexb(&[
            (aud, 4),
            (HEVC_VPS, 4),
            (HEVC_SPS, 4),
            (HEVC_PPS, 4),
            (HEVC_IDR, 4),
            (idr2, 3),
        ]);
        let au1 = annexb(&[(aud, 4), (HEVC_P, 4)]);
        let au2 = annexb(&[(HEVC_P, 4)]); // no AUD: boundary from first_slice_segment_in_pic_flag
        let stream = [au0.clone(), au1.clone(), au2.clone()].concat();
        let got: Vec<_> = access_units(true, &stream).collect();
        assert_eq!(got, [&au0[..], &au1[..], &au2[..]]);
        assert_eq!(access_units(true, &[]).count(), 0);
        // Parameter sets with no picture are not an access unit.
        assert_eq!(access_units(true, &annexb(&[(HEVC_VPS, 4)])).count(), 0);

        let h0 = annexb(&[(H264_SPS, 4), (H264_PPS, 4), (H264_IDR, 4)]);
        let h1 = annexb(&[(H264_P, 4)]);
        let stream = [h0.clone(), h1.clone(), h1.clone()].concat();
        let got: Vec<_> = access_units(false, &stream).collect();
        assert_eq!(got, [&h0[..], &h1[..], &h1[..]]);
    }
}
