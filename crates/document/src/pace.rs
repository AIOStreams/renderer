/// Puts frames whole refreshes apart, as they are seen, however unevenly they are made, and never back in time.
#[derive(Clone, Copy, Default)]
pub struct Pace {
    /// When the last frame was seen, in ms.
    pub last: f64,
    pub refresh: f64,
}

impl Pace {
    /// When a frame made now is seen, or nothing after a rest.
    pub fn next(&self, now: f64) -> Option<f64> {
        let refreshes = ((now - self.last) / self.refresh).round();
        if refreshes > 4.0 {
            None
        } else if refreshes < -4.0 {
            // Frames come faster than the display shows them.
            Some(self.last)
        } else {
            Some(self.last + refreshes.max(1.0) * self.refresh)
        }
    }
}
