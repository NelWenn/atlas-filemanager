//! The shortcuts page: every command whose keys can change, group by group.
//!
//! A click or Enter records the next keys pressed; the engine is `input/shortcuts.rs`
//! (conflicts, reserved keys, one set per profile). While it records, the focus leaves the
//! search field, so the keys reach the window instead of being typed.

use super::super::t;
use super::{empty_results, footer, line, push_button, veil, SIDE};
use crate::app::App;
use crate::input::shortcuts::CommandShortcutPrefs;
use crate::ui::icons::{icon, AtlasIcon};
use crate::ui::kit;
use crate::ui::palette::ShortcutCommand;
use crate::ui::rem_px;
use atlas_core::search::fuzzy::FuzzyScorer;
use gpui::prelude::*;
use gpui::ColorExt as _;
use gpui::{div, px, uniform_list, AnyElement, Context, Keystroke, Role, SharedString};
use gpui_component::button::Button;
use gpui_component::scroll::ScrollableElement;
use gpui_component::{ActiveTheme, Disableable as _, Sizable as _};
use std::ops::Range;
use std::rc::Rc;

/// Headings and commands alike: the list measures one line for all.
const LINE_H: f32 = 40.0;

/// What a line of the list holds; commands by their place among the ones shown.
enum Line {
    Heading(SharedString),
    Command {
        index: usize,
        first: bool,
        last: bool,
    },
}

/// Quiet key caps for a stored binding: "ctrl-shift-t" reads Ctrl, Shift, T.
fn key_caps(keys: &str, cx: &gpui::App) -> AnyElement {
    let ink = kit::ink(cx);
    let text = Keystroke::parse(keys).map_or_else(
        |_| keys.to_owned(),
        |keys| gpui_component::kbd::Kbd::format(&keys),
    );
    let mut caps: Vec<String> = text
        .split('+')
        .filter(|cap| !cap.is_empty())
        .map(str::to_owned)
        .collect();
    if text.ends_with('+') {
        caps.push("+".into());
    }
    div()
        .flex()
        .flex_none()
        .gap(rem_px(3.0))
        .children(caps.into_iter().map(|cap| {
            div()
                .flex()
                .items_center()
                .justify_center()
                .min_w(rem_px(20.0))
                .h(rem_px(20.0))
                .px(rem_px(6.0))
                .rounded(rem_px(5.0))
                .bg(ink.fill)
                .text_size(rem_px(12.0))
                .text_color(ink.fg.opacity(0.78))
                .child(cap)
        }))
        .into_any_element()
}

/// Name of a command the palette has no use for right now: nothing is selected, or the
/// Trash is not in front. `None` when nothing translates it.
fn command_title(id: &str) -> Option<SharedString> {
    let derived = format!("cmd_{}_title", id.replace(['.', '-'], "_"));
    let key = match id {
        "files.convert" => "convert_title",
        "files.copy" => "root_copy",
        "files.cut" => "root_cut",
        "files.paste" => "root_paste",
        "files.paste-shortcut" => "cmd_paste_shortcut_title",
        "files.paste-symlink" => "cmd_paste_symlink_title",
        "files.extract-here" => "ctx_extract_here",
        "files.extract-to-folder" => "ctx_extract_to_folders",
        "files.extract-to" => "ctx_extract_to",
        "files.open-dirs-in-tabs" => "cmd_files_open_dirs_tabs_title",
        "files.context-menu" => "sp_command_menu",
        "view.sidebar-collapse" => "sp_command_sidebar",
        _ => &derived,
    };
    let title = t(key);
    // Search words may follow the name; an unknown key comes back as it is.
    let name = title.split('^').next().unwrap_or_default();
    (!title.ends_with(key)).then(|| SharedString::from(name.to_owned()))
}

impl App {
    /// Every command whose keys can change, group by group.
    pub(super) fn settings_commands(&self, cx: &gpui::App) -> Vec<ShortcutCommand> {
        let mut commands = self.shortcut_commands(cx);
        let family = |id: &'static str| id.split('.').next();
        // What the palette does not offer comes back named after its identifier, in
        // English, with that identifier for only search word.
        let nameless = |command: &ShortcutCommand| command.keywords == command.id;
        let named: Vec<_> = commands
            .iter()
            .filter(|command| !nameless(command))
            .map(|command| (family(command.id), command.group.clone()))
            .collect();
        for command in commands.iter_mut().filter(|command| nameless(command)) {
            if let Some(title) = command_title(command.id) {
                command.title = title;
            }
            let relative = named.iter().find(|(name, _)| *name == family(command.id));
            if let Some((_, group)) = relative {
                command.group.clone_from(group);
            }
        }
        let mut groups: Vec<SharedString> = Vec::new();
        for command in &commands {
            if !groups.contains(&command.group) {
                groups.push(command.group.clone());
            }
        }
        commands.sort_by_key(|command| groups.iter().position(|group| *group == command.group));
        commands
    }

    pub(super) fn settings_matching_commands(&mut self, query: &str) -> Vec<usize> {
        let prefs = self.command_shortcut_prefs();
        let commands = match &self.settings_ui.drill {
            Some(drill) => &drill.commands,
            None => return Vec::new(),
        };
        let Some(pattern) = FuzzyScorer::parse_pattern(query) else {
            return (0..commands.len()).collect();
        };
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        let mut hits: Vec<(u32, usize)> = commands
            .iter()
            .enumerate()
            .filter_map(|(index, command)| {
                let score = self
                    .fuzzy_scorer
                    .score_pattern(&pattern, &command.title)
                    .map(|score| score + 20)
                    .or_else(|| {
                        let text = format!(
                            "{} {} {} {} {}",
                            command.title,
                            command.group,
                            command.keywords,
                            command.id,
                            prefs.shortcut_string(command.id).unwrap_or_default()
                        )
                        .to_lowercase();
                        words.iter().all(|word| text.contains(word)).then_some(1)
                    })?;
                Some((score, index))
            })
            .collect();
        hits.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
        hits.into_iter().map(|(_, index)| index).collect()
    }

    /// The groups under their headings, or the matches of a search on one tile.
    fn settings_shortcut_lines(&self) -> Vec<Line> {
        let Some(drill) = &self.settings_ui.drill else {
            return Vec::new();
        };
        let count = drill.shown.len();
        let searching = count < drill.commands.len();
        let group = |index: usize| {
            drill
                .commands
                .get(*drill.shown.get(index)?)
                .map(|command| &command.group)
        };
        let mut lines = Vec::with_capacity(count + 8);
        for index in 0..count {
            let first = index == 0 || !searching && group(index) != group(index - 1);
            let last = index + 1 == count || !searching && group(index) != group(index + 1);
            if first && !searching {
                lines.extend(group(index).cloned().map(Line::Heading));
            }
            lines.push(Line::Command { index, first, last });
        }
        lines
    }

    /// Keep the command the arrows are on in sight, its heading included.
    pub(super) fn settings_scroll_to_shortcut(&self, index: usize) {
        let line = self
            .settings_shortcut_lines()
            .iter()
            .position(|line| matches!(line, Line::Command { index: at, .. } if *at == index));
        if let Some(line) = line {
            let list = &self.settings_ui.list_scroll;
            // From the first command of all, the list starts over with its heading.
            let line = if index == 0 { 0 } else { line };
            list.scroll_to_item(line, gpui::ScrollStrategy::Nearest);
        }
    }

    pub(super) fn settings_shortcuts_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(drill) = &self.settings_ui.drill else {
            return div().into_any_element();
        };
        if drill.shown.is_empty() {
            let query = drill.input.as_ref().map(|input| input.read(cx).value());
            return empty_results(query.unwrap_or_default().trim(), cx);
        }
        let lines = Rc::new(self.settings_shortcut_lines());
        let count = lines.len();
        let scroll = self.settings_ui.list_scroll.clone();
        let base = scroll.0.borrow().base_handle.clone();
        let list = uniform_list(
            "settings-shortcuts",
            count,
            cx.processor(move |app: &mut App, range: Range<usize>, _, cx| {
                let prefs = app.command_shortcut_prefs();
                range
                    .filter_map(|at| match lines.get(at)? {
                        Line::Heading(text) => Some(
                            div()
                                .flex()
                                .flex_col()
                                .justify_end()
                                .w_full()
                                .h(rem_px(LINE_H))
                                .child(
                                    kit::field_label(text.clone(), cx)
                                        .pl(rem_px(12.0))
                                        .pb(rem_px(6.0)),
                                )
                                .into_any_element(),
                        ),
                        Line::Command { index, first, last } => {
                            app.settings_shortcut_row(*index, *first, *last, &prefs, cx)
                        }
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .size_full()
        .px(rem_px(SIDE))
        .track_scroll(&scroll);
        let customized = self.command_shortcut_prefs().any_customized();
        let focus = self.overlay_focus(cx);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .track_focus(&focus)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h(px(0.0))
                    // Up to the field in the header: the first heading stands low in its line.
                    .mt(rem_px(-10.0))
                    .child(list)
                    .child(veil(&base, cx))
                    .vertical_scrollbar(&scroll),
            )
            .child(footer(push_button(
                "sp-reset-shortcuts",
                t("sp_shortcuts_reset"),
                Button::new("reset")
                    .small()
                    .label(t("sp_shortcuts_reset"))
                    .disabled(!customized)
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.reset_all_command_shortcuts();
                        cx.notify();
                    })),
            )))
            .into_any_element()
    }

    fn settings_shortcut_row(
        &self,
        index: usize,
        first: bool,
        last: bool,
        prefs: &CommandShortcutPrefs,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let ink = kit::ink(cx);
        let theme = cx.theme();
        let (on_accent, danger) = (theme.accent_foreground, theme.danger);
        let drill = self.settings_ui.drill.as_ref()?;
        let command = drill.commands.get(*drill.shown.get(index)?)?;
        let id = command.id;
        let recording = self.command_shortcut_capture.as_deref() == Some(id);
        let current = drill.selected == index;
        let conflict = self
            .command_shortcut_conflict
            .as_deref()
            .filter(|_| recording)
            .map(|taken| {
                let other = drill.commands.iter().find(|command| command.id == taken);
                let name = other.map_or(taken, |command| command.title.as_ref());
                rust_i18n::t!("shortcut_conflict", command = name).to_string()
            });
        let note = match conflict {
            Some(text) => {
                let text = div().truncate().text_color(danger).child(text);
                Some(text.into_any_element())
            }
            None => recording.then(|| t("sp_shortcut_hint").into_any_element()),
        };
        let keys = prefs.shortcut_string(id);
        let value = keys
            .clone()
            .map_or_else(|| t("sp_shortcut_none"), Into::into);
        let keys = match keys {
            _ if recording => div()
                .flex()
                .flex_none()
                .items_center()
                .h(rem_px(22.0))
                .px(rem_px(10.0))
                .rounded(rem_px(6.0))
                .bg(ink.accent)
                .text_size(rem_px(12.0))
                .text_color(on_accent)
                .child(t("sp_shortcut_listening"))
                .into_any_element(),
            Some(keys) => key_caps(&keys, cx),
            None => div()
                .flex_none()
                .text_size(rem_px(12.0))
                .text_color(ink.muted)
                .child(t("sp_shortcut_none"))
                .into_any_element(),
        };
        let corners = kit::run_corners(!first, !last, px(10.0));
        // While it listens, the field for the keys is mark enough.
        let fill = (current && !recording).then_some(ink.hover);
        let row = line(id, command.title.clone(), note, fill, false, cx)
            .w_full()
            .h(rem_px(LINE_H))
            .py_0()
            .bg(ink.fill)
            .rounded_tl(corners.top_left)
            .rounded_tr(corners.top_right)
            .rounded_bl(corners.bottom_left)
            .rounded_br(corners.bottom_right)
            .when(!first, |row| {
                row.child(
                    div()
                        .absolute()
                        .top_0()
                        .left(rem_px(12.0))
                        .right(rem_px(12.0))
                        .h(px(1.0))
                        .bg(ink.hairline),
                )
            })
            .accessibility_id(SharedString::from(format!("sp-sc-{id}")))
            .role(Role::Button)
            .aria_label(command.title.clone())
            .aria_value(value)
            .when(prefs.customized(id) && !recording, |row| {
                row.child(
                    div()
                        .id("reset")
                        .relative()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(rem_px(22.0))
                        .rounded(rem_px(6.0))
                        .opacity(if current { 1.0 } else { 0.0 })
                        .hover(move |button| button.bg(ink.hover))
                        .tooltip(|window, cx| {
                            gpui_component::tooltip::Tooltip::new(t("sp_reset")).build(window, cx)
                        })
                        .child(icon(AtlasIcon::ArrowCounterClockwise, 13.0, ink.muted))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            cx.stop_propagation();
                            app.reset_command_shortcut(id);
                            cx.notify();
                        })),
                )
            })
            .child(div().relative().flex().flex_none().child(keys))
            .on_hover(cx.listener(move |app, hovered: &bool, _, cx| {
                if *hovered && app.command_shortcut_capture.is_none() {
                    app.settings_highlight(index, cx);
                }
            }))
            .on_click(cx.listener(move |app, _, _, cx| {
                if let Some(drill) = &mut app.settings_ui.drill {
                    drill.selected = index;
                }
                app.start_command_shortcut_capture(id.to_owned());
                cx.notify();
            }));
        Some(row.into_any_element())
    }

    fn settings_selected_command(&self) -> Option<&'static str> {
        let drill = self.settings_ui.drill.as_ref()?;
        let command = drill.commands.get(*drill.shown.get(drill.selected)?)?;
        Some(command.id)
    }

    /// Enter: the next keys pressed become the shortcut of the command the arrows are on.
    pub(super) fn settings_record_selected(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.settings_selected_command() {
            self.start_command_shortcut_capture(id.to_owned());
            cx.notify();
        }
    }

    pub(super) fn settings_reset_selected_shortcut(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.settings_selected_command() {
            self.reset_command_shortcut(id);
            cx.notify();
        }
    }
}
