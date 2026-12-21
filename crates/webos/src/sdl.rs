use std::ffi::{CStr, c_char, c_int, c_void};

pub type Window = *mut c_void;
pub type Context = *mut c_void;

pub const INIT_VIDEO: u32 = 0x20;
pub const WINDOW_FULLSCREEN: u32 = 0x1;
pub const WINDOW_OPENGL: u32 = 0x2;
pub const WINDOWPOS_UNDEFINED: c_int = 0x1FFF_0000;

pub const GL_RED_SIZE: c_int = 0;
pub const GL_GREEN_SIZE: c_int = 1;
pub const GL_BLUE_SIZE: c_int = 2;
pub const GL_ALPHA_SIZE: c_int = 3;
pub const GL_DEPTH_SIZE: c_int = 6;
pub const GL_STENCIL_SIZE: c_int = 7;
pub const GL_CONTEXT_MAJOR_VERSION: c_int = 17;
pub const GL_CONTEXT_MINOR_VERSION: c_int = 18;
pub const GL_CONTEXT_PROFILE_MASK: c_int = 21;
pub const GL_CONTEXT_PROFILE_ES: c_int = 4;

pub const QUIT: u32 = 0x100;
pub const KEYDOWN: u32 = 0x300;
pub const KEYUP: u32 = 0x301;
pub const TEXTINPUT: u32 = 0x303;
pub const MOUSEMOTION: u32 = 0x400;
pub const MOUSEBUTTONDOWN: u32 = 0x401;
pub const MOUSEBUTTONUP: u32 = 0x402;
pub const MOUSEWHEEL: u32 = 0x403;
pub const USEREVENT: u32 = 0x8000;

#[repr(C)]
pub struct DisplayMode {
    pub format: u32,
    pub w: c_int,
    pub h: c_int,
    pub refresh_rate: c_int,
    pub driver_data: *mut c_void,
}

#[repr(C, align(8))]
pub struct Event {
    pub kind: u32,
    rest: [u8; 52],
}

impl Event {
    pub fn new(kind: u32) -> Self {
        Self {
            kind,
            rest: [0; 52],
        }
    }

    /// As the struct of its kind, which starts with the same fields.
    pub unsafe fn get<T>(&self) -> &T {
        unsafe { &*(self as *const Self).cast() }
    }

    /// LG's own SDL puts a field of its own before the key's state, which `sdl2-compat` on newer TVs doesn't.
    pub fn key(&self, is_lgs: bool) -> KeyboardEvent {
        let rest = &self.rest[if is_lgs { 4 } else { 0 }..];
        let int =
            |at: usize| i32::from_ne_bytes([rest[at], rest[at + 1], rest[at + 2], rest[at + 3]]);
        KeyboardEvent {
            kind: self.kind,
            repeat: rest[9],
            scancode: int(12),
            sym: int(16),
        }
    }

    /// And one before a text's characters.
    pub fn text(&self, is_lgs: bool) -> &CStr {
        CStr::from_bytes_until_nul(&self.rest[if is_lgs { 12 } else { 8 }..]).unwrap_or_default()
    }
}

pub struct KeyboardEvent {
    pub kind: u32,
    pub repeat: u8,
    pub scancode: i32,
    pub sym: i32,
}

#[repr(C)]
#[derive(Default)]
pub struct Version {
    pub major: u8,
    pub minor: u8,
    pub patch: u8,
}

#[repr(C)]
pub struct MouseMotionEvent {
    pub kind: u32,
    pub timestamp: u32,
    pub window: u32,
    pub which: u32,
    pub state: u32,
    pub x: i32,
    pub y: i32,
    pub x_moved: i32,
    pub y_moved: i32,
}

#[repr(C)]
pub struct MouseButtonEvent {
    pub kind: u32,
    pub timestamp: u32,
    pub window: u32,
    pub which: u32,
    pub button: u8,
    pub state: u8,
    pub clicks: u8,
    padding: u8,
    pub x: i32,
    pub y: i32,
}

#[repr(C)]
pub struct MouseWheelEvent {
    pub kind: u32,
    pub timestamp: u32,
    pub window: u32,
    pub which: u32,
    pub x: i32,
    pub y: i32,
    pub direction: u32,
}

#[link(name = "SDL2")]
unsafe extern "C" {
    pub fn SDL_SetHint(name: *const c_char, value: *const c_char) -> c_int;
    pub fn SDL_Init(flags: u32) -> c_int;
    pub fn SDL_Quit();
    pub fn SDL_GetVersion(version: *mut Version);
    pub fn SDL_GetError() -> *const c_char;
    pub fn SDL_GL_SetAttribute(attribute: c_int, value: c_int) -> c_int;
    pub fn SDL_GetCurrentDisplayMode(display: c_int, mode: *mut DisplayMode) -> c_int;
    pub fn SDL_CreateWindow(
        title: *const c_char,
        x: c_int,
        y: c_int,
        w: c_int,
        h: c_int,
        flags: u32,
    ) -> Window;
    pub fn SDL_DestroyWindow(window: Window);
    pub fn SDL_GL_CreateContext(window: Window) -> Context;
    pub fn SDL_GL_DeleteContext(context: Context);
    pub fn SDL_GL_MakeCurrent(window: Window, context: Context) -> c_int;
    pub fn SDL_GL_SetSwapInterval(interval: c_int) -> c_int;
    pub fn SDL_GL_SwapWindow(window: Window);
    pub fn SDL_GL_GetProcAddress(name: *const c_char) -> *mut c_void;
    pub fn SDL_WaitEvent(event: *mut Event) -> c_int;
    pub fn SDL_WaitEventTimeout(event: *mut Event, timeout: c_int) -> c_int;
    pub fn SDL_HasScreenKeyboardSupport() -> c_int;
    pub fn SDL_IsScreenKeyboardShown(window: Window) -> c_int;
    pub fn SDL_PushEvent(event: *mut Event) -> c_int;
    pub fn SDL_StartTextInput();
    pub fn SDL_StopTextInput();
}

pub fn error() -> String {
    unsafe { CStr::from_ptr(SDL_GetError()) }
        .to_string_lossy()
        .into_owned()
}

/// LG's SDL 2.0.14 asks Wayland for the keyboard globals, then dispatches once.
/// A pending event can satisfy that dispatch before the seat and text model
/// arrive. Wait for the registry replies inside SDL_StartTextInput only.
///
/// # Safety
/// Run on the SDL event thread with the video subsystem initialized. No
/// other thread may dispatch SDL's Wayland events or unload SDL here.
pub unsafe fn start_text_input() {
    let mut version = Version::default();
    unsafe { SDL_GetVersion(&mut version) };
    if (version.major, version.minor, version.patch) == (2, 0, 14)
        && let Some((slot, dispatch, roundtrip)) = unsafe { keyboard_dispatch() }
    {
        unsafe {
            // The slot belongs to this process. Restore it before pumping events again.
            slot.write(roundtrip);
            SDL_StartTextInput();
            slot.write(dispatch);
        }
    } else {
        unsafe { SDL_StartTextInput() };
    }
}

type Address = *mut c_void;

/// On LG's SDL these are writable function pointers with the same ABI:
/// int (*)(struct wl_display *). Leave other backends and overrides alone.
unsafe fn keyboard_dispatch() -> Option<(*mut Address, Address, Address)> {
    let symbol = |name: &CStr| unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
    if symbol(c"WebOSShowScreenKeyboard").is_null() {
        return None;
    }
    let slot = symbol(c"WAYLAND_wl_display_dispatch").cast::<Address>();
    let wait = symbol(c"WAYLAND_wl_display_roundtrip").cast::<Address>();
    if slot.is_null() || wait.is_null() {
        return None;
    }
    let dispatch = unsafe { slot.read() };
    let roundtrip = unsafe { wait.read() };
    let matches = |address: Address, name: &CStr| unsafe {
        let mut info = std::mem::zeroed();
        !address.is_null()
            && libc::dladdr(address, &mut info) != 0
            && !info.dli_sname.is_null()
            && CStr::from_ptr(info.dli_sname) == name
    };
    (matches(dispatch, c"wl_display_dispatch") && matches(roundtrip, c"wl_display_roundtrip"))
        .then_some((slot, dispatch, roundtrip))
}
