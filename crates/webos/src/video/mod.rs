mod acb;
mod exported_window;

use acb::Acb;
use exported_window::ExportedWindow;
use serde_json::Value;
use std::ffi::c_int;

#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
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

    /// Letterboxes the video the pipeline's `videoInfo` tells of in `area`, the whole screen without one. What lies
    /// past the screen's edges is cut off, which webOS 4 and older can only do by squeezing the picture.
    pub fn place(&self, video: &Value, area: Option<[f32; 4]>, screen: (u32, u32)) {
        let (screen_w, screen_h) = (screen.0 as f64, screen.1 as f64);
        let [x, y, area_w, area_h] = area
            .map(|area| area.map(f64::from))
            .unwrap_or([0.0, 0.0, screen_w, screen_h]);
        let side = |name: &str| video[name].as_f64().filter(|&side| side > 0.0);
        let known = side("width").zip(side("height"));
        let (w, h) = known.unwrap_or((area_w, area_h));
        let (w, h) = (w.max(1.0), h.max(1.0));
        let scale = (area_w / w).min(area_h / h).max(f64::MIN_POSITIVE);
        let (left, top) = (
            x + (area_w - w * scale) / 2.0,
            y + (area_h - h * scale) / 2.0,
        );
        let (from_x, from_y) = (left.max(0.0), top.max(0.0));
        let (to_x, to_y) = (
            (left + w * scale).min(screen_w),
            (top + h * scale).min(screen_h),
        );
        let rect = |x: f64, y: f64, w: f64, h: f64| Rect {
            x: x.round() as c_int,
            y: y.round() as c_int,
            w: w.max(1.0).round() as c_int,
            h: h.max(1.0).round() as c_int,
        };
        let shown = rect(from_x, from_y, to_x - from_x, to_y - from_y);
        let source = rect(
            (from_x - left) / scale,
            (from_y - top) / scale,
            (to_x - from_x) / scale,
            (to_y - from_y) / scale,
        );
        match self {
            Self::Window(window) => {
                window.place(source, shown, known.map(|(w, h)| rect(0.0, 0.0, w, h)))
            }
            Self::Acb(acb) => {
                let is_whole = (shown.w, shown.h) == (screen.0 as c_int, screen.1 as c_int);
                acb.place(video, shown, is_whole)
            }
        }
    }

    /// With no `media`, ends a bind under way.
    pub fn bind(&self, media: Option<&str>, is_paused: bool) {
        if let Self::Acb(acb) = self {
            acb.bind(media, is_paused);
        }
    }
}
