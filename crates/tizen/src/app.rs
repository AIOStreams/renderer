//! What the .NET host calls, all on the thread that runs Ecore's main loop.
use crate::Tv;
use browser::{App, Edit, Field, Fling, Folder, Handle, Hole, Preferences, Setup, Shape};
use std::ffi::{CStr, CString, c_char, c_int};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::{Arc, Mutex};

/// `kind` 0 for a message, 1 for a link to open, 2 for a failure, 3 for the text field that has focus (`text`, its
/// kind in `extra`, `flag` set when it asks for the keyboard) and 4 for none.
pub type Tell = extern "C" fn(kind: c_int, text: *const c_char, extra: *const c_char, flag: c_int);

struct Host {
    tell: Tell,
    field: Mutex<Option<(String, String)>>,
}

impl Host {
    fn new(tell: Tell) -> Self {
        Self {
            tell,
            field: Mutex::new(None),
        }
    }

    fn tell(&self, kind: c_int, text: &str, extra: Option<&str>, flag: bool) {
        let text = CString::new(text).unwrap_or_default();
        let extra = extra.and_then(|e| CString::new(e).ok());
        let extra = extra.as_ref().map_or(null(), |e| e.as_ptr());
        (self.tell)(kind, text.as_ptr(), extra, flag as c_int);
    }
}

impl App for Host {
    fn on_message(&self, text: &str) {
        self.tell(0, text, None, false);
    }

    fn on_link(&self, url: &str) {
        self.tell(1, url, None, false);
    }

    fn on_field(&self, field: Option<&Field>) {
        // The .NET host knows a field by its text and by `inputmode`, or its type without one.
        let next = field.map(|f| {
            let kind = if f.mode.is_empty() { &f.kind } else { &f.mode };
            (f.text.clone(), kind.clone())
        });
        let mut last = self.field.lock().unwrap();
        if *last == next {
            return;
        }
        match &next {
            Some((text, kind)) => self.tell(3, text, Some(kind), false),
            None => self.tell(4, "", None, false),
        }
        *last = next;
    }

    fn on_keyboard(&self, shows: bool) {
        let field = self.field.lock().unwrap().clone();
        match field {
            Some((text, kind)) if shows => self.tell(3, &text, Some(&kind), true),
            _ => self.tell(4, "", None, false),
        }
    }

    fn on_failed(&self, reason: &str) {
        self.tell(2, reason, None, false);
    }
}

pub struct Running {
    tv: Tv,
    page: Handle,
    scale: f32,
}

#[repr(C)]
pub struct Start {
    folder: *const c_char,
    address: *const c_char,
    start_script: *const c_char,
    port: *const c_char,
    user_agent: *const c_char,
    language: *const c_char,
    cache: *const c_char,
    data: *const c_char,
    log: *const c_char,
}

fn text(from: *const c_char) -> String {
    if from.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(from) }
        .to_string_lossy()
        .into_owned()
}

/// Null when there is no window, after telling why.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn renderer_start(start: &Start, tell: Tell) -> *mut Running {
    browser::logs::start(
        Some(Path::new(&text(start.log))),
        Box::new(crate::dlog::write),
    );
    // The TV's compositor halves the frame rate of a see-through window.
    let is_see_through = false;
    let mut tv = match Tv::open(is_see_through) {
        Ok(tv) => tv,
        Err(e) => {
            Host::new(tell).tell(2, &e, None, false);
            return null_mut();
        }
    };
    let size = tv.size();
    // A TV draws its menus at 1920 by 1080, a CSS pixel being 1.5 of those.
    let scale = size.1 as f32 / 720.0;
    let page = browser::start(Setup {
        files: Arc::new(Folder(PathBuf::from(text(start.folder)))),
        app: Box::new(Host::new(tell)),
        screen: tv.screen(),
        shape: Shape::new(size, scale),
        pointer: tv.pointer(),
        preferences: Preferences::default(),
        fling: Fling::Chromium,
        long_press_ms: 500,
        address: text(start.address),
        start_script: text(start.start_script),
        port: text(start.port),
        user_agent: text(start.user_agent),
        language: text(start.language),
        cache: PathBuf::from(text(start.cache)),
        // The TVs give all their apps together under a gigabyte.
        picture_cache_bytes: 48 << 20,
        subtitle_cache_mb: 32,
        data: PathBuf::from(text(start.data)),
        is_see_through,
        flags: String::new(),
    });
    tv.show(page.clone());
    Box::into_raw(Box::new(Running { tv, page, scale }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn renderer_post(running: &Running, message: *const c_char) {
    running.page.post(text(message));
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn renderer_type(running: &Running, value: *const c_char) {
    running.page.edit(Edit::SetText(text(value)));
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn renderer_see_through(running: &mut Running, is_see_through: c_int) {
    running.tv.set_see_through(is_see_through != 0);
    running.page.see_through(is_see_through != 0);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn renderer_hidden(running: &Running, is_hidden: c_int) {
    running.page.set_hidden(is_hidden != 0);
}

/// The window's pixels to a CSS pixel.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn renderer_scale(running: &Running) -> f32 {
    running.scale
}

/// In the window's pixels; a width of 0 fills the hole in again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn renderer_cut(
    running: &Running,
    left: f32,
    top: f32,
    width: f32,
    height: f32,
    top_radius: f32,
    bottom_radius: f32,
) {
    let hole = Hole {
        left,
        top,
        width,
        height,
        radii: [top_radius, top_radius, bottom_radius, bottom_radius],
    };
    running.page.cut((width > 0.0).then_some(hole));
}

/// The keyboard's own window closed, which gives the page's window back the remote.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn renderer_focus(running: &mut Running) {
    running.tv.focus();
    running.page.keyboard_closed();
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn renderer_stop(running: *mut Running) {
    let Running { tv, page, .. } = *unsafe { Box::from_raw(running) };
    drop(tv);
    page.stop_and_wait();
}
