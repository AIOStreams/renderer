use crate::pictures::{Pictures, key_of, premultiplied};
use crate::scene::{Batch, MASKS, Memory, PictureUse, Scene, Vertex};
use crate::{atlas, ramps};
use glow::{HasContext, PixelUnpackData};
use std::collections::HashMap;
use std::time::Instant;

/// What pictures may take on the GPU before some are let go.
const PICTURE_BUDGET: usize = 64 << 20;

const VERTEX: &str = include_str!("shaders/quad.vert");
const QUADS: &str = include_str!("shaders/quad.frag");
const PICTURE: &str = include_str!("shaders/picture.frag");

struct Program {
    program: glow::Program,
    size: Option<glow::UniformLocation>,
    mask: Option<glow::UniformLocation>,
    masks: Option<glow::UniformLocation>,
}

impl Program {
    unsafe fn new(gl: &glow::Context, fragment: &str) -> Result<Self, String> {
        unsafe {
            let program = gl.create_program()?;
            for (kind, source) in [
                (glow::VERTEX_SHADER, VERTEX),
                (glow::FRAGMENT_SHADER, fragment),
            ] {
                let shader = gl.create_shader(kind)?;
                gl.shader_source(shader, source);
                gl.compile_shader(shader);
                if !gl.get_shader_compile_status(shader) {
                    return Err(gl.get_shader_info_log(shader));
                }
                gl.attach_shader(program, shader);
            }
            gl.link_program(program);
            if !gl.get_program_link_status(program) {
                return Err(gl.get_program_info_log(program));
            }
            gl.use_program(Some(program));
            for (name, unit) in [("uPicture", 0), ("uAtlas", 1), ("uRamps", 2)] {
                gl.uniform_1_i32(gl.get_uniform_location(program, name).as_ref(), unit);
            }
            Ok(Self {
                size: gl.get_uniform_location(program, "uSize"),
                mask: gl.get_uniform_location(program, "uMask"),
                masks: gl.get_uniform_location(program, "uMasks"),
                program,
            })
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
    quads: Program,
    picture: Program,
    arrays: [(glow::VertexArray, glow::Buffer); BUFFERS],
    indices: glow::Buffer,
    indexed_quads: usize,
    atlas: glow::Texture,
    ramps: glow::Texture,
    /// Drawn in place of a picture that isn't there yet.
    blank: glow::Texture,
    pictures: HashMap<u64, Held>,
    memory: Memory,
    vertices: Vec<Vertex>,
    frame: u64,
    see_through: bool,
}

impl Painter {
    /// `see_through` leaves what isn't painted clear, for what is beneath.
    pub fn new(gl: glow::Context, see_through: bool) -> Result<Self, String> {
        unsafe {
            let quads = Program::new(&gl, QUADS)?;
            let picture = Program::new(&gl, PICTURE)?;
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
                quads,
                picture,
                arrays: arrays.try_into().unwrap(),
                indices,
                indexed_quads: 0,
                atlas,
                ramps,
                blank,
                pictures: HashMap::new(),
                memory: Memory::default(),
                vertices: Vec::new(),
                frame: 0,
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
        let batches = scene.batches(|id| self.pictures.get(&id).is_some_and(|p| p.opaque));
        let wanted = std::mem::take(&mut scene.pictures);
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
            self.submit(width, height, &batches);
            if hole.is_some() {
                self.cut(width, height, &batches);
            }
        }
        self.let_go();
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
        for (id, picture) in wanted {
            // One drawn a good deal larger than it was decoded for is decoded again.
            let needed = picture.drawn.0.min(picture.width);
            if self.pictures.get(&id).is_some_and(|p| {
                p.blur == picture.blur && (p.blur > 0.0 || p.width * 5 / 4 >= needed)
            }) {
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

    unsafe fn submit(&mut self, width: u32, height: u32, batches: &[Batch]) {
        let gl = &self.gl;
        unsafe {
            let quads = self.vertices.len() / 4;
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

            gl.viewport(0, 0, width as i32, height as i32);
            gl.clear_color(0.0, 0.0, 0.0, if self.see_through { 0.0 } else { 1.0 });
            gl.clear(glow::COLOR_BUFFER_BIT);
            gl.active_texture(glow::TEXTURE1);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.atlas));
            gl.active_texture(glow::TEXTURE2);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.ramps));
            gl.active_texture(glow::TEXTURE0);

            let mut drawing = None;
            let mut masks = [None, None];
            for batch in batches {
                let program = if batch.plain {
                    &self.picture
                } else {
                    &self.quads
                };
                if drawing != Some(batch.plain) {
                    drawing = Some(batch.plain);
                    gl.use_program(Some(program.program));
                    gl.uniform_2_f32(program.size.as_ref(), width as f32, height as f32);
                }
                if let Some(id) = batch.picture {
                    let texture = self.pictures.get_mut(&id).map(|p| {
                        p.used = self.frame;
                        p.texture
                    });
                    gl.bind_texture(glow::TEXTURE_2D, Some(texture.unwrap_or(self.blank)));
                }
                let set = &mut masks[batch.plain as usize];
                if *set != Some(batch.masks) {
                    *set = Some(batch.masks);
                    let count = batch.masks.iter().filter(|m| m.row > 0).count();
                    gl.uniform_1_i32(program.masks.as_ref(), count as i32);
                    if count > 0 {
                        let values: [[f32; 4]; MASKS] =
                            batch.masks.map(|m| [m.a, m.b, m.c, m.row as f32]);
                        gl.uniform_4_f32_slice(program.mask.as_ref(), values.as_flattened());
                    }
                }
                let (first, count) = (batch.first as i32 * 24, batch.count as i32 * 6);
                gl.draw_elements(glow::TRIANGLES, count, glow::UNSIGNED_INT, first);
            }
        }
    }

    /// Clears what the quads after the last batch cover.
    unsafe fn cut(&self, width: u32, height: u32, batches: &[Batch]) {
        let gl = &self.gl;
        let first = batches.last().map_or(0, |b| b.first + b.count) as i32;
        let count = (self.vertices.len() / 4) as i32 - first;
        unsafe {
            gl.use_program(Some(self.quads.program));
            gl.uniform_2_f32(self.quads.size.as_ref(), width as f32, height as f32);
            gl.uniform_1_i32(self.quads.masks.as_ref(), 0);
            gl.blend_func(glow::ZERO, glow::ONE_MINUS_SRC_ALPHA);
            gl.draw_elements(glow::TRIANGLES, count * 6, glow::UNSIGNED_INT, first * 24);
            gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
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

/// A new texture, left bound.
unsafe fn texture(
    gl: &glow::Context,
    format: u32,
    width: u32,
    height: u32,
) -> Result<glow::Texture, String> {
    unsafe {
        let texture = gl.create_texture()?;
        gl.bind_texture(glow::TEXTURE_2D, Some(texture));
        gl.tex_storage_2d(glow::TEXTURE_2D, 1, format, width as i32, height as i32);
        for (name, value) in [
            (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
            (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
            (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
            (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
        ] {
            gl.tex_parameter_i32(glow::TEXTURE_2D, name, value as i32);
        }
        Ok(texture)
    }
}

/// Fills whole rows of the bound texture, from `row` on.
unsafe fn fill(gl: &glow::Context, row: usize, width: u32, height: u32, format: u32, data: &[u8]) {
    let data = PixelUnpackData::Slice(Some(data));
    unsafe {
        gl.tex_sub_image_2d(
            glow::TEXTURE_2D,
            0,
            0,
            row as i32,
            width as i32,
            height as i32,
            format,
            glow::UNSIGNED_BYTE,
            data,
        )
    };
}

fn bytes_of<T: Copy>(v: &[T]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(v.as_ptr().cast(), size_of_val(v)) }
}
