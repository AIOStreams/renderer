use log::{Level, LevelFilter, Log, Metadata, Record};
use std::ffi::{CString, c_char, c_int};

#[link(name = "dlog")]
unsafe extern "C" {
    fn dlog_print(priority: c_int, tag: *const c_char, format: *const c_char, ...) -> c_int;
}

struct Dlog;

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
        let text = CString::new(record.args().to_string()).unwrap_or_default();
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

pub fn start_logging() {
    if log::set_logger(&Dlog).is_ok() {
        log::set_max_level(LevelFilter::Info);
    }
    std::panic::set_hook(Box::new(|info| log::error!("{info}")));
}
