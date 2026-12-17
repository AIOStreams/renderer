//! Shows what the page records, on a thread of its own, so that what moves by itself goes on while the
//! page is busy.
use crate::pictures::Pictures;
use crate::threads::{DISPLAY, set_priority};
use crate::trace::section;
use crate::{Handle, Message, Screen, Window};
use paint::{FrameStats, Painter, Recording};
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
        page: Handle,
    ) -> Self {
        let (to, from) = channel();
        let stats: Arc<Mutex<FrameStats>> = Default::default();
        let shown = Shown {
            screen,
            painter: None,
            pictures,
            is_see_through,
            is_attached: false,
            is_due: false,
            is_moving: false,
            is_waiting: false,
            pace: Pace::default(),
            now: None,
            began: Instant::now(),
            page,
            stats: stats.clone(),
        };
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
    is_see_through: bool,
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
        if self.is_moving || section(c"ahead", || painter.work_ahead()) {
            Duration::ZERO
        } else if self.is_waiting {
            LOOK
        } else {
            Duration::MAX
        }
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
                self.began = began;
                if let Some(painter) = &mut self.painter {
                    let elapsed = began.elapsed().as_secs_f64() * 1e3;
                    let now = self.pace.next(elapsed, recording.time());
                    self.is_due = true;
                    self.now = Some(now);
                    painter.take(*recording, now);
                    self.page.tell(Message::Shown(now));
                }
            }
        }
    }

    fn attach(&mut self, window: Window) -> Result<(), String> {
        self.pace.refresh = 1000.0 / window.refresh_rate as f64;
        self.screen.attach(window)?;
        if self.painter.is_none() {
            self.painter = Some(Painter::new(self.screen.gl(), self.is_see_through)?);
        }
        Ok(())
    }

    fn draw(&mut self) {
        let Some(painter) = &mut self.painter else {
            return;
        };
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
            *self.stats.lock().unwrap() = stats;
            section(c"swap", || self.screen.swap());
        }
    }
}

/// Puts frames whole refreshes apart, as they are seen, however unevenly they are drawn.
#[derive(Default)]
struct Pace {
    /// In ms.
    last: f64,
    refresh: f64,
}

impl Pace {
    fn next(&mut self, now: f64, earliest: f64) -> f64 {
        let refreshes = ((now - self.last) / self.refresh).round();
        let next = if refreshes.abs() > 4.0 {
            now
        } else {
            self.last + refreshes.max(1.0) * self.refresh
        };
        self.last = next.max(earliest);
        self.last
    }
}
