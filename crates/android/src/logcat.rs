use log::{Level, LevelFilter, Log, Metadata, Record};
use std::ffi::{CString, c_char, c_int};

#[link(name = "log")]
unsafe extern "C" {
    fn __android_log_write(priority: c_int, tag: *const c_char, text: *const c_char) -> c_int;
}

struct Logcat;

impl Log for Logcat {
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
        let text = CString::new(record.args().to_string()).unwrap_or_default();
        unsafe { __android_log_write(priority, c"renderer".as_ptr(), text.as_ptr()) };
    }

    fn flush(&self) {}
}

pub fn start() {
    if log::set_logger(&Logcat).is_ok() {
        log::set_max_level(LevelFilter::Info);
    }
    std::panic::set_hook(Box::new(|info| log::error!("{info}")));
}
