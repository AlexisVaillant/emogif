//! Géométrie de la roue, en DIP (pixels à 96 ppp, multipliés ensuite par
//! l'échelle de l'écran).

use std::f32::consts::{PI, TAU};

/// Rayon extérieur des parts.
pub const R_OUT: f32 = 150.0;
/// Rayon intérieur : en deçà, aucune sélection (zone morte du centre).
pub const R_IN: f32 = 54.0;
/// Écart entre deux parts.
pub const GAP: f32 = 4.0;

/// Couronne de GIFs : miniatures carrées posées en arc autour de l'émotion
/// survolée, à l'extérieur de la roue.
pub const THUMB: f32 = 76.0;
/// Agrandissement de la miniature survolée.
pub const THUMB_ZOOM: f32 = 1.25;
/// Rayon des centres des miniatures.
pub const RING_R: f32 = R_OUT + 24.0 + THUMB / 2.0;
/// Angle occupé par une miniature (et son espacement).
pub const SLOT: f32 = (THUMB + 20.0) / RING_R;
/// Au-delà de ce rayon, on choisit un GIF de l'émotion active.
pub const SUB_R: f32 = R_OUT + 4.0;
/// Côté de la fenêtre : la miniature agrandie la plus éloignée doit tenir,
/// coins compris.
pub const SIZE: f32 = 2.0 * (RING_R + THUMB * THUMB_ZOOM * 0.68 + 10.0);

fn step(n: usize) -> f32 {
    TAU / n as f32
}

/// Angle central de la part `i` (radians ; 0 = droite, sens horaire à
/// l'écran puisque y descend). La part 0 est en haut.
pub fn mid_angle(n: usize, i: usize) -> f32 {
    -PI / 2.0 + i as f32 * step(n)
}

/// Angles de début et de fin de la part `i`.
pub fn span(n: usize, i: usize) -> (f32, f32) {
    let m = mid_angle(n, i);
    (m - step(n) / 2.0, m + step(n) / 2.0)
}

/// Part visée par le vecteur (dx, dy) depuis le centre, en DIP.
pub fn hit(n: usize, dx: f32, dy: f32) -> Option<usize> {
    if n == 0 || dx.hypot(dy) < R_IN {
        return None;
    }
    let rel = (dy.atan2(dx) + PI / 2.0 + step(n) / 2.0).rem_euclid(TAU);
    Some(((rel / step(n)) as usize).min(n - 1))
}

/// Décalage (en nombre de cases) du GIF `i` par rapport à la direction de
/// l'émotion. Le 1er GIF est dans l'axe (geste le plus rapide : tout droit),
/// puis on alterne à droite et à gauche : 0, +1, -1, +2, -2...
pub fn slot_offset(i: usize) -> i32 {
    if i == 0 {
        0
    } else if i % 2 == 1 {
        i.div_ceil(2) as i32
    } else {
        -((i / 2) as i32)
    }
}

/// Angle du centre de la miniature `i` autour de l'émotion d'angle `mid`.
pub fn slot_angle(mid: f32, i: usize) -> f32 {
    mid + slot_offset(i) as f32 * SLOT
}

/// Décalages extrêmes occupés par `n` GIFs.
pub fn slot_range(n: usize) -> (i32, i32) {
    (-((n.saturating_sub(1) / 2) as i32), (n / 2) as i32)
}

/// GIF visé (parmi `n`) à l'angle `angle`, autour de l'émotion d'angle `mid`.
/// Au-delà des extrémités de l'arc, on garde le GIF du bout : tolérant.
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
        // Au-delà de l'arc : le GIF du bout.
        assert_eq!(hit_slot(3, 0.0, 2.5), 1);
        assert_eq!(hit_slot(3, 0.0, -2.5), 2);
        // Autour de ±π (émotion à gauche).
        assert_eq!(hit_slot(3, PI, -PI + 0.01), 0);
    }

    #[test]
    fn hits_sectors() {
        assert_eq!(hit(8, 0.0, -100.0), Some(0)); // haut
        assert_eq!(hit(8, 100.0, 0.0), Some(2)); // droite
        assert_eq!(hit(8, 0.0, 100.0), Some(4)); // bas
        assert_eq!(hit(8, -100.0, 0.0), Some(6)); // gauche
        assert_eq!(hit(8, -70.0, -70.0), Some(7)); // haut-gauche
        assert_eq!(hit(8, 10.0, 10.0), None); // zone morte
        assert_eq!(hit(4, 0.0, -100.0), Some(0));
        assert_eq!(hit(1, 50.0, 80.0), Some(0));
        assert_eq!(hit(0, 0.0, -100.0), None);
    }
}
