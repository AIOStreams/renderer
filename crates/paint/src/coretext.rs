//! Glyphs that CoreText draws: Apple's own emoji keep their pictures in a format of Apple's on iOS and tvOS.
use crate::atlas::ColorGlyph;
use objc2_core_foundation::{CFString, CGPoint};
use objc2_core_graphics::{CGBitmapContextCreate, CGColorSpace, CGImageAlphaInfo};
use objc2_core_text::{CTFont, CTFontOrientation};
use skrifa::string::StringId;
use skrifa::{FontRef, MetadataProvider};
use std::ptr::{NonNull, null, null_mut};

/// For the system's own fonts, which CoreText finds by name.
pub fn draw(data: &[u8], index: u32, glyph: u32, size: f32) -> Option<ColorGlyph> {
    let name = FontRef::from_index(data, index)
        .ok()?
        .localized_strings(StringId::POSTSCRIPT_NAME)
        .english_or_first()?
        .to_string();
    let font = unsafe { CTFont::with_name(&CFString::from_str(&name), size.into(), null()) };
    let mut id = glyph as u16;
    let ids = NonNull::from(&mut id);
    let bounds = unsafe {
        font.bounding_rects_for_glyphs(CTFontOrientation::Horizontal, ids, null_mut(), 1)
    };
    let (left, bottom) = (bounds.origin.x.floor(), bounds.origin.y.floor());
    let width = ((bounds.origin.x + bounds.size.width).ceil() - left) as usize;
    let height = ((bounds.origin.y + bounds.size.height).ceil() - bottom) as usize;
    if width == 0 || height == 0 {
        return None;
    }
    let mut pixels = vec![0u8; width * height * 4];
    let space = CGColorSpace::new_device_rgb()?;
    let context = unsafe {
        CGBitmapContextCreate(
            pixels.as_mut_ptr().cast(),
            width,
            height,
            8,
            width * 4,
            Some(&space),
            CGImageAlphaInfo::PremultipliedLast.0,
        )
    }?;
    let mut at = CGPoint::new(-left, -bottom);
    unsafe { font.draw_glyphs(ids, NonNull::from(&mut at), 1, &context) };
    drop(context);
    for pixel in pixels.chunks_exact_mut(4) {
        let alpha = pixel[3] as u32;
        if alpha != 0 && alpha != 255 {
            for value in &mut pixel[..3] {
                *value = ((*value as u32 * 255 + alpha / 2) / alpha) as u8;
            }
        }
    }
    Some(ColorGlyph {
        picture: pixels.into(),
        width: width as u32,
        height: height as u32,
        left: left as i32,
        top: (bottom + height as f64) as i32,
    })
}
