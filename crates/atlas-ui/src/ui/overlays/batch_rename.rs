//! Renames the whole selection by one rule, and shows every name it makes beforehand.

use crate::app::App;
use crate::input::action::Action;
use crate::ui::icons::{file_type_icon, icon, AtlasIcon};
use crate::ui::{humanize, kit, rem_px, text_input};
use atlas_model::batch_rename::{BatchRenameState, RenameIssue, RenameRule};
use atlas_model::file_entry::FileKind;
use atlas_model::pane::TabId;
use gpui::prelude::*;
use gpui::ColorExt as _;
use gpui::{
    div, px, uniform_list, AnyElement, Context, Entity, FocusHandle, Focusable as _, FontWeight,
    HighlightStyle, KeyDownEvent, ScrollStrategy, SharedString, StyledText, Subscription,
    UniformListScrollHandle, Window,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::{IndentInline, InputEvent, InputState, OutdentInline};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::{h_flex, v_flex, ActiveTheme as _, Disableable as _};
use std::path::PathBuf;
use std::rc::Rc;

const ROW: f32 = 28.0;
/// More names than this scroll; half of one tells that there are more.
const ROWS_SHOWN: f32 = 8.5;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Way {
    Replace,
    Add,
    Number,
    Dates,
}

/// Fields of the dialog. The files and their new names are in `state.batch_rename`.
pub(crate) struct BatchForm {
    way: Way,
    /// Text goes after the name instead of before it, a number in place of the one it has.
    second: bool,
    find: Entity<InputState>,
    with: Entity<InputState>,
    text: Entity<InputState>,
    separator: Entity<InputState>,
    start: Entity<InputState>,
    scroll: UniformListScrollHandle,
    _changes: Vec<Subscription>,
}

impl BatchForm {
    fn new(window: &mut Window, cx: &mut Context<App>) -> Self {
        let mut field = |initial: &str| text_input::single_line(window, cx, "", initial);
        let (find, with, text, separator, start) =
            (field(""), field(""), field(""), field("_"), field("1"));
        let _changes = [&find, &with, &text, &separator, &start]
            .into_iter()
            .map(|input| {
                cx.subscribe(input, |this, _, event, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.preview_batch(cx);
                        cx.notify();
                    }
                })
            })
            .collect();
        Self {
            way: Way::Replace,
            second: false,
            find,
            with,
            text,
            separator,
            start,
            scroll: UniformListScrollHandle::new(),
            _changes,
        }
    }

    fn fields(&self) -> Vec<&Entity<InputState>> {
        match self.way {
            Way::Replace => vec![&self.find, &self.with],
            Way::Add => vec![&self.text],
            Way::Number if self.second => vec![&self.start],
            Way::Number => vec![&self.separator],
            Way::Dates => Vec::new(),
        }
    }

    fn rule(&self, cx: &gpui::App) -> RenameRule {
        let value = |input: &Entity<InputState>| input.read(cx).value().to_string();
        match self.way {
            Way::Replace => RenameRule::Replace {
                find: value(&self.find),
                with: value(&self.with),
            },
            Way::Add if self.second => RenameRule::Suffix(value(&self.text)),
            Way::Add => RenameRule::Prefix(value(&self.text)),
            Way::Number if self.second => RenameRule::Renumber {
                start: value(&self.start).trim().parse().unwrap_or(1),
            },
            Way::Number => RenameRule::Number {
                separator: value(&self.separator),
            },
            Way::Dates => RenameRule::IsoDates,
        }
    }
}

impl App {
    /// Ask how to rename `files`, all of them shown in `pane`.
    pub(crate) fn open_batch_rename(&mut self, pane: TabId, files: Vec<(PathBuf, FileKind)>) {
        let feature = atlas_model::edition::Feature::BatchRename;
        if files.is_empty() || !self.allow_edition_action(feature, files.len()) {
            return;
        }
        // Names taken in a folder unfolded inside the tree, or by a hidden file, are not
        // known here: starting the renames checks the disk again.
        let siblings = self
            .state
            .tab_states
            .get(&pane)
            .into_iter()
            .flat_map(|tab| {
                let columns = tab.miller.columns.iter().flat_map(|c| c.entries.iter());
                tab.entries.iter().chain(columns).map(|entry| entry.path())
            });
        self.state.batch_rename = Some(BatchRenameState::new(files, siblings));
        self.batch_form = None;
    }

    pub(crate) fn close_batch_rename(&mut self) {
        self.state.batch_rename = None;
        self.batch_form = None;
    }

    /// Create the dialog's fields when it opens; the one in use keeps the keyboard.
    pub(crate) fn batch_rename_focus(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> FocusHandle {
        if self.batch_form.is_none() {
            self.batch_form = Some(BatchForm::new(window, cx));
        }
        let handles: Vec<FocusHandle> = self
            .batch_form
            .iter()
            .flat_map(BatchForm::fields)
            .map(|input| input.read(cx).focus_handle(cx))
            .collect();
        handles
            .iter()
            .find(|handle| handle.is_focused(window))
            .or_else(|| handles.first())
            .cloned()
            .unwrap_or_else(|| self.overlay_focus(cx))
    }

    fn preview_batch(&mut self, cx: &gpui::App) {
        if let (Some(batch), Some(form)) = (&mut self.state.batch_rename, &self.batch_form) {
            form.scroll.scroll_to_item(0, ScrollStrategy::Top);
            batch.apply(&form.rule(cx), |name| {
                atlas_core::fs::transfer::validate_filename(name).is_ok()
            });
        }
    }

    fn change_batch_form(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut BatchForm),
    ) {
        if let Some(form) = &mut self.batch_form {
            change(form);
        }
        self.preview_batch(cx);
        // The field in use may have left with the previous rule.
        let field = self.batch_rename_focus(window, cx);
        window.focus(&field, cx);
        cx.notify();
    }

    pub(crate) fn render_batch_rename(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.batch_rename_focus(window, cx);
        let focus = self.overlay_focus(cx);
        let instant = self.still();
        let ink = kit::ink(cx);
        let danger = cx.theme().danger;
        let (Some(batch), Some(form)) = (&self.state.batch_rename, &self.batch_form) else {
            return div().into_any_element();
        };
        let (has_numbers, has_dates) = batch.holds();
        let ways = ways(has_dates);
        let (way, second) = (form.way, form.second);
        let count = batch.files.len();
        let changes = batch.pairs().len();
        let issues = |issue| batch.issues.iter().filter(|i| **i == Some(issue)).count();
        let conflict = match (issues(RenameIssue::Taken), issues(RenameIssue::Invalid)) {
            (0, 0) => None,
            (0, 1) => Some(rust_i18n::t!("batch_invalid_one")),
            (0, n) => Some(rust_i18n::t!("batch_invalid_many", count = n)),
            (1, _) => Some(rust_i18n::t!("batch_taken_one")),
            (n, _) => Some(rust_i18n::t!("batch_taken_many", count = n)),
        };
        let ready = conflict.is_none() && changes > 0;
        let scroll = form.scroll.clone();

        let labelled = |key: &str, input: &Entity<InputState>, cx: &gpui::App| {
            v_flex()
                .flex_1()
                .min_w(px(0.0))
                .gap(rem_px(6.0))
                .child(kit::field_label(rust_i18n::t!(key).into_owned(), cx))
                .child(text_input::bordered(input))
        };
        let options = h_flex().items_start().gap(rem_px(12.0));
        let options = match way {
            Way::Replace => options
                .child(labelled("batch_find", &form.find, cx))
                .child(labelled("batch_replace", &form.with, cx)),
            Way::Add => options.child(labelled("batch_text", &form.text, cx)),
            // One or two characters: a field to match.
            Way::Number if second => {
                options.child(labelled("batch_start", &form.start, cx).max_w(rem_px(120.0)))
            }
            Way::Number => {
                options.child(labelled("batch_separator", &form.separator, cx).max_w(rem_px(120.0)))
            }
            Way::Dates => options.child(
                kit::dialog_text(rust_i18n::t!("batch_dates_note").into_owned(), cx)
                    .pt(rem_px(18.0)),
            ),
        };
        let places = match way {
            Way::Add => vec!["batch_before", "batch_after"],
            Way::Number if has_numbers => vec!["batch_before", "batch_in_place"],
            _ => Vec::new(),
        };
        let view = cx.entity();
        let segments = |keys: Vec<&str>| {
            keys.into_iter()
                .map(|key| kit::Segment {
                    icon: None,
                    label: rust_i18n::t!(key).into_owned().into(),
                })
                .collect::<Vec<_>>()
        };
        let options = options.when(!places.is_empty(), |options| {
            let view = view.clone();
            options.child(
                v_flex()
                    .flex_none()
                    .gap(rem_px(6.0))
                    .child(kit::field_label(
                        rust_i18n::t!("batch_place").into_owned(),
                        cx,
                    ))
                    .child(kit::segmented(
                        "batch-place",
                        usize::from(second),
                        segments(places),
                        kit::SegmentLabels::Always,
                        instant,
                        Rc::new(move |place, window, cx| {
                            view.update(cx, |this, cx| {
                                this.change_batch_form(window, cx, |form| form.second = place == 1);
                            });
                        }),
                        window,
                        cx,
                    )),
            )
        });
        let way_labels = segments(ways.iter().map(|(_, key)| *key).collect());
        let selected = ways.iter().position(|(w, _)| *w == way).unwrap_or(0);
        let ways = {
            let view = view.clone();
            kit::segmented(
                "batch-way",
                selected,
                way_labels,
                kit::SegmentLabels::Always,
                instant,
                Rc::new(move |index, window, cx| {
                    let Some((way, _)) = ways.get(index).copied() else {
                        return;
                    };
                    view.update(cx, |this, cx| this.set_batch_way(way, window, cx));
                }),
                window,
                cx,
            )
        };

        let names = div()
            .relative()
            .h(rem_px(ROW * (count as f32).min(ROWS_SHOWN) + 8.0))
            .min_h(rem_px(ROW * 2.0 + 8.0))
            .rounded(rem_px(10.0))
            .rounded_smoothing_ios()
            .bg(ink.fill)
            .child(
                uniform_list(
                    "batch-names",
                    count,
                    cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                        range
                            .filter_map(|index| this.render_batch_row(index, cx))
                            .collect::<Vec<_>>()
                    }),
                )
                .size_full()
                .py(rem_px(4.0))
                .track_scroll(&scroll),
            )
            .vertical_scrollbar(&scroll);

        let panel = kit::dialog("batch-rename", 560.0, instant, window, cx)
            .track_focus(&focus)
            .capture_key_down(cx.listener(Self::handle_batch_rename_key))
            // With two fields at most, the next one is also the previous one.
            .capture_action(cx.listener(|this, _: &IndentInline, window, cx| {
                this.focus_next_batch_field(window, cx);
            }))
            .capture_action(cx.listener(|this, _: &OutdentInline, window, cx| {
                this.focus_next_batch_field(window, cx);
            }))
            .child(kit::dialog_title(rename_label(count)))
            .child(
                v_flex()
                    .flex_none()
                    .gap(rem_px(14.0))
                    .child(ways)
                    // Every way takes the same room, so the names below stay put.
                    .child(options.h(rem_px(54.0))),
            )
            .child(names)
            .child(
                kit::dialog_buttons()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .truncate()
                            .text_size(rem_px(12.0))
                            .text_color(danger)
                            .children(conflict.map(|text| text.into_owned())),
                    )
                    .child(
                        Button::new("batch-apply")
                            .primary()
                            .disabled(!ready)
                            .label(if changes == 0 {
                                rust_i18n::t!("batch_rename").into_owned()
                            } else {
                                rename_label(changes)
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.commit_batch_rename(cx))),
                    )
                    .child(
                        Button::new("batch-cancel")
                            .label(rust_i18n::t!("batch_cancel").into_owned())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.close_batch_rename();
                                cx.notify();
                            })),
                    ),
            );
        self.overlay_scrim_custom(
            "scrim-batch-rename",
            view,
            Self::close_batch_rename,
            focus,
            panel.into_any_element(),
            cx,
        )
    }

    /// Old name, new name with what changed in it, and why it cannot be used.
    fn render_batch_row(&self, row: usize, cx: &gpui::App) -> Option<AnyElement> {
        let batch = self.state.batch_rename.as_ref()?;
        let index = *batch.order.get(row)?;
        let (path, kind) = batch.files.get(index)?;
        let name = batch.names.get(index)?;
        let issue = batch.issues.get(index).copied().flatten();
        let old = batch.old_name(index);
        let ink = kit::ink(cx);
        let danger = cx.theme().danger;
        let renamed = name.text != old;
        let emphasis = HighlightStyle {
            color: Some(if issue.is_some() { danger } else { ink.accent }),
            font_weight: Some(FontWeight::MEDIUM),
            ..Default::default()
        };
        let extension = path.extension().and_then(|extension| extension.to_str());
        let text = || {
            div()
                .min_w(px(0.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis_middle()
        };
        let old = text().flex_1().text_color(ink.muted).child(old);
        let new = h_flex()
            .flex_1()
            .min_w(px(0.0))
            .gap(rem_px(8.0))
            .child(
                text().child(
                    StyledText::new(SharedString::from(name.text.clone()))
                        .with_highlights(name.changed.iter().map(|part| (part.clone(), emphasis))),
                ),
            )
            .children(issue.map(|issue| {
                div()
                    .flex_none()
                    .text_size(rem_px(12.0))
                    .text_color(danger)
                    .child(
                        match issue {
                            RenameIssue::Taken => rust_i18n::t!("batch_taken"),
                            RenameIssue::Invalid => rust_i18n::t!("batch_invalid"),
                        }
                        .into_owned(),
                    )
            }));
        Some(
            h_flex()
                .w_full()
                .h(rem_px(ROW))
                .px(rem_px(12.0))
                .gap(rem_px(8.0))
                .child(file_type_icon(kind, extension, 16.0))
                .child(old)
                // A name that stays as it is takes the whole line.
                .when(renamed, |row| {
                    row.child(icon(AtlasIcon::ArrowRight, 12.0, ink.muted.opacity(0.8)))
                        .child(new)
                })
                .into_any_element(),
        )
    }

    fn set_batch_way(&mut self, way: Way, window: &mut Window, cx: &mut Context<Self>) {
        // Words go after a name more often than before it, numbers the other way round.
        self.change_batch_form(window, cx, |form| {
            form.way = way;
            form.second = way == Way::Add;
        });
    }

    fn focus_next_batch_field(&self, window: &mut Window, cx: &mut Context<Self>) {
        let fields = self.batch_form.iter().flat_map(BatchForm::fields);
        let next = fields.cloned().find(|input| {
            let handle = input.read(cx).focus_handle(cx);
            !handle.is_focused(window)
        });
        if let Some(input) = next {
            input.update(cx, |input, cx| input.focus(window, cx));
        }
        cx.stop_propagation();
    }

    fn handle_batch_rename_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let modifiers = event.keystroke.modifiers;
        match event.keystroke.key.as_str() {
            "escape" => {
                self.close_batch_rename();
                cx.notify();
            }
            // A button reached with Tab answers to Enter by itself.
            "enter"
                if self.any_text_input_focused(window, cx)
                    || self.overlay_focus(cx).is_focused(window) =>
            {
                self.commit_batch_rename(cx);
            }
            "tab" if modifiers.control => {
                let (Some(batch), Some(form)) = (&self.state.batch_rename, &self.batch_form) else {
                    return;
                };
                let ways = ways(batch.holds().1);
                let at = ways.iter().position(|(way, _)| *way == form.way);
                let step = if modifiers.shift { ways.len() - 1 } else { 1 };
                let next = ways[(at.unwrap_or(0) + step) % ways.len()].0;
                self.set_batch_way(next, window, cx);
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn commit_batch_rename(&mut self, cx: &mut Context<Self>) {
        let Some(batch) = &self.state.batch_rename else {
            return;
        };
        let pairs = batch.pairs();
        if pairs.is_empty() || batch.issues.iter().any(Option::is_some) {
            return;
        }
        // The selection follows the files to their new names, renamed or not.
        let targets = batch.targets().collect();
        #[cfg(feature = "provider-host")]
        let remote = self.focused_remote_tab().is_some();
        #[cfg(not(feature = "provider-host"))]
        let remote = false;
        let started = if remote {
            let rename = |(from, to)| Action::Rename { from, to };
            self.process_actions(pairs.into_iter().map(rename));
            true
        } else {
            self.rename_batch(pairs)
        };
        // A name that turns out to be taken keeps the dialog, and what was typed in it.
        if started {
            self.pending_batch_select =
                Some((self.state.focused_tile, targets, std::time::Instant::now()));
            self.close_batch_rename();
        }
        cx.notify();
    }
}

fn ways(has_dates: bool) -> Vec<(Way, &'static str)> {
    let mut ways = vec![
        (Way::Replace, "batch_way_replace"),
        (Way::Add, "batch_way_add"),
        (Way::Number, "batch_way_number"),
    ];
    if has_dates {
        ways.push((Way::Dates, "batch_way_dates"));
    }
    ways
}

fn rename_label(count: usize) -> String {
    rust_i18n::t!("batch_rename_items", what = humanize::count_items(count)).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn batch(names: &[&str], others: &[&str]) -> BatchRenameState {
        let path = |name: &&str| PathBuf::from("folder").join(name);
        let kind = |name: &&str| {
            if name.contains('.') && !name.starts_with("dir") {
                FileKind::File
            } else {
                FileKind::Dir
            }
        };
        BatchRenameState::new(
            names.iter().map(|name| (path(name), kind(name))).collect(),
            names.iter().chain(others).map(path),
        )
    }

    fn renamed(names: &[&str], rule: RenameRule) -> Vec<String> {
        let mut batch = batch(names, &[]);
        batch.apply(&rule, |_| true);
        batch.names.into_iter().map(|name| name.text).collect()
    }

    #[test]
    fn rules_make_the_expected_names() {
        let replace = |find: &str, with: &str| RenameRule::Replace {
            find: find.into(),
            with: with.into(),
        };
        assert_eq!(renamed(&["a a.txt"], replace("a", "é")), ["é é.txt"]);
        assert_eq!(renamed(&["a.txt"], replace("", "x")), ["a.txt"]);
        // A folder has no extension.
        assert_eq!(
            renamed(&["a.txt", "dir v1.2"], RenameRule::Suffix("_x".into())),
            ["a_x.txt", "dir v1.2_x"]
        );
        let number = RenameRule::Number {
            separator: "_".into(),
        };
        assert_eq!(renamed(&["a.md", "b.md"], number), ["001_a.md", "002_b.md"]);
        // As wide as the longest number; a date and an extension are not numbers.
        assert_eq!(
            renamed(
                &["2026-03-05 7.mp4", "p_123.mp4", "c.mp4"],
                RenameRule::Renumber { start: 9 }
            ),
            ["2026-03-05 009.mp4", "p_010.mp4", "c.mp4"]
        );
        assert_eq!(
            renamed(
                &["05-03-2026 é.txt", "IMG_20260305_1.png"],
                RenameRule::IsoDates
            ),
            ["2026-03-05 é.txt", "IMG_2026-03-05_1.png"]
        );
    }

    #[test]
    fn only_what_changed_is_emphasised() {
        let mut batch = batch(&["vue de Lyon, vue 2.png"], &[]);
        let rule = RenameRule::Replace {
            find: "vue".into(),
            with: "Photo".into(),
        };
        batch.apply(&rule, |_| true);
        let name = &batch.names[0];
        let parts: Vec<&str> = name.changed.iter().map(|r| &name.text[r.clone()]).collect();
        assert_eq!(name.text, "Photo de Lyon, Photo 2.png");
        assert_eq!(parts, ["Photo", "Photo"]);
    }

    #[test]
    fn conflicts_name_only_the_files_that_move() {
        let mut batch = batch(&["1.txt", "2.txt"], &["4.txt"]);
        let taken = Some(RenameIssue::Taken);
        // The name that another file leaves behind is free.
        batch.apply(&RenameRule::Renumber { start: 2 }, |_| true);
        assert_eq!(batch.issues, [None, None]);
        assert_eq!(batch.pairs().len(), 2);
        batch.apply(&RenameRule::Renumber { start: 3 }, |_| true);
        assert_eq!(batch.issues, [None, taken]);
        assert_eq!(batch.order, [1, 0]);
        let replace = |with: &str| RenameRule::Replace {
            find: "1".into(),
            with: with.into(),
        };
        batch.apply(&replace("2"), |_| true);
        assert_eq!(batch.issues, [taken, None]);
        assert_eq!(batch.order, [0, 1]);
        batch.apply(&replace("?"), |name| !name.contains('?'));
        assert_eq!(batch.issues, [Some(RenameIssue::Invalid), None]);
    }
}
