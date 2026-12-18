use glow::{HasContext, PixelUnpackData, ProgramBinary};
use std::path::Path;

/// The texture units that the shaders' samplers stay on.
const UNITS: [(&str, i32); 6] = [
    ("uPicture", 0),
    ("uAtlas", 1),
    ("uRamps", 2),
    ("uBehind", 3),
    ("uCut", 4),
    ("uUnder", 5),
];

pub unsafe fn program(
    gl: &glow::Context,
    vertex: &str,
    fragment: &str,
    cache: Option<&Path>,
) -> Result<glow::Program, String> {
    unsafe {
        if let Some(kept) = cache.and_then(|cache| kept_program(gl, vertex, fragment, cache)) {
            return Ok(kept);
        }
        let program = gl.create_program()?;
        for (kind, source) in [
            (glow::VERTEX_SHADER, vertex),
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
        gl.program_binary_retrievable_hint(program, cache.is_some());
        gl.link_program(program);
        if !gl.get_program_link_status(program) {
            return Err(gl.get_program_info_log(program));
        }
        if let Some(cache) = cache
            && let Some(binary) = gl.get_program_binary(program)
        {
            let mut file = binary.format.to_le_bytes().to_vec();
            file.extend(binary.buffer);
            let _ = std::fs::write(cache.join(key(gl, vertex, fragment)), file);
        }
        set_units(gl, program);
        Ok(program)
    }
}

pub unsafe fn kept_program(
    gl: &glow::Context,
    vertex: &str,
    fragment: &str,
    cache: &Path,
) -> Option<glow::Program> {
    let file = std::fs::read(cache.join(key(gl, vertex, fragment))).ok()?;
    let format = u32::from_le_bytes(file.get(..4)?.try_into().ok()?);
    let binary = ProgramBinary {
        buffer: file[4..].to_vec(),
        format,
    };
    unsafe {
        let program = gl.create_program().ok()?;
        gl.program_binary(program, &binary);
        if !gl.get_program_link_status(program) {
            gl.delete_program(program);
            return None;
        }
        set_units(gl, program);
        Some(program)
    }
}

/// FNV-1a, as the standard library's hash may change between releases.
fn key(gl: &glow::Context, vertex: &str, fragment: &str) -> String {
    let driver =
        unsafe { [glow::RENDERER, glow::VERSION].map(|name| gl.get_parameter_string(name)) };
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for part in [&driver[0], &driver[1], vertex, fragment] {
        for byte in part.bytes().chain([0]) {
            hash = (hash ^ byte as u64).wrapping_mul(0x0100_0000_01b3);
        }
    }
    format!("{hash:016x}")
}

unsafe fn set_units(gl: &glow::Context, program: glow::Program) {
    unsafe {
        gl.use_program(Some(program));
        for (name, unit) in UNITS {
            gl.uniform_1_i32(gl.get_uniform_location(program, name).as_ref(), unit);
        }
    }
}

/// A new texture, left bound.
pub unsafe fn texture(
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

pub unsafe fn fill(
    gl: &glow::Context,
    row: usize,
    width: u32,
    height: u32,
    format: u32,
    data: &[u8],
) {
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

pub fn bytes_of<T: Copy>(v: &[T]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(v.as_ptr().cast(), size_of_val(v)) }
}
