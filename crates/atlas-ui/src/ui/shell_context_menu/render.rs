//! Where the panels of the right-click menu sit, how the pointer and the keyboard move
//! through them, and what their rows look like.

use super::{AtlasCmd, CtxAct, CtxItem, CtxMenuState, Glyph, TagDot};
use crate::app::App;
use crate::ui::icons::{icon, AtlasIcon};
use crate::ui::surface::{chrome_ui_font, line_width, shape_text};
use crate::ui::tag_picker_menu::{tag_dot, tag_ink};
use crate::ui::{kit, rem_px, BASE_PX};
use atlas_model::tag_cache::TagId;
use gpui::prelude::*;
use gpui::{
    div, img, point, px, size, AnimationExt as _, AnyElement, Bounds, ColorExt as _, Context, Div,
    Font, Hsla, KeyDownEvent, MouseMoveEvent, ObjectFit, Pixels, Point, Role, ScrollHandle,
    SharedString, Size, Stateful, Task, Toggled, Window,
};
use gpui_component::animation::{dropdown_animation, DROPDOWN_EXIT};
use gpui_component::input::{MoveLeft, MoveRight};
use gpui_component::{ActiveTheme as _, StyledExt as _};
use std::time::Duration;

/// Distance kept from the edges of the window.
const MARGIN: f32 = 8.0;
/// How far a submenu covers the panel it comes from.
const OVERLAP: f32 = 4.0;
const PADDING: f32 = 5.0;
const ROW: f32 = 28.0;
/// Time a pointer rests on a row before its submenu opens.
const OPEN_DELAY: Duration = Duration::from_millis(80);
/// Time a pointer heading for a submenu may stand still on the rows it crosses.
const AIM_GRACE: Duration = Duration::from_millis(250);

/// One open panel.
pub(super) struct CtxLevel {
    /// The submenu it shows; `None` for the menu itself.
    pub(super) group: Option<u32>,
    pub(super) items: Vec<CtxItem>,
    pub(super) selected: Option<usize>,
    scroll: ScrollHandle,
    /// Set on its first frame. From then on the top edge stays where it is: rows that arrive
    /// late make the panel longer or scroll, they never slide under the pointer.
    bounds: Option<Bounds<Pixels>>,
    /// Point it grows out of, from its top-left corner.
    pivot: Point<Pixels>,
    /// Scroll offset of the panel before it when it was placed.
    parent_scroll: Pixels,
}

impl CtxLevel {
    pub(super) fn new(group: Option<u32>, items: Vec<CtxItem>) -> Self {
        Self {
            group,
            items,
            selected: None,
            scroll: ScrollHandle::new(),
            bounds: None,
            pivot: Point::default(),
            parent_scroll: px(0.0),
        }
    }
}

/// Where the pointer is and where it seems to go.
#[derive(Default)]
pub(super) struct CtxPointer {
    at: Point<Pixels>,
    /// Nothing is highlighted until it moves, even if a panel opened right under it.
    moved: bool,
    over: Option<(usize, usize)>,
    /// Last spot on the row whose submenu is open, and how close to that submenu it got since.
    aim: Option<(Point<Pixels>, f32)>,
    /// A submenu about to open, or a detour about to be taken at its word.
    task: Option<Task<()>>,
    /// Tag under the pointer in the row of dots.
    tag: Option<TagId>,
}

impl CtxPointer {
    pub(super) fn resting_at(at: Point<Pixels>) -> Self {
        Self {
            at,
            ..Self::default()
        }
    }
}

impl CtxMenuState {
    /// Row of the panel before `level` that `level` belongs to.
    fn parent_row(&self, level: usize) -> Option<usize> {
        let group = self.levels.get(level)?.group?;
        self.levels[level.checked_sub(1)?]
            .items
            .iter()
            .position(|item| matches!(item.act, CtxAct::Submenu(id) if id == group))
    }
}

impl App {
    fn ctx_query(&self, cx: &gpui::App) -> SharedString {
        self.ctx_menu
            .as_ref()
            .map(|menu| menu.input.read(cx).value())
            .unwrap_or_default()
    }

    fn ctx_main_items(&self, query: &str) -> Vec<CtxItem> {
        match query.trim() {
            "" => self.ctx_root_items(),
            query => self.ctx_search_items(query),
        }
    }

    /// Something was typed: the best command found is highlighted, or the whole menu is back.
    pub(super) fn ctx_query_changed(&mut self, cx: &mut Context<Self>) {
        let query = self.ctx_query(cx);
        let items = self.ctx_main_items(&query);
        let Some(menu) = self.ctx_menu.as_mut() else {
            return;
        };
        menu.levels.truncate(1);
        menu.active = 0;
        menu.pointer.task = None;
        if let Some(root) = menu.levels.first_mut() {
            root.selected = (!query.is_empty())
                .then(|| items.iter().position(CtxItem::selectable))
                .flatten();
            root.items = items;
            root.scroll.set_offset(Point::default());
        }
        cx.notify();
    }

    /// Refresh the open panels after their content changed; highlights stay on their command.
    #[cfg(any(windows, feature = "ui-lab"))]
    pub(super) fn ctx_rebuild(&mut self, cx: &mut Context<Self>) {
        let query = self.ctx_query(cx);
        for ix in 0.. {
            let Some(group) = self
                .ctx_menu
                .as_ref()
                .and_then(|menu| menu.levels.get(ix))
                .map(|level| level.group)
            else {
                break;
            };
            let items = match group {
                Some(id) => self.ctx_group_items(id),
                None => self.ctx_main_items(&query),
            };
            let Some(menu) = self.ctx_menu.as_mut() else {
                return;
            };
            if items.is_empty() {
                // The shell had nothing to put there after all.
                menu.levels.truncate(ix);
            }
            menu.active = menu.active.min(menu.levels.len().saturating_sub(1));
            let Some(level) = menu.levels.get_mut(ix) else {
                break;
            };
            // Only "Loading…" or "No results" was there: nothing to point at or to choose.
            let bare = level
                .items
                .iter()
                .all(|item| matches!(item.act, CtxAct::Note));
            if bare && ix > 0 {
                // A submenu can still take its proper place.
                level.bounds = None;
            }
            level.selected = if bare && menu.active == ix {
                // The keyboard was waiting for a first row.
                items.iter().position(CtxItem::selectable)
            } else {
                level.selected.and_then(|row| {
                    let kept = level.items.get(row)?.label.clone();
                    items
                        .iter()
                        .position(|item| item.selectable() && item.label == kept)
                })
            };
            level.items = items;
        }
        cx.notify();
    }

    // ── Pointer ──────────────────────────────────────────────────────────────

    /// The pointer is on `row`: highlight it and open or close submenus accordingly.
    fn ctx_point_at(
        &mut self,
        (level, row): (usize, usize),
        at: Point<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.ctx_menu.as_mut() else {
            return;
        };
        menu.pointer.at = at;
        menu.pointer.over = Some((level, row));
        let open_row = menu.parent_row(level + 1);
        if open_row == Some(row) {
            menu.pointer.aim = Some((at, f32::MAX));
            menu.pointer.task = None;
        } else if let (Some((apex, closest)), Some(submenu)) = (
            menu.pointer.aim,
            menu.levels.get(level + 1).and_then(|open| open.bounds),
        ) {
            // On its way to the submenu, the pointer cuts across other rows: let it.
            if let Some(left) = heads_for(apex, at, submenu) {
                if left < closest {
                    menu.pointer.aim = Some((apex, left));
                    menu.pointer.task =
                        Some(Self::ctx_after(AIM_GRACE, window, cx, Self::ctx_settle));
                }
                return;
            }
        }
        let Some(item) = menu.levels.get(level).and_then(|l| l.items.get(row)) else {
            return;
        };
        let selected = item.selectable().then_some(row);
        let opens = matches!(item.act, CtxAct::Submenu(_)) && selected.is_some();
        let moved = menu.active != level || menu.levels[level].selected != selected;
        let panels = menu.levels.len();
        menu.active = level;
        menu.levels[level].selected = selected;
        if open_row == Some(row) {
            menu.levels.truncate(level + 2);
            menu.levels[level + 1].selected = None;
        } else {
            menu.levels.truncate(level + 1);
            menu.pointer.aim = None;
            if moved {
                menu.pointer.task = opens.then(|| {
                    Self::ctx_after(OPEN_DELAY, window, cx, move |this, _, cx| {
                        this.ctx_open_level(level, row, false, cx);
                    })
                });
            }
        }
        if moved || menu.levels.len() != panels {
            cx.notify();
        }
    }

    fn ctx_after(
        delay: Duration,
        window: &Window,
        cx: &Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Task<()> {
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update_in(cx, then);
        })
    }

    /// The pointer stopped on its way to the submenu: the row it is on wins after all.
    fn ctx_settle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let at = window.mouse_position();
        let Some(menu) = self.ctx_menu.as_mut() else {
            return;
        };
        menu.pointer.aim = None;
        let arrived = menu
            .levels
            .last()
            .and_then(|level| level.bounds)
            .is_some_and(|bounds| bounds.contains(&at));
        if let (false, Some(over)) = (arrived, menu.pointer.over) {
            self.ctx_point_at(over, at, window, cx);
        }
    }

    /// The pointer left `row` for a gap or for outside.
    fn ctx_point_away(
        &mut self,
        (level, row): (usize, usize),
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.ctx_menu.as_mut() else {
            return;
        };
        if menu.pointer.over == Some((level, row)) {
            menu.pointer.over = None;
        }
        // A row keeps its highlight while its submenu is open, or when it was the arrow keys
        // that moved the list under a resting pointer.
        if window.last_input_was_keyboard() || menu.levels.len() != level + 1 {
            return;
        }
        if menu.levels[level].selected == Some(row) {
            menu.levels[level].selected = None;
            menu.pointer.task = None;
            cx.notify();
        }
    }

    // ── Keyboard and submenus ────────────────────────────────────────────────

    /// Keyboard model of the open menu. Returns `true` when the key was consumed; the rest
    /// goes to the filter.
    pub(crate) fn handle_ctx_menu_key(
        &mut self,
        ev: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let filtering = !self.ctx_query(cx).is_empty();
        let Some(menu) = self.ctx_menu.as_ref() else {
            return false;
        };
        let level = menu.active;
        match ev.keystroke.key.as_str() {
            "escape" if level > 0 => self.ctx_close_level(cx),
            "escape" => self.close_ctx_menu(cx),
            "down" => self.ctx_step(true, cx),
            "up" => self.ctx_step(false, cx),
            "left" if !filtering => self.ctx_close_level(cx),
            "right" if !filtering => self.ctx_enter_submenu(cx),
            "space" if filtering => return false,
            "enter" | "space" => {
                if let Some(row) = menu.levels.get(level).and_then(|open| open.selected) {
                    self.ctx_activate(level, row, true, cx);
                }
            }
            _ => return false,
        }
        true
    }

    /// Move the highlight one row; a menu without one is entered at its first or last row.
    pub(crate) fn ctx_step(&mut self, down: bool, cx: &mut Context<Self>) {
        let Some(menu) = self.ctx_menu.as_mut() else {
            return;
        };
        menu.levels.truncate(menu.active + 1);
        menu.pointer.task = None;
        let Some(level) = menu.levels.last_mut() else {
            return;
        };
        let rows: Vec<usize> = (0..level.items.len())
            .filter(|row| level.items[*row].selectable())
            .collect();
        let from = level
            .selected
            .and_then(|row| rows.iter().position(|ix| *ix == row));
        level.selected = kit::menu_step(rows.len(), from, down).map(|ix| rows[ix]);
        if let Some(row) = level.selected {
            level.scroll.scroll_to_item(row);
        }
        cx.notify();
    }

    fn ctx_enter_submenu(&mut self, cx: &mut Context<Self>) {
        let at = self
            .ctx_menu
            .as_ref()
            .and_then(|menu| Some((menu.active, menu.levels.get(menu.active)?.selected?)));
        if let Some((level, row)) = at {
            self.ctx_open_level(level, row, true, cx);
        }
    }

    /// Go back one panel, or close the submenu standing open beside the current one.
    fn ctx_close_level(&mut self, cx: &mut Context<Self>) {
        if let Some(menu) = self.ctx_menu.as_mut() {
            menu.active = menu.active.saturating_sub(1);
            menu.levels.truncate(menu.active + 1);
            menu.pointer.task = None;
            cx.notify();
        }
    }

    /// Open the submenu of `row`; from the keyboard, step into it as well.
    pub(super) fn ctx_open_level(
        &mut self,
        level: usize,
        row: usize,
        from_keyboard: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.ctx_menu.as_ref() else {
            return;
        };
        let group = match menu.levels.get(level).and_then(|open| open.items.get(row)) {
            Some(item) if item.enabled => match item.act {
                CtxAct::Submenu(id) => id,
                _ => return,
            },
            _ => return,
        };
        let already_open = menu.levels.get(level + 1).and_then(|open| open.group) == Some(group);
        let items = (!already_open).then(|| self.ctx_group_items(group));
        let Some(menu) = self.ctx_menu.as_mut() else {
            return;
        };
        if let Some(items) = items {
            menu.levels.truncate(level + 1);
            menu.levels.push(CtxLevel::new(Some(group), items));
        }
        menu.pointer.task = None;
        menu.pointer.aim = Some((menu.pointer.at, f32::MAX));
        menu.levels[level].selected = Some(row);
        menu.active = level;
        if from_keyboard {
            menu.active = level + 1;
            let submenu = &mut menu.levels[level + 1];
            submenu.selected = submenu.items.iter().position(CtxItem::selectable);
        }
        #[cfg(windows)]
        if !already_open {
            self.ctx_request_children(level + 1);
        }
        cx.notify();
    }

    // ── Drawing ──────────────────────────────────────────────────────────────

    pub(crate) fn render_ctx_menu_layer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let filtering = !self.ctx_query(cx).is_empty();
        self.place_ctx_levels(filtering, window);
        let count = self.ctx_menu.as_ref().map_or(0, |menu| menu.levels.len());
        let panels: Vec<AnyElement> = (0..count)
            .filter_map(|ix| self.render_ctx_level(ix, filtering, cx))
            .collect();
        gpui::deferred(
            div()
                .id("ctx-menu-scrim")
                .absolute()
                .inset_0()
                // Not occluding: the press that closes the menu still reaches what is below.
                .on_any_mouse_down(cx.listener(|this, _, _, cx| this.close_ctx_menu(cx)))
                // The file the menu is about must not scroll away behind it.
                .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
                .children(panels),
        )
        .priority(2)
        .into_any_element()
    }

    /// Give every panel its place: once for the corner, every frame for the height.
    fn place_ctx_levels(&mut self, filtering: bool, window: &Window) {
        let view = window.viewport_size();
        let zoom = f32::from(window.rem_size()) / BASE_PX;
        let font = Font {
            family: self.state.settings.font_family.clone().into(),
            ..chrome_ui_font(window)
        };
        let (ease, boost) = crate::app::scroll_smooth_params(self.state.settings.scroll_smoothness);
        let Some(menu) = self.ctx_menu.as_mut() else {
            return;
        };
        let resized = std::mem::replace(&mut menu.view, view) != view;
        // What the engine makes of a length.
        let snap = |length: f32| f32::from(window.pixel_snap(px(length)));
        // From the corner of a panel to its first row: a border and half of both paddings.
        let inset = snap(snap(1.0) + snap(2.0 * PADDING * zoom) / 2.0);
        for ix in 0..menu.levels.len() {
            let parent = ix.checked_sub(1).and_then(|before| {
                let level = &menu.levels[before];
                // A submenu only opens from a row that has been drawn.
                let mut row = level.scroll.bounds_for_item(menu.parent_row(ix)?)?;
                let scroll = level.scroll.offset().y;
                row.origin.y += scroll;
                Some((level.bounds?, row, scroll))
            });
            let filtering = ix == 0 && filtering;
            let level = &mut menu.levels[ix];
            let natural = px(panel_height(&level.items, filtering, zoom, snap));
            let settled =
                !resized && parent.is_none_or(|(_, _, scroll)| scroll == level.parent_scroll);
            if let Some(bounds) = level.bounds.as_mut().filter(|_| settled) {
                if filtering {
                    // Results also say where they come from. The panel grows, never shrinks:
                    // it must not wobble as one types.
                    let wide = level_width(&level.items, true, &font, zoom, window)
                        .min(view.width - px(2.0 * MARGIN));
                    bounds.size.width = bounds.size.width.max(wide);
                    let last = view.width - px(MARGIN) - bounds.size.width;
                    bounds.origin.x = bounds.origin.x.min(last);
                }
                bounds.size.height = natural.min(view.height - px(MARGIN) - bounds.top());
                continue;
            }
            level.scroll.set_smooth(ease, boost);
            let wide = level_width(&level.items, ix == 0, &font, zoom, window);
            let size = size(
                wide.min(view.width - px(2.0 * MARGIN)),
                natural.min(view.height - px(2.0 * MARGIN)),
            );
            let (origin, pivot) = match parent {
                None => {
                    let origin = place_root(menu.anchor, size, view);
                    (origin, menu.anchor)
                }
                Some((bounds, row, scroll)) => {
                    level.parent_scroll = scroll;
                    let back = point(px(OVERLAP * zoom), px(inset));
                    place_beside(bounds, row, back, size, view)
                }
            };
            level.pivot = point(
                (pivot.x - origin.x).clamp(px(0.0), size.width),
                (pivot.y - origin.y).clamp(px(0.0), size.height),
            );
            level.bounds = Some(Bounds { origin, size });
        }
    }

    fn render_ctx_level(
        &self,
        ix: usize,
        filtering: bool,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let menu = self.ctx_menu.as_ref()?;
        let level = menu.levels.get(ix)?;
        let bounds = level.bounds?;
        let ink = kit::ink(cx);
        let slots = Slots::of(&level.items);
        let rows = level
            .items
            .iter()
            .enumerate()
            .map(|(row, item)| match &item.act {
                CtxAct::Separator => kit::menu_separator(cx).into_any_element(),
                CtxAct::Note => kit::menu_row(("ctx-row", row), false, true, cx)
                    .text_color(ink.muted)
                    .child(item.label.clone())
                    .into_any_element(),
                CtxAct::TagDots(dots) => self.render_ctx_dots(dots, cx).into_any_element(),
                _ => self
                    .render_ctx_row((ix, row), item, slots, cx)
                    .into_any_element(),
            });

        let list = kit::menu_list(&level.scroll, rows);
        let (size, pivot) = (bounds.size, level.pivot);
        let id = format!(
            "ctx-menu-{}-{}",
            menu.menu_id,
            level
                .group
                .map_or_else(|| "root".into(), |id| id.to_string())
        );
        let panel = div()
            .id(SharedString::from(id.clone()))
            .absolute()
            .left(bounds.left())
            .top(bounds.top())
            .w(size.width)
            .max_h(menu.view.height - px(MARGIN) - bounds.top())
            .flex()
            .flex_col()
            .popover_style(cx)
            .p(rem_px(PADDING))
            .text_size(rem_px(13.0))
            .text_color(cx.theme().popover_foreground)
            .role(Role::Menu)
            .occlude()
            .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
            .fade_out(DROPDOWN_EXIT)
            .when(ix == 0, |panel| {
                panel
                    .child(kit::menu_search(&menu.input, filtering, cx))
                    // The filter would take these two before the window sees them.
                    .capture_action(cx.listener(|this, _: &MoveLeft, _, cx| {
                        if this.ctx_query(cx).is_empty() {
                            this.ctx_close_level(cx);
                            cx.stop_propagation();
                        }
                    }))
                    .capture_action(cx.listener(|this, _: &MoveRight, _, cx| {
                        if this.ctx_query(cx).is_empty() {
                            this.ctx_enter_submenu(cx);
                            cx.stop_propagation();
                        }
                    }))
            })
            .child(list)
            .with_animation(
                SharedString::from(format!("{id}-appear")),
                dropdown_animation(),
                move |panel, t| {
                    // Out of the corner nearest the pointer, readable from its first frame.
                    let scale = 0.96 + 0.04 * t;
                    let toward = |at: Pixels, length: Pixels| (at - length * 0.5) * (1.0 - scale);
                    panel
                        .opacity(0.4 + 0.6 * t)
                        .scale(scale)
                        .paint_offset(point(
                            toward(pivot.x, size.width),
                            toward(pivot.y, size.height),
                        ))
                },
            );
        Some(panel.into_any_element())
    }

    fn render_ctx_row(
        &self,
        (level, row): (usize, usize),
        item: &CtxItem,
        slots: Slots,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let theme = cx.theme();
        let ink = kit::ink(cx);
        let (current, open) = self.ctx_menu.as_ref().map_or((false, false), |menu| {
            (
                menu.active == level
                    && menu.levels.get(level).and_then(|l| l.selected) == Some(row),
                menu.parent_row(level + 1) == Some(row),
            )
        });
        let for_good = matches!(item.act, CtxAct::Atlas(AtlasCmd::DeletePerm));
        let (text, glyph, quiet) = if current {
            let on = if for_good {
                theme.danger_foreground
            } else {
                theme.accent_foreground
            };
            (on, on, on.opacity(0.8))
        } else if for_good {
            (theme.danger, theme.danger, ink.muted)
        } else {
            (
                theme.popover_foreground,
                theme.popover_foreground.opacity(0.8),
                ink.muted,
            )
        };
        let submenu = matches!(item.act, CtxAct::Submenu(_));
        let set = match item.act {
            CtxAct::Tag(id) => Some(self.ctx_tag_assigned(id)),
            CtxAct::View(_) | CtxAct::Sort(_) => Some(matches!(item.glyph, Glyph::Check)),
            _ => None,
        };
        let at = (level, row);
        kit::menu_row(("ctx-row", row), current, item.enabled, cx)
            .text_color(text)
            .when(current && for_good, |r| r.bg(theme.danger))
            // The way back to where the pointer or the keyboard is now.
            .when(open && !current, |r| r.bg(ink.pressed))
            .accessibility_id(SharedString::from(format!("ctx-row-{level}-{row}")))
            .role(match item.act {
                CtxAct::Tag(_) => Role::MenuItemCheckBox,
                CtxAct::View(_) | CtxAct::Sort(_) => Role::MenuItemRadio,
                _ => Role::MenuItem,
            })
            .aria_label(item.label.clone())
            .aria_selected(current)
            .when(submenu, |r| r.aria_expanded(open))
            .when(!item.enabled, |r| r.aria_disabled(true))
            .when_some(set, |r, set| r.aria_toggled(Toggled::from(set)))
            .when_some(item.shortcut.clone(), |r, keys| r.aria_keyshortcuts(keys))
            .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, window, cx| {
                // Opening a panel under a resting pointer also reports a move.
                if let Some(menu) = this.ctx_menu.as_mut() {
                    if ev.position != menu.pointer.at {
                        menu.pointer.moved = true;
                        this.ctx_point_at(at, ev.position, window, cx);
                    }
                }
            }))
            .on_hover(cx.listener(move |this, over: &bool, window, cx| {
                if !over {
                    this.ctx_point_away(at, window, cx);
                } else if this.ctx_menu.as_ref().is_some_and(|m| m.pointer.moved)
                    && !window.last_input_was_keyboard()
                {
                    // The wheel brought another row under the pointer.
                    this.ctx_point_at(at, window.mouse_position(), window, cx);
                }
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.ctx_activate(level, row, false, cx);
            }))
            .when(slots.ticks, |r| {
                let on = matches!(item.act, CtxAct::Tag(_)) && set == Some(true);
                r.child(kit::menu_tick(on, text))
            })
            .when(slots.glyphs, |r| {
                r.child(
                    div()
                        .flex()
                        .flex_none()
                        .size(rem_px(16.0))
                        .items_center()
                        .justify_center()
                        .children(render_glyph(&item.glyph, glyph, current)),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .truncate()
                    .child(item.label.clone()),
            )
            .children(item.within.clone().map(|within| {
                div()
                    .flex_none()
                    .max_w(rem_px(110.0))
                    .truncate()
                    .text_size(rem_px(12.0))
                    .text_color(quiet)
                    .child(within)
            }))
            // A result says where it comes from instead of how to do without the menu.
            .children(
                item.shortcut
                    .clone()
                    .filter(|_| item.within.is_none())
                    .map(|keys| {
                        div()
                            .flex_none()
                            .pl(rem_px(12.0))
                            .text_size(rem_px(12.0))
                            .text_color(quiet)
                            .child(keys)
                    }),
            )
            .when(submenu, |r| {
                r.child(icon(AtlasIcon::CaretRight, 11.0, quiet))
            })
    }

    /// Finder's row of tags: a click puts one on or takes it off, a ring marks those set.
    fn render_ctx_dots(&self, dots: &[TagDot], cx: &Context<Self>) -> Div {
        let hovered = self.ctx_menu.as_ref().and_then(|menu| menu.pointer.tag);
        let name = dots
            .iter()
            .find(|dot| Some(dot.id) == hovered)
            .map(|dot| dot.name.clone());
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(rem_px(ROW))
            // The first dot stands under the glyphs of the other rows.
            .pl(rem_px(6.0))
            .pr(rem_px(9.0))
            .children(dots.iter().enumerate().map(|(ix, dot)| {
                let id = dot.id;
                let color = tag_ink(dot.color);
                let set = self.ctx_tag_assigned(id);
                let disc = if hovered == Some(id) { 14.0 } else { 12.0 };
                div()
                    .id(("ctx-dot", ix))
                    .accessibility_id(SharedString::from(format!("ctx-dot-{ix}")))
                    .role(Role::MenuItemCheckBox)
                    .aria_label(dot.name.clone())
                    .aria_toggled(Toggled::from(set))
                    .flex()
                    .flex_none()
                    .size(rem_px(22.0))
                    .items_center()
                    .justify_center()
                    .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                        if let Some(menu) = this.ctx_menu.as_mut() {
                            let tag = &mut menu.pointer.tag;
                            if *over {
                                *tag = Some(id);
                            } else if *tag == Some(id) {
                                *tag = None;
                            }
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_ctx_tag(id, cx)))
                    .child(
                        div()
                            .flex()
                            .size(rem_px(19.0))
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .border(rem_px(1.5))
                            .border_color(color.opacity(if set { 1.0 } else { 0.0 }))
                            .child(div().size(rem_px(disc)).rounded_full().bg(color)),
                    )
            }))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .pl(rem_px(6.0))
                    .truncate()
                    .text_size(rem_px(12.0))
                    .text_color(kit::ink(cx).muted)
                    .children(name),
            )
    }
}

/// What every row of a panel leaves room for in front of its name.
#[derive(Clone, Copy)]
struct Slots {
    ticks: bool,
    glyphs: bool,
}

impl Slots {
    fn of(items: &[CtxItem]) -> Self {
        Self {
            ticks: items.iter().any(|item| matches!(item.act, CtxAct::Tag(_))),
            glyphs: items.iter().any(|item| !matches!(item.glyph, Glyph::None)),
        }
    }
}

fn render_glyph(glyph: &Glyph, color: Hsla, current: bool) -> Option<AnyElement> {
    Some(match glyph {
        Glyph::None => return None,
        Glyph::Icon(kind) => icon(*kind, 16.0, color),
        Glyph::Check => icon(AtlasIcon::Check, 14.0, color),
        Glyph::Image(image) => img(image.clone())
            .size(rem_px(16.0))
            .object_fit(ObjectFit::Contain)
            .into_any_element(),
        Glyph::Dot(rgb) => tag_dot(*rgb, current.then_some(color)),
    })
}

// ── Geometry ─────────────────────────────────────────────────────────────────

/// Height of a panel that shows all its rows. The engine rounds every length to the pixels of
/// the screen (`snap`), which adds up over a menu.
fn panel_height(items: &[CtxItem], filtering: bool, zoom: f32, snap: impl Fn(f32) -> f32) -> f32 {
    let (row, line) = (snap(ROW * zoom), snap(1.0));
    let separator = line + 2.0 * snap(5.0 * zoom);
    let rows: f32 = items
        .iter()
        .map(|item| match item.act {
            CtxAct::Separator => separator,
            _ => row,
        })
        .sum();
    let search = if filtering { row + separator } else { 0.0 };
    2.0 * line + snap(2.0 * PADDING * zoom) + search + rows
}

/// Width its rows ask for, within what a menu may take.
fn level_width(items: &[CtxItem], root: bool, font: &Font, zoom: f32, window: &Window) -> Pixels {
    let text = |text: &SharedString, size: f32| {
        line_width(&shape_text(
            text.clone(),
            font,
            px(size * zoom),
            gpui::black(),
            window,
        ))
    };
    let slots = Slots::of(items);
    let glyphs = if slots.glyphs { 24.0 } else { 0.0 };
    let indent = glyphs + if slots.ticks { 22.0 } else { 0.0 };
    let widest = items
        .iter()
        .map(|item| {
            let trailing = match (&item.within, &item.shortcut, &item.act) {
                (Some(within), ..) => text(within, 12.0).min(110.0 * zoom) + 16.0 * zoom,
                (_, Some(keys), _) => text(keys, 12.0) + 28.0 * zoom,
                (_, _, CtxAct::Submenu(_)) => 36.0 * zoom,
                _ => 0.0,
            };
            text(&item.label, 13.0) + trailing
        })
        .fold(0.0, f32::max);
    let (least, most) = if root { (262.0, 360.0) } else { (220.0, 320.0) };
    // Panel and row padding on both sides, borders, and a pixel for rounding.
    let around = 3.0 + (indent + 2.0 * (PADDING + 9.0)) * zoom;
    px((widest + around).clamp(least * zoom, most * zoom))
}

/// Corner of a menu asked for at `at`: below and to the right of the pointer, on its other
/// side where the window is too short, and wherever it fits when both are.
fn place_root(at: Point<Pixels>, panel: Size<Pixels>, view: Size<Pixels>) -> Point<Pixels> {
    let margin = px(MARGIN);
    let along = |at: Pixels, length: Pixels, room: Pixels| {
        if at + length + margin <= room {
            at.max(margin)
        } else if at - length >= margin {
            at - length
        } else {
            (room - length - margin).max(margin)
        }
    };
    point(
        along(at.x, panel.width, view.width),
        along(at.y, panel.height, view.height),
    )
}

/// Corner of a submenu and the point it grows out of. `back` is how far it reaches over the
/// panel and above the row it belongs to: its first row sits level with that one.
fn place_beside(
    parent: Bounds<Pixels>,
    row: Bounds<Pixels>,
    back: Point<Pixels>,
    panel: Size<Pixels>,
    view: Size<Pixels>,
) -> (Point<Pixels>, Point<Pixels>) {
    let margin = px(MARGIN);
    let (right, left) = (parent.right() - back.x, parent.left() + back.x);
    let on_right = right + panel.width + margin <= view.width;
    let x = if on_right {
        right
    } else {
        (left - panel.width).max(margin)
    };
    let y = (row.top() - back.y)
        .min(view.height - margin - panel.height)
        .max(margin);
    let edge = if on_right { right } else { left };
    (point(x, y), point(edge, row.center().y))
}

/// Distance left to `submenu` when a pointer that was at `apex` heads for it, that is when
/// `at` is inside the triangle between `apex` and the near edge of the submenu.
fn heads_for(apex: Point<Pixels>, at: Point<Pixels>, submenu: Bounds<Pixels>) -> Option<f32> {
    /// The first pixels of a diagonal are too coarse to judge.
    const SLACK: f32 = 4.0;
    let (from, now) = (f32::from(apex.x), f32::from(at.x));
    let near = if f32::from(submenu.left()) > from {
        f32::from(submenu.left())
    } else {
        f32::from(submenu.right())
    };
    let travelled = (now - from) / (near - from);
    if !travelled.is_finite() || travelled <= 0.0 {
        return None;
    }
    let edge = |y: Pixels| f32::from(apex.y) + f32::from(y - apex.y) * travelled;
    let y = f32::from(at.y);
    (y >= edge(submenu.top()) - SLACK && y <= edge(submenu.bottom()) + SLACK)
        .then_some((near - now).abs())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f32, y: f32) -> Point<Pixels> {
        point(px(x), px(y))
    }

    #[test]
    fn menu_opens_on_the_side_that_has_room() {
        let (panel, view) = (size(px(270.0), px(400.0)), size(px(1000.0), px(700.0)));
        assert_eq!(place_root(at(300.0, 100.0), panel, view), at(300.0, 100.0));
        assert_eq!(place_root(at(900.0, 600.0), panel, view), at(630.0, 200.0));
        // No room above nor below: as low as it can, margin included.
        assert_eq!(place_root(at(300.0, 350.0), panel, view), at(300.0, 292.0));
        // A panel taller than the window starts at the margin.
        let tall = size(px(270.0), px(900.0));
        assert_eq!(place_root(at(300.0, 350.0), tall, view), at(300.0, 8.0));
    }

    #[test]
    fn submenu_lines_up_with_its_row_and_stays_inside() {
        let view = size(px(1000.0), px(700.0));
        let panel = size(px(230.0), px(200.0));
        let parent = Bounds {
            origin: at(300.0, 100.0),
            size: size(px(270.0), px(400.0)),
        };
        let row = |y| Bounds {
            origin: at(306.0, y),
            size: size(px(258.0), px(28.0)),
        };
        let back = at(4.0, 6.0);
        let (corner, grows) = place_beside(parent, row(162.0), back, panel, view);
        assert_eq!(corner, at(566.0, 156.0));
        assert_eq!(grows, at(566.0, 176.0));
        let edge = Bounds {
            origin: at(720.0, 100.0),
            ..parent
        };
        let (corner, grows) = place_beside(edge, row(640.0), back, panel, view);
        assert_eq!(corner, at(494.0, 492.0));
        assert_eq!(grows.x, px(724.0));
    }

    #[test]
    fn a_diagonal_towards_the_submenu_is_not_a_change_of_mind() {
        let submenu = Bounds {
            origin: at(566.0, 150.0),
            size: size(px(230.0), px(300.0)),
        };
        let apex = at(400.0, 164.0);
        let left = heads_for(apex, at(480.0, 230.0), submenu);
        assert_eq!(left, Some(86.0));
        // Straight down, back to the left, or past the bottom corner: another row is meant.
        assert_eq!(heads_for(apex, at(400.0, 230.0), submenu), None);
        assert_eq!(heads_for(apex, at(390.0, 170.0), submenu), None);
        assert_eq!(heads_for(apex, at(420.0, 260.0), submenu), None);
        // Same thing towards a submenu that opened on the left.
        let mirrored = Bounds {
            origin: at(74.0, 150.0),
            ..submenu
        };
        assert!(heads_for(apex, at(350.0, 200.0), mirrored).is_some());
    }

    #[test]
    fn heights_add_up_around_separators() {
        let row = || CtxItem::new(CtxAct::Native(1), Glyph::None, "row");
        let items = [row(), CtxItem::separator(), row()];
        let height = |filtering| panel_height(&items, filtering, 1.0, |length| length);
        assert_eq!(height(false), 12.0 + 56.0 + 11.0);
        assert_eq!(height(true) - height(false), 39.0);
        // At 125 % on a screen of 2 pixels a point, margins of 6.25 become 6.
        let snap = |length: f32| (length * 2.0 - 0.5).ceil() / 2.0;
        let snapped = panel_height(&items, false, 1.25, snap);
        assert_eq!(snapped, 2.0 + 12.5 + 70.0 + 13.0);
    }
}
