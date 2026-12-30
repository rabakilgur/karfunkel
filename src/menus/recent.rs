//! What a right click on a recent video offers.

use gpui::{Context, Entity, Window};

use super::{Menu, Page};
use crate::{icons, language::tr, widgets::action_row, window::Recent};

pub fn recent(
    videos: Entity<Recent>,
    path: String,
) -> impl Fn(&mut Menu, &mut Window, &mut Context<Menu>) -> Page + 'static {
    move |_, _, cx| {
        let remove = |path: Option<String>| {
            let videos = videos.clone();
            cx.listener(move |menu: &mut Menu, _, _, cx| {
                videos.update(cx, |videos, cx| videos.remove(path.as_deref(), cx));
                menu.close(cx);
            })
        };
        Page::new(tr("Recent videos"))
            .row(action_row(icons::MINUS, tr("Remove from the list"), remove(Some(path.clone()))))
            .row(action_row(icons::DELETE, tr("Remove all"), remove(None)))
    }
}
