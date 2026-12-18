use std::ffi::CStr;
#[cfg(feature = "inspect")]
use std::time::Instant;

#[cfg(target_os = "android")]
#[link(name = "android")]
unsafe extern "C" {
    fn ATrace_beginSection(name: *const std::ffi::c_char);
    fn ATrace_endSection();
    #[cfg(feature = "inspect")]
    fn ATrace_isEnabled() -> bool;
}

/// A section named at run time, in traces of a device that has `/data/local/tmp/renderer-calls` and in
/// recordings that name calls.
#[cfg(feature = "inspect")]
pub struct Section {
    is_traced: bool,
    recorded: Option<(&'static str, Instant)>,
}

#[cfg(all(feature = "inspect", target_os = "android"))]
fn is_naming_calls() -> bool {
    static NAMING: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *NAMING.get_or_init(|| std::path::Path::new("/data/local/tmp/renderer-calls").exists())
}

#[cfg(feature = "inspect")]
impl Section {
    pub fn begin(name: &'static str) -> Self {
        #[cfg(target_os = "android")]
        let is_traced = unsafe { is_naming_calls() && ATrace_isEnabled() };
        #[cfg(target_os = "android")]
        if is_traced {
            let name = std::ffi::CString::new(name).unwrap_or_default();
            unsafe { ATrace_beginSection(name.as_ptr()) };
        }
        #[cfg(not(target_os = "android"))]
        let is_traced = false;
        let recorded = recording::names_calls().then(|| (name, Instant::now()));
        Self {
            is_traced,
            recorded,
        }
    }
}

#[cfg(feature = "inspect")]
impl Drop for Section {
    fn drop(&mut self) {
        if self.is_traced {
            #[cfg(target_os = "android")]
            unsafe {
                ATrace_endSection()
            };
        }
        if let Some((name, began)) = self.recorded {
            recording::add(name, began);
        }
    }
}

/// Runs `f` as a section of a system trace.
pub fn section<T>(name: &'static CStr, f: impl FnOnce() -> T) -> T {
    #[cfg(feature = "inspect")]
    let began = recording::is_on().then(Instant::now);
    #[cfg(target_os = "android")]
    unsafe {
        ATrace_beginSection(name.as_ptr())
    };
    #[cfg(not(any(target_os = "android", feature = "inspect")))]
    let _ = name;
    let out = f();
    #[cfg(target_os = "android")]
    unsafe {
        ATrace_endSection()
    };
    #[cfg(feature = "inspect")]
    if let Some(began) = began {
        recording::add(name.to_str().unwrap_or("?"), began);
    }
    out
}

#[cfg(feature = "inspect")]
pub mod recording {
    use std::fmt::Write;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::time::Instant;

    const MOST: usize = 500_000;

    static IS_ON: AtomicBool = AtomicBool::new(false);
    static NAMES_CALLS: AtomicBool = AtomicBool::new(false);
    static RECORDED: Mutex<Recorded> = Mutex::new(Recorded::new());
    static NEXT_THREAD: AtomicU32 = AtomicU32::new(1);

    thread_local! {
        static THREAD: u32 = NEXT_THREAD.fetch_add(1, Ordering::Relaxed);
    }

    struct Recorded {
        began: Option<Instant>,
        events: Vec<Event>,
        counts: Vec<Count>,
        threads: Vec<(u32, String)>,
    }

    struct Count {
        name: &'static str,
        at: Instant,
        values: Vec<(&'static str, f64)>,
    }

    impl Recorded {
        const fn new() -> Self {
            Self {
                began: None,
                events: Vec::new(),
                counts: Vec::new(),
                threads: Vec::new(),
            }
        }
    }

    struct Event {
        name: &'static str,
        thread: u32,
        start: Instant,
        end: Instant,
    }

    pub fn is_on() -> bool {
        IS_ON.load(Ordering::Relaxed)
    }

    pub fn names_calls() -> bool {
        is_on() && NAMES_CALLS.load(Ordering::Relaxed)
    }

    pub fn add(name: &'static str, start: Instant) {
        let end = Instant::now();
        let thread = THREAD.with(|t| *t);
        let mut recorded = RECORDED.lock().unwrap();
        if recorded.events.len() >= MOST {
            return;
        }
        if !recorded.threads.iter().any(|(id, _)| *id == thread) {
            let name = std::thread::current().name().unwrap_or("?").to_string();
            recorded.threads.push((thread, name));
        }
        recorded.events.push(Event {
            name,
            thread,
            start,
            end,
        });
    }

    pub fn count(name: &'static str, values: &[(&'static str, f64)]) {
        let mut recorded = RECORDED.lock().unwrap();
        if recorded.counts.len() < MOST {
            recorded.counts.push(Count {
                name,
                at: Instant::now(),
                values: values.to_vec(),
            });
        }
    }

    pub fn start(names_calls: bool) {
        *RECORDED.lock().unwrap() = Recorded {
            began: Some(Instant::now()),
            ..Recorded::new()
        };
        NAMES_CALLS.store(names_calls, Ordering::Relaxed);
        IS_ON.store(true, Ordering::Relaxed);
    }

    pub fn stop() -> String {
        IS_ON.store(false, Ordering::Relaxed);
        let recorded = std::mem::replace(&mut *RECORDED.lock().unwrap(), Recorded::new());
        let Some(began) = recorded.began else {
            return "{}".into();
        };
        let us = |at: Instant| at.saturating_duration_since(began).as_secs_f64() * 1e6;
        let mut json = String::from("{\"traceEvents\":[");
        for (id, name) in &recorded.threads {
            let _ = write!(
                json,
                "{{\"ph\":\"M\",\"name\":\"thread_name\",\"pid\":1,\"tid\":{id},\"args\":{{\"name\":{name:?}}}}},"
            );
        }
        for event in &recorded.events {
            let (start, end) = (us(event.start), us(event.end));
            let _ = write!(
                json,
                "{{\"ph\":\"X\",\"name\":{:?},\"pid\":1,\"tid\":{},\"ts\":{start:.1},\"dur\":{:.1}}},",
                event.name,
                event.thread,
                end - start
            );
        }
        for count in &recorded.counts {
            let values: Vec<String> = count
                .values
                .iter()
                .map(|(name, value)| format!("{name:?}:{value}"))
                .collect();
            let _ = write!(
                json,
                "{{\"ph\":\"C\",\"name\":{:?},\"pid\":1,\"ts\":{:.1},\"args\":{{{}}}}},",
                count.name,
                us(count.at),
                values.join(",")
            );
        }
        if json.ends_with(',') {
            json.pop();
        }
        json + "]}"
    }
}
