use log::Level;
use std::ffi::{CString, c_char, c_int};

#[link(name = "log")]
unsafe extern "C" {
    fn __android_log_write(priority: c_int, tag: *const c_char, text: *const c_char) -> c_int;
}

pub fn write(level: Level, line: &str) {
    let priority = match level {
        Level::Error => 6,
        Level::Warn => 5,
        _ => 4,
    };
    let text = CString::new(line).unwrap_or_default();
    unsafe { __android_log_write(priority, c"renderer".as_ptr(), text.as_ptr()) };
}
