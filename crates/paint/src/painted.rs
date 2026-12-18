use crate::atlas::points_of;
use kurbo::{Affine, BezPath, PathEl, Rect, Shape};
use peniko::color::Srgb;
use peniko::{Blob, Extend, Fill, Gradient, GradientKind};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use tiny_skia::{
    Color, FillRule, GradientStop, LinearGradient, Paint, PathBuilder, Pixmap, Point,
    RadialGradient, Shader, SpreadMode, SweepGradient, Transform,
};

pub const LARGEST: f64 = 1024.0;
const MOST_BYTES: usize = 32 << 20;

#[derive(Clone)]
pub struct Painted {
    pub picture: Blob<u8>,
    pub width: u32,
    pub height: u32,
    /// From the whole pixel the path's transform puts it at.
    pub area: Rect,
}

#[derive(Default)]
pub struct PaintedPaths {
    kept: HashMap<u64, Option<Painted>>,
    bytes: usize,
}

impl PaintedPaths {
    /// `brush` takes the gradient to the screen.
    pub fn get(
        &mut self,
        path: &BezPath,
        rule: Fill,
        transform: Affine,
        gradient: &Gradient,
        brush: Affine,
    ) -> Option<Painted> {
        let at = Affine::translate(-transform.translation().floor());
        let (local, brush) = (at * transform, at * brush);
        let key = key_of(path, rule, local, gradient, brush);
        if let Some(painted) = self.kept.get(&key) {
            return painted.clone();
        }
        let painted = paint(path, rule, local, gradient, brush);
        let size = painted.as_ref().map_or(0, |p| p.picture.len());
        if self.bytes + size > MOST_BYTES {
            self.kept.clear();
            self.bytes = 0;
        }
        self.bytes += size;
        self.kept.insert(key, painted.clone());
        painted
    }
}

fn key_of(path: &BezPath, rule: Fill, local: Affine, gradient: &Gradient, brush: Affine) -> u64 {
    let mut hasher = DefaultHasher::new();
    for el in path.elements() {
        std::mem::discriminant(el).hash(&mut hasher);
        let (points, n) = points_of(el);
        for p in &points[..n] {
            (p.x.to_bits(), p.y.to_bits()).hash(&mut hasher);
        }
    }
    for v in local.as_coeffs().into_iter().chain(brush.as_coeffs()) {
        ((v * 256.0) as i64).hash(&mut hasher);
    }
    (rule == Fill::NonZero, gradient.extend as u8).hash(&mut hasher);
    let numbers = match &gradient.kind {
        GradientKind::Linear(l) => vec![0.0, l.start.x, l.start.y, l.end.x, l.end.y],
        GradientKind::Radial(r) => vec![
            1.0,
            r.start_center.x,
            r.start_center.y,
            r.start_radius as f64,
            r.end_center.x,
            r.end_center.y,
            r.end_radius as f64,
        ],
        GradientKind::Sweep(s) => vec![
            2.0,
            s.center.x,
            s.center.y,
            s.start_angle as f64,
            s.end_angle as f64,
        ],
    };
    for v in numbers {
        v.to_bits().hash(&mut hasher);
    }
    for stop in gradient.stops.iter() {
        stop.offset.to_bits().hash(&mut hasher);
        stop.color.components.map(f32::to_bits).hash(&mut hasher);
    }
    hasher.finish()
}

fn paint(
    path: &BezPath,
    rule: Fill,
    local: Affine,
    gradient: &Gradient,
    brush: Affine,
) -> Option<Painted> {
    let area = local.transform_rect_bbox(path.bounding_box()).expand();
    let to_picture = Affine::translate(-area.origin().to_vec2());
    let mut builder = PathBuilder::new();
    let point = |p: kurbo::Point| {
        let p = to_picture * local * p;
        (p.x as f32, p.y as f32)
    };
    for el in path.elements() {
        match *el {
            PathEl::MoveTo(p) => {
                let (x, y) = point(p);
                builder.move_to(x, y);
            }
            PathEl::LineTo(p) => {
                let (x, y) = point(p);
                builder.line_to(x, y);
            }
            PathEl::QuadTo(a, b) => {
                let ((ax, ay), (x, y)) = (point(a), point(b));
                builder.quad_to(ax, ay, x, y);
            }
            PathEl::CurveTo(a, b, c) => {
                let ((ax, ay), (bx, by), (x, y)) = (point(a), point(b), point(c));
                builder.cubic_to(ax, ay, bx, by, x, y);
            }
            PathEl::ClosePath => builder.close(),
        }
    }
    let shape = builder.finish()?;
    let paint = Paint {
        shader: shader_of(gradient, to_picture * brush)?,
        anti_alias: true,
        ..Default::default()
    };
    let (width, height) = (area.width() as u32, area.height() as u32);
    let mut pixmap = Pixmap::new(width, height)?;
    let rule = match rule {
        Fill::NonZero => FillRule::Winding,
        Fill::EvenOdd => FillRule::EvenOdd,
    };
    pixmap.fill_path(&shape, &paint, rule, Transform::identity(), None);
    let picture: Vec<u8> = pixmap
        .pixels()
        .iter()
        .flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect();
    Some(Painted {
        picture: picture.into(),
        width,
        height,
        area,
    })
}

fn shader_of(gradient: &Gradient, brush: Affine) -> Option<Shader<'static>> {
    let [a, b, c, d, e, f] = brush.as_coeffs().map(|v| v as f32);
    let transform = Transform::from_row(a, b, c, d, e, f);
    let stops = gradient
        .stops
        .iter()
        .map(|s| {
            let [r, g, b, a] = s
                .color
                .to_alpha_color::<Srgb>()
                .components
                .map(|v| v.clamp(0.0, 1.0));
            GradientStop::new(
                s.offset,
                Color::from_rgba(r, g, b, a).unwrap_or(Color::TRANSPARENT),
            )
        })
        .collect();
    let spread = match gradient.extend {
        Extend::Pad => SpreadMode::Pad,
        Extend::Repeat => SpreadMode::Repeat,
        Extend::Reflect => SpreadMode::Reflect,
    };
    let at = |p: kurbo::Point| Point::from_xy(p.x as f32, p.y as f32);
    match &gradient.kind {
        GradientKind::Linear(line) => {
            LinearGradient::new(at(line.start), at(line.end), stops, spread, transform)
        }
        GradientKind::Radial(circle) => RadialGradient::new(
            at(circle.start_center),
            circle.start_radius.max(0.0),
            at(circle.end_center),
            circle.end_radius.max(0.0),
            stops,
            spread,
            transform,
        ),
        GradientKind::Sweep(sweep) => SweepGradient::new(
            at(sweep.center),
            sweep.start_angle.to_degrees(),
            sweep.end_angle.to_degrees(),
            stops,
            spread,
            transform,
        ),
    }
}
