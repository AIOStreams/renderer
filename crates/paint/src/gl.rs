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

/// Put before the vertex and the fragment shader, which name what OpenGL ES 2 and 3 call differently with these
/// macros and keep to what 2 has: loops up to constants, square matrices. A uniform both declare takes `HIGHEST`,
/// the best precision fragment shaders have.
const ES3: [&str; 2] = [
    "#version 300 es
#define IN in
#define OUT out
#define FLAT flat
#define HIGHEST highp
precision highp float;
",
    "#version 300 es
#define IN in
#define FLAT flat
#define HIGHEST highp
precision highp float;
out mediump vec4 oColor;
",
];
const ES2: [&str; 2] = [
    "#version 100
#define IN attribute
#define OUT varying
#define FLAT
#ifdef GL_FRAGMENT_PRECISION_HIGH
#define HIGHEST highp
#else
#define HIGHEST mediump
#endif
precision highp float;
",
    "#version 100
#define IN varying
#define FLAT
#define texture texture2D
#define oColor gl_FragColor
#ifdef GL_FRAGMENT_PRECISION_HIGH
#define HIGHEST highp
#else
#define HIGHEST mediump
#endif
precision HIGHEST float;
",
];

pub fn is_es2(gl: &glow::Context) -> bool {
    gl.version().major < 3
}

pub unsafe fn program(
    gl: &glow::Context,
    vertex: &str,
    fragment: &str,
    attributes: &[&str],
    cache: Option<&Path>,
) -> Result<glow::Program, String> {
    let sources = sources(gl, vertex, fragment);
    unsafe {
        if let Some(kept) = cache.and_then(|cache| kept(gl, &sources, cache)) {
            return Ok(kept);
        }
        let program = gl.create_program()?;
        let kinds = [glow::VERTEX_SHADER, glow::FRAGMENT_SHADER];
        for (kind, source) in kinds.into_iter().zip(&sources) {
            let shader = gl.create_shader(kind)?;
            gl.shader_source(shader, source);
            gl.compile_shader(shader);
            if !gl.get_shader_compile_status(shader) {
                return Err(gl.get_shader_info_log(shader));
            }
            gl.attach_shader(program, shader);
        }
        for (location, name) in attributes.iter().enumerate() {
            gl.bind_attrib_location(program, location as u32, name);
        }
        if cache.is_some() {
            gl.program_binary_retrievable_hint(program, true);
        }
        gl.link_program(program);
        if !gl.get_program_link_status(program) {
            return Err(gl.get_program_info_log(program));
        }
        if let Some(cache) = cache
            && let Some(binary) = gl.get_program_binary(program)
        {
            let mut file = binary.format.to_le_bytes().to_vec();
            file.extend(binary.buffer);
            let _ = std::fs::write(cache.join(key(gl, &sources)), file);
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
    unsafe { kept(gl, &sources(gl, vertex, fragment), cache) }
}

unsafe fn kept(gl: &glow::Context, sources: &[String; 2], cache: &Path) -> Option<glow::Program> {
    let file = std::fs::read(cache.join(key(gl, sources))).ok()?;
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

fn sources(gl: &glow::Context, vertex: &str, fragment: &str) -> [String; 2] {
    let [before_vertex, before_fragment] = if is_es2(gl) { ES2 } else { ES3 };
    [
        format!("{before_vertex}{vertex}"),
        format!("{before_fragment}{fragment}"),
    ]
}

/// FNV-1a, as the standard library's hash may change between releases.
fn key(gl: &glow::Context, sources: &[String; 2]) -> String {
    let driver =
        unsafe { [glow::RENDERER, glow::VERSION].map(|name| gl.get_parameter_string(name)) };
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for part in driver.iter().chain(sources) {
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

#[derive(Clone, Copy)]
pub enum Texels {
    Rgba,
    /// One channel, which shaders read as red.
    Coverage,
}

impl Texels {
    fn formats(self, gl: &glow::Context) -> (u32, u32) {
        match (self, is_es2(gl)) {
            (Self::Rgba, false) => (glow::RGBA8, glow::RGBA),
            (Self::Rgba, true) => (glow::RGBA, glow::RGBA),
            (Self::Coverage, false) => (glow::R8, glow::RED),
            (Self::Coverage, true) => (glow::LUMINANCE, glow::LUMINANCE),
        }
    }
}

/// A new texture, left bound.
pub unsafe fn texture(
    gl: &glow::Context,
    texels: Texels,
    width: u32,
    height: u32,
) -> Result<glow::Texture, String> {
    let (inner, format) = texels.formats(gl);
    let (width, height) = (width as i32, height as i32);
    unsafe {
        let texture = gl.create_texture()?;
        gl.bind_texture(glow::TEXTURE_2D, Some(texture));
        if is_es2(gl) {
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                inner as i32,
                width,
                height,
                0,
                format,
                glow::UNSIGNED_BYTE,
                PixelUnpackData::Slice(None),
            );
        } else {
            gl.tex_storage_2d(glow::TEXTURE_2D, 1, inner, width, height);
        }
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
    texels: Texels,
    data: &[u8],
) {
    let data = PixelUnpackData::Slice(Some(data));
    let (_, format) = texels.formats(gl);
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
