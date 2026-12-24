//! Asks before something is gone for good.

use crate::app::App;
use crate::ui::icons::AtlasIcon;
use crate::ui::{humanize, kit};
use gpui::prelude::*;
use gpui::{AnyElement, Context, Window};
use gpui_component::button::{Button, ButtonVariants as _};
use std::borrow::Cow;
use std::path::PathBuf;

/// What was asked, held until the user answers.
pub(crate) struct Question {
    title: String,
    text: String,
    label: String,
    then: Box<dyn FnOnce(&mut App)>,
}

impl App {
    /// Nothing brings back what `then` removes: it runs once the user has said yes.
    pub(crate) fn confirm(
        &mut self,
        title: Cow<'_, str>,
        text: Cow<'_, str>,
        label: Cow<'_, str>,
        then: impl FnOnce(&mut Self) + 'static,
    ) {
        self.question = Some(Question {
            title: title.into_owned(),
            text: text.into_owned(),
            label: label.into_owned(),
            then: Box::new(then),
        });
    }

    /// The same for files and folders, which the title names or counts.
    pub(crate) fn confirm_deletion(
        &mut self,
        paths: &[PathBuf],
        then: impl FnOnce(&mut Self) + 'static,
    ) {
        let title = match paths {
            [] => return,
            [path] => rust_i18n::t!("confirm_delete_one", name = humanize::folder_name(path)),
            _ => rust_i18n::t!(
                "confirm_delete_many",
                what = humanize::count_items(paths.len())
            ),
        };
        let text = rust_i18n::t!("confirm_no_undo");
        self.confirm(title, text, rust_i18n::t!("cleanup_delete"), then);
    }

    fn answer_yes(&mut self) {
        if let Some(question) = self.question.take() {
            (question.then)(self);
        }
    }

    pub(super) fn render_question(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let question = self.question.as_ref()?;
        let panel = kit::dialog("confirm", 380.0, cx.reduce_motion(), window, cx)
            .role(gpui::Role::AlertDialog)
            .aria_label(question.title.clone())
            .child(kit::dialog_header(
                kit::glyph_tile(AtlasIcon::Trash, kit::hue::RED, 40.0),
                question.title.clone(),
                question.text.clone(),
                cx,
            ))
            .child(
                kit::dialog_buttons()
                    .child(
                        Button::new("confirm-yes")
                            .danger()
                            .label(question.label.clone())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.answer_yes();
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("confirm-no")
                            .label(rust_i18n::t!("overlay_cancel").to_string())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.question = None;
                                cx.notify();
                            })),
                    ),
            );
        Some(self.modal(
            "scrim-confirm",
            panel,
            |this| this.question = None,
            |this, _, _| this.answer_yes(),
            cx,
        ))
    }
}
