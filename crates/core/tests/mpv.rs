//! The binding with the bundled mpv.

use std::{
    thread,
    time::{Duration, Instant},
};

use karfunkel_core::{
    mpv::{self, Event, Mpv},
    paths,
};

#[test]
fn several_threads_may_wait_for_events() {
    mpv::load(&paths::runtime_dir()).unwrap();
    let mpv = Mpv::new(&[("vo", "null"), ("idle", "yes"), ("config", "no")]).unwrap();
    mpv.request_log("trace").unwrap();
    let end = Instant::now() + Duration::from_secs(1);
    thread::scope(|scope| {
        for _ in 0..3 {
            scope.spawn(|| {
                while Instant::now() < end {
                    if let Event::Log { level, .. } = mpv.wait_event(0.01) {
                        assert!(!level.is_empty());
                    }
                }
            });
        }
        while Instant::now() < end {
            mpv.command(&["loadfile", "av://lavfi:testsrc2=d=1"]).unwrap();
            thread::sleep(Duration::from_millis(5));
        }
    });
}
