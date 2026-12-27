fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        // Required by WebView2LoaderStatic (`EventRegister`, `RegOpenKeyExW`, etc.) under MSVC.
        println!("cargo:rustc-link-lib=advapi32");
    }
}
