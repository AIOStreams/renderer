use std::ffi::{CStr, c_char, c_int, c_void};

pub type Ptr = *mut c_void;

const RTLD_NOW: c_int = 2;

#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> Ptr;
    fn dlsym(library: Ptr, name: *const c_char) -> Ptr;
    fn dlerror() -> *const c_char;
}

pub fn open(names: &[&CStr]) -> Result<Ptr, String> {
    for name in names {
        let library = unsafe { dlopen(name.as_ptr(), RTLD_NOW) };
        if !library.is_null() {
            return Ok(library);
        }
    }
    let error = unsafe { dlerror() };
    Err(match error.is_null() {
        true => format!("no {}", names[0].to_string_lossy()),
        false => unsafe { CStr::from_ptr(error) }
            .to_string_lossy()
            .into_owned(),
    })
}

/// # Safety
/// `T` is the function's type.
pub unsafe fn function<T: Copy>(library: Ptr, name: &CStr) -> Result<T, String> {
    let address = unsafe { dlsym(library, name.as_ptr()) };
    match address.is_null() {
        true => Err(format!("no {}", name.to_string_lossy())),
        false => Ok(unsafe { std::mem::transmute_copy(&address) }),
    }
}
