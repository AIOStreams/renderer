use std::ffi::CStr;

#[cfg(target_os = "android")]
#[link(name = "android")]
unsafe extern "C" {
    fn ATrace_beginSection(name: *const std::ffi::c_char);
    fn ATrace_endSection();
    #[cfg(feature = "inspect")]
    fn ATrace_isEnabled() -> bool;
}

/// Lasts as long as a section named at run time, while a trace is being taken.
#[cfg(feature = "inspect")]
pub struct Section(bool);

#[cfg(feature = "inspect")]
impl Section {
    pub fn begin(name: &str) -> Self {
        #[cfg(target_os = "android")]
        unsafe {
            if ATrace_isEnabled() {
                let name = std::ffi::CString::new(name).unwrap_or_default();
                ATrace_beginSection(name.as_ptr());
                return Self(true);
            }
        }
        let _ = name;
        Self(false)
    }
}

#[cfg(feature = "inspect")]
impl Drop for Section {
    fn drop(&mut self) {
        if self.0 {
            #[cfg(target_os = "android")]
            unsafe {
                ATrace_endSection()
            };
        }
    }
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
