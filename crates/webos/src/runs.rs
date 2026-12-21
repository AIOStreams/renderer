use browser::logs::LastRun;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};

/// The program's runs in a folder, and a report of the last one while one is due.
pub struct Runs(PathBuf);

impl Runs {
    pub fn start(folder: &Path) -> Self {
        let last = LastRun::take(folder);
        let running = folder.join("running");
        if running.exists() {
            let _ = fs::write(folder.join("crash.json"), last.report().to_string());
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
