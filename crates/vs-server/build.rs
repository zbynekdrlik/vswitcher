//! The page is a part of the program (`src/page.rs`), so a new page needs a new program.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var_os("CARGO_FEATURE_UI").is_some() {
        println!("cargo:rerun-if-changed=../vs-ui/dist");
    }
}
