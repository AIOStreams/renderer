use crate::layered;
use kurbo::{Affine, BezPath, PathEl, Point, Rect};
use peniko::{Blob, Fill, FontData};
use skrifa::raw::TableProvider;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use swash::scale::image::Content;
use swash::scale::{Render, ScaleContext, Source, StrikeWith};
use swash::zeno::{self, Command, Format, Mask, Style, Vector};
use swash::{CacheKey, FontRef};

pub const SIZE: usize = 1024;
/// Larger paths are kept in tiles.
pub const TILE: u32 = 128;
pub const LARGEST: f64 = 512.0;
/// A wider one takes a lot of room and looks much the same.
const WIDEST_BLUR: f32 = 10.0;
/// Rows that blurred entries leave to sharp ones, so that a frame with more shadows than fit still shows its text.
const SHARP_ROWS: usize = SIZE / 4;

#[derive(Clone, Copy)]
pub struct Entry {
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
    pub left: i32,
    pub top: i32,
    /// How many times larger it is drawn than it is kept.
    pub shrink: u16,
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

    pub fn size(&self) -> (u32, u32) {
        let shrink = self.shrink as u32;
        (self.width as u32 * shrink, self.height as u32 * shrink)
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
    slant: u32,
}

#[derive(Clone, Copy)]
struct Face {
    offset: u32,
    key: CacheKey,
    /// Whether it may have glyphs made of layers of gradients.
    is_layered: bool,
}

#[derive(Default)]
struct Shelf {
    x: usize,
    y: usize,
    height: usize,
}

/// Glyphs and paths rasterised once into a texture of one channel.
pub struct Atlas {
    pixels: Vec<u8>,
    glyphs: HashMap<GlyphKey, Option<Drawn>>,
    paths: HashMap<u64, Option<Entry>>,
    /// By where the sharp one is and how much they are blurred.
    blurred: HashMap<(u16, u16, u16, u16, u16), Option<Entry>>,
    solid: Option<Entry>,
    scaler: ScaleContext,
    faces: HashMap<(u64, u32), Face>,
    shelf: Shelf,
    /// The rows changed since the last recording.
    dirty: Option<(usize, usize)>,
    pub full: bool,
}

impl Default for Atlas {
    fn default() -> Self {
        Self {
            pixels: vec![0; SIZE * SIZE],
            glyphs: HashMap::new(),
            paths: HashMap::new(),
            blurred: HashMap::new(),
            solid: None,
            scaler: ScaleContext::new(),
            faces: HashMap::new(),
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
        self.blurred.clear();
        self.solid = None;
        self.pixels.fill(0);
        self.shelf = Shelf::default();
        self.dirty = Some((0, SIZE));
        self.full = false;
    }

    /// The rows that changed since it was last asked, and which the first of them is.
    pub fn take_changes(&mut self) -> Option<(usize, Vec<u8>)> {
        let (from, to) = self.dirty.take()?;
        Some((from, self.pixels[from * SIZE..to * SIZE].to_vec()))
    }

    fn place(&mut self, placement: zeno::Placement, data: &[u8]) -> Option<Entry> {
        self.place_above(placement, data, SIZE)
    }

    fn place_above(
        &mut self,
        placement: zeno::Placement,
        data: &[u8],
        rows: usize,
    ) -> Option<Entry> {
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
        if x + width + 1 > SIZE || y + height + 1 > rows {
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
            shrink: 1,
        })
    }

    /// `slant` is how far it leans for each pixel up, for a font that has no italics.
    pub fn glyph(
        &mut self,
        font: &FontData,
        glyph: u32,
        size: f32,
        coords: &[i16],
        slant: f32,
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
            slant: slant.to_bits(),
        };
        if let Some(drawn) = self.glyphs.get(&key) {
            return drawn.clone();
        }
        let data = font.data.as_ref();
        let index = font.index;
        let face = *self.faces.entry((key.font, index)).or_insert_with(|| {
            let f = FontRef::from_index(data, index as usize).unwrap();
            let layered = skrifa::FontRef::from_index(data, index);
            Face {
                offset: f.offset,
                key: f.key,
                is_layered: layered.is_ok_and(|f| f.colr().is_ok_and(|c| c.version() > 0)),
            }
        });
        if face.is_layered
            && let Ok(font) = skrifa::FontRef::from_index(data, index)
            && let Some(drawn) = layered::draw(&font, glyph, size, coords)
        {
            let drawn = Some(Drawn::Color(drawn));
            self.glyphs.insert(key, drawn.clone());
            return drawn;
        }
        let font = FontRef {
            data,
            offset: face.offset,
            key: face.key,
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
        .transform((slant != 0.0).then(|| zeno::Transform::new(1.0, 0.0, slant, 1.0, 0.0, 0.0)))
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

    pub fn blur(&mut self, of: Entry, sigma: f32) -> Option<Entry> {
        let sigma = sigma.min(WIDEST_BLUR);
        let key = (of.x, of.y, of.width, of.height, (sigma * 4.0) as u16);
        if let Some(blurred) = self.blurred.get(&key) {
            return blurred.map(|b| Entry {
                left: of.left + b.left,
                top: of.top + b.top,
                ..b
            });
        }
        // Kept smaller the more it is blurred, which hides the difference, as text shadows would otherwise fill
        // the atlas.
        let shrink = match sigma {
            6.0.. => 4,
            2.5.. => 2,
            _ => 1,
        };
        let sigma = sigma / shrink as f32;
        let margin = (sigma * 2.5).ceil() as usize;
        let width = (of.width as usize).div_ceil(shrink) + 2 * margin;
        let height = (of.height as usize).div_ceil(shrink) + 2 * margin;
        let mut pixels = vec![0.0; width * height];
        let area = (shrink * shrink) as f32;
        for row in 0..of.height as usize {
            let from = (of.y as usize + row) * SIZE + of.x as usize;
            let to = (row / shrink + margin) * width + margin;
            for x in 0..of.width as usize {
                pixels[to + x / shrink] += self.pixels[from + x] as f32 / area;
            }
        }
        let weights: Vec<f32> = (0..=margin)
            .map(|i| (-((i * i) as f32) / (2.0 * sigma * sigma)).exp())
            .collect();
        let sum = weights[0] + 2.0 * weights[1..].iter().sum::<f32>();
        for (count, step, lines, next) in [(width, 1, height, width), (height, width, width, 1)] {
            let sharp = pixels.clone();
            for line in 0..lines {
                for i in 0..count {
                    let at = |i: usize| sharp[line * next + i * step];
                    let near = (1..=margin).map(|d| {
                        let before = if i >= d { at(i - d) } else { 0.0 };
                        let after = if i + d < count { at(i + d) } else { 0.0 };
                        (before + after) * weights[d]
                    });
                    pixels[line * next + i * step] = (at(i) * weights[0] + near.sum::<f32>()) / sum;
                }
            }
        }
        let data: Vec<u8> = pixels.iter().map(|v| (v + 0.5) as u8).collect();
        let placement = zeno::Placement {
            left: -((margin * shrink) as i32),
            top: (margin * shrink) as i32,
            width: width as u32,
            height: height as u32,
        };
        let blurred = self
            .place_above(placement, &data, SIZE - SHARP_ROWS)
            .map(|entry| Entry {
                shrink: shrink as u16,
                ..entry
            });
        self.blurred.insert(key, blurred);
        blurred.map(|b| Entry {
            left: of.left + b.left,
            top: of.top + b.top,
            ..b
        })
    }

    /// A filled path, placed from the whole pixel its transform puts it at, or the tile of it that starts
    /// so far from there.
    pub fn path(
        &mut self,
        path: &BezPath,
        rule: Fill,
        transform: Affine,
        tile: Option<(i32, i32)>,
    ) -> Option<Entry> {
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
        (qx, qy, rule == Fill::NonZero, tile).hash(&mut hasher);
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
        let mut mask = Mask::new(commands.as_slice());
        mask.style(Style::Fill(rule)).format(Format::Alpha);
        if let Some((x, y)) = tile {
            mask.size(TILE, TILE).offset((-x as f32, -y as f32));
        }
        let (data, placement) = mask.render();
        let all = |value: u8| tile.is_some() && data.iter().all(|v| *v == value);
        let entry = if all(0) {
            None
        } else if all(255) {
            self.solid = self.solid.or_else(|| self.place(placement, &data));
            self.solid
        } else {
            self.place(placement, &data)
        };
        self.paths.insert(key, entry);
        entry
    }
}

pub(crate) fn points_of(el: &PathEl) -> ([Point; 3], usize) {
    let none = Point::ZERO;
    match *el {
        PathEl::MoveTo(p) | PathEl::LineTo(p) => ([p, none, none], 1),
        PathEl::QuadTo(a, b) => ([a, b, none], 2),
        PathEl::CurveTo(a, b, c) => ([a, b, c], 3),
        PathEl::ClosePath => ([none; 3], 0),
    }
}
