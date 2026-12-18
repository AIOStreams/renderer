use super::{Surface, Tint};
use crate::gl::{bytes_of, program, texture};
use glow::{HasContext, PixelUnpackData};
use std::collections::HashMap;
use std::path::Path;
use subtitles::{BLOCK_TALLEST, BLOCK_WIDTH, Mask, Picture, Placed, Shelves, Source};

/// The atlas's rows; fewer where the GPU can't take a texture as tall.
const ROWS: usize = 8192;
const ROWS_SMALL: usize = 2048;
/// The most rows of shared masks laid out for one upload.
const STAGED_ROWS: usize = 1024;
/// Own textures' sizes round up to it, so that freed ones fit later masks.
const POOL_STEP: i32 = 256;
const POOL_MAX: usize = 64;
/// A vertex: corner, texel, colour.
const FLOATS: usize = 8;
/// The masks a draw is bringing in count as in this block, which has no rows.
const INCOMING: usize = 0;

const VERTEX: &str = "#version 300 es
layout(location = 0) in vec2 aCorner;
layout(location = 1) in vec2 aTexel;
layout(location = 2) in vec4 aTint;
uniform vec2 uSize;
out vec2 vAt;
out vec4 vTint;
void main() {
    vAt = aTexel;
    vTint = aTint;
    gl_Position = vec4(aCorner / uSize * 2.0 - 1.0, 0.0, 1.0);
}
";

const FRAGMENT: &str = "#version 300 es
precision highp float;
in vec2 vAt;
in vec4 vTint;
uniform sampler2D uMask;
out vec4 oColor;
void main() {
    float k = texture(uMask, vAt).r * vTint.a;
    oColor = vec4(vTint.rgb * k, k);
}
";

/// A texture of a mask's own, and its size.
type Own = (glow::Texture, i32, i32);

/// Where a mask, or a picture's block, is on the GPU.
#[derive(Clone, Copy, PartialEq)]
struct Place {
    /// None in the atlas.
    texture: Option<Own>,
    block: usize,
    /// The block's when it went in.
    packing: u32,
    x: i32,
    y: i32,
}

impl Place {
    fn own(texture: Own) -> Self {
        Self {
            texture: Some(texture),
            block: 0,
            packing: 0,
            x: 0,
            y: 0,
        }
    }
}

/// A block's rows in the atlas.
#[derive(Clone, Copy, Default)]
struct Block {
    y: usize,
    height: usize,
    /// Changes when they're emptied.
    packing: u32,
    /// The draw that last drew from them.
    used: u64,
}

/// The atlas: one texture as wide as a block, whose rows fill in turn. Coming round, the filling empties the blocks in
/// its way and passes over those the draw shows; when those leave no room, the atlas is emptied.
pub struct GpuMasks {
    program: glow::Program,
    size: Option<glow::UniformLocation>,
    array: glow::VertexArray,
    buffer: glow::Buffer,
    atlas: glow::Texture,
    rows: usize,
    /// A block has two rows at least, so half its first row numbers it, from 1.
    blocks: Vec<Block>,
    /// The block each row is in, or 0.
    row: Vec<u16>,
    head: usize,
    draws: u64,
    packings: u32,
    places: HashMap<u64, Place>,
    /// The picture last drawn and where its block is.
    picture: Option<(u64, Place)>,
    pool: Vec<Own>,
    vertices: Vec<f32>,
    staging: Vec<u8>,
}

impl GpuMasks {
    pub unsafe fn new(gl: &glow::Context, cache: Option<&Path>) -> Result<Self, String> {
        unsafe {
            let program = program(gl, VERTEX, FRAGMENT, cache)?;
            gl.use_program(Some(program));
            gl.uniform_1_i32(gl.get_uniform_location(program, "uMask").as_ref(), 0);
            let largest = gl.get_parameter_i32(glow::MAX_TEXTURE_SIZE) as usize;
            let rows = if largest >= ROWS { ROWS } else { ROWS_SMALL };
            let atlas = texture(gl, glow::R8, BLOCK_WIDTH as u32, rows as u32)?;
            nearest(gl);
            let array = gl.create_vertex_array()?;
            let buffer = gl.create_buffer()?;
            gl.bind_vertex_array(Some(array));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(buffer));
            let stride = (FLOATS * 4) as i32;
            for (index, (count, offset)) in [(2, 0), (2, 2), (4, 4)].into_iter().enumerate() {
                gl.enable_vertex_attrib_array(index as u32);
                gl.vertex_attrib_pointer_f32(
                    index as u32,
                    count,
                    glow::FLOAT,
                    false,
                    stride,
                    offset * 4,
                );
            }
            Ok(Self {
                size: gl.get_uniform_location(program, "uSize"),
                program,
                array,
                buffer,
                atlas,
                rows,
                blocks: vec![Block::default(); rows / 2 + 1],
                row: vec![0; rows],
                head: 0,
                draws: 0,
                packings: 0,
                places: HashMap::new(),
                picture: None,
                pool: Vec::new(),
                vertices: Vec::new(),
                staging: Vec::new(),
            })
        }
    }

    fn new_packing(&mut self) -> u32 {
        self.packings += 1;
        self.packings
    }

    /// Whether the place still holds, which marks it as shown by this draw.
    fn there(&mut self, place: &Place) -> bool {
        if place.texture.is_some() {
            return true;
        }
        let block = &mut self.blocks[place.block];
        if block.packing != place.packing {
            return false;
        }
        block.used = self.draws;
        true
    }

    fn is_there(&mut self, id: u64) -> bool {
        self.places
            .get(&id)
            .copied()
            .is_some_and(|p| self.there(&p))
    }

    /// Rows for a block: the first from where filling left off that hold nothing this draw shows, emptied. None when
    /// it has gone round without finding any.
    fn rows_for(&mut self, height: usize) -> Option<usize> {
        let height = height.max(2);
        let (mut y, mut passed) = (self.head, 0);
        loop {
            if y + height > self.rows {
                passed += self.rows - y;
                y = 0;
            }
            if passed > self.rows {
                return None;
            }
            let shown = (y..y + height)
                .map(|r| self.row[r] as usize)
                .find(|&b| b != 0 && self.blocks[b].used == self.draws);
            let Some(shown) = shown else {
                break;
            };
            let end = self.blocks[shown].y + self.blocks[shown].height;
            passed += end - y;
            y = end;
        }
        for r in y..y + height {
            let old = self.row[r] as usize;
            if old != 0 {
                let Block { y, height, .. } = self.blocks[old];
                self.row[y..y + height].fill(0);
                self.blocks[old].packing = 0;
            }
        }
        let index = 1 + y / 2;
        self.blocks[index] = Block {
            y,
            height,
            packing: self.new_packing(),
            used: self.draws,
        };
        self.row[y..y + height].fill(index as u16);
        self.head = y + height;
        Some(y)
    }

    /// Rows for a block, as the place of its top left.
    fn block_for(&mut self, height: usize) -> Option<Place> {
        let top = self.rows_for(height)?;
        let block = self.row[top] as usize;
        Some(Place {
            texture: None,
            block,
            packing: self.blocks[block].packing,
            x: 0,
            y: top as i32,
        })
    }

    unsafe fn upload(
        &self,
        gl: &glow::Context,
        top: i32,
        width: usize,
        height: usize,
        pixels: &[u8],
    ) {
        unsafe {
            gl.bind_texture(glow::TEXTURE_2D, Some(self.atlas));
            sub_image(gl, 0, top, width as i32, height as i32, pixels);
        }
    }

    /// A pooled texture that holds it, unless that wastes more than it uses, or a new one.
    unsafe fn own_texture(
        &mut self,
        gl: &glow::Context,
        width: usize,
        height: usize,
        pixels: &[u8],
    ) -> Option<Place> {
        let (w, h) = (width as i32, height as i32);
        let rounded = |v: i32| (v + POOL_STEP - 1) / POOL_STEP * POOL_STEP;
        let most = 2 * rounded(w) * rounded(h);
        let best = (0..self.pool.len())
            .filter(|&i| {
                let (_, pw, ph) = self.pool[i];
                pw >= w && ph >= h && pw * ph <= most
            })
            .min_by_key(|&i| self.pool[i].1 * self.pool[i].2);
        let own = match best {
            Some(i) => self.pool.swap_remove(i),
            None => unsafe {
                let made = texture(gl, glow::R8, rounded(w) as u32, rounded(h) as u32).ok()?;
                nearest(gl);
                (made, rounded(w), rounded(h))
            },
        };
        unsafe {
            gl.bind_texture(glow::TEXTURE_2D, Some(own.0));
            sub_image(gl, 0, 0, w, h, pixels);
        }
        Some(Place::own(own))
    }

    unsafe fn give_back(&mut self, gl: &glow::Context, place: Place) {
        let Some(own) = place.texture else {
            return;
        };
        if self.pool.len() < POOL_MAX {
            self.pool.push(own);
        } else {
            unsafe { gl.delete_texture(own.0) };
        }
    }

    unsafe fn set_picture(&mut self, gl: &glow::Context, id: u64, place: Place) {
        if let Some(old) = self.picture.replace((id, place))
            && old != (id, place)
        {
            unsafe { self.give_back(gl, old.1) };
        }
    }

    /// Lays out the incoming masks from `first` that make one block and uploads it; returns the mask after them, or
    /// None when there's no room for it.
    unsafe fn stage(
        &mut self,
        gl: &glow::Context,
        incoming: &[&Mask],
        first: usize,
    ) -> Option<usize> {
        let mut shelves = Shelves::default();
        let mut at = Vec::new();
        let mut end = first;
        while let Some(mask) = incoming.get(end)
            && let Some(xy) = shelves.place(mask.width, mask.height, STAGED_ROWS)
        {
            at.push(xy);
            end += 1;
        }
        if end == first {
            return None;
        }
        let (width, height) = (shelves.width(), shelves.height());
        let block = self.block_for(height)?;
        self.staging.clear();
        self.staging.resize(width * height, 0);
        for (mask, &(x, y)) in incoming[first..end].iter().zip(&at) {
            for r in 0..mask.height {
                let (to, from) = ((y + r) * width + x, r * mask.width);
                self.staging[to..to + mask.width]
                    .copy_from_slice(&mask.pixels[from..from + mask.width]);
            }
            let place = Place {
                x: x as i32,
                y: block.y + y as i32,
                ..block
            };
            self.places.insert(mask.id, place);
        }
        unsafe { self.upload(gl, block.y, width, height, &self.staging) };
        Some(end)
    }

    /// Puts what the picture shows on the GPU, the masks already there staying.
    unsafe fn bring_in(&mut self, gl: &glow::Context, picture: &Picture) {
        for afresh in [false, true] {
            self.blocks[INCOMING].packing = self.new_packing();
            // What's there is marked shown before anything is emptied for what isn't.
            for placed in &picture.placed {
                if let Source::Shared(mask) = &placed.source {
                    self.is_there(mask.id);
                }
            }
            let mut room = true;
            let kept = self
                .picture
                .filter(|(id, _)| *id == picture.id)
                .map(|(_, p)| p);
            let mut block = kept.filter(|p| self.there(p));
            if picture.block_height > 0 && block.is_none() {
                block = self.block_for(picture.block_height);
                match block {
                    Some(place) => unsafe {
                        self.upload(
                            gl,
                            place.y,
                            picture.block_width,
                            picture.block_height,
                            &picture.block,
                        )
                    },
                    None => room = false,
                }
            }
            if let Some(place) = block {
                unsafe { self.set_picture(gl, picture.id, place) };
                // The shared masks the block carries are there with it, unless they are elsewhere.
                for carried in picture.carried.iter().filter(|_| place.texture.is_none()) {
                    if !self.is_there(carried.mask.id) {
                        let at = Place {
                            x: carried.x as i32,
                            y: place.y + carried.y as i32,
                            ..place
                        };
                        self.places.insert(carried.mask.id, at);
                    }
                }
            }
            // A picture may show a mask twice: once it's coming in, it counts as there.
            let mut incoming: Vec<&Mask> = Vec::new();
            for placed in &picture.placed {
                let Source::Shared(mask) = &placed.source else {
                    continue;
                };
                if self.is_there(mask.id) {
                    continue;
                }
                if mask.width > BLOCK_WIDTH || mask.height >= BLOCK_TALLEST {
                    match unsafe { self.own_texture(gl, mask.width, mask.height, &mask.pixels) } {
                        Some(place) => self.places.insert(mask.id, place),
                        None => self.places.remove(&mask.id),
                    };
                    continue;
                }
                let coming = Place {
                    texture: None,
                    block: INCOMING,
                    packing: self.blocks[INCOMING].packing,
                    x: 0,
                    y: 0,
                };
                self.places.insert(mask.id, coming);
                incoming.push(mask);
            }
            incoming.sort_by_key(|m| std::cmp::Reverse(m.height));
            let mut next = 0;
            while room && next < incoming.len() {
                match unsafe { self.stage(gl, &incoming, next) } {
                    Some(end) => next = end,
                    None => room = false,
                }
            }
            if room {
                return;
            }
            if !afresh {
                // The blocks this picture shows left no room: empty the atlas and bring it all in again.
                for block in &mut self.blocks[1..] {
                    block.packing = 0;
                }
                self.row.fill(0);
                self.head = 0;
                continue;
            }
            // More than the atlas holds at once.
            if picture.block_height > 0
                && block.is_none()
                && let Some(own) = unsafe {
                    self.own_texture(
                        gl,
                        picture.block_width,
                        picture.block_height,
                        &picture.block,
                    )
                }
            {
                unsafe { self.set_picture(gl, picture.id, own) };
            }
            for mask in &incoming[next..] {
                match unsafe { self.own_texture(gl, mask.width, mask.height, &mask.pixels) } {
                    Some(place) => self.places.insert(mask.id, place),
                    None => self.places.remove(&mask.id),
                };
            }
        }
    }

    pub unsafe fn draw(
        &mut self,
        gl: &glow::Context,
        surface: &Surface,
        picture: &Picture,
        retired: &[u64],
    ) {
        for id in retired {
            if let Some(place) = self.places.remove(id) {
                unsafe { self.give_back(gl, place) };
            }
        }
        unsafe {
            surface.begin(gl);
            if !picture.placed.is_empty() {
                self.draws += 1;
                self.bring_in(gl, picture);
                self.quads(gl, surface, picture);
            }
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
        }
    }

    /// One draw per run of masks on the same texture, as their order is the blending's.
    unsafe fn quads(&mut self, gl: &glow::Context, surface: &Surface, picture: &Picture) {
        unsafe {
            gl.use_program(Some(self.program));
            gl.uniform_2_f32(
                self.size.as_ref(),
                surface.size.0 as f32,
                surface.size.1 as f32,
            );
            gl.bind_vertex_array(Some(self.array));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.buffer));
            gl.active_texture(glow::TEXTURE0);
            gl.enable(glow::BLEND);
            gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
        }
        let mut vertices = std::mem::take(&mut self.vertices);
        let mut bound = None;
        let block = self
            .picture
            .filter(|(id, _)| *id == picture.id)
            .map(|(_, p)| p);
        for placed in &picture.placed {
            let (place, within) = match &placed.source {
                Source::Shared(mask) => (self.places.get(&mask.id).copied(), (0, 0)),
                Source::Own { x, y } => (block, (*x as i32, *y as i32)),
            };
            let Some(place) = place else {
                continue;
            };
            let (texture, tw, th) =
                place
                    .texture
                    .unwrap_or((self.atlas, BLOCK_WIDTH as i32, self.rows as i32));
            if bound != Some(texture) {
                unsafe { flush(gl, bound, &mut vertices) };
                bound = Some(texture);
            }
            quad(
                &mut vertices,
                placed,
                (place.x + within.0, place.y + within.1),
                (tw, th),
            );
        }
        unsafe { flush(gl, bound, &mut vertices) };
        self.vertices = vertices;
    }

    pub unsafe fn delete(&mut self, gl: &glow::Context) {
        unsafe {
            let owns = self
                .places
                .values()
                .chain(self.picture.as_ref().map(|(_, p)| p));
            for (texture, ..) in owns.filter_map(|p| p.texture).chain(self.pool.drain(..)) {
                gl.delete_texture(texture);
            }
            gl.delete_texture(self.atlas);
            gl.delete_buffer(self.buffer);
            gl.delete_vertex_array(self.array);
            gl.delete_program(self.program);
        }
    }
}

fn quad(vertices: &mut Vec<f32>, placed: &Placed, (tx, ty): (i32, i32), (tw, th): (i32, i32)) {
    let (w, h) = (placed.width as i32, placed.height as i32);
    let (u0, v0) = (tx as f32 / tw as f32, ty as f32 / th as f32);
    let (u1, v1) = ((tx + w) as f32 / tw as f32, (ty + h) as f32 / th as f32);
    let (x0, y0) = (placed.x as f32, placed.y as f32);
    let (x1, y1) = (x0 + w as f32, y0 + h as f32);
    let [r, g, b, a] = Tint::of(placed.color).floats();
    let corners = [
        (x0, y0, u0, v0),
        (x1, y0, u1, v0),
        (x0, y1, u0, v1),
        (x1, y1, u1, v1),
    ];
    for i in [0, 1, 2, 2, 1, 3] {
        let (x, y, u, v) = corners[i];
        vertices.extend_from_slice(&[x, y, u, v, r, g, b, a]);
    }
}

unsafe fn flush(gl: &glow::Context, texture: Option<glow::Texture>, vertices: &mut Vec<f32>) {
    if vertices.is_empty() {
        return;
    }
    unsafe {
        gl.bind_texture(glow::TEXTURE_2D, texture);
        gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes_of(vertices), glow::STREAM_DRAW);
        gl.draw_arrays(glow::TRIANGLES, 0, (vertices.len() / FLOATS) as i32);
    }
    vertices.clear();
}

unsafe fn nearest(gl: &glow::Context) {
    unsafe {
        for name in [glow::TEXTURE_MIN_FILTER, glow::TEXTURE_MAG_FILTER] {
            gl.tex_parameter_i32(glow::TEXTURE_2D, name, glow::NEAREST as i32);
        }
    }
}

unsafe fn sub_image(gl: &glow::Context, x: i32, y: i32, width: i32, height: i32, pixels: &[u8]) {
    let pixels = PixelUnpackData::Slice(Some(pixels));
    unsafe {
        gl.tex_sub_image_2d(
            glow::TEXTURE_2D,
            0,
            x,
            y,
            width,
            height,
            glow::RED,
            glow::UNSIGNED_BYTE,
            pixels,
        )
    };
}
