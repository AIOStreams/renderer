use jni_sys::{
    JNI_VERSION_1_6, JNIEnv, JavaVM, JavaVMAttachArgs, jbyteArray, jmethodID, jobject,
    jobjectArray, jstring, jvalue,
};
use std::ffi::CStr;
use std::ptr::null_mut;

/// Read as UTF-16, as JNI's own UTF-8 writes emoji in a way of its own.
pub unsafe fn text(env: *mut JNIEnv, s: jstring) -> String {
    if s.is_null() {
        return String::new();
    }
    unsafe {
        let f = &(**env).v1_6;
        let chars = (f.GetStringChars)(env, s, null_mut());
        let size = (f.GetStringLength)(env, s) as usize;
        let out = String::from_utf16_lossy(std::slice::from_raw_parts(chars, size));
        (f.ReleaseStringChars)(env, s, chars);
        out
    }
}

pub unsafe fn bytes(env: *mut JNIEnv, array: jbyteArray) -> Vec<u8> {
    unsafe {
        let f = &(**env).v1_6;
        let mut bytes = vec![0u8; (f.GetArrayLength)(env, array) as usize];
        (f.GetByteArrayRegion)(env, array, 0, bytes.len() as i32, bytes.as_mut_ptr().cast());
        bytes
    }
}

pub unsafe fn each<T>(
    env: *mut JNIEnv,
    array: jobjectArray,
    read: impl Fn(jobject) -> T,
) -> Vec<T> {
    unsafe {
        let f = &(**env).v1_6;
        (0..(f.GetArrayLength)(env, array))
            .map(|i| {
                let element = (f.GetObjectArrayElement)(env, array, i);
                let value = read(element);
                (f.DeleteLocalRef)(env, element);
                value
            })
            .collect()
    }
}

unsafe fn new_text(env: *mut JNIEnv, s: &str) -> jstring {
    let wide: Vec<u16> = s.encode_utf16().collect();
    unsafe { ((**env).v1_6.NewString)(env, wide.as_ptr(), wide.len() as i32) }
}

/// The Kotlin object that hears from the page.
pub struct Listener {
    vm: *mut JavaVM,
    object: jobject,
    pub on_message: jmethodID,
    pub on_link: jmethodID,
    pub on_field: jmethodID,
    pub on_keyboard: jmethodID,
    pub on_edit_menu: jmethodID,
    pub on_failed: jmethodID,
    pub on_pick_files: jmethodID,
    pub on_copy: jmethodID,
    pub on_paste: jmethodID,
    on_read: jmethodID,
}

unsafe impl Send for Listener {}

impl Listener {
    pub unsafe fn new(env: *mut JNIEnv, object: jobject) -> Self {
        unsafe {
            let f = &(**env).v1_6;
            let mut vm = null_mut();
            (f.GetJavaVM)(env, &mut vm);
            let class = (f.GetObjectClass)(env, object);
            let method = |name: &CStr, shape: &CStr| {
                (f.GetMethodID)(env, class, name.as_ptr(), shape.as_ptr())
            };
            Self {
                vm,
                on_message: method(c"onMessage", c"(Ljava/lang/String;)V"),
                on_link: method(c"onLink", c"(Ljava/lang/String;)V"),
                on_field: method(c"onField", c"(Ljava/lang/String;)V"),
                on_keyboard: method(c"onKeyboard", c"(Z)V"),
                on_edit_menu: method(c"onEditMenu", c"(Ljava/lang/String;)V"),
                on_failed: method(c"onFailed", c"(Ljava/lang/String;)V"),
                on_pick_files: method(c"onPickFiles", c"(Ljava/lang/String;Z)V"),
                on_copy: method(c"onCopy", c"(Ljava/lang/String;)V"),
                on_paste: method(c"onPaste", c"()V"),
                on_read: method(c"onRead", c"(Ljava/lang/String;)[B"),
                object: (f.NewGlobalRef)(env, object),
            }
        }
    }

    fn env(&self) -> *mut JNIEnv {
        let mut env = null_mut();
        unsafe {
            let vm = &(**self.vm).v1_4;
            if (vm.GetEnv)(self.vm, &mut env, JNI_VERSION_1_6) != 0 {
                // Without a name Android gives the thread one of its own.
                let mut about = JavaVMAttachArgs {
                    version: JNI_VERSION_1_6,
                    name: c"page".as_ptr().cast_mut(),
                    group: null_mut(),
                };
                (vm.AttachCurrentThreadAsDaemon)(self.vm, &mut env, (&raw mut about).cast());
            }
        }
        env.cast()
    }

    /// Calls a method that takes strings, then perhaps a boolean.
    pub fn call(&self, method: &jmethodID, strings: &[Option<&str>], flag: bool) {
        unsafe {
            let env = self.env();
            let f = &(**env).v1_6;
            (f.PushLocalFrame)(env, strings.len() as i32);
            let mut args: Vec<jvalue> = strings
                .iter()
                .map(|s| {
                    let Some(s) = s else {
                        return jvalue { l: null_mut() };
                    };
                    jvalue {
                        l: new_text(env, s),
                    }
                })
                .collect();
            args.push(jvalue { z: flag });
            (f.CallVoidMethodA)(env, self.object, *method, args.as_ptr());
            (f.PopLocalFrame)(env, null_mut());
        }
    }

    /// Asks the app for a file.
    pub fn read(&self, path: &str) -> Option<Vec<u8>> {
        unsafe {
            let env = self.env();
            let f = &(**env).v1_6;
            (f.PushLocalFrame)(env, 2);
            let args = [jvalue {
                l: new_text(env, path),
            }];
            let file = (f.CallObjectMethodA)(env, self.object, self.on_read, args.as_ptr());
            let bytes = (!file.is_null()).then(|| bytes(env, file));
            (f.PopLocalFrame)(env, null_mut());
            bytes
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let env = self.env();
        unsafe {
            ((**env).v1_6.DeleteGlobalRef)(env, self.object);
            // Android ends the process when an attached thread exits.
            ((**self.vm).v1_4.DetachCurrentThread)(self.vm);
        }
    }
}
