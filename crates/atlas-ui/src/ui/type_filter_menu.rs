//! Filter of the Details view by type, opened from the header of its "Type" column.

use crate::app::App;
use crate::ui::breadcrumb_menu::SHORT_LIST;
use crate::ui::file_icons::FileIconRef;
use crate::ui::icons::{icon, AtlasIcon};
use crate::ui::views::details::entry_type_label;
use crate::ui::{kit, rem_px};
use atlas_model::file_entry::FileKind;
use atlas_model::pane::TabId;
use gpui::prelude::*;
use gpui::{
    div, px, AnyElement, Bounds, ColorExt as _, Context, KeyDownEvent, Pixels, Point, Role,
    ScrollHandle, SharedString, Size, Toggled, Window,
};
use gpui_component::input::InputEvent;
use gpui_component::ActiveTheme as _;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

pub(crate) struct TypeFilterMenuState {
    pane: TabId,
    anchor: Point<Pixels>,
    /// Types present in the pane, the most common first.
    types: Vec<TypeFilterItem>,
    selected: Option<usize>,
}

#[derive(Clone)]
struct TypeFilterItem {
    label: SharedString,
    count: usize,
    icon: FileIconRef,
}

impl App {
    /// Open the type filter of `pane` under `anchor`.
    pub(crate) fn open_type_filter_menu(
        &mut self,
        pane: TabId,
        anchor: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_ctx_menu(cx);
        let types = self.types_in_pane(pane);
        for item in &types {
            self.maybe_request_file_icon(&item.icon);
        }
        let input = crate::ui::text_input::single_line(
            window,
            cx,
            rust_i18n::t!("type_filter_placeholder", count = types.len()),
            "",
        );
        self.type_filter_sub = Some(cx.subscribe(&input, |this, input, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                let typed = !input.read(cx).value().is_empty();
                if let Some(menu) = this.type_filter_menu.as_mut() {
                    menu.selected = typed.then_some(0);
                }
                this.type_filter_scroll.set_offset(Point::default());
                cx.notify();
            }
        }));
        self.type_filter_input = Some(input);
        self.type_filter_scroll = ScrollHandle::new();
        let (ease, boost) = crate::app::scroll_smooth_params(self.state.settings.scroll_smoothness);
        self.type_filter_scroll.set_smooth(ease, boost);
        self.type_filter_menu = Some(TypeFilterMenuState {
            pane,
            anchor,
            types,
            selected: None,
        });
        cx.notify();
    }

    fn types_in_pane(&self, pane: TabId) -> Vec<TypeFilterItem> {
        let mut types: HashMap<String, TypeFilterItem> = HashMap::new();
        let listing = self.state.tab_states.get(&pane);
        for entry in listing.into_iter().flat_map(|tab| tab.entries.iter()) {
            let item = types
                .entry(entry_type_label(entry))
                .or_insert_with_key(|label| {
                    // Not the file's own name: its thumbnail must not stand for a whole type.
                    let sample = entry
                        .extension()
                        .map_or_else(|| "_".to_string(), |extension| format!("_.{extension}"));
                    TypeFilterItem {
                        label: label.clone().into(),
                        count: 0,
                        icon: Self::file_icon_ref_for_path(
                            PathBuf::from(sample),
                            matches!(entry.kind(), FileKind::Dir),
                        ),
                    }
                });
            item.count += 1;
        }
        let mut types: Vec<_> = types.into_values().collect();
        types.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.label.cmp(&b.label)));
        types
    }

    pub(crate) fn close_type_filter_menu(&mut self, cx: &mut Context<Self>) {
        self.type_filter_menu = None;
        self.type_filter_input = None;
        self.type_filter_sub = None;
        cx.notify();
    }

    /// Rows to show. `None` stands for every type and gives way to what is typed.
    fn type_filter_rows(&self, cx: &gpui::App) -> Vec<Option<TypeFilterItem>> {
        let (Some(menu), Some(input)) = (&self.type_filter_menu, &self.type_filter_input) else {
            return Vec::new();
        };
        let query = input.read(cx).value().trim().to_lowercase();
        let every = query.is_empty().then_some(None);
        let matches = menu
            .types
            .iter()
            .filter(|item| item.label.to_lowercase().contains(&query))
            .map(|item| Some(item.clone()));
        every.into_iter().chain(matches).collect()
    }

    pub(crate) fn render_type_filter_layer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (Some(menu), Some(input)) = (&self.type_filter_menu, &self.type_filter_input) else {
            return gpui::Empty.into_any_element();
        };
        let theme = cx.theme();
        let (fg, muted, on_accent) = (
            theme.popover_foreground,
            theme.muted_foreground,
            theme.accent_foreground,
        );
        let chosen = self.type_filters.get(&menu.pane);
        let items = self.type_filter_rows(cx);
        let mut rows: Vec<AnyElement> = Vec::with_capacity(items.len() + 1);
        for (row, item) in items.iter().enumerate() {
            let current = menu.selected == Some(row);
            let (text, quiet) = if current {
                (on_accent, on_accent.opacity(0.8))
            } else {
                (fg, muted)
            };
            let (label, count, on, glyph) = match item {
                Some(item) => (
                    item.label.clone(),
                    item.count,
                    chosen.is_some_and(|set| set.contains(item.label.as_ref())),
                    self.menu_file_icon(&item.icon, window),
                ),
                None => (
                    rust_i18n::t!("all_types").into_owned().into(),
                    menu.types.iter().map(|item| item.count).sum(),
                    chosen.is_none_or(HashSet::is_empty),
                    icon(AtlasIcon::SelectionAll, 16.0, text.opacity(0.8)),
                ),
            };
            rows.push(
                kit::menu_follow(
                    kit::menu_row(("type-filter-row", row), current, true, cx),
                    row,
                    |this: &mut Self| {
                        this.type_filter_menu
                            .as_mut()
                            .map(|menu| &mut menu.selected)
                    },
                    cx,
                )
                .role(Role::MenuItemCheckBox)
                .aria_label(label.clone())
                .aria_selected(current)
                .aria_toggled(Toggled::from(on))
                .child(kit::menu_tick(on, text))
                .child(glyph)
                .child(div().flex_1().min_w(px(0.0)).truncate().child(label))
                .child(
                    div()
                        .flex_none()
                        .text_size(rem_px(12.0))
                        .text_color(quiet)
                        .child(crate::ui::humanize::grouped(count as u64)),
                )
                .on_click(cx.listener({
                    let item = item.clone();
                    move |this, _, _, cx| this.choose_type(item.clone(), cx)
                }))
                .into_any_element(),
            );
            if item.is_none() {
                rows.push(kit::menu_separator(cx).into_any_element());
            }
        }
        if items.is_empty() {
            rows.push(
                kit::menu_row("type-filter-none", false, true, cx)
                    .text_color(muted)
                    .child(rust_i18n::t!("palette_no_results").into_owned())
                    .into_any_element(),
            );
        }
        let searching = !input.read(cx).value().is_empty() || menu.types.len() > SHORT_LIST;
        let search = kit::menu_search(input, searching, cx);
        let trigger = Bounds::new(menu.anchor, Size::default());
        let instant = self.still();
        let panel = kit::menu_panel("type-filter-menu", instant, window, cx)
            .role(Role::Menu)
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if this.handle_type_filter_key(ev, cx) {
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .child(search)
            .child(kit::menu_list(&self.type_filter_scroll, rows));
        let close = cx.listener(|this, _, _, cx| this.close_type_filter_menu(cx));
        kit::picker(panel, trigger, 240.0, window, close)
    }

    fn handle_type_filter_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let rows = self.type_filter_rows(cx);
        // Without a query the first row is every type, and a separator follows it.
        let whole = rows.first().is_some_and(Option::is_none);
        let Some(menu) = self.type_filter_menu.as_mut() else {
            return false;
        };
        match ev.keystroke.key.as_str() {
            "escape" => self.close_type_filter_menu(cx),
            key @ ("down" | "up") => {
                menu.selected = kit::menu_step(rows.len(), menu.selected, key == "down");
                if let Some(row) = menu.selected {
                    self.type_filter_scroll
                        .scroll_to_item(row + usize::from(whole && row > 0));
                }
            }
            "space" if !whole => return false,
            "enter" | "space" => {
                if let Some(item) = menu.selected.and_then(|row| rows.get(row)) {
                    self.choose_type(item.clone(), cx);
                }
            }
            _ => return false,
        }
        true
    }

    /// Toggle one type and stay open, so several can be picked; or go back to every type.
    fn choose_type(&mut self, item: Option<TypeFilterItem>, cx: &mut Context<Self>) {
        let Some(pane) = self.type_filter_menu.as_ref().map(|menu| menu.pane) else {
            return;
        };
        if let Some(item) = item {
            let chosen = self.type_filters.entry(pane).or_default();
            if !chosen.remove(item.label.as_ref()) {
                chosen.insert(item.label.to_string());
            }
            if chosen.is_empty() {
                self.type_filters.remove(&pane);
            }
        } else {
            self.type_filters.remove(&pane);
            self.close_type_filter_menu(cx);
        }
        self.notify_pane(pane, cx);
        cx.notify();
    }
}
