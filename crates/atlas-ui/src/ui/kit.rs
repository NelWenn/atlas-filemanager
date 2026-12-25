//! Shared pieces of the Finder-like interface: one set of radii, springs, inks
//! and controls, so every screen looks and moves the same way.

use crate::ui::dg::motion::RetainedSpring;
use crate::ui::icons::{icon, AtlasIcon};
use crate::ui::motion::{MotionFeedbackExt as _, Spring};
use crate::ui::rem_px;
use gpui::prelude::*;
use gpui::{
    div, hsla, px, AnyElement, App, Bounds, BoxShadow, Canvas, Context, Corners, Div, ElementId,
    Entity, Hsla, MouseButton, MouseDownEvent, Pixels, ScrollHandle, SharedString, Stateful,
    Window,
};
use gpui::{AnimationExt as _, ColorExt as _};
use gpui_component::input::InputState;
use gpui_component::{ActiveTheme, StyledExt as _};
use std::rc::Rc;
use std::time::Instant;

/// Panes, dialogs and other large surfaces.
pub(crate) const CARD_RADIUS: f32 = 14.0;
pub(crate) const MENU_RADIUS: f32 = 12.0;
/// Rows, buttons and fields.
pub(crate) const ROW_RADIUS: f32 = 7.0;
/// Square toolbar button.
pub(crate) const TOOL_SIZE: f32 = 28.0;
/// First row of a pane. The window buttons and the sidebar's top zone share its centre line.
pub(crate) const TOOLBAR_HEIGHT: f32 = 44.0;

/// Selection pills, segment thumbs, switches: quick, with a hint of weight.
pub(crate) const GLIDE: Spring = Spring {
    omega: 28.0,
    zeta: 0.9,
};
/// Dialogs, palettes and Quick Look: they grow out of their place and settle.
pub(crate) const SHEET: Spring = Spring {
    omega: 24.0,
    zeta: 0.86,
};
/// Sidebar and preview pane: heavier, and never past their final width.
pub(crate) const PANEL: Spring = Spring {
    omega: 19.0,
    zeta: 1.0,
};
/// Breathing room under the last row of a file list.
pub(crate) const LIST_BOTTOM: f32 = 12.0;

/// A 0..1 style value kept under `key` between renders. It starts at rest on its first
/// target and keeps its velocity when retargeted, so a change of mind never hitches.
pub(crate) fn glide(
    key: impl Into<ElementId>,
    target: f32,
    spring: Spring,
    instant: bool,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    spring_from(key, target, target, spring, instant, window, cx)
}

/// 0 to 1 from the moment `key` enters the window.
pub(crate) fn appear(
    key: impl Into<ElementId>,
    spring: Spring,
    instant: bool,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    spring_from(key, 0.0, 1.0, spring, instant, window, cx)
}

fn spring_from(
    key: impl Into<ElementId>,
    initial: f32,
    target: f32,
    spring: Spring,
    instant: bool,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    let now = Instant::now();
    let state = window.use_keyed_state(key, cx, |_, _| RetainedSpring::new(initial, now));
    let (value, moving) = state.update(cx, |state, _| {
        state.sample_with_precision(target, instant, now, spring.config(), 0.001)
    });
    if moving {
        window.request_animation_frame();
    }
    value
}

/// Builds its content once its own bounds are known, so a row can fit what it shows
/// to the room it really has on the very same frame.
pub(crate) fn measured(
    build: impl FnOnce(Bounds<Pixels>, &mut Window, &mut App) -> AnyElement + 'static,
) -> Canvas<AnyElement> {
    gpui::canvas(
        move |bounds, window, cx| {
            let mut child = build(bounds, window, cx);
            child.layout_as_root(bounds.size.into(), window, cx);
            child.prepaint_at(bounds.origin, window, cx);
            child
        },
        |_, mut child, window, cx| child.paint(window, cx),
    )
}

/// Soft edges for a scrolling area, for `overflow_fade`: each melts only as much as there is
/// content waiting behind it.
pub(crate) fn soft_ends(scroll: &ScrollHandle) -> gpui::Edges<gpui::AbsoluteLength> {
    let (before, max) = (-scroll.offset(), scroll.max_offset());
    let fade = |hidden: Pixels| hidden.clamp(px(0.0), px(18.0)).into();
    gpui::Edges {
        top: fade(before.y),
        right: fade(max.x - before.x),
        bottom: fade(max.y - before.y),
        left: fade(before.x),
    }
}

/// Whether a sheet with a list of pages is short of room: the list only keeps its pictures.
pub(crate) fn narrow(window: &Window) -> bool {
    window.viewport_size().width < rem_px(640.0).to_pixels(window.rem_size())
}

/// The most a sheet this wide may take of the window. One that reaches the window buttons
/// starts under them, unless the window is too small to give up that line.
pub(crate) fn sheet_room(width: f32, window: &Window) -> gpui::Size<Pixels> {
    let room = window.viewport_size();
    let length = |points: f32| rem_px(points).to_pixels(window.rem_size());
    let beside = width + 2.0 * super::window_chrome::CONTROLS_WIDTH;
    let margin = if room.width >= length(beside) || narrow(window) {
        px(24.0)
    } else {
        px(super::dock::GUTTER) + length(TOOLBAR_HEIGHT)
    };
    gpui::size(room.width - px(32.0), room.height - margin * 2.0)
}

/// An area that scrolls, with [`soft_ends`]. It remembers its place while it is shown.
pub(crate) fn scroll_area(
    id: impl Into<gpui::ElementId>,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let id = id.into();
    let scroll = window.use_keyed_state(id.clone(), cx, |_, _| ScrollHandle::new());
    let scroll = scroll.read(cx).clone();
    div()
        .id(id)
        .min_h(px(0.0))
        .overflow_y_scroll()
        .overflow_fade(soft_ends(&scroll))
        .track_scroll(&scroll)
}

/// [`soft_ends`] for the files, whose card already ends the list at the bottom.
pub(crate) fn soft_top(scroll: &ScrollHandle) -> gpui::Edges<gpui::AbsoluteLength> {
    gpui::Edges {
        bottom: px(0.0).into(),
        ..soft_ends(scroll)
    }
}

/// Neutral inks derived from the theme's foreground, so one rule fits light and dark.
#[derive(Clone, Copy)]
pub(crate) struct Ink {
    pub fg: Hsla,
    pub muted: Hsla,
    pub accent: Hsla,
    /// Resting fill of fields, tiles and tracks.
    pub fill: Hsla,
    pub hover: Hsla,
    pub pressed: Hsla,
    pub hairline: Hsla,
    /// Surface of a raised pill (selected sidebar row, active tab, switch knob).
    pub raised: Hsla,
    pub dark: bool,
}

pub(crate) fn ink(cx: &App) -> Ink {
    Ink::of(cx.theme())
}

impl Ink {
    pub(crate) fn of(theme: &gpui_component::Theme) -> Self {
        let fg = theme.foreground;
        let dark = theme.mode.is_dark();
        Ink {
            fg,
            muted: theme.muted_foreground,
            accent: theme.accent,
            fill: fg.opacity(if dark { 0.07 } else { 0.05 }),
            hover: fg.opacity(if dark { 0.08 } else { 0.055 }),
            pressed: fg.opacity(if dark { 0.14 } else { 0.11 }),
            hairline: fg.opacity(if dark { 0.11 } else { 0.09 }),
            raised: if dark {
                hsla(0.0, 0.0, 1.0, 0.13)
            } else {
                gpui::white()
            },
            dark,
        }
    }
}

/// Surface of a card lifted off the page. Opaque: its own shadow also paints beneath it.
pub(crate) fn raised_card(cx: &App) -> Hsla {
    let theme = cx.theme();
    let mut color = if theme.mode.is_dark() {
        theme.popover
    } else {
        theme.colors.list
    };
    color.alpha = 1.0;
    color
}

fn shadow(y: f32, blur: f32, spread: f32, alpha: f32) -> BoxShadow {
    BoxShadow::new(px(0.0), px(y), hsla(0.0, 0.0, 0.0, alpha))
        // The engine takes a Gaussian sigma: half the blur of CSS or a design tool.
        .blur_radius(px(blur * 0.5))
        .spread_radius(px(spread))
}

/// Raised pills and thumbs. Their fill is translucent in dark mode and a shadow
/// also paints under its element, so dark pills rely on their lighter fill alone.
pub(crate) fn pill_shadow(dark: bool) -> Vec<BoxShadow> {
    if dark {
        Vec::new()
    } else {
        vec![shadow(1.0, 2.0, 0.0, 0.07), shadow(2.0, 8.0, -1.0, 0.09)]
    }
}

pub(crate) fn card_shadow(dark: bool) -> Vec<BoxShadow> {
    let strength = if dark { 2.2 } else { 1.0 };
    vec![
        shadow(1.0, 2.0, 0.0, 0.05 * strength),
        shadow(6.0, 20.0, -4.0, 0.10 * strength),
    ]
}

/// Under pictures and document previews.
pub(crate) fn art_shadow() -> Vec<BoxShadow> {
    vec![shadow(1.0, 3.0, 0.0, 0.16)]
}

/// Surface of anything that floats above the page: dialogs, palettes, toasts, sheets.
/// Opaque, so nothing behind competes with its text.
pub(crate) fn floating<E: Styled>(panel: E, radius: f32, cx: &App) -> E {
    let theme = cx.theme();
    let mut fill = theme.popover;
    fill.alpha = 1.0;
    panel
        .bg(fill)
        .text_color(theme.popover_foreground)
        .border_1()
        .border_color(theme.border)
        .rounded(rem_px(radius))
        .rounded_smoothing_ios()
        .shadow(gpui_component::floating_shadow(theme.mode.is_dark()))
}

/// Floating panels grow out of their place: fade and scale share one spring.
/// Hit testing uses the final layout, so a panel is usable from its first frame.
pub(crate) fn sheet_motion<E: Styled>(panel: E, openness: f32) -> E {
    panel
        .opacity(openness.clamp(0.0, 1.0))
        .scale(0.94 + 0.06 * openness)
}

/// What a dialog or palette keeps showing, fading, once it is dismissed.
pub(crate) const SHEET_EXIT: std::time::Duration = std::time::Duration::from_millis(140);

/// The same for a page of a sheet that another one, just as large, takes the place of.
pub(crate) const PAGE_EXIT: std::time::Duration = std::time::Duration::from_millis(120);

/// Dialog card. Stack a [`dialog_title`], an optional [`dialog_text`], the content, then
/// [`dialog_buttons`]. It grows into place; `overlay_scrim_custom` centres and dismisses it.
pub(crate) fn dialog(
    id: &'static str,
    width: f32,
    instant: bool,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let openness = appear(id, SHEET, instant, window, cx);
    let room = sheet_room(width, window);
    let card = div()
        .id(id)
        .flex()
        .flex_col()
        .w(rem_px(width))
        .max_w(room.width)
        .max_h(room.height)
        .p(rem_px(20.0))
        .gap(rem_px(14.0))
        .text_size(rem_px(13.0))
        .occlude();
    sheet_motion(floating(card, CARD_RADIUS, cx), openness)
}

pub(crate) fn dialog_title(text: impl Into<SharedString>) -> Div {
    div()
        .flex_none()
        .text_size(rem_px(15.0))
        .line_height(rem_px(20.0))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .child(text.into())
}

/// Explanation under a dialog title, or a note under a field.
pub(crate) fn dialog_text(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .flex_none()
        .text_size(rem_px(13.0))
        .line_height(rem_px(18.0))
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}

/// Head of a dialog with a face: its picture, then the title over an optional sentence.
pub(crate) fn dialog_header(
    art: impl IntoElement,
    title: impl Into<SharedString>,
    text: impl Into<SharedString>,
    cx: &App,
) -> Div {
    let text: SharedString = text.into();
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(rem_px(12.0))
        .child(art)
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w(px(0.0))
                .gap(rem_px(2.0))
                .child(dialog_title(title))
                .when(!text.is_empty(), |words| words.child(dialog_text(text, cx))),
        )
}

/// Middle of a dialog. It springs to its new height when its content changes and scrolls when
/// the window is too short for it. Its margin leaves room for focus rings.
pub(crate) fn dialog_body(id: &'static str, content: impl IntoElement) -> impl IntoElement {
    let content = div().p(rem_px(4.0)).child(content).into_any_element();
    DialogBody { id, content }
}

#[derive(IntoElement)]
struct DialogBody {
    id: &'static str,
    content: AnyElement,
}

impl RenderOnce for DialogBody {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        scroll_area(self.id, window, cx)
            .m(rem_px(-4.0))
            .child(super::reveal::DisclosureBody::new(
                self.id,
                true,
                self.content,
            ))
    }
}

/// Name of a field or a group of controls, above it.
pub(crate) fn field_label(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .flex_none()
        .text_size(rem_px(12.0))
        .line_height(rem_px(16.0))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}

/// One field of a dialog, under its name. A [`field_note`] or a [`field_error`] goes below.
pub(crate) fn field(label: impl Into<SharedString>, input: impl IntoElement, cx: &App) -> Div {
    div()
        .flex()
        .flex_col()
        .min_w(px(0.0))
        .gap(rem_px(6.0))
        .child(field_label(label, cx))
        .child(input)
}

pub(crate) fn field_note(text: impl Into<SharedString>, cx: &App) -> Div {
    dialog_text(text, cx)
        .text_size(rem_px(12.0))
        .line_height(rem_px(16.0))
}

/// What is wrong and how to put it right, in the words of the person reading.
pub(crate) fn field_error(text: impl Into<SharedString>, cx: &App) -> Div {
    field_note(text, cx).text_color(cx.theme().danger)
}

/// Last row of a dialog: `gpui_component` buttons, the default action first and Cancel last,
/// as in the dialogs of Windows.
/// Those that do not fit on it go on a second one.
pub(crate) fn dialog_buttons() -> Div {
    div()
        .flex()
        .flex_none()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap(rem_px(8.0))
        .pt(rem_px(4.0))
}

/// Heading of a block of content inside a dialog or a page.
pub(crate) fn section_title(text: impl Into<SharedString>) -> Div {
    div()
        .flex_none()
        .text_size(rem_px(13.0))
        .line_height(rem_px(18.0))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .child(text.into())
}

/// Rows gathered on one soft tile, parted by inset hairlines, as in System Settings.
pub(crate) fn group(rows: impl IntoIterator<Item = AnyElement>, cx: &App) -> Div {
    let ink = ink(cx);
    let tile = div()
        .flex()
        .flex_col()
        .flex_none()
        .rounded(rem_px(10.0))
        .rounded_smoothing_ios()
        .bg(ink.fill);
    rows.into_iter()
        .enumerate()
        .fold(tile, |tile, (index, row)| {
            tile.when(index > 0, |tile| {
                tile.child(
                    div()
                        .flex_none()
                        .h(px(1.0))
                        .mx(rem_px(12.0))
                        .bg(ink.hairline),
                )
            })
            .child(row)
        })
}

/// One line of a [`group`]: what it is on the left, its value or control at the far right.
pub(crate) fn group_row(label: impl Into<SharedString>, control: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .min_h(rem_px(38.0))
        .px(rem_px(12.0))
        .py(rem_px(6.0))
        .gap(rem_px(12.0))
        .text_size(rem_px(13.0))
        .child(div().flex_1().min_w(px(0.0)).child(label.into()))
        .child(control)
}

/// A control the keyboard is on, circled as macOS does. The ring takes no room.
pub(crate) fn ringed(control: impl IntoElement, on: bool, cx: &App) -> Div {
    let ring = div()
        .absolute()
        .inset(px(-4.0))
        .rounded(rem_px(11.0))
        .border_2()
        .border_color(ink(cx).accent.opacity(0.5));
    div()
        .relative()
        .flex_none()
        .child(control)
        .when(on, |control| control.child(ring))
}

/// Digits of one width: sizes line up in a column, and a count that runs does not shake.
pub(crate) fn figures() -> gpui::FontFeatures {
    gpui::FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)]))
}

/// Apple's system colours, for the few places that need more than the accent.
pub(crate) mod hue {
    pub(crate) const BLUE: u32 = 0x0a84ff;
    pub(crate) const GREEN: u32 = 0x34c759;
    pub(crate) const ORANGE: u32 = 0xff9500;
    pub(crate) const RED: u32 = 0xff3b30;
    pub(crate) const PURPLE: u32 = 0xaf52de;
    pub(crate) const PINK: u32 = 0xff2d55;
    pub(crate) const TEAL: u32 = 0x30b0c7;
    pub(crate) const INDIGO: u32 = 0x5856d6;
    pub(crate) const GRAY: u32 = 0x8e8e93;
}

/// The colour of a `0xRRGGBB` code.
pub(crate) fn rgb(hex: u32) -> Hsla {
    gpui::rgb_to_hsla(gpui::rgb(hex))
}

/// The `0xRRGGBB` code of a colour, however translucent it is.
pub(crate) fn hex(color: Hsla) -> u32 {
    let color = gpui::hsla_to_rgba(color);
    [color.red, color.green, color.blue]
        .into_iter()
        .fold(0, |hex, channel| {
            hex << 8 | (channel.clamp(0.0, 1.0) * 255.0).round() as u32
        })
}

/// White glyph on a coloured rounded square, as beside each System Settings page.
pub(crate) fn glyph_tile(glyph: AtlasIcon, hue: u32, size: f32) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(rem_px(size))
        .rounded(rem_px(size * 0.26))
        .rounded_smoothing_ios()
        .bg(gpui::rgb(hue))
        .child(icon(glyph, size * 0.62, gpui::white()))
}

/// Small panel of [`menu_row`]s, next to what opened it. Appears at once, leaves softly.
pub(crate) fn menu_panel(
    id: &'static str,
    instant: bool,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let openness = appear(id, GLIDE, instant, window, cx);
    div()
        .id(id)
        .flex()
        .flex_col()
        .popover_style(cx)
        .p(rem_px(5.0))
        .text_size(rem_px(13.0))
        .occlude()
        .fade_out(gpui_component::animation::DROPDOWN_EXIT)
        // Already readable on its first frame: speed first, motion second.
        .opacity(0.4 + 0.6 * openness.clamp(0.0, 1.0))
        .scale(0.97 + 0.03 * openness)
}

/// An entry of the component kit's menus, with the keys that do the same at its right.
pub(crate) fn menu_item(
    label: impl Into<SharedString>,
    keys: Option<gpui::Keystroke>,
) -> gpui_component::menu::PopupMenuItem {
    let label = label.into();
    gpui_component::menu::PopupMenuItem::element(move |_, _| {
        div()
            .flex_1()
            .flex()
            .justify_between()
            .gap(rem_px(24.0))
            .child(label.clone())
            .children(keys.clone().map(|keys| {
                // Quieter than the command, also on the row that is lit.
                div()
                    .text_size(rem_px(12.0))
                    .opacity(0.7)
                    .child(gpui_component::kbd::Kbd::new(keys).appearance(false))
            }))
    })
}

/// Row of a [`menu_panel`]. `current` is where the pointer or the keyboard is.
pub(crate) fn menu_row(
    id: impl Into<ElementId>,
    current: bool,
    enabled: bool,
    cx: &App,
) -> Stateful<Div> {
    let theme = cx.theme();
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .h(rem_px(28.0))
        .px(rem_px(9.0))
        .gap(rem_px(8.0))
        .rounded(rem_px(ROW_RADIUS))
        .when(current && enabled, |row| {
            row.bg(theme.accent).text_color(theme.accent_foreground)
        })
        .when(!enabled, |row| row.opacity(0.4))
}

/// Start of a [`menu_row`] that can be ticked. The room stays when it is not, so names line up.
pub(crate) fn menu_tick(on: bool, color: Hsla) -> Div {
    div()
        .flex_none()
        .size(rem_px(14.0))
        .when(on, |slot| slot.child(icon(AtlasIcon::Check, 14.0, color)))
}

/// Hairline between two groups of [`menu_row`]s, drawn as in the app's popup menus.
pub(crate) fn menu_separator(cx: &App) -> Div {
    div()
        .flex_none()
        .my(rem_px(5.0))
        .mx(rem_px(9.0))
        .border_b_1()
        .border_color(cx.theme().border)
}

/// Search line at the top of a menu. Mounted even while it is hidden, so the first character
/// typed already lands in it.
pub(crate) fn menu_search(input: &Entity<InputState>, shown: bool, cx: &App) -> Div {
    div()
        .flex()
        .flex_none()
        .flex_col()
        .when(!shown, |search| search.h(px(0.0)).overflow_hidden())
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .h(rem_px(28.0))
                .px(rem_px(9.0))
                .gap(rem_px(8.0))
                .child(icon(AtlasIcon::Search, 16.0, ink(cx).muted))
                .child(
                    crate::ui::text_input::flat(input)
                        .h(rem_px(28.0))
                        .px_0()
                        .py_0(),
                ),
        )
        .child(menu_separator(cx))
}

/// Rows of a menu. They scroll once the panel has no more room, melting where more wait: a
/// scroll bar would cover the shortcuts.
pub(crate) fn menu_list(
    scroll: &ScrollHandle,
    rows: impl IntoIterator<Item = AnyElement>,
) -> Stateful<Div> {
    div()
        .id("menu-list")
        .flex()
        .flex_col()
        .min_h(px(0.0))
        .overflow_y_scroll()
        .track_scroll(scroll)
        .overflow_fade(soft_ends(scroll))
        .children(rows)
}

/// Puts the single highlight of a menu on `row` while the pointer is there. `highlight` finds
/// it in the view, where the arrow keys move it too.
pub(crate) fn menu_follow<T: 'static>(
    row: Stateful<Div>,
    index: usize,
    highlight: fn(&mut T) -> Option<&mut Option<usize>>,
    cx: &Context<T>,
) -> Stateful<Div> {
    row.on_mouse_move(cx.listener(move |this, _, _, cx| {
        if let Some(at) = highlight(this).filter(|at| **at != Some(index)) {
            *at = Some(index);
            cx.notify();
        }
    }))
    .on_hover(cx.listener(move |this, over: &bool, window, cx| {
        // The arrow keys may have scrolled the row away from a resting pointer.
        if *over || window.last_input_was_keyboard() {
            return;
        }
        if let Some(at) = highlight(this).filter(|at| **at == Some(index)) {
            *at = None;
            cx.notify();
        }
    }))
}

/// Layer of a small picker. `panel` hangs from `trigger`, or stands on it when there is more
/// room above, always clear of the edges of the window. A press outside only closes it.
pub(crate) fn picker(
    panel: Stateful<Div>,
    trigger: Bounds<Pixels>,
    width: f32,
    window: &Window,
    close: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let (margin, gap) = (px(8.0), px(4.0));
    let view = window.viewport_size();
    let length = |rems: f32| rem_px(rems).to_pixels(window.rem_size());
    let width = length(width).min(view.width - margin * 2.0);
    let left = trigger.left().min(view.width - margin - width).max(margin);
    let below = view.height - trigger.bottom() - gap - margin;
    let above = trigger.top() - gap - margin;
    let panel = panel
        .absolute()
        .left(left)
        .w(width)
        .on_any_mouse_down(|_, _, cx| cx.stop_propagation());
    let panel = if below >= length(320.0) || below >= above {
        panel
            .top(trigger.bottom() + gap)
            .max_h(below.min(length(460.0)))
    } else {
        panel
            .bottom(view.height - trigger.top() + gap)
            .max_h(above.min(length(460.0)))
    };
    gpui::deferred(
        div()
            .id("picker-scrim")
            .absolute()
            .inset_0()
            .on_any_mouse_down(move |ev, window, cx| {
                cx.stop_propagation();
                close(ev, window, cx);
            })
            .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
            .child(panel),
    )
    .priority(2)
    .into_any_element()
}

/// Row the arrow keys go to in a menu of `count`: Down enters at the top, Up at the bottom,
/// and both go round.
pub(crate) fn menu_step(count: usize, from: Option<usize>, down: bool) -> Option<usize> {
    let last = count.checked_sub(1)?;
    Some(match (from, down) {
        (Some(row), true) if row < last => row + 1,
        (_, true) => 0,
        (Some(row), false) if row > 0 => (row - 1).min(last),
        (_, false) => last,
    })
}

/// Progress bar; `None` sweeps while the total is unknown.
pub(crate) fn progress(
    key: impl Into<SharedString>,
    fraction: Option<f32>,
    instant: bool,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let key: SharedString = key.into();
    let ink = ink(cx);
    let bar = div().h_full().rounded_full().bg(ink.accent);
    let bar = match fraction {
        Some(fraction) => {
            let target = fraction.clamp(0.0, 1.0);
            let shown = glide(key, target, PANEL, instant, window, cx);
            bar.w(gpui::relative(shown.clamp(0.0, 1.0)))
                .into_any_element()
        }
        None if instant => bar.w(gpui::relative(0.35)).into_any_element(),
        None => bar
            .absolute()
            .w(gpui::relative(0.35))
            .with_animation(
                key,
                gpui::Animation::new(std::time::Duration::from_millis(1300))
                    .repeat()
                    .with_easing(gpui::ease_in_out),
                |bar, t| bar.left(gpui::relative(1.35 * t - 0.35)),
            )
            .into_any_element(),
    };
    div()
        .relative()
        .flex_none()
        .w_full()
        .h(rem_px(5.0))
        .rounded_full()
        .overflow_hidden()
        .bg(ink.pressed)
        .child(bar)
}

/// Corners of a selected row: neighbours in the selection merge into one block.
pub(crate) fn run_corners(joins_above: bool, joins_below: bool, radius: Pixels) -> Corners<Pixels> {
    let top = if joins_above { px(0.0) } else { radius };
    let bottom = if joins_below { px(0.0) } else { radius };
    Corners {
        top_left: top,
        top_right: top,
        bottom_left: bottom,
        bottom_right: bottom,
    }
}

thread_local! {
    static TOOL_BOUNDS: std::cell::RefCell<std::collections::HashMap<ElementId, Bounds<Pixels>>> =
        std::cell::RefCell::default();
}

/// Where a [`tool_button`] was last drawn, for the guide's coach to point at.
pub(crate) fn tool_bounds(id: &'static str) -> Option<Bounds<Pixels>> {
    TOOL_BOUNDS.with_borrow(|bounds| bounds.get(&ElementId::from(id)).copied())
}

/// Square toolbar button. Hover and press only change its fill, so nothing shifts.
pub(crate) fn tool_button(
    id: impl Into<ElementId>,
    glyph: AtlasIcon,
    on: bool,
    enabled: bool,
    cx: &App,
) -> Stateful<Div> {
    let ink = ink(cx);
    let rest = if on {
        ink.accent.opacity(0.14)
    } else {
        ink.hover.opacity(0.0)
    };
    let hover = if on {
        ink.accent.opacity(0.22)
    } else {
        ink.hover
    };
    let id = id.into();
    div()
        .id(id.clone())
        .role(gpui::Role::Button)
        .aria_disabled(!enabled)
        .on_prepaint(move |button, _, _| {
            TOOL_BOUNDS.with_borrow_mut(|bounds| bounds.insert(id.clone(), button.bounds));
        })
        .flex_none()
        .size(rem_px(TOOL_SIZE))
        .rounded(rem_px(ROW_RADIUS))
        .flex()
        .items_center()
        .justify_center()
        // Toolbars lie in the window's caption: only real controls leave the drag area.
        .block_mouse_except_scroll()
        .bg(rest)
        .motion_feedback()
        .when(enabled, |s| {
            s.hover(move |s| s.bg(hover))
                .active(move |s| s.bg(ink.pressed))
        })
        .when(!enabled, |s| s.opacity(0.3))
        .on_mouse_down(MouseButton::Left, |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
        .child(icon(
            glyph,
            16.0,
            if on { ink.accent } else { ink.fg.opacity(0.82) },
        ))
}

pub(crate) struct Segment {
    pub icon: Option<AtlasIcon>,
    pub label: SharedString,
}

/// Reached with Tab, and marked only then: a click leaves the keyboard where it is, as on a
/// button. What is there answers Enter and Space with its `on_click`.
pub(crate) fn tab_stop(el: Stateful<Div>, cx: &App) -> Stateful<Div> {
    let accent = cx.theme().accent;
    el.tab_index(0)
        .focus_visible(move |s| s.border_color(accent).ring(px(2.0)))
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
}

/// Accent ring held off what it surrounds, as in System Settings.
pub(crate) fn ring(id: impl Into<ElementId>, on: bool, cx: &App) -> Stateful<Div> {
    let accent = cx.theme().accent;
    div()
        .id(id)
        .flex_none()
        .p(rem_px(3.0))
        .border_2()
        .border_color(if on { accent } else { accent.opacity(0.0) })
        .transitions(|t| t.border_color(gpui::millis(120)))
        .aria_selected(on)
}

/// A colour to pick, among others.
pub(crate) fn swatch(id: impl Into<ElementId>, color: Hsla, on: bool, cx: &App) -> Stateful<Div> {
    let halo = cx.theme().accent.opacity(0.3);
    ring(id, on, cx)
        .role(gpui::Role::RadioButton)
        .tab_index(0)
        .focus_visible(move |s| s.bg(halo))
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .size(rem_px(26.0))
        .rounded_full()
        .child(div().size_full().rounded_full().bg(color))
}

/// Which segments spell out their name.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SegmentLabels {
    /// Icons, and the selected one opens up to show its label.
    Selected,
    Always,
    Never,
}

const SEGMENT_HEIGHT: f32 = 28.0;
const SEGMENT_ICON: f32 = 32.0;
const SEGMENT_TEXT: f32 = 13.0;

/// Segmented control. Each segment owns a spring towards "selected"; widths and thumb
/// are sums of those springs, so the thumb hugs its label even when retargeted mid-flight.
pub(crate) fn segmented(
    id: impl Into<SharedString>,
    selected: usize,
    segments: Vec<Segment>,
    labels: SegmentLabels,
    instant: bool,
    on_select: Rc<dyn Fn(usize, &mut Window, &mut App)>,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let id: SharedString = id.into();
    let ink = ink(cx);
    let open: Vec<f32> = (0..segments.len())
        .map(|i| {
            let target = if i == selected { 1.0 } else { 0.0 };
            glide(
                SharedString::from(format!("{id}-{i}-open")),
                target,
                GLIDE,
                instant,
                window,
                cx,
            )
        })
        .collect();

    let zoom = f32::from(window.rem_size()) / crate::ui::BASE_PX;
    let font = crate::ui::surface::chrome_ui_font(window);
    let sizes: Vec<(f32, f32)> = segments
        .iter()
        .zip(&open)
        .map(|(segment, open)| {
            let text = crate::ui::surface::line_width(&crate::ui::surface::shape_text(
                segment.label.clone(),
                &font,
                px(SEGMENT_TEXT * zoom),
                ink.fg,
                window,
            )) / zoom;
            let icon_width = if segment.icon.is_some() {
                SEGMENT_ICON
            } else {
                12.0
            };
            match labels {
                SegmentLabels::Always => (icon_width + text + 12.0, text),
                SegmentLabels::Selected => (
                    icon_width + open.clamp(0.0, 1.2) * (text + 6.0),
                    text * open.clamp(0.0, 1.0),
                ),
                SegmentLabels::Never => (icon_width, 0.0),
            }
        })
        .collect();
    let weight: f32 = open.iter().sum::<f32>().max(0.001);
    let (mut x, mut thumb_x, mut thumb_w) = (0.0, 0.0, 0.0);
    for ((width, _), open) in sizes.iter().zip(&open) {
        thumb_x += open * x / weight;
        thumb_w += open * width / weight;
        x += width;
    }

    div()
        .id(id.clone())
        .role(gpui::Role::RadioGroup)
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .h(rem_px(SEGMENT_HEIGHT))
        .w(rem_px(x))
        .child(
            div()
                .absolute()
                .top_0()
                .h_full()
                .left(rem_px(thumb_x))
                .w(rem_px(thumb_w))
                .rounded(rem_px(ROW_RADIUS))
                .bg(ink.pressed.opacity(0.9)),
        )
        .children(segments.into_iter().zip(sizes).zip(open).enumerate().map(
            |(i, ((segment, (width, text)), open))| {
                let (on_select, on_press) = (on_select.clone(), on_select.clone());
                let show_text = labels != SegmentLabels::Never && text > 0.5;
                let label = segment.label.clone();
                tab_stop(div().id(SharedString::from(format!("{id}-{i}"))), cx)
                    .role(gpui::Role::RadioButton)
                    .aria_label(label.clone())
                    .aria_toggled((i == selected).into())
                    .relative()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h_full()
                    .w(rem_px(width))
                    .overflow_hidden()
                    .rounded(rem_px(ROW_RADIUS))
                    .block_mouse_except_scroll()
                    .when(i != selected, |s| s.hover(move |s| s.bg(ink.hover)))
                    .when(segment.icon.is_none(), |s| s.pl(rem_px(12.0)))
                    .children(segment.icon.map(|glyph| {
                        div()
                            .flex()
                            .flex_none()
                            .w(rem_px(SEGMENT_ICON))
                            .justify_center()
                            .child(icon(
                                glyph,
                                16.0,
                                ink.fg.opacity(0.62 + 0.3 * open.clamp(0.0, 1.0)),
                            ))
                    }))
                    .when(show_text, |s| {
                        s.child(
                            div()
                                .flex_none()
                                .w(rem_px(text + 1.0))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_size(rem_px(SEGMENT_TEXT))
                                .text_color(ink.fg)
                                .when(labels == SegmentLabels::Selected, |s| {
                                    s.opacity(open.clamp(0.0, 1.0))
                                })
                                .child(segment.label.clone()),
                        )
                    })
                    .when(labels != SegmentLabels::Always, |s| {
                        s.tooltip(move |window, cx| {
                            gpui_component::tooltip::Tooltip::new(label.clone()).build(window, cx)
                        })
                    })
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        on_select(i, window, cx);
                    })
                    .on_click(move |event, window, cx| {
                        if event.is_keyboard() {
                            on_press(i, window, cx);
                        }
                    })
            },
        ))
}

/// On/off switch; the knob glides and the track fades to the accent with it.
pub(crate) fn switch(
    id: impl Into<SharedString>,
    on: bool,
    instant: bool,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let id: SharedString = id.into();
    let ink = ink(cx);
    let target = if on { 1.0 } else { 0.0 };
    let value = glide(id.clone(), target, GLIDE, instant, window, cx);
    let t = value.clamp(0.0, 1.0);
    tab_stop(div().id(id), cx)
        .role(gpui::Role::Switch)
        .aria_toggled(on.into())
        .relative()
        .flex_none()
        .w(rem_px(38.0))
        .h(rem_px(22.0))
        .rounded_full()
        .bg(ink.fg.opacity(if ink.dark { 0.2 } else { 0.14 }))
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded_full()
                .bg(ink.accent)
                .opacity(t),
        )
        .child(
            div()
                .absolute()
                .top(rem_px(2.0))
                .left(rem_px(2.0 + 16.0 * value))
                .size(rem_px(18.0))
                .rounded_full()
                .bg(gpui::white())
                .shadow(vec![shadow(1.0, 3.0, 0.0, 0.22)]),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_neighbours_share_square_corners() {
        let r = px(ROW_RADIUS);
        assert_eq!(run_corners(false, false, r), Corners::all(r));
        let middle = run_corners(true, true, r);
        assert_eq!(middle, Corners::all(px(0.0)));
        let first = run_corners(false, true, r);
        assert_eq!((first.top_left, first.bottom_left), (r, px(0.0)));
    }

    #[test]
    fn arrow_keys_enter_a_menu_from_either_end_and_go_round() {
        assert_eq!(menu_step(3, None, true), Some(0));
        assert_eq!(menu_step(3, None, false), Some(2));
        assert_eq!(menu_step(3, Some(1), true), Some(2));
        assert_eq!(menu_step(3, Some(2), true), Some(0));
        assert_eq!(menu_step(3, Some(0), false), Some(2));
        // The list got shorter under the highlight.
        assert_eq!(menu_step(2, Some(9), false), Some(1));
        assert_eq!(menu_step(0, None, true), None);
    }

    #[test]
    fn shared_springs_settle_quickly_and_barely_overshoot() {
        for spring in [GLIDE, SHEET] {
            let peak = (0..400)
                .map(|i| spring.value(i as f32 * 0.002))
                .fold(0.0_f32, f32::max);
            assert!(peak < 1.02, "{peak}");
            assert!(spring.settle_secs(0.02) < 0.35);
        }
    }
}
