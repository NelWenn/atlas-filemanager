//! The question a copy or a move asks when the destination already has an item of that name,
//! one item at a time.

use crate::app::App;
use crate::ui::humanize::{format_date, format_size};
use crate::ui::{kit, rem_px};
use atlas_model::file_entry::FileKind;
use atlas_model::ops::Resolution;
use gpui::prelude::*;
use gpui::{div, px, AnyElement, Context, Div, KeyDownEvent, Window};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::checkbox::Checkbox;
use gpui_component::{h_flex, v_flex};
use std::time::{Duration, SystemTime};

impl App {
    pub(crate) fn render_transfer_conflict(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let state = self.state.overlay.transfer_conflict.as_ref();
        let Some((state, item)) = state.and_then(|state| Some((state, state.current()?.clone())))
        else {
            return div().into_any_element();
        };
        let (asked, conflicts) = (state.answers.len() + 1, state.conflicts.len());
        let several = state.request.sources.len() > 1;
        let apply_to_all = state.apply_to_all;
        let kept = rust_i18n::t!("overlay_keep_both_preview", name = state.kept_name).to_string();
        let dest = &state.request.dest;
        let folder = dest.file_name().unwrap_or(dest.as_os_str());
        let folder = folder.to_string_lossy().into_owned();

        // Only files have a size here: a folder over a folder is merged, not replaced.
        let merge = item.is_dir && item.src_size.is_none();
        let newer = [
            is_newer(item.dst_modified, item.src_modified),
            is_newer(item.src_modified, item.dst_modified),
        ];
        let twins = item.src_size.is_some()
            && item.src_size == item.dst_size
            && newer == [false, false]
            && item.src_modified.is_some();
        let title = rust_i18n::t!(
            "overlay_name_taken",
            name = item.target_name.to_string_lossy()
        );
        let text = if merge {
            rust_i18n::t!("overlay_conflict_merge", folder = folder)
        } else if twins {
            rust_i18n::t!("overlay_conflict_same", folder = folder)
        } else {
            rust_i18n::t!("overlay_conflict_replace", folder = folder)
        };

        let kind = |folder: bool| {
            if folder {
                FileKind::Dir
            } else {
                FileKind::File
            }
        };
        let art = [
            self.file_face(&item.existing, &kind(item.is_dir), 56.0),
            self.file_face(&item.source, &kind(item.src_size.is_none()), 56.0),
        ];
        let versions = [
            ("overlay_existing_label", item.dst_size, item.dst_modified),
            ("overlay_incoming_label", item.src_size, item.src_modified),
        ]
        .map(|(label, size, date)| (label, size.map(format_size), date.map(format_date)));
        // Marking one of two versions that read the same would only puzzle.
        let sizes =
            item.src_size.is_some() && item.dst_size.is_some() && versions[0].1 != versions[1].1;
        let dates = versions[0].2 != versions[1].2;
        let larger = [item.dst_size > item.src_size, item.src_size > item.dst_size];
        let ink = kit::ink(cx);
        let tiles = art.into_iter().zip(versions).enumerate().map(
            |(side, (art, (label, size, modified)))| {
                let marks = [
                    (dates && newer[side], "overlay_newer"),
                    (sizes && larger[side], "overlay_larger"),
                ];
                let marks: Vec<_> = marks
                    .into_iter()
                    .filter_map(|(on, key)| on.then(|| rust_i18n::t!(key)))
                    .collect();
                let label = kit::section_title(rust_i18n::t!(label).to_string());
                version_tile(ink)
                    .child(art)
                    .child(label.mt(rem_px(6.0)).text_color(ink.fg))
                    .children(size)
                    .children(modified)
                    .when(!marks.is_empty(), |tile| {
                        tile.child(div().text_color(ink.fg).child(marks.join(" · ")))
                    })
            },
        );

        let answer = |id: &'static str, label: &str, choice: Resolution| {
            Button::new(id)
                .label(rust_i18n::t!(label).to_string())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.answer_transfer_conflict(choice);
                    cx.notify();
                }))
        };
        let replace = if merge {
            "overlay_merge"
        } else {
            "overlay_overwrite"
        };
        let buttons = kit::dialog_buttons()
            .when(several, |row| {
                row.child(
                    Button::new("conflict-cancel")
                        .label(rust_i18n::t!("overlay_cancel").to_string())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.apply_transfer_resolution(None);
                            cx.notify();
                        })),
                )
                .child(div().flex_1())
            })
            // Nothing is lost: the one that Enter chooses.
            .child(answer("conflict-keep", "overlay_rename", Resolution::Rename).primary())
            .child(answer("conflict-replace", replace, Resolution::Overwrite))
            .child(answer("conflict-skip", "overlay_skip", Resolution::Skip));

        let panel = kit::dialog("conflict", 460.0, cx.reduce_motion(), window, cx)
            .child(
                v_flex()
                    .gap(rem_px(2.0))
                    .child(kit::dialog_title(title.to_string()))
                    .child(kit::dialog_text(text.to_string(), cx)),
            )
            .child(kit::dialog_body(
                "conflict-body",
                v_flex()
                    .gap(rem_px(8.0))
                    .child(h_flex().items_stretch().gap(rem_px(8.0)).children(tiles))
                    .child(kit::field_note(kept, cx)),
            ))
            .when(asked < conflicts, |panel| {
                panel.child(
                    h_flex()
                        .flex_none()
                        .justify_between()
                        .child(
                            Checkbox::new("conflict-all")
                                .label(rust_i18n::t!("overlay_apply_to_all").to_string())
                                .checked(apply_to_all)
                                .on_click(cx.listener(|this, on: &bool, _, cx| {
                                    let state = &mut this.state.overlay.transfer_conflict;
                                    if let Some(state) = state {
                                        state.apply_to_all = *on;
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(kit::dialog_text(
                            rust_i18n::t!("overlay_conflict_rank", rank = asked, count = conflicts)
                                .to_string(),
                            cx,
                        )),
                )
            })
            .child(buttons)
            .on_key_down(cx.listener(|_, ev: &KeyDownEvent, window, cx| {
                match ev.keystroke.key.as_str() {
                    "left" => window.focus_prev(cx),
                    "right" => window.focus_next(cx),
                    _ => return,
                }
                cx.stop_propagation();
            }));
        self.modal(
            "scrim-conflict",
            panel,
            |this| this.apply_transfer_resolution(None),
            |this, _, _| this.answer_transfer_conflict(Resolution::Rename),
            cx,
        )
    }
}

fn version_tile(ink: kit::Ink) -> Div {
    v_flex()
        .flex_1()
        .min_w(px(0.0))
        .items_center()
        .p(rem_px(12.0))
        .rounded(rem_px(10.0))
        .rounded_smoothing_ios()
        .bg(ink.fill)
        .text_size(rem_px(12.0))
        .line_height(rem_px(17.0))
        .text_color(ink.muted)
}

/// Some disks keep time to the nearest two seconds: closer than that is the same date.
fn is_newer(date: Option<SystemTime>, than: Option<SystemTime>) -> bool {
    date.zip(than)
        .and_then(|(date, than)| date.duration_since(than).ok())
        .is_some_and(|ahead| ahead > Duration::from_secs(2))
}

#[cfg(test)]
mod tests {
    use atlas_model::ops::{
        ConflictItem, ConflictPolicy, Resolution, TransferConflictState, TransferKind,
        TransferOrigin, TransferRequest,
    };

    fn question(conflicts: usize) -> TransferConflictState {
        let item = ConflictItem {
            source: "a/x".into(),
            target_name: "x".into(),
            existing: "b/x".into(),
            is_dir: false,
            src_size: None,
            src_modified: None,
            dst_size: None,
            dst_modified: None,
        };
        TransferConflictState {
            request: TransferRequest {
                sources: Vec::new(),
                target_names: None,
                dest: "b".into(),
                kind: TransferKind::Copy,
                policy: ConflictPolicy::Ask,
                origin: TransferOrigin::Paste,
            },
            conflicts: vec![item; conflicts],
            clean: Vec::new(),
            answers: Vec::new(),
            apply_to_all: false,
            kept_name: String::new(),
        }
    }

    #[test]
    fn answers_go_one_by_one_until_applied_to_all() {
        let mut state = question(4);
        assert!(!state.answer(Resolution::Skip));
        assert!(!state.answer(Resolution::Overwrite));
        assert!(state.current().is_some());
        state.apply_to_all = true;
        assert!(state.answer(Resolution::Rename));
        assert!(state.current().is_none());
        let kept = Resolution::Rename;
        assert_eq!(
            state.answers,
            [Resolution::Skip, Resolution::Overwrite, kept, kept]
        );
        assert!(question(1).answer(kept));
    }
}
