use crate::threads::{BACKGROUND, set_priority};
use image::{DynamicImage, ImageFormat};
use jpeg_encoder::{ColorType, Encoder, SamplingFactor};
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};

const QUALITY: u8 = 92;

/// Saves pictures at the sizes they were drawn at, when nothing else needs the processor.
#[derive(Clone)]
pub struct Copies(SyncSender<(PathBuf, DynamicImage)>);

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
    pub fn keep(&self, path: PathBuf, picture: &DynamicImage) {
        let _ = self.0.try_send((path, picture.clone()));
    }
}

fn save_all(from: &Receiver<(PathBuf, DynamicImage)>) {
    set_priority(BACKGROUND);
    for (path, picture) in from {
        if let Some(file) = encode(picture) {
            let _ = std::fs::write(path, file);
        }
    }
}

pub fn encode(picture: DynamicImage) -> Option<Vec<u8>> {
    let mut file = Vec::new();
    if picture.color().has_alpha() {
        picture
            .write_to(&mut Cursor::new(&mut file), ImageFormat::Png)
            .ok()?;
        return Some(file);
    }
    let picture = picture.into_rgb8();
    let (width, height) = (picture.width() as u16, picture.height() as u16);
    let mut encoder = Encoder::new(&mut file, QUALITY);
    encoder.set_sampling_factor(SamplingFactor::F_2_2);
    encoder
        .encode(&picture, width, height, ColorType::Rgb)
        .ok()?;
    Some(file)
}
