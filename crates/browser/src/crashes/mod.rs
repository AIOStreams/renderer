//! Fatal signals written to the log as the process goes down. Addresses in this library come as offsets from its start.
#[cfg(target_vendor = "apple")]
mod apple;
#[cfg(target_os = "linux")]
mod linux;

#[cfg(target_vendor = "apple")]
use apple as system;
#[cfg(target_os = "linux")]
use linux as system;

use std::ops::Range;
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

struct Registers {
    pc: usize,
    lr: Option<usize>,
    sp: usize,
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
    let ours = system::ours();
    let mut line = Line::default();
    let name = SIGNALS
        .iter()
        .find(|(s, _)| *s == signal)
        .map_or("signal", |(_, n)| n);
    line.text("ERROR crashed: ").text(name).text(" at ");
    line.hex(unsafe { (*info).si_addr() } as usize);
    let mut thread = [0u8; 64];
    let length = system::thread_name(&mut thread);
    line.text(" in thread ").bytes(&thread[..length]);
    let registers = system::registers(context);
    if let Some(registers) = &registers {
        line.text(", pc ").code(registers.pc, &ours);
        if let Some(lr) = registers.lr {
            line.text(", lr ").code(lr, &ours);
        }
    }
    line.write(fd);
    let Some(Registers { sp, .. }) = registers else {
        return;
    };
    let top = system::stack_end(sp).unwrap_or(sp).min(sp + STACK_BYTES);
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

    fn code(&mut self, address: usize, ours: &Range<usize>) -> &mut Self {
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
