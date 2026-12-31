mod app;

use crate::dl::{self, Ptr};
use serde_json::json;
use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_int, c_ulong};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};
use std::thread::JoinHandle;

type Reply = Box<dyn FnMut(&str) + Send>;
type Job = Box<dyn FnOnce(&Bus) + Send>;
type Filter = unsafe extern "C" fn(handle: Ptr, message: Ptr, context: Ptr) -> bool;
type CallFn = unsafe extern "C" fn(
    handle: Ptr,
    uri: *const c_char,
    payload: *const c_char,
    filter: Filter,
    context: Ptr,
    token: *mut c_ulong,
    error: *mut LsError,
) -> bool;

#[repr(C)]
struct LsError {
    code: c_int,
    message: *mut c_char,
    file: *const c_char,
    line: c_int,
    function: *const c_char,
    padding: Ptr,
    magic: c_ulong,
}

struct Lib {
    register: unsafe extern "C" fn(*const c_char, *mut Ptr, *mut LsError) -> bool,
    attach: unsafe extern "C" fn(Ptr, Ptr, *mut LsError) -> bool,
    call: CallFn,
    call_once: CallFn,
    cancel: unsafe extern "C" fn(Ptr, c_ulong, *mut LsError) -> bool,
    payload: unsafe extern "C" fn(Ptr) -> *const c_char,
    unregister: unsafe extern "C" fn(Ptr, *mut LsError) -> bool,
    error_init: unsafe extern "C" fn(*mut LsError) -> bool,
    error_free: unsafe extern "C" fn(*mut LsError),
    context_new: unsafe extern "C" fn() -> Ptr,
    loop_new: unsafe extern "C" fn(Ptr, c_int) -> Ptr,
    loop_run: unsafe extern "C" fn(Ptr),
    loop_quit: unsafe extern "C" fn(Ptr),
    invoke: unsafe extern "C" fn(Ptr, unsafe extern "C" fn(Ptr) -> c_int, Ptr),
}

impl Lib {
    fn load() -> Result<Self, String> {
        let luna = dl::open(&[c"libluna-service2.so.3", c"libluna-service2.so"])?;
        let glib = dl::open(&[c"libglib-2.0.so.0"])?;
        unsafe {
            Ok(Self {
                register: dl::function(luna, c"LSRegister")?,
                attach: dl::function(luna, c"LSGmainAttach")?,
                call: dl::function(luna, c"LSCall")?,
                call_once: dl::function(luna, c"LSCallOneReply")?,
                cancel: dl::function(luna, c"LSCallCancel")?,
                payload: dl::function(luna, c"LSMessageGetPayload")?,
                unregister: dl::function(luna, c"LSUnregister")?,
                error_init: dl::function(luna, c"LSErrorInit")?,
                error_free: dl::function(luna, c"LSErrorFree")?,
                context_new: dl::function(glib, c"g_main_context_new")?,
                loop_new: dl::function(glib, c"g_main_loop_new")?,
                loop_run: dl::function(glib, c"g_main_loop_run")?,
                loop_quit: dl::function(glib, c"g_main_loop_quit")?,
                invoke: dl::function(glib, c"g_main_context_invoke")?,
            })
        }
    }

    fn checked(&self, send: impl FnOnce(*mut LsError) -> bool) -> Result<(), String> {
        let mut error = LsError {
            code: 0,
            message: null_mut(),
            file: null(),
            line: 0,
            function: null(),
            padding: null_mut(),
            magic: 0,
        };
        unsafe { (self.error_init)(&mut error) };
        if send(&mut error) {
            return Ok(());
        }
        let text = match error.message.is_null() {
            true => format!("error {}", error.code),
            false => unsafe { CStr::from_ptr(error.message) }
                .to_string_lossy()
                .into_owned(),
        };
        unsafe { (self.error_free)(&mut error) };
        Err(text)
    }
}

struct Call {
    token: c_ulong,
    reply: Reply,
    is_subscription: bool,
}

pub struct Bus {
    lib: Lib,
    handle: Ptr,
    context: Ptr,
    main_loop: Ptr,
    jobs: Mutex<Vec<Job>>,
    calls: Mutex<HashMap<u32, Call>>,
    next: AtomicU32,
    thread: Mutex<Option<JoinHandle<()>>>,
}

// The handle is used on the bus's thread alone; glib's contexts and loops may be woken and quit from any.
unsafe impl Send for Bus {}
unsafe impl Sync for Bus {}

pub struct Subscription(Kind);

enum Kind {
    Bus(u32),
    App(app::Subscription),
}

static BUS: OnceLock<Result<Bus, String>> = OnceLock::new();

/// One to a process: `names` count the first time alone.
pub fn open(names: &[String]) -> Result<&'static Bus, &'static str> {
    BUS.get_or_init(|| Bus::open(names))
        .as_ref()
        .map_err(String::as_str)
}

/// The app's own registration, which needs the player's bus only where there is no helper library.
pub fn register_app(
    names: &[String],
    reply: impl FnMut(&str) + Send + 'static,
) -> Result<(), &'static str> {
    if app::takes(app::REGISTER_APP) {
        app::subscribe(app::REGISTER_APP, "{}", reply);
    } else {
        open(names)?.subscribe(app::REGISTER_APP, "{}", reply);
    }
    Ok(())
}

pub fn close() {
    let Some(Ok(bus)) = BUS.get() else {
        return;
    };
    let Some(thread) = bus.thread.lock().unwrap().take() else {
        return;
    };
    unsafe { (bus.lib.loop_quit)(bus.main_loop) };
    let _ = thread.join();
    let unregister = bus.lib.unregister;
    let _ = bus
        .lib
        .checked(|error| unsafe { unregister(bus.handle, error) });
}

fn bus() -> Option<&'static Bus> {
    BUS.get()?.as_ref().ok()
}

impl Bus {
    fn open(names: &[String]) -> Result<Self, String> {
        let lib = Lib::load()?;
        let mut handle = null_mut();
        let mut refusals = Vec::new();
        for name in names {
            let name = CString::new(name.as_str()).map_err(|e| e.to_string())?;
            let register = lib.register;
            match lib.checked(|error| unsafe { register(name.as_ptr(), &mut handle, error) }) {
                Ok(()) => break,
                Err(refusal) => refusals.push(refusal),
            }
        }
        if handle.is_null() {
            return Err(format!(
                "the bus refused every name: {}",
                refusals.join("; ")
            ));
        }
        let context = unsafe { (lib.context_new)() };
        let main_loop = unsafe { (lib.loop_new)(context, 0) };
        let attach = lib.attach;
        lib.checked(|error| unsafe { attach(handle, main_loop, error) })?;
        let (run, running) = (lib.loop_run, main_loop as usize);
        let thread = std::thread::Builder::new()
            .name("luna".into())
            .spawn(move || unsafe { run(running as Ptr) })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            lib,
            handle,
            context,
            main_loop,
            jobs: Mutex::default(),
            calls: Mutex::default(),
            next: AtomicU32::new(1),
            thread: Mutex::new(Some(thread)),
        })
    }

    pub fn call(&'static self, uri: &str, payload: &str, reply: impl FnMut(&str) + Send + 'static) {
        if app::takes(uri) {
            return app::call(uri, payload, reply);
        }
        self.send(uri, payload, false, Box::new(reply));
    }

    pub fn subscribe(
        &'static self,
        uri: &str,
        payload: &str,
        reply: impl FnMut(&str) + Send + 'static,
    ) -> Subscription {
        Subscription(match app::takes(uri) {
            true => Kind::App(app::subscribe(uri, payload, reply)),
            false => Kind::Bus(self.send(uri, payload, true, Box::new(reply))),
        })
    }

    pub fn cancel(&'static self, subscription: Subscription) {
        let id = match subscription.0 {
            Kind::Bus(id) => id,
            Kind::App(subscription) => return subscription.cancel(),
        };
        self.on_bus(move |bus| {
            let Some(call) = bus.calls.lock().unwrap().remove(&id) else {
                return;
            };
            let cancel = bus.lib.cancel;
            let _ = bus
                .lib
                .checked(|error| unsafe { cancel(bus.handle, call.token, error) });
        });
    }

    fn send(
        &'static self,
        uri: &str,
        payload: &str,
        is_subscription: bool,
        mut reply: Reply,
    ) -> u32 {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (Ok(uri), Ok(payload)) = (CString::new(uri), CString::new(payload)) else {
            reply(&failure("the call holds a NUL"));
            return id;
        };
        self.on_bus(move |bus| {
            let send = match is_subscription {
                true => bus.lib.call,
                false => bus.lib.call_once,
            };
            let mut token = 0;
            let sent = bus.lib.checked(|error| unsafe {
                let context = id as usize as Ptr;
                send(
                    bus.handle,
                    uri.as_ptr(),
                    payload.as_ptr(),
                    on_reply,
                    context,
                    &mut token,
                    error,
                )
            });
            match sent {
                Ok(()) => {
                    let call = Call {
                        token,
                        reply,
                        is_subscription,
                    };
                    bus.calls.lock().unwrap().insert(id, call);
                }
                Err(error) => reply(&failure(&error)),
            }
        });
        id
    }

    fn on_bus(&'static self, job: impl FnOnce(&Bus) + Send + 'static) {
        self.jobs.lock().unwrap().push(Box::new(job));
        unsafe { (self.lib.invoke)(self.context, run_jobs, null_mut()) };
    }
}

fn failure(text: &str) -> String {
    json!({ "returnValue": false, "errorCode": -1, "errorText": text }).to_string()
}

unsafe extern "C" fn run_jobs(_: Ptr) -> c_int {
    if let Some(bus) = bus() {
        let jobs = std::mem::take(&mut *bus.jobs.lock().unwrap());
        for job in jobs {
            job(bus);
        }
    }
    0
}

unsafe extern "C" fn on_reply(_: Ptr, message: Ptr, context: Ptr) -> bool {
    let Some(bus) = bus() else {
        return true;
    };
    let payload = unsafe { (bus.lib.payload)(message) };
    if payload.is_null() {
        return true;
    }
    let payload = unsafe { CStr::from_ptr(payload) }.to_string_lossy();
    let id = context as usize as u32;
    let mut calls = bus.calls.lock().unwrap();
    if let Some(call) = calls.get_mut(&id) {
        (call.reply)(&payload);
        if !call.is_subscription {
            calls.remove(&id);
        }
    }
    true
}
