//! A short look-ahead at a frame boundary. The assembler still owns all
//! same-frame ordering, FEC, loss accounting and IDR decisions.
use super::{AvHeader, FrameAssembler, FrameAssemblerConfig, FrameEvent, PacketStats};

const WAIT_US: u64 = 1_500;
const LIMIT: usize = 4;

struct Unit {
    at: u64,
    header: AvHeader,
    data: Vec<u8>,
}

pub(super) struct Video {
    inner: FrameAssembler,
    pending: [Unit; LIMIT],
    len: usize,
    reordered: u64,
}

impl Video {
    pub(super) fn new(cfg: FrameAssemblerConfig) -> Self {
        Self {
            inner: FrameAssembler::new(cfg),
            pending: std::array::from_fn(|_| Unit {
                at: 0,
                header: AvHeader::default(),
                data: Vec::with_capacity(cfg.max_unit_size),
            }),
            len: 0,
            reordered: 0,
        }
    }

    pub(super) fn skipped(&self) -> u64 {
        self.inner.stats.frames_skipped_waiting_idr
    }

    pub(super) fn take_reordered(&mut self) -> u64 {
        std::mem::take(&mut self.reordered)
    }

    pub(super) fn next_deadline(&self) -> Option<u64> {
        let deadline = self.inner.next_deadline()?;
        Some(if self.len == 0 {
            deadline
        } else {
            deadline.min(self.pending[0].at.saturating_add(WAIT_US))
        })
    }

    fn drain(&mut self, loss: &mut PacketStats, sink: &mut impl FnMut(FrameEvent<'_>)) {
        // Preserve original arrival times even if the timer fires late.
        for u in &self.pending[..self.len] {
            self.inner.push(u.at, &u.header, &u.data, loss, sink);
        }
        self.len = 0;
    }

    pub(super) fn poll(
        &mut self,
        now: u64,
        loss: &mut PacketStats,
        sink: &mut impl FnMut(FrameEvent<'_>),
    ) {
        if self.len != 0 && self.next_deadline().is_some_and(|d| now >= d) {
            self.drain(loss, sink);
        }
        self.inner.poll(now, sink);
    }

    pub(super) fn push(
        &mut self,
        now: u64,
        h: &AvHeader,
        data: &[u8],
        loss: &mut PacketStats,
        sink: &mut impl FnMut(FrameEvent<'_>),
    ) {
        if self.len != 0 {
            self.poll(now, loss, sink);
        }
        if self.inner.can_reorder_before(h) {
            // Retransmitted units must not consume the entire look-ahead.
            if self.pending[..self.len]
                .iter()
                .any(|u| u.header.unit_index == h.unit_index && u.data == data)
            {
                return;
            }
            if self.len < LIMIT
                && data.len() <= self.pending[self.len].data.capacity()
                && self.inner.next_deadline().is_some_and(|d| now < d)
            {
                let slot = &mut self.pending[self.len];
                slot.at = now;
                slot.header = *h;
                slot.data.clear();
                slot.data.extend_from_slice(data);
                self.len += 1;
                return;
            }
            self.drain(loss, sink);
        } else if self.len != 0 {
            let next = self.pending[0].header.frame_index;
            if crate::proto::packet::seq16_lt(h.frame_index, next.wrapping_sub(1)) {
                return;
            }
            if h.frame_index == next.wrapping_sub(1) {
                let before = self.inner.stats.frames_emitted;
                self.inner.push(now, h, data, loss, sink);
                self.reordered += self.inner.stats.frames_emitted - before;
                if self.inner.next_deadline().is_none() {
                    self.drain(loss, sink);
                }
                return;
            }
            // Do not let a third frame overtake the stored units.
            self.drain(loss, sink);
        }
        self.inner.push(now, h, data, loss, sink);
    }
}
