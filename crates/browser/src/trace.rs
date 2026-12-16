use std::ffi::CStr;

#[cfg(target_os = "android")]
#[link(name = "android")]
unsafe extern "C" {
    fn ATrace_beginSection(name: *const std::ffi::c_char);
    fn ATrace_endSection();
}

/// Runs `f` as a section of a system trace.
pub fn section<T>(name: &CStr, f: impl FnOnce() -> T) -> T {
    #[cfg(target_os = "android")]
    unsafe {
        ATrace_beginSection(name.as_ptr())
    };
    #[cfg(not(target_os = "android"))]
    let _ = name;
    let out = f();
    #[cfg(target_os = "android")]
    unsafe {
        ATrace_endSection()
    };
    out
}
