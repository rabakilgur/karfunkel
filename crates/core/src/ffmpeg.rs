//! Running the bundled ffmpeg.

use std::{
    collections::HashMap,
    io,
    os::windows::{io::AsRawHandle, process::CommandExt},
    process::{Child, Command, Stdio},
    sync::{LazyLock, Mutex},
};

use windows::Win32::{
    Foundation::HANDLE,
    System::{
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
        },
        Threading::{BELOW_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW},
    },
};

/// Ends its processes when the app ends, however that happens.
struct Job(HANDLE);

// SAFETY: a job handle may be used from any thread.
unsafe impl Send for Job {}
// SAFETY: as above.
unsafe impl Sync for Job {}

static JOB: LazyLock<windows::core::Result<Job>> = LazyLock::new(|| {
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // SAFETY: the structure matches the information class. The handle stays open until Windows closes it with the app.
    unsafe {
        let job = CreateJobObjectW(None, None)?;
        SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of_val(&limits) as u32,
        )?;
        Ok(Job(job))
    }
});

/// An ffmpeg command that opens no console window, never waits for input and leaves playback the processor.
pub fn command() -> Command {
    let mut command = Command::new(crate::paths::ffmpeg());
    command
        .args(["-hide_banner", "-nostdin"])
        .stdin(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW.0 | BELOW_NORMAL_PRIORITY_CLASS.0);
    command
}

/// Starts a command whose process cannot outlive the app.
pub fn spawn(command: &mut Command) -> io::Result<Child> {
    let job = JOB.as_ref().map_err(|error| io::Error::other(error.clone()))?;
    let mut child = command.spawn()?;
    // SAFETY: both handles are open.
    if let Err(error) = unsafe { AssignProcessToJobObject(job.0, HANDLE(child.as_raw_handle())) } {
        let _ = child.kill();
        return Err(io::Error::other(error));
    }
    Ok(child)
}

/// The first of `candidates` that can really encode on this machine, for example `["h264_nvenc", "h264_qsv", "h264_amf", "libx264"]`. The first call for an encoder takes a moment; results are remembered.
pub fn working_encoder(candidates: &[&'static str]) -> Option<&'static str> {
    static KNOWN: LazyLock<Mutex<HashMap<&'static str, bool>>> = LazyLock::new(Mutex::default);
    candidates.iter().copied().find(|encoder| {
        let mut known = KNOWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        *known.entry(*encoder).or_insert_with(|| encodes(encoder))
    })
}

fn encodes(encoder: &str) -> bool {
    let mut command = command();
    // Hardware encoders refuse very small frames.
    command
        .args(["-v", "error", "-f", "lavfi", "-i", "color=s=640x360:r=30", "-frames:v", "2", "-pix_fmt", "yuv420p"])
        .args(["-c:v", encoder, "-f", "null", "-"])
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    spawn(&mut command).and_then(|mut child| child.wait()).is_ok_and(|status| status.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_an_encoder_that_works() {
        assert_eq!(working_encoder(&["no_such_encoder", "libx264"]), Some("libx264"));
        assert_eq!(working_encoder(&["no_such_encoder"]), None);
    }
}
