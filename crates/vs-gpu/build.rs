//! Compiles the WGSL shaders to SPIR-V. It needs no outside tool, and a broken shader fails the build.

use std::error::Error;
use std::path::PathBuf;
use std::{env, fs};

use naga::back::spv;
use naga::valid::{Capabilities, ValidationFlags, Validator};

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo::rerun-if-changed=src/shaders");
    let out = PathBuf::from(env::var("OUT_DIR")?);
    for entry in fs::read_dir("src/shaders")? {
        let path = entry?.path();
        let name = path.file_name().unwrap_or_default();
        let source = fs::read_to_string(&path)?;
        let words = compile(&source).map_err(|e| format!("{}: {e}", path.display()))?;
        let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
        fs::write(out.join(name).with_extension("spv"), bytes)?;
    }
    Ok(())
}

fn compile(source: &str) -> Result<Vec<u32>, Box<dyn Error>> {
    let module = naga::front::wgsl::parse_str(source).map_err(|e| e.emit_to_string(source))?;
    let info = Validator::new(ValidationFlags::all(), Capabilities::IMMEDIATES)
        .validate(&module)
        .map_err(|e| e.emit_to_string(source))?;
    let options = spv::Options {
        lang_version: (1, 3),
        // Nothing that a card would have to be asked for first.
        capabilities: Some([spv::Capability::Shader].into_iter().collect()),
        ..spv::Options::default()
    };
    Ok(spv::write_vec(&module, &info, &options, None)?)
}
