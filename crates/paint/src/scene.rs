use crate::atlas::{Atlas, Drawn};
use crate::painter::Hole;
use crate::pictures::{blurred_id, id_of};
use crate::ramps::Ramps;
use crate::shapes::{Rounded, is_closed, is_upright, rounded, rounded_outline, scale_of};
use anyrender::filters::FilterEffect;
use anyrender::{
    AntiAliasing, BoxShadowKind, Filter, Glyph, GlyphPixelSnap, MaskMode, NonUniformRoundedRect,
    NormalizedCoord, Paint, PaintRef, PaintScene, RenderContext,
};
use kurbo::{Affine, BezPath, PathEl, Point, Rect, Shape, Stroke, Vec2};
use peniko::color::Srgb;
use peniko::{
    BlendMode, Color, Compose, Fill, FontData, Gradient, GradientKind, ImageBrushRef, StyleRef,
};
use std::collections::HashMap;
use std::sync::Arc;

// Matched by shaders/quad.frag.
const FILL: f32 = 0.0;
const MASK: f32 = 1.0;
const PICTURE: f32 = 2.0;
const SHADOW: f32 = 3.0;
const RADIAL: f32 = 4.0;

/// The half size that stands for no clip at all.
const UNCLIPPED: f32 = 1e6;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Vertex {
    pub pos: [f32; 2],
    pub uv: [f32; 2],
    pub color: [u8; 4],
    pub kind: f32,
    /// A shadow's standard deviation, and 1 for one cast inside, 0 outside, -1 for both. A radial gradient's
    /// row in the ramps.
    pub blur: [f32; 2],
    /// Boxes are their centre and half their size.
    pub shape: [f32; 4],
    pub radii: [f32; 4],
    /// The rounded box it is clipped to, or that casts the shadow.
    pub clip: [f32; 4],
    pub clip_radii: [f32; 4],
}

/// `x * a + y * b + c` picks the texel in the ramp's row. Row 0 is no mask.
#[derive(Clone, Copy, PartialEq, Default)]
pub struct MaskGradient {
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub row: u16,
}

pub const MASKS: usize = 3;

#[derive(Clone, Copy, PartialEq)]
pub struct Batch {
    pub picture: Option<u64>,
    pub masks: [MaskGradient; MASKS],
    /// One large picture without corners, which a lighter program draws.
    pub plain: bool,
    pub first: u32,
    pub count: u32,
}

#[derive(Clone, Copy)]
struct Quad {
    picture: Option<u64>,
    masks: [MaskGradient; MASKS],
}

#[derive(Clone)]
pub struct PictureUse {
    pub data: peniko::Blob<u8>,
    pub width: u32,
    pub height: u32,
    /// The whole picture's size on screen where it is drawn largest.
    pub drawn: (u32, u32),
    pub blur: f32,
}

/// What carries over from one frame to the next.
#[derive(Default)]
pub struct Memory {
    pub atlas: Atlas,
    pub ramps: Ramps,
    groups: HashMap<u64, Group>,
    frame: u64,
}

impl Memory {
    const GROUP_LIFE: u64 = 1024;

    pub fn next_frame(&mut self) {
        self.frame += 1;
        if self.frame.is_multiple_of(256) {
            let frame = self.frame;
            self.groups.retain(|_, g| g.used + Self::GROUP_LIFE > frame);
        }
    }

    /// Forgets everything placed in a texture, for the frame to be painted again with only what it needs.
    pub fn start_over(&mut self) {
        self.atlas.clear();
        self.ramps = Ramps::default();
        self.groups.clear();
    }
}

/// A group's quads as first drawn, unclipped, and where its parent was then.
struct Group {
    version: u64,
    linear: [f64; 4],
    at: (f64, f64),
    vertices: Vec<Vertex>,
    quads: Vec<Quad>,
    pictures: Vec<(u64, PictureUse)>,
    used: u64,
}

struct Recording {
    id: u64,
    version: u64,
    transform: Affine,
    first: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum LayerKind {
    Content,
    Mask,
}

#[derive(Clone, Copy)]
struct Clip {
    rect: Rect,
    round: Option<Rounded>,
    alpha: f32,
    /// What pictures in it are blurred by.
    blur: f32,
    kind: LayerKind,
    /// The first quad drawn in it.
    first: usize,
}

impl Clip {
    fn open(rect: Rect, first: usize) -> Self {
        Self {
            rect,
            round: None,
            alpha: 1.0,
            blur: 0.0,
            kind: LayerKind::Content,
            first,
        }
    }
}

/// One frame's drawing, in device pixels.
pub struct Scene<'a> {
    memory: &'a mut Memory,
    recording: Option<Recording>,
    clips: Vec<Clip>,
    quads: Vec<Quad>,
    pub(crate) vertices: &'a mut Vec<Vertex>,
    pub(crate) pictures: HashMap<u64, PictureUse>,
    /// Layers whose filters or blending were left out.
    pub(crate) skipped_layers: u32,
    pub(crate) covered: f64,
}

fn centre(r: Rect) -> [f32; 4] {
    let c = r.center();
    [c.x, c.y, r.width() / 2.0, r.height() / 2.0].map(|v| v as f32)
}

fn pack(c: Color, alpha: f32) -> [u8; 4] {
    let [r, g, b, a] = c.components;
    let a = a * alpha;
    [r * a, g * a, b * a, a].map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8)
}

fn corners(r: &NonUniformRoundedRect, scale: f64) -> [f32; 4] {
    let r = &r.radii;
    [r.top_left, r.top_right, r.bottom_right, r.bottom_left]
        .map(|v| ((v.x + v.y) / 2.0 * scale) as f32)
}

/// Where a linear gradient's ramp falls: `x * a + y * b + c`.
fn line_of(gradient: &Gradient, transform: Affine) -> Option<(f64, f64, f64)> {
    let GradientKind::Linear(line) = &gradient.kind else {
        return None;
    };
    let (from, to) = (transform * line.start, transform * line.end);
    let d = to - from;
    let l = d.hypot2();
    (l > 0.0).then(|| (d.x / l, d.y / l, -(from.x * d.x + from.y * d.y) / l))
}

/// Takes a point to where a radial gradient is a circle of radius 1 around zero.
fn circle_of(gradient: &Gradient, transform: Affine) -> Option<Affine> {
    let GradientKind::Radial(circle) = &gradient.kind else {
        return None;
    };
    let radius = circle.end_radius as f64;
    let is_flat = radius <= 0.0 || transform.determinant().abs() < 1e-9;
    let to_centre = Affine::translate(-circle.end_center.to_vec2());
    (!is_flat).then(|| Affine::scale(1.0 / radius) * to_centre * transform.inverse())
}

/// The one filter that is drawn, and on pictures alone.
fn blur_of(filter: &Filter) -> f32 {
    let blurs = filter.nodes().iter().filter_map(|node| match &node.effect {
        FilterEffect::GaussianBlur(blur) => Some(blur.std_deviation_x),
        _ => None,
    });
    blurs.fold(0.0, f32::max)
}

/// What a quad shows, beside where it goes.
struct Look {
    uv: Rect,
    color: [u8; 4],
    kind: f32,
    shape: Rounded,
    blur: [f32; 2],
    picture: Option<u64>,
    /// In place of the layer's own.
    clip: Option<Rounded>,
}

impl Look {
    fn new(kind: f32, color: [u8; 4], shape: Rounded) -> Self {
        Self {
            uv: Rect::ZERO,
            color,
            kind,
            shape,
            blur: [0.0; 2],
            picture: None,
            clip: None,
        }
    }
}

impl<'a> Scene<'a> {
    pub(crate) fn new(
        memory: &'a mut Memory,
        vertices: &'a mut Vec<Vertex>,
        width: f64,
        height: f64,
    ) -> Self {
        vertices.clear();
        Self {
            memory,
            recording: None,
            clips: vec![Clip::open(Rect::new(0.0, 0.0, width, height), 0)],
            quads: Vec::with_capacity(1024),
            vertices,
            pictures: HashMap::new(),
            skipped_layers: 0,
            covered: 0.0,
        }
    }

    pub(crate) fn ran_out_of_room(&self) -> bool {
        self.memory.atlas.full || self.memory.ramps.full
    }

    fn clip(&self) -> Clip {
        *self.clips.last().unwrap()
    }

    fn push(&mut self, shape: &impl Shape, transform: Affine, alpha: f32, kind: LayerKind) {
        let parent = self.clip();
        let (rect, radii) = rounded(shape, transform).unwrap_or_else(|| {
            (
                transform.transform_rect_bbox(shape.bounding_box()),
                [0.0; 4],
            )
        });
        let has_corners = radii.iter().any(|r| *r > 0.4);
        self.clips.push(Clip {
            rect: parent.rect.intersect(rect),
            round: if has_corners {
                Some((rect, radii))
            } else {
                parent.round
            },
            alpha: parent.alpha * alpha,
            blur: parent.blur,
            kind,
            first: self.quads.len(),
        });
    }

    /// Cut to the clip here, so that a clip never breaks a batch.
    fn quad(&mut self, area: Rect, look: Look) {
        let clip = self.clip();
        let cut = area.intersect(clip.rect);
        let clear = look.color[3] == 0 && look.kind != PICTURE;
        if cut.width() <= 0.0 || cut.height() <= 0.0 || clear || clip.alpha <= 0.001 {
            return;
        }
        let u = |x: f64| (look.uv.x0 + (x - area.x0) / area.width() * look.uv.width()) as f32;
        let v = |y: f64| (look.uv.y0 + (y - area.y0) / area.height() * look.uv.height()) as f32;
        let (clip_box, clip_radii) = match look.clip.or(clip.round) {
            Some((r, radii)) => (centre(r), radii),
            None => ([0.0, 0.0, UNCLIPPED, UNCLIPPED], [0.0; 4]),
        };
        let vertex = Vertex {
            color: look.color,
            kind: look.kind,
            blur: look.blur,
            shape: centre(look.shape.0),
            radii: look.shape.1,
            clip: clip_box,
            clip_radii,
            ..Default::default()
        };
        self.covered += cut.area();
        for (x, y) in [
            (cut.x0, cut.y0),
            (cut.x1, cut.y0),
            (cut.x0, cut.y1),
            (cut.x1, cut.y1),
        ] {
            self.vertices.push(Vertex {
                pos: [x as f32, y as f32],
                uv: [u(x), v(y)],
                ..vertex
            });
        }
        self.quads.push(Quad {
            picture: look.picture,
            masks: Default::default(),
        });
    }

    /// A quad that is in no batch, for the painter to clear the frame with.
    pub(crate) fn hole(&mut self, hole: &Hole) {
        let size = (hole.width as f64, hole.height as f64);
        let area = Rect::from_origin_size((hole.left as f64, hole.top as f64), size);
        let look = Look {
            uv: Rect::new(0.5, 0.0, 0.5, 0.0),
            ..Look::new(FILL, [255; 4], (area, hole.radii))
        };
        self.quad(area.inflate(0.5, 0.5), look);
    }

    /// `outer` with `inner` cut out of it.
    fn ring(&mut self, outer: Rounded, inner: Rounded, color: Color) {
        let color = pack(color, self.clip().alpha);
        let look = Look {
            clip: Some(inner),
            ..Look::new(SHADOW, color, outer)
        };
        self.quad(outer.0.inflate(0.5, 0.5), look);
    }

    fn fill_box(
        &mut self,
        shape: Rounded,
        paint: &PaintRef<'_>,
        transform: Affine,
        brush: Option<Affine>,
    ) {
        let clip = self.clip();
        // Half a pixel more, for the shader to smooth the edge in.
        let area = shape.0.inflate(0.5, 0.5);
        match paint {
            Paint::Solid(color) => {
                let look = Look {
                    uv: Rect::new(0.5, 0.0, 0.5, 0.0),
                    ..Look::new(FILL, pack(*color, clip.alpha), shape)
                };
                self.quad(area, look);
            }
            Paint::Gradient(gradient) => {
                let transform = transform * brush.unwrap_or_default();
                let white = [(255.0 * clip.alpha + 0.5) as u8; 4];
                let first = self.vertices.len();
                if let Some(to_circle) = circle_of(gradient, transform) {
                    let row = self.memory.ramps.row(gradient) as f32;
                    let look = Look {
                        blur: [row, 0.0],
                        ..Look::new(RADIAL, white, shape)
                    };
                    self.quad(area, look);
                    for v in &mut self.vertices[first..] {
                        let p = to_circle * Point::new(v.pos[0] as f64, v.pos[1] as f64);
                        v.uv = [p.x as f32, p.y as f32];
                    }
                    return;
                }
                let Some((a, b, c)) = line_of(gradient, transform) else {
                    let middle = gradient.stops[gradient.stops.len() / 2]
                        .color
                        .to_alpha_color::<Srgb>();
                    return self.fill_box(shape, &Paint::Solid(middle), transform, None);
                };
                let row = self.memory.ramps.row(gradient) as f32;
                self.quad(area, Look::new(FILL, white, shape));
                for v in &mut self.vertices[first..] {
                    v.uv = [(a * v.pos[0] as f64 + b * v.pos[1] as f64 + c) as f32, row];
                }
            }
            Paint::Image(image) => {
                let (width, height) = (image.image.width, image.image.height);
                let whole = (transform * brush.unwrap_or_default()).transform_rect_bbox(Rect::new(
                    0.0,
                    0.0,
                    width as f64,
                    height as f64,
                ));
                let rect = shape.0;
                let id = blurred_id(id_of(&image.image.data), clip.blur);
                let used = self.pictures.entry(id).or_insert_with(|| PictureUse {
                    data: image.image.data.clone(),
                    width,
                    height,
                    drawn: (0, 0),
                    blur: clip.blur,
                });
                used.drawn.0 = used.drawn.0.max(whole.width().ceil() as u32);
                used.drawn.1 = used.drawn.1.max(whole.height().ceil() as u32);
                let white = (255.0 * clip.alpha * image.sampler.alpha + 0.5) as u8;
                let look = Look {
                    uv: Rect::new(
                        (rect.x0 - whole.x0) / whole.width(),
                        (rect.y0 - whole.y0) / whole.height(),
                        (rect.x1 - whole.x0) / whole.width(),
                        (rect.y1 - whole.y0) / whole.height(),
                    ),
                    picture: Some(id),
                    ..Look::new(PICTURE, [white; 4], shape)
                };
                self.quad(rect, look);
            }
            _ => {}
        }
    }

    fn fill_path(&mut self, path: &BezPath, rule: Fill, paint: &PaintRef<'_>, transform: Affine) {
        let Paint::Solid(color) = paint else { return };
        let color = pack(*color, self.clip().alpha);
        if color[3] == 0 {
            return;
        }
        let Some(mask) = self.memory.atlas.path(path, rule, transform) else {
            return;
        };
        let at = transform.translation();
        let corner = Point::new(
            at.x.floor() + mask.left as f64,
            at.y.floor() + mask.top as f64,
        );
        let area = Rect::from_origin_size(corner, (mask.width as f64, mask.height as f64));
        let look = Look {
            uv: mask.uv(),
            ..Look::new(MASK, color, (area, [0.0; 4]))
        };
        self.quad(area, look);
    }

    /// Masks the quads already drawn in the layer it closes over.
    fn mask(&mut self, paint: &PaintRef<'_>, transform: Affine) {
        let Paint::Gradient(gradient) = paint else {
            return;
        };
        let Some((a, b, c)) = line_of(gradient, transform) else {
            return;
        };
        let mask = MaskGradient {
            a: a as f32,
            b: b as f32,
            c: c as f32,
            row: self.memory.ramps.row(gradient),
        };
        let content = self
            .clips
            .iter()
            .rev()
            .find(|c| c.kind == LayerKind::Content);
        for quad in &mut self.quads[content.unwrap().first..] {
            if let Some(slot) = quad.masks.iter_mut().find(|m| m.row == 0) {
                *slot = mask;
            }
        }
    }

    /// Adds a group's quads where its parent has moved to, in the clip it is drawn in now.
    fn replay(&mut self, id: u64, transform: Affine) {
        let Some(mut group) = self.memory.groups.remove(&id) else {
            return;
        };
        group.used = self.memory.frame;
        let at = transform.translation();
        // Whole pixels, so that text stays as sharp as it was drawn.
        let moved = [
            (at.x - group.at.0).round() as f32,
            (at.y - group.at.1).round() as f32,
        ];
        let clip = self.clip();
        for (quad, corners) in group.quads.iter().zip(group.vertices.as_chunks::<4>().0) {
            let Some(corners) = replayed(corners, moved, &clip) else {
                continue;
            };
            let [a, .., d] = &corners;
            self.covered += ((d.pos[0] - a.pos[0]) * (d.pos[1] - a.pos[1])) as f64;
            self.vertices.extend(corners);
            let mut quad = *quad;
            for m in &mut quad.masks {
                m.c -= m.a * moved[0] + m.b * moved[1];
            }
            self.quads.push(quad);
        }
        for (id, picture) in &group.pictures {
            self.pictures.entry(*id).or_insert_with(|| picture.clone());
        }
        self.memory.groups.insert(id, group);
    }

    /// The quads' draw calls in order, joined wherever the state allows.
    pub(crate) fn batches(&mut self, is_opaque: impl Fn(u64) -> bool) -> Vec<Batch> {
        let screen = self.clips[0].rect.area();
        let area = |i: usize| {
            let (a, d) = (&self.vertices[i * 4], &self.vertices[i * 4 + 3]);
            ((d.pos[0] - a.pos[0]) * (d.pos[1] - a.pos[1])) as f64
        };
        let is_square = |i: usize| {
            let v = &self.vertices[i * 4];
            v.radii == [0.0; 4] && v.clip[2] == UNCLIPPED
        };
        let hides_everything = |i: usize| {
            let (v, quad) = (&self.vertices[i * 4], &self.quads[i]);
            let solid = match quad.picture {
                Some(id) => v.kind == PICTURE && is_opaque(id),
                None => v.kind == FILL && v.uv[1] == 0.0,
            };
            solid
                && v.color[3] == 255
                && quad.masks[0].row == 0
                && is_square(i)
                && area(i) >= screen - 1.0
        };
        let first = (0..self.quads.len())
            .rev()
            .find(|&i| hides_everything(i))
            .unwrap_or(0);
        let mut out: Vec<Batch> = Vec::with_capacity(64);
        let mut covered = 0.0;
        for (i, quad) in self.quads.iter().enumerate().skip(first) {
            let area = area(i);
            covered += area;
            let plain =
                self.vertices[i * 4].kind == PICTURE && is_square(i) && area > screen * 0.15;
            if let Some(last) = out
                .last_mut()
                .filter(|b| !plain && !b.plain && b.masks == quad.masks)
                && (last.picture.is_none()
                    || quad.picture.is_none()
                    || last.picture == quad.picture)
            {
                last.picture = last.picture.or(quad.picture);
                last.count += 1;
                continue;
            }
            out.push(Batch {
                picture: quad.picture,
                masks: quad.masks,
                plain,
                first: i as u32,
                count: 1,
            });
        }
        self.covered = covered;
        out
    }
}

/// A kept quad moved, then cut and dimmed as the clip has it, or none of it when it is out of sight.
fn replayed(corners: &[Vertex; 4], [dx, dy]: [f32; 2], clip: &Clip) -> Option<[Vertex; 4]> {
    let [a, b, c, d] = corners;
    let (x0, y0, x1, y1) = (a.pos[0] + dx, a.pos[1] + dy, d.pos[0] + dx, d.pos[1] + dy);
    let r = clip.rect;
    let (cx0, cy0) = (x0.max(r.x0 as f32), y0.max(r.y0 as f32));
    let (cx1, cy1) = (x1.min(r.x1 as f32), y1.min(r.y1 as f32));
    if cx1 <= cx0 || cy1 <= cy0 {
        return None;
    }
    let mut out = *corners;
    for v in &mut out {
        v.pos = [v.pos[0] + dx, v.pos[1] + dy];
        v.shape[0] += dx;
        v.shape[1] += dy;
        if v.clip[2] < UNCLIPPED {
            v.clip[0] += dx;
            v.clip[1] += dy;
        } else if let Some((rect, radii)) = clip.round {
            v.clip = centre(rect);
            v.clip_radii = radii;
        }
        if clip.alpha < 0.999 {
            v.color = v.color.map(|c| (c as f32 * clip.alpha + 0.5) as u8);
        }
    }
    if (cx0, cy0, cx1, cy1) != (x0, y0, x1, y1) {
        // Both coordinates can change along either side, as a slanted gradient's do.
        let across = |i: usize| (b.uv[i] - a.uv[i]) / (x1 - x0);
        let down = |i: usize| (c.uv[i] - a.uv[i]) / (y1 - y0);
        for (v, (x, y)) in out
            .iter_mut()
            .zip([(cx0, cy0), (cx1, cy0), (cx0, cy1), (cx1, cy1)])
        {
            v.pos = [x, y];
            v.uv = [0, 1].map(|i| a.uv[i] + across(i) * (x - x0) + down(i) * (y - y0));
        }
    }
    Some(out)
}

impl RenderContext for Scene<'_> {}

impl PaintScene for Scene<'_> {
    fn reset(&mut self) {}

    fn begin_group(&mut self, id: u64, version: u64, transform: Affine) -> bool {
        if self.clip().kind == LayerKind::Mask || self.recording.is_some() {
            return true;
        }
        let [a, b, c, d, ..] = transform.as_coeffs();
        let same = |g: &Group| g.version == version && g.linear == [a, b, c, d];
        if self.memory.groups.get(&id).is_some_and(same) {
            self.replay(id, transform);
            return false;
        }
        let first = self.quads.len();
        self.recording = Some(Recording {
            id,
            version,
            transform,
            first,
        });
        self.clips
            .push(Clip::open(Rect::new(-1e7, -1e7, 1e7, 1e7), first));
        true
    }

    fn end_group(&mut self) {
        let Some(r) = self.recording.take() else {
            return;
        };
        self.clips.pop();
        let [a, b, c, d, x, y] = r.transform.as_coeffs();
        let quads = self.quads.split_off(r.first);
        let used = quads.iter().filter_map(|q| q.picture);
        let group = Group {
            version: r.version,
            linear: [a, b, c, d],
            at: (x, y),
            vertices: self.vertices.split_off(r.first * 4),
            pictures: used
                .filter_map(|id| Some((id, self.pictures.get(&id)?.clone())))
                .collect(),
            quads,
            used: self.memory.frame,
        };
        self.memory.groups.insert(r.id, group);
        self.replay(r.id, r.transform);
    }

    fn push_layer(
        &mut self,
        _fill: Fill,
        blend: impl Into<BlendMode>,
        alpha: f32,
        transform: Affine,
        clip: &impl Shape,
        filter: Option<Arc<Filter>>,
        backdrop_filter: Option<Arc<Filter>>,
    ) {
        if backdrop_filter.is_some() || blend.into().compose != Compose::SrcOver {
            self.skipped_layers += 1;
        }
        self.push(clip, transform, alpha, self.clip().kind);
        if let Some(filter) = filter {
            let layer = self.clips.last_mut().unwrap();
            layer.blur = layer.blur.max(blur_of(&filter));
        }
    }

    fn push_clip_layer(&mut self, _fill: Fill, transform: Affine, clip: &impl Shape) {
        self.push(clip, transform, 1.0, self.clip().kind);
    }

    fn push_mask_layer(
        &mut self,
        _fill: Fill,
        _mode: MaskMode,
        transform: Affine,
        clip: &impl Shape,
    ) {
        self.push(clip, transform, 1.0, LayerKind::Mask);
    }

    fn pop_layer(&mut self) {
        self.clips.pop();
    }

    fn stroke<'b>(
        &mut self,
        style: &Stroke,
        transform: Affine,
        brush: impl Into<PaintRef<'b>>,
        _brush_transform: Option<Affine>,
        shape: &impl Shape,
        _anti_aliasing: AntiAliasing,
    ) {
        let paint = brush.into();
        let is_whole = style.dash_pattern.is_empty() && shape.as_path_slice().is_none_or(is_closed);
        if let (Paint::Solid(color), true, Some((rect, radii))) =
            (&paint, is_whole, rounded(shape, transform))
        {
            let half = style.width * scale_of(&transform) / 2.0;
            let grown = |by: f64| {
                let round = |r: f32| {
                    if r > 0.0 {
                        (r + by as f32).max(0.0)
                    } else {
                        0.0
                    }
                };
                (rect.inflate(by, by), radii.map(round))
            };
            return self.ring(grown(half), grown(-half), *color);
        }
        let path = kurbo::stroke(shape.path_elements(0.1), style, &Default::default(), 0.1);
        self.fill_path(&path, Fill::NonZero, &paint, transform);
    }

    fn fill<'b>(
        &mut self,
        style: Fill,
        transform: Affine,
        brush: impl Into<PaintRef<'b>>,
        brush_transform: Option<Affine>,
        shape: &impl Shape,
        _anti_aliasing: AntiAliasing,
    ) {
        let paint = brush.into();
        if self.clip().kind == LayerKind::Mask {
            return self.mask(&paint, transform * brush_transform.unwrap_or_default());
        }
        let path;
        let found = match rounded(shape, transform) {
            Some(found) => Some(found),
            None => {
                path = shape.to_path(0.1);
                rounded(&path, transform)
            }
        };
        if let Some(found) = found {
            return self.fill_box(found, &paint, transform, brush_transform);
        }
        let path = shape.to_path(0.1);
        let parts = path.elements();
        if parts.len() <= 40 && path.area().abs() < 0.01 {
            return;
        }
        // Borders come as a box inside another, or as a box for each of two sides.
        let second = parts
            .iter()
            .skip(1)
            .position(|e| matches!(e, PathEl::MoveTo(_)));
        if let (Paint::Solid(color), Some(at), true) = (&paint, second, is_upright(&transform)) {
            let (one, other) = parts.split_at(at + 1);
            if let (Some(a), Some(b)) = (
                rounded_outline(one, transform),
                rounded_outline(other, transform),
            ) {
                let (outer, inner) = if a.0.area() >= b.0.area() {
                    (a, b)
                } else {
                    (b, a)
                };
                if outer.0.union(inner.0) == outer.0 {
                    return self.ring(outer, inner, *color);
                }
                if outer.0.intersect(inner.0).area() <= 0.0 {
                    self.fill_box(outer, &paint, transform, None);
                    return self.fill_box(inner, &paint, transform, None);
                }
            }
        }
        self.fill_path(&path, style, &paint, transform);
    }

    fn draw_glyphs<'b, 's: 'b>(
        &'s mut self,
        font: &'b FontData,
        font_size: f32,
        _pixel_snap: GlyphPixelSnap,
        normalized_coords: &'b [NormalizedCoord],
        _embolden: Vec2,
        _style: impl Into<StyleRef<'b>>,
        brush: impl Into<PaintRef<'b>>,
        brush_alpha: f32,
        transform: Affine,
        _glyph_transform: Option<Affine>,
        glyphs: impl Iterator<Item = Glyph> + Clone,
        _anti_aliasing: AntiAliasing,
    ) {
        let Paint::Solid(color) = brush.into() else {
            return;
        };
        let clip = self.clip();
        let color = pack(color, clip.alpha * brush_alpha);
        if color[3] == 0 {
            return;
        }
        let size = font_size as f64 * scale_of(&transform);
        for glyph in glyphs {
            let at = transform * Point::new(glyph.x as f64, glyph.y as f64);
            if at.x > clip.rect.x1 || at.x < clip.rect.x0 - size * 2.0 {
                continue;
            }
            let atlas = &mut self.memory.atlas;
            let place = |left: i32, top: i32, width: u32, height: u32| {
                let corner = Point::new(at.x.floor() + left as f64, at.y.round() - top as f64);
                Rect::from_origin_size(corner, (width as f64, height as f64))
            };
            match atlas.glyph(font, glyph.id, size as f32, normalized_coords, at.x) {
                Some(Drawn::Mask(mask)) => {
                    let area = place(mask.left, mask.top, mask.width as u32, mask.height as u32);
                    let look = Look {
                        uv: mask.uv(),
                        ..Look::new(MASK, color, (area, [0.0; 4]))
                    };
                    self.quad(area, look);
                }
                Some(Drawn::Color(glyph)) => {
                    let area = place(glyph.left, glyph.top, glyph.width, glyph.height);
                    let id = id_of(&glyph.picture);
                    self.pictures.entry(id).or_insert_with(|| PictureUse {
                        data: glyph.picture,
                        width: glyph.width,
                        height: glyph.height,
                        drawn: (glyph.width, glyph.height),
                        blur: 0.0,
                    });
                    let look = Look {
                        uv: Rect::new(0.0, 0.0, 1.0, 1.0),
                        picture: Some(id),
                        ..Look::new(PICTURE, [color[3]; 4], (area, [0.0; 4]))
                    };
                    self.quad(area, look);
                }
                None => {}
            }
        }
    }

    fn draw_box_shadow(
        &mut self,
        transform: Affine,
        box_shape: &NonUniformRoundedRect,
        offset: Vec2,
        spread: f64,
        std_dev: f64,
        color: Color,
        kind: BoxShadowKind,
    ) {
        let k = scale_of(&transform);
        let inset = kind == BoxShadowKind::Inset;
        let mut shadow = box_shape.spread(if inset { -spread } else { spread });
        shadow.rect = shadow.rect + offset;
        let caster = transform.transform_rect_bbox(box_shape.rect);
        let rect = transform.transform_rect_bbox(shadow.rect);
        let sigma = std_dev * k;
        let reach = 3.0 * sigma + 1.0;
        let area = if inset {
            caster.inflate(0.5, 0.5)
        } else {
            rect.inflate(reach, reach)
        };
        let side = match kind {
            BoxShadowKind::Inset => 1.0,
            BoxShadowKind::Outset => 0.0,
            _ => -1.0,
        };
        let look = Look {
            blur: [sigma.max(0.0) as f32, side],
            clip: Some((caster, corners(box_shape, k))),
            ..Look::new(
                SHADOW,
                pack(color, self.clip().alpha),
                (rect, corners(&shadow, k)),
            )
        };
        self.quad(area, look);
    }

    fn draw_image(&mut self, image: ImageBrushRef, transform: Affine) {
        let whole = Rect::new(
            0.0,
            0.0,
            image.image.width as f64,
            image.image.height as f64,
        );
        let rect = transform.transform_rect_bbox(whole);
        self.fill_box((rect, [0.0; 4]), &Paint::Image(image), transform, None);
    }
}
