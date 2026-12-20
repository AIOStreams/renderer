#![cfg(target_os = "android")]
//! What `Renderer.kt` calls, and the calls back into it.
mod assets;
mod jni;
mod logcat;

use assets::Assets;
use browser::{
    App, Field, Handle, Hole, Key, Phase, Picked, Pointer, PointerInput, PointerKind, Setup, Shape,
    Wheel, Window,
};
use egl::Egl;
use jni::{Listener, bytes, each, text};
use jni_sys::{JNIEnv, jboolean, jfloat, jint, jlong, jobject, jobjectArray, jstring};
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[link(name = "android")]
unsafe extern "C" {
    fn ANativeWindow_fromSurface(env: *mut JNIEnv, surface: jobject) -> *mut c_void;
    fn ANativeWindow_release(window: *mut c_void);
}

unsafe fn release(window: *mut c_void) {
    unsafe { ANativeWindow_release(window) };
}

impl App for Listener {
    fn on_message(&self, text: &str) {
        self.call(&self.on_message, &[Some(text)], false);
    }

    fn on_link(&self, url: &str) {
        self.call(&self.on_link, &[Some(url)], false);
    }

    fn on_field(&self, field: Option<Field<'_>>, shows_keyboard: bool) {
        let (kind, text) = field.map_or((None, None), |f| (Some(f.kind), Some(f.text)));
        self.call(&self.on_field, &[kind, text], shows_keyboard);
    }

    fn on_failed(&self, reason: &str) {
        self.call(&self.on_failed, &[Some(reason)], false);
    }

    fn on_pick_files(&self, multiple: bool) -> bool {
        self.call(&self.on_pick_files, &[], multiple);
        true
    }
}

#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
unsafe extern "system" fn Java_io_github_aiostreams_renderer_Renderer_start(
    env: *mut JNIEnv,
    this: jobject,
    assets: jobject,
    folder: jstring,
    width: jint,
    height: jint,
    scale: jfloat,
    address: jstring,
    start_script: jstring,
    port: jstring,
    user_agent: jstring,
    language: jstring,
    cache: jstring,
    data: jstring,
    is_see_through: jboolean,
    pointer: jint,
) -> jlong {
    logcat::start();
    let handle = unsafe {
        browser::start(Setup {
            files: Arc::new(Assets::new(
                env,
                assets,
                text(env, folder),
                Listener::new(env, this),
            )),
            app: Box::new(Listener::new(env, this)),
            screen: Box::new(Egl::new(std::ptr::null_mut(), Some(release))),
            shape: Shape {
                size: (width as u32, height as u32),
                scale,
                insets: [0.0; 4],
            },
            pointer: match pointer {
                1 => Pointer::Coarse,
                2 => Pointer::Fine,
                _ => Pointer::None,
            },
            address: text(env, address),
            start_script: text(env, start_script),
            port: text(env, port),
            user_agent: text(env, user_agent),
            language: text(env, language),
            cache: PathBuf::from(text(env, cache)),
            picture_cache_bytes: 256 << 20,
            subtitle_cache_mb: 0,
            data: PathBuf::from(text(env, data)),
            is_see_through,
            flags: flags(),
        })
    };
    Box::into_raw(Box::new(handle)) as jlong
}

fn flags() -> String {
    #[cfg(feature = "inspect")]
    return std::fs::read_to_string("/data/local/tmp/renderer-flags").unwrap_or_default();
    #[cfg(not(feature = "inspect"))]
    String::new()
}

/// `handle` is what `start` returned, until `stop` is given it.
unsafe fn page<'a>(handle: jlong) -> &'a Handle {
    unsafe { &*(handle as *const Handle) }
}

#[unsafe(no_mangle)]
unsafe extern "system" fn Java_io_github_aiostreams_renderer_Renderer_attach(
    env: *mut JNIEnv,
    _: jobject,
    handle: jlong,
    surface: jobject,
    refresh_rate: jfloat,
) {
    let native = unsafe { ANativeWindow_fromSurface(env, surface) };
    unsafe { page(handle) }.attach(Window {
        native,
        refresh_rate,
    });
}

#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
unsafe extern "system" fn Java_io_github_aiostreams_renderer_Renderer_resize(
    _: *mut JNIEnv,
    _: jobject,
    handle: jlong,
    width: jint,
    height: jint,
    scale: jfloat,
    top: jfloat,
    right: jfloat,
    bottom: jfloat,
    left: jfloat,
) {
    let shape = Shape {
        size: (width as u32, height as u32),
        scale,
        insets: [top, right, bottom, left],
    };
    unsafe { page(handle).resize(shape) };
}

#[unsafe(no_mangle)]
unsafe extern "system" fn Java_io_github_aiostreams_renderer_Renderer_detach(
    _: *mut JNIEnv,
    _: jobject,
    handle: jlong,
) {
    unsafe { page(handle).detach() };
}

#[unsafe(no_mangle)]
unsafe extern "system" fn Java_io_github_aiostreams_renderer_Renderer_key(
    env: *mut JNIEnv,
    _: jobject,
    handle: jlong,
    name: jstring,
    code: jint,
    is_down: jboolean,
    repeats: jint,
) {
    let key = Key {
        name: unsafe { text(env, name) },
        code: code as u32,
        is_down,
        repeats: repeats as u32,
    };
    unsafe { page(handle).key(key) };
}

/// `kind` and `phase` count from 0 in the order of [`PointerKind`] and [`Phase`].
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
unsafe extern "system" fn Java_io_github_aiostreams_renderer_Renderer_pointer(
    _: *mut JNIEnv,
    _: jobject,
    handle: jlong,
    id: jint,
    kind: jint,
    phase: jint,
    x: jfloat,
    y: jfloat,
    buttons: jint,
    age: jint,
) {
    let kind = match kind {
        1 => PointerKind::Touch,
        2 => PointerKind::Pen,
        _ => PointerKind::Mouse,
    };
    let phase = match phase {
        0 => Phase::Down,
        1 => Phase::Move,
        2 => Phase::Up,
        3 => Phase::Cancel,
        _ => Phase::Leave,
    };
    let input = PointerInput {
        id: id as u32,
        kind,
        phase,
        x,
        y,
        buttons: buttons as u32,
        at: Instant::now() - Duration::from_millis(age.max(0) as u64),
    };
    unsafe { page(handle).pointer(input) };
}

#[unsafe(no_mangle)]
unsafe extern "system" fn Java_io_github_aiostreams_renderer_Renderer_wheel(
    _: *mut JNIEnv,
    _: jobject,
    handle: jlong,
    x: jfloat,
    y: jfloat,
    dx: jfloat,
    dy: jfloat,
) {
    unsafe { page(handle).wheel(Wheel { x, y, dx, dy }) };
}

#[unsafe(no_mangle)]
unsafe extern "system" fn Java_io_github_aiostreams_renderer_Renderer_post(
    env: *mut JNIEnv,
    _: jobject,
    handle: jlong,
    message: jstring,
) {
    unsafe { page(handle).post(text(env, message)) };
}

/// Without a width there is no hole.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
unsafe extern "system" fn Java_io_github_aiostreams_renderer_Renderer_cut(
    _: *mut JNIEnv,
    _: jobject,
    handle: jlong,
    left: jfloat,
    top: jfloat,
    width: jfloat,
    height: jfloat,
    top_radius: jfloat,
    bottom_radius: jfloat,
) {
    let hole = Hole {
        left,
        top,
        width,
        height,
        radii: [top_radius, top_radius, bottom_radius, bottom_radius],
    };
    unsafe { page(handle).cut((width > 0.0).then_some(hole)) };
}

#[unsafe(no_mangle)]
unsafe extern "system" fn Java_io_github_aiostreams_renderer_Renderer_type(
    env: *mut JNIEnv,
    _: jobject,
    handle: jlong,
    value: jstring,
) {
    unsafe { page(handle).type_text(text(env, value)) };
}

#[unsafe(no_mangle)]
unsafe extern "system" fn Java_io_github_aiostreams_renderer_Renderer_picked(
    env: *mut JNIEnv,
    _: jobject,
    handle: jlong,
    names: jobjectArray,
    kinds: jobjectArray,
    contents: jobjectArray,
) {
    let files = unsafe {
        let names = each(env, names, |s| text(env, s));
        let kinds = each(env, kinds, |s| text(env, s));
        let contents = each(env, contents, |b| bytes(env, b));
        names
            .into_iter()
            .zip(kinds)
            .zip(contents)
            .map(|((name, kind), bytes)| Picked { name, kind, bytes })
            .collect()
    };
    unsafe { page(handle).picked(files) };
}

#[unsafe(no_mangle)]
unsafe extern "system" fn Java_io_github_aiostreams_renderer_Renderer_stop(
    _: *mut JNIEnv,
    _: jobject,
    handle: jlong,
) {
    unsafe { Box::from_raw(handle as *mut Handle) }.stop();
}
