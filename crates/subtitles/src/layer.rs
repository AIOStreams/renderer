//! A subtitle track rendered ahead on a thread of its own, at the video's frame times, for the display to take the
//! moment it shows.

use crate::masks::{MaskStore, Picture};
use skrifa::MetadataProvider;
use skrifa::string::StringId;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const AHEAD_MS: f64 = 2000.0;
const MOMENTS: usize = 48;
/// Of the pictures queued and the masks nothing shows that are kept for when they show again.
const QUEUED_BYTES: usize = 16 << 20;
const KEPT_BYTES: usize = 8 << 20;
const FRAME_MS: f64 = 1001.0 / 24.0;
/// A clock this far from where the last one would be now was a seek.
const JUMP_MS: f64 = 100.0;

pub enum Order {
    /// A track from its header, whose events come as `Events`.
    Open(Vec<u8>),
    /// A whole script.
    Read(Vec<u8>),
    /// Lines as Matroska carries them, with their start and duration in ms.
    Events(Vec<(Vec<u8>, i64, i64)>),
    Fonts(Vec<(String, Vec<u8>)>),
    /// In pixels of the screen.
    FrameSize(i32, i32),
    VideoSize(i32, i32),
    FontScale(f64),
    LinePosition(f64),
    Style(ass::Override, ass::Style, Option<Face>),
    /// Lines show this many ms later.
    Delay(f64),
    FrameRate(f64),
    Threads(i32),
    /// The display took moments.
    Taken,
}

pub enum Face {
    /// At its index in a file.
    File(PathBuf, u32),
    /// By the number the page gave it.
    Page(u32, Arc<[u8]>),
}

/// The video's place as the player last told it, moving on at `rate`.
#[derive(Clone, Copy)]
struct Clock {
    position_ms: f64,
    at: Instant,
    rate: f64,
}

impl Clock {
    fn at(&self, when: Instant) -> f64 {
        let since = when.saturating_duration_since(self.at).as_secs_f64() * 1e3;
        self.position_ms + since * self.rate
    }

    /// When the video reaches `ms`, if it moves.
    fn when(&self, ms: f64) -> Option<Instant> {
        (self.rate > 0.0).then(|| {
            self.at + Duration::from_secs_f64(((ms - self.position_ms) / self.rate).max(0.0) / 1e3)
        })
    }
}

struct Moment {
    /// On the video's clock.
    ms: f64,
    picture: Arc<Picture>,
}

#[derive(Default)]
struct Queue {
    moments: VecDeque<Moment>,
    clock: Option<Clock>,
    /// Changed by whatever makes queued moments wrong, so a render begun before it isn't queued.
    generation: u64,
    /// The display knows no moment to wake for, so the next one queued wakes it.
    is_waited: bool,
}

impl Queue {
    fn drop_from(&mut self, ms: f64) {
        while self.moments.back().is_some_and(|m| m.ms >= ms) {
            self.moments.pop_back();
        }
        self.generation += 1;
        self.is_waited = true;
    }

    fn bytes(&self) -> usize {
        self.moments.iter().map(|m| m.picture.bytes).sum()
    }
}

/// Shown at its place on the screen; the page feeds it and the player's clock moves it.
pub struct Layer {
    to: Option<Sender<Order>>,
    queue: Arc<Mutex<Queue>>,
    retired: Arc<Mutex<Vec<u64>>>,
    thread: Option<JoinHandle<()>>,
    shown: Option<Arc<Picture>>,
}

impl Layer {
    /// `wake` asks the display to look again, as a moment is ready that it may be waiting for.
    pub fn new(
        default_font: Option<String>,
        fallback: Option<Box<ass::Fallback>>,
        cache_mb: i32,
        wake: impl Fn() + Send + 'static,
    ) -> Option<Self> {
        let (to, from) = channel();
        let queue: Arc<Mutex<Queue>> = Default::default();
        let masks = MaskStore::new(KEPT_BYTES);
        let retired = masks.retired();
        let mut ass = ass::Ass::new(default_font.as_deref(), fallback)?;
        ass.set_cache_mb(cache_mb);
        let worker = Worker {
            ass,
            masks,
            queue: queue.clone(),
            frame_ms: FRAME_MS,
            delay_ms: 0.0,
            last: None,
            families: HashMap::new(),
            wake: Box::new(wake),
        };
        let thread = std::thread::Builder::new()
            .name("subtitles".into())
            .spawn(move || worker.run(&from))
            .ok()?;
        Some(Self {
            to: Some(to),
            queue,
            retired,
            thread: Some(thread),
            shown: None,
        })
    }

    pub fn order(&self, order: Order) {
        if let Some(to) = &self.to {
            let _ = to.send(order);
        }
    }

    /// Where the video is now, and its rate: 0 while paused.
    pub fn set_clock(&self, position_ms: f64, rate: f64) {
        let now = Instant::now();
        let clock = Clock {
            position_ms,
            at: now,
            rate,
        };
        let mut queue = self.queue.lock().unwrap();
        let jumped = queue
            .clock
            .is_none_or(|old| old.rate != rate || (old.at(now) - position_ms).abs() > JUMP_MS);
        queue.clock = Some(clock);
        if jumped {
            queue.drop_from(f64::NEG_INFINITY);
        }
        drop(queue);
        self.order(Order::Taken);
    }

    /// The ids of masks let go of, whose places on the GPU can go.
    pub fn retired(&self) -> &Arc<Mutex<Vec<u64>>> {
        &self.retired
    }

    /// The picture to show at `when`, if another than the last, and when the next one is due.
    pub fn take(&mut self, when: Instant) -> (Option<Arc<Picture>>, Option<Instant>) {
        let mut queue = self.queue.lock().unwrap();
        let Some(clock) = queue.clock else {
            return (None, None);
        };
        let now = clock.at(when);
        let mut taken = false;
        while queue.moments.get(1).is_some_and(|next| next.ms <= now) {
            queue.moments.pop_front();
            taken = true;
        }
        let picture = queue
            .moments
            .front()
            .filter(|m| m.ms <= now)
            .map(|m| m.picture.clone());
        let next = match queue
            .moments
            .get(1)
            .or(queue.moments.front().filter(|m| m.ms > now))
        {
            Some(next) => clock.when(next.ms),
            None => None,
        };
        queue.is_waited |= next.is_none();
        drop(queue);
        if taken {
            self.order(Order::Taken);
        }
        let changed = match (&picture, &self.shown) {
            (Some(new), Some(old)) => !Arc::ptr_eq(new, old),
            (Some(_), None) => true,
            (None, _) => false,
        };
        if changed {
            self.shown = picture.clone();
        }
        (picture.filter(|_| changed), next)
    }
}

impl Drop for Layer {
    fn drop(&mut self) {
        self.to = None;
        let _ = self.thread.take().map(JoinHandle::join);
    }
}

struct Worker {
    ass: ass::Ass,
    masks: MaskStore,
    queue: Arc<Mutex<Queue>>,
    frame_ms: f64,
    delay_ms: f64,
    /// What it rendered last, which an unchanged moment shares.
    last: Option<Arc<Picture>>,
    families: HashMap<(Option<PathBuf>, u32), String>,
    wake: Box<dyn Fn() + Send>,
}

impl Worker {
    fn run(mut self, from: &Receiver<Order>) {
        let mut wait = Duration::MAX;
        loop {
            match from.recv_timeout(wait) {
                Ok(order) => self.take(order),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            while let Ok(order) = from.try_recv() {
                self.take(order);
            }
            wait = self.render_ahead();
        }
    }

    fn take(&mut self, order: Order) {
        match order {
            Order::Open(header) => self.ass.open(&header),
            Order::Read(script) => self.ass.read(&script),
            Order::Events(events) => {
                let mut from = f64::INFINITY;
                for (line, start, duration) in &events {
                    self.ass.add_event(line, *start, *duration);
                    from = from.min(*start as f64 + self.delay_ms);
                }
                if from.is_finite() {
                    self.last = None;
                    self.queue.lock().unwrap().drop_from(from);
                }
                return;
            }
            Order::Fonts(fonts) => self
                .ass
                .add_fonts(fonts.iter().map(|(n, d)| (n.as_str(), &d[..]))),
            Order::FrameSize(w, h) => self.ass.set_frame_size(w, h),
            Order::VideoSize(w, h) => self.ass.set_storage_size(w, h),
            Order::FontScale(scale) => self.ass.set_font_scale(scale),
            Order::LinePosition(percent) => self.ass.set_line_position(percent),
            Order::Style(how, mut style, face) => {
                style.font = face.and_then(|face| self.family(face)).unwrap_or_default();
                self.ass.set_style(how, style);
            }
            Order::Delay(ms) => self.delay_ms = ms,
            Order::FrameRate(fps) => self.frame_ms = 1000.0 / fps,
            Order::Threads(threads) => self.ass.set_threads(threads),
            Order::Taken => return,
        }
        // Any other order changes how every queued moment looks.
        self.last = None;
        self.queue.lock().unwrap().drop_from(f64::NEG_INFINITY);
    }

    /// The name libass finds the face by, which is the one in the font, not the system's for it.
    fn family(&mut self, face: Face) -> Option<String> {
        let key = match &face {
            Face::File(path, index) => (Some(path.clone()), *index),
            Face::Page(number, _) => (None, *number),
        };
        if let Some(family) = self.families.get(&key) {
            return Some(family.clone());
        }
        let file;
        let (data, index) = match &face {
            Face::File(path, index) => {
                file = std::fs::read(path).ok()?;
                (&file[..], *index)
            }
            Face::Page(_, data) => (&data[..], 0),
        };
        let font = skrifa::FontRef::from_index(data, index).ok()?;
        let family = font
            .localized_strings(StringId::FAMILY_NAME)
            .english_or_first()?
            .to_string();
        self.ass.add_fonts([(family.as_str(), data)]);
        self.families.insert(key, family.clone());
        Some(family)
    }

    /// Renders the next moment if there's room for it; returns how long to wait before looking again.
    fn render_ahead(&mut self) -> Duration {
        let (ms, generation) = {
            let queue = self.queue.lock().unwrap();
            let Some(clock) = queue.clock else {
                return Duration::MAX;
            };
            let now = clock.at(Instant::now());
            let full = queue.moments.len() >= MOMENTS
                || queue.bytes() >= QUEUED_BYTES
                || queue.moments.back().is_some_and(|m| m.ms > now + AHEAD_MS)
                || (clock.rate == 0.0 && !queue.moments.is_empty());
            if full {
                return Duration::MAX;
            }
            // On the video's frame grid, as its frames show: the one showing, or the one after the last queued.
            let ms = match queue.moments.back() {
                _ if clock.rate == 0.0 => clock.position_ms,
                None => (now / self.frame_ms).floor() * self.frame_ms,
                Some(last) => {
                    ((last.ms + self.frame_ms * 0.5) / self.frame_ms).ceil() * self.frame_ms
                }
            };
            (ms, queue.generation)
        };
        let picture = self.render(ms - self.delay_ms);
        let mut queue = self.queue.lock().unwrap();
        if queue.generation != generation {
            return Duration::ZERO;
        }
        queue.moments.push_back(Moment { ms, picture });
        let is_waited = std::mem::take(&mut queue.is_waited);
        drop(queue);
        if is_waited {
            (self.wake)();
        }
        Duration::ZERO
    }

    fn render(&mut self, ms: f64) -> Arc<Picture> {
        let (images, changed) = self.ass.render(ms.round() as i64);
        if let Some(last) = self.last.as_ref().filter(|_| !changed) {
            return last.clone();
        }
        let picture = Arc::new(self.masks.picture(&images));
        self.last = Some(picture.clone());
        picture
    }
}
