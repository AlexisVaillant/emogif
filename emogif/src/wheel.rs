//! Wheel geometry, in DIPs (pixels at 96 DPI, then multiplied by the
//! display scale).

use std::f32::consts::{PI, TAU};

/// Outer radius of the sectors.
pub const R_OUT: f32 = 150.0;
/// Inner radius: nothing is selected inside it (dead zone in the center).
pub const R_IN: f32 = 54.0;
/// Gap between two sectors.
pub const GAP: f32 = 4.0;

/// GIF ring: square thumbnails laid out in an arc around the hovered
/// emotion, outside the wheel.
pub const THUMB: f32 = 76.0;
/// Zoom factor of the hovered thumbnail.
pub const THUMB_ZOOM: f32 = 1.25;
/// Radius of the thumbnail centers.
pub const RING_R: f32 = R_OUT + 24.0 + THUMB / 2.0;
/// Angle taken by one thumbnail (including its spacing).
pub const SLOT: f32 = (THUMB + 20.0) / RING_R;
/// Beyond this radius, the pointer selects a GIF of the active emotion.
pub const SUB_R: f32 = R_OUT + 4.0;
/// Window side: the farthest zoomed thumbnail must fit, corners
/// included.
pub const SIZE: f32 = 2.0 * (RING_R + THUMB * THUMB_ZOOM * 0.68 + 10.0);

fn step(n: usize) -> f32 {
    TAU / n as f32
}

/// Center angle of sector `i` (radians; 0 = right, clockwise on screen
/// since y points down). Sector 0 is at the top.
pub fn mid_angle(n: usize, i: usize) -> f32 {
    -PI / 2.0 + i as f32 * step(n)
}

/// Start and end angles of sector `i`.
pub fn span(n: usize, i: usize) -> (f32, f32) {
    let m = mid_angle(n, i);
    (m - step(n) / 2.0, m + step(n) / 2.0)
}

/// Sector pointed at by the vector (dx, dy) from the center, in DIPs.
pub fn hit(n: usize, dx: f32, dy: f32) -> Option<usize> {
    if n == 0 || dx.hypot(dy) < R_IN {
        return None;
    }
    let rel = (dy.atan2(dx) + PI / 2.0 + step(n) / 2.0).rem_euclid(TAU);
    Some(((rel / step(n)) as usize).min(n - 1))
}

/// Offset (in slots) of GIF `i` from the emotion's direction. The first GIF
/// is on the axis (fastest gesture: straight out), then they alternate right
/// and left: 0, +1, -1, +2, -2...
pub fn slot_offset(i: usize) -> i32 {
    if i == 0 {
        0
    } else if i % 2 == 1 {
        i.div_ceil(2) as i32
    } else {
        -((i / 2) as i32)
    }
}

/// Angle of the center of thumbnail `i` around the emotion at angle `mid`.
pub fn slot_angle(mid: f32, i: usize) -> f32 {
    mid + slot_offset(i) as f32 * SLOT
}

/// Extreme offsets taken by `n` GIFs.
pub fn slot_range(n: usize) -> (i32, i32) {
    (-((n.saturating_sub(1) / 2) as i32), (n / 2) as i32)
}

/// GIF pointed at (out of `n`) at angle `angle`, around the emotion at angle
/// `mid`. Past the ends of the arc, the GIF at that end is kept: forgiving.
pub fn hit_slot(n: usize, mid: f32, angle: f32) -> usize {
    let diff = (angle - mid + PI).rem_euclid(TAU) - PI;
    let (lo, hi) = slot_range(n);
    let off = ((diff / SLOT).round() as i32).clamp(lo, hi);
    match off {
        0 => 0,
        o if o > 0 => (2 * o - 1) as usize,
        o => (-2 * o) as usize,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots_alternate_around_axis() {
        let offs: Vec<i32> = (0..8).map(slot_offset).collect();
        assert_eq!(offs, [0, 1, -1, 2, -2, 3, -3, 4]);
        assert_eq!(slot_range(1), (0, 0));
        assert_eq!(slot_range(2), (0, 1));
        assert_eq!(slot_range(8), (-3, 4));
        for n in 1..=8 {
            for i in 0..n {
                assert_eq!(hit_slot(n, 1.0, slot_angle(1.0, i)), i, "n={n} i={i}");
            }
        }
        // Past the arc: the GIF at that end.
        assert_eq!(hit_slot(3, 0.0, 2.5), 1);
        assert_eq!(hit_slot(3, 0.0, -2.5), 2);
        // Around ±π (emotion on the left).
        assert_eq!(hit_slot(3, PI, -PI + 0.01), 0);
    }

    #[test]
    fn hits_sectors() {
        assert_eq!(hit(8, 0.0, -100.0), Some(0)); // top
        assert_eq!(hit(8, 100.0, 0.0), Some(2)); // right
        assert_eq!(hit(8, 0.0, 100.0), Some(4)); // bottom
        assert_eq!(hit(8, -100.0, 0.0), Some(6)); // left
        assert_eq!(hit(8, -70.0, -70.0), Some(7)); // top-left
        assert_eq!(hit(8, 10.0, 10.0), None); // dead zone
        assert_eq!(hit(4, 0.0, -100.0), Some(0));
        assert_eq!(hit(1, 50.0, 80.0), Some(0));
        assert_eq!(hit(0, 0.0, -100.0), None);
    }
}
