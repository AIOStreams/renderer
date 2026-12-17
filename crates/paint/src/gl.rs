use glow::{HasContext, PixelUnpackData};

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
) -> Result<glow::Program, String> {
    unsafe {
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
        gl.link_program(program);
        if !gl.get_program_link_status(program) {
            return Err(gl.get_program_info_log(program));
        }
        gl.use_program(Some(program));
        for (name, unit) in UNITS {
            gl.uniform_1_i32(gl.get_uniform_location(program, name).as_ref(), unit);
        }
        Ok(program)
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
