use crate::atlas::{self, Atlas, Drawn, Entry};
use crate::glass::{Glass, Recipe, greyness, uncovered};
use crate::offscreen::Part;
use crate::painter::Hole;
use crate::pictures::{blurred_id, id_of};
use crate::programs::Sort;
use crate::ramps::Ramps;
use crate::shapes::{Rounded, is_closed, is_upright, overhang, rounded, rounded_outline, scale_of};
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
use std::f32::consts::SQRT_2;
use std::sync::Arc;

// Matched by shaders/quad.frag.
pub(crate) const FILL: f32 = 0.0;
pub(crate) const MASK: f32 = 1.0;
pub(crate) const PICTURE: f32 = 2.0;
pub(crate) const SHADOW: f32 = 3.0;
const RADIAL: f32 = 4.0;
const GLASS: f32 = 5.0;

/// A smaller hole costs more as four quads around it than it saves.
const LEAST_HOLE: f64 = 64.0 * 64.0;

/// The half size that stands for no clip at all.
pub(crate) const UNCLIPPED: f32 = 1e6;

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
    /// What its own program draws, where it covers enough for one.
    pub sort: Option<Sort>,
    /// Nothing beneath it shows, unless through its picture.
    pub is_opaque: bool,
    pub glass: Option<u16>,
    /// Its place in `Scene::cuts`.
    pub cut: Option<u16>,
    pub first: u32,
    pub count: u32,
}

#[derive(Clone, Copy)]
struct Quad {
    picture: Option<u64>,
    masks: [MaskGradient; MASKS],
    /// Its place in `Scene::glasses`. The picture is then how it bends what is behind it.
    glass: Option<u16>,
    /// Its place in `Scene::cuts`.
    cut: Option<u16>,
}

/// A mask that is more than gradients across all of what it masks, so that it is drawn to a texture.
pub struct Cut {
    part: Part,
    quads: Vec<Quad>,
    vertices: Vec<Vertex>,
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
    /// How often everything was forgotten, after which the same places hold something else.
    pub generation: u64,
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
        self.generation += 1;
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
struct Shade {
    offset: [f32; 2],
    sigma: f32,
    color: Color,
}

type Rounds = [Option<Rounded>; 2];

#[derive(Clone, Copy)]
struct Clip {
    rect: Rect,
    /// The rounded boxes around it, the one that cuts the most off it first.
    rounds: Rounds,
    alpha: f32,
    /// What pictures and glyphs in it are blurred by.
    blur: f32,
    grey: f32,
    shade: Option<Shade>,
    kind: LayerKind,
    /// The first quad drawn in it.
    first: usize,
}

impl Clip {
    fn open(rect: Rect, first: usize) -> Self {
        Self {
            rect,
            rounds: [None; 2],
            alpha: 1.0,
            blur: 0.0,
            grey: 0.0,
            shade: None,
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
    pub(crate) glasses: Vec<Glass>,
    pub(crate) cuts: Vec<Cut>,
    /// Layers whose filters or blending were left out.
    pub(crate) skipped_layers: u32,
    pub(crate) covered: f64,
}

fn centre(r: Rect) -> [f32; 4] {
    let c = r.center();
    [c.x, c.y, r.width() / 2.0, r.height() / 2.0].map(|v| v as f32)
}

fn placed(round: Option<Rounded>) -> ([f32; 4], [f32; 4]) {
    round.map_or(
        ([0.0, 0.0, UNCLIPPED, UNCLIPPED], [0.0; 4]),
        |(rect, radii)| (centre(rect), radii),
    )
}

fn box_of([x, y, half_width, half_height]: [f32; 4]) -> Rect {
    let size = (half_width as f64 * 2.0, half_height as f64 * 2.0);
    Rect::from_center_size((x as f64, y as f64), size)
}

fn greyed([r, g, b]: [f32; 3], grey: f32) -> [f32; 3] {
    let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    [r, g, b].map(|v| v + (luma - v) * grey)
}

fn pack(c: Color, alpha: f32, grey: f32) -> [u8; 4] {
    let [r, g, b, a] = c.components;
    let [r, g, b] = greyed([r, g, b], grey);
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

/// Drawn on pictures and glyphs alone.
fn blur_of(filter: &Filter) -> f32 {
    let blurs = filter.nodes().iter().filter_map(|node| match &node.effect {
        FilterEffect::GaussianBlur(blur) => Some(blur.std_deviation_x),
        _ => None,
    });
    blurs.fold(0.0, f32::max)
}

/// Those of the rounded boxes that cut something off a box's corners, the one that cuts the most first.
fn tightest(area: Rect, rounds: [Option<Rounded>; 3]) -> Rounds {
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
fn is_hollow(kind: f32, blur: [f32; 2]) -> bool {
    kind == SHADOW && blur[1] > -0.5
}

fn is_within((rect, radii): &Rounded, outer: &Rounded) -> bool {
    let rounding: f32 = radii.iter().map(|r| r * (SQRT_2 - 1.0)).sum();
    outer.0.union(*rect) == outer.0 && overhang(*rect, outer) <= rounding as f64 + 0.1
}

/// Gives the rounded boxes that cut a quad the two places it has for them: its clip, and its own shape
/// when that is a box without corners that fills all there is to see. A ring has only its shape.
fn fit(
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
/// Whether a filter draws a picture of its own, which is better left out than shown as what it was given.
fn makes_its_own(filter: &Filter) -> bool {
    let mut nodes = filter.nodes().iter();
    nodes.any(|node| {
        matches!(
            node.effect,
            FilterEffect::Turbulence(_) | FilterEffect::Flood(_)
        )
    })
}

fn shade_of(filter: &Filter, scale: f32) -> Option<Shade> {
    filter.nodes().iter().find_map(|node| match &node.effect {
        FilterEffect::DropShadow(shadow) => Some(Shade {
            offset: [shadow.dx * scale, shadow.dy * scale],
            sigma: shadow.std_deviation_x * scale,
            color: shadow.color,
        }),
        _ => None,
    })
}

/// The part of a rounded box between its corners, clear of its smoothed edges.
fn middle((rect, [a, b, c, d]): &Rounded) -> Rect {
    let (top, bottom) = (a.max(*b) as f64, c.max(*d) as f64);
    Rect::new(
        rect.x0 + 1.0,
        rect.y0 + top + 1.0,
        rect.x1 - 1.0,
        rect.y1 - bottom - 1.0,
    )
}

/// What a quad shows, beside where it goes.
#[derive(Clone, Copy)]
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
            glasses: Vec::new(),
            cuts: Vec::new(),
            skipped_layers: 0,
            covered: 0.0,
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.vertices.len() / 4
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
        let cut = parent.rect.intersect(rect);
        self.clips.push(Clip {
            rect: cut,
            rounds: tightest(
                cut,
                [Some((rect, radii)), parent.rounds[0], parent.rounds[1]],
            ),
            alpha: parent.alpha * alpha,
            blur: parent.blur,
            grey: parent.grey,
            shade: None,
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
        let (shape, round) = fit(look.kind, look.blur, look.shape, cut, clip.rounds);
        let (clip_box, clip_radii) = placed(look.clip.or(round));
        let vertex = Vertex {
            color: look.color,
            kind: look.kind,
            blur: look.blur,
            shape: centre(shape.0),
            radii: shape.1,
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
            glass: None,
            cut: None,
        });
    }

    fn glass(&mut self, shape: &impl Shape, transform: Affine, alpha: f32, filter: &Filter) {
        let Some((rect, radii)) = rounded(shape, transform) else {
            self.skipped_layers += 1;
            return;
        };
        let area = rect.intersect(self.clip().rect).expand();
        if area.width() <= 0.0 || area.height() <= 0.0 {
            return;
        }
        let recipe = Recipe::of(filter);
        let scale = scale_of(&transform) as f32;
        let first = self.quads.len();
        let white = [(255.0 * self.clip().alpha * alpha + 0.5) as u8; 4];
        let look = || Look {
            uv: Rect::new(0.0, 0.0, 1.0, 1.0),
            ..Look::new(GLASS, white, (rect, radii))
        };
        // Half a pixel more around the box, for the shader to smooth its edge in.
        let outer = rect.inflate(0.5, 0.5);
        if recipe.maps.is_empty() {
            self.quad(outer, look());
        }
        let places: Vec<Rect> = recipe
            .maps
            .iter()
            .map(|(_, place)| transform.transform_rect_bbox(*place))
            .collect();
        for (((map, _), place), shown) in recipe.maps.iter().zip(&places).zip(uncovered(&places)) {
            let id = id_of(&map.data);
            self.pictures.entry(id).or_insert_with(|| PictureUse {
                data: map.data.clone(),
                width: map.width,
                height: map.height,
                drawn: (map.width, map.height),
                blur: 0.0,
            });
            let grown = |at: f64, edge: f64, by: f64| {
                if (at - edge).abs() < 0.01 {
                    at + by
                } else {
                    at
                }
            };
            let shown = Rect::new(
                grown(shown.x0, rect.x0, -0.5),
                grown(shown.y0, rect.y0, -0.5),
                grown(shown.x1, rect.x1, 0.5),
                grown(shown.y1, rect.y1, 0.5),
            );
            let across = |x: f64| (x - place.x0) / place.width();
            let down = |y: f64| (y - place.y0) / place.height();
            let look = Look {
                uv: Rect::new(
                    across(shown.x0),
                    down(shown.y0),
                    across(shown.x1),
                    down(shown.y1),
                ),
                picture: Some(id),
                ..look()
            };
            self.quad(shown, look);
        }
        for quad in &mut self.quads[first..] {
            quad.glass = Some(self.glasses.len() as u16);
        }
        self.glasses.push(Glass {
            behind: Part::blurred(area, recipe.blur * scale),
            bend: recipe.bend * scale,
            colors: recipe.colors,
            first,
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
        let color = pack(color, self.clip().alpha, self.clip().grey);
        let look = Look {
            clip: Some(inner),
            ..Look::new(SHADOW, color, outer)
        };
        self.quad_around(middle(&inner), outer.0.inflate(0.5, 0.5), look);
    }

    /// A quad that would show nothing in `hole`.
    fn quad_around(&mut self, hole: Rect, area: Rect, look: Look) {
        let hole = hole.intersect(area);
        if hole.width() <= 0.0 || hole.height() <= 0.0 || hole.area() < LEAST_HOLE {
            return self.quad(area, look);
        }
        for side in [
            Rect::new(area.x0, area.y0, area.x1, hole.y0),
            Rect::new(area.x0, hole.y1, area.x1, area.y1),
            Rect::new(area.x0, hole.y0, hole.x0, hole.y1),
            Rect::new(hole.x1, hole.y0, area.x1, hole.y1),
        ] {
            self.quad(side, look);
        }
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
                    ..Look::new(FILL, pack(*color, clip.alpha, clip.grey), shape)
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
                    blur: [clip.grey, 0.0],
                    ..Look::new(PICTURE, [white; 4], shape)
                };
                self.quad(rect, look);
            }
            _ => {}
        }
    }

    fn fill_path(&mut self, path: &BezPath, rule: Fill, paint: &PaintRef<'_>, transform: Affine) {
        let Paint::Solid(color) = paint else { return };
        let color = pack(*color, self.clip().alpha, self.clip().grey);
        if color[3] == 0 {
            return;
        }
        let at = transform.translation().floor();
        let bounds = transform.transform_rect_bbox(path.bounding_box()) - at;
        if bounds.width().max(bounds.height()) <= atlas::LARGEST {
            if let Some(mask) = self.memory.atlas.path(path, rule, transform, None) {
                let corner = at + Vec2::new(mask.left as f64, mask.top as f64);
                self.mask_quad(mask, corner.to_point(), color);
            }
            return;
        }
        let shown = bounds.intersect(self.clip().rect - at);
        let tile = atlas::TILE as i32;
        let first = |v: f64| (v.floor() as i32).div_euclid(tile);
        for row in first(shown.y0)..=first(shown.y1) {
            for column in first(shown.x0)..=first(shown.x1) {
                let start = (column * tile, row * tile);
                if let Some(mask) = self.memory.atlas.path(path, rule, transform, Some(start)) {
                    let corner = at + Vec2::new(start.0 as f64, start.1 as f64);
                    self.mask_quad(mask, corner.to_point(), color);
                }
            }
        }
    }

    fn mask_quad(&mut self, mask: Entry, corner: Point, color: [u8; 4]) {
        let area = Rect::from_origin_size(corner, (mask.width as f64, mask.height as f64));
        let look = Look {
            uv: mask.uv(),
            ..Look::new(MASK, color, (area, [0.0; 4]))
        };
        self.quad(area, look);
    }

    /// Masks the quads already drawn in the layer it closes over, if it is a gradient across all of it.
    fn mask(&mut self, paint: &PaintRef<'_>, shape: Rect, transform: Affine) -> bool {
        let mask = self.mask_layer();
        let Paint::Gradient(gradient) = paint else {
            return false;
        };
        let whole = mask.rect.inflate(-0.5, -0.5);
        if shape.union(whole) != shape || self.quads.len() > mask.first {
            return false;
        }
        let Some((a, b, c)) = line_of(gradient, transform) else {
            return false;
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
        true
    }

    fn mask_layer(&self) -> Clip {
        let outermost = self.clips.iter().find(|c| c.kind == LayerKind::Mask);
        *outermost.unwrap()
    }

    fn cut(&mut self, mask: Clip) {
        if self.quads.len() == mask.first {
            return;
        }
        let quads = self.quads.split_off(mask.first);
        let vertices = self.vertices.split_off(mask.first * 4);
        let area = mask.rect.expand();
        if area.width() <= 0.0 || area.height() <= 0.0 {
            return;
        }
        let content = self.clip().first;
        for quad in &mut self.quads[content..] {
            quad.cut = quad.cut.or(Some(self.cuts.len() as u16));
        }
        self.cuts.push(Cut {
            part: Part::sharp(area),
            quads,
            vertices,
        });
    }

    fn cast(&mut self, first: usize, shade: Shade) {
        let quads = self.quads.split_off(first);
        let vertices = self.vertices.split_off(first * 4);
        let [dx, dy] = shade.offset;
        for (quad, corners) in quads.iter().zip(vertices.as_chunks::<4>().0) {
            let [a, .., d] = corners;
            let color = pack(shade.color, a.color[3] as f32 / 255.0, 0.0);
            let mut quad = *quad;
            let (mut area, mut uv) = ([a.pos, d.pos], [a.uv, d.uv]);
            let mut cast = Vertex { color, ..*a };
            if a.kind == MASK {
                let place = |v: f32| (v * atlas::SIZE as f32).round() as u16;
                let sharp = Entry {
                    x: place(a.uv[0]),
                    y: place(a.uv[1]),
                    width: place(d.uv[0] - a.uv[0]),
                    height: place(d.uv[1] - a.uv[1]),
                    left: 0,
                    top: 0,
                };
                let Some(blurred) = self.memory.atlas.blur(sharp, shade.sigma.max(0.3)) else {
                    continue;
                };
                let margin = -blurred.left as f32;
                area = [a.pos.map(|v| v - margin), d.pos.map(|v| v + margin)];
                let place = blurred.uv();
                uv = [[place.x0, place.y0], [place.x1, place.y1]].map(|p| p.map(|v| v as f32));
            } else if a.kind == PICTURE {
                let Some(sharp) = quad.picture.and_then(|id| self.pictures.get(&id)).cloned()
                else {
                    continue;
                };
                let id = blurred_id(id_of(&sharp.data), shade.sigma);
                let blur = shade.sigma;
                self.pictures
                    .entry(id)
                    .or_insert(PictureUse { blur, ..sharp });
                quad.picture = Some(id);
                // Only its outline is drawn, in the shadow's colour.
                cast.blur = [0.0, 1.0];
            } else if a.kind != SHADOW && a.kind != GLASS {
                let reach = 3.0 * shade.sigma;
                area = [a.pos.map(|v| v - reach), d.pos.map(|v| v + reach)];
                cast.kind = SHADOW;
                cast.blur = [shade.sigma, -1.0];
                (cast.clip, cast.clip_radii) = placed(None);
            } else {
                continue;
            }
            cast.shape[0] += dx;
            cast.shape[1] += dy;
            let [[x0, y0], [x1, y1]] = area.map(|[x, y]| [x + dx, y + dy]);
            let [[u0, v0], [u1, v1]] = uv;
            for (pos, uv) in [
                ([x0, y0], [u0, v0]),
                ([x1, y0], [u1, v0]),
                ([x0, y1], [u0, v1]),
                ([x1, y1], [u1, v1]),
            ] {
                self.vertices.push(Vertex { pos, uv, ..cast });
            }
            self.quads.push(quad);
        }
        self.quads.extend(quads);
        self.vertices.extend(vertices);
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

    /// The quads' draw calls in order, from the last one that hides all before it. One of a single colour
    /// is left for the screen to be cleared to.
    pub(crate) fn batches(
        &mut self,
        is_opaque: impl Fn(u64) -> bool,
    ) -> (Option<[u8; 4]>, Vec<Batch>) {
        let screen = self.clips[0].rect.area();
        let hides_everything = |i: usize| {
            let (v, quad) = (&self.vertices[i * 4], &self.quads[i]);
            let solid = match quad.picture {
                Some(id) => v.kind == PICTURE && is_opaque(id),
                None => v.kind == FILL && v.uv[1] == 0.0,
            };
            solid
                && v.color[3] == 255
                && quad.masks[0].row == 0
                && quad.cut.is_none()
                && is_square(v)
                && area_of(self.vertices, i) >= screen - 1.0
        };
        let hiding = (0..self.quads.len()).rev().find(|&i| hides_everything(i));
        let backdrop = hiding
            .filter(|&i| self.quads[i].picture.is_none())
            .map(|i| self.vertices[i * 4].color);
        let first = hiding.unwrap_or(0) + backdrop.is_some() as usize;
        self.drop_hidden(first, is_opaque);
        let shown = first..self.quads.len();
        self.covered = shown.map(|i| area_of(self.vertices, i)).sum();
        let batches = join(&self.quads[first..], self.vertices, first, screen);
        (backdrop, batches)
    }

    /// Takes what a box is filled with from under an opaque picture of the same shape. It keeps its place
    /// with no size, as a batch is a run of quads.
    fn drop_hidden(&mut self, first: usize, is_opaque: impl Fn(u64) -> bool) {
        for i in first..self.quads.len().saturating_sub(1) {
            let (below, above) = (&self.quads[i], &self.quads[i + 1]);
            let (fill, picture) = (&self.vertices[i * 4], &self.vertices[i * 4 + 4]);
            let is_hidden = fill.kind == FILL
                && below.picture.is_none()
                && picture.kind == PICTURE
                && picture.color[3] == 255
                && above.picture.is_some_and(&is_opaque)
                && below.masks == above.masks
                && below.cut == above.cut
                && is_same_shape(outline(fill), outline(picture));
            if is_hidden {
                let at = fill.pos;
                for corner in &mut self.vertices[i * 4..i * 4 + 4] {
                    corner.pos = at;
                }
            }
        }
    }

    pub(crate) fn cut_batches(&mut self, mut cut: Cut) -> (Part, Vec<Batch>) {
        let first = self.vertices.len() / 4;
        self.vertices.append(&mut cut.vertices);
        let batches = join(&cut.quads, self.vertices, first, f64::INFINITY);
        (cut.part, batches)
    }
}

fn area_of(vertices: &[Vertex], quad: usize) -> f64 {
    let (a, d) = (&vertices[quad * 4], &vertices[quad * 4 + 3]);
    ((d.pos[0] - a.pos[0]) * (d.pos[1] - a.pos[1])) as f64
}

/// The box that rounds a quad: its own, or else its clip.
fn outline(v: &Vertex) -> ([f32; 4], [f32; 4]) {
    if v.radii != [0.0; 4] || v.clip[2] >= UNCLIPPED {
        (v.shape, v.radii)
    } else {
        (v.clip, v.clip_radii)
    }
}

fn is_same_shape(a: ([f32; 4], [f32; 4]), b: ([f32; 4], [f32; 4])) -> bool {
    let near = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1.0);
    near(a.0, b.0) && near(a.1, b.1)
}

fn is_square(v: &Vertex) -> bool {
    v.radii == [0.0; 4] && v.clip[2] == UNCLIPPED
}

/// The share of the screen past which a run of quads is worth changing the program for.
const LARGE: f64 = 0.007;

fn join(quads: &[Quad], vertices: &[Vertex], first: usize, screen: f64) -> Vec<Batch> {
    let mut out: Vec<Batch> = Vec::with_capacity(64);
    let corners = |at: usize| &vertices[(first + at) * 4..][..4];
    let sort = |at: usize| {
        let masks = quads[at].masks.iter().filter(|m| m.row > 0).count();
        Sort::of(corners(at), masks as u8, quads[at].cut.is_some())
    };
    let mut at = 0;
    while at < quads.len() {
        let mut run = Batch {
            picture: quads[at].picture,
            masks: quads[at].masks,
            sort: sort(at),
            is_opaque: true,
            glass: quads[at].glass,
            cut: quads[at].cut,
            first: (first + at) as u32,
            count: 0,
        };
        let mut area = 0.0;
        while at < quads.len() && run.can_take(&quads[at]) && run.sort == sort(at) {
            run.picture = run.picture.or(quads[at].picture);
            run.is_opaque &= corners(at)[0].color[3] == 255;
            run.count += 1;
            area += area_of(vertices, first + at);
            at += 1;
        }
        if area <= 0.0 {
            continue;
        }
        run.is_opaque &= run.sort.is_some_and(|sort| sort.is_whole());
        if run.glass.is_none() && area > screen * LARGE {
            out.push(run);
            continue;
        }
        (run.sort, run.is_opaque) = (None, false);
        let last = out.last_mut().filter(|last| {
            last.sort.is_none() && last.is_like(&run) && last.first + last.count == run.first
        });
        match last {
            Some(last) => {
                last.picture = last.picture.or(run.picture);
                last.count += run.count;
            }
            None => out.push(run),
        }
    }
    out
}

impl Batch {
    fn is_like(&self, other: &Batch) -> bool {
        let is_alike =
            self.masks == other.masks && self.glass == other.glass && self.cut == other.cut;
        is_alike && is_one(self.picture, other.picture)
    }

    fn can_take(&self, quad: &Quad) -> bool {
        let is_alike = self.masks == quad.masks && self.glass == quad.glass && self.cut == quad.cut;
        is_alike && is_one(self.picture, quad.picture)
    }
}

/// Whether two quads can be drawn with one texture bound.
fn is_one(a: Option<u64>, b: Option<u64>) -> bool {
    a.is_none() || b.is_none() || a == b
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
    let moved = |[x, y, w, h]: [f32; 4]| [x + dx, y + dy, w, h];
    let mut shape = (moved(a.shape), a.radii);
    let mut round = (a.clip, a.clip_radii);
    if a.clip[2] < UNCLIPPED {
        round.0 = moved(a.clip);
    }
    if clip.rounds[0].is_some() {
        let cut = Rect::new(cx0 as f64, cy0 as f64, cx1 as f64, cy1 as f64);
        let is_hollow = is_hollow(a.kind, a.blur);
        let is_cut = !is_hollow && a.clip[2] < UNCLIPPED;
        let own = is_cut.then(|| (box_of(round.0), round.1));
        let rounds = tightest(cut, [own, clip.rounds[0], clip.rounds[1]]);
        let fitted = fit(a.kind, a.blur, (box_of(shape.0), shape.1), cut, rounds);
        shape = (centre(fitted.0.0), fitted.0.1);
        if !is_hollow {
            round = placed(fitted.1);
        }
    }
    let mut out = *corners;
    for v in &mut out {
        v.pos = [v.pos[0] + dx, v.pos[1] + dy];
        (v.shape, v.radii) = shape;
        (v.clip, v.clip_radii) = round;
        if clip.alpha < 0.999 {
            v.color = v.color.map(|c| (c as f32 * clip.alpha + 0.5) as u8);
        }
        if clip.grey != 0.0 {
            if v.kind == PICTURE {
                v.blur[0] = 1.0 - (1.0 - v.blur[0]) * (1.0 - clip.grey);
            }
            let [r, g, b, a] = v.color.map(f32::from);
            let [r, g, b] = greyed([r, g, b], clip.grey).map(|c| c.clamp(0.0, a));
            v.color = [r, g, b, a].map(|c| (c + 0.5) as u8);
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
        if blend.into().compose != Compose::SrcOver {
            self.skipped_layers += 1;
        }
        if let Some(filter) = backdrop_filter.filter(|_| self.clip().kind == LayerKind::Content) {
            self.glass(clip, transform, alpha, &filter);
        }
        self.push(clip, transform, alpha, self.clip().kind);
        if let Some(filter) = filter {
            let scale = scale_of(&transform) as f32;
            let layer = self.clips.last_mut().unwrap();
            layer.blur = layer.blur.max(blur_of(&filter) * scale);
            let grey = greyness(&Recipe::of(&filter).colors);
            layer.grey = 1.0 - (1.0 - layer.grey) * (1.0 - grey);
            layer.shade = shade_of(&filter, scale);
            if makes_its_own(&filter) {
                layer.alpha = 0.0;
            }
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
        let layer = self.clips.pop().unwrap();
        if layer.kind == LayerKind::Mask && self.clip().kind == LayerKind::Content {
            return self.cut(layer);
        }
        if let Some(shade) = layer.shade {
            self.cast(layer.first, shade);
        }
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
            let bounds = transform.transform_rect_bbox(shape.bounding_box());
            let brush = transform * brush_transform.unwrap_or_default();
            if self.mask(&paint, bounds, brush) {
                return;
            }
        }
        if let Some(found) = rounded(shape, transform) {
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
        glyph_transform: Option<Affine>,
        glyphs: impl Iterator<Item = Glyph> + Clone,
        _anti_aliasing: AntiAliasing,
    ) {
        let Paint::Solid(color) = brush.into() else {
            return;
        };
        let clip = self.clip();
        let color = pack(color, clip.alpha * brush_alpha, clip.grey);
        if color[3] == 0 {
            return;
        }
        let size = font_size as f64 * scale_of(&transform);
        let slant = glyph_transform.map_or(0.0, |t| -t.as_coeffs()[2] as f32);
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
            match atlas.glyph(font, glyph.id, size as f32, normalized_coords, slant, at.x) {
                Some(Drawn::Mask(mut mask)) => {
                    if clip.blur > 0.3 {
                        match atlas.blur(mask, clip.blur) {
                            Some(blurred) => mask = blurred,
                            None => continue,
                        }
                    }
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
        if inset && (shadow.rect.width() <= 0.0 || shadow.rect.height() <= 0.0) {
            let whole = (caster, corners(box_shape, k));
            return self.fill_box(whole, &Paint::Solid(color), transform, None);
        }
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
            clip: (side >= 0.0).then(|| (caster, corners(box_shape, k))),
            ..Look::new(
                SHADOW,
                pack(color, self.clip().alpha, self.clip().grey),
                (rect, corners(&shadow, k)),
            )
        };
        let hole = if inset {
            // Where the shader's blur ends.
            middle(&look.shape).inflate(-1.8 * sigma, -1.8 * sigma)
        } else {
            middle(&(caster, corners(box_shape, k)))
        };
        self.quad_around(hole, area, look);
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
