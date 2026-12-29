//! Embeds the icon and the version information. The application manifest comes from GPUI's `windows-manifest` feature.

use std::{env, fs, path::PathBuf};

fn main() {
    let icon = "assets/icon/karfunkel.ico";
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={icon}");

    let package = |name: &str| env::var(format!("CARGO_PKG_{name}")).unwrap();
    let icon = format!("{}/{icon}", env::var("CARGO_MANIFEST_DIR").unwrap().replace('\\', "/"));
    let version = package("VERSION");
    let numbers = ["VERSION_MAJOR", "VERSION_MINOR", "VERSION_PATCH"].map(package).join(",") + ",0";
    let description = package("DESCRIPTION");
    let license = package("LICENSE");
    // The icon's id must be 1: GPUI loads the window icon by it. Windows shows FileDescription as the app's name.
    let resources = format!(
        r#"#pragma code_page(65001)
1 ICON "{icon}"
1 VERSIONINFO
FILEVERSION {numbers}
PRODUCTVERSION {numbers}
FILEOS 0x40004
FILETYPE 0x1
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904B0"
        BEGIN
            VALUE "CompanyName", "Robin Uhl"
            VALUE "FileDescription", "Karfunkel"
            VALUE "FileVersion", "{version}"
            VALUE "InternalName", "karfunkel"
            VALUE "OriginalFilename", "karfunkel.exe"
            VALUE "ProductName", "Karfunkel"
            VALUE "ProductVersion", "{version}"
            VALUE "Comments", "{description}"
            VALUE "LegalCopyright", "© Robin Uhl. Licensed under {license}."
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x409, 1200
    END
END
"#
    );
    let script = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("karfunkel.rc");
    fs::write(&script, resources).unwrap();
    embed_resource::compile(script, embed_resource::NONE).manifest_required().unwrap();
}
