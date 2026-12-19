use super::Rect;
use crate::dl;
use std::ffi::{CStr, CString, c_char, c_int};
use std::ptr::null_mut;

type Create = unsafe extern "C" fn(kind: c_int) -> *const c_char;
type Place = unsafe extern "C" fn(id: *const c_char, source: *mut Rect, shown: *mut Rect) -> c_int;
type Crop = unsafe extern "C" fn(
    id: *const c_char,
    whole: *mut Rect,
    source: *mut Rect,
    shown: *mut Rect,
) -> c_int;
type Destroy = unsafe extern "C" fn(id: *const c_char);

const VIDEO: c_int = 0;

/// SDL-webOS has these from webOS 5, so they're looked up rather than linked.
pub struct ExportedWindow {
    id: CString,
    place: Place,
    crop: Option<Crop>,
    destroy: Destroy,
}

impl ExportedWindow {
    pub(super) fn open() -> Result<Self, String> {
        let process = null_mut();
        let (create, place, crop, destroy) = unsafe {
            (
                dl::function::<Create>(process, c"SDL_webOSCreateExportedWindow")?,
                dl::function::<Place>(process, c"SDL_webOSSetExportedWindow")?,
                dl::function::<Crop>(process, c"SDL_webOSExportedSetCropRegion").ok(),
                dl::function::<Destroy>(process, c"SDL_webOSDestroyExportedWindow")?,
            )
        };
        let id = unsafe { create(VIDEO) };
        if id.is_null() {
            return Err("SDL made no video window".into());
        }
        let id = unsafe { CStr::from_ptr(id) }.to_owned();
        Ok(Self {
            id,
            place,
            crop,
            destroy,
        })
    }

    pub(super) fn id(&self) -> &str {
        self.id.to_str().unwrap_or_default()
    }

    /// `source` is the part of the video to show, in its own pixels, out of `whole`.
    pub(super) fn place(&self, mut source: Rect, mut shown: Rect, whole: Option<Rect>) {
        match (self.crop, whole) {
            // The window alone fits the whole video into `shown`, whatever `source` says.
            (Some(crop), Some(mut whole)) if whole != source => unsafe {
                crop(self.id.as_ptr(), &mut whole, &mut source, &mut shown)
            },
            _ => unsafe { (self.place)(self.id.as_ptr(), &mut source, &mut shown) },
        };
    }
}

impl Drop for ExportedWindow {
    fn drop(&mut self) {
        unsafe { (self.destroy)(self.id.as_ptr()) };
    }
}
