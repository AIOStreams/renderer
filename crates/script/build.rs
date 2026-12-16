use std::env;
use std::path::PathBuf;

/// `SCRIPT_LIB_DIR` holds the library behind `script.h`. Android's comes from `v8/prebuilt` without it.
fn main() {
    println!("cargo:rerun-if-env-changed=SCRIPT_LIB_DIR");
    let is_android = env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "android");
    let dir = env::var_os("SCRIPT_LIB_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            let abi = match env::var("CARGO_CFG_TARGET_ARCH").ok()?.as_str() {
                "aarch64" => "arm64-v8a",
                "arm" => "armeabi-v7a",
                "x86_64" => "x86_64",
                _ => return None,
            };
            let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR")?).join("../../v8/prebuilt");
            is_android.then(|| root.join(abi))
        });
    // Without one, only checking compiles.
    if let Some(dir) = dir {
        println!("cargo:rustc-link-search=native={}", dir.display());
        println!("cargo:rustc-link-lib=script");
    }
}
