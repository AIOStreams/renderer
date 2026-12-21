use super::Registers;
use std::ops::Range;

unsafe extern "C" {
    static __ehdr_start: u8;
    static _end: u8;
}

pub fn ours() -> Range<usize> {
    unsafe { (&__ehdr_start as *const u8 as usize)..(&_end as *const u8 as usize) }
}

pub fn thread_name(name: &mut [u8; 64]) -> usize {
    unsafe { libc::prctl(libc::PR_GET_NAME, name.as_mut_ptr()) };
    name.iter().position(|b| *b == 0).unwrap_or(name.len())
}

#[cfg(target_arch = "arm")]
pub fn registers(context: *mut libc::c_void) -> Option<Registers> {
    let mcontext = unsafe { &(*(context as *const libc::ucontext_t)).uc_mcontext };
    Some(Registers {
        pc: mcontext.arm_pc as usize,
        lr: Some(mcontext.arm_lr as usize),
        sp: mcontext.arm_sp as usize,
    })
}

#[cfg(not(target_arch = "arm"))]
pub fn registers(_: *mut libc::c_void) -> Option<Registers> {
    None
}

/// The end of the mapping that holds `sp`, past which reading would fault again.
pub fn stack_end(sp: usize) -> Option<usize> {
    let fd = unsafe { libc::open(c"/proc/self/maps".as_ptr(), libc::O_RDONLY) };
    if fd < 0 {
        return None;
    }
    let mut buffer = [0u8; 4096];
    let mut kept = 0;
    let mut found = None;
    loop {
        let read =
            unsafe { libc::read(fd, buffer[kept..].as_mut_ptr().cast(), buffer.len() - kept) };
        if read <= 0 {
            break;
        }
        let filled = kept + read as usize;
        let mut start = 0;
        while let Some(newline) = buffer[start..filled].iter().position(|b| *b == b'\n') {
            if let Some((from, to)) = range(&buffer[start..start + newline])
                && (from..to).contains(&sp)
            {
                found = Some(to);
            }
            start += newline + 1;
        }
        buffer.copy_within(start..filled, 0);
        kept = filled - start;
        if found.is_some() || kept == buffer.len() {
            break;
        }
    }
    unsafe { libc::close(fd) };
    found
}

fn range(line: &[u8]) -> Option<(usize, usize)> {
    let dash = line.iter().position(|b| *b == b'-')?;
    let space = line.iter().position(|b| *b == b' ')?;
    Some((hex(&line[..dash])?, hex(line.get(dash + 1..space)?)?))
}

fn hex(digits: &[u8]) -> Option<usize> {
    digits.iter().try_fold(0usize, |value, digit| {
        let digit = (*digit as char).to_digit(16)?;
        Some(value.checked_mul(16)? + digit as usize)
    })
}
