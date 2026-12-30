//! The page with the files that play one after the other.

use std::time::Duration;

use gpui::{
    AnyElement, App, Context, DragMoveEvent, Entity, ExternalPaths, FocusHandle, KeyDownEvent, Pixels, Render, Role,
    ScrollStrategy, SharedString, Stateful, StyleRefinement, Task, UniformListScrollHandle, Window, div, prelude::*,
    px, uniform_list,
};

use super::{BACK, Menu, Page, pick_files};
use crate::{
    icons,
    language::tr,
    player::Player,
    theme,
    widgets::{action_row, icon, link_row, note_row, panel, scroll_bar, separator},
};

/// The rows above the list, the line below them and the page's edges.
const ABOVE: f32 = BACK + 36. + 9. + 6.;
/// How close to an edge of the list a dragged entry has to be to scroll it, and how far it scrolls each time.
const EDGE: Pixels = px(24.);
const SCROLL: Pixels = px(6.);
const SCROLL_EVERY: Duration = Duration::from_millis(16);

/// Leads to the page.
pub fn menu_row(menu: &Menu, cx: &mut Context<Menu>) -> AnyElement {
    let playlist = &menu.player.state(cx).playlist;
    let current = playlist.iter().position(|entry| entry.current).map_or(0, |current| current + 1);
    let value = tr("{} of {}").with(&[&current, &playlist.len()]);
    link_row(
        icons::PLAYLIST,
        tr("Playlist"),
        tr("What plays one after the other. Here you can add files, remove them or change their order."),
        value,
        cx.listener(|menu, _, _, cx| {
            let playlist = Playlist::new(menu.player.clone(), cx);
            menu.push(move |menu, window, cx| page(&playlist, menu, window, cx), cx);
        }),
    )
    .into_any_element()
}

fn page(playlist: &Entity<Playlist>, menu: &Menu, window: &Window, cx: &mut Context<Menu>) -> Page {
    let room = menu.room(window, cx) - px(ABOVE);
    playlist.update(cx, |playlist, _| playlist.room = room.max(theme::ROW));
    Page::new(tr("Playlist")).row(playlist.clone())
}

struct Playlist {
    player: Player,
    /// How high the list may get.
    room: Pixels,
    scroll: UniformListScrollHandle,
    focus: FocusHandle,
    /// The entry the keyboard is at.
    selected: usize,
    /// Which way a dragged entry scrolls the list, and the task that does it.
    scrolling: Option<(Pixels, Task<()>)>,
}

/// An entry on its way to another place, and what follows the pointer.
#[derive(Clone)]
struct Dragged {
    index: usize,
    title: SharedString,
}

impl Render for Dragged {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().font_family(theme::FONT).text_size(px(14.)).line_height(px(20.)).text_color(theme::text()).child(
            panel(5., 0.9, false)
                .max_w(theme::POPOVER_WIDTH - px(24.))
                .px(px(10.))
                .py(px(7.))
                .child(div().truncate().child(self.title.clone())),
        )
    }
}

impl Playlist {
    fn new(player: Player, cx: &mut App) -> Entity<Self> {
        let selected = player.state(cx).playlist.iter().position(|entry| entry.current).unwrap_or(0);
        let scroll = UniformListScrollHandle::new();
        scroll.scroll_to_item(selected, ScrollStrategy::Center);
        let focus = cx.focus_handle().tab_stop(true);
        cx.new(|_| Self { player, room: theme::ROW, scroll, focus, selected, scrolling: None })
    }

    fn play(&self, index: usize, cx: &mut App) {
        let state = self.player.state(cx);
        if !state.playlist.get(index).is_some_and(|entry| entry.current) {
            self.player.command(&["playlist-play-index", &index.to_string()]);
            self.player.set_paused(false, cx);
        } else if !state.playing() {
            self.player.toggle_pause(cx);
        }
    }

    fn remove(&mut self, index: usize, cx: &mut Context<Self>) {
        self.player.command(&["playlist-remove", &index.to_string()]);
        // The entry that moves up takes its place, unless it was the last one.
        let last = self.player.state(cx).playlist.len().saturating_sub(2);
        self.selected = if index < self.selected { self.selected - 1 } else { self.selected }.min(last);
        cx.notify();
    }

    /// Gives an entry the place of another one.
    fn shift(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        if from != to {
            self.player.command(&["playlist-move", &from.to_string(), &target(from, to).to_string()]);
            self.select(to, cx);
        }
    }

    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        self.selected = index;
        self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let count = self.player.state(cx).playlist.len();
        let Some(last) = count.checked_sub(1) else { return };
        let (selected, moves) = (self.selected.min(last), event.keystroke.modifiers.alt);
        match &*event.keystroke.key {
            "up" if moves => self.shift(selected, selected.saturating_sub(1), cx),
            "down" if moves => self.shift(selected, (selected + 1).min(last), cx),
            // At the ends, the menu goes on to its other rows.
            "up" if selected > 0 => self.select(selected - 1, cx),
            "down" if selected < last => self.select(selected + 1, cx),
            "home" => self.select(0, cx),
            "end" => self.select(last, cx),
            "enter" | "space" if !event.is_held => self.play(selected, cx),
            "delete" => self.remove(selected, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// Goes on scrolling while an entry is held at an edge of the list.
    fn drag_move(&mut self, event: &DragMoveEvent<Dragged>, _: &mut Window, cx: &mut Context<Self>) {
        let (y, bounds) = (event.event.position.y, event.bounds);
        let step = match () {
            _ if y < bounds.top() + EDGE => SCROLL,
            _ if y > bounds.bottom() - EDGE => -SCROLL,
            _ => return self.scrolling = None,
        };
        if self.scrolling.as_ref().is_some_and(|(running, _)| *running == step) {
            return;
        }
        let task = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(SCROLL_EVERY).await;
                let goes_on = this.update(cx, |this, cx| {
                    let handle = this.scroll.0.borrow().base_handle.clone();
                    let mut offset = handle.offset();
                    offset.y = (offset.y + step).clamp(-handle.max_offset().y, px(0.));
                    handle.set_offset(offset);
                    cx.notify();
                    let dragged = cx.has_active_drag();
                    if !dragged && let Some((running, _)) = &mut this.scrolling {
                        // The next drag may start at the same edge.
                        *running = px(0.);
                    }
                    dragged
                });
                if !goes_on.unwrap_or(false) {
                    return;
                }
            }
        });
        self.scrolling = Some((step, task));
    }

    fn row(&self, index: usize, focused: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let entry = self.player.state(cx).playlist.get(index)?;
        let (title, current) = (SharedString::from(entry.name().to_owned()), entry.current);
        let accent = theme::accent(cx);
        let line = move |style: StyleRefinement, dragged: &Dragged, _: &mut Window, _: &mut App| {
            // Where the entry would go in.
            match dragged.index.cmp(&index) {
                std::cmp::Ordering::Less => style.border_b_2().border_color(accent),
                std::cmp::Ordering::Equal => style,
                std::cmp::Ordering::Greater => style.border_t_2().border_color(accent),
            }
        };
        let mark = icon(if current { icons::PLAY_OUTLINE } else { "" }, 14.).w(px(16.)).text_color(accent);
        let dragged = Dragged { index, title: title.clone() };
        let row: Stateful<_> = div()
            .id(index)
            .role(Role::MenuItemRadio)
            .aria_label(title.clone())
            .aria_toggled(current.into())
            .group("entry")
            .size_full()
            .pl(px(10.))
            .pr(px(4.))
            .rounded(px(5.))
            .flex()
            .items_center()
            .gap(px(10.))
            .hover(|style| style.bg(theme::hover()))
            .when(focused && index == self.selected, |row| row.bg(theme::hover()))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.selected = index;
                this.play(index, cx);
            }))
            .on_drag(dragged, |dragged, _, _, cx| cx.new(|_| dragged.clone()))
            .drag_over(line)
            .on_drop(cx.listener(move |this, dragged: &Dragged, _, cx| this.shift(dragged.index, index, cx)));
        let remove = div()
            .id("remove")
            .role(Role::Button)
            .aria_label(tr("Remove"))
            .flex_none()
            .size(px(28.))
            .rounded(px(5.))
            .flex()
            .items_center()
            .justify_center()
            .invisible()
            .group_hover("entry", |style| style.visible())
            .hover(|style| style.bg(theme::hover()))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.remove(index, cx);
            }))
            .child(icon(icons::CLOSE, 10.));
        let row = row.child(mark).child(div().flex_1().min_w_0().truncate().child(title)).child(remove);
        // The list ignores margins.
        Some(div().w_full().h(theme::ROW).px(px(4.)).child(row).into_any_element())
    }
}

/// Where `playlist-move` has to put an entry so that it ends up at `to`: mpv counts as if the entry were still at its old place.
fn target(from: usize, to: usize) -> usize {
    if from < to { to + 1 } else { to }
}

impl Render for Playlist {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.player.state(cx).playlist.len();
        let focused = self.focus.is_focused(window) && window.last_input_was_keyboard();
        let height = (theme::ROW * count as f32).min(self.room);
        let rows = cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
            range.filter_map(|index| this.row(index, focused, cx)).collect()
        });
        let add = action_row(
            icons::PLUS,
            tr("Add files…"),
            cx.listener(|this, _, _, cx| {
                let player = this.player.clone();
                pick_files(move |files, cx| player.add(files, cx), cx);
            }),
        );
        div()
            .id("playlist-page")
            .drag_over::<ExternalPaths>(|style, _, _, _| style.bg(theme::hover()))
            .on_drop(cx.listener(|this, files: &ExternalPaths, _, cx| {
                let files = files.paths().iter().map(|file| file.to_string_lossy().into_owned()).collect();
                this.player.add(files, cx);
            }))
            .flex()
            .flex_col()
            .child(add)
            .child(separator())
            .when(count == 0, |page| page.child(note_row(tr("The playlist is empty"))))
            .child(
                div()
                    .id("playlist")
                    .role(Role::Menu)
                    .aria_label(tr("Playlist"))
                    .track_focus(&self.focus)
                    .on_key_down(cx.listener(Self::key_down))
                    .on_drag_move(cx.listener(Self::drag_move))
                    .relative()
                    .h(height)
                    .child(uniform_list("entries", count, rows).size_full().track_scroll(&self.scroll))
                    .child(scroll_bar(&self.scroll.0.borrow().base_handle)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::target;

    #[test]
    fn entries_end_up_where_they_are_dropped() {
        // What mpv does: it takes the entry out and puts it in front of the one that was at `to`.
        let moved = |from: usize, to: usize| {
            let mut entries: Vec<_> = (0..5).collect();
            let entry = entries.remove(from);
            let to = target(from, to);
            entries.insert(if from < to { to - 1 } else { to }, entry);
            entries.iter().position(|other| *other == from).unwrap()
        };
        for from in 0..5 {
            for to in 0..5 {
                assert_eq!(moved(from, to), to, "{from} to {to}");
            }
        }
    }
}
