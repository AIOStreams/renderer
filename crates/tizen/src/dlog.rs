use log::Level;
use std::ffi::{CString, c_char, c_int};

#[link(name = "dlog")]
unsafe extern "C" {
    fn dlog_print(priority: c_int, tag: *const c_char, format: *const c_char, ...) -> c_int;
}

pub fn write(level: Level, line: &str) {
    let priority = match level {
        Level::Error => 6,
        Level::Warn => 5,
        _ => 4,
    };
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
