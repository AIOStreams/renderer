//! Subtitle pictures drawn into textures that the scene shows as it shows any picture: by the GPU from an atlas of
//! their masks, or blended on the CPU and uploaded.

mod blend;
mod gpu;

use crate::gl::{Texels, bytes_of, texture};
use blend::blend_row;
use glow::{HasContext, PixelUnpackData};
use gpu::GpuMasks;
use std::path::PathBuf;
use subtitles::{Picture, Placed, Source};

/// RGB, and its opacity.
#[derive(Clone, Copy)]
pub struct Tint {
    rgb: [u32; 3],
    opacity: u32,
}

impl Tint {
    /// From libass's colour, whose alpha counts transparency.
    pub fn of(color: u32) -> Self {
        let [r, g, b, t] = color.to_be_bytes().map(u32::from);
        Self {
            rgb: [r, g, b],
            opacity: 255 - t,
        }
    }

    fn floats(self) -> [f32; 4] {
        let [r, g, b] = self.rgb;
        [r, g, b, self.opacity].map(|v| v as f32 / 255.0)
    }
}

/// Where subtitles are drawn: a texture the size they're shown at, its rows from the top.
pub struct Surface {
    pub texture: glow::Texture,
    framebuffer: glow::Framebuffer,
    pub size: (u32, u32),
}

impl Surface {
    pub unsafe fn new(gl: &glow::Context, size: (u32, u32)) -> Result<Self, String> {
        unsafe {
            let texture = texture(gl, Texels::Rgba, size.0, size.1)?;
            let framebuffer = gl.create_framebuffer()?;
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(texture),
                0,
            );
            let surface = Self {
                texture,
                framebuffer,
                size,
            };
            surface.clear(gl);
            Ok(surface)
        }
    }

    unsafe fn begin(&self, gl: &glow::Context) {
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.framebuffer));
            gl.viewport(0, 0, self.size.0 as i32, self.size.1 as i32);
            gl.clear_color(0.0, 0.0, 0.0, 0.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
        }
    }

    unsafe fn clear(&self, gl: &glow::Context) {
        unsafe {
            self.begin(gl);
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
        }
    }

    pub unsafe fn delete(&self, gl: &glow::Context) {
        unsafe {
            gl.delete_framebuffer(self.framebuffer);
            gl.delete_texture(self.texture);
        }
    }
}

/// Draws subtitle pictures into surfaces, on the GPU or the CPU.
pub struct Subtitles {
    gpu: Option<GpuMasks>,
    on_gpu: bool,
    /// The CPU's blending, as premultiplied RGBA.
    blended: Vec<u32>,
    cache: Option<PathBuf>,
}

impl Subtitles {
    pub fn new(cache: Option<PathBuf>) -> Self {
        Self {
            gpu: None,
            on_gpu: true,
            blended: Vec::new(),
            cache,
        }
    }

    pub unsafe fn set_on_gpu(&mut self, gl: &glow::Context, on_gpu: bool) {
        self.on_gpu = on_gpu;
        if !on_gpu && let Some(mut gpu) = self.gpu.take() {
            unsafe { gpu.delete(gl) };
        }
    }

    /// The picture on the surface in place of what was there. `retired` names masks gone for good.
    pub unsafe fn draw(
        &mut self,
        gl: &glow::Context,
        surface: &Surface,
        picture: &Picture,
        retired: &[u64],
    ) {
        if self.on_gpu && self.gpu.is_none() {
            match unsafe { GpuMasks::new(gl, self.cache.as_deref()) } {
                Ok(gpu) => self.gpu = Some(gpu),
                Err(error) => {
                    log::warn!(
                        "subtitles are blended by the CPU, as the GPU's masks failed: {error}"
                    );
                    self.on_gpu = false;
                }
            }
        }
        match &mut self.gpu {
            Some(gpu) => unsafe { gpu.draw(gl, surface, picture, retired) },
            None => unsafe { self.blend(gl, surface, picture) },
        }
    }

    /// Into the rectangle the picture covers, uploaded at once over the cleared surface.
    unsafe fn blend(&mut self, gl: &glow::Context, surface: &Surface, picture: &Picture) {
        unsafe { surface.clear(gl) };
        let (w, h) = (surface.size.0 as i32, surface.size.1 as i32);
        let Some((left, top, right, bottom)) = picture.bounds() else {
            return;
        };
        let clip = (
            left.clamp(0, w),
            top.clamp(0, h),
            right.clamp(0, w),
            bottom.clamp(0, h),
        );
        let (width, height) = (clip.2 - clip.0, clip.3 - clip.1);
        if width <= 0 || height <= 0 {
            return;
        }
        self.blended.clear();
        self.blended.resize(width as usize * height as usize, 0);
        for placed in &picture.placed {
            let (pixels, span) = match &placed.source {
                Source::Shared(mask) => (&mask.pixels[..], mask.width),
                Source::Own { x, y } => (
                    &picture.block[y * picture.block_width + x..],
                    picture.block_width,
                ),
            };
            blend(placed, pixels, span, &mut self.blended, clip);
        }
        let pixels = PixelUnpackData::Slice(Some(bytes_of(&self.blended)));
        unsafe {
            gl.bind_texture(glow::TEXTURE_2D, Some(surface.texture));
            gl.tex_sub_image_2d(
                glow::TEXTURE_2D,
                0,
                clip.0,
                clip.1,
                width,
                height,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                pixels,
            );
        }
    }
}

/// The mask over what is blended so far, within `clip`, whose width `to` has for rows.
fn blend(placed: &Placed, pixels: &[u8], span: usize, to: &mut [u32], clip: (i32, i32, i32, i32)) {
    let stride = (clip.2 - clip.0) as usize;
    let tint = Tint::of(placed.color);
    let (left, right) = (
        placed.x.max(clip.0),
        (placed.x + placed.width as i32).min(clip.2),
    );
    if right <= left {
        return;
    }
    let columns = (left - placed.x) as usize..(right - placed.x) as usize;
    let at = (left - clip.0) as usize;
    for y in placed.y.max(clip.1)..(placed.y + placed.height as i32).min(clip.3) {
        let row = (y - placed.y) as usize * span;
        let line = (y - clip.1) as usize * stride + at;
        blend_row(
            &pixels[row + columns.start..row + columns.end],
            &mut to[line..line + columns.len()],
            tint,
        );
    }
}
