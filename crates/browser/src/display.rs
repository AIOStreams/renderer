//! Shows what the page records, on a thread of its own, so that what moves by itself goes on while the
//! page is busy.
use crate::pictures::Pictures;
#[cfg(feature = "libass")]
use crate::subtitles::Layers;
use crate::threads::{DISPLAY, set_priority};
use crate::trace::section;
use crate::{Handle, Message, Screen, Window};
use paint::{FrameStats, Painter, Recording};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// How often pictures are looked for that are still being decoded.
const LOOK: Duration = Duration::from_millis(4);

enum Order {
    Attach(Window, Sender<Result<(), String>>),
    /// Answered once the window is no longer drawn on.
    Detach(Sender<()>),
    /// With when the clock of its motions began.
    Show(Box<Recording>, Instant),
    SeeThrough(bool),
    RefreshRate(f32),
    Trim,
    /// A picture is ready that it may be waiting for.
    #[cfg(feature = "libass")]
    Wake,
    #[cfg(feature = "inspect")]
    Capture(Sender<Option<Captured>>),
}

#[cfg(feature = "inspect")]
pub type Captured = (u32, u32, Vec<u8>);

#[cfg(feature = "inspect")]
static ORDERS: Mutex<Option<Sender<Order>>> = Mutex::new(None);

#[cfg(feature = "inspect")]
pub fn capture() -> Option<std::sync::mpsc::Receiver<Option<Captured>>> {
    let (done, captured) = channel();
    let orders = ORDERS.lock().unwrap();
    orders.as_ref()?.send(Order::Capture(done)).ok()?;
    Some(captured)
}

pub struct Display {
    to: Option<Sender<Order>>,
    stats: Arc<Mutex<FrameStats>>,
    thread: Option<JoinHandle<()>>,
}

impl Display {
    pub fn new(
        screen: Box<dyn Screen>,
        pictures: Pictures,
        is_see_through: bool,
        programs: PathBuf,
        page: Handle,
        #[cfg(feature = "libass")] subtitles: Layers,
    ) -> Self {
        let (to, from) = channel();
        let stats: Arc<Mutex<FrameStats>> = Default::default();
        let shown = Shown {
            screen,
            painter: None,
            pictures,
            #[cfg(feature = "libass")]
            subtitles,
            #[cfg(feature = "libass")]
            subtitles_due: None,
            is_see_through,
            programs,
            is_attached: false,
            is_due: false,
            is_moving: false,
            is_waiting: false,
            pace: Pace::default(),
            now: None,
            began: Instant::now(),
            page,
            stats: stats.clone(),
            #[cfg(feature = "inspect")]
            capture: None,
        };
        #[cfg(feature = "inspect")]
        {
            *ORDERS.lock().unwrap() = Some(to.clone());
        }
        let thread = std::thread::Builder::new()
            .name("display".into())
            .spawn(move || shown.run(&from));
        Self {
            to: Some(to),
            stats,
            thread: thread.ok(),
        }
    }

    fn order(&self, order: Order) {
        let _ = self.to.as_ref().unwrap().send(order);
    }

    pub fn attach(&self, window: Window) -> Result<(), String> {
        let (done, is_done) = channel();
        self.order(Order::Attach(window, done));
        is_done
            .recv()
            .unwrap_or_else(|_| Err("nothing can be drawn".into()))
    }

    pub fn detach(&self) {
        let (done, is_done) = channel();
        self.order(Order::Detach(done));
        let _ = is_done.recv();
    }

    /// The page is sent `Message::Shown` once this is on its way to the screen, before which it may not
    /// give another.
    pub fn show(&self, recording: Recording, began: Instant) {
        self.order(Order::Show(Box::new(recording), began));
    }

    pub fn see_through(&self, is_see_through: bool) {
        self.order(Order::SeeThrough(is_see_through));
    }

    pub fn set_refresh_rate(&self, refresh_rate: f32) {
        self.order(Order::RefreshRate(refresh_rate));
    }

    pub fn trim(&self) {
        self.order(Order::Trim);
    }

    #[cfg(feature = "libass")]
    pub fn waker(&self) -> impl Fn() + Send + 'static {
        let to = self.to.clone().unwrap();
        move || drop(to.send(Order::Wake))
    }

    /// Of the last frame.
    pub fn stats(&self) -> FrameStats {
        self.stats.lock().unwrap().clone()
    }
}

impl Drop for Display {
    fn drop(&mut self) {
        self.to = None;
        let _ = self.thread.take().map(JoinHandle::join);
    }
}

struct Shown {
    screen: Box<dyn Screen>,
    painter: Option<Painter>,
    pictures: Pictures,
    #[cfg(feature = "libass")]
    subtitles: Layers,
    #[cfg(feature = "libass")]
    subtitles_due: Option<Instant>,
    is_see_through: bool,
    programs: PathBuf,
    is_attached: bool,
    is_due: bool,
    is_moving: bool,
    /// For pictures.
    is_waiting: bool,
    pace: Pace,
    /// The next frame's time, where that is settled.
    now: Option<f64>,
    began: Instant,
    page: Handle,
    stats: Arc<Mutex<FrameStats>>,
    #[cfg(feature = "inspect")]
    capture: Option<Sender<Option<Captured>>>,
}

impl Shown {
    fn run(mut self, from: &Receiver<Order>) {
        set_priority(DISPLAY);
        loop {
            let rest = self.rest();
            let order = if rest.is_zero() {
                from.recv_timeout(rest)
            } else {
                section(c"idle", || from.recv_timeout(rest))
            };
            match order {
                Ok(order) => self.take(order),
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => {}
            }
            if self.is_attached {
                self.draw();
            }
        }
        self.screen.detach();
    }

    /// How long there is nothing to do but take orders.
    fn rest(&mut self) -> Duration {
        let painter = self.painter.as_mut().filter(|_| self.is_attached);
        let Some(painter) = painter else {
            return Duration::MAX;
        };
        let rest = if self.is_moving || section(c"ahead", || painter.work_ahead()) {
            Duration::ZERO
        } else if self.is_waiting {
            LOOK
        } else {
            Duration::MAX
        };
        #[cfg(feature = "libass")]
        if let Some(due) = self.subtitles_due {
            return rest.min(due.saturating_duration_since(Instant::now()));
        }
        rest
    }

    fn take(&mut self, order: Order) {
        match order {
            Order::Attach(window, done) => {
                let attached = self.attach(window);
                self.is_attached = attached.is_ok();
                self.is_due = true;
                let _ = done.send(attached);
            }
            Order::Detach(done) => {
                self.is_attached = false;
                self.screen.detach();
                let _ = done.send(());
            }
            Order::Show(recording, began) => {
                // Another page's clock starts over.
                if began != self.began {
                    (self.began, self.pace.last) = (began, 0.0);
                }
                if let Some(painter) = &mut self.painter {
                    let elapsed = began.elapsed().as_secs_f64() * 1e3;
                    let now = self.pace.next(elapsed, recording.time());
                    self.is_due = true;
                    self.now = Some(now);
                    painter.take(*recording, now);
                    self.page.tell(Message::Shown(now));
                }
            }
            Order::SeeThrough(is_see_through) => {
                self.is_see_through = is_see_through;
                if let Some(painter) = &mut self.painter {
                    painter.set_see_through(is_see_through);
                }
                self.is_due = true;
            }
            Order::RefreshRate(refresh_rate) => self.set_refresh_rate(refresh_rate),
            Order::Trim => {
                if let Some(painter) = &mut self.painter {
                    painter.trim();
                }
            }
            #[cfg(feature = "libass")]
            Order::Wake => {}
            #[cfg(feature = "inspect")]
            Order::Capture(done) => {
                self.capture = Some(done);
                self.is_due = true;
            }
        }
    }

    fn set_refresh_rate(&mut self, refresh_rate: f32) {
        self.pace.refresh = 1000.0 / refresh_rate as f64;
    }

    fn attach(&mut self, window: Window) -> Result<(), String> {
        self.set_refresh_rate(window.refresh_rate);
        self.screen.attach(window)?;
        if self.painter.is_none() {
            let programs = Some(self.programs.clone());
            self.painter = Some(Painter::new(
                self.screen.gl(),
                self.is_see_through,
                programs,
            )?);
        }
        Ok(())
    }

    fn draw(&mut self) {
        let Some(painter) = &mut self.painter else {
            return;
        };
        // Before the pictures are fetched, as a layer's surface is one of them.
        #[cfg(feature = "libass")]
        {
            let (is_changed, due) = section(c"subtitles", || {
                self.subtitles.show(painter, Instant::now())
            });
            self.subtitles_due = due;
            self.is_due |= is_changed;
        }
        let fetched = section(c"fetch", || painter.fetch(&self.pictures));
        self.is_waiting = fetched.is_waiting;
        if !self.is_due && !self.is_moving && !fetched.is_any_new {
            return;
        }
        let elapsed = self.began.elapsed().as_secs_f64() * 1e3;
        let now = self.now.take();
        let now = now.unwrap_or_else(|| self.pace.next(elapsed, 0.0));
        if let Some(stats) = section(c"draw", || painter.draw(now)) {
            (self.is_due, self.is_moving) = (false, stats.is_moving);
            #[cfg(feature = "inspect")]
            if crate::trace::recording::is_on() {
                crate::trace::recording::count(
                    "frame",
                    &[
                        ("place", stats.place_ms),
                        ("submit", stats.submit_ms),
                        ("upload", stats.upload_ms),
                        ("clear", stats.clear_ms),
                        ("draws", stats.draws as f64),
                        ("quads", stats.quads as f64),
                        ("overdraw", stats.overdraw),
                        ("redrawn", stats.redrawn as f64),
                        ("pictures", stats.pictures as f64),
                    ],
                );
            }
            *self.stats.lock().unwrap() = stats;
            #[cfg(feature = "inspect")]
            if let Some(done) = self.capture.take() {
                let _ = done.send(painter.read_screen());
            }
            section(c"swap", || self.screen.swap());
        }
    }
}

/// Puts frames whole refreshes apart, as they are seen, however unevenly they are drawn, and never back in time.
#[derive(Default)]
struct Pace {
    /// In ms.
    last: f64,
    refresh: f64,
}

impl Pace {
    fn next(&mut self, now: f64, earliest: f64) -> f64 {
        let refreshes = ((now - self.last) / self.refresh).round();
        let next = if refreshes > 4.0 {
            now
        } else if refreshes < -4.0 {
            // Frames come faster than the display shows them.
            self.last
        } else {
            self.last + refreshes.max(1.0) * self.refresh
        };
        self.last = next.max(earliest);
        self.last
    }
}
