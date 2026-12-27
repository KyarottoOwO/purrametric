//! For build scripts: gives a program or DLL what Windows shows about it.

use std::env;
use std::fs;
use std::path::Path;

const VERSION_BLOCK: &str = include_str!("../version.rc");

/// Compiles `resources`, a file beside the build script. It defines DESCRIPTION, FILE_NAME and
/// FILE_TYPE, includes `version.rc`, which comes from here, and may add an icon and a manifest.
/// Name the files it uses in `also`.
pub fn embed(resources: &str, also: &[&str]) {
    for file in [&[resources], also].concat() {
        println!("cargo:rerun-if-changed={file}");
    }
    let folder = part("OUT_DIR");
    let block = format!(
        "#define APP_VERSION \"{}\"\n#define APP_VERSION_NUMBERS {},{},{},0\n{VERSION_BLOCK}",
        part("CARGO_PKG_VERSION"),
        part("CARGO_PKG_VERSION_MAJOR"),
        part("CARGO_PKG_VERSION_MINOR"),
        part("CARGO_PKG_VERSION_PATCH"),
    );
    fs::write(Path::new(&folder).join("version.rc"), block).expect("cargo made this folder");
    let includes = embed_resource::ParamsIncludeDirs([&folder]);
    let is_program = Path::new("src/main.rs").exists();
    let result = if is_program {
        embed_resource::compile(resources, includes)
    } else {
        embed_resource::compile_for_cdylib(resources, includes)
    };
    result
        .manifest_required()
        .expect("the Windows SDK has a resource compiler");
}

fn part(name: &str) -> String {
    env::var(name).expect("cargo sets this")
}
