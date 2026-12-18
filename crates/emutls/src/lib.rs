#![cfg(target_os = "linux")]
//! Thread-locals for code built to emulate them, which glibc doesn't provide for. A crate that links this one has to
//! name it, or nothing is linked.
use std::ffi::{c_int, c_void};
use std::mem::size_of;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicUsize, Ordering};

/// As the compiler lays out `__emutls_control`.
#[repr(C)]
pub struct Control {
    size: usize,
    align: usize,
    index: AtomicUsize,
    initial: *const u8,
}

/// A thread's copies, `len` pointers after the length.
#[repr(C)]
struct Copies {
    len: usize,
    copies: [*mut c_void; 0],
}

unsafe extern "C" {
    fn realloc(at: *mut c_void, size: usize) -> *mut c_void;
    fn free(at: *mut c_void);
    fn posix_memalign(at: *mut *mut c_void, align: usize, size: usize) -> c_int;
    fn pthread_once(once: *mut c_int, init: extern "C" fn()) -> c_int;
    fn pthread_key_create(key: *mut u32, destructor: extern "C" fn(*mut c_void)) -> c_int;
    fn pthread_getspecific(key: u32) -> *mut c_void;
    fn pthread_setspecific(key: u32, value: *const c_void) -> c_int;
}

static mut ONCE: c_int = 0;
static mut KEY: u32 = 0;
static NEXT: AtomicUsize = AtomicUsize::new(1);

extern "C" fn create_key() {
    unsafe { pthread_key_create(&raw mut KEY, free_copies) };
}

extern "C" fn free_copies(copies: *mut c_void) {
    let copies = copies.cast::<Copies>();
    unsafe {
        let all = (&raw mut (*copies).copies).cast::<*mut c_void>();
        for i in 0..(*copies).len {
            free(*all.add(i));
        }
        free(copies.cast());
    }
}

/// Std's own thread-locals come through here, so nothing in it may use one: no Rust locks, no allocator.
#[unsafe(no_mangle)]
#[allow(clippy::missing_safety_doc)]
pub unsafe extern "C" fn __emutls_get_address(control: *mut Control) -> *mut c_void {
    let control = unsafe { &*control };
    let mut index = control.index.load(Ordering::Acquire);
    if index == 0 {
        let fresh = NEXT.fetch_add(1, Ordering::Relaxed);
        index = match control
            .index
            .compare_exchange(0, fresh, Ordering::AcqRel, Ordering::Acquire)
        {
            Ok(_) => fresh,
            Err(taken) => taken,
        };
    }
    unsafe {
        pthread_once(&raw mut ONCE, create_key);
        let mut copies = pthread_getspecific(KEY).cast::<Copies>();
        let len = if copies.is_null() { 0 } else { (*copies).len };
        if len < index {
            let grown = (index + 16).max(len * 2);
            let bytes = size_of::<usize>() + grown * size_of::<*mut c_void>();
            copies = realloc(copies.cast(), bytes).cast();
            if copies.is_null() {
                return null_mut();
            }
            let all = (&raw mut (*copies).copies).cast::<*mut c_void>();
            for i in len..grown {
                *all.add(i) = null_mut();
            }
            (*copies).len = grown;
            pthread_setspecific(KEY, copies.cast());
        }
        let slot = (&raw mut (*copies).copies)
            .cast::<*mut c_void>()
            .add(index - 1);
        if (*slot).is_null() {
            let mut copy = null_mut();
            let align = control.align.max(size_of::<*mut c_void>());
            if posix_memalign(&mut copy, align, control.size) != 0 {
                return null_mut();
            }
            if control.initial.is_null() {
                copy.cast::<u8>().write_bytes(0, control.size);
            } else {
                copy.cast::<u8>()
                    .copy_from_nonoverlapping(control.initial, control.size);
            }
            *slot = copy;
        }
        *slot
    }
}
