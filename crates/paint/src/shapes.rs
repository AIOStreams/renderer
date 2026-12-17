//! Recognises the rounded boxes that most paths are, which the shader draws without a mask.
use kurbo::{Affine, PathEl, Point, Rect, Shape};

/// A box in device pixels and its corners' radii, clockwise from the top left.
pub type Rounded = (Rect, [f32; 4]);

const MOST_POINTS: usize = 18;

pub fn scale_of(t: &Affine) -> f64 {
    let c = t.as_coeffs();
    (length(c[0], c[1]) + length(c[2], c[3])) / 2.0
}

fn length(x: f64, y: f64) -> f64 {
    (x * x + y * y).sqrt()
}

pub fn is_upright(t: &Affine) -> bool {
    let c = t.as_coeffs();
    c[1].abs() < 1e-6 && c[2].abs() < 1e-6
}

pub fn rounded(shape: &impl Shape, t: Affine) -> Option<Rounded> {
    if !is_upright(&t) {
        return None;
    }
    if let Some(r) = shape.as_rect() {
        return Some((t.transform_rect_bbox(r), [0.0; 4]));
    }
    if let Some(r) = shape.as_rounded_rect() {
        let (radii, k) = (r.radii(), scale_of(&t));
        let corners = [
            radii.top_left,
            radii.top_right,
            radii.bottom_right,
            radii.bottom_left,
        ];
        let corners = corners.map(|radius| (radius * k) as f32);
        return Some((t.transform_rect_bbox(r.rect()), corners));
    }
    if let Some(path) = shape.as_path_slice() {
        return rounded_outline(path, t);
    }
    // So rough that each corner is one curve. Only where the curves end matters.
    rounded_outline(shape.to_path(1e3).elements(), t)
}

/// A path of one outline whose every point sits on the edges of the box around it.
pub fn rounded_outline(path: &[PathEl], t: Affine) -> Option<Rounded> {
    let outlines = path
        .iter()
        .filter(|e| matches!(e, PathEl::MoveTo(_)))
        .count();
    if path.len() > MOST_POINTS || outlines != 1 {
        return None;
    }
    let mut points = [Point::ZERO; MOST_POINTS];
    let mut n = 0;
    for el in path {
        points[n] = match *el {
            PathEl::MoveTo(p) | PathEl::LineTo(p) | PathEl::CurveTo(_, _, p) => p,
            PathEl::QuadTo(..) => return None,
            PathEl::ClosePath => continue,
        };
        n += 1;
    }
    let points = &points[..n];
    let first = *points.first()?;
    let b = points
        .iter()
        .fold(Rect::from_points(first, first), |b, p| b.union_pt(*p));
    let near = |a: f64, b: f64| (a - b).abs() < 1e-3;
    // A corner's curve stops where the edge is first touched from that end.
    let mut radii = [b.width().min(b.height()); 4];
    for p in points {
        let (top, bottom) = (near(p.y, b.y0), near(p.y, b.y1));
        for (touches, from, corner) in [
            (top, p.x - b.x0, 0),
            (top, b.x1 - p.x, 1),
            (bottom, b.x1 - p.x, 2),
            (bottom, p.x - b.x0, 3),
        ] {
            if touches {
                radii[corner] = f64::min(radii[corner], from);
            }
        }
        if !top && !bottom && !near(p.x, b.x0) && !near(p.x, b.x1) {
            return None;
        }
    }
    // An outline that doubles back on itself touches the same points but holds nothing.
    let twice: f64 = (0..n)
        .map(|i| points[i].to_vec2().cross(points[(i + 1) % n].to_vec2()))
        .sum();
    let expected = b.area() - radii.iter().map(|r| r * r / 2.0).sum::<f64>();
    if ((twice / 2.0).abs() - expected).abs() > expected * 0.02 {
        return None;
    }
    // Straight lines can cut corners as well, as an arrow's do.
    let curves = path
        .iter()
        .filter(|e| matches!(e, PathEl::CurveTo(..)))
        .count();
    if radii.iter().filter(|r| **r > 1e-3).count() > curves {
        return None;
    }
    let k = scale_of(&t);
    Some((t.transform_rect_bbox(b), radii.map(|r| (r * k) as f32)))
}

/// Whether stroking the path draws a whole outline.
pub fn is_closed(path: &[PathEl]) -> bool {
    let end = |el: &PathEl| match *el {
        PathEl::MoveTo(p) | PathEl::LineTo(p) | PathEl::QuadTo(_, p) | PathEl::CurveTo(_, _, p) => {
            Some(p)
        }
        PathEl::ClosePath => None,
    };
    match (path.first().and_then(end), path.last().and_then(end)) {
        (Some(a), Some(b)) => a.distance(b) < 1e-3,
        _ => true,
    }
}

/// How far a box's corners stick out of a rounded one, all four together.
pub fn overhang(area: Rect, (rect, radii): &Rounded) -> f64 {
    let corners = [
        (area.x0 - rect.x0, area.y0 - rect.y0),
        (rect.x1 - area.x1, area.y0 - rect.y0),
        (rect.x1 - area.x1, rect.y1 - area.y1),
        (area.x0 - rect.x0, rect.y1 - area.y1),
    ];
    corners
        .iter()
        .zip(radii)
        .map(|((x, y), radius)| {
            let r = *radius as f64;
            (length((r - x).max(0.0), (r - y).max(0.0)) - r).max(0.0)
        })
        .sum()
}
