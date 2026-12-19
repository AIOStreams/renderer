//! Fatal signals written to the log as the process goes down. Addresses in this library come as offsets from its start.

use std::sync::atomic::{AtomicI32, Ordering};

static FD: AtomicI32 = AtomicI32::new(-1);
const SIGNALS: [(i32, &str); 5] = [
    (libc::SIGSEGV, "SIGSEGV"),
    (libc::SIGBUS, "SIGBUS"),
    (libc::SIGILL, "SIGILL"),
    (libc::SIGFPE, "SIGFPE"),
    (libc::SIGABRT, "SIGABRT"),
];
/// Of the stack above the crash, searched for return addresses into this library.
const STACK_BYTES: usize = 4096;

unsafe extern "C" {
    static __ehdr_start: u8;
    static _end: u8;
}

/// Writes them to `fd`, which has to stay open.
pub fn log_to(fd: i32) {
    FD.store(fd, Ordering::Relaxed);
    for (signal, _) in SIGNALS {
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = handle as *const () as usize;
            // Handled once: the fault happening again then ends the process.
            action.sa_flags = libc::SA_SIGINFO | libc::SA_RESETHAND;
            libc::sigaction(signal, &action, std::ptr::null_mut());
        }
    }
}

extern "C" fn handle(signal: i32, info: *mut libc::siginfo_t, context: *mut libc::c_void) {
    let fd = FD.load(Ordering::Relaxed);
    let ours = unsafe { (&__ehdr_start as *const u8 as usize)..(&_end as *const u8 as usize) };
    let mut line = Line::default();
    let name = SIGNALS
        .iter()
        .find(|(s, _)| *s == signal)
        .map_or("signal", |(_, n)| n);
    line.text("ERROR crashed: ").text(name).text(" at ");
    line.hex(unsafe { (*info).si_addr() } as usize);
    let mut thread = [0u8; 16];
    unsafe { libc::prctl(libc::PR_GET_NAME, thread.as_mut_ptr()) };
    let length = thread.iter().position(|b| *b == 0).unwrap_or(thread.len());
    line.text(" in thread ").bytes(&thread[..length]);
    let registers = registers(context);
    if let Some((pc, lr, _)) = registers {
        line.text(", pc ")
            .code(pc, &ours)
            .text(", lr ")
            .code(lr, &ours);
    }
    line.write(fd);
    let Some((_, _, sp)) = registers else {
        return;
    };
    let top = stack_end(sp).unwrap_or(sp).min(sp + STACK_BYTES);
    line.text("ERROR stack:");
    let mut at = sp & !(size_of::<usize>() - 1);
    while at + size_of::<usize>() <= top {
        let word = unsafe { *(at as *const usize) };
        if ours.contains(&word) {
            line.text(" ").hex(word - ours.start);
        }
        at += size_of::<usize>();
    }
    line.write(fd);
}

#[cfg(target_arch = "arm")]
fn registers(context: *mut libc::c_void) -> Option<(usize, usize, usize)> {
    let mcontext = unsafe { &(*(context as *const libc::ucontext_t)).uc_mcontext };
    Some((
        mcontext.arm_pc as usize,
        mcontext.arm_lr as usize,
        mcontext.arm_sp as usize,
    ))
}

#[cfg(not(target_arch = "arm"))]
fn registers(_: *mut libc::c_void) -> Option<(usize, usize, usize)> {
    None
}

/// The end of the mapping that holds `sp`, past which reading would fault again.
fn stack_end(sp: usize) -> Option<usize> {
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

/// A line built without allocating, as the heap may be what broke.
struct Line {
    buffer: [u8; 1024],
    length: usize,
}

impl Default for Line {
    fn default() -> Self {
        Self {
            buffer: [0; 1024],
            length: 0,
        }
    }
}

impl Line {
    fn bytes(&mut self, bytes: &[u8]) -> &mut Self {
        let room = (self.buffer.len() - 1 - self.length).min(bytes.len());
        self.buffer[self.length..self.length + room].copy_from_slice(&bytes[..room]);
        self.length += room;
        self
    }

    fn text(&mut self, text: &str) -> &mut Self {
        self.bytes(text.as_bytes())
    }

    fn hex(&mut self, value: usize) -> &mut Self {
        let mut digits = [0u8; 2 + 2 * size_of::<usize>()];
        let mut at = digits.len();
        let mut rest = value;
        loop {
            at -= 1;
            digits[at] = b"0123456789abcdef"[rest % 16];
            rest /= 16;
            if rest == 0 {
                break;
            }
        }
        at -= 2;
        digits[at..at + 2].copy_from_slice(b"0x");
        self.bytes(&digits[at..])
    }

    fn code(&mut self, address: usize, ours: &std::ops::Range<usize>) -> &mut Self {
        if ours.contains(&address) {
            self.text("renderer+").hex(address - ours.start)
        } else {
            self.hex(address)
        }
    }

    fn write(&mut self, fd: i32) {
        self.buffer[self.length] = b'\n';
        unsafe { libc::write(fd, self.buffer.as_ptr().cast(), self.length + 1) };
        self.length = 0;
    }
}
