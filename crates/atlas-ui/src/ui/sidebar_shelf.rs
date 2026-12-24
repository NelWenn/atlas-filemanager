//! The shelf: files set down in the sidebar while the user walks to where they belong.
//! It takes no room until a file is dragged or something lies on it.

use crate::app::folder_counts::is_network_path;
use crate::app::App as AtlasApp;
use crate::ui::drag_hover::DragHoverDropCommand;
use crate::ui::humanize::folder_name;
use crate::ui::icons::{file_type_icon, icon, AtlasIcon};
use crate::ui::kit;
use crate::ui::motion::MotionFeedbackExt as _;
use crate::ui::rem_px;
use crate::ui::root::DraggedFiles;
use crate::ui::sidebar_collection::{ReferenceCollection, ReferenceItem};
use crate::ui::sidebar_ink::{RowIcon, RowInk};
use crate::ui::sidebar_rows::{Rows, SIDE};
use atlas_model::file_entry::FileKind;
use atlas_model::location::Location;
use gpui::prelude::*;
use gpui::ColorExt as _;
use gpui::{
    div, img, px, AnyElement, App, Div, Entity, FontWeight, MouseButton, MouseDownEvent,
    ScrollHandle, SharedString, Stateful,
};
use gpui_component::scroll::ScrollableElement;
use gpui_component::tooltip::Tooltip;
use gpui_component::{h_flex, v_flex, ElementExt};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

const HINT_HEIGHT: f32 = 64.0;
const ITEMS_HEIGHT: f32 = 132.0;
/// Air above and below the card.
const MARGIN: f32 = 6.0;
const ITEM_WIDTH: f32 = 76.0;

/// Whether dragged files are over the shelf.
pub(crate) fn drag_over(app: &AtlasApp) -> bool {
    app.drag_hover_maybe_active()
        && app
            .dropzone_bounds
            .zip(app.drag_hover.cursor)
            .is_some_and(|(shelf, cursor)| shelf.contains(&cursor))
}

pub(crate) fn shelf(rows: &Rows, scroll: &ScrollHandle, cx: &mut App) -> impl IntoElement {
    let app = &rows.app;
    let ink = rows.style.ink;
    let (staged, selected, dragging, over) = {
        let app = app.read(cx);
        (
            app.state.sidebar_drop_zone.clone(),
            app.dropzone_selection.selected.clone(),
            app.drag_hover_maybe_active(),
            drag_over(app),
        )
    };
    let empty = staged.is_empty();
    let open = !empty || dragging;
    if !open {
        app.update(cx, |app, _| {
            app.dropzone_bounds = None;
            app.dropzone_rects.clear();
        });
    }

    let here = rows.here.as_ref().and_then(Location::fs_dir);
    let place = {
        let (app, here) = (app.clone(), here.map(Path::to_path_buf));
        tool(
            "sidebar-drop-zone-place",
            AtlasIcon::TrayArrowDown,
            "sidebar_drop_zone_place",
            here.is_some(),
            rows,
        )
        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
            cx.stop_propagation();
            let Some(here) = here.clone() else { return };
            app.update(cx, |app, cx| {
                let paths = app.state.sidebar_drop_zone.iter();
                let paths = paths.map(|item| item.path.clone()).collect();
                // One request means one conflict dialog, whatever the files' origins.
                // Completion removes only the ones that were actually transferred.
                let place = DragHoverDropCommand::TransferTo(here);
                app.execute_drag_hover_drop_command(place, paths, true);
                cx.notify();
            });
        })
    };
    let clear = {
        let app = app.clone();
        tool(
            "sidebar-drop-zone-clear",
            AtlasIcon::X,
            "sidebar_drop_zone_clear",
            true,
            rows,
        )
        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
            cx.stop_propagation();
            app.update(cx, |app, cx| {
                app.state.sidebar_drop_zone.clear();
                app.dropzone_selection.clear();
                app.dropzone_rects.clear();
                app.dropzone_pending_tags.clear();
                app.cancel_dropzone_file_drag();
                cx.notify();
            });
        })
    };
    let title = h_flex()
        .w_full()
        .flex_none()
        .h(rem_px(22.0))
        .text_size(rem_px(11.5))
        .font_weight(FontWeight::SEMIBOLD)
        .child(
            RowInk::new(
                rust_i18n::t!("sidebar_drop_zone_empty"),
                RowIcon::None,
                ink.muted,
                false,
            )
            .into_element(),
        )
        .child(place)
        .child(clear);
    let hint = h_flex()
        .size_full()
        .justify_center()
        .gap(rem_px(8.0))
        .text_size(rem_px(12.0))
        .text_color(ink.muted)
        .child(icon(AtlasIcon::TrayArrowDown, 17.0, ink.muted))
        .child(
            div()
                .min_w(px(0.0))
                .child(rust_i18n::t!("sidebar_drop_zone_hint").into_owned()),
        );

    let paths: Vec<_> = staged.iter().map(|item| item.path.clone()).collect();
    let items = paths
        .iter()
        .enumerate()
        .map(|(index, path)| ReferenceItem {
            path: path.clone(),
            label: folder_name(path),
            content: item(rows, path, index, selected.contains(path), cx).into_any_element(),
        })
        .collect();
    let grid = ReferenceCollection {
        id: SharedString::from(format!(
            "shelf-reference-motion-{}",
            app.read(cx).state.profiles.active().name
        )),
        app: app.clone(),
        items,
        extent: ITEM_WIDTH,
        gap: 4.0,
        horizontal: true,
        icon: AtlasIcon::File,
        color: ink.muted,
        windows: rows.style.windows_theme,
        empty: None,
    };
    let content = v_flex().size_full().child(title).child(
        div()
            .w_full()
            .flex_1()
            .min_h(px(0.0))
            .relative()
            .child(
                div()
                    .id("sidebar-drop-zone-items")
                    .size_full()
                    .flex()
                    .overflow_x_scroll()
                    .restrict_scroll_to_axis()
                    .track_scroll(scroll)
                    .child(grid),
            )
            .horizontal_scrollbar(scroll),
    );

    let (rubber, bounds, thumbs) = (app.clone(), app.clone(), app.clone());
    let (internal, external) = (app.clone(), app.clone());
    let (wheel, panel) = (scroll.clone(), rows.panel);
    let windows_theme = rows.style.windows_theme;
    let height = if empty { HINT_HEIGHT } else { ITEMS_HEIGHT };
    let card = div()
        .id("sidebar-drop-zone")
        .absolute()
        .top(rem_px(MARGIN))
        .left(rem_px(SIDE))
        .right(rem_px(SIDE))
        .h(rem_px(height))
        .p(rem_px(8.0))
        .overflow_hidden()
        .rounded(rem_px(kit::MENU_RADIUS))
        .rounded_smoothing_ios()
        .border_1()
        .border_color(ink.accent.opacity(if over { 0.55 } else { 0.0 }))
        .bg(if over {
            ink.accent.opacity(0.12)
        } else {
            ink.fill
        })
        .occlude()
        .on_scroll_wheel(move |ev, window, cx| {
            let delta = ev.delta.pixel_delta(window.line_height());
            // A vertical wheel walks along the shelf; horizontal input scrolls by itself.
            if delta.x == px(0.0) && delta.y != px(0.0) {
                let mut offset = wheel.offset();
                offset.x -= delta.y;
                wheel.set_offset(offset);
                cx.notify(panel);
            }
            cx.stop_propagation();
        })
        .on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, _, cx| {
            cx.stop_propagation();
            let additive = ev.modifiers.secondary() || ev.modifiers.shift;
            rubber.update(cx, |app, cx| {
                app.begin_dropzone_rubber(ev.position, additive);
                cx.notify();
            });
        })
        .on_prepaint_child(move |card, window, cx| {
            let card = card.intersect(&window.content_mask().bounds);
            bounds.update(cx, |app, _| {
                app.dropzone_bounds = open.then_some(card);
            });
        })
        .on_prepaint_child(move |_, _, cx| {
            thumbs.update(cx, |app, _| {
                prime_drop_zone_thumbnails(app, &paths, windows_theme);
            });
        })
        .child(if !empty {
            content.into_any_element()
        } else if dragging {
            hint.into_any_element()
        } else {
            // Folding away: nothing left to say.
            div().into_any_element()
        })
        .on_drop::<DraggedFiles>(move |files, _, cx| stage(&internal, &files.paths, true, cx))
        .on_drop::<gpui::ExternalPaths>(move |files, _, cx| {
            stage(&external, files.paths(), false, cx);
        });
    crate::ui::reveal::AnimatedHeight {
        id: "sidebar-shelf-height".into(),
        height: if open { height + 2.0 * MARGIN } else { 0.0 },
        instant: false,
        content: div()
            .id("sidebar-shelf")
            .relative()
            .w_full()
            .flex_none()
            .overflow_hidden()
            .child(card),
    }
}

fn stage(app: &Entity<AtlasApp>, paths: &[PathBuf], internal: bool, cx: &mut App) {
    cx.stop_propagation();
    app.update(cx, |app, cx| {
        let stage = DragHoverDropCommand::StageInSidebar;
        app.execute_drag_hover_drop_command(stage, paths.to_vec(), internal);
        cx.notify();
    });
}

fn tool(
    id: &'static str,
    glyph: AtlasIcon,
    tip: &'static str,
    enabled: bool,
    rows: &Rows,
) -> Stateful<Div> {
    let ink = rows.style.ink;
    div()
        .id(id)
        .flex_none()
        .size(rem_px(22.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(rem_px(6.0))
        .motion_feedback()
        .opacity(if enabled { 1.0 } else { 0.4 })
        .when(enabled, |s| s.hover(move |s| s.bg(ink.pressed)))
        .tooltip(move |window, cx| Tooltip::new(rust_i18n::t!(tip).into_owned()).build(window, cx))
        .child(icon(glyph, 13.0, ink.muted))
}

fn item(rows: &Rows, path: &Path, index: usize, selected: bool, cx: &mut App) -> impl IntoElement {
    let ink = rows.style.ink;
    let app = &rows.app;
    let (kind, extension) = staged_file_meta(path);
    let (thumbnail, type_icon) = {
        let app = app.read(cx);
        (
            app.entry_thumbnail(path, &kind),
            app.icon_tex_for_entry(&kind, extension.as_deref()),
        )
    };
    let group = SharedString::from(format!("drop-zone-item-{index}"));
    let (record, record_path) = (app.clone(), path.to_path_buf());
    let (select, select_path) = (app.clone(), path.to_path_buf());
    let (remove, remove_path) = (app.clone(), path.to_path_buf());
    let drag_path = path.to_path_buf();
    div()
        .id(group.clone())
        .group(group.clone())
        .relative()
        .flex_none()
        .w(rem_px(ITEM_WIDTH))
        .p(rem_px(5.0))
        .flex()
        .flex_col()
        .items_center()
        .gap(rem_px(4.0))
        .rounded(rem_px(kit::ROW_RADIUS))
        .motion_feedback()
        .bg(if selected {
            ink.accent.opacity(0.18)
        } else {
            ink.hover.opacity(0.0)
        })
        .when(!selected, |s| s.hover(move |s| s.bg(ink.hover)))
        .on_prepaint_child(move |bounds, _, cx| {
            record.update(cx, |app, _| {
                let rects = &mut app.dropzone_rects;
                match rects.iter_mut().find(|(path, _)| *path == record_path) {
                    Some((_, old)) => *old = bounds,
                    None => rects.push((record_path.clone(), bounds)),
                }
            });
        })
        .child(preview(&kind, extension.as_deref(), thumbnail, type_icon))
        .child(
            div()
                .w_full()
                .h(rem_px(16.0))
                .flex()
                .text_size(rem_px(11.0))
                .child(RowInk::new(folder_name(path), RowIcon::None, ink.fg, false).into_element()),
        )
        .on_mouse_down(MouseButton::Left, move |ev, _, cx| {
            cx.stop_propagation();
            select.update(cx, |app, cx| {
                let staged = &app.state.sidebar_drop_zone;
                let index = staged.iter().position(|item| item.path == select_path);
                app.selection_left_mouse_down(
                    crate::app::RubberTarget::Dropzone,
                    index,
                    ev.position,
                    ev.modifiers.shift,
                    ev.modifiers.secondary(),
                    ev.click_count,
                    cx,
                );
            });
        })
        .child(
            div()
                .absolute()
                .top(rem_px(2.0))
                .right(rem_px(2.0))
                .size(rem_px(16.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(ink.muted)
                .invisible()
                .group_hover(group, gpui::Styled::visible)
                .child(icon(AtlasIcon::X, 9.0, gpui::white()))
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    remove.update(cx, |app, cx| {
                        app.state
                            .sidebar_drop_zone
                            .retain(|item| item.path != remove_path);
                        app.dropzone_selection.selected.remove(&remove_path);
                        app.dropzone_pending_tags.remove(&remove_path);
                        app.dropzone_rects.retain(|(path, _)| *path != remove_path);
                        cx.notify();
                    });
                }),
        )
        .on_drag_alt({
            let app = app.clone();
            let drag_path = drag_path.clone();
            move |_cursor_offset, cursor_style, window, cx| {
                if app.read(&*cx).rubber.is_some() {
                    return crate::ui::drag::empty_any_drag(cx);
                }
                let paths = {
                    let app = app.read(&*cx);
                    sidebar_drop_drag_paths(
                        &app.state.sidebar_drop_zone,
                        &app.dropzone_selection.selected,
                        &drag_path,
                    )
                };
                let picture = app.update(cx, |app, cx| {
                    app.begin_dropzone_file_drag(&paths);
                    app.begin_drag_hover();
                    cx.notify();
                    let (pane, scale) = (app.state.focused_tile, window.scale_factor());
                    crate::ui::drag::DragPicture::new(app, pane, &drag_path, &paths, scale)
                });
                #[cfg(windows)]
                {
                    app.read(&*cx).trigger_os_drag(paths, None, picture);
                    gpui::AnyDrag::new(
                        crate::ui::root::DragNoop,
                        cx.new(|_| crate::ui::root::DragNoop),
                    )
                    .cursor_style(cursor_style)
                }
                #[cfg(not(windows))]
                {
                    let ext_app = app.clone();
                    let ext_paths = paths.clone();
                    app.update(cx, |app, _cx| {
                        app.active_external_drag = Some(crate::ui::drag::ActiveExternalDrag {
                            paths: paths.clone(),
                            archive_items: None,
                        });
                    });
                    let payload = DraggedFiles { paths };
                    crate::ui::drag::DragGhost::drag(payload, picture, cursor_style, cx)
                        .external_payload(move |_window, cx| {
                            crate::ui::drag::resolve_external_drag_payload(
                                &ext_app,
                                &DraggedFiles { paths: ext_paths },
                                cx,
                            )
                        })
                }
            }
        })
}

fn preview(
    kind: &FileKind,
    extension: Option<&str>,
    thumbnail: Option<std::sync::Arc<gpui::RenderImage>>,
    type_icon: Option<std::sync::Arc<gpui::RenderImage>>,
) -> AnyElement {
    let (width, height) = (rem_px(64.0), rem_px(44.0));
    div()
        .w(width)
        .h(height)
        .flex()
        .items_center()
        .justify_center()
        .child(match (thumbnail, type_icon) {
            (Some(texture), _) => img(texture)
                .max_w(width)
                .max_h(height)
                .rounded(rem_px(4.0))
                .into_any_element(),
            (None, Some(texture)) => img(texture)
                .max_w(rem_px(40.0))
                .max_h(rem_px(40.0))
                .flex_none()
                .into_any_element(),
            (None, None) => file_type_icon(kind, extension, 38.0),
        })
        .into_any_element()
}

fn staged_file_meta(path: &std::path::Path) -> (FileKind, Option<String>) {
    let extension = path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_ascii_lowercase());
    // Never run synchronous `stat()` on UNC/NAS paths during sidebar rendering.
    let kind = if is_network_path(path) {
        if extension.is_none() {
            FileKind::Dir
        } else {
            FileKind::File
        }
    } else if path.is_dir() {
        FileKind::Dir
    } else {
        FileKind::File
    };
    (kind, extension)
}

fn prime_drop_zone_thumbnails(app: &mut AtlasApp, paths: &[PathBuf], windows_theme: bool) {
    {
        let Ok(mut wanted) = app.thumb_wanted.lock() else {
            return;
        };
        wanted.extend(paths.iter().cloned());
    }
    for path in paths {
        let (kind, extension) = staged_file_meta(path);
        if app.thumb_textures.contains_key(path) {
            continue;
        }
        #[cfg(target_os = "windows")]
        if windows_theme && kind == FileKind::Dir {
            app.request_shell_thumbnail_or_icon(path);
            continue;
        }
        if kind != FileKind::File {
            continue;
        }
        if extension.as_deref().is_some_and(|ext| {
            atlas_model::preview_cache::is_image_ext(ext)
                || atlas_model::preview_cache::is_audio_ext(ext)
        }) {
            app.request_thumbnail(path);
        } else {
            #[cfg(target_os = "windows")]
            app.request_shell_thumbnail(path);
            #[cfg(not(target_os = "windows"))]
            app.request_thumbnail(path);
        }
    }
}

fn sidebar_drop_drag_paths(
    staged: &[atlas_model::app_state::StagedDrop],
    selected: &HashSet<PathBuf>,
    path: &Path,
) -> Vec<PathBuf> {
    if selected.contains(path) {
        let paths = staged
            .iter()
            .filter(|item| selected.contains(&item.path))
            .map(|item| item.path.clone())
            .collect::<Vec<_>>();
        if !paths.is_empty() {
            return paths;
        }
    }
    vec![path.to_path_buf()]
}

#[cfg(test)]
mod dropzone_selection_tests {
    use super::sidebar_drop_drag_paths;
    use atlas_model::app_state::StagedDrop;
    use atlas_model::tab::SelectionState;
    use std::path::PathBuf;

    #[test]
    fn dropzone_drag_preserves_the_complete_group_in_shelf_order() {
        let staged: Vec<_> = ["c.txt", "a.txt", "b.txt"]
            .map(|name| StagedDrop {
                path: PathBuf::from(name),
                from_self: true,
            })
            .into();
        let visible: Vec<_> = staged.iter().map(|item| item.path.clone()).collect();
        let mut selection = SelectionState::default();
        selection.select(visible[0].clone(), &visible, false, false);
        selection.select(visible[2].clone(), &visible, true, false);
        assert_eq!(
            sidebar_drop_drag_paths(&staged, &selection.selected, &visible[1]),
            visible
        );
    }

    #[test]
    fn dropzone_drag_ignores_removed_paths_and_unselected_groups() {
        let staged = [StagedDrop {
            path: PathBuf::from("a.txt"),
            from_self: true,
        }];
        let selected = [PathBuf::from("removed.txt"), PathBuf::from("a.txt")].into();
        assert_eq!(
            sidebar_drop_drag_paths(&staged, &selected, &staged[0].path),
            [PathBuf::from("a.txt")]
        );
        let other = PathBuf::from("other.txt");
        assert_eq!(sidebar_drop_drag_paths(&staged, &selected, &other), [other]);
    }
}
