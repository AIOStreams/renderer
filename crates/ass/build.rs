use std::env;
use std::path::PathBuf;

/// `LIBASS_DIR` holds the static libass and the libraries it needs in `lib`, as the libs repo packages them, or a
/// shared `libass.so` that the app loads too. The TVs' come from `libass/prebuilt` without it.
fn main() {
    println!("cargo:rerun-if-env-changed=LIBASS_DIR");
    let dir = env::var_os("LIBASS_DIR").map(PathBuf::from).or_else(|| {
        let is_tv = env::var("CARGO_CFG_TARGET_OS").ok()? == "linux"
            && env::var("CARGO_CFG_TARGET_ARCH").ok()? == "arm";
        let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR")?).join("../../libass/prebuilt");
        is_tv.then(|| root.join("linux-arm"))
    });
    // Without one, only checking compiles.
    let Some(dir) = dir.filter(|dir| dir.exists()) else {
        return;
    };
    if dir.join("libass.so").exists() {
        println!("cargo:rustc-link-search=native={}", dir.display());
        println!("cargo:rustc-link-lib=dylib=ass");
        return;
    }
    println!(
        "cargo:rustc-link-search=native={}",
        dir.join("lib").display()
    );
    for lib in ["ass", "harfbuzz", "fribidi", "unibreak", "freetype", "z"] {
        println!("cargo:rustc-link-lib=static={lib}");
    }
}
