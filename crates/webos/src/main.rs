//! The page in the files beside this program, over the whole screen of an LG TV: `web/index.html` and what it loads,
//! `start.js` to run before it if there is one, and in `page.json` the address the page believes it has and the
//! name of the port the app's messages arrive through.
#[cfg(target_os = "linux")]
fn main() {
    run::main();
}

#[cfg(not(target_os = "linux"))]
fn main() {}

#[cfg(target_os = "linux")]
mod run {
    extern crate emutls;

    use browser::{App, Field, Folder, Setup};
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use webos::{Keyboard, Tv, log_to, quit};

    struct Host(Keyboard);

    impl App for Host {
        fn on_message(&self, text: &str) {
            if text.contains(r#""type":"exit""#) {
                quit();
            }
        }

        fn on_link(&self, url: &str) {
            log::info!("link to {url}");
        }

        fn on_field(&self, field: Option<Field<'_>>, shows_keyboard: bool) {
            self.0.on_field(field, shows_keyboard);
        }

        fn on_failed(&self, reason: &str) {
            log::error!("{reason}");
        }
    }

    /// A string's value in a flat JSON object.
    fn field(json: &str, name: &str) -> Option<String> {
        let after = json.split(&format!("\"{name}\"")).nth(1)?;
        let value = after.split_once(':')?.1.trim_start().strip_prefix('"')?;
        Some(value.split('"').next()?.to_string())
    }

    /// Where the app may write, which the TV gives no fixed place for.
    fn data_folder(id: &str) -> PathBuf {
        let home = std::env::var_os("HOME").map(|home| Path::new(&home).join(format!(".{id}")));
        for folder in home.into_iter().chain([std::env::temp_dir().join(id)]) {
            if fs::create_dir_all(&folder).is_ok()
                && fs::write(folder.join(".writable"), b"").is_ok()
            {
                return folder;
            }
        }
        std::env::temp_dir()
    }

    pub fn main() {
        let here = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf))
            .unwrap_or_default();
        let read = |name: &str| fs::read_to_string(here.join(name)).unwrap_or_default();
        let page = read("page.json");
        let id = field(&read("appinfo.json"), "id").unwrap_or_default();
        let data = data_folder(&id);
        log_to(&data.join("renderer.log"));
        let tv = match Tv::open(&id) {
            Ok(tv) => tv,
            Err(e) => {
                log::error!("no window: {e}");
                return;
            }
        };
        let size = tv.size();
        let language = std::env::var("LANG").unwrap_or_default();
        let language = language.split('.').next().unwrap_or("en").replace('_', "-");
        let handle = browser::start(Setup {
            files: Arc::new(Folder(here.join("web"))),
            app: Box::new(Host(tv.keyboard())),
            screen: tv.screen(),
            size,
            scale: size.1 as f32 / 720.0,
            pointer: tv.pointer(),
            address: field(&page, "address").unwrap_or_default(),
            start_script: read("start.js"),
            port: field(&page, "port").unwrap_or_default(),
            user_agent:
                "Mozilla/5.0 (Web0S; Linux) AppleWebKit/537.36 (KHTML, like Gecko) AIOStreams"
                    .into(),
            language,
            cache: data.join("cache"),
            picture_cache_bytes: 64 << 20,
            data,
            is_see_through: true,
            flags: String::new(),
        });
        tv.run(&handle);
        handle.stop();
    }
}
