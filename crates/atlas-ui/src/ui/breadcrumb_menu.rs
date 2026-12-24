//! Folders beside a step of the path, listed by the chevron before it.

use crate::app::App;
use crate::input::action::Action;
use crate::ui::drag_hover::{
    drag_hover_recorder_with_drop, DragHoverCommand, DragHoverDropCommand, DragHoverId,
    DragHoverKind,
};
use crate::ui::file_icons::FileIconRef;
use crate::ui::icons::file_type_icon;
use crate::ui::{kit, rem_px, BASE_PX};
use atlas_model::location::Location;
use atlas_model::pane::TabId;
use gpui::prelude::*;
use gpui::{
    div, img, px, size, AnyElement, Bounds, Context, Focusable as _, KeyDownEvent, Pixels, Point,
    Role, ScrollHandle, SharedString, Window,
};
use gpui_component::input::InputEvent;
use gpui_component::{ActiveTheme as _, ElementExt as _};
use std::path::{Path, PathBuf};

/// Longest list a picker shows without a search line; typing brings the line up anyway.
pub(crate) const SHORT_LIST: usize = 12;

pub(crate) struct BreadcrumbMenuState {
    pane: TabId,
    anchor: Point<Pixels>,
    folders: Vec<Folder>,
    selected: Option<usize>,
    scroll: ScrollHandle,
}

#[derive(Clone)]
struct Folder {
    name: SharedString,
    icon: FileIconRef,
}

impl App {
    pub(crate) fn open_breadcrumb_menu(
        &mut self,
        pane: TabId,
        dir: PathBuf,
        anchor: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_ctx_menu(cx);
        self.close_type_filter_menu(cx);
        let hidden = self.state.settings.show_hidden;
        let from = self.effective_pane_location(pane);
        let found = cx.background_spawn(async move { subfolders(&dir, hidden) });
        self.breadcrumb_menu_task = Some(cx.spawn_in(window, async move |this, cx| {
            let folders = found.await;
            let _ = this.update_in(cx, |this, window, cx| {
                // A slow disk may answer once the pane has gone elsewhere.
                if this.effective_pane_location(pane) == from {
                    this.show_breadcrumb_menu(pane, folders, anchor, window, cx);
                }
            });
        }));
    }

    fn show_breadcrumb_menu(
        &mut self,
        pane: TabId,
        folders: Vec<Folder>,
        anchor: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for folder in &folders {
            self.maybe_request_file_icon(&folder.icon);
        }
        let input = crate::ui::text_input::single_line(
            window,
            cx,
            rust_i18n::t!("breadcrumb_filter_folders"),
            "",
        );
        window.focus(&input.read(cx).focus_handle(cx), cx);
        self.breadcrumb_menu_sub =
            Some(cx.subscribe(&input, |this, input, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    let typed = !input.read(cx).value().is_empty();
                    if let Some(menu) = this.breadcrumb_menu.as_mut() {
                        menu.selected = typed.then_some(0);
                        menu.scroll.set_offset(Point::default());
                    }
                    cx.notify();
                }
            }));
        self.breadcrumb_menu_input = Some(input);
        let scroll = ScrollHandle::new();
        let (ease, boost) = crate::app::scroll_smooth_params(self.state.settings.scroll_smoothness);
        scroll.set_smooth(ease, boost);
        self.breadcrumb_menu = Some(BreadcrumbMenuState {
            pane,
            anchor,
            folders,
            selected: None,
            scroll,
        });
        cx.notify();
    }

    pub(crate) fn close_breadcrumb_menu(&mut self, cx: &mut Context<Self>) {
        self.forget_breadcrumb_targets();
        self.breadcrumb_menu = None;
        self.breadcrumb_menu_input = None;
        self.breadcrumb_menu_sub = None;
        self.breadcrumb_menu_task = None;
        cx.notify();
    }

    fn forget_breadcrumb_targets(&mut self) {
        self.pending_drag_hover_targets
            .retain(|target| !matches!(target.id, DragHoverId::BreadcrumbMenu(_, _)));
    }

    /// Folders that answer to what was typed, best first.
    fn breadcrumb_matches(&mut self, cx: &Context<Self>) -> Vec<Folder> {
        let (Some(menu), Some(input)) = (&self.breadcrumb_menu, &self.breadcrumb_menu_input) else {
            return Vec::new();
        };
        let query = input.read(cx).value().to_lowercase();
        self.fuzzy_scorer
            .rank(
                &query,
                menu.folders.iter().map(|folder| folder.name.as_ref()),
            )
            .into_iter()
            .map(|ix| menu.folders[ix].clone())
            .collect()
    }

    /// Icon of a file or folder as the lists draw it, at its own proportions.
    pub(crate) fn menu_file_icon(&self, file: &FileIconRef, window: &Window) -> AnyElement {
        let side = rem_px(16.0);
        let edge = f32::from(side.to_pixels(window.rem_size()));
        match self.file_icon(file).texture_for_size(edge) {
            Some(texture) => img(texture).size(side).flex_none().into_any_element(),
            None => file_type_icon(&file.kind, file.extension.as_deref(), 16.0),
        }
    }

    pub(crate) fn render_breadcrumb_menu_layer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.forget_breadcrumb_targets();
        let folders = self.breadcrumb_matches(cx);
        let (Some(menu), Some(input)) = (&self.breadcrumb_menu, &self.breadcrumb_menu_input) else {
            return gpui::Empty.into_any_element();
        };
        let ink = kit::ink(cx);
        let pane = menu.pane;
        let here = self.effective_pane_location(pane);
        let here = here.as_ref().and_then(Location::fs_dir);
        let view = cx.entity();
        let mut rows: Vec<AnyElement> = Vec::with_capacity(folders.len().max(1));
        // ponytail: every folder is laid out; window the list if thousands ever feel slow.
        for (row, folder) in folders.iter().enumerate() {
            let current = menu.selected == Some(row);
            let path = folder.icon.path.clone();
            let transfer = |from_atlas: bool| {
                let (view, target) = (view.clone(), path.clone());
                move |paths: Vec<PathBuf>, cx: &mut gpui::App| {
                    view.update(cx, |this, cx| {
                        this.close_breadcrumb_menu(cx);
                        this.execute_drag_hover_drop_command(
                            DragHoverDropCommand::TransferTo(target.clone()),
                            paths,
                            from_atlas,
                        );
                        cx.notify();
                    });
                }
            };
            let (from_atlas, from_outside) = (transfer(true), transfer(false));
            rows.push(
                kit::menu_follow(
                    kit::menu_row(("breadcrumb-menu-row", row), current, true, cx),
                    row,
                    |this: &mut Self| this.breadcrumb_menu.as_mut().map(|menu| &mut menu.selected),
                    cx,
                )
                .role(Role::MenuItem)
                .aria_label(folder.name.clone())
                .aria_selected(current)
                .child(kit::menu_tick(
                    here.is_some_and(|here| here.starts_with(&path)),
                    if current {
                        cx.theme().accent_foreground
                    } else {
                        cx.theme().popover_foreground
                    },
                ))
                .child(self.menu_file_icon(&folder.icon, window))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .truncate()
                        .child(folder.name.clone()),
                )
                .on_click(cx.listener({
                    let path = path.clone();
                    move |this, _, _, cx| this.enter_breadcrumb_folder(path.clone(), cx)
                }))
                .on_prepaint_child(drag_hover_recorder_with_drop(
                    DragHoverId::BreadcrumbMenu(pane, path.clone()),
                    DragHoverKind::Folder,
                    DragHoverCommand::Process(Action::NavigateLocation {
                        tab: pane,
                        location: Location::Directory(path.clone()),
                    }),
                    DragHoverDropCommand::TransferTo(path.clone()),
                    &view,
                ))
                .on_drop::<crate::ui::root::DraggedFiles>(move |dragged, _, cx| {
                    from_atlas(dragged.paths.clone(), cx);
                })
                .on_drop::<gpui::ExternalPaths>(move |dragged, _, cx| {
                    from_outside(dragged.paths().to_vec(), cx);
                })
                .into_any_element(),
            );
        }
        if folders.is_empty() {
            rows.push(
                kit::menu_row("breadcrumb-menu-none", false, true, cx)
                    .text_color(ink.muted)
                    .child(rust_i18n::t!("palette_no_results").into_owned())
                    .into_any_element(),
            );
        }
        let searching = !input.read(cx).value().is_empty() || menu.folders.len() > SHORT_LIST;
        let list = kit::menu_list(&menu.scroll, rows);
        let search = kit::menu_search(input, searching, cx);
        // ponytail: 7 px a character sizes the panel well enough; measure the names if it shows.
        let names = menu
            .folders
            .iter()
            .map(|folder| folder.name.chars().count());
        let width = (80.0 + 7.0 * names.max().unwrap_or(0) as f32).clamp(260.0, 380.0);
        // The chevrons stand in the middle of the top bar, wherever the click fell on them.
        let zoom = f32::from(window.rem_size()) / BASE_PX;
        let bar = px(crate::ui::dock::GUTTER + kit::TOOLBAR_HEIGHT * zoom);
        let mut at = menu.anchor;
        if at.y < bar {
            at.y = bar - px(kit::TOOLBAR_HEIGHT * zoom / 2.0);
        }
        let trigger = Bounds::centered_at(at, size(px(28.0 * zoom), px(28.0 * zoom)));
        let instant = self.still();
        let panel = kit::menu_panel("breadcrumb-menu", instant, window, cx)
            .role(Role::Menu)
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if this.handle_breadcrumb_menu_key(ev, cx) {
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .child(search)
            .child(list);
        let close = cx.listener(|this, _, _, cx| this.close_breadcrumb_menu(cx));
        kit::picker(panel, trigger, width, window, close)
    }

    fn handle_breadcrumb_menu_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let folders = self.breadcrumb_matches(cx);
        let Some(menu) = self.breadcrumb_menu.as_mut() else {
            return false;
        };
        match ev.keystroke.key.as_str() {
            "escape" => self.close_breadcrumb_menu(cx),
            key @ ("down" | "up") => {
                menu.selected = kit::menu_step(folders.len(), menu.selected, key == "down");
                if let Some(row) = menu.selected {
                    menu.scroll.scroll_to_item(row);
                }
            }
            "enter" => {
                if let Some(folder) = menu.selected.and_then(|row| folders.get(row)) {
                    self.enter_breadcrumb_folder(folder.icon.path.clone(), cx);
                }
            }
            _ => return false,
        }
        true
    }

    fn enter_breadcrumb_folder(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let Some(pane) = self.breadcrumb_menu.as_ref().map(|menu| menu.pane) else {
            return;
        };
        self.close_breadcrumb_menu(cx);
        self.state.focused_tile = pane;
        self.process_actions(vec![Action::NavigateLocation {
            tab: pane,
            location: Location::Directory(path),
        }]);
    }
}

/// Asks the disk: never call it while rendering.
fn subfolders(dir: &Path, hidden: bool) -> Vec<Folder> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut folders: Vec<Folder> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter(|entry| atlas_core::fs::list::is_listed(entry, hidden))
        .map(|entry| Folder {
            name: crate::ui::humanize::folder_name(&entry.path()).into(),
            icon: App::file_icon_ref_for_path(entry.path(), true),
        })
        .collect();
    folders.sort_by(|a, b| atlas_core::fs::list::natural_cmp(&a.name, &b.name));
    folders
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chevron_menu_contains_only_immediate_visible_subfolders() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("atlas-breadcrumbs-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(root.join("Beta/nested")).unwrap();
        std::fs::create_dir(root.join("alpha")).unwrap();
        std::fs::create_dir(root.join(".hidden")).unwrap();
        std::fs::write(root.join("file.txt"), "fixture").unwrap();
        let folders = subfolders(&root, false);
        assert_eq!(
            folders
                .iter()
                .map(|folder| folder.name.as_ref())
                .collect::<Vec<_>>(),
            ["alpha", "Beta"]
        );
        assert!(folders
            .iter()
            .all(|folder| folder.icon.path.parent() == Some(root.as_path())));
        assert_eq!(subfolders(&root, true).len(), 3);
        std::fs::remove_file(root.join("file.txt")).unwrap();
        for dir in ["Beta/nested", "Beta", "alpha", ".hidden", ""] {
            std::fs::remove_dir(root.join(dir)).unwrap();
        }
    }
}
