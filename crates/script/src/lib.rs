//! The JavaScript engine behind `include/script.h`.
mod ffi;

use std::ffi::{CStr, CString, c_char, c_int};
use std::path::Path;

pub enum Arg<'a> {
    Number(f64),
    Text(&'a str),
    Bytes(&'a [u8]),
}

/// A running engine, for the thread that made it.
#[derive(Clone, Copy)]
pub struct Script(*mut ffi::Script);

extern "C" fn log(text: *const c_char) {
    log::warn!(target: "page", "{}", unsafe { CStr::from_ptr(text) }.to_string_lossy());
}

pub fn version() -> String {
    unsafe { CStr::from_ptr(ffi::script_version()) }
        .to_string_lossy()
        .into_owned()
}

impl Script {
    pub fn new(flags: &str) -> Option<Self> {
        let flags = CString::new(flags).ok()?;
        let script = unsafe { ffi::script_new(flags.as_ptr(), log) };
        (!script.is_null()).then_some(Self(script))
    }

    /// Nothing may use it or its copies after this.
    pub fn free(self) {
        unsafe { ffi::script_free(self.0) };
    }

    /// Scripts call `host.<name>`, which reaches `handler` with the name's place in the list.
    pub fn define<'a>(
        self,
        names: impl Iterator<Item = &'a str>,
        handler: extern "C" fn(*mut ffi::Call, c_int),
    ) {
        unsafe { ffi::script_handle(handler) };
        for (op, name) in names.enumerate() {
            let name = CString::new(name).unwrap();
            unsafe { ffi::script_define(self.0, name.as_ptr(), op as c_int) };
        }
    }

    /// The numbers scripts see as `host.numbers`.
    pub fn numbers(self) -> [f64; 16] {
        unsafe { *ffi::script_numbers(self.0).cast() }
    }

    pub fn set_numbers(self, values: &[f64]) {
        let values = &values[..values.len().min(16)];
        unsafe { std::slice::from_raw_parts_mut(ffi::script_numbers(self.0), values.len()) }
            .copy_from_slice(values);
    }

    pub fn run(self, name: &str, code: &[u8], cache: &Path) -> bool {
        let name = CString::new(name).unwrap_or_default();
        let cache = CString::new(cache.to_string_lossy().as_bytes()).unwrap_or_default();
        unsafe {
            ffi::script_run(
                self.0,
                name.as_ptr(),
                code.as_ptr().cast(),
                code.len(),
                cache.as_ptr(),
            )
        }
    }

    /// Saves what has been compiled so far, for the next start.
    pub fn keep(self) {
        unsafe { ffi::script_keep(self.0) };
    }

    /// Calls a global function, for the number it returns.
    pub fn call(self, function: &CStr, args: &[Arg]) -> Option<f64> {
        let args: Vec<ffi::Arg> = args.iter().map(ffi::Arg::from).collect();
        let answer = unsafe {
            ffi::script_call(
                self.0,
                function.as_ptr(),
                args.as_ptr(),
                args.len() as c_int,
            )
        };
        (!answer.is_nan()).then_some(answer)
    }

    pub fn idle(self) {
        unsafe { ffi::script_idle(self.0) };
    }

    /// In MB: used, held and outside the heap.
    pub fn heap(self) -> [f64; 3] {
        let mut out = [0.0; 3];
        unsafe { ffi::script_heap(self.0, &mut out) };
        out
    }

    pub fn collect_garbage(self) {
        // V8's library has it from its next build.
        #[cfg(target_vendor = "apple")]
        unsafe {
            ffi::script_collect_garbage(self.0)
        };
    }
}

/// How many of a call's first arguments v8/script.cc has room for the text of.
const TEXTS: c_int = 6;

/// One call from a script.
pub struct Call(*mut ffi::Call);

pub use ffi::Call as RawCall;

impl Call {
    /// # Safety
    /// `call` is the one a handler was given, which hasn't returned.
    pub unsafe fn new(call: *mut RawCall) -> Self {
        Self(call)
    }

    pub fn number(&self, at: c_int) -> f64 {
        unsafe { ffi::call_number(self.0, at) }
    }

    /// A node's number, or 0.
    pub fn node(&self, at: c_int) -> u32 {
        self.number(at) as u32
    }

    pub fn flag(&self, at: c_int) -> bool {
        self.number(at) == 1.0
    }

    pub fn text(&self, at: c_int) -> &str {
        assert!(at < TEXTS, "argument {at} can't be text");
        let mut size = 0;
        unsafe {
            let data = ffi::call_text(self.0, at, &mut size);
            std::str::from_utf8_unchecked(slice(data, size))
        }
    }

    /// Nothing for `undefined` and `null`.
    pub fn text_if_any(&self, at: c_int) -> Option<&str> {
        unsafe { ffi::call_has(self.0, at) }.then(|| self.text(at))
    }

    pub fn bytes(&self, at: c_int) -> &[u8] {
        let mut size = 0;
        unsafe {
            let data = ffi::call_bytes(self.0, at, &mut size);
            slice(data, size)
        }
    }

    pub fn give(&self, value: f64) {
        unsafe { ffi::call_give_number(self.0, value) };
    }

    pub fn give_bool(&self, value: bool) {
        unsafe { ffi::call_give_bool(self.0, value) };
    }

    pub fn give_text(&self, value: &str) {
        unsafe { ffi::call_give_text(self.0, value.as_ptr().cast(), value.len()) };
    }

    pub fn give_numbers(&self, values: &[f64]) {
        unsafe { ffi::call_give_numbers(self.0, values.as_ptr(), values.len()) };
    }

    pub fn give_bytes(&self, value: &[u8]) {
        unsafe { ffi::call_give_bytes(self.0, value.as_ptr().cast(), value.len()) };
    }
}

unsafe fn slice<'a>(data: *const c_char, size: usize) -> &'a [u8] {
    if size == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(data.cast(), size) }
    }
}
