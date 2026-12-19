use log::{Level, LevelFilter, Log, Metadata, Record};
use std::fs::File;
use std::io::Write;
use std::os::fd::AsRawFd;
use std::path::Path;
use std::sync::Mutex;

use browser::Repeats;

/// The TV sends a native app's own output nowhere.
struct FileLog(Mutex<(File, Repeats)>);

impl Log for FileLog {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level() <= Level::Warn || metadata.target() == "page"
    }

    fn log(&self, record: &Record) {
        if self.enabled(record.metadata()) {
            let (file, repeats) = &mut *self.0.lock().unwrap();
            for line in repeats.take(&format!("{} {}", record.level(), record.args())) {
                let _ = writeln!(file, "{line}");
            }
        }
    }

    fn flush(&self) {
        let _ = self.0.lock().unwrap().0.flush();
    }
}

pub fn log_to(path: &Path) {
    let Ok(file) = File::create(path) else {
        return;
    };
    browser::crashes::log_to(file.as_raw_fd());
    if log::set_boxed_logger(Box::new(FileLog(Mutex::new((file, Repeats::default()))))).is_ok() {
        log::set_max_level(LevelFilter::Info);
    }
    std::panic::set_hook(Box::new(|info| log::error!("{info}")));
}
