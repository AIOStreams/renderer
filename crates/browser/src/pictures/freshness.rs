use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

const UNSTATED_LIFETIME: u64 = 24 * 60 * 60;

#[derive(Default)]
pub struct Freshness {
    /// Seconds since the epoch.
    until: u64,
    etag: Option<String>,
    modified: Option<String>,
}

impl Freshness {
    /// A 304 may leave its validators out, so `before`'s stay.
    pub fn of(headers: &str, before: Option<Freshness>) -> Self {
        let before = before.unwrap_or_default();
        Self {
            until: now() + lifetime(headers),
            etag: header(headers, "etag").map(Into::into).or(before.etag),
            modified: header(headers, "last-modified")
                .map(Into::into)
                .or(before.modified),
        }
    }

    pub fn read(path: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        let mut lines = text.lines();
        let until = lines.next().and_then(|l| l.parse().ok()).unwrap_or(0);
        let mut next = || lines.next().filter(|l| !l.is_empty()).map(Into::into);
        Self {
            until,
            etag: next(),
            modified: next(),
        }
    }

    pub fn write(&self, path: &Path) {
        let [etag, modified] = [&self.etag, &self.modified].map(|v| v.as_deref().unwrap_or(""));
        let _ = std::fs::write(path, format!("{}\n{etag}\n{modified}\n", self.until));
    }

    pub fn is_fresh(&self) -> bool {
        now() < self.until
    }

    pub fn conditions(&self) -> String {
        let mut headers = String::new();
        if let Some(etag) = &self.etag {
            headers.push_str(&format!("if-none-match: {etag}\n"));
        }
        if let Some(modified) = &self.modified {
            headers.push_str(&format!("if-modified-since: {modified}\n"));
        }
        headers
    }
}

fn lifetime(headers: &str) -> u64 {
    let control = header(headers, "cache-control")
        .unwrap_or_default()
        .to_ascii_lowercase();
    let directives: Vec<&str> = control.split(',').map(str::trim).collect();
    if directives
        .iter()
        .any(|d| *d == "no-store" || d.starts_with("no-cache"))
    {
        return 0;
    }
    let max_age = directives
        .iter()
        .find_map(|d| d.strip_prefix("max-age=")?.parse::<u64>().ok());
    let Some(max_age) = max_age else {
        return UNSTATED_LIFETIME;
    };
    let age = header(headers, "age").and_then(|a| a.trim().parse().ok());
    max_age.saturating_sub(age.unwrap_or(0))
}

fn header<'a>(headers: &'a str, name: &str) -> Option<&'a str> {
    headers.lines().find_map(|line| {
        let (key, value) = line.split_once(": ")?;
        key.eq_ignore_ascii_case(name).then_some(value)
    })
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}
