use log::{Level, LevelFilter, Log, Metadata, Record};
use std::ffi::{CString, c_char, c_int};
use std::fs::File;
use std::io::Write;
use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use browser::Repeats;

#[link(name = "dlog")]
unsafe extern "C" {
    fn dlog_print(priority: c_int, tag: *const c_char, format: *const c_char, ...) -> c_int;
}

/// Also to a file, as a retail TV shows its log to nobody.
struct Dlog(Option<Mutex<(File, Repeats)>>);

impl Log for Dlog {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level() <= Level::Warn || metadata.target() == "page"
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let priority = match record.level() {
            Level::Error => 6,
            Level::Warn => 5,
            _ => 4,
        };
        let line = record.args().to_string();
        if let Some(file) = &self.0
            && let Ok(mut held) = file.lock()
        {
            let (file, repeats) = &mut *held;
            for written in repeats.take(&format!("{} {line}", record.level())) {
                let _ = writeln!(file, "{written}");
            }
        }
        let text = CString::new(line).unwrap_or_default();
        unsafe {
            dlog_print(
                priority,
                c"renderer".as_ptr(),
                c"%s".as_ptr(),
                text.as_ptr(),
            )
        };
    }

    fn flush(&self) {}
}

pub fn start_logging(file: Option<PathBuf>) {
    static LOGGER: OnceLock<Dlog> = OnceLock::new();
    let logger = LOGGER.get_or_init(|| {
        Dlog(
            file.and_then(|f| File::create(f).ok())
                .map(|f| Mutex::new((f, Repeats::default()))),
        )
    });
    if log::set_logger(logger).is_ok() {
        log::set_max_level(LevelFilter::Info);
    }
    if let Some(file) = &logger.0
        && let Ok(held) = file.lock()
    {
        browser::crashes::log_to(held.0.as_raw_fd());
    }
    std::panic::set_hook(Box::new(|info| log::error!("{info}")));
}
