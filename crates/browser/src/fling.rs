//! How a scroll goes on once the finger lets go: Chromium's VelocityTracker and FlingBooster, then its
//! MobileScroller's curve or UIKit's, BSD-3-Clause, Copyright The Chromium Authors. Speeds are in CSS pixels
//! a second, times in ms.
use crate::Fling as Kind;
use kurbo::Vec2;
use std::sync::LazyLock;

const SLOWEST: f64 = 50.0;
const FASTEST: f64 = 8000.0;

const RATE: f64 = 0.998;
const LEFT_OVER: f64 = 0.5;

/// How far back a finger's movement counts, how long it rests before what came earlier doesn't, and before
/// it has stopped.
const HORIZON_MS: f64 = 100.0;
const PAUSE_MS: f64 = 40.0;
const STOPPED_MS: f64 = 80.0;

const FRICTION: f64 = 0.015;
const INFLEXION: f64 = 0.35;
const END_TENSION: f64 = 1.0;
const START_TENSION: f64 = 0.5;
/// Earth's gravity in inches, at 160 pixels to one.
const RESISTANCE: f64 = FRICTION * 9.80665 * 39.37 * 160.0 * 0.84;
const SAMPLES: usize = 100;

/// How soon a finger has to go on for a fling it stopped to count, and how fast it and that fling have to be.
const BOOST_MS: f64 = 50.0;
const SLOWEST_BOOSTED: f64 = 350.0;
const SLOWEST_DRAG: f64 = 150.0;

fn deceleration() -> f64 {
    0.78f64.ln() / 0.9f64.ln()
}

fn is_same_way(a: Vec2, b: Vec2) -> bool {
    a.dot(b) > 0.0
}

/// How far along a fling is at each hundredth of its time.
static PROGRESS: LazyLock<[f64; SAMPLES + 1]> = LazyLock::new(|| {
    let bezier = |at: f64, first: f64, second: f64| {
        3.0 * at * (1.0 - at) * ((1.0 - at) * first + at * second) + at.powi(3)
    };
    let (time_first, time_second) = (
        START_TENSION * INFLEXION,
        1.0 - END_TENSION * (1.0 - INFLEXION),
    );
    let mut all = [1.0; SAMPLES + 1];
    let mut low = 0.0;
    for (i, progress) in all.iter_mut().take(SAMPLES).enumerate() {
        let (mut from, mut to, mut at) = (low, 1.0, 0.0);
        for _ in 0..40 {
            at = (from + to) / 2.0;
            if bezier(at, time_first, time_second) > i as f64 / SAMPLES as f64 {
                to = at;
            } else {
                from = at;
            }
        }
        low = from;
        *progress = bezier(at, START_TENSION, 1.0);
    }
    all
});

/// The slope at the last of these of the parabola closest to them all, or the line with only two.
fn slope_at_end(times: &[f64], values: &[f64]) -> f64 {
    let count = times.len();
    if count < 2 {
        return 0.0;
    }
    let t: Vec<f64> = times.iter().map(|time| time - times[count - 1]).collect();
    let v: Vec<f64> = values
        .iter()
        .map(|value| value - values[count - 1])
        .collect();
    let sum = |of: &dyn Fn(usize) -> f64| (0..count).map(of).sum::<f64>();
    let [s1, s2, s3, s4] = [1, 2, 3, 4].map(|power| sum(&|i| t[i].powi(power)));
    let [v0, v1, v2] = [0, 1, 2].map(|power| sum(&|i| v[i] * t[i].powi(power)));
    let n = count as f64;
    let spread = n * s2 - s1 * s1;
    if spread == 0.0 {
        return 0.0;
    }
    let line = (n * v1 - s1 * v0) / spread;
    if count == 2 {
        return line;
    }
    let determinant = n * (s2 * s4 - s3 * s3) - s1 * (s1 * s4 - s3 * s2) + s2 * (s1 * s3 - s2 * s2);
    if determinant.abs() < 1e-6 {
        return line;
    }
    (n * (v1 * s4 - v2 * s3) - v0 * (s1 * s4 - s3 * s2) + s2 * (s1 * v2 - s2 * v1)) / determinant
}

/// When a finger was where.
#[derive(Clone, Copy)]
pub struct Move {
    pub time: f64,
    pub at: Vec2,
}

pub fn velocity_of(moves: &[Move], up_at: f64) -> Vec2 {
    let Some(last) = moves.last() else {
        return Vec2::ZERO;
    };
    if up_at - last.time > STOPPED_MS {
        return Vec2::ZERO;
    }
    let mut first = moves.len() - 1;
    while first > 0
        && last.time - moves[first - 1].time <= HORIZON_MS
        && moves[first].time - moves[first - 1].time <= PAUSE_MS
    {
        first -= 1;
    }
    let recent = &moves[first..];
    let times: Vec<f64> = recent.iter().map(|m| m.time).collect();
    let along = |axis: fn(&Move) -> f64| {
        let values: Vec<f64> = recent.iter().map(axis).collect();
        1000.0 * slope_at_end(&times, &values)
    };
    Vec2::new(along(|m| m.at.x), along(|m| m.at.y))
}

#[derive(Clone, Copy)]
enum Curve {
    Spline {
        distance: f64,
    },
    /// UIScrollView's: the speed falls to 0.998 of itself each ms, until less than half a pixel is left to go.
    Decay,
}

#[derive(Clone)]
pub struct Fling {
    pub velocity: Vec2,
    speed: f64,
    duration: f64,
    curve: Curve,
}

impl Fling {
    fn new(velocity: Vec2, kind: Kind) -> Self {
        let speed = velocity.hypot();
        let (duration, curve) = match kind {
            Kind::Chromium => {
                let decay = (INFLEXION * speed / RESISTANCE).ln();
                let d = deceleration();
                let distance = RESISTANCE * ((d / (d - 1.0)) * decay).exp();
                (
                    1000.0 * (decay / (d - 1.0)).exp(),
                    Curve::Spline { distance },
                )
            }
            Kind::UIKit => {
                let duration = ((LEFT_OVER * -RATE.ln() * 1000.0) / speed).ln() / RATE.ln();
                (duration.max(0.0), Curve::Decay)
            }
        };
        Self {
            velocity,
            speed,
            duration,
            curve,
        }
    }

    /// How far it has come this long after it began, and whether that is all.
    pub fn at(&mut self, elapsed: f64) -> (Vec2, bool) {
        let first = self.velocity.hypot();
        let (covered, is_over) = match self.curve {
            Curve::Spline { distance } => {
                let part = (elapsed / self.duration).clamp(0.0, 1.0);
                let index = ((part * SAMPLES as f64) as usize).min(SAMPLES - 1);
                let slope = (PROGRESS[index + 1] - PROGRESS[index]) * SAMPLES as f64;
                let covered =
                    distance * (PROGRESS[index] + (part - index as f64 / SAMPLES as f64) * slope);
                self.speed = if part < 1.0 {
                    slope * distance * 1000.0 / self.duration
                } else {
                    0.0
                };
                (covered, part == 1.0)
            }
            Curve::Decay => {
                let time = elapsed.clamp(0.0, self.duration);
                let covered = (first / 1000.0) * (RATE.powf(time) - 1.0) / RATE.ln();
                self.speed = if time < self.duration {
                    first * RATE.powf(time)
                } else {
                    0.0
                };
                (covered, time == self.duration)
            }
        };
        (self.velocity / first * covered, is_over)
    }
}

/// Adds up flings that follow closely on each other: what a finger stopped goes on if it flings the same
/// way at once.
#[derive(Default)]
pub struct Boost {
    stopped: Option<Fling>,
    until: f64,
    last: f64,
}

impl Boost {
    pub fn stop(&mut self, fling: Fling, now: f64) {
        self.stopped = Some(fling);
        self.until = now + BOOST_MS;
        self.last = 0.0;
    }

    /// The finger goes on by this much.
    pub fn drag(&mut self, by: Vec2, now: f64) {
        let Some(stopped) = &self.stopped else {
            return;
        };
        if by.hypot() == 0.0 {
            return;
        }
        let elapsed = if self.last > 0.0 {
            now - self.last
        } else {
            0.0
        };
        let is_slow = elapsed >= 1.0 && by.hypot() * 1000.0 / elapsed < SLOWEST_DRAG;
        if now > self.until || is_slow || !is_same_way(stopped.velocity, by) {
            self.stopped = None;
        }
        (self.last, self.until) = (now, now + BOOST_MS);
    }

    /// The fling a finger leaves, if it was fast enough for one.
    pub fn start(&mut self, velocity: Vec2, now: f64, kind: Kind) -> Option<Fling> {
        let stopped = self.stopped.take();
        let speed = velocity.hypot();
        if speed < SLOWEST {
            return None;
        }
        let velocity = velocity * (FASTEST / speed).min(1.0);
        let boosted = stopped.filter(|stopped| {
            now <= self.until
                && speed.min(stopped.speed) >= SLOWEST_BOOSTED
                && is_same_way(stopped.velocity, velocity)
        });
        let velocity = boosted.map_or(velocity, |stopped| velocity + stopped.velocity);
        Some(Fling::new(velocity, kind))
    }
}
