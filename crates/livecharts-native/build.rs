//! liblvc's link settings: on macOS the dylib's install name is @rpath/liblvc.dylib (lvc.h, "Linking"), so a host
//! that links it finds it through its own rpath instead of the build directory.
fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-cdylib-link-arg=-Wl,-install_name,@rpath/liblvc.dylib");
    }
}
