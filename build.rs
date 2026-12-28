//! Puts the icon into the `.exe` when building for Windows.

use std::path::Path;
use std::{env, fs};

fn main() {
    let icon = Path::new(&env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("assets/icon/icon.ico");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", icon.display());

    // Resource compilers disagree on what a path is relative to, so the script
    // with the full one is written here. GPUI looks for the window icon under
    // the number 1; Explorer shows the first icon there is.
    let script = Path::new(&env::var_os("OUT_DIR").unwrap()).join("foldarion.rc");
    let path = icon.display().to_string().replace('\\', "\\\\");
    fs::write(&script, format!("1 ICON \"{path}\"\n")).unwrap();
    match embed_resource::compile(&script, embed_resource::NONE) {
        embed_resource::CompilationResult::NotAttempted(why) => {
            println!("cargo:warning=The .exe gets no icon: {why}");
        }
        result => result.manifest_optional().unwrap(),
    }
}
