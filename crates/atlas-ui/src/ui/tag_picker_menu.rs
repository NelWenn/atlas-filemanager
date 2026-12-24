//! Small panel to tag files, opened by the add-tag button of the preview.

use crate::app::App;
use crate::input::action::Action;
use crate::ui::breadcrumb_menu::SHORT_LIST;
use crate::ui::icons::{icon, AtlasIcon};
use crate::ui::{kit, rem_px, BASE_PX};
use atlas_core::fs::tag_db::TagDbCmd;
use atlas_model::tag_cache::{TagCache, TagId};
use gpui::prelude::*;
use gpui::{
    div, px, size, AnyElement, Bounds, ColorExt as _, Context, Hsla, KeyDownEvent, Pixels, Point,
    Role, ScrollHandle, SharedString, Toggled, Window,
};
use gpui_component::input::InputEvent;
use gpui_component::ActiveTheme as _;
use std::path::PathBuf;

pub(crate) struct TagPickerState {
    /// Middle of the button it hangs from.
    anchor: Point<Pixels>,
    /// Files that will wear the chosen tags.
    paths: Vec<PathBuf>,
    selected: Option<usize>,
}

#[derive(Clone)]
enum TagPickerItem {
    Existing {
        id: TagId,
        name: SharedString,
        color: [u8; 3],
        assigned: bool,
    },
    /// A new tag, called as typed; an empty name is asked for later.
    Create { name: String },
}

impl App {
    /// Open the tag picker beside `anchor`, for `paths`.
    pub(crate) fn open_tag_picker(
        &mut self,
        anchor: Point<Pixels>,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = crate::ui::text_input::single_line(window, cx, rust_i18n::t!("search_tag"), "");
        self.tag_picker_sub = Some(cx.subscribe(&input, |this, input, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                let typed = !input.read(cx).value().is_empty();
                if let Some(menu) = this.tag_picker_menu.as_mut() {
                    menu.selected = typed.then_some(0);
                }
                this.tag_picker_scroll.set_offset(Point::default());
                cx.notify();
            }
        }));
        self.tag_picker_input = Some(input);
        self.tag_picker_scroll = ScrollHandle::new();
        let (ease, boost) = crate::app::scroll_smooth_params(self.state.settings.scroll_smoothness);
        self.tag_picker_scroll.set_smooth(ease, boost);
        self.tag_picker_menu = Some(TagPickerState {
            anchor,
            paths,
            selected: None,
        });
        cx.notify();
    }

    pub(crate) fn close_tag_picker(&mut self, cx: &mut Context<Self>) {
        self.tag_picker_menu = None;
        self.tag_picker_input = None;
        self.tag_picker_sub = None;
        cx.notify();
    }

    pub(crate) fn render_tag_picker_layer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (Some(menu), Some(input)) = (&self.tag_picker_menu, &self.tag_picker_input) else {
            return gpui::Empty.into_any_element();
        };
        let theme = cx.theme();
        let (fg, on_accent) = (theme.popover_foreground, theme.accent_foreground);
        let items = self.tag_picker_rows(cx);
        let count = items.len();
        let mut rows: Vec<AnyElement> = Vec::with_capacity(count + 1);
        for (row, item) in items.into_iter().enumerate() {
            let current = menu.selected == Some(row);
            let text = if current { on_accent } else { fg };
            let (glyph, label, assigned) = match &item {
                TagPickerItem::Existing {
                    name,
                    color,
                    assigned,
                    ..
                } => {
                    let ring = current.then_some(on_accent);
                    (tag_dot(*color, ring), name.clone(), Some(*assigned))
                }
                TagPickerItem::Create { name } => {
                    if row > 0 {
                        rows.push(kit::menu_separator(cx).into_any_element());
                    }
                    let label = if name.is_empty() {
                        rust_i18n::t!("ctx_new_tag")
                    } else {
                        rust_i18n::t!("create_tag", name = name)
                    };
                    (
                        icon(AtlasIcon::Plus, 16.0, text.opacity(0.8)),
                        label.into_owned().into(),
                        None,
                    )
                }
            };
            rows.push(
                kit::menu_follow(
                    kit::menu_row(("tag-picker-row", row), current, true, cx),
                    row,
                    |this: &mut Self| this.tag_picker_menu.as_mut().map(|menu| &mut menu.selected),
                    cx,
                )
                .role(match assigned {
                    Some(_) => Role::MenuItemCheckBox,
                    None => Role::MenuItem,
                })
                .aria_label(label.clone())
                .aria_selected(current)
                .when_some(assigned, |r, on| r.aria_toggled(Toggled::from(on)))
                .child(kit::menu_tick(assigned == Some(true), text))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .size(rem_px(16.0))
                        .items_center()
                        .justify_center()
                        .child(glyph),
                )
                .child(div().flex_1().min_w(px(0.0)).truncate().child(label))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.activate_tag_picker_item(item.clone(), cx);
                }))
                .into_any_element(),
            );
        }
        let searching = !input.read(cx).value().is_empty() || count > SHORT_LIST;
        let search = kit::menu_search(input, searching, cx);
        let button = px(28.0 * f32::from(window.rem_size()) / BASE_PX);
        let trigger = Bounds::centered_at(menu.anchor, size(button, button));
        let instant = self.still();
        let panel = kit::menu_panel("tag-picker-menu", instant, window, cx)
            .role(Role::Menu)
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if this.handle_tag_picker_key(ev, cx) {
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .child(search)
            .child(kit::menu_list(&self.tag_picker_scroll, rows));
        let close = cx.listener(|this, _, _, cx| this.close_tag_picker(cx));
        kit::picker(panel, trigger, 240.0, window, close)
    }

    fn handle_tag_picker_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let rows = self.tag_picker_rows(cx);
        let typed = self
            .tag_picker_input
            .as_ref()
            .is_some_and(|input| !input.read(cx).value().is_empty());
        let Some(menu) = self.tag_picker_menu.as_mut() else {
            return false;
        };
        match ev.keystroke.key.as_str() {
            "escape" => self.close_tag_picker(cx),
            key @ ("down" | "up") => {
                menu.selected = kit::menu_step(rows.len(), menu.selected, key == "down");
                if let Some(row) = menu.selected {
                    // A separator stands before the row that makes a new tag.
                    let line = row > 0 && matches!(rows[row], TagPickerItem::Create { .. });
                    self.tag_picker_scroll
                        .scroll_to_item(row + usize::from(line));
                }
            }
            "space" if typed => return false,
            "enter" | "space" => {
                if let Some(item) = menu.selected.and_then(|row| rows.get(row)) {
                    self.activate_tag_picker_item(item.clone(), cx);
                }
            }
            _ => return false,
        }
        true
    }

    fn tag_picker_rows(&self, cx: &gpui::App) -> Vec<TagPickerItem> {
        let (Some(menu), Some(input)) = (&self.tag_picker_menu, &self.tag_picker_input) else {
            return Vec::new();
        };
        tag_picker_items(
            &self.state.tag_cache,
            &self.state.profiles.active().name,
            &menu.paths,
            &input.read(cx).value(),
        )
    }

    fn activate_tag_picker_item(&mut self, item: TagPickerItem, cx: &mut Context<Self>) {
        let Some(paths) = self.tag_picker_menu.as_ref().map(|menu| menu.paths.clone()) else {
            return;
        };
        match item {
            // Stays open, so several tags can be set in one visit.
            TagPickerItem::Existing { id, .. } => self.toggle_tag(id, paths, cx),
            TagPickerItem::Create { name } => {
                self.close_tag_picker(cx);
                self.process_actions(vec![Action::OpenCreateTagOverlay { global: false }]);
                self.state.profile_ui.new_tag_name = name;
                self.state.profile_ui.new_tag_paths = paths;
            }
        }
    }

    /// Put a tag on every one of `paths`, or take it off when they all wear it.
    pub(crate) fn toggle_tag(&mut self, id: TagId, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let tags = &mut self.state.tag_cache;
        let _ = self.tag_db_tx.send(if all_wear(tags, id, &paths) {
            tags.unassign_local(id, &paths);
            TagDbCmd::UnassignTag { tag: id, paths }
        } else {
            tags.assign_local(id, &paths);
            TagDbCmd::AssignTag { tag: id, paths }
        });
        self.notify_all_panes(cx);
        cx.notify();
    }
}

pub(crate) fn all_wear(tags: &TagCache, id: TagId, paths: &[PathBuf]) -> bool {
    !paths.is_empty() && paths.iter().all(|path| tags.tags_of(path).contains(&id))
}

pub(crate) fn tag_ink([r, g, b]: [u8; 3]) -> Hsla {
    gpui::rgb_to_hsla(gpui::rgb(u32::from_be_bytes([0, r, g, b])))
}

/// Mark of a tag, where the other rows of a menu have a glyph. A ring sets it off from the
/// highlight of its row, which may be of the same colour.
pub(crate) fn tag_dot(color: [u8; 3], ring: Option<Hsla>) -> AnyElement {
    div()
        .size(rem_px(if ring.is_some() { 14.0 } else { 11.0 }))
        .rounded_full()
        .bg(tag_ink(color))
        .when_some(ring, |dot, ring| dot.border(rem_px(1.5)).border_color(ring))
        .into_any_element()
}

fn tag_picker_items(
    tags: &TagCache,
    profile: &str,
    paths: &[PathBuf],
    query: &str,
) -> Vec<TagPickerItem> {
    let query = query.trim();
    let folded = query.to_lowercase();
    let mut taken = false;
    let mut items = Vec::new();
    for tag in tags.visible_defs(profile) {
        let name = tag.name.to_lowercase();
        taken |= name == folded;
        if name.contains(&folded) {
            items.push(TagPickerItem::Existing {
                id: tag.id,
                name: tag.name.clone().into(),
                color: tag.color,
                assigned: all_wear(tags, tag.id, paths),
            });
        }
    }
    if !taken {
        items.push(TagPickerItem::Create {
            name: query.to_string(),
        });
    }
    items
}

#[cfg(test)]
mod tests {
    use super::{tag_picker_items, TagPickerItem};
    use atlas_model::tag_cache::{TagCache, TagDef, TagId};
    use std::path::PathBuf;

    #[test]
    fn partial_selection_assigns_to_every_target_before_allowing_removal() {
        let tag = TagId(1);
        let paths = vec![PathBuf::from("first.png"), PathBuf::from("second.png")];
        let mut cache = TagCache::default();
        cache.defs.push(TagDef {
            id: tag,
            name: "Art".into(),
            color: [120, 80, 240],
            profile: None,
            files: 0,
        });
        cache.assign_local(tag, &paths[..1]);

        let items = tag_picker_items(&cache, "Main", &paths, "");
        assert!(matches!(
            items.as_slice(),
            [
                TagPickerItem::Existing {
                    assigned: false,
                    ..
                },
                TagPickerItem::Create { .. }
            ]
        ));
        cache.assign_local(tag, &paths);
        let items = tag_picker_items(&cache, "Main", &paths, "");
        assert!(matches!(
            items.as_slice(),
            [
                TagPickerItem::Existing { assigned: true, .. },
                TagPickerItem::Create { .. }
            ]
        ));
    }

    #[test]
    fn create_preserves_case_and_remains_available_beside_partial_name_matches() {
        let mut cache = TagCache::default();
        cache.defs.push(TagDef {
            id: TagId(1),
            name: "Artworks".into(),
            color: [120, 80, 240],
            profile: None,
            files: 0,
        });
        let items = tag_picker_items(&cache, "Main", &[], " Art ");
        assert!(matches!(items.last(), Some(TagPickerItem::Create { name }) if name == "Art"));
        let items = tag_picker_items(&cache, "Main", &[], "artWORKS");
        assert_eq!(items.len(), 1);
        assert!(matches!(
            items[0],
            TagPickerItem::Existing {
                assigned: false,
                ..
            }
        ));
    }
}
