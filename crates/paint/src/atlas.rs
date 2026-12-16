use kurbo::{Affine, BezPath, PathEl, Point, Rect};
use peniko::{Blob, Fill, FontData};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use swash::scale::image::Content;
use swash::scale::{Render, ScaleContext, Source, StrikeWith};
use swash::zeno::{self, Command, Format, Mask, Style, Vector};
use swash::{CacheKey, FontRef};

pub const SIZE: usize = 1024;

#[derive(Clone, Copy)]
pub struct Entry {
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
    pub left: i32,
    pub top: i32,
}

impl Entry {
    pub fn uv(&self) -> Rect {
        let place = |v: u16| v as f64 / SIZE as f64;
        Rect::new(
            place(self.x),
            place(self.y),
            place(self.x + self.width),
            place(self.y + self.height),
        )
    }
}

/// A glyph with colours of its own, as emoji have.
#[derive(Clone)]
pub struct ColorGlyph {
    pub picture: Blob<u8>,
    pub width: u32,
    pub height: u32,
    pub left: i32,
    pub top: i32,
}

#[derive(Clone)]
pub enum Drawn {
    Mask(Entry),
    Color(ColorGlyph),
}

#[derive(PartialEq, Eq, Hash)]
struct GlyphKey {
    font: u64,
    index: u32,
    glyph: u32,
    size: u32,
    quarter: u8,
    coords: u64,
}

#[derive(Default)]
struct Shelf {
    x: usize,
    y: usize,
    height: usize,
}

/// Glyphs and paths rasterised once into a texture of one channel.
pub struct Atlas {
    pub pixels: Vec<u8>,
    glyphs: HashMap<GlyphKey, Option<Drawn>>,
    paths: HashMap<u64, Option<Entry>>,
    scaler: ScaleContext,
    fonts: HashMap<(u64, u32), (u32, CacheKey)>,
    shelf: Shelf,
    /// The rows changed since the last upload.
    pub dirty: Option<(usize, usize)>,
    pub full: bool,
}

impl Default for Atlas {
    fn default() -> Self {
        Self {
            pixels: vec![0; SIZE * SIZE],
            glyphs: HashMap::new(),
            paths: HashMap::new(),
            scaler: ScaleContext::new(),
            fonts: HashMap::new(),
            shelf: Shelf::default(),
            dirty: None,
            full: false,
        }
    }
}

/// Glyphs further apart than a quarter of a pixel look different.
fn quarter(v: f64) -> u8 {
    ((v - v.floor()) * 4.0) as u8 & 3
}

impl Atlas {
    pub fn clear(&mut self) {
        self.glyphs.clear();
        self.paths.clear();
        self.pixels.fill(0);
        self.shelf = Shelf::default();
        self.dirty = Some((0, SIZE));
        self.full = false;
    }

    fn place(&mut self, placement: zeno::Placement, data: &[u8]) -> Option<Entry> {
        let (width, height) = (placement.width as usize, placement.height as usize);
        if width == 0 || height == 0 {
            return None;
        }
        // A clear pixel between entries keeps filtering from mixing them.
        if self.shelf.x + width + 1 > SIZE {
            self.shelf = Shelf {
                x: 0,
                y: self.shelf.y + self.shelf.height + 1,
                height: 0,
            };
        }
        let Shelf { x, y, .. } = self.shelf;
        if x + width + 1 > SIZE || y + height + 1 > SIZE {
            self.full = true;
            return None;
        }
        for row in 0..height {
            let to = (y + row) * SIZE + x;
            self.pixels[to..to + width].copy_from_slice(&data[row * width..(row + 1) * width]);
        }
        self.shelf.x += width + 1;
        self.shelf.height = self.shelf.height.max(height);
        let (from, to) = self.dirty.unwrap_or((y, y + height));
        self.dirty = Some((from.min(y), to.max(y + height)));
        Some(Entry {
            x: x as u16,
            y: y as u16,
            width: width as u16,
            height: height as u16,
            left: placement.left,
            top: placement.top,
        })
    }

    pub fn glyph(
        &mut self,
        font: &FontData,
        glyph: u32,
        size: f32,
        coords: &[i16],
        x: f64,
    ) -> Option<Drawn> {
        let mut hasher = DefaultHasher::new();
        coords.hash(&mut hasher);
        let quarter = quarter(x);
        let key = GlyphKey {
            font: font.data.id(),
            index: font.index,
            glyph,
            size: (size * 8.0) as u32,
            quarter,
            coords: hasher.finish(),
        };
        if let Some(drawn) = self.glyphs.get(&key) {
            return drawn.clone();
        }
        let data = font.data.as_ref();
        let (offset, cache) = *self.fonts.entry((key.font, font.index)).or_insert_with(|| {
            let f = FontRef::from_index(data, font.index as usize).unwrap();
            (f.offset, f.key)
        });
        let font = FontRef {
            data,
            offset,
            key: cache,
        };
        let mut scaler = self
            .scaler
            .builder(font)
            .size(size)
            .hint(false)
            .normalized_coords(coords)
            .build();
        let image = Render::new(&[
            Source::ColorOutline(0),
            Source::ColorBitmap(StrikeWith::BestFit),
            Source::Outline,
        ])
        .format(Format::Alpha)
        .offset(Vector::new(quarter as f32 / 4.0, 0.0))
        .render(&mut scaler, glyph as u16);
        let drawn = image.and_then(|image| {
            if image.content != Content::Color {
                return self.place(image.placement, &image.data).map(Drawn::Mask);
            }
            let placement = image.placement;
            Some(Drawn::Color(ColorGlyph {
                picture: image.data.into(),
                width: placement.width,
                height: placement.height,
                left: placement.left,
                top: placement.top,
            }))
        });
        self.glyphs.insert(key, drawn.clone());
        drawn
    }

    /// A filled path, placed from the whole pixel its transform puts it at.
    pub fn path(&mut self, path: &BezPath, rule: Fill, transform: Affine) -> Option<Entry> {
        let [a, b, c, d, e, f] = transform.as_coeffs();
        let (qx, qy) = (quarter(e), quarter(f));
        let mut hasher = DefaultHasher::new();
        for el in path.elements() {
            std::mem::discriminant(el).hash(&mut hasher);
            let (points, n) = points_of(el);
            for p in &points[..n] {
                (p.x.to_bits(), p.y.to_bits()).hash(&mut hasher);
            }
        }
        for v in [a, b, c, d] {
            ((v * 256.0) as i64).hash(&mut hasher);
        }
        (qx, qy, rule == Fill::NonZero).hash(&mut hasher);
        let key = hasher.finish();
        if let Some(entry) = self.paths.get(&key) {
            return *entry;
        }
        let local = Affine::new([a, b, c, d, qx as f64 / 4.0, qy as f64 / 4.0]);
        let at = |p: Point| {
            let p = local * p;
            Vector::new(p.x as f32, p.y as f32)
        };
        let commands: Vec<Command> = path
            .elements()
            .iter()
            .map(|el| match *el {
                PathEl::MoveTo(p) => Command::MoveTo(at(p)),
                PathEl::LineTo(p) => Command::LineTo(at(p)),
                PathEl::QuadTo(a, b) => Command::QuadTo(at(a), at(b)),
                PathEl::CurveTo(a, b, c) => Command::CurveTo(at(a), at(b), at(c)),
                PathEl::ClosePath => Command::Close,
            })
            .collect();
        let rule = match rule {
            Fill::NonZero => zeno::Fill::NonZero,
            Fill::EvenOdd => zeno::Fill::EvenOdd,
        };
        let (data, placement) = Mask::new(commands.as_slice())
            .style(Style::Fill(rule))
            .format(Format::Alpha)
            .render();
        let entry = self.place(placement, &data);
        self.paths.insert(key, entry);
        entry
    }
}

fn points_of(el: &PathEl) -> ([Point; 3], usize) {
    let none = Point::ZERO;
    match *el {
        PathEl::MoveTo(p) | PathEl::LineTo(p) => ([p, none, none], 1),
        PathEl::QuadTo(a, b) => ([a, b, none], 2),
        PathEl::CurveTo(a, b, c) => ([a, b, c], 3),
        PathEl::ClosePath => ([none; 3], 0),
    }
}
