//! Touch scrolls and their flings, which the display moves on by itself. Offsets are in device pixels, by the
//! key paintings give a box.
use crate::fling::{Boost, Fling, Move, velocity_of};
use crate::{Fling as Kind, Phase, PointerInput, PointerKind};
use document::{Document, Reach};
use kurbo::Vec2;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

/// How many of a finger's movements its speed is taken from at most.
const MOVES: usize = 20;
const TO_TOP_MS: f64 = 300.0;

fn panned(v: Vec2, [x, y]: [bool; 2]) -> Vec2 {
    Vec2::new(if x { v.x } else { 0.0 }, if y { v.y } else { 0.0 })
}

struct Scroller {
    reach: Reach,
    /// Where the page had it when it last took the offset.
    seen: Vec2,
}

struct Drag {
    pointer: u32,
    key: u64,
    pans: [bool; 2],
    last: Vec2,
    scale: f64,
    /// When a frame first showed where it has scrolled to, if one has yet.
    shown_at: Option<f64>,
}

enum Going {
    Fling {
        key: u64,
        fling: Fling,
        from: Vec2,
        pans: [bool; 2],
        scale: f64,
        began: Option<f64>,
    },
    ToTop {
        key: u64,
        from: Vec2,
        began: Option<f64>,
    },
}

impl Going {
    fn key(&self) -> u64 {
        match self {
            Self::Fling { key, .. } | Self::ToTop { key, .. } => *key,
        }
    }
}

#[derive(Default)]
struct State {
    scrollers: HashMap<u64, Scroller>,
    drag: Option<Drag>,
    going: Option<Going>,
    boost: Boost,
    moves: HashMap<u32, Vec<Move>>,
    is_told: bool,
    is_changed: bool,
}

impl State {
    fn is_driven(&self, key: u64) -> bool {
        self.drag.as_ref().is_some_and(|d| d.key == key)
            || self.going.as_ref().is_some_and(|g| g.key() == key)
    }

    fn move_to(&mut self, key: u64, offset: Vec2) -> Vec2 {
        let Some(scroller) = self.scrollers.get_mut(&key) else {
            return offset;
        };
        let to = scroller.reach.clamp(offset);
        self.is_changed |= to != scroller.reach.offset;
        scroller.reach.offset = to;
        to
    }

    fn offset(&self, key: u64) -> Vec2 {
        self.scrollers
            .get(&key)
            .map_or(Vec2::ZERO, |s| s.reach.offset)
    }

    fn stop(&mut self, now: f64) -> bool {
        match self.going.take() {
            Some(Going::Fling { fling, .. }) => {
                self.boost.stop(fling, now);
                true
            }
            _ => false,
        }
    }

    fn take(&mut self, key: u64, reach: Reach) {
        let scroller = self.scrollers.entry(key).or_insert(Scroller {
            reach,
            seen: reach.offset,
        });
        (scroller.reach.min, scroller.reach.max) = (reach.min, reach.max);
    }

    fn step(&mut self, now: f64) {
        match &mut self.going {
            Some(Going::Fling {
                key,
                fling,
                from,
                pans,
                scale,
                began,
            }) => {
                let began = *began.get_or_insert(now);
                let (by, is_over) = fling.at(now - began);
                let to = *from + by * *scale;
                let (key, pans) = (*key, *pans);
                let at = self.move_to(key, to);
                let is_held = [at.x != to.x, at.y != to.y]
                    .into_iter()
                    .zip(pans)
                    .all(|(is_stopped, along)| !along || is_stopped);
                if is_over || is_held {
                    self.going = None;
                }
            }
            Some(Going::ToTop { key, from, began }) => {
                let part = ((now - *began.get_or_insert(now)) / TO_TOP_MS).min(1.0);
                let to = Vec2::new(from.x, from.y * (1.0 - part).powi(3));
                let key = *key;
                self.move_to(key, to);
                if part == 1.0 {
                    self.going = None;
                }
            }
            None => {}
        }
    }
}

pub struct Scrolls {
    state: Mutex<State>,
    kind: Kind,
    origin: Instant,
    wake_display: OnceLock<Box<dyn Fn() + Send + Sync>>,
}

impl Scrolls {
    pub fn new(kind: Kind) -> Self {
        Self {
            state: Mutex::default(),
            kind,
            origin: Instant::now(),
            wake_display: OnceLock::new(),
        }
    }

    fn ms(&self, at: Instant) -> f64 {
        at.saturating_duration_since(self.origin).as_secs_f64() * 1e3
    }

    pub(crate) fn set_display(&self, wake: impl Fn() + Send + Sync + 'static) {
        let _ = self.wake_display.set(Box::new(wake));
    }

    fn wake_display(&self) {
        if let Some(wake) = self.wake_display.get() {
            wake();
        }
    }

    /// Says whether it stopped a fling.
    pub(crate) fn input(&self, input: &PointerInput) -> bool {
        let now = self.ms(input.at);
        let at = Vec2::new(input.x as f64, input.y as f64);
        let mut state = self.state.lock().unwrap();
        let is_touch = matches!(input.kind, PointerKind::Touch);
        match input.phase {
            Phase::Down => {
                if is_touch {
                    state.moves.insert(input.id, vec![Move { time: now, at }]);
                }
                return state.stop(now);
            }
            Phase::Move if is_touch => {
                let moves = state.moves.entry(input.id).or_default();
                moves.push(Move { time: now, at });
                if moves.len() > MOVES {
                    moves.remove(0);
                }
                let Some(drag) = state.drag.as_mut().filter(|d| d.pointer == input.id) else {
                    return false;
                };
                let by = panned(drag.last - at, drag.pans);
                (drag.last, drag.shown_at) = (at, None);
                let (key, scale) = (drag.key, drag.scale);
                state.boost.drag(by / scale, now);
                let offset = state.offset(key);
                state.move_to(key, offset + by);
                drop(state);
                self.wake_display();
            }
            Phase::Up => {
                let moves = state.moves.remove(&input.id).unwrap_or_default();
                let Some(drag) = state.drag.take_if(|d| d.pointer == input.id) else {
                    return false;
                };
                let velocity = panned(-velocity_of(&moves, now) / drag.scale, drag.pans);
                if let Some(fling) = state.boost.start(velocity, now, self.kind) {
                    state.going = Some(Going::Fling {
                        key: drag.key,
                        fling,
                        from: state.offset(drag.key),
                        pans: drag.pans,
                        scale: drag.scale,
                        began: drag.shown_at,
                    });
                    drop(state);
                    self.wake_display();
                }
            }
            Phase::Cancel | Phase::Leave => {
                state.moves.remove(&input.id);
                state.drag.take_if(|d| d.pointer == input.id);
            }
            Phase::Move => {}
        }
        false
    }

    pub(crate) fn stop(&self) {
        let now = self.ms(Instant::now());
        self.state.lock().unwrap().stop(now);
    }

    /// What the finger moves from `at` on scrolls the box.
    pub(crate) fn hand_over(
        &self,
        pointer: u32,
        key: u64,
        reach: Reach,
        pans: [bool; 2],
        at: Vec2,
        scale: f64,
    ) {
        let mut state = self.state.lock().unwrap();
        state.take(key, reach);
        state.drag = Some(Drag {
            pointer,
            key,
            pans,
            last: at,
            scale,
            shown_at: None,
        });
    }

    pub(crate) fn to_top(&self, key: u64, reach: Reach) {
        let mut state = self.state.lock().unwrap();
        state.take(key, reach);
        let from = state.offset(key);
        state.going = Some(Going::ToTop {
            key,
            from,
            began: None,
        });
        drop(state);
        self.wake_display();
    }

    /// Says whether it scrolled anything.
    pub(crate) fn sync(&self, document: &mut Document) -> bool {
        let mut state = self.state.lock().unwrap();
        let State {
            scrollers,
            drag,
            going,
            is_told,
            ..
        } = &mut *state;
        *is_told = false;
        let mut has_scrolled = false;
        scrollers.retain(|key, scroller| {
            let Some(reach) = document.reach(*key) else {
                drag.take_if(|d| d.key == *key);
                going.take_if(|g| g.key() == *key);
                return false;
            };
            // A script or a layout moved it: what is shown moves as much.
            let shift = reach.offset - scroller.seen;
            if let Some(Going::Fling {
                key: flung, from, ..
            }) = going
                && flung == key
            {
                *from += shift;
            }
            scroller.reach = Reach {
                offset: reach.clamp(scroller.reach.offset + shift),
                ..reach
            };
            if scroller.reach.offset != reach.offset {
                scroller.reach.offset = document.scroll_shown(*key, scroller.reach.offset);
                has_scrolled = true;
            }
            scroller.seen = scroller.reach.offset;
            true
        });
        has_scrolled
    }

    /// For a frame shown at `now`.
    pub(crate) fn frame(&self, now: Instant) -> Scrolled {
        let now = self.ms(now);
        let mut state = self.state.lock().unwrap();
        state.step(now);
        if let Some(drag) = &mut state.drag {
            drag.shown_at.get_or_insert(now);
        }
        let tell_page = state.is_changed && !state.is_told;
        state.is_told |= std::mem::take(&mut state.is_changed);
        Scrolled {
            offsets: state
                .scrollers
                .iter()
                .map(|(key, s)| (*key, s.reach.offset))
                .collect(),
            is_moving: state.going.is_some(),
            tell_page,
        }
    }

    /// With the offsets a recording was painted at: what nothing drives and is painted where the display
    /// has it needs no offset of its own.
    pub(crate) fn painted(&self, painted: &HashMap<u64, Vec2>) {
        let mut state = self.state.lock().unwrap();
        let settled: Vec<u64> = state
            .scrollers
            .iter()
            .filter(|(key, s)| {
                s.seen == s.reach.offset && painted.get(key).is_none_or(|at| *at == s.reach.offset)
            })
            .map(|(key, _)| *key)
            .filter(|key| !state.is_driven(*key))
            .collect();
        for key in settled {
            state.scrollers.remove(&key);
        }
    }
}

pub(crate) struct Scrolled {
    pub offsets: HashMap<u64, Vec2>,
    pub is_moving: bool,
    pub tell_page: bool,
}
