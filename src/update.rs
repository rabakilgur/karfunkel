//! Updates the app: looks for a newer version, downloads its setup and starts it once the app has ended.

use std::{path::PathBuf, process::Command, sync::OnceLock, time::Duration};

use gpui::{AnyElement, App, Context, Entity, Global, Task, div, prelude::*};
use karfunkel_core::{
    transcode,
    update::{self, RELEASES, Update},
};
use windows::{
    Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW},
    core::{HSTRING, w},
};

use crate::{
    language::{Text, tr},
    player::Player,
    widgets::push_button,
};

/// The setup to start at the end.
static SETUP: OnceLock<PathBuf> = OnceLock::new();

struct Current(Entity<Updates>);

impl Global for Current {}

/// The app's only one.
pub fn updates(cx: &App) -> &Entity<Updates> {
    &cx.global::<Current>().0
}

pub struct Updates {
    phase: Phase,
    task: Option<Task<()>>,
}

#[derive(Clone)]
enum Phase {
    Looking,
    Newest,
    Found(Update),
    Downloading(Update),
    Closing,
    /// What to do about it, and the update if it was found.
    Failed(Text, Option<Update>),
}

pub fn init(cx: &mut App) {
    let updates = cx.new(|_| Updates { phase: Phase::Newest, task: None });
    cx.set_global(Current(updates));
}

/// Starts the setup, if the user wants to update. It replaces the program, so this is the last thing the app does.
pub fn finish() {
    let Some(setup) = SETUP.get() else { return };
    // Only its progress shows. It starts the new version itself.
    let args = ["/SILENT", "/NORESTART"];
    if let Err(error) = Command::new(setup).args(args).current_dir(std::env::temp_dir()).spawn() {
        log::error!("{}: {error}", setup.display());
        let text = HSTRING::from(tr("The update could not start: {}\n\n{} has the setup.").with(&[&error, &RELEASES]));
        // SAFETY: both texts outlive the call, and there is no window left to belong to.
        unsafe { MessageBoxW(None, &text, w!("Karfunkel"), MB_ICONERROR) };
    }
}

impl Updates {
    /// Whether there is a newer version.
    pub fn found(&self) -> bool {
        matches!(self.phase, Phase::Found(_) | Phase::Failed(_, Some(_)))
    }

    /// Asks GitHub for a newer version.
    pub fn look(&mut self, cx: &mut Context<Self>) {
        if matches!(self.phase, Phase::Downloading(_) | Phase::Closing) {
            return;
        }
        if !self.found() {
            self.phase = Phase::Looking;
        }
        cx.notify();
        let looking = cx.background_spawn(async { update::check() });
        self.task = Some(cx.spawn(async move |updates, cx| {
            let phase = match looking.await {
                Ok(Some(update)) => Phase::Found(update),
                Ok(None) => Phase::Newest,
                Err(error) => {
                    log::warn!("update: {error:#}");
                    Phase::Failed(tr("Could not look for a newer version."), None)
                }
            };
            let _ = updates.update(cx, |updates, cx| updates.enter(phase, cx));
        }));
    }

    /// Downloads the update, closes the app and lets the setup do the rest.
    fn install(&mut self, update: Update, player: Player, cx: &mut Context<Self>) {
        self.enter(Phase::Downloading(update.clone()), cx);
        let downloading = cx.background_spawn({
            let update = update.clone();
            async move { update.download() }
        });
        self.task = Some(cx.spawn(async move |updates, cx| {
            // The number on screen goes up meanwhile.
            let _progress = cx.spawn({
                let updates = updates.clone();
                async move |cx| {
                    while updates.update(cx, |_, cx| cx.notify()).is_ok() {
                        cx.background_executor().timer(Duration::from_millis(200)).await;
                    }
                }
            });
            let phase = match downloading.await {
                // The setup ends the app in every window.
                Ok(_) if transcode::converting() => {
                    Phase::Failed(tr("A file is still being converted. Try again when it is done."), Some(update))
                }
                Ok(setup) => {
                    let _ = SETUP.set(setup);
                    Phase::Closing
                }
                Err(error) => {
                    log::warn!("update: {error:#}");
                    Phase::Failed(tr("The download did not work."), Some(update))
                }
            };
            let _ = updates.update(cx, |updates, cx| {
                if matches!(phase, Phase::Closing) {
                    player.quit(cx);
                }
                updates.enter(phase, cx);
            });
        }));
    }

    fn enter(&mut self, phase: Phase, cx: &mut Context<Self>) {
        self.phase = phase;
        cx.notify();
    }

    /// What the settings say about updates, and the button for the next step.
    pub fn describe(&self, player: &Player, cx: &App) -> (String, AnyElement) {
        let hint = match &self.phase {
            Phase::Looking => tr("Looking for a newer version…").into(),
            Phase::Newest => tr("This is the newest version").into(),
            Phase::Found(update) => tr("Version {} is available").with(&[&update.version]),
            Phase::Downloading(update) => tr("Downloading… {} %").with(&[&(update.progress() * 100.).round()]),
            Phase::Closing => tr("Installing…").into(),
            Phase::Failed(message, _) => (*message).into(),
        };
        let button = match self.phase.clone() {
            Phase::Found(update) | Phase::Failed(_, Some(update)) => {
                let player = player.clone();
                let installed = update::installed();
                let label = if installed { tr("Update to {}") } else { tr("Get {}") }.with(&[&update.version]);
                push_button(label, true, cx).on_click(move |_, _, cx| {
                    if !installed {
                        return cx.open_url(&format!("{RELEASES}/latest"));
                    }
                    updates(cx).clone().update(cx, |updates, cx| updates.install(update.clone(), player.clone(), cx));
                })
            }
            Phase::Failed(_, None) => push_button(tr("Try again"), false, cx)
                .on_click(|_, _, cx| updates(cx).clone().update(cx, Updates::look)),
            _ => return (hint, div().into_any_element()),
        };
        (hint, button.into_any_element())
    }
}
