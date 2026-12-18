#![cfg(target_os = "linux")]
mod keys;
mod log;
mod screen;
mod sdl;

pub use log::log_to;

use browser::{Field, Handle, Key, Phase, Pointer, PointerInput, PointerKind, Wheel, Window};
use screen::Screen;
use std::collections::HashMap;
use std::ffi::{CStr, CString};
use std::ptr::null_mut;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const WHEEL_STEP: f32 = 120.0;
const CURSOR_HIDE: i32 = 485;

pub struct Tv {
    window: sdl::Window,
    size: (u32, u32),
    refresh_rate: f32,
    wants_keyboard: Arc<AtomicBool>,
    is_lgs_sdl: bool,
}

/// Ends `Tv::run`, from any thread.
pub fn quit() {
    unsafe { sdl::SDL_PushEvent(&mut sdl::Event::new(sdl::QUIT)) };
}

#[derive(Clone)]
pub struct Keyboard(Arc<AtomicBool>);

impl Keyboard {
    pub fn on_field(&self, field: Option<Field<'_>>, shows_keyboard: bool) {
        self.0
            .store(field.is_some() && shows_keyboard, Ordering::Relaxed);
        // Only the loop may call SDL's keyboard.
        unsafe { sdl::SDL_PushEvent(&mut sdl::Event::new(sdl::USEREVENT)) };
    }
}

fn hint(name: &CStr, value: &CStr) {
    unsafe { sdl::SDL_SetHint(name.as_ptr(), value.as_ptr()) };
}

impl Tv {
    /// On the thread that will run it.
    pub fn open(app_id: &str) -> Result<Self, String> {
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
        hint(c"SDL_WEBOS_ACCESS_POLICY_KEYS_BACK", c"true");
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
                wants_keyboard: Arc::default(),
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
        Keyboard(self.wants_keyboard.clone())
    }

    pub fn pointer(&self) -> Pointer {
        Pointer::Fine
    }

    pub fn run(self, page: &Handle) {
        page.attach(Window {
            native: self.window,
            refresh_rate: self.refresh_rate,
        });
        let mut held = HashMap::new();
        let mut is_typing = false;
        let mut mouse = Mouse::default();
        let mut event = sdl::Event::new(0);
        while unsafe { sdl::SDL_WaitEvent(&mut event) } == 1 {
            match event.kind {
                sdl::QUIT => break,
                sdl::KEYDOWN | sdl::KEYUP => {
                    let key = &event.key(self.is_lgs_sdl);
                    if key.scancode == CURSOR_HIDE {
                        page.pointer(mouse.input(Phase::Leave));
                        continue;
                    }
                    let repeats = repeats_of(&mut held, key);
                    let is_typed = is_typing && key.sym >= 0x20 && key.sym < 0x7F;
                    if let Some(key) = keys::key_of(key, repeats).filter(|_| !is_typed) {
                        page.key(key);
                    }
                }
                sdl::MOUSEMOTION => {
                    let motion = unsafe { event.get::<sdl::MouseMotionEvent>() };
                    (mouse.x, mouse.y) = (motion.x as f32, motion.y as f32);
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
                    mouse.buttons = if is_down {
                        mouse.buttons | bit
                    } else {
                        mouse.buttons & !bit
                    };
                    page.pointer(mouse.input(if is_down { Phase::Down } else { Phase::Up }));
                }
                sdl::MOUSEWHEEL => {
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
                    let text = unsafe { event.get::<sdl::TextInputEvent>() };
                    let text = unsafe { CStr::from_ptr(text.text.as_ptr()) };
                    for char in text.to_string_lossy().chars() {
                        type_char(page, char);
                    }
                }
                sdl::USEREVENT => {
                    let wants = self.wants_keyboard.load(Ordering::Relaxed);
                    if wants != is_typing {
                        is_typing = wants;
                        unsafe {
                            match wants {
                                true => sdl::SDL_StartTextInput(),
                                false => sdl::SDL_StopTextInput(),
                            }
                        }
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
        });
    }
}
