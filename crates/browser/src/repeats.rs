use std::collections::HashMap;
use std::time::{Duration, Instant};

const KEEP: usize = 3;
const KINDS: usize = 64;
const WINDOW: Duration = Duration::from_secs(60);

struct Kind {
    since: Instant,
    last: String,
    seen: usize,
}

/// Lets a few log lines of each kind through each minute and counts the rest. Lines differing only in numbers are of
/// a kind.
#[derive(Default)]
pub struct Repeats(HashMap<String, Kind>);

impl Repeats {
    /// What to write for `line`, which may be nothing, or the count of the lines held back before it.
    pub fn take(&mut self, line: &str) -> Vec<String> {
        let now = Instant::now();
        let mut shape = String::with_capacity(line.len());
        for c in line.chars() {
            if !c.is_ascii_digit() {
                shape.push(c);
            } else if !shape.ends_with('#') {
                shape.push('#');
            }
        }
        let mut out = Vec::new();
        if let Some(kind) = self.0.get_mut(&shape) {
            if now - kind.since < WINDOW {
                kind.seen += 1;
                kind.last = line.into();
                if kind.seen <= KEEP {
                    out.push(line.into());
                }
                return out;
            }
            out.extend(held(kind));
        }
        if self.0.len() >= KINDS {
            out.extend(self.0.drain().filter_map(|(_, kind)| held(&kind)));
        }
        self.0.insert(
            shape,
            Kind {
                since: now,
                last: line.into(),
                seen: 1,
            },
        );
        out.push(line.into());
        out
    }
}

fn held(kind: &Kind) -> Option<String> {
    (kind.seen > KEEP).then(|| format!("{} more like: {}", kind.seen - KEEP, kind.last))
}
