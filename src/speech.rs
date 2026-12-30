//! Creates subtitles from what is said in the current video, and shows them while they grow.

use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use gpui::{App, AppContext as _, Context, Entity, Global, Task};
use karfunkel_core::speech::{self, Job, Progress, Request, Subtitles};

use crate::{
    language::{Text, tr},
    player::{Player, state::TrackKind},
    window::toast,
};

/// The name of the track.
pub const TITLE: Text = tr("Created on this computer");
/// How close the player may come to the end of the subtitles it has before it gets the newer ones, in seconds.
const AHEAD: f64 = 30.;

struct Current(Entity<Speech>);

impl Global for Current {}

/// The app's only one.
pub fn speech(cx: &App) -> &Entity<Speech> {
    &cx.global::<Current>().0
}

pub struct Speech {
    player: Player,
    /// What is spoken, as in `de`. Without it, it is recognised.
    pub language: Option<&'static str>,
    /// Into English.
    pub translate: bool,
    phase: Phase,
    /// The current one.
    video: Option<PathBuf>,
    /// The parts that are done, in seconds, and those of them that the player has already.
    done: Vec<(f64, f64)>,
    shown: Vec<(f64, f64)>,
    newest: Option<Subtitles>,
    /// Belongs to the download or the job. Dropping it ends what it waits for.
    task: Option<Task<()>>,
}

enum Phase {
    Idle,
    Downloading(Arc<AtomicBool>),
    Working(Job, f32),
}

/// What the page has to say.
pub enum Status {
    Idle,
    /// From 0 to 1.
    Downloading(f32),
    Working(f32),
}

impl Speech {
    pub fn init(player: Player, cx: &mut App) {
        let speech = cx.new(|cx| {
            cx.observe(player.entity(), |this: &mut Self, state, cx| {
                let video = state.read(cx).file();
                if video == this.video.as_deref() {
                    return;
                }
                this.video = video.map(Into::into);
                // The next one can be in another language.
                this.language = None;
                // Closing the video ends the work, but not the long download.
                if matches!(this.phase, Phase::Working(..)) {
                    this.end();
                }
                cx.notify();
            })
            .detach();
            Self {
                player,
                language: None,
                translate: false,
                phase: Phase::Idle,
                video: None,
                done: Vec::new(),
                shown: Vec::new(),
                newest: None,
                task: None,
            }
        });
        cx.set_global(Current(speech));
    }

    pub fn status(&self) -> Status {
        match &self.phase {
            Phase::Idle => Status::Idle,
            Phase::Downloading(_) => Status::Downloading(speech::downloaded()),
            Phase::Working(_, fraction) => Status::Working(*fraction),
        }
    }

    /// Whether the current video has something to listen to.
    pub fn possible(&self, cx: &App) -> bool {
        self.request(cx).is_some()
    }

    fn request(&self, cx: &App) -> Option<Request> {
        let state = self.player.state(cx);
        let video = state.file()?.to_owned();
        let sound = state.track(TrackKind::Audio).or_else(|| state.own_track(TrackKind::Audio))?;
        Some(Request {
            sound: sound.file.clone().map_or_else(|| video.clone(), PathBuf::from),
            stream: sound.stream?,
            video,
            duration: state.length()?,
            language: self.language.map(str::to_owned),
            translate: self.translate,
        })
    }

    /// Downloads the network, if it is not there yet, and begins.
    pub fn start(&mut self, cx: &mut Context<Self>) {
        self.stop(cx);
        if speech::has_model() {
            return self.work(cx);
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        let downloading = cx.background_spawn({
            let cancelled = cancelled.clone();
            async move { speech::download(&cancelled) }
        });
        self.phase = Phase::Downloading(cancelled);
        let video = self.video.clone();
        self.task = Some(cx.spawn(async move |this, cx| {
            // The number on screen goes up meanwhile.
            let _progress = cx.spawn({
                let this = this.clone();
                async move |cx| {
                    while this.update(cx, |_, cx| cx.notify()).is_ok() {
                        cx.background_executor().timer(Duration::from_millis(200)).await;
                    }
                }
            });
            let result = downloading.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(()) if this.video == video => this.work(cx),
                Ok(()) => this.stop(cx),
                Err(error) => {
                    log::warn!("speech: {error:#}");
                    this.fail(tr("The download did not work."), cx);
                }
            });
        }));
        cx.notify();
    }

    fn work(&mut self, cx: &mut Context<Self>) {
        let Some(request) = self.request(cx) else { return self.stop(cx) };
        let (sender, progress) = async_channel::unbounded();
        let job = Job::start(request, self.player.time(), move |step| drop(sender.try_send(step)));
        match job {
            Ok(job) => self.phase = Phase::Working(job, 0.),
            Err(error) => {
                log::error!("speech: {error:#}");
                return self.fail(tr("The subtitles could not be created."), cx);
            }
        }
        self.task = Some(cx.spawn(async move |this, cx| {
            let _following = cx.spawn({
                let this = this.clone();
                async move |cx| {
                    while this.update(cx, Self::follow).is_ok() {
                        cx.background_executor().timer(Duration::from_secs(1)).await;
                    }
                }
            });
            while let Ok(step) = progress.recv().await {
                if this.update(cx, |this, cx| this.progressed(step, cx)).is_err() {
                    break;
                }
            }
        }));
        cx.notify();
    }

    fn progressed(&mut self, step: Progress, cx: &mut Context<Self>) {
        match step {
            Progress::Running(fraction) => {
                if let Phase::Working(_, shown) = &mut self.phase {
                    *shown = fraction;
                }
            }
            Progress::Text(subtitles, done) => {
                (self.newest, self.done) = (Some(subtitles), done);
                self.follow(cx);
            }
            Progress::Done(subtitles) => {
                match subtitles {
                    Some(subtitles) => {
                        self.newest = Some(subtitles);
                        self.show(cx);
                        toast::info(tr("The subtitles are ready"), cx);
                    }
                    None => toast::show(tr("Nobody speaks in this video"), cx),
                }
                self.end();
            }
            // Whoever has dropped the job has cleaned up.
            Progress::Cancelled => {}
            Progress::Failed(error) => {
                log::error!("speech: {error}");
                self.fail(tr("The subtitles could not be created."), cx);
            }
        }
        cx.notify();
    }

    /// Tells the job where the player is, and gives the player newer subtitles before it runs out of them. Each time costs a new track, so not more often than that.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let Phase::Working(job, _) = &self.phase else { return };
        let time = self.player.time();
        job.follow(time);
        if runs_out(&self.shown, &self.done, time) {
            self.show(cx);
        }
    }

    /// Puts the newest subtitles in the place of the ones the player has. Whoever has chosen something else meanwhile keeps it.
    fn show(&mut self, cx: &mut Context<Self>) {
        let (Some(subtitles), Some(video)) = (self.newest.clone(), self.video.clone()) else { return };
        self.player.show_created(video, subtitles, self.shown.is_empty(), cx);
        self.shown.clone_from(&self.done);
    }

    fn fail(&mut self, message: Text, cx: &mut Context<Self>) {
        self.stop(cx);
        toast::show(message, cx);
    }

    /// Ends the download or the work. What is done stays.
    pub fn stop(&mut self, cx: &mut Context<Self>) {
        if self.done != self.shown {
            self.show(cx);
        }
        self.end();
        cx.notify();
    }

    fn end(&mut self) {
        if let Phase::Downloading(cancelled) = &self.phase {
            cancelled.store(true, Ordering::Relaxed);
        }
        self.phase = Phase::Idle;
        (self.task, self.newest) = (None, None);
        self.done.clear();
        self.shown.clear();
    }
}

/// Whether the player at `time` needs what is in `done` but not yet in `shown`.
fn runs_out(shown: &[(f64, f64)], done: &[(f64, f64)], time: f64) -> bool {
    let until =
        |parts: &[(f64, f64)]| parts.iter().find(|part| (part.0..part.1).contains(&time)).map_or(time, |part| part.1);
    until(shown) < time + AHEAD && until(done) > until(shown)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_subtitles_come_only_when_they_are_needed() {
        assert!(!runs_out(&[], &[], 10.));
        assert!(runs_out(&[], &[(5., 35.)], 10.), "the first ones");
        assert!(runs_out(&[(5., 35.)], &[(5., 60.)], 10.), "less than half a minute left");
        assert!(!runs_out(&[(5., 60.)], &[(5., 600.)], 10.), "enough for now");
        assert!(runs_out(&[(5., 60.)], &[(5., 600.)], 100.), "a jump");
        assert!(!runs_out(&[(5., 60.)], &[(5., 60.)], 59.), "nothing new");
        assert!(runs_out(&[(50., 100.)], &[(10., 40.), (50., 100.)], 20.), "a jump back");
    }
}
