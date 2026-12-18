/// A decoded picture, its colours multiplied by their alpha.
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub opaque: bool,
}

impl Pixels {
    pub fn clear((width, height): (u32, u32)) -> Self {
        Self {
            width,
            height,
            rgba: vec![0; width as usize * height as usize * 4],
            opaque: false,
        }
    }
}

/// Where the painter gets pictures that the scene only knows the key of.
pub trait Pictures {
    /// The picture, once it is decoded at about the size it is drawn at. `blur` is the standard deviation
    /// of a blur, in pixels of that size.
    fn take(&self, key: u64, size: (u32, u32), blur: f32) -> Option<Pixels>;
}

/// A picture as the scene names it. Those the host decodes have a key for their data.
pub(crate) fn id_of(data: &peniko::Blob<u8>) -> u64 {
    key_of(data.data()).map_or(data.id(), hosted_id)
}

const HOSTED: u64 = 1 << 63;

pub(crate) fn hosted_id(key: u64) -> u64 {
    key | HOSTED
}

/// A blurred picture is another one to the GPU.
pub(crate) fn blurred_id(id: u64, blur: f32) -> u64 {
    id ^ ((blur.to_bits() as u64) << 24)
}

pub(crate) fn key_of(data: &[u8]) -> Option<u64> {
    Some(u64::from_le_bytes(data.try_into().ok()?))
}

/// Copied only when some of it is see-through.
pub(crate) fn premultiplied(data: &[u8]) -> std::borrow::Cow<'_, [u8]> {
    if data.as_chunks::<4>().0.iter().all(|p| p[3] == 255) {
        return data.into();
    }
    let mut out = data.to_vec();
    for p in out.as_chunks_mut::<4>().0 {
        let a = p[3] as u32;
        for c in &mut p[..3] {
            *c = ((*c as u32 * a + 127) / 255) as u8;
        }
    }
    out.into()
}
