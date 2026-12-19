use super::Rect;
use crate::dl;
use serde_json::{Value, json};
use std::ffi::{CString, c_char, c_int, c_long};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

type Handle = c_long;
type Task = c_long;
type Told = extern "C" fn(Handle, Task, c_long, c_long, c_long, c_int);

const PLAYER_VIDEO: c_int = 0;
const SINK_MAIN: c_int = 0;
const FOREGROUND: c_int = 1;
const LOADED: c_int = 1;
const PLAYING: c_int = 2;
const PAUSED: c_int = 3;
const DONE: c_int = 1;

/// Its calls return before the service behind them acts on them, and the service refuses one that comes too
/// soon after the last.
const STEP: Duration = Duration::from_millis(200);
const DESCRIBED: Duration = Duration::from_millis(300);

struct Api {
    set_media_id: unsafe extern "C" fn(Handle, *const c_char) -> c_int,
    set_state: unsafe extern "C" fn(Handle, c_int, c_int, *mut Task) -> c_int,
    connect: unsafe extern "C" fn(Handle, c_int, *mut Task) -> c_int,
    set_video_data: unsafe extern "C" fn(Handle, *const c_char, *mut Task) -> c_int,
    set_audio_data: Option<unsafe extern "C" fn(Handle, *const c_char, *mut Task) -> c_int>,
    set_window:
        unsafe extern "C" fn(Handle, c_long, c_long, c_long, c_long, c_int, *mut Task) -> c_int,
    finalize: Option<unsafe extern "C" fn(Handle) -> c_int>,
    destroy: unsafe extern "C" fn(Handle),
}

/// Before webOS 5 the pipeline's video shows only once each load is tied to the display through libAcbAPI.
pub struct Acb(Arc<Shared>);

struct Shared {
    api: Api,
    handle: Handle,
    app_id: CString,
    binds: AtomicU64,
    placed: AtomicU64,
    place: Mutex<Place>,
}

struct Place {
    video: Value,
    shown: Rect,
    is_whole: bool,
}

extern "C" fn told(_: Handle, task: Task, event: c_long, app: c_long, play: c_long, _: c_int) {
    log::info!("acb: task {task} event {event} app {app} play {play}");
}

impl Acb {
    pub(super) fn open(app_id: &str) -> Result<Self, String> {
        let library = dl::open(&[c"libAcbAPI.so.1"])?;
        let (create, initialize, set_sink, api) = unsafe {
            let create: unsafe extern "C" fn() -> Handle = dl::function(library, c"AcbAPI_create")?;
            let initialize: unsafe extern "C" fn(Handle, c_int, *const c_char, Told) -> c_int =
                dl::function(library, c"AcbAPI_initialize")?;
            let set_sink: unsafe extern "C" fn(Handle, c_int) -> c_int =
                dl::function(library, c"AcbAPI_setSinkType")?;
            let api = Api {
                set_media_id: dl::function(library, c"AcbAPI_setMediaId")?,
                set_state: dl::function(library, c"AcbAPI_setState")?,
                connect: dl::function(library, c"AcbAPI_connectDass")?,
                set_video_data: dl::function(library, c"AcbAPI_setMediaVideoData")?,
                // webOS 3.4 has none.
                set_audio_data: dl::function(library, c"AcbAPI_setMediaAudioData").ok(),
                set_window: dl::function(library, c"AcbAPI_setDisplayWindow")?,
                finalize: dl::function(library, c"AcbAPI_finalize").ok(),
                destroy: dl::function(library, c"AcbAPI_destroy")?,
            };
            (create, initialize, set_sink, api)
        };
        let app_id = CString::new(app_id).map_err(|e| e.to_string())?;
        let handle = unsafe { create() };
        if handle == 0 {
            return Err("libAcbAPI made no ACB".into());
        }
        let shared = Shared {
            api,
            handle,
            app_id,
            binds: AtomicU64::new(0),
            placed: AtomicU64::new(0),
            place: Mutex::new(Place {
                video: Value::Null,
                shown: Rect {
                    x: 0,
                    y: 0,
                    w: 0,
                    h: 0,
                },
                is_whole: true,
            }),
        };
        if unsafe { initialize(handle, PLAYER_VIDEO, shared.app_id.as_ptr(), told) } == 0 {
            return Err("libAcbAPI refused to start".into());
        }
        unsafe { set_sink(handle, SINK_MAIN) };
        Ok(Self(Arc::new(shared)))
    }

    pub(super) fn place(&self, video: &Value, shown: Rect, is_whole: bool) {
        let shared = &self.0;
        *shared.place.lock().unwrap() = Place {
            video: video.clone(),
            shown,
            is_whole,
        };
        let latest = shared.binds.load(Ordering::SeqCst);
        if latest > 0 && shared.placed.load(Ordering::SeqCst) == latest {
            shared.show();
        }
    }

    pub(super) fn bind(&self, media: Option<&str>, is_paused: bool) {
        let number = self.0.binds.fetch_add(1, Ordering::SeqCst) + 1;
        let Some(media) = media.and_then(|media| CString::new(media).ok()) else {
            return;
        };
        let bind = Bind {
            shared: Arc::clone(&self.0),
            number,
            media,
            state: if is_paused { PAUSED } else { PLAYING },
        };
        thread::spawn(move || bind.run());
    }
}

impl Drop for Acb {
    fn drop(&mut self) {
        self.0.binds.fetch_add(1, Ordering::SeqCst);
    }
}

impl Shared {
    fn show(&self) -> c_int {
        let place = self.place.lock().unwrap();
        let (shown, is_whole) = (place.shown, place.is_whole);
        let (x, y, w, h) = (
            shown.x as c_long,
            shown.y as c_long,
            shown.w as c_long,
            shown.h as c_long,
        );
        unsafe { (self.api.set_window)(self.handle, x, y, w, h, is_whole as c_int, &mut 0) }
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        unsafe {
            if let Some(finalize) = self.api.finalize {
                finalize(self.handle);
            }
            (self.api.destroy)(self.handle);
        }
    }
}

struct Bind {
    shared: Arc<Shared>,
    number: u64,
    media: CString,
    state: c_int,
}

impl Bind {
    fn run(self) {
        let (api, handle) = (&self.shared.api, self.shared.handle);
        let steps: [(&str, Duration, &dyn Fn() -> c_int); 6] = [
            ("media", STEP, &|| unsafe {
                (api.set_media_id)(handle, self.media.as_ptr())
            }),
            ("loaded", STEP, &|| unsafe {
                (api.set_state)(handle, FOREGROUND, LOADED, &mut 0)
            }),
            ("connected", STEP, &|| unsafe {
                (api.connect)(handle, SINK_MAIN, &mut 0)
            }),
            ("described", DESCRIBED, &|| self.describe()),
            ("placed", Duration::ZERO, &|| {
                self.shared.placed.store(self.number, Ordering::SeqCst);
                self.shared.show()
            }),
            ("playing", Duration::ZERO, &|| unsafe {
                (api.set_state)(handle, FOREGROUND, self.state, &mut 0)
            }),
        ];
        for (step, pause, call) in steps {
            if self.shared.binds.load(Ordering::SeqCst) != self.number {
                log::info!("acb: a later load ended a bind before {step}");
                return;
            }
            log::info!("acb: {step} {}", call());
            thread::sleep(pause);
        }
    }

    /// From what the pipeline has told of the video by now.
    fn describe(&self) -> c_int {
        let (api, handle) = (&self.shared.api, self.shared.handle);
        let media = self.media.to_str().unwrap_or_default();
        let video = self.shared.place.lock().unwrap().video.clone();
        let hdr = find(&video, "hdrType")
            .and_then(Value::as_str)
            .unwrap_or("none");
        let tell = |data: unsafe extern "C" fn(Handle, *const c_char, *mut Task) -> c_int,
                    value: Value| {
            let text = CString::new(value.to_string()).unwrap_or_default();
            unsafe { data(handle, text.as_ptr(), &mut 0) }
        };
        let mut done = tell(api.set_video_data, described(media, &video, hdr));
        // A display that refuses the HDR still shows the picture.
        if done != DONE && hdr != "none" {
            done = tell(api.set_video_data, described(media, &video, "none"));
        }
        if let Some(set_audio_data) = api.set_audio_data {
            tell(
                set_audio_data,
                json!({ "context": media, "audio": { "immersive": "none" } }),
            );
        }
        done
    }
}

/// The display service shows nothing until told this. Before webOS 5 it reads the colour details under these
/// names.
fn described(media: &str, info: &Value, hdr: &str) -> Value {
    let number = |key: &str| find(info, key).and_then(Value::as_f64);
    let scan = find(info, "scanType")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let mut video = json!({
        "adaptive": false,
        "bitRate": number("bitRate").unwrap_or(0.0) as i64,
        "data3D": { "currentPattern": "2d", "originalPattern": "2d", "typeLR": "LR" },
        "frameRate": number("frameRate").unwrap_or(30.0),
        "hdrType": hdr,
        "width": number("width").unwrap_or(1920.0) as i64,
        "height": number("height").unwrap_or(1080.0) as i64,
        "hfr": false,
        "path": "network",
        "pixelAspectRatio": { "height": 1, "width": 1 },
        "rotation": "0",
        "scanType": if scan.contains("inter") { "VIDEO_INTERLACED" } else { "VIDEO_PROGRESSIVE" },
        "specificRendering": "none",
    });
    let colour = match hdr {
        "HDR10" => Some(info),
        "none" => None,
        _ => return json!({ "content": "movie", "context": media, "video": video }),
    };
    let take = |key: &str, unknown: f64| {
        let value = colour
            .and_then(|info| find(info, key))
            .and_then(Value::as_f64);
        json!(value.unwrap_or(unknown) as i64)
    };
    video["mediaSei"] = [
        "displayPrimariesX0",
        "displayPrimariesX1",
        "displayPrimariesX2",
        "displayPrimariesY0",
        "displayPrimariesY1",
        "displayPrimariesY2",
        "maxContentLightLevel",
        "maxDisplayMasteringLuminance",
        "maxPicAverageLightLevel",
        "minDisplayMasteringLuminance",
        "whitePointX",
        "whitePointY",
    ]
    .iter()
    .map(|key| (key.to_string(), take(key, 0.0)))
    .collect();
    // 2 is unspecified.
    video["mediaVui"] = json!({
        "colorPrimaries": take("colorPrimaries", 2.0),
        "matrixCoeffs": take("matrixCoeffs", 2.0),
        "transferCharacteristics": take("transferCharacteristics", 2.0),
        "videoFullRangeFlag": false,
    });
    json!({ "content": "movie", "context": media, "video": video })
}

/// Anywhere in `videoInfo`, whose layout isn't known for every version.
fn find<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    match value {
        Value::Object(map) => map
            .get(key)
            .or_else(|| map.values().find_map(|value| find(value, key))),
        Value::Array(items) => items.iter().find_map(|value| find(value, key)),
        _ => None,
    }
}
