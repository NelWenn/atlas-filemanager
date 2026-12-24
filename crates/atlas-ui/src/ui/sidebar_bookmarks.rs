//! Insertion lanes move references; the center of an existing folder transfers files.
use crate::app::App;
use crate::ui::drag_hover::{
    drag_hover_recorder_with_drop, DragHoverCommand, DragHoverDropCommand, DragHoverId,
    DragHoverKind,
};
use crate::ui::icons::{icon, AtlasIcon};
use crate::ui::root::DraggedFiles;
use crate::ui::sidebar_ink::{RowIcon, RowInk, ICON, ICON_GAP};
use crate::ui::sidebar_rows::{
    bookmark_id, is_sidebar_drop_allowed, Rows, ROW_GAP, ROW_HEIGHT, ROW_INSET, ROW_RADIUS,
    ROW_TEXT,
};
use crate::ui::{kit, rem_px};
use gpui::{div, prelude::*, px, Context, Entity, IntoElement, RenderOnce, SharedString, Window};
use gpui_component::{h_flex, v_flex, ElementExt};
use std::path::PathBuf;
use std::time::{Duration, Instant};

#[derive(Clone)]
struct BookmarkPresence {
    name: String,
    path: PathBuf,
    index: usize,
    entered: Option<Instant>,
    closing: Option<Instant>,
}

#[derive(Default)]
struct BookmarkPresenceState {
    initialized: bool,
    entries: Vec<BookmarkPresence>,
}

impl BookmarkPresenceState {
    fn sync(
        &mut self,
        items: &[(String, PathBuf)],
        now: Instant,
        instant: bool,
    ) -> Vec<BookmarkPresence> {
        for entry in &mut self.entries {
            if !items.iter().any(|(_, path)| *path == entry.path) {
                entry.closing.get_or_insert(now);
            }
        }
        self.entries.retain(|entry| {
            entry.closing.is_none_or(|at| {
                !instant && now.saturating_duration_since(at) < Duration::from_millis(240)
            })
        });
        for (index, (name, path)) in items.iter().enumerate() {
            if let Some(entry) = self.entries.iter_mut().find(|entry| entry.path == *path) {
                entry.index = index;
                entry.name.clone_from(name);
                entry.closing = None;
            } else {
                self.entries.push(BookmarkPresence {
                    name: name.clone(),
                    path: path.clone(),
                    index,
                    entered: (self.initialized && !instant).then_some(now),
                    closing: None,
                });
            }
        }
        self.initialized = true;
        let mut entries = self.entries.clone();
        entries.sort_by_key(|entry| (entry.index, entry.closing.is_none()));
        entries
    }
}

#[derive(IntoElement)]
pub(crate) struct BookmarkCollection {
    pub items: Vec<(String, PathBuf)>,
    pub rows: Rows,
    /// The raised one, which has to be known before any of them is built.
    pub active: Option<usize>,
}

impl RenderOnce for BookmarkCollection {
    fn render(self, window: &mut Window, cx: &mut gpui::App) -> impl IntoElement {
        let Self {
            items,
            rows,
            active,
        } = self;
        let profile = rows.app.read(cx).state.profiles.active().name.clone();
        let state = window.use_keyed_state(
            SharedString::from(format!("bookmark-presence-{profile}")),
            cx,
            |_, _| BookmarkPresenceState::default(),
        );
        let now = Instant::now();
        let instant = cx.reduce_motion();
        let entries = state.update(cx, |state, _| state.sync(&items, now, instant));
        let mut list = v_flex().w_full();
        let mut animating = false;
        for entry in entries {
            let id = bookmark_id(&profile, &entry.path);
            let row = if entry.closing.is_none() {
                rows.bookmark(
                    entry.index,
                    entry.name,
                    &entry.path,
                    &profile,
                    active == Some(entry.index),
                    cx,
                )
            } else {
                // Retained exits carry no click, drag or drop handlers.
                let ink = rows.style.ink;
                let t = entry.closing.map_or(1.0, |at| {
                    now.saturating_duration_since(at).as_secs_f32() / 0.12
                });
                h_flex()
                    .h(rem_px(ROW_HEIGHT))
                    .px(rem_px(ROW_INSET))
                    .opacity(1.0 - crate::ui::motion::ease_out_quart(t))
                    .child(
                        RowInk::new(
                            entry.name,
                            RowIcon::Theme(AtlasIcon::Folder, ink.muted),
                            ink.fg,
                            rows.style.windows_theme,
                        )
                        .into_element(),
                    )
                    .into_any_element()
            };
            let live = entry.closing.is_none();
            // The air below a row comes and goes with it.
            let row = div().w_full().pb(rem_px(ROW_GAP)).child(row);
            let mut body = crate::ui::reveal::DisclosureBody::new(id, live, row);
            if entry.entered.is_some() {
                body = body.animate_entry();
            }
            let lane = live.then(|| insertion_lane(entry.index, &rows, cx));
            list = list.child(div().relative().w_full().child(body).children(lane));
            animating |= !live
                || entry.entered.is_some_and(|at| {
                    now.saturating_duration_since(at) < Duration::from_millis(240)
                });
        }
        if !items.is_empty() {
            let lane = insertion_lane(items.len(), &rows, cx);
            list = list.child(div().relative().w_full().child(lane));
        }
        if animating && !instant {
            list = list.child(
                gpui::canvas(
                    |_, _, _| {},
                    |_, _, window, _| window.request_animation_frame(),
                )
                .size(px(0.0)),
            );
        }
        list
    }
}

#[derive(Clone)]
pub(crate) struct BookmarkDrag {
    pub path: PathBuf,
    pub profile: String,
    pub label: String,
}

impl gpui::Render for BookmarkDrag {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ink = kit::ink(cx);
        h_flex()
            .h(rem_px(ROW_HEIGHT))
            .px(rem_px(ROW_INSET))
            .gap(rem_px(ICON_GAP))
            .rounded(rem_px(ROW_RADIUS))
            .bg(ink.raised)
            .shadow(kit::pill_shadow(ink.dark))
            .opacity(0.92)
            .text_size(rem_px(ROW_TEXT))
            .text_color(ink.fg)
            .child(icon(AtlasIcon::Folder, ICON, ink.accent))
            .child(self.label.clone())
    }
}

/// Boundary uses the original order, before removing dragged references.
pub(crate) fn insert_references(
    bookmarks: &mut Vec<atlas_model::profiles::Bookmark>,
    paths: &[PathBuf],
    boundary: usize,
) {
    let boundary = boundary.min(bookmarks.len());
    let mut seen = std::collections::HashSet::new();
    let paths: Vec<_> = paths
        .iter()
        .filter(|path| seen.insert((*path).clone()))
        .collect();
    let before = bookmarks
        .iter()
        .take(boundary)
        .filter(|b| paths.contains(&&b.path))
        .count();
    let mut insertion = boundary - before;
    let mut moved = Vec::new();
    for path in paths {
        if let Some(index) = bookmarks.iter().position(|b| &b.path == path) {
            moved.push(bookmarks.remove(index));
        } else {
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string());
            moved.push(atlas_model::profiles::Bookmark::new(name, path.clone()));
        }
    }
    insertion = insertion.min(bookmarks.len());
    bookmarks.splice(insertion..insertion, moved);
}

impl App {
    pub(crate) fn bookmark_removal_at(&self, position: gpui::Point<gpui::Pixels>) -> bool {
        self.sidebar_scroll_region
            .as_ref()
            .is_some_and(|(bounds, _)| position.x > bounds.right() + gpui::px(24.0))
            && !self.modal_overlay_active()
    }

    pub(crate) fn remove_bookmark_reference(
        &mut self,
        drag: &BookmarkDrag,
        position: gpui::Point<gpui::Pixels>,
    ) {
        if self.state.profiles.active().name == drag.profile && self.bookmark_removal_at(position) {
            let bookmarks = &mut self.state.profiles.active_mut().bookmarks;
            let before = bookmarks.len();
            bookmarks.retain(|bookmark| bookmark.path != drag.path);
            if bookmarks.len() != before {
                self.mark_drag_committed();
                atlas_core::util::config::save_profiles(&self.state.profiles);
                self.toast_info(rust_i18n::t!("sidebar_bookmark_removed").into_owned());
            }
        }
        self.drag_hover_external_left();
    }

    pub(crate) fn insert_bookmark_paths(&mut self, paths: Vec<PathBuf>, boundary: usize) {
        let directories: Vec<_> = paths.iter().filter(|path| path.is_dir()).cloned().collect();
        if directories.len() != paths.len() {
            self.toast_error(rust_i18n::t!("sidebar_bookmark_folders_only").into_owned());
        }
        if directories.is_empty() {
            return;
        }
        insert_references(
            &mut self.state.profiles.active_mut().bookmarks,
            &directories,
            boundary,
        );
        atlas_core::util::config::save_profiles(&self.state.profiles);
    }
}

/// Straddles the air above row `index`. It takes no room, so nothing moves under the
/// pointer while a folder is carried from one place to another.
fn insertion_lane(index: usize, rows: &Rows, cx: &gpui::App) -> impl IntoElement {
    const REACH: f32 = 5.0;
    let insert = DragHoverDropCommand::InsertBookmarks(index);
    let targeted = matches!(
        rows.app.read(cx).active_drag_hover_drop_command(),
        Some(DragHoverDropCommand::InsertBookmarks(at)) if at == index
    );
    let files = |app: &Entity<App>| {
        let (app, insert) = (app.clone(), insert.clone());
        move |paths: &[PathBuf], internal: bool, window: &mut Window, cx: &mut gpui::App| {
            if is_sidebar_drop_allowed(&app, window.mouse_position(), cx) {
                app.update(cx, |app, cx| {
                    app.execute_drag_hover_drop_command(insert.clone(), paths.to_vec(), internal);
                    cx.notify();
                });
            }
        }
    };
    let (internal, external, reorder) = (files(&rows.app), files(&rows.app), rows.app.clone());
    let id = format!("bookmark-insertion-{index}");
    div()
        .id(SharedString::from(id.clone()))
        .absolute()
        .top(rem_px(-REACH - ROW_GAP * 0.5))
        .left_0()
        .right_0()
        .h(rem_px(REACH * 2.0))
        .flex()
        .flex_col()
        .justify_center()
        .px(rem_px(ROW_INSET))
        .when(targeted, |lane| {
            lane.child(
                div()
                    .h(px(2.0))
                    .w_full()
                    .rounded_full()
                    .bg(rows.style.ink.accent),
            )
        })
        .on_prepaint_child(drag_hover_recorder_with_drop(
            DragHoverId::Sidebar(id),
            DragHoverKind::Nav,
            DragHoverCommand::Process(crate::input::action::Action::CloseOverlays),
            insert,
            &rows.app,
        ))
        .on_drop::<DraggedFiles>(move |drag, window, cx| internal(&drag.paths, true, window, cx))
        .on_drop::<gpui::ExternalPaths>(move |paths, window, cx| {
            external(paths.paths(), false, window, cx);
        })
        .on_drop::<BookmarkDrag>(move |drag, window, cx| {
            if !is_sidebar_drop_allowed(&reorder, window.mouse_position(), cx) {
                return;
            }
            reorder.update(cx, |app, cx| {
                if app.state.profiles.active().name != drag.profile {
                    return;
                }
                app.mark_drag_committed();
                insert_references(
                    &mut app.state.profiles.active_mut().bookmarks,
                    std::slice::from_ref(&drag.path),
                    index,
                );
                atlas_core::util::config::save_profiles(&app.state.profiles);
                cx.notify();
            });
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use atlas_model::profiles::Bookmark;

    fn bookmarks() -> Vec<Bookmark> {
        ["a", "b", "c"]
            .into_iter()
            .map(|path| Bookmark::new(format!("Custom {path}"), path.into()))
            .collect()
    }

    #[test]
    fn reorder_uses_the_original_boundary_and_preserves_custom_names() {
        let mut items = bookmarks();
        insert_references(&mut items, &["a".into()], 3);
        assert_eq!(
            items
                .iter()
                .map(|b| b.path.to_str().unwrap())
                .collect::<Vec<_>>(),
            ["b", "c", "a"]
        );
        assert_eq!(items[2].name, "Custom a");
        insert_references(&mut items, &["a".into()], 0);
        assert_eq!(items[0].path, PathBuf::from("a"));
        assert_eq!(items.len(), 3);
    }

    #[test]
    fn batch_insertion_deduplicates_and_keeps_the_incoming_order() {
        let mut items = bookmarks();
        insert_references(&mut items, &["b".into(), "new".into(), "b".into()], 1);
        assert_eq!(
            items
                .iter()
                .map(|b| b.path.to_str().unwrap())
                .collect::<Vec<_>>(),
            ["a", "b", "new", "c"]
        );
        assert_eq!(items[1].name, "Custom b");
        insert_references(&mut items, &["last".into()], usize::MAX);
        assert_eq!(items.last().unwrap().path, PathBuf::from("last"));
    }

    #[test]
    fn dropping_at_own_boundary_does_not_change_order_or_metadata() {
        let mut items = bookmarks();
        let before: Vec<_> = items
            .iter()
            .map(|b| (b.name.clone(), b.path.clone()))
            .collect();
        insert_references(&mut items, &["b".into()], 2);
        assert_eq!(
            before,
            items
                .iter()
                .map(|b| (b.name.clone(), b.path.clone()))
                .collect::<Vec<_>>()
        );
    }
}
