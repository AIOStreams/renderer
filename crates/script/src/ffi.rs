use std::ffi::{c_char, c_double, c_int, c_void};
use std::marker::PhantomData;

#[repr(C)]
pub struct Script {
    _opaque: [u8; 0],
    _not_shared: PhantomData<*mut c_void>,
}

#[repr(C)]
pub struct Call {
    _opaque: [u8; 0],
    _not_shared: PhantomData<*mut c_void>,
}

#[repr(C)]
pub struct Arg {
    kind: c_int,
    number: c_double,
    data: *const c_char,
    size: usize,
}

impl From<&super::Arg<'_>> for Arg {
    fn from(arg: &super::Arg<'_>) -> Self {
        let (kind, number, bytes): (_, _, &[u8]) = match arg {
            super::Arg::Number(n) => (0, *n, &[]),
            super::Arg::Text(t) => (1, 0.0, t.as_bytes()),
            super::Arg::Bytes(b) => (2, 0.0, b),
        };
        Self {
            kind,
            number,
            data: bytes.as_ptr().cast(),
            size: bytes.len(),
        }
    }
}

unsafe extern "C" {
    pub fn script_new(flags: *const c_char, log: extern "C" fn(*const c_char)) -> *mut Script;
    pub fn script_free(script: *mut Script);
    pub fn script_version() -> *const c_char;
    pub fn script_define(script: *mut Script, name: *const c_char, op: c_int);
    pub fn script_handle(handler: extern "C" fn(*mut Call, c_int));
    pub fn script_numbers(script: *mut Script) -> *mut c_double;
    pub fn script_run(
        script: *mut Script,
        name: *const c_char,
        code: *const c_char,
        size: usize,
        cache: *const c_char,
    ) -> bool;
    pub fn script_keep(script: *mut Script);
    pub fn script_call(
        script: *mut Script,
        function: *const c_char,
        args: *const Arg,
        count: c_int,
    ) -> c_double;
    pub fn script_idle(script: *mut Script);
    pub fn script_heap(script: *mut Script, out: *mut [c_double; 3]);
    #[cfg(target_vendor = "apple")]
    pub fn script_collect_garbage(script: *mut Script);

    pub fn call_number(call: *mut Call, at: c_int) -> c_double;
    pub fn call_has(call: *mut Call, at: c_int) -> bool;
    pub fn call_text(call: *mut Call, at: c_int, size: *mut usize) -> *const c_char;
    pub fn call_bytes(call: *mut Call, at: c_int, size: *mut usize) -> *const c_char;
    pub fn call_give_number(call: *mut Call, value: c_double);
    pub fn call_give_bool(call: *mut Call, value: bool);
    pub fn call_give_text(call: *mut Call, text: *const c_char, size: usize);
    pub fn call_give_numbers(call: *mut Call, values: *const c_double, count: usize);
    pub fn call_give_bytes(call: *mut Call, bytes: *const c_char, size: usize);
}
