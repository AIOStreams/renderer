use super::copies::Copies;
use fast_image_resize::{FilterType, ResizeAlg, ResizeOptions, Resizer};
use image::{DynamicImage, RgbaImage};
use paint::Pixels;
use std::path::Path;

/// A picture at about the size it is drawn at. Copies of much larger ones are kept beside them.
pub fn decode(
    path: &Path,
    (width, height): (u32, u32),
    blur: f32,
    copies: &Copies,
) -> Option<Pixels> {
    // In steps, as one growing into focus asks for every size on the way.
    let wanted = width.next_multiple_of(64).max(64);
    let height = (height as u64 * wanted as u64 / width.max(1) as u64).max(1) as u32;
    let copy = path.with_added_extension(wanted.to_string());
    let open = |path: &Path| image::load_from_memory(&std::fs::read(path).ok()?).ok();
    let mut picture = open(&copy).or_else(|| open(path))?;
    let whole = picture.width();
    if whole as f32 > wanted as f32 * 1.2 {
        picture = shrink(&picture, (wanted, height));
        if whole > wanted * 3 / 2 {
            copies.keep(copy, &picture);
        }
    }
    if blur > 0.0 {
        // A blurred picture has no detail to lose, and a small one blurs in no time.
        let less = (blur / 2.0).max(1.0);
        let size = [wanted, height].map(|v| ((v as f32 / less) as u32).max(1));
        picture = shrink(&picture, size.into()).fast_blur(blur / less);
    }
    let has_alpha = picture.color().has_alpha();
    let mut rgba = picture.into_rgba8();
    let opaque = !has_alpha || premultiply(&mut rgba);
    Some(Pixels {
        width: rgba.width(),
        height: rgba.height(),
        rgba: rgba.into_raw(),
        opaque,
    })
}

fn shrink(picture: &DynamicImage, (width, height): (u32, u32)) -> DynamicImage {
    let mut small = DynamicImage::new(width, height, picture.color());
    let how = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Hamming));
    match Resizer::new().resize(picture, &mut small, &how) {
        Ok(()) => small,
        Err(_) => picture.thumbnail_exact(width, height),
    }
}

/// Says whether nothing in it was see-through.
fn premultiply(picture: &mut RgbaImage) -> bool {
    let mut is_opaque = true;
    for p in picture.pixels_mut() {
        let a = p[3] as u32;
        if a != 255 {
            is_opaque = false;
            for c in &mut p.0[..3] {
                *c = ((*c as u32 * a + 127) / 255) as u8;
            }
        }
    }
    is_opaque
}
