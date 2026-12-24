//! Renames a profile. Its card also serves the connections, see `rename_remote`.

use crate::app::App;
use crate::input::action::Action;
use crate::ui::{kit, rem_px};
use gpui::prelude::*;
use gpui::{div, AnyElement, Context, Div, Entity, FocusHandle, Focusable, Window};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::InputState;
use gpui_component::{ActiveTheme as _, Disableable as _};

impl App {
    /// Ensure the rename input exists (seeded with the active profile name) and
    /// return it. Created here so the focus arbiter can claim it the same frame.
    fn rename_profile_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let profiles = &self.state.profiles;
        let index = self.renaming_profile_idx.unwrap_or(profiles.active_idx);
        let profile = profiles.profiles.get(index);
        let name = &profile.unwrap_or_else(|| profiles.active()).name;
        self.rename_profile_input
            .get_or_insert_with(|| {
                crate::ui::text_input::single_line_selected(window, cx, "", name.clone())
            })
            .clone()
    }

    /// Focus handle for the arbiter's claim (creates the input if needed).
    pub(crate) fn rename_profile_focus(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> FocusHandle {
        self.rename_profile_input(window, cx)
            .read(cx)
            .focus_handle(cx)
    }

    fn close_rename_profile(&mut self) {
        self.state.overlay.renaming_profile = false;
        self.rename_profile_input = None;
        self.renaming_profile_idx = None;
    }

    fn submit_rename_profile(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = typed_name(self.rename_profile_input.as_ref(), cx) else {
            return;
        };
        self.process_actions(vec![match self.renaming_profile_idx {
            Some(index) => Action::RenameProfile { index, name },
            None => Action::RenameActiveProfile(name),
        }]);
        self.close_rename_profile();
    }

    pub(crate) fn render_rename_profile(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let input = self.rename_profile_input(window, cx);
        // The round face the sidebar gives to a profile, following what is typed.
        let initial = input.read(cx).value().chars().find(|c| c.is_alphanumeric());
        let theme = cx.theme();
        let color = self.profile_color();
        let face = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(rem_px(40.0))
            .rounded_full()
            .bg(color.unwrap_or(theme.accent))
            .text_color(color.map_or(theme.accent_foreground, |_| gpui::white()))
            .text_size(rem_px(18.0))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .children(initial.map(|initial| initial.to_uppercase().to_string()));
        let title = rust_i18n::t!("profile_rename_title").to_string();
        self.rename_dialog(
            kit::dialog_header(face, title, "", cx),
            &input,
            Self::close_rename_profile,
            Self::submit_rename_profile,
            window,
            cx,
        )
    }

    /// A name and nothing else to fill in.
    pub(super) fn rename_dialog(
        &mut self,
        header: Div,
        input: &Entity<InputState>,
        close: fn(&mut Self),
        submit: fn(&mut Self, &mut Window, &mut Context<Self>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let empty = typed_name(Some(input), cx).is_none();
        let panel = kit::dialog("rename", 340.0, cx.reduce_motion(), window, cx)
            .child(header)
            .child(crate::ui::text_input::bordered(input))
            .child(
                kit::dialog_buttons()
                    .child(
                        Button::new("rename-confirm")
                            .primary()
                            .disabled(empty)
                            .label(rust_i18n::t!("overlay_rename_action").to_string())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                submit(this, window, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("rename-cancel")
                            .label(rust_i18n::t!("overlay_cancel").to_string())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                close(this);
                                cx.notify();
                            })),
                    ),
            );
        self.modal("scrim-rename", panel, close, submit, cx)
    }
}

/// What the field holds, unless it is blank.
pub(super) fn typed_name(input: Option<&Entity<InputState>>, cx: &gpui::App) -> Option<String> {
    let name = input?.read(cx).value().trim().to_string();
    (!name.is_empty()).then_some(name)
}
