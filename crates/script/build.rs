use std::env;
use std::path::PathBuf;

/// `SCRIPT_LIB_DIR` holds the library behind `script.h`. Android's and the TVs' come from `v8/prebuilt` without it.
fn main() {
    println!("cargo:rerun-if-env-changed=SCRIPT_LIB_DIR");
    let os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let dir = env::var_os("SCRIPT_LIB_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            let folder = match (
                os.as_str(),
                env::var("CARGO_CFG_TARGET_ARCH").ok()?.as_str(),
            ) {
                ("android", "aarch64") => "arm64-v8a",
                ("android", "arm") => "armeabi-v7a",
                ("android", "x86_64") => "x86_64",
                ("linux", "arm") => "linux-arm",
                _ => return None,
            };
            let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR")?).join("../../v8/prebuilt");
            Some(root.join(folder)).filter(|dir| os == "android" || dir.exists())
        });
    // Without one, only checking compiles.
    if let Some(dir) = dir {
        println!("cargo:rustc-link-search=native={}", dir.display());
        println!("cargo:rustc-link-lib=script");
    }
}
