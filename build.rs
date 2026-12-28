//! Puts the icon and the version into the `.exe` when building for Windows.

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
    fs::write(&script, resources(&path)).unwrap();
    match embed_resource::compile(&script, embed_resource::NONE) {
        embed_resource::CompilationResult::NotAttempted(why) => {
            println!("cargo:warning=The .exe gets no icon and version: {why}");
        }
        result => result.manifest_optional().unwrap(),
    }
}

fn resources(icon: &str) -> String {
    let version = env::var("CARGO_PKG_VERSION").unwrap();
    let numbers = version.replace('.', ",");
    format!(
        r#"1 ICON "{icon}"
1 VERSIONINFO
FILEVERSION {numbers},0
PRODUCTVERSION {numbers},0
FILEOS 0x40004
FILETYPE 1
{{
  BLOCK "StringFileInfo"
  {{
    BLOCK "040904b0"
    {{
      VALUE "CompanyName", "Nick Blokhin"
      VALUE "FileDescription", "Foldarion"
      VALUE "FileVersion", "{version}"
      VALUE "LegalCopyright", "Copyright (C) 2026 Nick Blokhin"
      VALUE "ProductName", "Foldarion"
      VALUE "ProductVersion", "{version}"
    }}
  }}
  BLOCK "VarFileInfo" {{ VALUE "Translation", 0x409, 1200 }}
}}
"#
    )
}
