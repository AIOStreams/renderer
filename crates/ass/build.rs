use std::env;
use std::path::{Path, PathBuf};

const LIBS: [&str; 5] = ["ass", "harfbuzz", "fribidi", "unibreak", "freetype"];

/// `LIBASS_DIR` holds the static libass and the libraries it needs in `lib`, as the libs repo packages them, or a
/// shared `libass.so` that the app loads too. The TVs' come from `libs/prebuilt` without it.
fn main() {
    let os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    // What links the renderer in links these from the libs' xcframeworks, whose simulator libraries hold two
    // architectures, which rustc can't read.
    if os == "ios" || os == "tvos" {
        for lib in LIBS {
            println!("cargo:rustc-link-lib=static:-bundle={lib}");
        }
        return;
    }
    println!("cargo:rerun-if-env-changed=LIBASS_DIR");
    let dir = env::var_os("LIBASS_DIR").map(PathBuf::from).or_else(|| {
        let is_tv = os == "linux" && env::var("CARGO_CFG_TARGET_ARCH").ok()? == "arm";
        let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR")?).join("../../libs/prebuilt");
        is_tv.then(|| root.join("linux-arm"))
    });
    // Without one, only checking compiles.
    let Some(dir) = dir.filter(|dir| dir.exists()) else {
        return;
    };
    if dir.join("libass.so").exists() {
        search(&dir);
        println!("cargo:rustc-link-lib=dylib=ass");
        return;
    }
    search(&dir.join("lib"));
    for lib in LIBS.iter().chain(&["z"]) {
        println!("cargo:rustc-link-lib=static={lib}");
    }
}

fn search(dir: &Path) {
    println!("cargo:rustc-link-search=native={}", dir.display());
}
