fn main() {
    // Windows MSVC defaults to a 1 MB main-thread stack (vs 8 MB on macOS/Linux).
    // Reserve 8 MB on Windows MSVC so GPUI debug builds never run into Windows' tiny default stack.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg=/STACK:8388608");
    }
}
