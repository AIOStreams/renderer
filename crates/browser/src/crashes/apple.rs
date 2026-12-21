use super::Registers;
use std::ops::Range;

unsafe extern "C" {
    // The linker's names for the bounds of the image's code.
    #[link_name = "\x01segment$start$__TEXT"]
    static TEXT_START: u8;
    #[link_name = "\x01segment$end$__TEXT"]
    static TEXT_END: u8;
}

pub fn ours() -> Range<usize> {
    (&raw const TEXT_START as usize)..(&raw const TEXT_END as usize)
}

pub fn thread_name(name: &mut [u8; 64]) -> usize {
    unsafe { libc::pthread_getname_np(libc::pthread_self(), name.as_mut_ptr().cast(), name.len()) };
    name.iter().position(|b| *b == 0).unwrap_or(name.len())
}

#[cfg(target_arch = "aarch64")]
pub fn registers(context: *mut libc::c_void) -> Option<Registers> {
    let state = unsafe { &(*(*(context as *const libc::ucontext_t)).uc_mcontext).__ss };
    Some(Registers {
        pc: state.__pc as usize,
        lr: Some(state.__lr as usize),
        sp: state.__sp as usize,
    })
}

#[cfg(target_arch = "x86_64")]
pub fn registers(context: *mut libc::c_void) -> Option<Registers> {
    let state = unsafe { &(*(*(context as *const libc::ucontext_t)).uc_mcontext).__ss };
    Some(Registers {
        pc: state.__rip as usize,
        lr: None,
        sp: state.__rsp as usize,
    })
}

pub fn stack_end(_: usize) -> Option<usize> {
    Some(unsafe { libc::pthread_get_stackaddr_np(libc::pthread_self()) } as usize)
}
