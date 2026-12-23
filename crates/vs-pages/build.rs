fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    // The files of Chromium lie beside the program.
    if std::env::var_os("CARGO_FEATURE_CHROMIUM").is_some() {
        println!("cargo::rustc-link-arg-bins=-Wl,-rpath,$ORIGIN");
    }
}
