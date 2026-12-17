use crate::gl::{bytes_of, fill, texture};
use crate::glass::Glass;
use crate::offscreen::{Offscreen, Part, View};
use crate::pictures::{Pictures, key_of, premultiplied};
use crate::programs::Programs;
use crate::scene::{Batch, MASKS, Memory, PictureUse, Scene, Vertex};
use crate::{atlas, ramps};
use glow::HasContext;
use std::collections::HashMap;
use std::time::Instant;

/// What pictures may take on the GPU before some are let go.
const PICTURE_BUDGET: usize = 64 << 20;
/// What one frame uploads of pictures, more than which takes a TV's GPU longer than a frame lasts.
const UPLOAD_BUDGET: usize = 4 << 20;

struct GlassParts {
    from: Option<glow::UniformLocation>,
    last: Option<glow::UniformLocation>,
    bend: Option<glow::UniformLocation>,
    colors: Option<glow::UniformLocation>,
    added: Option<glow::UniformLocation>,
}

impl GlassParts {
    unsafe fn new(gl: &glow::Context, program: glow::Program) -> Self {
        let find = |name| unsafe { gl.get_uniform_location(program, name) };
        Self {
            from: find("uFrom"),
            last: find("uLast"),
            bend: find("uBend"),
            colors: find("uColors"),
            added: find("uAdded"),
        }
    }
}

struct Held {
    texture: glow::Texture,
    width: u32,
    blur: f32,
    opaque: bool,
    bytes: usize,
    used: u64,
}

#[derive(Default, Clone, Debug)]
pub struct FrameStats {
    pub paint_ms: f64,
    pub submit_ms: f64,
    pub quads: usize,
    pub draws: usize,
    pub overdraw: f64,
    pub pictures: usize,
    pub picture_mb: f64,
    /// Pictures still being decoded.
    pub waiting: usize,
    pub skipped_layers: u32,
    /// Masks, and what is behind glasses, that had to be drawn again.
    pub redrawn: usize,
}

struct Parts {
    glasses: Vec<Glass>,
    cuts: Vec<(Part, Vec<Batch>)>,
}

/// Part of the page that is left clear, in device pixels.
pub struct Hole {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
    /// Its corners' radii, clockwise from the top left.
    pub radii: [f32; 4],
}

/// The GPU may still be reading the last frames' buffers.
const BUFFERS: usize = 3;

pub struct Painter {
    gl: glow::Context,
    programs: Programs,
    glass_parts: GlassParts,
    arrays: [(glow::VertexArray, glow::Buffer); BUFFERS],
    indices: glow::Buffer,
    indexed_quads: usize,
    atlas: glow::Texture,
    ramps: glow::Texture,
    /// Drawn in place of a picture that isn't there yet.
    blank: glow::Texture,
    pictures: HashMap<u64, Held>,
    behind: Offscreen,
    cuts: Offscreen,
    memory: Memory,
    vertices: Vec<Vertex>,
    frame: u64,
    /// Of the memory the atlas texture was made for.
    generation: u64,
    /// What the screen is cleared to.
    backdrop: [f32; 4],
    see_through: bool,
}

impl Painter {
    /// `see_through` leaves what isn't painted clear, for what is beneath.
    pub fn new(gl: glow::Context, see_through: bool) -> Result<Self, String> {
        unsafe {
            let programs = Programs::new(&gl)?;
            let indices = gl.create_buffer()?;
            let mut arrays = Vec::with_capacity(BUFFERS);
            for _ in 0..BUFFERS {
                arrays.push(vertex_array(&gl, indices)?);
            }
            let atlas = texture(&gl, glow::R8, atlas::SIZE as u32, atlas::SIZE as u32)?;
            let ramps = texture(&gl, glow::RGBA8, ramps::WIDTH as u32, ramps::ROWS as u32)?;
            let blank = texture(&gl, glow::RGBA8, 1, 1)?;
            fill(&gl, 0, 1, 1, glow::RGBA, &[0; 4]);
            gl.enable(glow::BLEND);
            gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
            Ok(Self {
                glass_parts: GlassParts::new(&gl, programs.glass.program),
                programs,
                arrays: arrays.try_into().unwrap(),
                indices,
                indexed_quads: 0,
                atlas,
                ramps,
                blank,
                pictures: HashMap::new(),
                behind: Offscreen::new(&gl)?,
                cuts: Offscreen::new(&gl)?,
                memory: Memory::default(),
                vertices: Vec::new(),
                frame: 0,
                generation: 0,
                backdrop: [0.0; 4],
                see_through,
                gl,
            })
        }
    }

    /// Draws what `paint` paints, which may be asked to paint twice, and clears `hole` out of it.
    pub fn draw(
        &mut self,
        (width, height): (u32, u32),
        hole: Option<&Hole>,
        pictures: &dyn Pictures,
        mut paint: impl FnMut(&mut Scene<'_>),
    ) -> FrameStats {
        let started = Instant::now();
        self.frame += 1;
        self.memory.next_frame();
        let (w, h) = (width as f64, height as f64);
        let mut tries = 0;
        let mut scene = loop {
            let mut scene = Scene::new(&mut self.memory, &mut self.vertices, w, h);
            paint(&mut scene);
            tries += 1;
            if tries == 1 && scene.ran_out_of_room() {
                drop(scene);
                self.memory.start_over();
                continue;
            }
            break scene;
        };
        let (backdrop, batches) =
            scene.batches(|id| self.pictures.get(&id).is_some_and(|p| p.opaque));
        let empty = [0, 0, 0, if self.see_through { 0 } else { 255 }];
        self.backdrop = backdrop.unwrap_or(empty).map(|v| v as f32 / 255.0);
        let wanted = std::mem::take(&mut scene.pictures);
        let cuts = std::mem::take(&mut scene.cuts);
        let parts = Parts {
            glasses: std::mem::take(&mut scene.glasses),
            cuts: cuts.into_iter().map(|cut| scene.cut_batches(cut)).collect(),
        };
        let end = scene.len();
        if let Some(hole) = hole {
            scene.hole(hole);
        }
        let mut stats = FrameStats {
            overdraw: scene.covered / (w * h),
            skipped_layers: scene.skipped_layers,
            draws: batches.len(),
            ..Default::default()
        };
        stats.quads = self.vertices.len() / 4;
        stats.paint_ms = started.elapsed().as_secs_f64() * 1e3;

        let started = Instant::now();
        unsafe {
            self.upload_shared();
            stats.waiting = self.upload_pictures(wanted, pictures);
            self.upload_quads();
            stats.redrawn = self.draw_cuts(&parts) + self.draw_behind(&parts, &batches);
            self.clear_screen(width, height);
            self.draw_batches(screen(width, height), &batches, &parts);
            if hole.is_some() {
                self.cut(screen(width, height), end);
            }
            self.programs.make_wanted(&self.gl);
        }
        self.let_go();
        self.behind.let_go(&self.gl, self.frame);
        self.cuts.let_go(&self.gl, self.frame);
        stats.submit_ms = started.elapsed().as_secs_f64() * 1e3;
        stats.pictures = self.pictures.len();
        stats.picture_mb = self.held() as f64 / 1e6;
        stats
    }

    fn held(&self) -> usize {
        self.pictures.values().map(|p| p.bytes).sum()
    }

    unsafe fn upload_shared(&mut self) {
        let gl = &self.gl;
        unsafe {
            if self.generation != self.memory.generation {
                self.generation = self.memory.generation;
                // The GPU may still be drawing a frame with what the old one held.
                if let Ok(atlas) = texture(gl, glow::R8, atlas::SIZE as u32, atlas::SIZE as u32) {
                    gl.delete_texture(std::mem::replace(&mut self.atlas, atlas));
                }
            }
            if let Some((from, to)) = self.memory.atlas.dirty.take() {
                gl.active_texture(glow::TEXTURE1);
                gl.bind_texture(glow::TEXTURE_2D, Some(self.atlas));
                let rows = &self.memory.atlas.pixels[from * atlas::SIZE..to * atlas::SIZE];
                fill(
                    gl,
                    from,
                    atlas::SIZE as u32,
                    (to - from) as u32,
                    glow::RED,
                    rows,
                );
            }
            let ramps = &mut self.memory.ramps;
            let from = ramps.uploaded;
            if from < ramps.rows.len() {
                gl.active_texture(glow::TEXTURE2);
                gl.bind_texture(glow::TEXTURE_2D, Some(self.ramps));
                let rows = ramps.rows[from..].as_flattened().as_flattened();
                let count = ramps.rows.len() - from;
                fill(
                    gl,
                    from,
                    ramps::WIDTH as u32,
                    count as u32,
                    glow::RGBA,
                    rows,
                );
                ramps.uploaded = ramps.rows.len();
            }
            gl.active_texture(glow::TEXTURE0);
        }
    }

    /// Answers with how many are still on their way.
    unsafe fn upload_pictures(
        &mut self,
        wanted: HashMap<u64, PictureUse>,
        pictures: &dyn Pictures,
    ) -> usize {
        let mut waiting = 0;
        let mut uploaded = 0;
        for (id, picture) in wanted {
            // One drawn a good deal larger than it was decoded for is decoded again.
            let needed = picture.drawn.0.min(picture.width);
            if self.pictures.get(&id).is_some_and(|p| {
                p.blur == picture.blur && (p.blur > 0.0 || p.width * 5 / 4 >= needed)
            }) {
                continue;
            }
            let pixels = needed as usize * picture.drawn.1.min(picture.height) as usize;
            if uploaded > 0 && uploaded + pixels * 4 > UPLOAD_BUDGET {
                waiting += 1;
                continue;
            }
            let decoded;
            let own;
            let (width, height, rgba, opaque) = match key_of(picture.data.data()) {
                Some(key) => {
                    let Some(pixels) = pictures.take(key, picture.drawn, picture.blur) else {
                        waiting += 1;
                        continue;
                    };
                    decoded = pixels;
                    (
                        decoded.width,
                        decoded.height,
                        &decoded.rgba[..],
                        decoded.opaque,
                    )
                }
                None => {
                    own = premultiplied(picture.data.data());
                    (picture.width, picture.height, &own[..], false)
                }
            };
            unsafe {
                let Ok(texture) = texture(&self.gl, glow::RGBA8, width, height) else {
                    continue;
                };
                fill(&self.gl, 0, width, height, glow::RGBA, rgba);
                uploaded += rgba.len();
                let held = Held {
                    texture,
                    width,
                    blur: picture.blur,
                    opaque,
                    bytes: rgba.len(),
                    used: self.frame,
                };
                if let Some(old) = self.pictures.insert(id, held) {
                    self.gl.delete_texture(old.texture);
                }
            }
        }
        waiting
    }

    /// Past the budget, an old backdrop goes before twenty cards that take as much.
    fn let_go(&mut self) {
        let mut held = self.held();
        while held > PICTURE_BUDGET {
            let weight = |p: &Held| (self.frame - p.used) * p.bytes as u64;
            let heaviest = self.pictures.iter().max_by_key(|(_, p)| weight(p));
            let Some((&id, _)) = heaviest.filter(|(_, p)| p.used + 2 < self.frame) else {
                return;
            };
            let gone = self.pictures.remove(&id).unwrap();
            held -= gone.bytes;
            unsafe { self.gl.delete_texture(gone.texture) };
        }
    }

    unsafe fn upload_quads(&mut self) {
        let gl = &self.gl;
        let quads = self.vertices.len() / 4;
        unsafe {
            if quads > self.indexed_quads {
                self.indexed_quads = quads.next_power_of_two().max(2048);
                let corners = |q: u32| [0, 1, 2, 2, 1, 3].map(|i| q * 4 + i);
                let list: Vec<u32> = (0..self.indexed_quads as u32).flat_map(corners).collect();
                gl.bind_vertex_array(Some(self.arrays[0].0));
                gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(self.indices));
                gl.buffer_data_u8_slice(
                    glow::ELEMENT_ARRAY_BUFFER,
                    bytes_of(&list),
                    glow::STATIC_DRAW,
                );
            }
            let (array, buffer) = self.arrays[self.frame as usize % BUFFERS];
            gl.bind_vertex_array(Some(array));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(buffer));
            gl.buffer_data_u8_slice(
                glow::ARRAY_BUFFER,
                bytes_of(&self.vertices),
                glow::STREAM_DRAW,
            );
            gl.active_texture(glow::TEXTURE1);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.atlas));
            gl.active_texture(glow::TEXTURE2);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.ramps));
            gl.active_texture(glow::TEXTURE0);
        }
    }

    unsafe fn set_backdrop(&self) {
        let [r, g, b, a] = self.backdrop;
        unsafe { self.gl.clear_color(r, g, b, a) };
    }

    unsafe fn draw_cuts(&mut self, parts: &Parts) -> usize {
        let mut redrawn = 0;
        for (i, (part, batches)) in parts.cuts.iter().enumerate() {
            let key = self.key_of(part, batches);
            if !self.cuts.is_stale(i, key, self.frame) {
                continue;
            }
            redrawn += 1;
            unsafe {
                let Some(view) = self.cuts.begin(&self.gl, i, part) else {
                    continue;
                };
                self.gl.clear_color(0.0, 0.0, 0.0, 0.0);
                self.draw_part(view, batches, parts);
            }
        }
        redrawn
    }

    unsafe fn draw_part(&mut self, view: View, batches: &[Batch], parts: &Parts) {
        unsafe {
            self.gl
                .viewport(0, 0, view.width as i32, view.height as i32);
            self.gl.clear(glow::COLOR_BUFFER_BIT);
            self.draw_batches(view.transform, batches, parts);
        }
    }

    unsafe fn clear_screen(&self, width: u32, height: u32) {
        unsafe {
            self.gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            self.gl.viewport(0, 0, width as i32, height as i32);
            self.gl.clear(glow::COLOR_BUFFER_BIT);
        }
    }

    /// Draws what is behind each glass to a texture of its own before the screen is drawn at all, as
    /// many GPUs are slow to read back what they are drawing. Says how many had changed.
    unsafe fn draw_behind(&mut self, parts: &Parts, batches: &[Batch]) -> usize {
        let mut redrawn = 0;
        unsafe { self.set_backdrop() };
        for (i, glass) in parts.glasses.iter().enumerate() {
            let is_shown = batches.iter().any(|b| b.glass == Some(i as u16));
            let count = batches.partition_point(|b| (b.first as usize) < glass.first);
            let (below, part) = (&batches[..count], &glass.behind);
            if !is_shown {
                continue;
            }
            let key = self.key_of(part, below);
            if !self.behind.is_stale(i, key, self.frame) {
                continue;
            }
            redrawn += 1;
            unsafe {
                let Some(view) = self.behind.begin(&self.gl, i, part) else {
                    continue;
                };
                self.draw_part(view, below, parts);
                self.behind.finish(&self.gl, i, part);
            }
        }
        redrawn
    }
    fn key_of(&self, part: &Part, batches: &[Batch]) -> u64 {
        let mut key = Key(1);
        let area = part.area;
        let edges = [area.x0, area.y0, area.x1, area.y1].map(|v| v as f32);
        key.add(bytes_of(&[edges]));
        key.add(bytes_of(&[part.blur]));
        key.add(&self.memory.generation.to_le_bytes());
        key.add(bytes_of(&self.backdrop));
        for batch in batches {
            let texture = batch
                .picture
                .and_then(|id| Some(self.pictures.get(&id)?.texture.0.get()));
            let behind = batch.glass.map(|i| self.behind.key(i as usize));
            let cut = batch.cut.map(|i| self.cuts.key(i as usize));
            let mut is_new = true;
            for quad in batch.first..batch.first + batch.count {
                let corners = &self.vertices[quad as usize * 4..][..4];
                let ([x0, y0], [x1, y1]) = (corners[0].pos, corners[3].pos);
                if x1 <= edges[0] || y1 <= edges[1] || x0 >= edges[2] || y0 >= edges[3] {
                    continue;
                }
                if std::mem::take(&mut is_new) {
                    key.add(&texture.unwrap_or(0).to_le_bytes());
                    key.add(&behind.unwrap_or(0).to_le_bytes());
                    key.add(&cut.unwrap_or(0).to_le_bytes());
                    for mask in batch.masks {
                        key.add(bytes_of(&[mask.a, mask.b, mask.c, mask.row as f32]));
                    }
                }
                key.add(bytes_of(corners));
            }
        }
        key.0
    }

    unsafe fn draw_batches(&mut self, view: [f32; 4], batches: &[Batch], parts: &Parts) {
        let gl = &self.gl;
        let (mut drawing, mut masks, mut cut) = (None, None, None);
        for batch in batches {
            let program = self.programs.of(batch);
            unsafe {
                if drawing != Some(program.program) {
                    (drawing, masks, cut) = (Some(program.program), None, None);
                    gl.use_program(Some(program.program));
                    gl.uniform_4_f32_slice(program.view.as_ref(), &view);
                }
                let mut is_opaque = batch.is_opaque;
                if let Some(id) = batch.picture {
                    let held = self.pictures.get_mut(&id);
                    is_opaque &= held.as_ref().is_some_and(|p| p.opaque);
                    let texture = held.map(|p| {
                        p.used = self.frame;
                        p.texture
                    });
                    gl.bind_texture(glow::TEXTURE_2D, Some(texture.unwrap_or(self.blank)));
                }
                if let Some(i) = batch.glass {
                    let i = i as usize;
                    let bends = batch.picture.is_some();
                    let glass = &parts.glasses[i];
                    if !show_glass(gl, &self.glass_parts, &self.behind, i, glass, bends) {
                        continue;
                    }
                }
                if cut != Some(batch.cut) {
                    cut = Some(batch.cut);
                    let cut = batch.cut.map(|i| i as usize);
                    let place = cut.and_then(|i| self.cuts.place(i, &parts.cuts[i].0));
                    gl.uniform_1_i32(program.is_cut.as_ref(), place.is_some() as i32);
                    if let Some(place) = place {
                        gl.active_texture(glow::TEXTURE4);
                        gl.bind_texture(glow::TEXTURE_2D, Some(place.texture));
                        gl.active_texture(glow::TEXTURE0);
                        gl.uniform_4_f32_slice(program.cut_from.as_ref(), &place.from);
                        gl.uniform_2_f32_slice(program.cut_last.as_ref(), &place.last);
                    }
                }
                if masks != Some(batch.masks) {
                    masks = Some(batch.masks);
                    let count = batch.masks.iter().filter(|m| m.row > 0).count();
                    gl.uniform_1_i32(program.masks.as_ref(), count as i32);
                    if count > 0 {
                        let values: [[f32; 4]; MASKS] =
                            batch.masks.map(|m| [m.a, m.b, m.c, m.row as f32]);
                        gl.uniform_4_f32_slice(program.mask.as_ref(), values.as_flattened());
                    }
                }
                // Blending has the GPU read and draw what is beneath, for nothing here.
                if is_opaque {
                    gl.disable(glow::BLEND);
                }
                let (first, count) = (batch.first as i32 * 24, batch.count as i32 * 6);
                gl.draw_elements(glow::TRIANGLES, count, glow::UNSIGNED_INT, first);
                if is_opaque {
                    gl.enable(glow::BLEND);
                }
            }
        }
    }
    unsafe fn cut(&self, view: [f32; 4], first: usize) {
        let gl = &self.gl;
        let count = (self.vertices.len() / 4 - first) as i32;
        let first = first as i32;
        unsafe {
            gl.use_program(Some(self.programs.any.program));
            gl.uniform_4_f32_slice(self.programs.any.view.as_ref(), &view);
            gl.uniform_1_i32(self.programs.any.masks.as_ref(), 0);
            gl.uniform_1_i32(self.programs.any.is_cut.as_ref(), 0);
            gl.blend_func(glow::ZERO, glow::ONE_MINUS_SRC_ALPHA);
            gl.draw_elements(glow::TRIANGLES, count * 6, glow::UNSIGNED_INT, first * 24);
            gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
        }
    }
}

/// Where the vertex shader puts pixels for the whole screen, whose rows OpenGL counts from the bottom.
fn screen(width: u32, height: u32) -> [f32; 4] {
    [2.0 / width as f32, -2.0 / height as f32, -1.0, 1.0]
}

unsafe fn show_glass(
    gl: &glow::Context,
    parts: &GlassParts,
    behind: &Offscreen,
    index: usize,
    glass: &Glass,
    bends: bool,
) -> bool {
    let Some(place) = behind.place(index, &glass.behind) else {
        return false;
    };
    let colors: [[f32; 4]; 4] =
        std::array::from_fn(|column| std::array::from_fn(|row| glass.colors[row][column]));
    let added: [f32; 4] = std::array::from_fn(|row| glass.colors[row][4]);
    let bend = if bends { glass.bend } else { 0.0 };
    unsafe {
        gl.active_texture(glow::TEXTURE3);
        gl.bind_texture(glow::TEXTURE_2D, Some(place.texture));
        gl.active_texture(glow::TEXTURE0);
        gl.uniform_4_f32_slice(parts.from.as_ref(), &place.from);
        gl.uniform_2_f32_slice(parts.last.as_ref(), &place.last);
        gl.uniform_1_f32(parts.bend.as_ref(), bend);
        gl.uniform_matrix_4_f32_slice(parts.colors.as_ref(), false, colors.as_flattened());
        gl.uniform_4_f32_slice(parts.added.as_ref(), &added);
    }
    true
}

struct Key(u64);

impl Key {
    fn add(&mut self, bytes: &[u8]) {
        let (words, rest) = bytes.as_chunks::<8>();
        let mut last = [0; 8];
        last[..rest.len()].copy_from_slice(rest);
        for word in words.iter().chain([&last]) {
            let mixed = self.0.rotate_left(5) ^ u64::from_le_bytes(*word);
            self.0 = mixed.wrapping_mul(0x517c_c1b7_2722_0a95);
        }
    }
}

unsafe fn vertex_array(
    gl: &glow::Context,
    indices: glow::Buffer,
) -> Result<(glow::VertexArray, glow::Buffer), String> {
    unsafe {
        let array = gl.create_vertex_array()?;
        let buffer = gl.create_buffer()?;
        gl.bind_vertex_array(Some(array));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(buffer));
        gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(indices));
        let mut offset = 0;
        // The fields of `Vertex`, with `kind` and `blur` read as one.
        for (i, size) in [2, 2, 4, 3, 4, 4, 4, 4].into_iter().enumerate() {
            let is_color = i == 2;
            let kind = if is_color {
                glow::UNSIGNED_BYTE
            } else {
                glow::FLOAT
            };
            gl.enable_vertex_attrib_array(i as u32);
            gl.vertex_attrib_pointer_f32(
                i as u32,
                size,
                kind,
                is_color,
                size_of::<Vertex>() as i32,
                offset,
            );
            offset += if is_color { 4 } else { size * 4 };
        }
        Ok((array, buffer))
    }
}
