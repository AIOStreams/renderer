//! The page in the files beside this program, over the whole screen of an LG TV: `web/index.html` and what it loads,
//! `start.js` to run before it if there is one, and in `page.json` the address the page believes it has and the
//! name of the port the app's messages arrive through.
//!
//! `appinfo.json` needs `"nativeLifeCycleInterfaceVersion": 2`, for the app to be told of relaunches and closing.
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
//! - `{"type":"crash-report"}` is answered with the last run's `at`, `cause` and `log` where it ended without quitting,
//!   until `{"type":"crash-seen","at":…}`.
//! - `{"type":"find-servers"}` is answered with `{"type":"find-servers","servers":[…]}`, the Jellyfin servers on the
//!   local network as `{"id","name","address"}`.
//! - `{"type":"links-ready"}` is answered with `{"type":"link","url":…}`, the `aiostreams://` link the app was opened
//!   with as its `link` parameter, if any, and from then on each link it is relaunched with is sent the same way.
#[cfg(target_os = "linux")]
fn main() {
    run::main();
}

#[cfg(not(target_os = "linux"))]
fn main() {}

#[cfg(target_os = "linux")]
mod run {
    extern crate emutls;

    use browser::{App, Field, Fling, Folder, Handle, Hole, Preferences, Setup, Shape};
    use serde_json::{Value, json};
    use std::collections::HashMap;
    use std::ffi::CString;
    use std::fs;
    use std::os::unix::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex, OnceLock, mpsc};
    use std::time::Duration;
    use webos::luna::{self, Subscription};
    use webos::{Keyboard, Loopback, Runs, Tasks, Tv, VideoPlane, quit};

    const OS_INFO: &str = "/var/run/nyx/os_info.json";
    const DEVELOPER: &str = "/media/developer/temp";
    const TOAST: &str = "luna://com.webos.notification/createToast";
    const LOG_TAIL_LINES: usize = 80;
    const REGISTERED_WITHIN: Duration = Duration::from_secs(1);

    type Started = Arc<OnceLock<Handle>>;

    /// In the screen's pixels.
    #[derive(Default)]
    struct Placing {
        video: Value,
        frame: Option<[f32; 4]>,
    }

    #[derive(Default)]
    struct Links {
        pending: Option<String>,
        asked: bool,
    }

    impl Links {
        /// Keeps `link` if there is one, and gives up the one kept once the page has asked.
        fn send(&mut self, link: Option<String>, page: &Started) {
            if link.is_some() {
                self.pending = link;
            }
            if self.asked
                && page.get().is_some()
                && let Some(url) = self.pending.take()
            {
                post(page, json!({ "type": "link", "url": url }));
            }
        }
    }

    // At the top when relaunched, under `parameters` when launched.
    fn find_link(value: &Value) -> Option<String> {
        value["link"]
            .as_str()
            .or_else(|| value["parameters"]["link"].as_str())
            .filter(|link| link.starts_with("aiostreams://"))
            .map(str::to_owned)
    }

    fn on_app_event(text: &str, links: &Mutex<Links>, page: &Started, raise: &impl Fn()) {
        let reply = serde_json::from_str::<Value>(text).unwrap_or_default();
        // Never the parameters themselves: a link may name the user's server.
        log::info!(
            "registerApp: event={} errorText={}",
            reply["event"],
            reply["errorText"]
        );
        match reply["event"].as_str() {
            Some("relaunch") => {
                raise();
                let link = find_link(&reply["parameters"]);
                links.lock().unwrap().send(link, page);
            }
            Some("close") => quit(),
            _ => {}
        }
    }

    struct Host {
        links: Arc<Mutex<Links>>,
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
            let url = message["url"].as_str().unwrap_or_default();
            let mut loopback = self.loopback.lock().unwrap();
            if loopback.is_none() {
                match Loopback::open() {
                    Ok(opened) => *loopback = Some(opened),
                    Err(error) => log::warn!("no loopback: {error}"),
                }
            }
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
                "links-ready" => {
                    let mut links = self.links.lock().unwrap();
                    links.asked = true;
                    links.send(None, &self.page);
                }
                "find-servers" => {
                    let page = self.page.clone();
                    // Not on `tasks`, whose turns the video window waits for.
                    std::thread::spawn(move || {
                        let servers = webos::discovery::find_servers();
                        post(&page, json!({ "type": "find-servers", "servers": servers }));
                    });
                }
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
        webos::name_app(&id);
        let started = Started::default();
        let launched_with = std::env::args()
            .nth(1)
            .and_then(|parameters| serde_json::from_str::<Value>(&parameters).ok());
        let links = Arc::new(Mutex::new(Links {
            pending: launched_with.as_ref().and_then(find_link),
            asked: false,
        }));
        // What a native app's role lets it take on the bus, the second while the hub still holds the first
        // for a process that died.
        let bus_names = vec![
            format!("com.webos.media.client.{id}"),
            format!("com.webos.media.client.{id}.{}", std::process::id()),
        ];
        let raiser = Arc::new(OnceLock::<Box<dyn Fn() + Send + Sync>>::new());
        let (on_event, raise) = (started.clone(), raiser.clone());
        let pending = Arc::clone(&links);
        let (answered, first_answer) = mpsc::channel();
        let tv = match Tv::open(&id) {
            Ok(tv) => tv,
            Err(e) => {
                log::error!("no window: {e}");
                return;
            }
        };
        let _ = raiser.set(Box::new(tv.raiser()));
        // After SDL, which registers too: the TV sends relaunches to the last one.
        let registered = luna::register_app(&bus_names, move |text| {
            let _ = answered.send(());
            let raise = || {
                if let Some(raise) = raise.get() {
                    raise();
                }
            };
            on_app_event(text, &pending, &on_event, &raise);
        });
        if let Err(error) = registered {
            log::warn!("registerApp: {error}");
        } else if first_answer.recv_timeout(REGISTERED_WITHIN).is_err() {
            log::warn!("registerApp: no answer yet");
        }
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
        let video = Arc::default();
        let host = Host {
            links: Arc::clone(&links),
            id: id.clone(),
            page: started.clone(),
            keyboard: tv.keyboard(),
            tasks: tv.tasks(),
            video: Arc::clone(&video),
            placing: Arc::default(),
            screen: size,
            scale,
            bus_names: bus_names.clone(),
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
            user_agent:
                "Mozilla/5.0 (Web0S; Linux) AppleWebKit/537.36 (KHTML, like Gecko) AIOStreams"
                    .into(),
            language,
            cache: data.join("cache"),
            picture_cache_bytes: 64 << 20,
            subtitle_cache_mb: 32,
            data,
            is_see_through: true,
            flags: String::new(),
        });
        let _ = started.set(page.clone());
        // The page may have asked before there was a handle to answer through.
        links.lock().unwrap().send(None, &started);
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

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn keeps_a_link_until_there_is_a_page() {
            let mut links = Links {
                pending: Some("aiostreams://a".into()),
                asked: true,
            };
            links.send(None, &Started::default());
            assert!(links.pending.is_some());
        }

        #[test]
        fn reads_the_link_parameter() {
            let link = Some("aiostreams://a".to_string());
            assert_eq!(find_link(&json!({ "link": "aiostreams://a" })), link);
            let launch = json!({ "parameters": { "link": "aiostreams://a" } });
            assert_eq!(find_link(&launch), link);
            assert_eq!(find_link(&json!({ "link": "https://a" })), None);
        }
    }
}
