//! Where the bundled files and the settings live.

use std::{env, path::PathBuf, sync::LazyLock};

/// The workspace, when running from a build directory.
const WORKSPACE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

static INSTALLED: LazyLock<Option<PathBuf>> = LazyLock::new(|| {
    let directory = env::current_exe().ok()?.parent()?.to_path_buf();
    directory.join("libmpv-2.dll").exists().then_some(directory)
});

/// The directory with `libmpv-2.dll` and `ffmpeg.exe`: next to the program, or `runtime` in the workspace during development.
pub fn runtime_dir() -> PathBuf {
    INSTALLED.clone().unwrap_or_else(|| PathBuf::from(WORKSPACE).join("runtime"))
}

pub fn ffmpeg() -> PathBuf {
    runtime_dir().join("ffmpeg.exe")
}

/// The directory with the bundled upscaling shaders.
pub fn shader_dir() -> PathBuf {
    match &*INSTALLED {
        Some(directory) => directory.join("shaders"),
        None => PathBuf::from(WORKSPACE).join("assets").join("shaders"),
    }
}

/// `%APPDATA%\Karfunkel`. Also mpv's configuration directory, so `mpv.conf`, `input.conf` and `scripts` work there.
pub fn config_dir() -> PathBuf {
    env::var_os("APPDATA").map_or_else(env::temp_dir, PathBuf::from).join("Karfunkel")
}
