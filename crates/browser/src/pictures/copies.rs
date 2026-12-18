use crate::threads::{BACKGROUND, set_priority};
use image::{DynamicImage, ImageFormat};
use jpeg_encoder::{ColorType, Encoder, SamplingFactor};
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};

const QUALITY: u8 = 92;

/// Saves pictures at the sizes they were drawn at, when nothing else needs the processor.
#[derive(Clone)]
pub struct Copies(SyncSender<(PathBuf, DynamicImage, bool)>);

impl Copies {
    pub fn new() -> Self {
        // Each is held decoded until its turn.
        let (to, from) = sync_channel(2);
        let _ = std::thread::Builder::new()
            .name("copies".into())
            .spawn(move || save_all(&from));
        Self(to)
    }

    /// Left for the next time it is decoded if too many wait.
    pub fn keep(&self, path: PathBuf, picture: &DynamicImage, opaque: bool) {
        let _ = self.0.try_send((path, picture.clone(), opaque));
    }
}

fn save_all(from: &Receiver<(PathBuf, DynamicImage, bool)>) {
    set_priority(BACKGROUND);
    for (path, picture, opaque) in from {
        if let Some(file) = encode(picture, opaque) {
            let _ = std::fs::write(path, file);
        }
    }
}

pub fn encode(picture: DynamicImage, opaque: bool) -> Option<Vec<u8>> {
    let mut file = Vec::new();
    if !opaque && picture.color().has_alpha() {
        picture
            .write_to(&mut Cursor::new(&mut file), ImageFormat::Png)
            .ok()?;
        return Some(file);
    }
    let (width, height) = (picture.width() as u16, picture.height() as u16);
    let mut encoder = Encoder::new(&mut file, QUALITY);
    encoder.set_sampling_factor(SamplingFactor::F_2_2);
    match picture {
        DynamicImage::ImageRgba8(rgba) => encoder.encode(&rgba, width, height, ColorType::Rgba),
        other => encoder.encode(&other.into_rgb8(), width, height, ColorType::Rgb),
    }
    .ok()?;
    Some(file)
}
