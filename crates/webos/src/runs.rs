use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

const LOG_LINES: usize = 80;

/// The program's runs in a folder: the last one's log, and a report of it while one is due.
pub struct Runs(PathBuf);

impl Runs {
    pub fn start(folder: &Path) -> Self {
        let last = folder.join("renderer.last.log");
        let _ = fs::rename(folder.join("renderer.log"), &last);
        let running = folder.join("running");
        if running.exists() {
            let log = fs::read_to_string(&last).unwrap_or_default();
            let at = fs::metadata(&last)
                .and_then(|file| file.modified())
                .ok()
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .map_or(0.0, |since| since.as_millis() as f64);
            let lines: Vec<&str> = log.lines().collect();
            let report = json!({
                "at": at,
                "cause": cause(&lines),
                "log": lines[lines.len().saturating_sub(LOG_LINES)..].join("\n"),
            });
            let _ = fs::write(folder.join("crash.json"), report.to_string());
        }
        let _ = fs::write(&running, b"");
        Self(folder.into())
    }

    pub fn end(&self) {
        let _ = fs::remove_file(self.0.join("running"));
    }

    /// Of a run that ended without [`Runs::end`], until it is seen.
    pub fn report(&self) -> Value {
        let text = fs::read_to_string(self.0.join("crash.json")).unwrap_or_default();
        serde_json::from_str(&text).unwrap_or_else(|_| json!({}))
    }

    pub fn seen(&self, at: f64) {
        if self.report()["at"].as_f64() == Some(at) {
            let _ = fs::remove_file(self.0.join("crash.json"));
        }
    }
}

/// A fatal signal's line, or a panic's location and the message on the line after it.
fn cause(lines: &[&str]) -> Option<String> {
    if let Some(signal) = lines
        .iter()
        .rev()
        .find_map(|line| line.strip_prefix("ERROR crashed: "))
    {
        return Some(format!("crashed: {signal}"));
    }
    let at = lines
        .iter()
        .rposition(|line| line.starts_with("ERROR panicked at "))?;
    let message = lines.get(at + 1).copied().unwrap_or_default();
    Some(format!("{}\n{message}", &lines[at]["ERROR ".len()..]))
}
