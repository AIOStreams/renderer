//! The page in the files beside this program, over the whole screen of an LG TV: `web/index.html` and what it loads,
//! `start.js` to run before it if there is one, and in `page.json` the address the page believes it has and the
//! name of the port the app's messages arrive through.
//!
//! In `start.js`, `__APPINFO__` stands for the app's `appinfo.json` and `__OS_INFO__` for what the TV says of its
//! system, as objects. The port also takes these messages, as JSON:
//! - `{"type":"exit"}` quits.
//! - `{"type":"log","level":"info"|"warn","message":…}` writes a line to the log, and `{"type":"log-tail"}` is
//!   answered with `{"type":"log-tail","text":…}`, its last lines.
//! - `{"type":"luna-call","id":…,"uri":…,"payload":{…},"subscribe":…}` calls a Luna service and is answered with
//!   `{"type":"luna-reply","id":…,"payload":{…}}`, once, or for each reply until `{"type":"luna-cancel","id":…}`.
//! - `{"type":"video-window","video":{…}}` letterboxes the video the pipeline's `videoInfo`, if any yet, tells of, and is
//!   answered with `{"type":"video-window","id":…}`, the window a load names, or a null id where the TV has none.
//! - `{"type":"player-frame","frame":{…}}` letterboxes it in the page's frame for it instead of the whole screen, in the
//!   page's pixels, beneath a hole through the page unless the frame is `hidden`; a null frame ends that.
//! - `{"type":"video-bind","mediaId":…,"paused":…}` tells of a load the pipeline completed, which webOS 4 and older
//!   show only once it is bound to the window, and with a null `mediaId` ends a bind under way.
//! - `{"type":"loopback","url":…}` is answered with `{"type":"loopback","url":…}`, where the TV's player can fetch it.
//!   With `"files":[{"name":…,"kind":…,"text"|"bytes"|"parts":…}]` instead, the answer is the folder they are served in.
//!   A file of `parts`, each an address and the track number its fragments get, is fetched and joined as it is asked for.
//! - `{"type":"crash-report"}` is answered with the last run's `at`, `cause` and `log` where it ended without quitting,
//!   until `{"type":"crash-seen","at":…}`.
#[cfg(target_os = "linux")]
fn main() {
    run::main();
}

#[cfg(not(target_os = "linux"))]
fn main() {}

#[cfg(target_os = "linux")]
mod run {
    extern crate emutls;

    use browser::{
        App, Client, Field, Fling, Folder, Handle, Hole, Preferences, Request, Setup, Shape,
    };
    use serde_json::{Value, json};
    use std::collections::HashMap;
    use std::ffi::CString;
    use std::fs;
    use std::os::unix::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex, OnceLock};
    use webos::luna::{self, Subscription};
    use webos::{
        Content, Fetch, File, Keyboard, Loopback, Part, Runs, Tasks, Tv, VideoPlane, quit,
    };

    const OS_INFO: &str = "/var/run/nyx/os_info.json";
    const DEVELOPER: &str = "/media/developer/temp";
    const TOAST: &str = "luna://com.webos.notification/createToast";
    const USER_AGENT: &str =
        "Mozilla/5.0 (Web0S; Linux) AppleWebKit/537.36 (KHTML, like Gecko) AIOStreams";
    const LOG_TAIL_LINES: usize = 80;

    type Started = Arc<OnceLock<Handle>>;

    /// In the screen's pixels.
    #[derive(Default)]
    struct Placing {
        video: Value,
        frame: Option<[f32; 4]>,
    }

    struct Host {
        id: String,
        page: Started,
        keyboard: Keyboard,
        tasks: Tasks,
        video: Arc<Mutex<Option<VideoPlane>>>,
        placing: Arc<Mutex<Placing>>,
        screen: (u32, u32),
        scale: f32,
        bus_names: Vec<String>,
        subscriptions: Mutex<HashMap<u64, Subscription>>,
        loopback: Mutex<Option<Loopback>>,
        log: PathBuf,
        runs: Arc<Runs>,
    }

    fn post(page: &Started, message: Value) {
        if let Some(page) = page.get() {
            page.post(message.to_string());
        }
    }

    impl Host {
        fn call(&self, message: &Value) {
            let id = message["id"].clone();
            let uri = message["uri"].as_str().unwrap_or_default();
            let payload = match &message["payload"] {
                Value::Null => "{}".to_string(),
                payload => payload.to_string(),
            };
            let page = self.page.clone();
            let reply = move |text: &str| {
                let payload = serde_json::from_str::<Value>(text).unwrap_or_default();
                post(
                    &page,
                    json!({ "type": "luna-reply", "id": id, "payload": payload }),
                );
            };
            let bus = match luna::open(&self.bus_names) {
                Ok(bus) => bus,
                Err(error) => {
                    let failure = json!({ "returnValue": false, "errorText": error });
                    return reply(&failure.to_string());
                }
            };
            match (message["subscribe"].as_bool(), message["id"].as_u64()) {
                (Some(true), Some(id)) => {
                    let subscription = bus.subscribe(uri, &payload, reply);
                    let ended = self.subscriptions.lock().unwrap().insert(id, subscription);
                    if let Some(ended) = ended {
                        bus.cancel(ended);
                    }
                }
                _ => bus.call(uri, &payload, reply),
            }
        }

        fn cancel(&self, message: &Value) {
            let Some(id) = message["id"].as_u64() else {
                return;
            };
            let subscription = self.subscriptions.lock().unwrap().remove(&id);
            if let (Some(subscription), Ok(bus)) = (subscription, luna::open(&self.bus_names)) {
                bus.cancel(subscription);
            }
        }

        fn show_video(&self, message: &Value) {
            self.placing.lock().unwrap().video = message["video"].clone();
            let (video, placing, page, screen) = (
                self.video.clone(),
                self.placing.clone(),
                self.page.clone(),
                self.screen,
            );
            let app_id = self.id.clone();
            self.tasks.run(move || {
                let mut video = video.lock().unwrap();
                if video.is_none() {
                    match VideoPlane::open(&app_id) {
                        Ok(plane) => *video = Some(plane),
                        Err(error) => log::warn!("no video plane: {error}"),
                    }
                }
                let id = video.as_ref().map(|plane| {
                    let placing = placing.lock().unwrap();
                    plane.place(&placing.video, placing.frame, screen);
                    plane.id().to_string()
                });
                post(&page, json!({ "type": "video-window", "id": id }));
            });
        }

        fn frame_video(&self, message: &Value) {
            let frame = &message["frame"];
            let px = |key: &str| frame[key].as_f64().unwrap_or_default() as f32 * self.scale;
            let area = frame
                .is_object()
                .then(|| [px("x"), px("y"), px("width"), px("height")]);
            self.placing.lock().unwrap().frame = area;
            let (video, placing, screen) = (self.video.clone(), self.placing.clone(), self.screen);
            self.tasks.run(move || {
                if let Some(plane) = video.lock().unwrap().as_ref() {
                    let placing = placing.lock().unwrap();
                    plane.place(&placing.video, placing.frame, screen);
                }
            });
            let (radius, bottom) = (px("radius"), px("bottomRadius"));
            let hole = area
                .filter(|_| frame["hidden"].as_bool() != Some(true))
                .map(|[left, top, width, height]| Hole {
                    left,
                    top,
                    width,
                    height,
                    radii: [radius, radius, bottom, bottom],
                });
            if let Some(page) = self.page.get() {
                page.cut(hole);
            }
        }

        fn bind_video(&self, message: &Value) {
            if let Some(plane) = self.video.lock().unwrap().as_ref() {
                plane.bind(
                    message["mediaId"].as_str(),
                    message["paused"].as_bool().unwrap_or(false),
                );
            }
        }

        fn serve(&self, message: &Value) {
            let mut loopback = self.loopback.lock().unwrap();
            if loopback.is_none() {
                // As the page's own requests go, since some links play only from the address that asked for them.
                let client = Client::new(USER_AGENT);
                let fetch: Fetch = Arc::new(move |url| {
                    let request = Request {
                        method: "GET".into(),
                        url: url.into(),
                        headers: String::new(),
                        body: Vec::new(),
                    };
                    client.send(&request).map(|r| (r.status, r.body))
                });
                match Loopback::open(fetch) {
                    Ok(opened) => *loopback = Some(opened),
                    Err(error) => log::warn!("no loopback: {error}"),
                }
            }
            if let Some(files) = message["files"].as_array() {
                let files = files.iter().map(file).collect();
                let folder = loopback.as_mut().map(|loopback| loopback.serve(files));
                return post(&self.page, json!({ "type": "loopback", "url": folder }));
            }
            let url = message["url"].as_str().unwrap_or_default();
            let url = match loopback.as_mut() {
                Some(loopback) => loopback.playable(url),
                None => url.to_string(),
            };
            post(&self.page, json!({ "type": "loopback", "url": url }));
        }

        fn log_tail(&self) {
            let text = fs::read_to_string(&self.log).unwrap_or_default();
            let lines: Vec<&str> = text.lines().collect();
            let tail = lines[lines.len().saturating_sub(LOG_TAIL_LINES)..].join("\n");
            post(&self.page, json!({ "type": "log-tail", "text": tail }));
        }
    }

    impl App for Host {
        fn on_message(&self, text: &str) {
            let Ok(message) = serde_json::from_str::<Value>(text) else {
                return;
            };
            match message["type"].as_str().unwrap_or_default() {
                "exit" => quit(),
                "log" => {
                    let line = message["message"].as_str().unwrap_or_default();
                    match message["level"].as_str() {
                        Some("warn" | "error") => log::warn!(target: "page", "{line}"),
                        _ => log::info!(target: "page", "{line}"),
                    }
                }
                "log-tail" => self.log_tail(),
                "crash-report" => {
                    let mut report = self.runs.report();
                    report["type"] = "crash-report".into();
                    post(&self.page, report);
                }
                "crash-seen" => self.runs.seen(message["at"].as_f64().unwrap_or_default()),
                "luna-call" => self.call(&message),
                "luna-cancel" => self.cancel(&message),
                "video-window" => self.show_video(&message),
                "video-bind" => self.bind_video(&message),
                "player-frame" => self.frame_video(&message),
                "loopback" => self.serve(&message),
                _ => {}
            }
        }

        fn on_link(&self, url: &str) {
            log::info!("link to {url}");
        }

        fn on_field(&self, field: Option<&Field>) {
            if field.is_none() {
                self.keyboard.show(false);
            }
        }

        fn on_keyboard(&self, shows: bool) {
            self.keyboard.show(shows);
        }

        fn on_failed(&self, reason: &str) {
            let toast = json!({ "sourceId": self.id, "message": format!("The app couldn't start: {reason}") });
            match luna::open(&self.bus_names) {
                Ok(bus) => bus.call(TOAST, &toast.to_string(), |_| quit()),
                Err(_) => quit(),
            }
        }
    }

    fn file(message: &Value) -> File {
        let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
        let content = if let Some(parts) = message["parts"].as_array() {
            let part = |part: &Value| Part {
                url: text(&part["url"]),
                track: part["track"].as_u64().map(|track| track as u32),
            };
            Content::Parts(parts.iter().map(part).collect())
        } else if let Some(bytes) = message["bytes"].as_array() {
            let byte = |byte: &Value| byte.as_u64().unwrap_or_default() as u8;
            Content::Bytes(bytes.iter().map(byte).collect())
        } else {
            Content::Bytes(text(&message["text"]).into_bytes())
        };
        File {
            name: text(&message["name"]),
            kind: text(&message["kind"]),
            content,
        }
    }

    fn object(text: &str) -> Value {
        serde_json::from_str::<Value>(text)
            .ok()
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}))
    }

    /// Where the app may write, which the TV gives no fixed place for. A folder in memory loses it all at power off.
    fn data_folder(id: &str) -> PathBuf {
        let home = std::env::var_os("HOME").map(|home| Path::new(&home).join(format!(".{id}")));
        let folders: Vec<PathBuf> = home
            .into_iter()
            .chain([std::env::temp_dir().join(id), Path::new(DEVELOPER).join(id)])
            .collect();
        let writable = |folder: &&PathBuf| {
            fs::create_dir_all(folder).is_ok() && fs::write(folder.join(".writable"), b"").is_ok()
        };
        let lasting = folders.iter().find(|f| writable(f) && !in_memory(f));
        lasting
            .or_else(|| folders.iter().find(writable))
            .cloned()
            .unwrap_or_else(std::env::temp_dir)
    }

    // The TVs' f_type is narrower than x86-64's, which clippy checks.
    #[allow(clippy::unnecessary_cast)]
    fn in_memory(folder: &Path) -> bool {
        let Ok(path) = CString::new(folder.as_os_str().as_bytes()) else {
            return false;
        };
        let mut stats: libc::statfs = unsafe { std::mem::zeroed() };
        let found = unsafe { libc::statfs(path.as_ptr(), &mut stats) } == 0;
        found && stats.f_type as i64 == libc::TMPFS_MAGIC as i64
    }

    pub fn main() {
        let here = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf))
            .unwrap_or_default();
        let read = |name: &str| fs::read_to_string(here.join(name)).unwrap_or_default();
        let page_info = object(&read("page.json"));
        let app_info = object(&read("appinfo.json"));
        let id = app_info["id"].as_str().unwrap_or_default().to_string();
        let data = data_folder(&id);
        let runs = Arc::new(Runs::start(&data));
        let log = data.join(browser::logs::FILE);
        // The TV sends a native app's own output nowhere.
        browser::logs::start(Some(&log), Box::new(|_, _| {}));
        if in_memory(&data) {
            log::warn!(
                "{} is in memory, so it empties at power off",
                data.display()
            );
        }
        let tv = match Tv::open(&id) {
            Ok(tv) => tv,
            Err(e) => {
                log::error!("no window: {e}");
                return;
            }
        };
        let size = tv.size();
        let scale = size.1 as f32 / 720.0;
        let language = std::env::var("LANG").unwrap_or_default();
        let language = language.split('.').next().unwrap_or("en").replace('_', "-");
        let start_script = read("start.js")
            .replace("__APPINFO__", &app_info.to_string())
            .replace(
                "__OS_INFO__",
                &object(&fs::read_to_string(OS_INFO).unwrap_or_default()).to_string(),
            );
        let started = Started::default();
        let video = Arc::default();
        let host = Host {
            id: id.clone(),
            page: started.clone(),
            keyboard: tv.keyboard(),
            tasks: tv.tasks(),
            video: Arc::clone(&video),
            placing: Arc::default(),
            screen: size,
            scale,
            // What a native app's role lets it take on the bus, the second while the hub still holds the first
            // for a process that died.
            bus_names: vec![
                format!("com.webos.media.client.{id}"),
                format!("com.webos.media.client.{id}.{}", std::process::id()),
            ],
            subscriptions: Mutex::default(),
            loopback: Mutex::default(),
            log,
            runs: Arc::clone(&runs),
        };
        let shape = Shape::new(size, scale);
        let page = browser::start(Setup {
            files: Arc::new(Folder(here.join("web"))),
            app: Box::new(host),
            screen: tv.screen(),
            shape,
            pointer: tv.pointer(),
            preferences: Preferences::default(),
            fling: Fling::Chromium,
            long_press_ms: 500,
            address: page_info["address"].as_str().unwrap_or_default().into(),
            start_script,
            port: page_info["port"].as_str().unwrap_or_default().into(),
            user_agent: USER_AGENT.into(),
            language,
            cache: data.join("cache"),
            picture_cache_bytes: 64 << 20,
            subtitle_cache_mb: 32,
            data,
            is_see_through: true,
            flags: String::new(),
        });
        let _ = started.set(page.clone());
        tv.run(&page, shape);
        runs.end();
        let stopped = page.stop_and_wait();
        video.lock().unwrap().take();
        // The display thread calls SDL as it ends, which can be after the wait.
        if stopped {
            drop(tv);
        } else {
            std::mem::forget(tv);
        }
        luna::close();
    }
}
