mod acb;
mod exported_window;

use acb::Acb;
use exported_window::ExportedWindow;
use serde_json::Value;
use std::ffi::c_int;

#[repr(C)]
#[derive(Clone, Copy)]
struct Rect {
    x: c_int,
    y: c_int,
    w: c_int,
    h: c_int,
}

pub enum VideoPlane {
    Window(ExportedWindow),
    Acb(Acb),
}

impl VideoPlane {
    /// On the thread that runs the TV's loop.
    pub fn open(app_id: &str) -> Result<Self, String> {
        // LG took libAcbAPI out in webOS 5, where SDL exports a window instead. The ACB comes first, as an SDL
        // may have the functions for a window where the TV can't show one.
        match Acb::open(app_id) {
            Ok(acb) => Ok(Self::Acb(acb)),
            Err(no_acb) => ExportedWindow::open()
                .map(Self::Window)
                .map_err(|error| format!("{no_acb}, and {error}")),
        }
    }

    pub fn id(&self) -> &str {
        match self {
            Self::Window(window) => window.id(),
            // A load that names no window never fetches anything.
            Self::Acb(_) => "window_id_dummy",
        }
    }

    pub fn place(&self, video: &Value, area: (u32, u32)) {
        let side = |name: &str| {
            video[name]
                .as_u64()
                .filter(|&side| side > 0)
                .map(|side| side as u32)
        };
        let size = side("width").zip(side("height")).unwrap_or(area);
        let (w, h) = (size.0.max(1) as f64, size.1.max(1) as f64);
        let scale = (area.0 as f64 / w).min(area.1 as f64 / h);
        let (shown_w, shown_h) = ((w * scale).round() as c_int, (h * scale).round() as c_int);
        let (area_w, area_h) = (area.0 as c_int, area.1 as c_int);
        let shown = Rect {
            x: (area_w - shown_w) / 2,
            y: (area_h - shown_h) / 2,
            w: shown_w,
            h: shown_h,
        };
        match self {
            Self::Window(window) => window.place(size, shown),
            Self::Acb(acb) => acb.place(video, shown, (shown_w, shown_h) == (area_w, area_h)),
        }
    }

    /// With no `media`, ends a bind under way.
    pub fn bind(&self, media: Option<&str>, is_paused: bool) {
        if let Self::Acb(acb) = self {
            acb.bind(media, is_paused);
        }
    }
}
