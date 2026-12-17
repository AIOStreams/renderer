//! How rounded boxes cut quads, which have two places for them.
use crate::drawing::{MASK, Rounds, SHADOW, UNCLIPPED};
use crate::shapes::{Rounded, overhang};
use kurbo::Rect;
use std::f32::consts::SQRT_2;

pub fn centre(r: Rect) -> [f32; 4] {
    let c = r.center();
    [c.x, c.y, r.width() / 2.0, r.height() / 2.0].map(|v| v as f32)
}

pub fn placed(round: Option<Rounded>) -> ([f32; 4], [f32; 4]) {
    round.map_or(
        ([0.0, 0.0, UNCLIPPED, UNCLIPPED], [0.0; 4]),
        |(rect, radii)| (centre(rect), radii),
    )
}

pub fn box_of([x, y, half_width, half_height]: [f32; 4]) -> Rect {
    let size = (half_width as f64 * 2.0, half_height as f64 * 2.0);
    Rect::from_center_size((x as f64, y as f64), size)
}

/// Those of the rounded boxes that cut something off a box's corners, the one that cuts the most first.
pub fn tightest(area: Rect, rounds: impl IntoIterator<Item = Option<Rounded>>) -> Rounds {
    let mut kept = [None; 2];
    let mut by = [0.05; 2];
    for round in rounds.into_iter().flatten() {
        let cut = overhang(area, &round);
        if cut > by[0] {
            (kept, by) = ([Some(round), kept[0]], [cut, by[0]]);
        } else if cut > by[1] {
            (kept[1], by[1]) = (Some(round), cut);
        }
    }
    kept
}

/// Whether its clip is the box that casts it.
pub fn is_hollow(kind: f32, blur: [f32; 2]) -> bool {
    kind == SHADOW && blur[1] > -0.5
}

pub fn is_within((rect, radii): &Rounded, outer: &Rounded) -> bool {
    let rounding: f32 = radii.iter().map(|r| r * (SQRT_2 - 1.0)).sum();
    outer.0.union(*rect) == outer.0 && overhang(*rect, outer) <= rounding as f64 + 0.1
}

/// Gives the rounded boxes that cut a quad the two places it has for them: its clip, and its own shape
/// when that is a box without corners that fills all there is to see. A ring has only its shape.
pub fn fit(
    kind: f32,
    blur: [f32; 2],
    shape: Rounded,
    area: Rect,
    [first, second]: Rounds,
) -> (Rounded, Option<Rounded>) {
    let is_shaped = kind != MASK && kind != SHADOW;
    let is_ring = is_hollow(kind, blur) && blur == [0.0; 2];
    match first {
        Some(round) if is_ring && is_within(&round, &shape) => (round, None),
        Some(round) if second.is_some() && is_shaped && shape.1 == [0.0; 4] => {
            let seen = area.intersect(round.0).inflate(-0.5, -0.5);
            if shape.0.union(seen) == shape.0 {
                (round, second)
            } else {
                (shape, first)
            }
        }
        _ => (shape, first),
    }
}
