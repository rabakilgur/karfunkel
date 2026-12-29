//! Running the bundled ffmpeg.

use std::process::Command;

/// An ffmpeg command that opens no console window and never waits for input.
pub fn command() -> Command {
    use std::{os::windows::process::CommandExt, process::Stdio};
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut command = Command::new(crate::paths::ffmpeg());
    command.args(["-hide_banner", "-nostdin"]).stdin(Stdio::null()).creation_flags(CREATE_NO_WINDOW);
    command
}

/// The first of `candidates` that can really encode on this machine, for example `["h264_nvenc", "h264_qsv", "h264_amf", "libx264"]`. Results are remembered.
pub fn working_encoder(candidates: &[&'static str]) -> Option<&'static str> {
    let _ = candidates;
    todo!("task C")
}
