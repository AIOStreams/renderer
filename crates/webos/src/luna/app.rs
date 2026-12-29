//! The bus as the app itself, through LG's helper library, whose place on the bus goes by the app's id. In Developer
//! Mode the names a player registers can be refused by services that take calls from this one, and an app registers
//! for its relaunches as itself.
use crate::dl::{self, Ptr};
use std::cell::UnsafeCell;
use std::ffi::{CStr, CString, c_char, c_int, c_ulong};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

/// In Developer Mode, refused to the names the player registers on the bus.
const POWER: &str = "luna://com.webos.service.tvpower/";
/// Tells the app of its own launches, so only the app may call it.
pub(super) const REGISTER_APP: &str = "luna://com.webos.service.applicationmanager/registerApp";

type Reply = Box<dyn FnMut(&str) + Send>;

#[repr(C)]
struct Context {
    callback: unsafe extern "C" fn(Ptr, Ptr, Ptr) -> bool,
    user_data: Ptr,
    unknown: Ptr,
    multiple: c_int,
    public: c_int,
    token: c_ulong,
}

/// The library gives its callback the context's address, so that comes first. One that asks for a single answer is
/// freed with it, as SDL frees its own; a subscription's is kept, as an answer may be on its way while it ends.
#[repr(C)]
struct Call {
    context: UnsafeCell<Context>,
    is_subscription: bool,
    is_cancelled: AtomicBool,
    reply: Mutex<Option<Reply>>,
}

struct Lib {
    call: unsafe extern "C" fn(*const c_char, *const c_char, *mut Context) -> c_int,
    message: unsafe extern "C" fn(Ptr) -> *const c_char,
    unregister: unsafe extern "C" fn(*mut Context) -> c_int,
}

static LIB: OnceLock<Result<Lib, String>> = OnceLock::new();

fn lib() -> Option<&'static Lib> {
    let lib = LIB.get_or_init(|| {
        let library = dl::open(&[c"libhelpers.so.2", c"libhelpers.so"])?;
        unsafe {
            Ok(Lib {
                call: dl::function(library, c"HLunaServiceCall")?,
                message: dl::function(library, c"HLunaServiceMessage")?,
                unregister: dl::function(library, c"HUnregisterServiceCallback")?,
            })
        }
    });
    lib.as_ref()
        .inspect_err(|error| log::warn!("no helper library: {error}"))
        .ok()
}

pub(super) fn takes(uri: &str) -> bool {
    (uri.starts_with(POWER) || uri == REGISTER_APP) && lib().is_some()
}

pub(super) struct Subscription(Option<&'static Call>);

// Its reply is behind a lock, and the library alone uses the context.
unsafe impl Send for Subscription {}

impl Subscription {
    pub(super) fn cancel(self) {
        let Some(call) = self.0 else {
            return;
        };
        call.is_cancelled.store(true, Ordering::Release);
        call.reply.lock().unwrap().take();
        if let Some(lib) = lib() {
            unsafe { (lib.unregister)(call.context.get()) };
        }
    }
}

pub(super) fn call(uri: &str, payload: &str, reply: impl FnMut(&str) + Send + 'static) {
    send(uri, payload, false, Box::new(reply));
}

pub(super) fn subscribe(
    uri: &str,
    payload: &str,
    reply: impl FnMut(&str) + Send + 'static,
) -> Subscription {
    let call = send(uri, payload, true, Box::new(reply));
    Subscription(call.map(|call| unsafe { &*call }))
}

fn send(uri: &str, payload: &str, is_subscription: bool, mut reply: Reply) -> Option<*mut Call> {
    let (Some(lib), Ok(uri), Ok(payload)) = (lib(), CString::new(uri), CString::new(payload))
    else {
        reply(FAILURE);
        return None;
    };
    let call = Box::into_raw(Box::new(Call {
        context: UnsafeCell::new(Context {
            callback: on_reply,
            user_data: null_mut(),
            unknown: null_mut(),
            multiple: is_subscription.into(),
            public: 1,
            token: 0,
        }),
        is_subscription,
        is_cancelled: AtomicBool::new(false),
        reply: Mutex::new(Some(reply)),
    }));
    let sent = unsafe {
        let context = (*call).context.get();
        (*context).user_data = call.cast();
        (lib.call)(uri.as_ptr(), payload.as_ptr(), context) == 0
    };
    if !sent {
        let call = unsafe { Box::from_raw(call) };
        if let Some(mut reply) = call.reply.lock().unwrap().take() {
            reply(FAILURE);
        }
        return None;
    }
    // Not to be read here unless it is a subscription: its answer may have come already.
    Some(call)
}

const FAILURE: &str =
    r#"{"returnValue":false,"errorCode":-1,"errorText":"no answer from the helper library"}"#;

unsafe extern "C" fn on_reply(_: Ptr, message: Ptr, context: Ptr) -> bool {
    let Some(lib) = lib() else {
        return true;
    };
    let payload = unsafe { (lib.message)(message) };
    if context.is_null() {
        return true;
    }
    let payload = if payload.is_null() {
        FAILURE.into()
    } else {
        unsafe { CStr::from_ptr(payload) }.to_string_lossy()
    };
    let call = context.cast::<Call>();
    if !unsafe { (*call).is_subscription } {
        let call = unsafe { Box::from_raw(call) };
        if let Some(mut answer) = call.reply.lock().unwrap().take() {
            answer(&payload);
        }
        return true;
    }
    let call = unsafe { &*call };
    // Out of the lock while it runs, as it may cancel its own subscription.
    let reply = call.reply.lock().unwrap().take();
    if let Some(mut answer) = reply {
        answer(&payload);
        let mut reply = call.reply.lock().unwrap();
        if !call.is_cancelled.load(Ordering::Acquire) {
            *reply = Some(answer);
        }
    }
    true
}
