//! The renderer's log: each line to the platform's sink and to a file the app keeps, where a fatal signal or a panic is
//! written too as the process goes down.
use crate::repeats::Repeats;
use log::{Level, LevelFilter, Log, Metadata, Record};
use serde_json::{Value, json};
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use std::sync::{Mutex, Once};
use std::time::UNIX_EPOCH;

pub const FILE: &str = "renderer.log";
const LAST_FILE: &str = "renderer.last.log";
const REPORT_LINES: usize = 80;

/// Where the platform shows a line, at its level.
pub type Sink = Box<dyn Fn(Level, &str) + Send + Sync>;

struct Logger {
    file: Option<Mutex<(File, Repeats)>>,
    sink: Sink,
}

impl Log for Logger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level() <= Level::Info
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let line = record.args().to_string();
        if let Some(file) = &self.file
            && let Ok(mut held) = file.lock()
        {
            let (file, repeats) = &mut *held;
            for written in repeats.take(&format!("{} {line}", record.level())) {
                let _ = writeln!(file, "{written}");
            }
        }
        (self.sink)(record.level(), &line);
    }

    fn flush(&self) {}
}

/// Calls after the first change nothing.
pub fn start(file: Option<&Path>, sink: Sink) {
    static STARTED: Once = Once::new();
    STARTED.call_once(|| {
        let file = file.and_then(|path| File::create(path).ok());
        #[cfg(any(target_os = "linux", target_vendor = "apple"))]
        if let Some(file) = &file {
            crate::crashes::log_to(std::os::fd::AsRawFd::as_raw_fd(file));
        }
        let file = file.map(|file| Mutex::new((file, Repeats::default())));
        if log::set_boxed_logger(Box::new(Logger { file, sink })).is_ok() {
            log::set_max_level(LevelFilter::Info);
        }
        std::panic::set_hook(Box::new(|info| log::error!("{info}")));
    });
}

/// The run before's log, moved aside so that this run's can start.
pub struct LastRun {
    /// In milliseconds since 1970.
    pub ended_at: f64,
    pub log: String,
}

impl LastRun {
    /// [`FILE`] in `folder`, which stays there as `renderer.last.log`.
    pub fn take(folder: &Path) -> Self {
        let last = folder.join(LAST_FILE);
        let _ = fs::rename(folder.join(FILE), &last);
        let ended_at = fs::metadata(&last)
            .and_then(|file| file.modified())
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map_or(0.0, |since| since.as_millis() as f64);
        Self {
            ended_at,
            log: fs::read_to_string(&last).unwrap_or_default(),
        }
    }

    /// A panic's location and the message on the line after it, or else a fatal signal's line. A panic aborts, so a
    /// signal's line follows it.
    pub fn cause(&self) -> Option<String> {
        let lines: Vec<&str> = self.log.lines().collect();
        if let Some(at) = lines
            .iter()
            .rposition(|line| line.starts_with("ERROR panicked at "))
        {
            let message = lines.get(at + 1).copied().unwrap_or_default();
            return Some(format!("{}\n{message}", &lines[at]["ERROR ".len()..]));
        }
        let signal = lines
            .iter()
            .rev()
            .find_map(|line| line.strip_prefix("ERROR crashed: "))?;
        Some(format!("crashed: {signal}"))
    }

    /// As the apps' `crash-report` message has it.
    pub fn report(&self) -> Value {
        let lines: Vec<&str> = self.log.lines().collect();
        json!({
            "at": self.ended_at,
            "cause": self.cause(),
            "log": lines[lines.len().saturating_sub(REPORT_LINES)..].join("\n"),
        })
    }
}
