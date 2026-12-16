use crate::jni::Listener;
use jni_sys::{JNIEnv, jobject};
use std::ffi::{CString, c_char, c_int, c_void};

#[link(name = "android")]
unsafe extern "C" {
    fn AAssetManager_fromJava(env: *mut JNIEnv, manager: jobject) -> *mut c_void;
    fn AAssetManager_open(manager: *mut c_void, name: *const c_char, mode: c_int) -> *mut c_void;
    fn AAsset_getBuffer(asset: *mut c_void) -> *const u8;
    fn AAsset_getLength64(asset: *mut c_void) -> i64;
    fn AAsset_close(asset: *mut c_void);
}

const MODE_BUFFER: c_int = 3;

/// The page's files, from a folder of the APK's assets or the app itself.
pub struct Assets {
    manager: *mut c_void,
    folder: String,
    app: Listener,
}

// Android lets any thread open assets.
unsafe impl Send for Assets {}
unsafe impl Sync for Assets {}

impl Assets {
    pub unsafe fn new(env: *mut JNIEnv, manager: jobject, folder: String, app: Listener) -> Self {
        unsafe {
            // Kept for good, as the native manager lasts as long as this one.
            let kept = ((**env).v1_6.NewGlobalRef)(env, manager);
            Self {
                manager: AAssetManager_fromJava(env, kept),
                folder,
                app,
            }
        }
    }

    fn open(&self, path: &str) -> Option<Vec<u8>> {
        let path = CString::new(format!("{}/{path}", self.folder)).ok()?;
        unsafe {
            let asset = AAssetManager_open(self.manager, path.as_ptr(), MODE_BUFFER);
            if asset.is_null() {
                return None;
            }
            let data = AAsset_getBuffer(asset);
            let size = AAsset_getLength64(asset) as usize;
            let file = (!data.is_null()).then(|| std::slice::from_raw_parts(data, size).to_vec());
            AAsset_close(asset);
            file
        }
    }
}

impl browser::Files for Assets {
    fn read(&self, path: &str) -> Option<Vec<u8>> {
        self.open(path).or_else(|| self.app.read(path))
    }
}
