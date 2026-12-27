use std::env;

/// The icon and the version Windows shows. GPUI brings the manifest itself.
fn main() {
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=assets/app.ico");

    let part = |name: &str| env::var(name).expect("cargo sets this");
    let version = part("CARGO_PKG_VERSION");
    let numbers = format!(
        "{},{},{},0",
        part("CARGO_PKG_VERSION_MAJOR"),
        part("CARGO_PKG_VERSION_MINOR"),
        part("CARGO_PKG_VERSION_PATCH"),
    );
    let macros = [
        format!("APP_VERSION=\"{version}\""),
        format!("APP_VERSION_NUMBERS={numbers}"),
    ];
    embed_resource::compile("app.rc", macros)
        .manifest_required()
        .expect("the Windows SDK has a resource compiler");
}
