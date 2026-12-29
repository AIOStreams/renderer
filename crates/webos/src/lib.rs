#![cfg(target_os = "linux")]
pub mod discovery;
mod dl;
mod keys;
mod loopback;
pub mod luna;
mod runs;
mod screen;
mod sdl;
mod video;

pub use loopback::Loopback;
pub use runs::Runs;
pub use video::VideoPlane;

use browser::{Handle, Key, Phase, Pointer, PointerInput, PointerKind, Shape, Wheel, Window};
use screen::Screen;
use std::collections::HashMap;
use std::ffi::{CStr, CString};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const WHEEL_STEP: f32 = 120.0;
const CURSOR_SHOW: i32 = 484;
const CURSOR_HIDE: i32 = 485;
/// A hand holding the remote is never still, so a cursor put away by an arrow key comes back for a movement of
/// this many pixels, begun after the key has settled and not broken off for longer than the pause.
const CURSOR_WAKES_AFTER: f32 = 40.0;
const CURSOR_SETTLES: Duration = Duration::from_millis(350);
const CURSOR_PAUSE: Duration = Duration::from_millis(300);
/// What LG's keyboard covers of the screen's bottom, which SDL doesn't say.
const KEYBOARD_SHARE: f32 = 0.41;
const KEYBOARD_CHECK_MS: i32 = 32;

pub struct Tv {
    window: sdl::Window,
    size: (u32, u32),
    refresh_rate: f32,
    is_typing: Arc<AtomicBool>,
    tasks: Tasks,
    is_lgs_sdl: bool,
}

// An event pushed before SDL is up is lost.
static IS_QUITTING: AtomicBool = AtomicBool::new(false);

/// Ends `Tv::run`, from any thread.
pub fn quit() {
    IS_QUITTING.store(true, Ordering::Relaxed);
    unsafe { sdl::SDL_PushEvent(&mut sdl::Event::new(sdl::QUIT)) };
}

type Task = Box<dyn FnOnce() + Send>;

/// Runs work on the thread that runs `Tv::run`, the only one that may call SDL.
#[derive(Clone, Default)]
pub struct Tasks(Arc<Mutex<Vec<Task>>>);

impl Tasks {
    pub fn run(&self, task: impl FnOnce() + Send + 'static) {
        self.0.lock().unwrap().push(Box::new(task));
        unsafe { sdl::SDL_PushEvent(&mut sdl::Event::new(sdl::USEREVENT)) };
    }
}

#[derive(Clone)]
pub struct Keyboard {
    is_typing: Arc<AtomicBool>,
    tasks: Tasks,
}

impl Keyboard {
    pub fn show(&self, wants: bool) {
        let is_typing = self.is_typing.clone();
        self.tasks.run(move || {
            if is_typing.swap(wants, Ordering::Relaxed) != wants {
                unsafe {
                    match wants {
                        true => sdl::start_text_input(),
                        false => sdl::SDL_StopTextInput(),
                    }
                }
            }
        });
    }
}

fn hint(name: &CStr, value: &CStr) {
    unsafe { sdl::SDL_SetHint(name.as_ptr(), value.as_ptr()) };
}

/// Names the process to the TV. Before anything talks to it, and before any thread starts.
pub fn name_app(app_id: &str) {
    // SDL-webOS registers the window by the app's id. The TV shows no window without it.
    for (name, value) in [
        ("APPID", app_id),
        ("LS2_APPID", app_id),
        ("SDL_VIDEODRIVER", "wayland"),
    ] {
        if std::env::var_os(name).is_none() {
            unsafe { std::env::set_var(name, value) };
        }
    }
}

impl Tv {
    /// On the thread that will run it.
    pub fn open(app_id: &str) -> Result<Self, String> {
        hint(c"SDL_WEBOS_ACCESS_POLICY_KEYS_BACK", c"true");
        hint(c"SDL_WEBOS_CURSOR_SLEEP_TIME", c"5000");
        let title = CString::new(app_id).map_err(|e| e.to_string())?;
        unsafe {
            if sdl::SDL_Init(sdl::INIT_VIDEO) != 0 {
                return Err(sdl::error());
            }
            for (attribute, value) in [
                (sdl::GL_CONTEXT_PROFILE_MASK, sdl::GL_CONTEXT_PROFILE_ES),
                (sdl::GL_CONTEXT_MAJOR_VERSION, 3),
                (sdl::GL_CONTEXT_MINOR_VERSION, 0),
                (sdl::GL_RED_SIZE, 8),
                (sdl::GL_GREEN_SIZE, 8),
                (sdl::GL_BLUE_SIZE, 8),
                (sdl::GL_ALPHA_SIZE, 8),
                (sdl::GL_DEPTH_SIZE, 0),
                (sdl::GL_STENCIL_SIZE, 0),
            ] {
                sdl::SDL_GL_SetAttribute(attribute, value);
            }
            let mut mode = sdl::DisplayMode {
                format: 0,
                w: 0,
                h: 0,
                refresh_rate: 0,
                driver_data: null_mut(),
            };
            if sdl::SDL_GetCurrentDisplayMode(0, &mut mode) != 0 {
                return Err(sdl::error());
            }
            let flags = sdl::WINDOW_OPENGL | sdl::WINDOW_FULLSCREEN;
            let (x, y) = (sdl::WINDOWPOS_UNDEFINED, sdl::WINDOWPOS_UNDEFINED);
            let window = sdl::SDL_CreateWindow(title.as_ptr(), x, y, mode.w, mode.h, flags);
            if window.is_null() {
                return Err(sdl::error());
            }
            let mut version = sdl::Version::default();
            sdl::SDL_GetVersion(&mut version);
            ::log::info!("SDL {}.{}.{}", version.major, version.minor, version.patch);
            Ok(Self {
                window,
                size: (mode.w as u32, mode.h as u32),
                refresh_rate: if mode.refresh_rate > 0 {
                    mode.refresh_rate as f32
                } else {
                    60.0
                },
                is_typing: Arc::default(),
                tasks: Tasks::default(),
                // sdl2-compat counts from 2.30.
                is_lgs_sdl: (version.major, version.minor) == (2, 0),
            })
        }
    }

    pub fn screen(&self) -> Box<dyn browser::Screen> {
        Box::new(Screen::new(self.window))
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    pub fn keyboard(&self) -> Keyboard {
        Keyboard {
            is_typing: self.is_typing.clone(),
            tasks: self.tasks.clone(),
        }
    }

    pub fn tasks(&self) -> Tasks {
        self.tasks.clone()
    }

    /// Brings the window to the front, from any thread.
    pub fn raiser(&self) -> impl Fn() + Send + Sync + 'static {
        let (window, tasks) = (self.window as usize, self.tasks.clone());
        move || tasks.run(move || unsafe { sdl::SDL_RaiseWindow(window as sdl::Window) })
    }

    pub fn pointer(&self) -> Pointer {
        Pointer::Fine
    }

    /// `shape` is the page's, as it started.
    pub fn run(&self, page: &Handle, mut shape: Shape) {
        page.attach(Window {
            native: self.window,
            refresh_rate: self.refresh_rate,
        });
        let mut held = HashMap::new();
        let mut mouse = Mouse::default();
        let mut cursor = Cursor::new();
        let mut event = sdl::Event::new(0);
        let has_keyboard = unsafe { sdl::SDL_HasScreenKeyboardSupport() != 0 };
        while !IS_QUITTING.load(Ordering::Relaxed) {
            // LG puts its keyboard away on Back without an event and with text input left on, so while typing
            // the keyboard itself is watched.
            let is_typing = has_keyboard && self.is_typing.load(Ordering::Relaxed);
            let shows = is_typing && unsafe { sdl::SDL_IsScreenKeyboardShown(self.window) != 0 };
            if shows != (shape.keyboard > 0.0) {
                if !shows && self.is_typing.swap(false, Ordering::Relaxed) {
                    unsafe { sdl::SDL_StopTextInput() };
                }
                shape.keyboard = if shows {
                    shape.size.1 as f32 * KEYBOARD_SHARE
                } else {
                    0.0
                };
                page.resize(shape);
            }
            let waited = unsafe {
                if is_typing {
                    sdl::SDL_WaitEventTimeout(&mut event, KEYBOARD_CHECK_MS)
                } else {
                    sdl::SDL_WaitEvent(&mut event)
                }
            };
            if waited == 0 {
                if is_typing {
                    continue;
                }
                break;
            }
            match event.kind {
                sdl::QUIT => break,
                sdl::KEYDOWN | sdl::KEYUP => {
                    let key = &event.key(self.is_lgs_sdl);
                    if key.scancode == CURSOR_HIDE {
                        page.pointer(mouse.input(Phase::Leave));
                        continue;
                    }
                    if key.scancode == CURSOR_SHOW {
                        if event.kind == sdl::KEYDOWN {
                            cursor.shown_by_tv();
                        }
                        continue;
                    }
                    let is_moving_focus = matches!(key.scancode, 40 | 79..=82);
                    if event.kind == sdl::KEYDOWN && is_moving_focus && cursor.put_away() {
                        page.pointer(mouse.input(Phase::Leave));
                    }
                    let repeats = repeats_of(&mut held, key);
                    let is_typing = self.is_typing.load(Ordering::Relaxed);
                    let is_typed = is_typing && key.sym >= 0x20 && key.sym < 0x7F;
                    if let Some(key) = keys::key_of(key, repeats).filter(|_| !is_typed) {
                        page.key(key);
                    }
                }
                sdl::MOUSEMOTION => {
                    let motion = unsafe { event.get::<sdl::MouseMotionEvent>() };
                    (mouse.x, mouse.y) = (motion.x as f32, motion.y as f32);
                    if !cursor.wakes(mouse.x, mouse.y) {
                        continue;
                    }
                    page.pointer(mouse.input(Phase::Move));
                }
                sdl::MOUSEBUTTONDOWN | sdl::MOUSEBUTTONUP => {
                    let press = unsafe { event.get::<sdl::MouseButtonEvent>() };
                    (mouse.x, mouse.y) = (press.x as f32, press.y as f32);
                    // As `PointerEvent.buttons` counts them.
                    let bit = match press.button {
                        1 => 1,
                        2 => 4,
                        3 => 2,
                        _ => continue,
                    };
                    let is_down = event.kind == sdl::MOUSEBUTTONDOWN;
                    if is_down && cursor.bring_back() {
                        page.pointer(mouse.input(Phase::Move));
                    }
                    mouse.buttons = if is_down {
                        mouse.buttons | bit
                    } else {
                        mouse.buttons & !bit
                    };
                    page.pointer(mouse.input(if is_down { Phase::Down } else { Phase::Up }));
                }
                sdl::MOUSEWHEEL => {
                    if cursor.bring_back() {
                        page.pointer(mouse.input(Phase::Move));
                    }
                    let wheel = unsafe { event.get::<sdl::MouseWheelEvent>() };
                    let turned = if wheel.direction == 1 { -1.0 } else { 1.0 };
                    page.wheel(Wheel {
                        x: mouse.x,
                        y: mouse.y,
                        dx: wheel.x as f32 * WHEEL_STEP * turned,
                        dy: -wheel.y as f32 * WHEEL_STEP * turned,
                    });
                }
                sdl::TEXTINPUT => {
                    for char in event.text(self.is_lgs_sdl).to_string_lossy().chars() {
                        type_char(page, char);
                    }
                }
                sdl::USEREVENT => {
                    let tasks = std::mem::take(&mut *self.tasks.0.lock().unwrap());
                    for task in tasks {
                        task();
                    }
                }
                _ => {}
            }
        }
        page.detach();
    }
}

impl Drop for Tv {
    fn drop(&mut self) {
        unsafe {
            sdl::SDL_DestroyWindow(self.window);
            sdl::SDL_Quit();
        }
    }
}

struct Cursor {
    /// Not in every TV's SDL.
    show: Option<unsafe extern "C" fn(i32) -> i32>,
    away: Option<Away>,
}

struct Away {
    since: Instant,
    /// Where the movement under way began, and when it last went on.
    movement: Option<(f32, f32, Instant)>,
}

impl Cursor {
    fn new() -> Self {
        let show = dl::open(&[c"libSDL2-2.0.so.0"])
            .and_then(|sdl| unsafe { dl::function(sdl, c"SDL_webOSCursorVisibility") })
            .ok();
        Self { show, away: None }
    }

    /// Whether it was out until now. Without the TV's call for it, it stays out until the TV hides it.
    fn put_away(&mut self) -> bool {
        let Some(show) = self.show else {
            return false;
        };
        unsafe { show(0) };
        let away = Away {
            since: Instant::now(),
            movement: None,
        };
        self.away.replace(away).is_none()
    }

    /// The TV may put its cursor back out for the shake of the key press itself. Later on it is a hand on the
    /// remote: hidden again, the cursor would send no movement to come back for.
    fn shown_by_tv(&mut self) {
        let Some(since) = self.away.as_ref().map(|away| away.since.elapsed()) else {
            return;
        };
        if let Some(show) = self.show {
            unsafe { show((since >= CURSOR_SETTLES).into()) };
        }
    }

    /// Whether the cursor is out as it moves here.
    fn wakes(&mut self, x: f32, y: f32) -> bool {
        let Some(away) = &mut self.away else {
            return true;
        };
        if !away.moves(x, y, Instant::now()) {
            return false;
        }
        self.bring_back()
    }

    /// Whether it was away.
    fn bring_back(&mut self) -> bool {
        if self.away.take().is_none() {
            return false;
        }
        if let Some(show) = self.show {
            unsafe { show(1) };
        }
        true
    }
}

impl Away {
    fn moves(&mut self, x: f32, y: f32, now: Instant) -> bool {
        if now.duration_since(self.since) < CURSOR_SETTLES {
            return false;
        }
        let (from_x, from_y) = match self.movement {
            Some((from_x, from_y, last)) if now.duration_since(last) <= CURSOR_PAUSE => {
                (from_x, from_y)
            }
            _ => (x, y),
        };
        self.movement = Some((from_x, from_y, now));
        (x - from_x).hypot(y - from_y) >= CURSOR_WAKES_AFTER
    }
}

#[derive(Default)]
struct Mouse {
    x: f32,
    y: f32,
    buttons: u32,
}

impl Mouse {
    fn input(&self, phase: Phase) -> PointerInput {
        PointerInput {
            id: 0,
            kind: PointerKind::Mouse,
            phase,
            x: self.x,
            y: self.y,
            buttons: self.buttons,
            at: std::time::Instant::now(),
        }
    }
}

/// SDL says only whether a press repeats.
fn repeats_of(held: &mut HashMap<i32, u32>, key: &sdl::KeyboardEvent) -> u32 {
    if key.kind == sdl::KEYUP {
        return held.remove(&key.scancode).unwrap_or(0);
    }
    let count = held.entry(key.scancode).or_insert(0);
    *count = if key.repeat != 0 { *count + 1 } else { 0 };
    *count
}

fn type_char(page: &Handle, char: char) {
    for is_down in [true, false] {
        page.key(Key {
            name: char.to_string(),
            code: 0,
            is_down,
            repeats: 0,
            modifiers: 0,
        });
    }
}
