use crate::gl::{Texels, bytes_of, program, texture};
use glow::HasContext;
use kurbo::Rect;
use std::path::Path;

const VERTEX: &str = include_str!("shaders/blur.vert");
const FRAGMENT: &str = include_str!("shaders/blur.frag");

/// The most distances the blur's shader takes, each standing for two texels on either side.
const TAPS: usize = 16;
/// Textures grow in steps of this, as a box that opens asks for every size on the way.
const STEP: u32 = 64;

#[derive(Clone, Copy)]
pub struct Part {
    /// In whole pixels.
    pub area: Rect,
    /// The standard deviation of its blur.
    pub blur: f32,
    /// How many pixels across become one.
    shrink: u32,
}

impl Part {
    pub fn blurred(area: Rect, blur: f32) -> Self {
        let shrink = match blur {
            6.0.. => 4,
            2.5.. => 2,
            _ => 1,
        };
        Self { area, blur, shrink }
    }

    pub fn sharp(area: Rect) -> Self {
        let shrink = if area.area() > 1e6 { 2 } else { 1 };
        let blur = 0.0;
        Self { area, blur, shrink }
    }

    pub fn whole(area: Rect) -> Self {
        Self {
            area,
            blur: 0.0,
            shrink: 1,
        }
    }

    fn size(&self) -> [u32; 2] {
        [self.area.width(), self.area.height()].map(|v| (v as u32).div_ceil(self.shrink).max(1))
    }
}

pub struct Target {
    textures: Vec<(glow::Texture, glow::Framebuffer)>,
    width: u32,
    height: u32,
}

#[derive(Default)]
struct Slot {
    target: Option<Target>,
    key: u64,
    used: u64,
}

#[derive(Clone, Copy)]
pub struct Place {
    pub texture: glow::Texture,
    /// The page's pixel that the texture starts at, and what takes pixels from there to it.
    pub from: [f32; 4],
    pub last: [f32; 2],
}

pub struct View {
    pub width: u32,
    pub height: u32,
    /// What the vertex shader scales pixels by, and what it adds.
    pub transform: [f32; 4],
}

pub struct Blurring {
    program: glow::Program,
    drawn: Option<glow::UniformLocation>,
    texel: Option<glow::UniformLocation>,
    along: Option<glow::UniformLocation>,
    taps: Option<glow::UniformLocation>,
    count: Option<glow::UniformLocation>,
    corners: glow::VertexArray,
}

impl Blurring {
    pub fn new(gl: &glow::Context, cache: Option<&Path>) -> Result<Self, String> {
        unsafe {
            let program = program(gl, VERTEX, FRAGMENT, &["aCorner"], cache)?;
            let find = |name| gl.get_uniform_location(program, name);
            let corners = gl.create_vertex_array()?;
            gl.bind_vertex_array(Some(corners));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(gl.create_buffer()?));
            let points: [f32; 6] = [0.0, 0.0, 2.0, 0.0, 0.0, 2.0];
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes_of(&points), glow::STATIC_DRAW);
            gl.enable_vertex_attrib_array(0);
            gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, 0, 0);
            Ok(Self {
                drawn: find("uDrawn"),
                texel: find("uTexel"),
                along: find("uAlong"),
                taps: find("uTaps"),
                count: find("uCount"),
                program,
                corners,
            })
        }
    }

    pub unsafe fn copy(&self, gl: &glow::Context, from: glow::Texture, to: &Target) {
        unsafe {
            unbind_samplers(gl);
            self.begin(gl, to, [to.width, to.height], &[[0.0, 1.0]]);
            self.pass(gl, from, to.textures[0].1, [0.0, 0.0]);
            gl.enable(glow::BLEND);
        }
    }

    /// By `sigma` texels, leaving its own vertex array bound.
    pub unsafe fn blur(&self, gl: &glow::Context, target: &Target, drawn: [u32; 2], sigma: f32) {
        if sigma < 0.3 || target.textures.len() < 2 {
            return;
        }
        unsafe {
            self.begin(gl, target, drawn, &taps(sigma));
            for (from, to, along) in [(0, 1, [1.0, 0.0]), (1, 0, [0.0, 1.0])] {
                self.pass(gl, target.textures[from].0, target.textures[to].1, along);
            }
            gl.enable(glow::BLEND);
        }
    }

    unsafe fn begin(
        &self,
        gl: &glow::Context,
        target: &Target,
        [width, height]: [u32; 2],
        taps: &[[f32; 2]],
    ) {
        unsafe {
            gl.use_program(Some(self.program));
            gl.bind_vertex_array(Some(self.corners));
            gl.disable(glow::BLEND);
            gl.viewport(0, 0, width as i32, height as i32);
            gl.uniform_2_f32(self.drawn.as_ref(), width as f32, height as f32);
            gl.uniform_2_f32(
                self.texel.as_ref(),
                1.0 / target.width as f32,
                1.0 / target.height as f32,
            );
            gl.uniform_2_f32_slice(self.taps.as_ref(), taps.as_flattened());
            gl.uniform_1_i32(self.count.as_ref(), taps.len() as i32);
        }
    }

    unsafe fn pass(
        &self,
        gl: &glow::Context,
        from: glow::Texture,
        to: glow::Framebuffer,
        [x, y]: [f32; 2],
    ) {
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(to));
            gl.clear(glow::COLOR_BUFFER_BIT);
            gl.bind_texture(glow::TEXTURE_2D, Some(from));
            gl.uniform_2_f32(self.along.as_ref(), x, y);
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
        }
    }
}

/// Some drivers draw nothing while a sampler is on the texture that is drawn to, read or not.
unsafe fn unbind_samplers(gl: &glow::Context) {
    for unit in [glow::TEXTURE3, glow::TEXTURE4, glow::TEXTURE0] {
        unsafe {
            gl.active_texture(unit);
            gl.bind_texture(glow::TEXTURE_2D, None);
        }
    }
}

#[derive(Default)]
pub struct Offscreen {
    slots: Vec<Slot>,
}

impl Offscreen {
    /// Whether a part has to be drawn again, for `key` to stand for it from now on.
    pub fn is_stale(&mut self, index: usize, key: u64, frame: u64) -> bool {
        if self.slots.len() <= index {
            self.slots.resize_with(index + 1, Slot::default);
        }
        let slot = &mut self.slots[index];
        slot.used = frame;
        std::mem::replace(&mut slot.key, key) != key
    }

    pub fn key(&self, index: usize) -> u64 {
        self.slots.get(index).map_or(0, |slot| slot.key)
    }

    pub fn place(&self, index: usize, part: &Part) -> Option<Place> {
        let target = self.slots.get(index)?.target.as_ref()?;
        let shrink = part.shrink as f32;
        let size = [target.width as f32, target.height as f32];
        let drawn = part.size().map(|v| v as f32);
        Some(Place {
            texture: target.textures[0].0,
            from: [
                part.area.x0 as f32,
                part.area.y0 as f32,
                1.0 / (shrink * size[0]),
                1.0 / (shrink * size[1]),
            ],
            last: [0, 1].map(|i| (drawn[i] - 0.5) / size[i]),
        })
    }

    pub unsafe fn begin(&mut self, gl: &glow::Context, index: usize, part: &Part) -> Option<View> {
        let [width, height] = part.size();
        let count = if part.blur > 0.0 { 2 } else { 1 };
        let slot = &mut self.slots[index];
        let fits = |t: &Target| t.width >= width && t.height >= height && t.textures.len() >= count;
        unsafe {
            if !slot.target.as_ref().is_some_and(fits) {
                let old = slot.target.take();
                let (w, h) = old.as_ref().map_or((0, 0), |t| (t.width, t.height));
                if let Some(old) = old {
                    old.delete(gl);
                }
                let [w, h] = [width.max(w), height.max(h)].map(|v| v.next_multiple_of(STEP));
                slot.target = Target::new(gl, w, h, count).ok();
            }
            let target = slot.target.as_ref()?;
            unbind_samplers(gl);
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(target.textures[0].1));
        }
        let shrink = part.shrink as f32;
        let (sx, sy) = (
            2.0 / (shrink * width as f32),
            2.0 / (shrink * height as f32),
        );
        let (x, y) = (part.area.x0 as f32, part.area.y0 as f32);
        Some(View {
            width,
            height,
            transform: [sx, sy, -x * sx - 1.0, -y * sy - 1.0],
        })
    }

    /// Blurs what has been drawn since `begin`.
    pub unsafe fn blur(&self, gl: &glow::Context, blurring: &Blurring, index: usize, part: &Part) {
        if let Some(target) = &self.slots[index].target {
            let sigma = part.blur / part.shrink as f32;
            unsafe { blurring.blur(gl, target, part.size(), sigma) };
        }
    }

    pub fn let_go(&mut self, gl: &glow::Context, frame: u64) {
        for slot in &mut self.slots {
            if slot.used + 120 < frame
                && let Some(target) = slot.target.take()
            {
                slot.key = 0;
                unsafe { target.delete(gl) };
            }
        }
    }
}

/// Half a bell curve, two texels at a time where the sampler can mix them.
fn taps(sigma: f32) -> Vec<[f32; 2]> {
    let weight = |x: f32| (-x * x / (2.0 * sigma * sigma)).exp();
    let reach = ((sigma * 2.8).ceil() as usize).clamp(1, (TAPS - 1) * 2);
    let mut taps = vec![[0.0, 1.0]];
    for i in (1..=reach).step_by(2) {
        let (a, b) = (weight(i as f32), weight(i as f32 + 1.0));
        taps.push([i as f32 + b / (a + b), a + b]);
    }
    let sum = 1.0 + 2.0 * taps[1..].iter().map(|t| t[1]).sum::<f32>();
    for tap in &mut taps {
        tap[1] /= sum;
    }
    taps
}

impl Target {
    pub unsafe fn new(
        gl: &glow::Context,
        width: u32,
        height: u32,
        count: usize,
    ) -> Result<Self, String> {
        let make = |_| unsafe {
            let texture = texture(gl, Texels::Rgba, width, height)?;
            let buffer = gl.create_framebuffer()?;
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(buffer));
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(texture),
                0,
            );
            Ok((texture, buffer))
        };
        Ok(Self {
            textures: (0..count).map(make).collect::<Result<_, String>>()?,
            width,
            height,
        })
    }

    pub fn size(&self) -> [u32; 2] {
        [self.width, self.height]
    }

    pub fn texture(&self) -> glow::Texture {
        self.textures[0].0
    }

    pub unsafe fn delete(self, gl: &glow::Context) {
        for (texture, buffer) in self.textures {
            unsafe {
                gl.delete_framebuffer(buffer);
                gl.delete_texture(texture);
            }
        }
    }
}
