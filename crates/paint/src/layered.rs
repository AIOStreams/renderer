//! Draws glyphs made of layers of gradients, which are how newer fonts have emoji (COLR version 1).
use crate::atlas::ColorGlyph;
use skrifa::color::{Brush, ColorGlyphFormat, ColorPainter, ColorStop, CompositeMode, Extend};
use skrifa::instance::{LocationRef, NormalizedCoord, Size};
use skrifa::metrics::BoundingBox;
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::{FontRef, GlyphId, MetadataProvider, color};
use tiny_skia::{
    BlendMode, Color, FillRule, GradientStop, LinearGradient, Mask, Paint, Path, PathBuilder,
    Pixmap, PixmapPaint, Point, RadialGradient, Rect, Shader, SpreadMode, SweepGradient, Transform,
};

/// The number a font gives the colour of the text around it.
const TEXT_COLOR: u16 = 0xFFFF;

pub fn draw(font: &FontRef, glyph: u32, size: f32, coords: &[i16]) -> Option<ColorGlyph> {
    let id = GlyphId::new(glyph);
    let color = font
        .color_glyphs()
        .get_with_format(id, ColorGlyphFormat::ColrV1)?;
    let coords: Vec<_> = coords
        .iter()
        .map(|c| NormalizedCoord::from_bits(*c))
        .collect();
    let location = LocationRef::new(&coords);
    let bounds = color
        .bounding_box(location, Size::new(size))
        .unwrap_or(BoundingBox {
            x_min: 0.0,
            y_min: -size * 0.3,
            x_max: size * 1.3,
            y_max: size,
        });
    let (left, top) = (bounds.x_min.floor() - 1.0, bounds.y_max.ceil() + 1.0);
    let width = (bounds.x_max.ceil() + 1.0 - left) as u32;
    let height = (top - bounds.y_min.floor() + 1.0) as u32;
    let units = font.metrics(Size::unscaled(), location).units_per_em;
    let scale = size / units as f32;
    let palettes = font.color_palettes();
    let palette = palettes.get(0);
    let mut canvas = Canvas {
        font,
        location,
        colors: palette.as_ref().map_or(&[], |p| p.colors()),
        transforms: vec![Transform::from_row(scale, 0.0, 0.0, -scale, -left, top)],
        clips: vec![None],
        layers: vec![Pixmap::new(width, height)?],
    };
    color.paint(location, &mut canvas).ok()?;
    let picture: Vec<u8> = canvas
        .layers
        .first()?
        .pixels()
        .iter()
        .flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect();
    Some(ColorGlyph {
        picture: picture.into(),
        width,
        height,
        left: left as i32,
        top: top as i32,
    })
}

struct Canvas<'a> {
    font: &'a FontRef<'a>,
    location: LocationRef<'a>,
    colors: &'a [color::Color],
    transforms: Vec<Transform>,
    clips: Vec<Option<Mask>>,
    layers: Vec<Pixmap>,
}

impl Canvas<'_> {
    fn transform(&self) -> Transform {
        *self.transforms.last().unwrap()
    }

    fn outline(&self, glyph: GlyphId) -> Option<Path> {
        let mut pen = Pen(PathBuilder::new());
        let settings = DrawSettings::unhinted(Size::unscaled(), self.location);
        let outlines = self.font.outline_glyphs();
        outlines.get(glyph)?.draw(settings, &mut pen).ok()?;
        pen.0.finish()
    }

    fn color(&self, index: u16, alpha: f32) -> Color {
        let color = self
            .colors
            .get(index as usize)
            .filter(|_| index != TEXT_COLOR);
        let [r, g, b, a] = color.map_or([255; 4], |c| [c.red, c.green, c.blue, c.alpha]);
        let alpha = (a as f32 / 255.0 * alpha).clamp(0.0, 1.0);
        let [r, g, b] = [r, g, b].map(|v| v as f32 / 255.0);
        Color::from_rgba(r, g, b, alpha).unwrap_or(Color::TRANSPARENT)
    }

    fn stops(&self, stops: &[ColorStop]) -> Vec<GradientStop> {
        stops
            .iter()
            .map(|s| GradientStop::new(s.offset, self.color(s.palette_index, s.alpha)))
            .collect()
    }

    fn shader(&self, brush: Brush, transform: Transform) -> Option<Shader<'static>> {
        match brush {
            Brush::Solid {
                palette_index,
                alpha,
            } => Some(Shader::SolidColor(self.color(palette_index, alpha))),
            Brush::LinearGradient {
                p0,
                p1,
                color_stops,
                extend,
            } => LinearGradient::new(
                Point::from_xy(p0.x, p0.y),
                Point::from_xy(p1.x, p1.y),
                self.stops(color_stops),
                spread(extend),
                transform,
            ),
            Brush::RadialGradient {
                c0,
                r0,
                c1,
                r1,
                color_stops,
                extend,
            } => RadialGradient::new(
                Point::from_xy(c0.x, c0.y),
                r0.max(0.0),
                Point::from_xy(c1.x, c1.y),
                r1.max(0.0),
                self.stops(color_stops),
                spread(extend),
                transform,
            ),
            Brush::SweepGradient {
                c0,
                start_angle,
                end_angle,
                color_stops,
                extend,
            } => {
                let mut stops = color_stops.to_vec();
                if start_angle > end_angle {
                    stops.reverse();
                    for stop in &mut stops {
                        stop.offset = 1.0 - stop.offset;
                    }
                }
                // The angles go clockwise, and the font's own space is upside down.
                let turned = Transform::from_row(1.0, 0.0, 0.0, -1.0, 0.0, 2.0 * c0.y);
                SweepGradient::new(
                    Point::from_xy(c0.x, c0.y),
                    start_angle.min(end_angle),
                    start_angle.max(end_angle),
                    self.stops(&stops),
                    spread(extend),
                    transform.pre_concat(turned),
                )
            }
        }
    }
}

impl ColorPainter for Canvas<'_> {
    fn push_transform(&mut self, own: color::Transform) {
        self.transforms
            .push(self.transform().pre_concat(matrix(own)));
    }

    fn pop_transform(&mut self) {
        self.transforms.pop();
    }

    fn push_clip_glyph(&mut self, glyph: GlyphId) {
        let transform = self.transform();
        let mut clip = self.clips.last().cloned().flatten();
        if let Some(path) = self.outline(glyph) {
            if let Some(clip) = &mut clip {
                clip.intersect_path(&path, FillRule::Winding, true, transform);
            } else {
                let size = &self.layers[0];
                clip = Mask::new(size.width(), size.height());
                if let Some(clip) = &mut clip {
                    clip.fill_path(&path, FillRule::Winding, true, transform);
                }
            }
        }
        self.clips.push(clip);
    }

    /// The picture is as large as the glyph's box, which is the only one there is.
    fn push_clip_box(&mut self, _: BoundingBox) {
        self.clips.push(self.clips.last().cloned().flatten());
    }

    fn pop_clip(&mut self) {
        self.clips.pop();
    }

    fn fill(&mut self, brush: Brush) {
        let Some(shader) = self.shader(brush, self.transform()) else {
            return;
        };
        let paint = Paint {
            shader,
            ..Default::default()
        };
        let mask = self.clips.last().and_then(|c| c.as_ref());
        let layer = self.layers.last_mut().unwrap();
        let (width, height) = (layer.width() as f32, layer.height() as f32);
        if let Some(whole) = Rect::from_xywh(0.0, 0.0, width, height) {
            layer.fill_rect(whole, &paint, Transform::identity(), mask);
        }
    }

    fn fill_glyph(&mut self, glyph: GlyphId, own: Option<color::Transform>, brush: Brush) {
        // The path's transform applies to its shader as well.
        let shader = self.shader(brush, own.map_or(Transform::identity(), matrix));
        let (Some(path), Some(shader)) = (self.outline(glyph), shader) else {
            return;
        };
        let transform = self.transform();
        let paint = Paint {
            shader,
            ..Default::default()
        };
        let mask = self.clips.last().and_then(|c| c.as_ref());
        let layer = self.layers.last_mut().unwrap();
        layer.fill_path(&path, &paint, FillRule::Winding, transform, mask);
    }

    fn push_layer(&mut self, _: CompositeMode) {
        let size = &self.layers[0];
        let layer = Pixmap::new(size.width(), size.height()).unwrap();
        self.layers.push(layer);
    }

    fn pop_layer_with_mode(&mut self, mode: CompositeMode) {
        let Some(layer) = self.layers.pop() else {
            return;
        };
        let paint = PixmapPaint {
            blend_mode: blend(mode),
            ..Default::default()
        };
        let mask = self.clips.last().and_then(|c| c.as_ref());
        if let Some(below) = self.layers.last_mut() {
            below.draw_pixmap(0, 0, layer.as_ref(), &paint, Transform::identity(), mask);
        }
    }
}

struct Pen(PathBuilder);

impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to(x, y);
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.0.quad_to(cx, cy, x, y);
    }
    fn curve_to(&mut self, ax: f32, ay: f32, bx: f32, by: f32, x: f32, y: f32) {
        self.0.cubic_to(ax, ay, bx, by, x, y);
    }
    fn close(&mut self) {
        self.0.close();
    }
}

fn matrix(t: color::Transform) -> Transform {
    Transform::from_row(t.xx, t.yx, t.xy, t.yy, t.dx, t.dy)
}

fn spread(extend: Extend) -> SpreadMode {
    match extend {
        Extend::Repeat => SpreadMode::Repeat,
        Extend::Reflect => SpreadMode::Reflect,
        _ => SpreadMode::Pad,
    }
}

fn blend(mode: CompositeMode) -> BlendMode {
    match mode {
        CompositeMode::Clear => BlendMode::Clear,
        CompositeMode::Src => BlendMode::Source,
        CompositeMode::Dest => BlendMode::Destination,
        CompositeMode::DestOver => BlendMode::DestinationOver,
        CompositeMode::SrcIn => BlendMode::SourceIn,
        CompositeMode::DestIn => BlendMode::DestinationIn,
        CompositeMode::SrcOut => BlendMode::SourceOut,
        CompositeMode::DestOut => BlendMode::DestinationOut,
        CompositeMode::SrcAtop => BlendMode::SourceAtop,
        CompositeMode::DestAtop => BlendMode::DestinationAtop,
        CompositeMode::Xor => BlendMode::Xor,
        CompositeMode::Plus => BlendMode::Plus,
        CompositeMode::Screen => BlendMode::Screen,
        CompositeMode::Overlay => BlendMode::Overlay,
        CompositeMode::Darken => BlendMode::Darken,
        CompositeMode::Lighten => BlendMode::Lighten,
        CompositeMode::ColorDodge => BlendMode::ColorDodge,
        CompositeMode::ColorBurn => BlendMode::ColorBurn,
        CompositeMode::HardLight => BlendMode::HardLight,
        CompositeMode::SoftLight => BlendMode::SoftLight,
        CompositeMode::Difference => BlendMode::Difference,
        CompositeMode::Exclusion => BlendMode::Exclusion,
        CompositeMode::Multiply => BlendMode::Multiply,
        CompositeMode::HslHue => BlendMode::Hue,
        CompositeMode::HslSaturation => BlendMode::Saturation,
        CompositeMode::HslColor => BlendMode::Color,
        CompositeMode::HslLuminosity => BlendMode::Luminosity,
        _ => BlendMode::SourceOver,
    }
}
