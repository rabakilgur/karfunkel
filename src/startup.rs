//! Start-up times and the log, both switched on by environment variables.

use std::{env, fs::File, io::Write, sync::Mutex};

use windows::Win32::{
    Foundation::FILETIME,
    System::{
        SystemInformation::GetSystemTimePreciseAsFileTime,
        Threading::{GetCurrentProcess, GetProcessTimes},
    },
};

/// With `KARFUNKEL_TRACE_STARTUP=1`, prints how long after the start of the process `step` was reached.
pub fn trace(step: &str) {
    if env::var_os("KARFUNKEL_TRACE_STARTUP").is_some() {
        println!("{:7.1} ms  {step}", process_age());
    }
}

fn process_age() -> f64 {
    let (mut created, mut ignored) = (FILETIME::default(), [FILETIME::default(); 3]);
    let [exit, kernel, user] = &mut ignored;
    // SAFETY: every pointer is a valid place for a time.
    let now = unsafe {
        let _ = GetProcessTimes(GetCurrentProcess(), &mut created, exit, kernel, user);
        GetSystemTimePreciseAsFileTime()
    };
    let ticks = |time: FILETIME| (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime);
    ticks(now).saturating_sub(ticks(created)) as f64 / 10_000.
}

/// With `KARFUNKEL_LOG=<file>`, writes everything the app, GPUI and mpv report to that file.
pub fn init_log() {
    let Some(path) = env::var_os("KARFUNKEL_LOG") else { return };
    match File::create(&path) {
        Ok(file) => {
            log::set_max_level(log::LevelFilter::Info);
            let _ = log::set_boxed_logger(Box::new(Logger(Mutex::new(file))));
            // A release build has no console to show a panic in.
            std::panic::set_hook(Box::new(|info| log::error!("{info}")));
        }
        Err(error) => eprintln!("could not write the log to {}: {error}", path.display()),
    }
}

struct Logger(Mutex<File>);

impl log::Log for Logger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Info
    }

    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            let mut file = self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let _ = writeln!(file, "{:9.1} {:5} {}: {}", process_age(), record.level(), record.target(), record.args());
        }
    }

    fn flush(&self) {}
}

/// Like `trace`, but only for the first call.
pub fn trace_once(step: &str) {
    static DONE: std::sync::Once = std::sync::Once::new();
    DONE.call_once(|| trace(step));
}
