//! Cuts off the black bars that are part of a video.

use std::time::Duration;

use gpui::{Context, Task};
use karfunkel_core::bars::{self, Crop};

use super::PlayerWindow;
use crate::{
    player::state::{State, TrackKind},
    settings,
};

/// The crop only belongs to the current file, and mpv takes it back with the next one.
const PROPERTY: &str = "file-local-options/video-crop";
/// How long mpv gets to show a crop, and how often it is told again.
const PATIENCE: Duration = Duration::from_millis(400);
const TRIES: usize = 10;

/// The video that was searched for bars: which file since the start, and which stream in it.
type Video = (u64, i64);

#[derive(Default)]
pub struct Bars {
    video: Option<Video>,
    /// These end with their value.
    search: Option<Task<()>>,
    setting: Option<Task<()>>,
    cut: Option<Crop>,
}

fn shows(state: &State, crop: Crop) -> bool {
    let size = ["video-out-params/crop-w", "video-out-params/crop-h"].map(|name| state.number(name));
    size == [crop.width as f64, crop.height as f64]
}

impl PlayerWindow {
    /// Sets the crop or takes it back. mpv's output misses a change now and then, and only notices the next one, so this goes on until the picture is as it should be.
    fn set_crop(&mut self, crop: Crop, on: bool, cx: &Context<Self>) {
        // The same value again would be no change.
        let values =
            if on { [crop.loosened().to_string(), crop.to_string()] } else { ["0x0+0+0".into(), String::new()] };
        self.bars.setting = Some(cx.spawn(async move |this, cx| {
            for _ in 0..TRIES {
                let told = this.update(cx, |this, _| {
                    for value in &values {
                        this.player.set(PROPERTY, value.clone());
                    }
                });
                cx.background_executor().timer(PATIENCE).await;
                let done = this.update(cx, |this, cx| shows(this.player.state(cx), crop) == on);
                if told.is_err() || done.unwrap_or(true) {
                    return;
                }
            }
        }));
    }

    /// Searches each video for bars once, while that is wanted.
    pub(super) fn follow_bars(&mut self, cx: &mut Context<Self>) {
        let state = self.player.state(cx);
        let wanted = settings::get(cx).crop_bars && state.started && state.moves();
        let track = state.track(TrackKind::Video).filter(|track| wanted && !track.external);
        let found = track.and_then(|track| Some((track.stream?, state.file()?.to_owned(), state.length()?)));
        let video = found.as_ref().map(|(stream, ..)| (state.file_number, *stream));
        if video == self.bars.video {
            return;
        }
        let same_file = self.bars.video.is_some_and(|(file, _)| file == state.file_number);
        (self.bars.video, self.bars.search, self.bars.setting) = (video, None, None);
        // With another file, mpv has already taken it back.
        if let Some(crop) = self.bars.cut.take().filter(|_| same_file) {
            self.set_crop(crop, false, cx);
        }
        let Some((stream, file, length)) = found else { return };
        let (sender, crops) = async_channel::bounded(1);
        // The receiver goes with the task, which ends the search.
        let search = move || {
            let crop = bars::find(&file, stream, length, || sender.is_closed());
            let _ = sender.try_send(crop);
        };
        if let Err(error) = std::thread::Builder::new().name("bars".into()).spawn(search) {
            return log::warn!("bars: {error}");
        }
        self.bars.search = Some(cx.spawn(async move |this, cx| {
            let Ok(found) = crops.recv().await else { return };
            let Some(crop) = found else { return log::info!("bars: nothing to cut") };
            log::info!("bars: only {crop} of the video is used");
            let _ = this.update(cx, |this, cx| {
                this.bars.cut = Some(crop);
                this.set_crop(crop, true, cx);
            });
        }));
    }
}
