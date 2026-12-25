//! The Settings sheet: the pages on the left, one of them on the right.
//!
//! The search field keeps the keyboard, so typing always searches. ↑↓ walk the pages, or
//! the rows of the page once → or Tab went into it; ←→ adjust, Space and Enter act and
//! Alt+Backspace resets. Esc goes back one level (list, sub-page, search), then closes.

mod appearance;
mod shortcuts;

pub(crate) use appearance::{accent_if, ring, window_art, WindowColors};

use super::{
    as_typed, current_font, find, t, Category, Control, Drill, Look, SettingDef, SETTINGS,
};
use crate::app::App;
use crate::app_icon;
use crate::ui::icons::{icon, AtlasIcon};
use crate::ui::kit::{self, Ink};
use crate::ui::{personalize, rem_px, text_input, theme_editor};
use atlas_core::search::fuzzy::FuzzyScorer;
use atlas_model::settings::Settings;
use gpui::prelude::*;
use gpui::ColorExt as _;
use gpui::{
    canvas, deferred, div, linear_color_stop, linear_gradient, point, px, size, uniform_list,
    AnyElement, Bounds, Context, DispatchPhase, Div, Entity, Focusable as _, FontWeight, Hsla,
    MouseButton, MouseMoveEvent, MouseUpEvent, Pixels, Role, ScrollHandle, ScrollStrategy,
    SharedString, Stateful, Toggled, WeakEntity, Window,
};
use gpui_component::button::Button;
use gpui_component::input::{
    Enter as InputEnter, Escape as InputEscape, IndentInline, InputEvent, InputState, MoveDown,
    MoveLeft, MoveRight, MoveUp, OutdentInline,
};
use gpui_component::scroll::ScrollableElement;
use gpui_component::tooltip::Tooltip;
use gpui_component::{ActiveTheme, Selectable as _, Sizable as _};
use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

const SHEET_W: f32 = 820.0;
const SHEET_H: f32 = 560.0;
const COLUMN_W: f32 = 200.0;
const CATEGORY_H: f32 = 32.0;
/// Centres the title on the search field of the column, and starts the page level with
/// the first of its categories.
const HEADER_H: f32 = 48.0;
const SIDE: f32 = 20.0;
/// How far a sub-page travels while it comes in.
const SLIDE: f32 = 36.0;
const EDGE_FADE: f32 = 16.0;
const SLIDER_W: f32 = 160.0;
const KNOB: f32 = 18.0;
const MENU_ROWS: usize = 10;
const MENU_ROW_H: f32 = 28.0;
/// Rest on an option this long before the app shows it.
const PREVIEW_DELAY: Duration = Duration::from_millis(120);

/// The sheet is a view of its own: its springs, hovers and selection repaint it alone,
/// never the file panes behind it (as `palette_host.rs` explains).
pub(crate) struct SettingsHost {
    app: WeakEntity<App>,
    rendering: bool,
}

impl Render for SettingsHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.rendering = true;
        let sheet = self
            .app
            .update(cx, |app, cx| app.settings_sheet(window, cx))
            .unwrap_or_else(|_| div().into_any_element());
        self.rendering = false;
        sheet
    }
}

/// Field that searches a list, on the ground it lies on.
fn search_field(input: &Entity<InputState>, ink: Ink) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(rem_px(28.0))
        .pl(rem_px(8.0))
        .pr(rem_px(4.0))
        .gap(rem_px(6.0))
        .rounded(rem_px(kit::ROW_RADIUS))
        .bg(ink.fill)
        .child(icon(AtlasIcon::Search, 13.0, ink.muted))
        .child(
            div().flex_1().min_w(px(0.0)).child(
                text_input::flat(input)
                    .xsmall()
                    .px_0()
                    .text_size(rem_px(13.0))
                    .cleanable(true),
            ),
        )
}

/// Page content that scrolls.
pub(crate) fn scroll_page(
    id: &'static str,
    handle: &ScrollHandle,
    content: impl IntoElement,
    cx: &gpui::App,
) -> AnyElement {
    div()
        .relative()
        .flex_1()
        .min_h(px(0.0))
        .child(
            div()
                .id(id)
                .size_full()
                .overflow_y_scroll()
                .track_scroll(handle)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .px(rem_px(SIDE))
                        .pb(rem_px(SIDE))
                        .child(content),
                ),
        )
        .child(veil(handle, cx))
        .vertical_scrollbar(handle)
        .into_any_element()
}

/// Laid over what scrolls: where it leaves its frame, it melts into the sheet. A fade of
/// the content itself would dissolve its layers one by one.
fn veil(handle: &ScrollHandle, cx: &gpui::App) -> impl IntoElement {
    let handle = handle.clone();
    let mut sheet = cx.theme().popover;
    sheet.alpha = 1.0;
    canvas(
        |_, _, _| {},
        move |area, (), window, _| {
            let above = -handle.offset().y;
            let below = handle.max_offset().y - above;
            for (hidden, angle) in [(above, 180.0), (below, 0.0)] {
                let height = hidden.clamp(px(0.0), px(EDGE_FADE));
                let top = if angle > 0.0 {
                    area.top()
                } else {
                    area.bottom() - height
                };
                window.paint_quad(gpui::fill(
                    Bounds::new(point(area.left(), top), size(area.size.width, height)),
                    linear_gradient(
                        angle,
                        linear_color_stop(sheet, 0.0),
                        linear_color_stop(sheet.opacity(0.0), 1.0),
                    ),
                ));
            }
        },
    )
    .absolute()
    .top_0()
    .bottom_0()
    // Over the rings around pictures, clear of the round corners of the sheet.
    .left(rem_px(SIDE - 4.0))
    .right(rem_px(SIDE - 4.0))
}

/// The buttons of a page that scrolls, always in reach under it.
pub(crate) fn footer(button: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_none()
        .justify_end()
        .px(rem_px(SIDE))
        .pt(rem_px(10.0))
        .pb(rem_px(16.0))
        .child(button)
}

/// A page with little on it: centred in the sheet rather than under its header.
/// Its picture gives way when the sheet is short.
pub(crate) fn centred() -> Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(0.0))
        .items_center()
        .justify_center()
        .px(rem_px(2.0 * SIDE))
        .pb(rem_px(HEADER_H))
        .text_center()
}

/// Scrolls the element it fills into view; the first row brings its heading along.
fn reveal(handle: &ScrollHandle) -> impl IntoElement {
    let handle = handle.clone();
    canvas(
        move |bounds, window, _| {
            let view = handle.bounds();
            let (top, bottom) = (view.top() + px(32.0), view.bottom() - px(12.0));
            let shift = if bounds.top() < top {
                top - bounds.top()
            } else if bounds.bottom() > bottom {
                bottom - bounds.bottom()
            } else {
                return;
            };
            let mut offset = handle.offset();
            offset.y += shift;
            handle.set_offset(offset);
            window.request_animation_frame();
        },
        |_, (), _, _| {},
    )
    .absolute()
    .inset_0()
}

/// A tile and the quiet heading over it.
pub(crate) fn section(
    heading: Option<SharedString>,
    tile: impl IntoElement,
    cx: &gpui::App,
) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(rem_px(6.0))
        .children(heading.map(|text| kit::field_label(text, cx).pl(rem_px(12.0))))
        .child(tile)
}

/// One line of a tile: what it is on the left, what changes it on the right.
/// `fill` marks where the keyboard is; `pressable` lines answer to the pointer anywhere.
pub(crate) fn line(
    id: &str,
    label: SharedString,
    note: Option<AnyElement>,
    fill: Option<Hsla>,
    pressable: bool,
    cx: &gpui::App,
) -> Stateful<Div> {
    let ink = kit::ink(cx);
    let tall = note.is_some();
    div()
        .id(SharedString::from(format!("sp-line-{id}")))
        .group("sp-line")
        .relative()
        .flex()
        .flex_none()
        // What has no room beside its name goes under it.
        .flex_wrap()
        .items_center()
        .min_h(rem_px(38.0))
        .px(rem_px(12.0))
        .py(rem_px(if tall { 8.0 } else { 5.0 }))
        .gap(rem_px(12.0))
        .child(
            div()
                .absolute()
                .inset(rem_px(3.0))
                .rounded(rem_px(kit::ROW_RADIUS))
                .when_some(fill, |block, fill| block.bg(fill))
                .when(pressable, |block| {
                    block.group_hover("sp-line", move |block| block.bg(ink.hover))
                }),
        )
        .child(
            div()
                .relative()
                .flex()
                .flex_col()
                .flex_1()
                .min_w(rem_px(96.0))
                .line_height(rem_px(18.0))
                .child(label)
                .children(note.map(|note| {
                    div()
                        .text_size(rem_px(12.0))
                        .line_height(rem_px(16.0))
                        .text_color(ink.muted)
                        .child(note)
                })),
        )
}

/// A push button and what assistive tools call it.
pub(crate) fn push_button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    button: Button,
) -> Stateful<Div> {
    let id = id.into();
    div()
        .id(id.clone())
        .flex_none()
        .accessibility_id(id)
        .role(Role::Button)
        .aria_label(label.into())
        .child(button)
}

impl App {
    /// Repaint the sheet and nothing behind it.
    pub(crate) fn settings_refresh(&self, cx: &mut gpui::App) {
        if let Some(host) = &self.settings_ui.host {
            cx.notify(host.entity_id());
        }
    }

    pub(crate) fn render_settings(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let host = match &self.settings_ui.host {
            Some(host) => host.clone(),
            None => self.settings_host(cx),
        };
        let focus = self.overlay_focus(cx);
        self.overlay_scrim_custom(
            "scrim-settings",
            cx.entity(),
            |app| {
                // The first click beside an open list only puts the list away.
                if app.settings_menu().is_some() {
                    app.settings_cancel_drill();
                } else {
                    app.close_settings_state();
                }
            },
            focus,
            host.into_any_element(),
            cx,
        )
    }

    fn settings_host(&mut self, cx: &mut Context<Self>) -> Entity<SettingsHost> {
        let app = cx.entity();
        let host = cx.new(|cx| {
            cx.observe(&app, |host: &mut SettingsHost, _, cx| {
                if !host.rendering {
                    cx.notify();
                }
            })
            .detach();
            SettingsHost {
                app: app.downgrade(),
                rendering: false,
            }
        });
        // Which icon themes are installed is only written on the disk.
        let scan = cx.background_spawn(async { super::refresh_icon_inventory() });
        cx.spawn(async move |app, cx| {
            scan.await;
            let _ = app.update(cx, |app, cx| app.settings_refresh(cx));
        })
        .detach();
        self.settings_ui.host = Some(host.clone());
        host
    }

    /// The search field, created with the sheet.
    pub(crate) fn settings_search_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some((input, _)) = &self.settings_ui.search {
            return input.clone();
        }
        let input = text_input::single_line(window, cx, t("sp_search_placeholder"), "");
        let typed = cx.subscribe(&input, |app, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let query = input.read(cx).value().trim().to_owned();
                app.settings_search(query, cx);
            }
        });
        self.settings_ui.search = Some((input.clone(), typed));
        input
    }

    /// Typing shows the matches, wherever the sheet was.
    fn settings_search(&mut self, query: String, cx: &mut Context<Self>) {
        if query == self.settings_ui.query {
            return;
        }
        self.settings_drop_drill(cx);
        let ui = &mut self.settings_ui;
        ui.query = query;
        ui.selected = None;
        ui.scroll.set_offset(gpui::Point::default());
        self.settings_refresh(cx);
    }

    fn settings_clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_search(String::new(), cx);
        let field = self.settings_ui.search.as_ref();
        if let Some(input) = field.map(|(input, _)| input.clone()) {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
    }

    fn settings_show_category(
        &mut self,
        category: Category,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.settings_leave_field(window, cx);
        self.settings_clear_search(window, cx);
        self.settings_drop_drill(cx);
        let ui = &mut self.settings_ui;
        ui.category = category;
        ui.selected = None;
        ui.scroll.set_offset(gpui::Point::default());
        self.settings_refresh(cx);
    }

    /// The pop-up list that is open, if one is.
    fn settings_menu(&self) -> Option<&Drill> {
        self.settings_ui
            .drill
            .as_ref()
            .filter(|drill| !drill.is_page())
    }

    /// The sub-page that is open, if one is.
    fn settings_page(&self) -> Option<&'static SettingDef> {
        let drill = self.settings_ui.drill.as_ref()?;
        find(drill.setting).filter(|def| def.opens_page())
    }

    /// Row the keyboard acts on: the one the arrows reached, or the best match of a search.
    pub(crate) fn settings_current(&self) -> Option<&'static str> {
        let ui = &self.settings_ui;
        match ui.selected {
            None if !ui.query.is_empty() => ui.rows.first().copied(),
            selected => selected,
        }
    }

    // ── sheet ───────────────────────────────────────────────────────────────

    fn settings_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let instant = self.still();
        if let Some(def) = self.settings_ui.focus_id.take().and_then(find) {
            self.settings_ui.selected = Some(def.id);
            self.settings_ui.reveal = true;
            if def.opens_page() {
                self.settings_open(def, window, cx);
                // Opened on this page: nothing to slide away from.
                self.settings_ui.visit = 0;
            }
        }
        self.settings_sync_color(window, cx);
        let (ease, boost) = crate::app::scroll_smooth_params(self.state.settings.scroll_smoothness);
        self.settings_ui.scroll.set_smooth(ease, boost);
        self.settings_ui.page_scroll.set_smooth(ease, boost);
        let openness = kit::appear("settings-sheet", kit::SHEET, instant, window, cx);
        let room = kit::sheet_room(SHEET_W, window);
        // Without their names, the categories leave the search field to the title's line.
        let narrow = kit::narrow(window);
        let column = self.settings_column(narrow, instant, window, cx);
        let pane = self.settings_pane(narrow, instant, window, cx);
        self.settings_ui.reveal = false;
        let menu_open = self.settings_menu().is_some();
        let sheet = div()
            .id("settings")
            .relative()
            .flex()
            .w(rem_px(SHEET_W))
            .max_w(room.width)
            .h(rem_px(SHEET_H))
            .max_h(room.height)
            .text_size(rem_px(13.0))
            // A font being tried on dresses the workspace, not the list it is read in.
            .font_family(current_font(self))
            .occlude()
            .capture_action(cx.listener(|app, _: &MoveUp, window, cx| {
                cx.stop_propagation();
                app.settings_vertical(-1, window, cx);
            }))
            .capture_action(cx.listener(|app, _: &MoveDown, window, cx| {
                cx.stop_propagation();
                app.settings_vertical(1, window, cx);
            }))
            .capture_action(cx.listener(|app, _: &MoveLeft, window, cx| {
                if app.settings_horizontal(-1, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|app, _: &MoveRight, window, cx| {
                if app.settings_horizontal(1, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|app, action: &InputEnter, window, cx| {
                if !action.secondary {
                    cx.stop_propagation();
                    app.settings_enter(window, cx);
                }
            }))
            .capture_action(cx.listener(|app, _: &IndentInline, window, cx| {
                cx.stop_propagation();
                app.settings_tab(window, cx);
            }))
            .capture_action(cx.listener(|app, _: &OutdentInline, window, cx| {
                cx.stop_propagation();
                app.settings_tab(window, cx);
            }))
            .capture_action(cx.listener(|app, _: &InputEscape, window, cx| {
                cx.stop_propagation();
                app.settings_escape(window, cx);
            }))
            .capture_key_down(cx.listener(|app, event: &gpui::KeyDownEvent, window, cx| {
                if app.command_shortcut_capture.is_some() {
                    return;
                }
                let key = &event.keystroke;
                let handled = match key.key.as_str() {
                    "escape" => {
                        app.settings_escape(window, cx);
                        true
                    }
                    "backspace" if key.modifiers.alt => {
                        app.settings_reset_current(cx);
                        true
                    }
                    "space" if !key.modifiers.modified() => app.settings_space(window, cx),
                    _ => false,
                };
                if handled {
                    cx.stop_propagation();
                }
            }))
            // A click on the sheet must never reach the scrim, which closes it.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(column)
            .child(pane)
            .when(menu_open, |sheet| {
                // While a list is open the sheet is inert: a click next to it closes it.
                sheet.child(
                    div()
                        .id("settings-menu-blocker")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|app, _, _, cx| {
                                cx.stop_propagation();
                                app.settings_back(cx);
                            }),
                        ),
                )
            });
        kit::sheet_motion(kit::floating(sheet, kit::CARD_RADIUS, cx), openness).into_any_element()
    }

    fn settings_column(
        &mut self,
        narrow: bool,
        instant: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let ink = kit::ink(cx);
        let on_accent = cx.theme().accent_foreground;
        let input = self.settings_search_input(window, cx);
        let searching = !self.settings_ui.query.is_empty() && self.settings_page().is_none();
        let at = Category::ALL
            .iter()
            .position(|category| *category == self.settings_ui.category)
            .unwrap_or_default();
        let pill = kit::glide("settings-pill", at as f32, kit::GLIDE, instant, window, cx);
        let mut face = Some(self.settings_face(20.0, window, cx).1);
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(rem_px(if narrow { 53.0 } else { COLUMN_W }))
            .h_full()
            .p(rem_px(10.0))
            .gap(rem_px(10.0))
            // Inside the sheet's own one-pixel border.
            .rounded_l(rem_px(kit::CARD_RADIUS - 1.0))
            .rounded_smoothing_ios()
            .bg(ink.fill)
            .border_r_1()
            .border_color(ink.hairline)
            .when(!narrow, |column| column.child(search_field(&input, ink)))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .when(!searching, |list| {
                        list.child(
                            div()
                                .absolute()
                                .left_0()
                                .right_0()
                                .top(rem_px(pill * CATEGORY_H))
                                .h(rem_px(CATEGORY_H))
                                .rounded(rem_px(kit::ROW_RADIUS))
                                .bg(ink.accent),
                        )
                    })
                    .children(
                        Category::ALL
                            .into_iter()
                            .enumerate()
                            .map(|(index, category)| {
                                let (glyph, hue) = category.tile();
                                let on = !searching && (pill - index as f32).abs() < 0.5;
                                div()
                                    .id(("settings-category", index))
                                    .accessibility_id(SharedString::from(format!("sp-cat-{index}")))
                                    .role(Role::Tab)
                                    .aria_label(category.title())
                                    .aria_selected(!searching && index == at)
                                    .relative()
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .h(rem_px(CATEGORY_H))
                                    .px(rem_px(if narrow { 6.0 } else { 8.0 }))
                                    .gap(rem_px(8.0))
                                    .rounded(rem_px(kit::ROW_RADIUS))
                                    .when(narrow, |row| {
                                        row.tooltip(move |window, cx| {
                                            Tooltip::new(category.title()).build(window, cx)
                                        })
                                    })
                                    .when(searching || index != at, |row| {
                                        row.hover(move |row| row.bg(ink.hover))
                                    })
                                    // The first one, the profile, has a face. Outlined there, or a
                                    // blue one would sink into a blue accent.
                                    .child(
                                        face.take()
                                            .unwrap_or_else(|| kit::glyph_tile(glyph, hue, 20.0))
                                            .when(on, |tile| {
                                                let edge = on_accent.opacity(0.35);
                                                tile.border_1().border_color(edge)
                                            }),
                                    )
                                    .when(!narrow, |row| {
                                        row.child(
                                            div()
                                                .flex_1()
                                                .min_w(px(0.0))
                                                .truncate()
                                                .text_color(if on { on_accent } else { ink.fg })
                                                .child(category.title()),
                                        )
                                    })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |app, _, window, cx| {
                                            cx.stop_propagation();
                                            app.settings_show_category(category, window, cx);
                                        }),
                                    )
                            }),
                    ),
            )
    }

    fn settings_pane(
        &mut self,
        narrow: bool,
        instant: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ink = kit::ink(cx);
        let page = self.settings_page();
        let title = match page {
            Some(def) => def.title(),
            None if !self.settings_ui.query.is_empty() => t("sp_results"),
            None => self.settings_ui.category.title(),
        };
        let content = match page.map(|def| def.id) {
            None => self.settings_rows_page(instant, window, cx),
            Some("theme") => self.settings_theme_page(cx),
            Some("shortcuts") => self.settings_shortcuts_page(cx),
            Some(_) => self.settings_theme_editor_page(cx),
        };
        let field = page.and_then(|_| self.settings_ui.drill.as_ref()?.input.clone());
        let field = field.or_else(|| narrow.then(|| self.settings_search_input(window, cx)));
        let visit = self.settings_ui.visit;
        let left = if visit == 0 {
            0.0
        } else {
            1.0 - kit::appear(("settings-slide", visit), kit::PANEL, instant, window, cx)
        };
        let from = if self.settings_ui.back { -SLIDE } else { SLIDE };
        div()
            .id(("settings-page", visit))
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.0))
            .h_full()
            .opacity(1.0 - left.clamp(0.0, 1.0))
            .paint_offset(gpui::point(px(from * left), px(0.0)))
            .fade_out(kit::PAGE_EXIT)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(rem_px(HEADER_H))
                    .pl(rem_px(if page.is_some() { 12.0 } else { SIDE }))
                    .pr(rem_px(12.0))
                    .gap(rem_px(4.0))
                    .when(page.is_some(), |header| {
                        header.child(
                            kit::tool_button(
                                "settings-back",
                                AtlasIcon::CaretLeft,
                                false,
                                true,
                                cx,
                            )
                            .accessibility_id("sp-back")
                            .role(Role::Button)
                            .aria_label(t("sp_back"))
                            .on_click(cx.listener(
                                |app, _, window, cx| {
                                    app.settings_leave_field(window, cx);
                                    app.settings_back(cx);
                                },
                            )),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .truncate()
                            .text_size(rem_px(17.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .children(field.map(|input| {
                        search_field(&input, ink)
                            .w(rem_px(if narrow { 160.0 } else { 208.0 }))
                            .mr(rem_px(4.0))
                    }))
                    .child(
                        kit::tool_button("settings-close", AtlasIcon::X, false, true, cx)
                            .accessibility_id("sp-close")
                            .role(Role::Button)
                            .aria_label(t("sp_close"))
                            .on_click(
                                cx.listener(|app, _, window, cx| app.settings_close(window, cx)),
                            ),
                    ),
            )
            .child(content)
            .into_any_element()
    }

    // ── rows ────────────────────────────────────────────────────────────────

    /// What the page shows, tile by tile: its groups, or the matches page by page.
    fn settings_tiles(&mut self) -> Vec<(Option<SharedString>, Vec<&'static SettingDef>)> {
        let ui = &self.settings_ui;
        if ui.query.is_empty() {
            let on_page = SETTINGS
                .iter()
                .filter(|def| def.category == ui.category && self.setting_applies(def))
                // The version is told in the header of its page.
                .filter(|def| !matches!(def.control, Control::Info { .. }))
                .collect::<Vec<_>>();
            return on_page
                .chunk_by(|a, b| a.group == b.group)
                .filter_map(|tile| Some((tile.first()?.heading(), tile.to_vec())))
                .collect();
        }
        let query = ui.query.clone();
        let mut tiles: Vec<(Category, Vec<&'static SettingDef>)> = Vec::new();
        for def in self.settings_matches(&query) {
            match tiles.iter_mut().find(|(page, _)| *page == def.category) {
                Some((_, tile)) => tile.push(def),
                None => tiles.push((def.category, vec![def])),
            }
        }
        tiles
            .into_iter()
            .map(|(page, tile)| (Some(page.title()), tile))
            .collect()
    }

    /// Settings that match `query`, best first: by title, else by every word somewhere.
    fn settings_matches(&mut self, query: &str) -> Vec<&'static SettingDef> {
        let Some(pattern) = FuzzyScorer::parse_pattern(&as_typed(query)) else {
            return Vec::new();
        };
        let mut hits: Vec<(u32, &'static SettingDef)> = SETTINGS
            .iter()
            .filter_map(|def| {
                let score = self
                    .fuzzy_scorer
                    .score_pattern(&pattern, &as_typed(&def.title()))
                    .map(|score| score + 20)
                    .or_else(|| def.words_match(query).then_some(1))?;
                Some((score, def))
            })
            .collect();
        // Stable: equal scores keep the order of the pages.
        hits.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
        let hits = hits.into_iter().map(|(_, def)| def);
        hits.filter(|def| self.setting_applies(def)).collect()
    }

    fn settings_rows_page(
        &mut self,
        instant: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let defaults = Settings::default();
        let tiles = self.settings_tiles();
        self.settings_ui.rows = tiles
            .iter()
            .flat_map(|(_, tile)| tile)
            .flat_map(|def| {
                let color = self.settings_ui.color.as_ref();
                let mixer: &[&str] = if color.is_some_and(|color| color.is_under(def.id)) {
                    &theme_editor::MIXER
                } else {
                    &[]
                };
                std::iter::once(def.id).chain(mixer.iter().copied())
            })
            .collect();
        if tiles.is_empty() {
            return empty_results(&self.settings_ui.query, cx);
        }
        let header = match self.settings_ui.category {
            _ if !self.settings_ui.query.is_empty() => None,
            Category::About => {
                let logo = app_icon::logo(&self.state.settings, 72.0, window, cx);
                let version = atlas_core::update::APP_VERSION;
                let (label, credit) = (t("sp_version"), t("sp_redesign"));
                let version = format!("{label} {version} · {credit}");
                Some(page_header(logo, "Atlas".into(), version.into(), cx))
            }
            Category::Profile => {
                let (name, face) = self.settings_face(72.0, window, cx);
                Some(page_header(face, name, t("welcome_profile_text"), cx))
            }
            _ => None,
        };
        let mut content = div().flex().flex_col().gap(rem_px(20.0)).children(header);
        for (heading, tile) in tiles {
            let mut rows = Vec::with_capacity(tile.len());
            for def in tile {
                rows.push(self.settings_row(def, &defaults, instant, window, cx));
                let color = self.settings_ui.color.as_ref();
                if color.is_some_and(|color| color.is_under(def.id)) {
                    rows.extend(self.settings_mixer(cx));
                }
            }
            content = content.child(section(heading, kit::group(rows, cx), cx));
        }
        scroll_page("settings-scroll", &self.settings_ui.scroll, content, cx)
    }

    /// Marks a line the keyboard has just reached, so it scrolls into view.
    pub(crate) fn settings_reveal(&self, current: bool, page: bool) -> Option<impl IntoElement> {
        let ui = &self.settings_ui;
        (current && ui.reveal).then(|| reveal(if page { &ui.page_scroll } else { &ui.scroll }))
    }

    fn settings_row(
        &mut self,
        def: &'static SettingDef,
        defaults: &Settings,
        instant: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ink = kit::ink(cx);
        let current = self.settings_current() == Some(def.id);
        let pressable = def.opens_page()
            || matches!(def.control, Control::Action { .. }) && def.category == Category::About;
        let control = self.settings_control(def, instant, window, cx);
        let note = match &def.control {
            // Dots and pictures do not tell their names.
            Control::Segmented {
                look: Look::Colors | Look::Icons,
                labels,
                get,
                ..
            } => labels().get(get(self)).cloned(),
            _ => def.desc(),
        };
        line(
            def.id,
            def.title(),
            note.map(IntoElement::into_any_element),
            current.then_some(ink.hover),
            pressable,
            cx,
        )
        .children(self.settings_reveal(current, false))
        .when(def.is_modified(self, defaults), |row| {
            row.child(
                div()
                    .id(SharedString::from(format!("sp-reset-{}", def.id)))
                    .relative()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(rem_px(22.0))
                    .rounded(rem_px(6.0))
                    .opacity(if current { 1.0 } else { 0.0 })
                    .group_hover("sp-line", |button| button.opacity(1.0))
                    .hover(move |button| button.bg(ink.hover))
                    .tooltip(|window, cx| Tooltip::new(t("sp_reset")).build(window, cx))
                    .child(icon(AtlasIcon::ArrowCounterClockwise, 13.0, ink.muted))
                    .on_click(cx.listener(move |app, _, _, cx| app.settings_reset(def, cx))),
            )
        })
        .child(
            div()
                .relative()
                .flex()
                .flex_none()
                .max_w_full()
                .child(control),
        )
        .when(pressable, |row| {
            row.accessibility_id(SharedString::from(format!("sp-row-{}", def.id)))
                .role(Role::Button)
                .aria_label(def.title())
                .on_click(
                    cx.listener(move |app, _, window, cx| app.settings_activate(def, window, cx)),
                )
        })
        .into_any_element()
    }

    fn settings_control(
        &mut self,
        def: &'static SettingDef,
        instant: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ink = kit::ink(cx);
        let id = SharedString::from(format!("sp-row-{}", def.id));
        match &def.control {
            Control::Toggle { get, .. } => {
                let on = get(self);
                kit::switch(id.clone(), on, instant, window, cx)
                    .accessibility_id(id)
                    .role(Role::Switch)
                    .aria_label(def.title())
                    .aria_toggled(if on { Toggled::True } else { Toggled::False })
                    .on_click(
                        cx.listener(move |app, _, window, cx| {
                            app.settings_activate(def, window, cx)
                        }),
                    )
                    .into_any_element()
            }
            Control::Slider(slider) => {
                let value = match self.settings_ui.drag {
                    Some((held, Some(pending))) if held == def.id => pending,
                    _ => (slider.get)(self),
                };
                let text = slider.unit.text(value);
                self.settings_slider(def.id, def.title(), slider.fraction(value), text, None, cx)
            }
            Control::Segmented {
                look: Look::Windows,
                labels,
                get,
                ..
            } => self.settings_looks(def, &labels(), get(self), cx),
            Control::Segmented {
                look: Look::Colors,
                labels,
                get,
                ..
            } => self.settings_dots(def, labels(), get(self), cx),
            Control::Segmented {
                look: Look::Icons, ..
            } => {
                let pick = cx.processor(move |app, id: &str, _, cx| {
                    app.settings_choose(def, app_icon::position(id), cx);
                });
                personalize::icons(&self.state.settings, 48.0, None, Rc::new(pick), window, cx)
                    .into_any_element()
            }
            Control::Segmented {
                labels, icons, get, ..
            } => {
                let segments: Vec<_> = labels()
                    .into_iter()
                    .enumerate()
                    .map(|(index, label)| kit::Segment {
                        icon: icons.get(index).copied(),
                        label,
                    })
                    .collect();
                let spelled = if icons.is_empty() {
                    kit::SegmentLabels::Always
                } else {
                    kit::SegmentLabels::Selected
                };
                let app = cx.entity();
                kit::segmented(
                    id.clone(),
                    get(self),
                    segments,
                    spelled,
                    instant,
                    Rc::new(move |index, _, cx| {
                        app.update(cx, |app, cx| app.settings_choose(def, index, cx));
                    }),
                    window,
                    cx,
                )
                .accessibility_id(id)
                .role(Role::RadioGroup)
                .aria_label(def.title())
                .rounded(rem_px(kit::ROW_RADIUS))
                .bg(ink.fill)
                .into_any_element()
            }
            Control::Choice { label, .. } if def.opens_page() => div()
                .flex()
                .items_center()
                .gap(rem_px(6.0))
                .text_color(ink.muted)
                .child(label(self))
                .child(icon(AtlasIcon::CaretRight, 12.0, ink.muted))
                .into_any_element(),
            Control::Choice { label, .. } => {
                let open = self
                    .settings_menu()
                    .is_some_and(|menu| menu.setting == def.id);
                let label = label(self);
                let list = open.then(|| self.settings_menu_panel(instant, window, cx));
                let button = Button::new("open")
                    .small()
                    .dropdown_caret(true)
                    .selected(open)
                    .max_w(rem_px(240.0))
                    .child(div().min_w(px(0.0)).truncate().child(label.clone()))
                    .on_click(cx.listener(move |app, _, window, cx| {
                        app.settings_open(def, window, cx);
                    }));
                push_button(id, def.title(), button)
                    .aria_value(label)
                    .aria_expanded(open)
                    .relative()
                    .children(list.map(|list| {
                        // Its top right corner, just under the button.
                        div().absolute().right_0().top_full().pt(rem_px(4.0)).child(
                            deferred(
                                gpui::anchored()
                                    .anchor(gpui::Anchor::TopRight)
                                    .snap_to_window_with_margin(px(8.0))
                                    .child(list),
                            )
                            .priority(1),
                        )
                    }))
                    .into_any_element()
            }
            Control::Action { external: true, .. } => {
                icon(AtlasIcon::ArrowUpRight, 13.0, ink.muted).into_any_element()
            }
            Control::Action { .. } if def.category != Category::About => push_button(
                id,
                def.title(),
                Button::new("open")
                    .small()
                    .label(t("sp_open"))
                    .on_click(cx.listener(move |app, _, window, cx| {
                        app.settings_activate(def, window, cx);
                    })),
            )
            .into_any_element(),
            Control::Action { .. } | Control::Page => {
                icon(AtlasIcon::CaretRight, 12.0, ink.muted).into_any_element()
            }
            Control::Info { value } => div()
                .text_color(ink.muted)
                .child(value(self))
                .into_any_element(),
            Control::Name => {
                let input = self.settings_name_input(window, cx);
                div()
                    .w(rem_px(220.0))
                    .child(text_input::bordered(&input).small())
                    .into_any_element()
            }
            Control::Picture => {
                let choices = self.settings_pictures(window, cx);
                let reached = self.settings_current() == Some(def.id);
                let reached = reached.then_some(self.settings_ui.button);
                let pick = cx.processor(|app, from, _, cx| app.change_profile_picture(from, cx));
                personalize::picture_buttons(choices, reached, Rc::new(pick), cx).into_any_element()
            }
        }
    }

    // ── profile ─────────────────────────────────────────────────────────────

    /// The name and the face of the profile, following what is being typed.
    fn settings_face(
        &self,
        size: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (SharedString, Div) {
        let (name, color, picture) = self.profile_face(self.state.profiles.active_idx);
        let typed = self.settings_ui.typed_name.as_deref().map(str::trim);
        let name = typed.filter(|typed| !typed.is_empty()).unwrap_or(&name);
        let face = personalize::avatar(name, color, picture, size, window, cx);
        (name.to_owned().into(), face)
    }

    fn settings_pictures(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<(personalize::Picture, &'static str)> {
        let (_, _, picture) = self.profile_face(self.state.profiles.active_idx);
        personalize::picture_choices(picture.is_some(), window, cx)
    }

    fn settings_name_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some((input, _)) = &self.settings_ui.name {
            return input.clone();
        }
        let name = self.state.profiles.active().name.clone();
        let input = text_input::single_line(window, cx, t("sp_profile_name"), name);
        let typed = cx.subscribe_in(
            &input,
            window,
            |app, input, event, window, cx| match event {
                InputEvent::Change => {
                    app.settings_ui.typed_name = Some(input.read(cx).value().to_string());
                    app.settings_refresh(cx);
                }
                InputEvent::Blur => app.settings_read_name(window, cx),
                _ => {}
            },
        );
        self.settings_ui.name = Some((input.clone(), typed));
        input
    }

    /// Keep the name in the field, which then shows the one in use: an empty one is not kept.
    fn settings_read_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self.settings_ui.name_input().cloned() else {
            return;
        };
        self.settings_ui.typed_name = Some(input.read(cx).value().to_string());
        self.keep_profile_name();
        let name = self.state.profiles.active().name.clone();
        input.update(cx, |input, cx| input.set_value(name, window, cx));
        cx.notify();
    }

    /// Whether the keyboard is in a field of the page: a code, a name.
    pub(crate) fn settings_in_field(&self, window: &Window, cx: &gpui::App) -> bool {
        let ui = &self.settings_ui;
        let name = ui.name_input();
        let code = ui.color.as_ref().map(|color| &color.input);
        let mut fields = name.into_iter().chain(code);
        fields.any(|input| input.read(cx).focus_handle(cx).is_focused(window))
    }

    /// A slider and its value. `stops` colour the track itself, for mixing a colour.
    pub(crate) fn settings_slider(
        &self,
        id: &'static str,
        label: SharedString,
        fraction: f32,
        text: String,
        stops: Option<Vec<Hsla>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ink = kit::ink(cx);
        let held = matches!(self.settings_ui.drag, Some((held, _)) if held == id);
        let width = if stops.is_some() { 240.0 } else { SLIDER_W };
        let travel = width - KNOB;
        let bounds = Rc::new(Cell::new(Bounds::<Pixels>::default()));
        let app = cx.entity();
        let tracker = {
            let bounds = bounds.clone();
            canvas(
                move |area, _, _| bounds.set(area),
                move |area, (), window, _| {
                    if !held {
                        return;
                    }
                    // Listening on the window keeps the knob in hand outside the track.
                    let moved = app.clone();
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                        if phase == DispatchPhase::Bubble {
                            moved.update(cx, |app, cx| {
                                app.settings_drag_to(id, event.position.x, area, window, cx);
                            });
                        }
                    });
                    window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                        if phase == DispatchPhase::Bubble {
                            app.update(cx, |app, cx| app.settings_end_drag(cx));
                        }
                    });
                },
            )
            .absolute()
            .inset_0()
        };
        let track = match stops {
            Some(stops) => appearance::gradient_track(stops, ink.pressed).into_any_element(),
            None => div()
                .w_full()
                .h(rem_px(4.0))
                .rounded_full()
                .bg(ink.pressed)
                .child(
                    div()
                        .h_full()
                        .w(rem_px(KNOB / 2.0 + fraction * travel))
                        .rounded_full()
                        .bg(ink.accent),
                )
                .into_any_element(),
        };
        let slider = SharedString::from(format!("sp-slider-{id}"));
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(rem_px(10.0))
            .child(
                div()
                    .id(slider.clone())
                    .accessibility_id(slider)
                    .role(Role::Slider)
                    .aria_label(label)
                    .aria_value(text.clone())
                    .aria_numeric_value(f64::from(fraction))
                    .relative()
                    .flex()
                    .flex_none()
                    .items_center()
                    .w(rem_px(width))
                    .h(rem_px(KNOB + 4.0))
                    .child(track)
                    .child(
                        div()
                            .absolute()
                            .top(rem_px(2.0))
                            .left(rem_px(fraction * travel))
                            .size(rem_px(KNOB))
                            .rounded_full()
                            .bg(gpui::white())
                            .shadow(kit::art_shadow()),
                    )
                    .child(tracker)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |app, event: &gpui::MouseDownEvent, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            app.settings_ui.drag = Some((id, None));
                            app.settings_drag_to(id, event.position.x, bounds.get(), window, cx);
                        }),
                    ),
            )
            .child(
                div()
                    .w(rem_px(48.0))
                    .text_right()
                    .text_size(rem_px(12.0))
                    .whitespace_nowrap()
                    .text_color(if held { ink.fg } else { ink.muted })
                    .child(text),
            )
            .into_any_element()
    }

    // ── pop-up list ─────────────────────────────────────────────────────────

    fn settings_menu_panel(
        &mut self,
        instant: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ink = kit::ink(cx);
        let (count, field) = self.settings_menu().map_or((0, None), |menu| {
            (
                menu.shown.len(),
                menu.input.as_ref().map(|input| search_field(input, ink)),
            )
        });
        let rows = uniform_list(
            "settings-options",
            count,
            cx.processor(|app: &mut App, range: Range<usize>, _, cx| {
                range
                    .filter_map(|index| app.settings_menu_row(index, cx))
                    .collect::<Vec<_>>()
            }),
        )
        .h(rem_px(MENU_ROW_H * count.min(MENU_ROWS) as f32))
        .track_scroll(&self.settings_ui.list_scroll);
        kit::menu_panel("settings-menu", instant, window, cx)
            .w(rem_px(240.0))
            .gap(rem_px(5.0))
            .role(Role::ListBox)
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .children(field)
            .child(if count == 0 {
                div()
                    .py(rem_px(10.0))
                    .text_center()
                    .text_color(ink.muted)
                    .child(t("sp_no_results"))
                    .into_any_element()
            } else {
                rows.into_any_element()
            })
            .into_any_element()
    }

    fn settings_menu_row(&mut self, index: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ink = kit::ink(cx);
        let on_accent = cx.theme().accent_foreground;
        let menu = self.settings_menu()?;
        let highlighted = menu.selected == index;
        let picked = match find(menu.setting).map(|def| &def.control) {
            Some(Control::Choice { current, .. }) => current(self),
            _ => return None,
        };
        let option = menu.option(index)?;
        let quiet = if highlighted { on_accent } else { ink.muted };
        Some(
            kit::menu_row(("settings-option", index), highlighted, true, cx)
                .w_full()
                .accessibility_id(SharedString::from(format!("sp-opt-{index}")))
                .role(Role::ListBoxOption)
                .aria_label(option.label.clone())
                .aria_selected(option.id == picked)
                .child(
                    div()
                        .flex_none()
                        .w(rem_px(13.0))
                        .children((option.id == picked).then(|| {
                            let color = if highlighted { on_accent } else { ink.fg };
                            icon(AtlasIcon::Check, 13.0, color)
                        })),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .truncate()
                        .when_some(option.font.clone(), |label, font| label.font_family(font))
                        .child(option.label.clone()),
                )
                .children(option.detail.clone().map(|detail| {
                    div()
                        .flex_none()
                        .text_size(rem_px(12.0))
                        .text_color(quiet)
                        .child(detail)
                }))
                .on_hover(cx.listener(move |app, hovered: &bool, _, cx| {
                    if *hovered {
                        app.settings_highlight(index, cx);
                    }
                }))
                .on_click(cx.listener(move |app, _, _, cx| app.settings_pick(index, cx)))
                .into_any_element(),
        )
    }

    // ── keyboard ────────────────────────────────────────────────────────────

    fn settings_vertical(&mut self, dir: isize, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_leave_field(window, cx);
        match self.settings_ui.drill.as_ref().map(|drill| drill.setting) {
            None | Some("theme-editor") => {}
            Some("theme") => return self.settings_step_theme(0, dir, cx),
            Some(_) => {
                let Some(drill) = &self.settings_ui.drill else {
                    return;
                };
                let next = wrap(drill.selected, dir, drill.shown.len());
                if drill.is_page() {
                    self.settings_scroll_to_shortcut(next);
                } else {
                    self.settings_ui
                        .list_scroll
                        .scroll_to_item(next, ScrollStrategy::Nearest);
                }
                return self.settings_highlight(next, cx);
            }
        }
        let current = self.settings_current();
        let ui = &mut self.settings_ui;
        let at = current.and_then(|id| ui.rows.iter().position(|row| *row == id));
        if let Some(at) = at {
            ui.selected = ui.rows.get(wrap(at, dir, ui.rows.len())).copied();
            ui.reveal = true;
        } else if ui.drill.is_some() {
            ui.selected = ui.rows.first().copied();
        } else {
            let at = Category::ALL
                .iter()
                .position(|page| *page == ui.category)
                .unwrap_or_default();
            if let Some(page) = Category::ALL.get(at.saturating_add_signed(dir)) {
                ui.category = *page;
                ui.scroll.set_offset(gpui::Point::default());
            }
        }
        self.settings_refresh(cx);
    }

    /// ← and →. `false` leaves the key to the text field.
    fn settings_horizontal(
        &mut self,
        dir: i32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.settings_in_field(window, cx) {
            return false;
        }
        match self.settings_ui.drill.as_ref() {
            Some(drill) if drill.setting == "theme" => {
                self.settings_step_theme(dir as isize, 0, cx);
                return true;
            }
            Some(drill) if drill.setting != "theme-editor" => {
                // An empty field has no text to move in: ← goes back.
                let empty = |input: &Entity<InputState>| input.read(cx).value().is_empty();
                let back = dir < 0 && drill.input.as_ref().is_none_or(empty);
                if back {
                    self.settings_back(cx);
                }
                return back;
            }
            _ => {}
        }
        let typing = !self.settings_ui.query.is_empty();
        let Some(id) = self.settings_current() else {
            if dir > 0 && !typing {
                self.settings_tab(window, cx);
                return true;
            }
            if self.settings_ui.drill.is_some() && dir < 0 {
                self.settings_back(cx);
                return true;
            }
            return false;
        };
        let adjusted = match find(id) {
            Some(def) => self.settings_adjust(def, dir, window, cx),
            None => self.settings_nudge_color(id, dir, window, cx),
        };
        if adjusted || typing {
            return adjusted;
        }
        if dir < 0 {
            if self.settings_ui.drill.is_some() {
                self.settings_back(cx);
            } else {
                self.settings_ui.selected = None;
                self.settings_refresh(cx);
            }
        }
        true
    }

    /// Move a row's value one step; `false` when it has none.
    fn settings_adjust(
        &mut self,
        def: &'static SettingDef,
        dir: i32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match &def.control {
            Control::Slider(slider) => {
                let value = slider.snap((slider.get)(self) + slider.step * dir as f32);
                (slider.set)(self, value);
            }
            Control::Toggle { get, set, .. } => {
                if get(self) != (dir > 0) {
                    set(self, dir > 0);
                }
            }
            Control::Segmented { labels, get, .. } => {
                let last = labels().len().saturating_sub(1);
                let next = get(self).saturating_add_signed(dir as isize).min(last);
                self.settings_choose(def, next, cx);
                return true;
            }
            Control::Choice { .. } | Control::Page if dir > 0 => {
                self.settings_open(def, window, cx);
                return true;
            }
            Control::Name if dir > 0 => {
                self.settings_activate(def, window, cx);
                return true;
            }
            Control::Picture => {
                let last = self.settings_pictures(window, cx).len().saturating_sub(1);
                let at = self.settings_ui.button.min(last);
                let next = at.saturating_add_signed(dir as isize).min(last);
                self.settings_ui.button = next;
                self.settings_refresh(cx);
                // Before the first one is the list of pages.
                return next != at || dir > 0;
            }
            _ => return false,
        }
        self.settings_after_change(cx);
        true
    }

    fn settings_choose(&mut self, def: &'static SettingDef, index: usize, cx: &mut Context<Self>) {
        if let Control::Segmented { set, .. } = &def.control {
            set(self, index);
            self.settings_after_change(cx);
        }
    }

    /// Out of a field of the page, back to the one that searches. What was typed is kept as
    /// the keyboard leaves.
    pub(crate) fn settings_leave_field(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let leaving = self.settings_in_field(window, cx);
        if leaving {
            self.settings_read_code(true, window, cx);
            self.settings_read_name(window, cx);
            let search = self.settings_search_input(window, cx);
            search.update(cx, |input, cx| input.focus(window, cx));
            self.settings_refresh(cx);
        }
        leaving
    }

    /// Between the list of pages and the rows of the page; on a sub-page, between its own
    /// field and the one that searches everything.
    fn settings_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(drill) = &self.settings_ui.drill {
            let editor = self.settings_ui.color.as_ref().map(|color| &color.input);
            let Some(field) = drill.input.as_ref().or(editor).cloned() else {
                return;
            };
            if !drill.is_page() {
                return;
            }
            let there = field.read(cx).focus_handle(cx).is_focused(window);
            let next = if there {
                self.settings_search_input(window, cx)
            } else {
                field
            };
            next.update(cx, |input, cx| input.focus(window, cx));
            self.settings_refresh(cx);
            return;
        }
        self.settings_leave_field(window, cx);
        let ui = &mut self.settings_ui;
        ui.selected = match ui.selected {
            Some(_) => None,
            None => ui.rows.first().copied(),
        };
        ui.reveal = true;
        self.settings_refresh(cx);
    }

    fn settings_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_leave_field(window, cx) {
            return;
        }
        match self.settings_ui.drill.as_ref() {
            Some(drill) if drill.setting == "shortcuts" => self.settings_record_selected(cx),
            Some(drill) if drill.setting == "theme-editor" => {
                if self.settings_ui.color.is_none() {
                    self.fork_active_theme(cx);
                } else if self.settings_current() == Some("hex") {
                    self.settings_type_hex(window, cx);
                }
            }
            Some(drill) => {
                let index = drill.selected;
                self.settings_pick(index, cx);
            }
            None => match self.settings_current().map(find) {
                Some(Some(def)) => self.settings_activate(def, window, cx),
                Some(None) if self.settings_current() == Some("hex") => {
                    self.settings_type_hex(window, cx);
                }
                Some(None) => {}
                None => self.settings_tab(window, cx),
            },
        }
    }

    /// Space acts on the row the arrows reached, and is a space everywhere else.
    fn settings_space(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let ui = &self.settings_ui;
        if ui.drill.is_some() || !ui.query.is_empty() || self.settings_in_field(window, cx) {
            return false;
        }
        let Some(def) = ui.selected.and_then(find) else {
            return false;
        };
        self.settings_activate(def, window, cx);
        true
    }

    fn settings_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_leave_field(window, cx) {
            return;
        }
        if self.settings_ui.drill.is_some() {
            self.settings_back(cx);
        } else if !self.settings_ui.query.is_empty() {
            self.settings_clear_search(window, cx);
        } else {
            self.settings_close(window, cx);
        }
    }

    fn settings_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_leave_field(window, cx);
        self.close_settings_state();
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    fn settings_reset_current(&mut self, cx: &mut Context<Self>) {
        match self.settings_ui.drill.as_ref().map(|drill| drill.setting) {
            Some("shortcuts") => self.settings_reset_selected_shortcut(cx),
            Some(_) => {}
            None => {
                if let Some(def) = self.settings_current().and_then(find) {
                    self.settings_reset(def, cx);
                }
            }
        }
    }

    // ── changes ─────────────────────────────────────────────────────────────

    pub(crate) fn settings_after_change(&mut self, cx: &mut Context<Self>) {
        self.commit_settings();
        self.notify_all_panes(cx);
        cx.notify();
    }

    fn settings_reset(&mut self, def: &'static SettingDef, cx: &mut Context<Self>) {
        if def.reset(self) {
            self.settings_after_change(cx);
        }
    }

    fn settings_activate(
        &mut self,
        def: &'static SettingDef,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match &def.control {
            Control::Toggle { get, set, .. } => {
                let on = !get(self);
                set(self, on);
            }
            Control::Segmented { labels, get, .. } => {
                let next = (get(self) + 1) % labels().len().max(1);
                return self.settings_choose(def, next, cx);
            }
            Control::Choice { .. } | Control::Page => return self.settings_open(def, window, cx),
            Control::Action { run, .. } => {
                run(self);
                if !self.state.overlay.show_settings {
                    self.focus_handle.focus(window, cx);
                }
            }
            Control::Name => {
                let input = self.settings_name_input(window, cx);
                let length = input.read(cx).value().chars().count() as u32;
                input.update(cx, |input, cx| {
                    input.focus(window, cx);
                    input.select_leading(length, cx);
                });
                return self.settings_refresh(cx);
            }
            Control::Picture => {
                let choices = self.settings_pictures(window, cx);
                let at = self.settings_ui.button.min(choices.len().saturating_sub(1));
                if let Some((from, _)) = choices.into_iter().nth(at) {
                    self.change_profile_picture(from, cx);
                }
                return;
            }
            Control::Slider(_) | Control::Info { .. } => return,
        }
        self.settings_after_change(cx);
    }

    /// Open the list or the sub-page of a setting.
    fn settings_open(
        &mut self,
        def: &'static SettingDef,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.settings_leave_field(window, cx);
        let options = match &def.control {
            Control::Choice { options, .. } => options(self, cx),
            _ => Vec::new(),
        };
        let commands = match def.id {
            "shortcuts" => self.settings_commands(cx),
            _ => Vec::new(),
        };
        let long = options.len().max(commands.len()) > MENU_ROWS;
        let prompt = match def.id {
            "theme" => "sp_search_themes",
            "shortcuts" => "sp_search_shortcuts",
            _ => "sp_search_placeholder",
        };
        let input = long.then(|| text_input::single_line(window, cx, t(prompt), ""));
        let typed = input.as_ref().map(|input| {
            cx.subscribe(input, |app, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    app.settings_filter(cx);
                }
            })
        });
        if let Some(input) = &input {
            input.update(cx, |input, cx| input.focus(window, cx));
        }
        self.settings_ui.drill = Some(Drill {
            setting: def.id,
            input,
            _typed: typed,
            options,
            commands,
            shown: Vec::new(),
            selected: 0,
            previewed: None,
            preview: None,
        });
        if def.opens_page() {
            self.settings_ui.visit += 1;
            self.settings_ui.back = false;
            self.settings_ui
                .page_scroll
                .set_offset(gpui::Point::default());
        }
        if def.id == "theme-editor" {
            self.settings_ui.selected = None;
            self.adopt_active_theme(cx);
        }
        self.settings_filter(cx);
    }

    /// Match what an open list offers against its own search field.
    fn settings_filter(&mut self, cx: &mut Context<Self>) {
        let Some(drill) = &self.settings_ui.drill else {
            return;
        };
        let query = drill
            .input
            .as_ref()
            .map(|input| input.read(cx).value().trim().to_owned())
            .unwrap_or_default();
        let picked = match find(drill.setting).map(|def| &def.control) {
            Some(Control::Choice { current, .. }) => Some(current(self)),
            _ => None,
        };
        let shown = if drill.commands.is_empty() {
            self.settings_matching_options(&query)
        } else {
            self.settings_matching_commands(&query)
        };
        let Some(drill) = &mut self.settings_ui.drill else {
            return;
        };
        drill.shown = shown;
        drill.selected = drill
            .shown
            .iter()
            .position(|index| {
                query.is_empty() && drill.options.get(*index).map(|o| &o.id) == picked.as_ref()
            })
            .unwrap_or_default();
        self.settings_ui
            .list_scroll
            .scroll_to_item(drill.selected, ScrollStrategy::Center);
        self.settings_ui
            .page_scroll
            .set_offset(gpui::Point::default());
        self.settings_ui.reveal = true;
        self.settings_refresh(cx);
    }

    fn settings_matching_options(&mut self, query: &str) -> Vec<usize> {
        let options = match &self.settings_ui.drill {
            Some(drill) => &drill.options,
            None => return Vec::new(),
        };
        let Some(pattern) = FuzzyScorer::parse_pattern(query) else {
            return (0..options.len()).collect();
        };
        let mut hits: Vec<(u32, usize)> = options
            .iter()
            .enumerate()
            .filter_map(|(index, option)| {
                let text = format!("{} {}", option.label, option.id);
                let score = self.fuzzy_scorer.score_pattern(&pattern, &text)?;
                // Themes keep their places: the light ones, then the dark ones.
                Some((if option.window.is_some() { 0 } else { score }, index))
            })
            .collect();
        hits.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
        hits.into_iter().map(|(_, index)| index).collect()
    }

    fn settings_highlight(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(drill) = &mut self.settings_ui.drill else {
            return;
        };
        if drill.selected != index {
            drill.selected = index;
            self.settings_preview_soon(true, cx);
            self.settings_refresh(cx);
        }
    }

    /// Show the highlighted option in the app once the pointer or the arrows rest on it;
    /// with `show` off, go back to the one in use.
    fn settings_preview_soon(&mut self, show: bool, cx: &mut Context<Self>) {
        let Some(drill) = &mut self.settings_ui.drill else {
            return;
        };
        drill.preview = Some(cx.spawn(async move |app, cx| {
            cx.background_executor().timer(PREVIEW_DELAY).await;
            let _ = app.update(cx, |app, cx| app.settings_preview(show, cx));
        }));
    }

    fn settings_preview(&mut self, show: bool, cx: &mut Context<Self>) {
        let Some(drill) = &mut self.settings_ui.drill else {
            return;
        };
        let option = show
            .then(|| drill.option(drill.selected))
            .flatten()
            .map(|option| option.id.clone());
        if drill.previewed == option {
            return;
        }
        drill.previewed.clone_from(&option);
        if let Some(Control::Choice {
            preview: Some(preview),
            ..
        }) = find(drill.setting).map(|def| &def.control)
        {
            preview(self, option.as_deref());
            self.notify_all_panes(cx);
            cx.notify();
        }
    }

    /// Make the option at `index` the setting. Lists close, the page of themes stays.
    fn settings_pick(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(drill) = &mut self.settings_ui.drill else {
            return;
        };
        let (setting, stays) = (drill.setting, drill.is_page());
        let Some(id) = drill.option(index).map(|option| option.id.clone()) else {
            return;
        };
        drill.selected = index;
        drill.preview = None;
        drill.previewed = None;
        if !stays {
            self.settings_ui.drill = None;
        }
        if let Some(Control::Choice { pick, .. }) = find(setting).map(|def| &def.control) {
            pick(self, &id);
        }
        if setting == "language" && self.settings_ui.query.is_empty() {
            // Its prompt is still in the previous language.
            self.settings_ui.search = None;
        }
        self.settings_after_change(cx);
    }

    /// Leave the open list or sub-page without choosing.
    pub(crate) fn settings_back(&mut self, cx: &mut Context<Self>) {
        if let Some(def) = self.settings_page() {
            self.settings_ui.visit += 1;
            self.settings_ui.back = true;
            self.settings_ui.selected = Some(def.id);
            self.settings_ui.reveal = true;
        }
        self.settings_drop_drill(cx);
        cx.notify();
    }

    fn settings_drop_drill(&mut self, cx: &mut Context<Self>) {
        if self.settings_ui.drill.is_none() {
            return;
        }
        self.cancel_command_shortcut_capture();
        self.settings_cancel_drill();
        self.notify_all_panes(cx);
        cx.notify();
    }

    fn settings_drag_to(
        &mut self,
        id: &'static str,
        x: Pixels,
        area: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let knob = rem_px(KNOB).to_pixels(window.rem_size());
        let travel = area.size.width - knob;
        if travel <= px(0.0) {
            return;
        }
        let fraction = ((x - area.left() - knob / 2.0) / travel).clamp(0.0, 1.0);
        let Some(Control::Slider(slider)) = find(id).map(|def| &def.control) else {
            self.settings_mix(id, fraction, window, cx);
            return;
        };
        let value = slider.snap(slider.min + fraction * (slider.max - slider.min));
        if !slider.live {
            self.settings_ui.drag = Some((id, Some(value)));
            self.settings_refresh(cx);
        } else if ((slider.get)(self) - value).abs() > f32::EPSILON {
            (slider.set)(self, value);
            self.notify_all_panes(cx);
            cx.notify();
        } else {
            self.settings_refresh(cx);
        }
    }

    fn settings_end_drag(&mut self, cx: &mut Context<Self>) {
        let Some((id, pending)) = self.settings_ui.drag.take() else {
            return;
        };
        match (pending, find(id).map(|def| &def.control)) {
            (Some(value), Some(Control::Slider(slider))) => (slider.set)(self, value),
            (_, None) => self.save_theme_soon(cx),
            _ => {}
        }
        self.settings_after_change(cx);
    }
}

/// `at` moved by one place in a list of `count` that starts over at its ends.
fn wrap(at: usize, dir: isize, count: usize) -> usize {
    (at as isize + dir).rem_euclid(count.max(1) as isize) as usize
}

fn empty_results(query: &str, cx: &gpui::App) -> AnyElement {
    centred()
        .text_color(kit::ink(cx).muted)
        .child(rust_i18n::t!("sp_empty", query = query).to_string())
        .into_any_element()
}

/// What a page is about: its picture, its name and a line under it.
fn page_header(art: Div, name: SharedString, note: SharedString, cx: &gpui::App) -> Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .pb(rem_px(4.0))
        .child(art.mb(rem_px(8.0)))
        .child(
            div()
                .max_w_full()
                .truncate()
                .text_size(rem_px(20.0))
                .line_height(rem_px(26.0))
                .font_weight(FontWeight::SEMIBOLD)
                .child(name),
        )
        .child(
            div()
                .text_size(rem_px(12.0))
                .line_height(rem_px(16.0))
                .text_color(kit::ink(cx).muted)
                .child(note),
        )
}

#[cfg(test)]
mod tests {
    #[test]
    fn lists_start_over_at_their_ends() {
        assert_eq!(super::wrap(0, -1, 5), 4);
        assert_eq!(super::wrap(4, 1, 5), 0);
        assert_eq!(super::wrap(2, 1, 5), 3);
        assert_eq!(super::wrap(0, 1, 0), 0);
    }
}
