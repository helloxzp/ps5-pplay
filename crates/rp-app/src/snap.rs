//! Window sizes that snap to the picture's 16:9 while the person resizes.

/// How near 16:9 a window must come, in points of the side that follows, to snap.
pub const RANGE: f64 = 24.0;

/// `proposed` (width, height) at 16:9 when within [`RANGE`] of it. The side the person moves
/// leads (the one that changed more from `start`, the size before the drag); the other follows.
///
/// Never wider than 16:9: the picture always spans the window's width, so a window may show
/// bars above and below but never at the sides. Past it, the follower is held to 16:9.
pub fn snapped(proposed: (f64, f64), start: (f64, f64)) -> (f64, f64) {
    let (w, h) = proposed;
    if (w - start.0).abs() >= (h - start.1).abs() {
        let fit = (w * 9.0 / 16.0).round();
        if (fit - h).abs() <= RANGE || h < fit { (w, fit) } else { proposed }
    } else {
        let fit = (h * 16.0 / 9.0).round();
        if (fit - w).abs() <= RANGE || w > fit { (fit, h) } else { proposed }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn near_16_9_snaps_by_the_side_that_moves_and_far_does_not() {
        // Dragging the right edge: the height follows the width.
        assert_eq!(snapped((1300.0, 720.0), (1280.0, 720.0)), (1300.0, 731.0));
        // Dragging the bottom edge: the width follows the height.
        assert_eq!(snapped((1280.0, 730.0), (1280.0, 720.0)), (1298.0, 730.0));
        // Well away from it, taller: as asked (bars above and below).
        assert_eq!(snapped((1280.0, 900.0), (1280.0, 720.0)), (1280.0, 900.0));
        // Wider than 16:9 is never kept: the follower holds the picture across the width.
        assert_eq!(snapped((1600.0, 720.0), (1280.0, 720.0)), (1600.0, 900.0));
        assert_eq!(snapped((1280.0, 600.0), (1280.0, 720.0)), (1067.0, 600.0));
        // A corner dragged mostly right: against the drag's start the width keeps leading, even
        // where the last snap moved the height more than the pointer moved the width.
        assert_eq!(snapped((1301.0, 724.0), (1280.0, 720.0)), (1301.0, 732.0));
    }
}
