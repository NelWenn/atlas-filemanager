//! The one panel every palette is drawn with, and its keyboard model: the arrows, Page, Home
//! and End move the selection, Enter runs it, Tab goes into a folder or spells out what every
//! command does, Esc empties a search and then closes.

use super::{
    ItemButton, PaletteItem, PaletteKind, PaletteSection, PaletteSpec, ShortcutHint,
    INITIAL_SELECTION,
};
use crate::app::App;
use crate::input::action::Action;
use crate::ui::icons::{duotone_icon, icon, AtlasIcon};
use crate::ui::{kit, rem_px};
use atlas_model::pane::PaneId;
use gpui::prelude::*;
use gpui::{
    div, px, AnyElement, ColorExt as _, Context, Div, Edges, Entity, FontWeight, HighlightStyle,
    Hsla, KeyDownEvent, Keystroke, Modifiers, MouseButton, Pixels, Point, SharedString, Stateful,
    StyledText, Window,
};
use gpui_component::input::{
    Escape as InputEscape, IndentInline, InputState, MoveEnd, MoveHome, MovePageDown, MovePageUp,
    MoveToEnd, MoveToStart,
};
use gpui_component::kbd::Kbd;
use gpui_component::scroll::{Scrollbar, ScrollbarShow};
use gpui_component::tooltip::Tooltip;
use gpui_component::{h_flex, v_flex, ActiveTheme, StyledExt as _};
use std::ops::Range;
use std::rc::Rc;

const WIDTH: f32 = 680.0;
const RADIUS: f32 = 20.0;
const SEARCH_ROW: f32 = 58.0;
const CONFLICT_ROW: f32 = 26.0;
const TITLE_ROW: f32 = 30.0;
/// Room between the rows and the edges of the panel.
const INSET: f32 = 8.0;
/// The query, the names and every message share one left edge: `SIDE`, an icon slot, a gap.
const SIDE: f32 = 18.0;
const SLOT: f32 = 28.0;
const GAP: f32 = 10.0;

const fn row_height(kind: PaletteKind) -> f32 {
    match kind {
        PaletteKind::Goto => 44.0,
        PaletteKind::Commands | PaletteKind::Ext => 36.0,
    }
}

/// Width, top and greatest height of the panel. It stays inside the window at every zoom, and
/// its place does not depend on the results: typing only moves its lower edge.
fn panel_frame([width, height]: [f32; 2], zoom: f32) -> (f32, f32, f32) {
    let gutter = (12.0 * zoom).min(width.min(height) * 0.05);
    let least = (SEARCH_ROW + 2.0 * row_height(PaletteKind::Goto) + INSET) * zoom;
    let tallest = (height * 0.6).max(least).min(height - 2.0 * gutter);
    (
        (WIDTH * zoom).min(width - 2.0 * gutter),
        (height * 0.2).min(height - gutter - tallest),
        tallest,
    )
}

/// Height of the list, at most `room`. One that is longer ends within one of its `rows`, which
/// tells that there is more. `edges` as below.
fn list_height(edges: &[f32], rows: &[usize], room: f32) -> f32 {
    let content = edges[edges.len() - 1];
    if content <= room {
        return content;
    }
    rows.iter()
        .map(|&row| edges[row] + 0.6 * (edges[row + 1] - edges[row]))
        .take_while(|end| *end <= room)
        .last()
        .unwrap_or(room.max(0.0))
}

/// Lines that show between `from` and `to`. `edges` holds the top of each line, then the
/// bottom of the last one.
fn visible_lines(edges: &[f32], from: f32, to: f32) -> Range<usize> {
    let first = edges.partition_point(|edge| *edge <= from).max(1) - 1;
    let last = edges.partition_point(|edge| *edge < to);
    first..last.min(edges.len() - 1).max(first)
}

enum Line {
    Title(&'static str, SharedString),
    Item(PaletteItem),
}

/// The list from top to bottom, and which of its lines are items.
#[derive(Default)]
struct Lines {
    all: Vec<Line>,
    items: Vec<usize>,
}

impl Lines {
    fn new(sections: Vec<PaletteSection>) -> Self {
        let mut lines = Self::default();
        for section in sections {
            lines
                .all
                .extend(section.title.map(|text| Line::Title(section.id, text)));
            for item in section.items {
                lines.items.push(lines.all.len());
                lines.all.push(Line::Item(item));
            }
        }
        lines
    }

    fn item(&self, index: usize) -> Option<&PaletteItem> {
        match self.all.get(*self.items.get(index)?)? {
            Line::Item(item) => Some(item),
            Line::Title(..) => None,
        }
    }
}

/// What the keyboard acts on: the list as it was last drawn.
#[derive(Clone)]
struct Keys {
    kind: PaletteKind,
    lines: Rc<Lines>,
    /// Zero while the rows on screen are only to look at.
    count: usize,
    page: isize,
    input: Entity<InputState>,
}

/// Enter opens a file or a folder in place; with a modifier it opens beside, below or in a
/// window of its own. What does not exist yet is created first.
fn open_elsewhere(action: Action, keys: &Modifiers, pane: PaneId) -> Vec<Action> {
    let (path, new) = match &action {
        Action::Navigate { path, .. } => (path.clone(), false),
        Action::Open(paths) if !paths.is_empty() => (paths[0].clone(), false),
        Action::CreateFolder { parent, name } | Action::CreateFile { parent, name } => {
            (parent.join(name), true)
        }
        _ => return vec![action],
    };
    let elsewhere = match (keys.control || keys.platform, keys.alt, keys.shift) {
        (false, false, false) => return vec![action],
        (true, false, false) => Action::OpenDirInRightSplit { pane, path },
        (false, false, true) => Action::OpenPathInNewWindow(path),
        _ => Action::OpenDirInBottomSplit { pane, path },
    };
    if new {
        vec![action, elsewhere]
    } else {
        vec![elsewhere]
    }
}

/// `text` with the letters the query matched a little heavier.
fn marked(text: &SharedString, matched: &[Range<usize>]) -> StyledText {
    let heavier = HighlightStyle {
        font_weight: Some(FontWeight::SEMIBOLD),
        ..HighlightStyle::default()
    };
    StyledText::new(text.clone())
        .with_highlights(matched.iter().map(|range| (range.clone(), heavier)))
}

/// Where every line starts: an icon centred in the same slot as the magnifier.
fn slot(art: Option<AnyElement>) -> Div {
    h_flex()
        .flex_none()
        .size(rem_px(SLOT))
        .justify_center()
        .children(art)
}

/// Icon button lying on the accent of the selected row.
fn glyph_button(id: &'static str, glyph: AtlasIcon, on_accent: Hsla) -> Stateful<Div> {
    h_flex()
        .id(id)
        .role(gpui::Role::Button)
        .flex_none()
        .size(rem_px(24.0))
        .justify_center()
        .rounded(rem_px(6.0))
        .hover(move |button| button.bg(on_accent.opacity(0.2)))
        .child(icon(glyph, 15.0, on_accent.opacity(0.9)))
}

/// All it takes to build a line once the list knows which ones show.
struct Rows {
    app: Entity<App>,
    lines: Rc<Lines>,
    id: &'static str,
    kind: PaletteKind,
    selected: usize,
    /// The rows answer the query, so the pointer may choose among them.
    live: bool,
    expanded: bool,
    /// Where the pointer last chose a row.
    pointer: Entity<Point<Pixels>>,
    fg: Hsla,
    muted: Hsla,
    accent: Hsla,
    on_accent: Hsla,
}

impl Rows {
    fn line(&self, index: usize, cx: &mut gpui::App) -> AnyElement {
        match &self.lines.all[index] {
            Line::Title(id, text) => self.title(id, text),
            Line::Item(item) => self.item(index, item, cx),
        }
    }

    fn title(&self, id: &'static str, text: &SharedString) -> AnyElement {
        div()
            .id(id)
            .accessibility_id(id)
            .role(gpui::Role::Heading)
            .aria_label(text.clone())
            .size_full()
            .flex()
            .items_end()
            .px(rem_px(SIDE - INSET))
            .pb(rem_px(6.0))
            .text_size(rem_px(12.0))
            .line_height(rem_px(16.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(self.muted)
            .child(text.clone())
            .into_any_element()
    }

    fn item(&self, line: usize, item: &PaletteItem, cx: &mut gpui::App) -> AnyElement {
        let index = self.lines.items.partition_point(|item| *item < line);
        let selected = index == self.selected;
        let (strong, soft) = if selected {
            (self.on_accent, self.on_accent.opacity(0.8))
        } else {
            (self.fg, self.muted)
        };
        let art = match (&item.file_icon, item.icon) {
            (Some(file), _) => Some(
                self.app
                    .update(cx, |app, _| {
                        app.maybe_request_file_icon(file);
                        app.file_icon(file)
                    })
                    .element(SLOT, strong),
            ),
            (None, Some(glyph)) if self.kind == PaletteKind::Goto => {
                Some(duotone_icon(glyph, 24.0, strong.opacity(0.8)))
            }
            (None, glyph) => glyph.map(|glyph| {
                icon(
                    glyph,
                    16.0,
                    strong.opacity(if selected { 1.0 } else { 0.75 }),
                )
            }),
        };
        let title = marked(&item.title, &item.highlight);
        let description = item
            .description
            .as_ref()
            .map(|text| marked(text, &item.description_highlight));
        let small = div()
            .text_size(rem_px(12.0))
            .line_height(rem_px(15.0))
            .text_color(soft);
        let texts = if self.kind == PaletteKind::Goto {
            v_flex()
                .child(div().child(title))
                // The end of a path says more than its beginning.
                .children(description.map(|path| small.text_ellipsis_start().child(path)))
        } else {
            h_flex()
                .items_end()
                .gap(rem_px(8.0))
                .child(div().min_w(px(0.0)).child(title))
                .children(
                    description
                        .filter(|_| selected || self.expanded)
                        .map(|purpose| {
                            small
                                .flex_1()
                                .min_w(px(0.0))
                                // Both texts sit on one baseline.
                                .pb(rem_px(1.0))
                                .child(purpose)
                        }),
                )
        };
        let shortcut = item
            .shortcut
            .as_ref()
            .and_then(|hint| self.shortcut(hint, selected, soft));
        let app = self.app.clone();
        let actions = vec![item.action.clone(), self.kind.close_action()];
        let id = (self.id, line);
        div()
            .id(id)
            .accessibility_id(SharedString::from(format!("{}-{index}", self.id)))
            .role(gpui::Role::ListBoxOption)
            .aria_label(item.title.clone())
            .aria_selected(selected)
            .size_full()
            .flex()
            .items_center()
            .gap(rem_px(GAP))
            .px(rem_px(SIDE - INSET))
            .rounded(rem_px(10.0))
            .rounded_smoothing_ios()
            .text_size(rem_px(14.0))
            .line_height(rem_px(18.0))
            .text_color(strong)
            .when(selected, |row| row.bg(self.accent))
            .child(slot(art))
            .child(
                texts
                    .flex_1()
                    .min_w(px(0.0))
                    // Not `truncate`: a box that clips itself escapes the fade of the list.
                    .whitespace_nowrap()
                    .text_ellipsis(),
            )
            .when(selected && !item.buttons.is_empty(), |row| {
                row.child(
                    h_flex()
                        .flex_none()
                        .children(item.buttons.iter().map(|button| self.button(button))),
                )
            })
            .children(shortcut)
            .when(self.live, |row| {
                let (kind, app, pointer) = (self.kind, self.app.clone(), self.pointer.clone());
                row.on_mouse_move(move |event, _, cx| {
                    // Rows sliding under a still pointer must not take the selection.
                    let moved = pointer.update(cx, |last, _| {
                        std::mem::replace(last, event.position) != event.position
                    });
                    if moved && !selected {
                        app.update(cx, |app, cx| app.point_at_palette_item(kind, index, cx));
                    }
                })
            })
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                cx.stop_propagation();
                app.update(cx, |app, cx| app.run_from_palette(actions.clone(), cx));
            })
            .into_any_element()
    }

    fn button(&self, button: &ItemButton) -> Stateful<Div> {
        let app = self.app.clone();
        let mut actions = vec![button.action.clone()];
        actions.extend(button.closes_palette.then(|| self.kind.close_action()));
        let (text, keys) = (button.tooltip.clone(), button.keys);
        glyph_button(button.id, button.icon, self.on_accent)
            .aria_label(text.clone())
            .tooltip(move |window, cx| {
                Tooltip::new(text.clone())
                    .key_binding(
                        keys.and_then(|keys| Keystroke::parse(keys).ok())
                            .map(Kbd::new),
                    )
                    .build(window, cx)
            })
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                cx.stop_propagation();
                app.update(cx, |app, cx| app.run_from_palette(actions.clone(), cx));
            })
    }

    /// Keys of a command as quiet text. On the selected row a click records new ones.
    fn shortcut(&self, hint: &ShortcutHint, selected: bool, soft: Hsla) -> Option<AnyElement> {
        let quiet = |text: SharedString| {
            div()
                .flex_none()
                .px(rem_px(5.0))
                .text_size(rem_px(12.0))
                .text_color(soft)
                .child(text)
        };
        let (id, keys, recording) = match hint {
            ShortcutHint::Label(text) => return Some(quiet(text.clone()).into_any_element()),
            ShortcutHint::Command {
                id,
                keys,
                recording,
            } => (id, keys, *recording),
        };
        let text: Option<SharedString> = if recording {
            Some(rust_i18n::t!("palette_shortcut_recording").into())
        } else {
            keys.as_ref().map(|keys| Kbd::format(keys).into())
        };
        if !selected {
            return text.map(|text| quiet(text).into_any_element());
        }
        let on_accent = self.on_accent;
        let button = match text {
            Some(text) => quiet(text)
                .id("command-shortcut")
                .role(gpui::Role::Button)
                .py(rem_px(2.0))
                .rounded(rem_px(6.0))
                .hover(move |keys| keys.bg(on_accent.opacity(0.2))),
            None => glyph_button("command-shortcut", AtlasIcon::Keyboard, on_accent),
        };
        let tooltip: SharedString = if recording {
            rust_i18n::t!("palette_shortcut_recording_tooltip").into()
        } else {
            rust_i18n::t!("palette_shortcut_edit_tooltip").into()
        };
        let (app, id) = (self.app.clone(), id.clone());
        Some(
            button
                .aria_label(tooltip.clone())
                .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    let record = vec![Action::StartCommandShortcutCapture(id.clone())];
                    app.update(cx, |app, cx| app.run_from_palette(record, cx));
                })
                .into_any_element(),
        )
    }
}

impl App {
    /// Get-or-create the native search input for a palette. Cleared to `None`
    /// on close so each open starts empty.
    pub(crate) fn palette_input_for(
        &mut self,
        kind: PaletteKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        match kind {
            PaletteKind::Goto => {
                // A pending pre-fill (Ctrl+L) seeds the input on creation only,
                // selected in full so Ctrl+C copies the path or typing replaces it.
                let prefill = if self.goto_input.is_none() {
                    self.goto_prefill.take().unwrap_or_default()
                } else {
                    String::new()
                };
                self.goto_input
                    .get_or_insert_with(|| {
                        crate::ui::text_input::single_line_selected(
                            window,
                            cx,
                            rust_i18n::t!("palette_search_files"),
                            prefill,
                        )
                    })
                    .clone()
            }
            PaletteKind::Commands => self
                .palette_input
                .get_or_insert_with(|| {
                    crate::ui::text_input::single_line(
                        window,
                        cx,
                        rust_i18n::t!("palette_search_commands"),
                        "",
                    )
                })
                .clone(),
            PaletteKind::Ext => self
                .ext_palette_input
                .get_or_insert_with(|| {
                    crate::ui::text_input::single_line(
                        window,
                        cx,
                        rust_i18n::t!("palette_search_options"),
                        "",
                    )
                })
                .clone(),
        }
    }

    /// Mirror the native input's text into the palette's neutral state. Returns
    /// `true` when the query changed (the caller may re-feed a search).
    pub(crate) fn sync_palette_query(
        &mut self,
        kind: PaletteKind,
        input: &Entity<InputState>,
        cx: &Context<Self>,
    ) -> bool {
        let query = input.read(cx).value().to_string();
        let state = kind.state(self);
        if query == state.query {
            return false;
        }
        state.query = query;
        state.selected_idx = INITIAL_SELECTION;
        state.scroll_to_selected = true;
        true
    }

    /// The whole palette for this frame, in front of the window it closes over.
    pub(crate) fn render_palette_panel(
        &mut self,
        spec: PaletteSpec,
        input: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let PaletteSpec {
            id,
            kind,
            sections,
            waiting,
            live,
            contents,
            empty_text,
        } = spec;
        let instant = self.still();
        let zoom = f32::from(window.rem_size()) / crate::ui::BASE_PX;
        let ink = kit::ink(cx);

        // Between a keystroke and its first answer the list does not move.
        let last = window.use_keyed_state("palette-lines", cx, |_, _| {
            (Rc::<Lines>::default(), None::<SharedString>)
        });
        let (lines, empty_text) = if waiting {
            last.read(cx).clone()
        } else {
            (Rc::new(Lines::new(sections)), empty_text)
        };
        last.update(cx, |last, _| *last = (lines.clone(), empty_text.clone()));
        let count = if live { lines.items.len() } else { 0 };

        let conflict = self.shortcut_conflict_message(cx);
        let room = window.viewport_size();
        let (width, top, tallest) = panel_frame([room.width.into(), room.height.into()], zoom);
        // One pixel of border above and below.
        let header = (SEARCH_ROW + conflict.as_ref().map_or(0.0, |_| CONFLICT_ROW)) * zoom + 2.0;
        let mut edges = vec![0.0];
        for line in &lines.all {
            let height = match line {
                Line::Title(..) => TITLE_ROW,
                Line::Item(_) => row_height(kind),
            };
            edges.push(edges[edges.len() - 1] + height * zoom);
        }
        let body = if lines.all.is_empty() {
            empty_text.as_ref().map_or(0.0, |_| row_height(kind) * zoom)
        } else {
            list_height(&edges, &lines.items, tallest - header - INSET * zoom)
        };
        let height = header + if body > 0.0 { body + INSET * zoom } else { 0.0 };

        if count > 0 && kind.state(self).selected_idx == INITIAL_SELECTION {
            // A fresh open or a new query starts from the top.
            kind.state(self).selected_idx = 0;
            kind.state(self).scroll_to_selected = true;
            self.palette_scroll.set_offset(Point::default());
        }
        let state = kind.state(self);
        let expanded = state.expanded;
        if count > 0 {
            state.selected_idx = state.selected_idx.min(count - 1);
        }
        let selected = match state.selected_idx {
            INITIAL_SELECTION => 0,
            index => index,
        };
        if std::mem::take(&mut state.scroll_to_selected) {
            if count > 0 {
                self.reveal_palette_line(&edges, &lines, selected, body);
            }
            if kind == PaletteKind::Commands {
                let item = lines.item(selected).filter(|_| count > 0);
                self.preview_selected_theme(item, window, cx);
            }
        }

        let theme = cx.theme();
        let (fg, translucent, danger) = (
            theme.popover_foreground,
            theme.popover.alpha < 1.0,
            theme.danger,
        );
        let rows = Rows {
            app: cx.entity(),
            lines: lines.clone(),
            id,
            kind,
            selected,
            live,
            expanded,
            pointer: window
                .use_keyed_state("palette-pointer", cx, |window, _| window.mouse_position()),
            fg,
            muted: ink.muted,
            accent: ink.accent,
            on_accent: cx.theme().accent_foreground,
        };

        let field = crate::ui::text_input::flat(input)
            .cleanable(true)
            .px(px(0.0))
            .py(px(0.0))
            .text_size(rem_px(21.0))
            .line_height(rem_px(SLOT));
        let search = h_flex()
            .flex_none()
            .h(rem_px(SEARCH_ROW))
            .pl(rem_px(SIDE))
            // As far from the side as from the top.
            .pr(rem_px((SEARCH_ROW - SLOT) / 2.0))
            .gap(rem_px(GAP))
            .child(slot(Some(icon(AtlasIcon::Search, 21.0, ink.muted))))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    // The field pads its clear button: bring it to the margin of the rows.
                    .mr(rem_px(-7.0))
                    // `Input::h` is for text areas: this is the plain style.
                    .child(gpui::Styled::h(field, rem_px(SLOT))),
            )
            .children(contents.map(|contents| {
                let app = cx.entity();
                let segment = |label: std::borrow::Cow<'static, str>| kit::Segment {
                    icon: None,
                    label: label.into(),
                };
                kit::segmented(
                    "goto-contents",
                    usize::from(contents),
                    vec![
                        segment(rust_i18n::t!("palette_btn_names")),
                        segment(rust_i18n::t!("palette_btn_content")),
                    ],
                    kit::SegmentLabels::Always,
                    instant,
                    Rc::new(move |choice, _, cx| {
                        app.update(cx, |app, cx| app.set_search_in_content(choice == 1, cx));
                    }),
                    window,
                    cx,
                )
            }));

        let message = |text: SharedString| {
            h_flex()
                .flex_none()
                .pl(rem_px(SIDE + SLOT + GAP))
                .pr(rem_px(SIDE))
                .text_size(rem_px(13.0))
                .child(div().min_w(px(0.0)).truncate().child(text))
        };
        let results = if lines.all.is_empty() {
            empty_text.map(|text| {
                message(text)
                    .h(rem_px(row_height(kind)))
                    .text_color(ink.muted)
                    .into_any_element()
            })
        } else {
            Some(self.palette_list(rows, edges, body, zoom))
        };

        let page = ((body / (row_height(kind) * zoom)) as isize - 1).max(1);
        let keys = Keys {
            kind,
            lines,
            count,
            page,
            input: input.clone(),
        };
        let shown = kit::glide(
            SharedString::from(format!("{id}-height")),
            // In hundreds, so the spring comes to rest at a tenth of a pixel.
            height / 100.0,
            kit::PANEL,
            instant,
            window,
            cx,
        ) * 100.0;
        let openness = kit::appear(
            SharedString::from(format!("{id}-open")),
            kit::SHEET,
            instant,
            window,
            cx,
        );
        let panel = palette_keys(keys, cx)
            .w(px(width))
            .h(px(shown))
            .popover_style(cx)
            .when(translucent, |panel| {
                panel.backdrop_filter(vec![gpui::Filter::Blur(px(48.0))])
            })
            .rounded(rem_px(RADIUS))
            .occlude()
            .opacity(0.4 + 0.6 * openness.clamp(0.0, 1.0))
            .scale(0.96 + 0.04 * openness)
            .child(search)
            .children(conflict.map(|text| {
                message(text.into())
                    .h(rem_px(CONFLICT_ROW))
                    .text_color(danger)
            }))
            .children(results.map(|results| {
                // While the panel grows or shrinks, the list is cut off above its round corners.
                div()
                    .relative()
                    .flex_1()
                    .min_h(px(0.0))
                    .mb(rem_px(INSET))
                    .overflow_hidden()
                    .child(results)
                    .child(
                        Scrollbar::vertical(&self.palette_scroll)
                            .scrollbar_show(ScrollbarShow::Scrolling),
                    )
            }))
            // A click inside the shell must never reach the dismissing scrim.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

        let positioned = div()
            .absolute()
            .top(px(top))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(panel)
            .into_any_element();
        let (view, focus) = (cx.entity(), self.overlay_focus(cx));
        self.overlay_scrim(view, kind.close_action(), focus, positioned, false, cx)
    }

    /// Builds only the lines in view, and softens the edge that hides more of them.
    fn palette_list(&self, rows: Rows, edges: Vec<f32>, body: f32, zoom: f32) -> AnyElement {
        let (ease, boost) = crate::app::scroll_smooth_params(self.state.settings.scroll_smoothness);
        self.palette_scroll.set_smooth(ease, boost);
        self.palette_scroll
            .set_line_scroll_height(px(row_height(rows.kind) * zoom));
        let content = edges[edges.len() - 1];
        let above = -f32::from(self.palette_scroll.offset().y);
        let fade = |hidden: f32| px(hidden.clamp(0.0, 18.0 * zoom)).into();
        div()
            .id("palette-list")
            .role(gpui::Role::ListBox)
            .aria_label(rust_i18n::t!("palette_results"))
            .w_full()
            .h(px(body))
            .overflow_y_scroll()
            .overflow_fade(Edges {
                top: fade(above),
                bottom: fade(content - body - above),
                ..Edges::<gpui::AbsoluteLength>::zero()
            })
            .track_scroll(&self.palette_scroll)
            .child(
                kit::measured(move |bounds, window, cx| {
                    let view = window.content_mask().bounds;
                    let shown = visible_lines(
                        &edges,
                        f32::from(view.top() - bounds.top()),
                        f32::from(view.bottom() - bounds.top()),
                    );
                    div()
                        .relative()
                        .size_full()
                        .children(shown.map(|line| {
                            div()
                                .absolute()
                                .top(px(edges[line]))
                                .h(px(edges[line + 1] - edges[line]))
                                .left(rem_px(INSET))
                                .right(rem_px(INSET))
                                .child(rows.line(line, cx))
                        }))
                        .into_any_element()
                })
                .w_full()
                .h(px(content)),
            )
            .into_any_element()
    }

    /// Scrolls only as far as the selection needs, with the title of its section if it leads it.
    fn reveal_palette_line(&self, edges: &[f32], lines: &Lines, index: usize, viewport: f32) {
        let Some(&line) = lines.items.get(index) else {
            return;
        };
        let first = match line.checked_sub(1).map(|above| &lines.all[above]) {
            Some(Line::Title(..)) => line - 1,
            _ => line,
        };
        let offset = self.palette_scroll.offset();
        let current = (-f32::from(offset.y)).max(0.0);
        let target = crate::ui::dg::scroll::keyboard_target(
            edges[first],
            edges[line + 1] - edges[first],
            viewport,
            current,
            edges[edges.len() - 1] - viewport,
        );
        if (target - current).abs() > 0.5 {
            self.set_keyboard_scroll_offset(
                &self.palette_scroll,
                gpui::point(offset.x, px(-target)),
            );
        }
    }

    /// A theme reached from the keyboard shows on the whole window until the selection leaves it.
    fn preview_selected_theme(
        &mut self,
        item: Option<&PaletteItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match item.map(|item| &item.action) {
            Some(Action::SetTheme(name)) => self.preview_theme(name.clone()),
            _ => self.restore_theme_preview(),
        }
        if self.theme_dirty {
            // Only the palette is being drawn: the window follows on the next frame.
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        }
    }

    /// The pointer selects without scrolling and without trying themes on.
    fn point_at_palette_item(&mut self, kind: PaletteKind, index: usize, cx: &mut Context<Self>) {
        kind.state(self).selected_idx = index;
        if kind == PaletteKind::Commands {
            self.restore_theme_preview();
        }
        if self.theme_dirty {
            cx.notify();
        } else {
            self.notify_palette(cx);
        }
    }

    fn run_from_palette(&mut self, actions: Vec<Action>, cx: &mut Context<Self>) {
        self.process_actions(actions);
        self.flush_dirty_panes(cx);
        // Many commands change the pane without marking it, as from their shortcut.
        self.notify_pane(self.state.focused_tile, cx);
        cx.notify();
    }

    /// Moves the selection by `by` rows; `isize::MIN` and `isize::MAX` reach the ends.
    fn move_palette_selection(&mut self, keys: &Keys, by: isize, cx: &mut Context<Self>) {
        if keys.count == 0 {
            return;
        }
        let state = keys.kind.state(self);
        state.selected_idx = state
            .selected_idx
            .saturating_add_signed(by)
            .min(keys.count - 1);
        state.scroll_to_selected = true;
        self.notify_palette(cx);
    }

    /// Navigation, confirm and dismiss. Editing and the clipboard belong to the text field.
    /// Returns `true` when the key is used up.
    fn handle_palette_key(
        &mut self,
        keys: &Keys,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let modifiers = &event.keystroke.modifiers;
        let by = match event.keystroke.key.as_str() {
            "enter" => {
                self.run_palette_selection(keys, modifiers, cx);
                return true;
            }
            "escape" => {
                self.palette_escape(keys, window, cx);
                return true;
            }
            "tab" => {
                self.palette_tab(keys, window, cx);
                return true;
            }
            "up" => -1,
            "down" => 1,
            "pageup" => -keys.page,
            "pagedown" => keys.page,
            "home" if modifiers.control || modifiers.platform => isize::MIN,
            "end" if modifiers.control || modifiers.platform => isize::MAX,
            _ => return false,
        };
        self.move_palette_selection(keys, by, cx);
        true
    }

    fn run_palette_selection(
        &mut self,
        keys: &Keys,
        modifiers: &Modifiers,
        cx: &mut Context<Self>,
    ) {
        let goto = keys.kind == PaletteKind::Goto;
        let typed = keys.input.read(cx).value();
        let state = keys.kind.state(self);
        let index = state.selected_idx;
        // A path pasted and entered at once is not what the list on screen answers.
        let current = keys.count > 0 && (!goto || state.query == typed);
        let action = match keys.lines.item(index).filter(|_| current) {
            Some(item) => Some(item.action.clone()),
            None if goto => self.open_typed_path(typed.trim()),
            None => None,
        };
        let Some(action) = action else {
            return;
        };
        let mut actions = if goto {
            open_elsewhere(action, modifiers, self.focused_tabs())
        } else {
            vec![action]
        };
        actions.push(keys.kind.close_action());
        self.run_from_palette(actions, cx);
    }

    /// Esc empties a file search first; anything else it dismisses.
    fn palette_escape(&mut self, keys: &Keys, window: &mut Window, cx: &mut Context<Self>) {
        if keys.kind == PaletteKind::Goto && !keys.input.read(cx).value().trim().is_empty() {
            keys.input
                .update(cx, |input, cx| input.set_value("", window, cx));
            self.notify_palette(cx);
        } else {
            self.run_from_palette(vec![keys.kind.close_action()], cx);
        }
    }

    /// Tab goes into the selected folder, or shows what every command does.
    fn palette_tab(&mut self, keys: &Keys, window: &mut Window, cx: &mut Context<Self>) {
        let index = keys.kind.state(self).selected_idx;
        let item = keys.lines.item(index).filter(|_| keys.count > 0);
        if let Some(folder) = item.and_then(|item| item.expand.clone()) {
            keys.input
                .update(cx, |input, cx| input.set_value(folder, window, cx));
        } else {
            let state = keys.kind.state(self);
            state.expanded = !state.expanded;
        }
        self.notify_palette(cx);
    }
}

/// The panel's shell with its keyboard. The focused field turns some keys into its own actions
/// before any key listener runs, so those are caught as actions, on their way down to it.
fn palette_keys(keys: Keys, cx: &mut Context<App>) -> Div {
    /// Home and End belong to the text as long as there is some.
    fn moves<A: gpui::Action>(
        panel: Div,
        keys: &Keys,
        by: isize,
        with_text: bool,
        cx: &mut Context<App>,
    ) -> Div {
        let keys = keys.clone();
        panel.capture_action(cx.listener(move |app, _: &A, _, cx| {
            if app.command_shortcut_capture.is_none()
                && (with_text || keys.kind.state(app).query.is_empty())
            {
                cx.stop_propagation();
                app.move_palette_selection(&keys, by, cx);
            }
        }))
    }
    // First in line: a shortcut being recorded takes every key.
    let panel = crate::input::shortcuts::capture_shortcut_input_actions(v_flex(), cx);
    let panel = moves::<MoveHome>(panel, &keys, isize::MIN, false, cx);
    let panel = moves::<MoveEnd>(panel, &keys, isize::MAX, false, cx);
    let panel = moves::<MoveToStart>(panel, &keys, isize::MIN, true, cx);
    let panel = moves::<MoveToEnd>(panel, &keys, isize::MAX, true, cx);
    let panel = moves::<MovePageUp>(panel, &keys, -keys.page, true, cx);
    let panel = moves::<MovePageDown>(panel, &keys, keys.page, true, cx);
    let (tab, escape) = (keys.clone(), keys.clone());
    panel
        .capture_action(cx.listener(move |app, _: &IndentInline, window, cx| {
            cx.stop_propagation();
            app.palette_tab(&tab, window, cx);
        }))
        .capture_action(cx.listener(move |app, _: &InputEscape, window, cx| {
            cx.stop_propagation();
            app.palette_escape(&escape, window, cx);
        }))
        .capture_key_down(cx.listener(move |app, event: &KeyDownEvent, window, cx| {
            if app.handle_command_shortcut_key(event) {
                cx.stop_propagation();
                cx.notify();
            } else if app.handle_palette_key(&keys, event, window, cx) {
                cx.stop_propagation();
            }
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_panel_stays_inside_small_and_zoomed_windows() {
        for [width, height] in [[320.0, 260.0], [980.0, 748.0], [1920.0, 1080.0]] {
            for zoom in [0.75, 1.0, 1.5, 2.5] {
                let (panel, top, tallest) = panel_frame([width, height], zoom);
                assert!(panel > 0.0 && panel < width);
                assert!(top > 0.0 && tallest > SEARCH_ROW * zoom);
                assert!(top + tallest < height);
            }
        }
    }

    #[test]
    fn a_long_list_ends_within_a_row_and_a_short_one_with_its_last() {
        // Title, row, title, row, row.
        let (edges, rows) = ([0.0, 30.0, 70.0, 100.0, 140.0, 180.0], [1, 3, 4]);
        assert_eq!(list_height(&edges, &rows, 180.0), 180.0);
        assert_eq!(list_height(&edges, &rows, 179.0), 164.0);
        // Never at a title: that would look like the end.
        assert_eq!(list_height(&edges, &rows, 110.0), 54.0);
        assert_eq!(list_height(&edges, &rows, 20.0), 20.0);
        assert_eq!(list_height(&edges, &rows, -5.0), 0.0);
    }

    #[test]
    fn only_the_lines_in_view_are_built_and_none_is_skipped() {
        let mut edges = vec![0.0];
        for line in 0..200 {
            edges.push(edges[line] + if line % 7 == 0 { 30.0 } else { 44.0 });
        }
        for (from, to) in [
            (0.0, 400.0),
            (13.0, 413.0),
            (777.0, 780.0),
            (8_000.0, 9_000.0),
        ] {
            let shown = visible_lines(&edges, from, to);
            for line in 0..200 {
                let intersects = edges[line] < to && edges[line + 1] > from;
                assert_eq!(shown.contains(&line), intersects, "line {line} from {from}");
            }
        }
        assert!(visible_lines(&edges, 9_000.0, 9_400.0).is_empty());
        assert!(visible_lines(&[0.0], 0.0, 400.0).is_empty());
    }

    #[test]
    fn titles_are_listed_but_never_selected() {
        let section = |id, title: Option<&'static str>, names: &[&'static str]| PaletteSection {
            id,
            title: title.map(Into::into),
            items: names
                .iter()
                .map(|name| PaletteItem::new(*name, Action::ClosePalette))
                .collect(),
        };
        let lines = Lines::new(vec![
            section("folders", Some("Folders"), &["Projects", "Photos"]),
            section("plain", None, &["Notes"]),
        ]);
        assert_eq!(lines.all.len(), 4);
        assert_eq!(lines.items, [1, 2, 3]);
        assert_eq!(lines.item(2).map(|item| item.title.as_ref()), Some("Notes"));
        assert!(lines.item(3).is_none());
    }

    #[test]
    fn modifiers_open_a_result_elsewhere_and_create_it_first() {
        let pane = atlas_model::layout_tree::TileId(1);
        let keys = |control, alt, shift| Modifiers {
            control,
            alt,
            shift,
            ..Modifiers::default()
        };
        let open =
            |keys: Modifiers| open_elsewhere(Action::Open(vec!["home/a.txt".into()]), &keys, pane);
        assert!(matches!(
            &open(keys(false, false, false))[..],
            [Action::Open(_)]
        ));
        assert!(matches!(
            &open(keys(true, false, false))[..],
            [Action::OpenDirInRightSplit { .. }]
        ));
        for modifiers in [keys(false, true, false), keys(true, false, true)] {
            assert!(matches!(
                &open(modifiers)[..],
                [Action::OpenDirInBottomSplit { .. }]
            ));
        }
        assert!(matches!(
            &open(keys(false, false, true))[..],
            [Action::OpenPathInNewWindow(_)]
        ));
        let create = Action::CreateFolder {
            parent: "home".into(),
            name: "new".into(),
        };
        assert!(matches!(
            &open_elsewhere(create, &keys(true, false, false), pane)[..],
            [Action::CreateFolder { .. }, Action::OpenDirInRightSplit { path, .. }]
                if path == std::path::Path::new("home/new")
        ));
    }
}
