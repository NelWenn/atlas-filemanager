//! What an extension asks for before one of its commands runs.

use crate::app::ext::ExtAction;
use crate::app::App;
use crate::ui::icons::AtlasIcon;
use crate::ui::{kit, rem_px};
use gpui::prelude::*;
use gpui::{div, px, AnyElement, Context, Window};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::v_flex;

impl App {
    pub(crate) fn ensure_ext_prompt_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pending) = self.state.ext.pending.as_ref() else {
            self.ext_prompt_inputs.clear();
            return;
        };
        if self.ext_prompt_inputs.len() == pending.answers.len() {
            return;
        }
        self.ext_prompt_inputs = pending
            .answers
            .iter()
            .map(|(_, _, value)| crate::ui::text_input::single_line(window, cx, "", value.clone()))
            .collect();
    }

    fn submit_ext_prompt(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(pending) = self.state.ext.pending.as_mut() {
            let inputs = self.ext_prompt_inputs.iter();
            for ((_, _, answer), input) in pending.answers.iter_mut().zip(inputs) {
                *answer = input.read(cx).value().to_string();
            }
        }
        self.handle_ext_action(ExtAction::ConfirmPending);
    }

    fn cancel_ext_prompt(&mut self) {
        self.handle_ext_action(ExtAction::CancelPending);
    }

    pub(crate) fn render_ext_prompt(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.ensure_ext_prompt_inputs(window, cx);
        let Some(pending) = self.state.ext.pending.as_ref() else {
            return div().into_any_element();
        };
        let command = &pending.cmd.command;
        let asker = match self.ext_registry.get(&pending.cmd.ext_id) {
            Some(extension) => {
                rust_i18n::t!("ext_prompt_asker", name = extension.manifest.name).to_string()
            }
            None => rust_i18n::t!("ext_prompt_asker_unknown").to_string(),
        };
        let header = kit::dialog_header(
            kit::glyph_tile(AtlasIcon::PuzzlePiece, kit::hue::GRAY, 40.0),
            // A menu entry says "…" when a dialog follows: here it is.
            command.title.trim_end_matches('…').to_string(),
            asker,
            cx,
        );

        let files = match pending.paths.as_slice() {
            [] => None,
            [path] => path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned()),
            paths => Some(crate::ui::humanize::count_items(paths.len())),
        };
        let programs = (!command.requires.is_empty()).then(|| command.requires.join(", "));
        let ink = kit::ink(cx);
        let facts: Vec<_> = [
            ("ext_prompt_files", files),
            ("ext_prompt_programs", programs),
        ]
        .into_iter()
        .filter_map(|(label, value)| {
            let value = div()
                .min_w(px(0.0))
                .max_w(rem_px(220.0))
                .truncate()
                .text_color(ink.muted)
                .child(value?);
            Some(kit::group_row(rust_i18n::t!(label).to_string(), value).into_any_element())
        })
        .collect();

        let fields = pending
            .answers
            .iter()
            .zip(&self.ext_prompt_inputs)
            .map(|((_, label, _), input)| {
                let input = crate::ui::text_input::bordered(input);
                kit::field(label.clone(), input, cx)
            })
            .collect::<Vec<_>>();
        let body = v_flex()
            .gap(rem_px(14.0))
            .when(!facts.is_empty(), |body| body.child(kit::group(facts, cx)))
            .children(fields);
        let panel = kit::dialog("ext-prompt", 380.0, cx.reduce_motion(), window, cx)
            .child(header)
            .child(kit::dialog_body("ext-prompt-body", body))
            .child(
                kit::dialog_buttons()
                    .child(
                        Button::new("ext-prompt-run")
                            .primary()
                            .label(rust_i18n::t!("ext_prompt_run").to_string())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.submit_ext_prompt(window, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("ext-prompt-cancel")
                            .label(rust_i18n::t!("overlay_cancel").to_string())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.cancel_ext_prompt();
                                cx.notify();
                            })),
                    ),
            );
        self.modal(
            "scrim-ext-prompt",
            panel,
            Self::cancel_ext_prompt,
            Self::submit_ext_prompt,
            cx,
        )
    }
}
