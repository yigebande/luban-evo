fn main() {
    // Proto 表头由 protox 在运行时动态读取（SchemaCatalog::load），本构建脚本不依赖 protobuf/ 下的文件。
    // 若不显式声明，Cargo 的默认规则是「包内任意文件变化都重跑 build.rs」，于是改一次 .proto
    // 就会白白触发一次 Rust 重新编译。这里把 build.rs 自身设为唯一输入。
    println!("cargo:rerun-if-changed=build.rs");

    // Windows MSVC defaults to a 1 MB main-thread stack (vs 8 MB on macOS/Linux).
    // Reserve 8 MB on Windows MSVC so GPUI debug builds never run into Windows' tiny default stack.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg=/STACK:8388608");
    }
}
