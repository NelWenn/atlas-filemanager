//! Create-tag modal (name + colour) for the active profile or global.
#![allow(clippy::too_many_lines)] // reason: cohesive overlay kept whole

use crate::app::App;
use crate::input::action::Action;
use crate::ui::{kit, rem_px};
use gpui::prelude::*;
use gpui::{div, AnyElement, Context, Entity, FocusHandle, Focusable, SharedString, Window};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::InputState;
use gpui_component::{h_flex, v_flex, Disableable as _};

impl App {
    pub(crate) fn create_tag_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let initial = self.state.profile_ui.new_tag_name.clone();
        self.create_tag_input
            .get_or_insert_with(|| {
                crate::ui::text_input::single_line(
                    window,
                    cx,
                    rust_i18n::t!("tag_name_placeholder").to_string(),
                    initial,
                )
            })
            .clone()
    }

    pub(crate) fn create_tag_focus(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> FocusHandle {
        self.create_tag_input(window, cx).read(cx).focus_handle(cx)
    }

    pub(crate) fn render_create_tag(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        let global = self.state.profile_ui.new_tag_global;
        let editing = self.state.profile_ui.editing_tag.is_some();
        let input = self.create_tag_input(window, cx);
        let name = input.read(cx).value().to_string();
        let selected_color = self.state.profile_ui.new_tag_color;
        let can_create = !name.trim().is_empty();
        let title = if global {
            rust_i18n::t!("tag_title_global").to_string()
        } else {
            rust_i18n::t!("tag_title_profile").to_string()
        };
        let title = if editing {
            rust_i18n::t!("tag_rename_title").to_string()
        } else {
            title
        };
        let scope = if editing {
            rust_i18n::t!("tag_rename_scope").to_string()
        } else if global {
            rust_i18n::t!("tag_scope_global").to_string()
        } else {
            rust_i18n::t!("tag_scope_profile").to_string()
        };

        let color_buttons = atlas_model::profiles::PRESET_COLORS
            .iter()
            .enumerate()
            .map(|(idx, color)| {
                let color_value = *color;
                let rgb = gpui::rgb(
                    (u32::from(color[0]) << 16) | (u32::from(color[1]) << 8) | u32::from(color[2]),
                );
                let selected = color_value == selected_color;
                let color_view = view.clone();
                let id = SharedString::from(format!("tag-color-{idx}"));
                kit::swatch(id, gpui::rgb_to_hsla(rgb), selected, cx)
                    .aria_label(rust_i18n::t!("tag_color").to_string())
                    .aria_position_in_set(idx + 1)
                    .on_click(move |_, _, cx| {
                        color_view.update(cx, |this, cx| {
                            this.state.profile_ui.new_tag_color = color_value;
                            cx.notify();
                        });
                    })
            })
            .collect::<Vec<_>>();

        let instant = self.still();
        let tag_id = self.state.profile_ui.editing_tag;
        let panel = kit::dialog("create-tag", 340.0, instant, window, cx)
            .child(
                v_flex()
                    .gap(rem_px(2.0))
                    .child(kit::dialog_title(title))
                    .child(kit::dialog_text(scope, cx)),
            )
            .child(kit::field(
                rust_i18n::t!("tag_name").to_string(),
                crate::ui::text_input::bordered(&input),
                cx,
            ))
            .when(!editing, |panel| {
                panel.child(kit::field(
                    rust_i18n::t!("tag_color").to_string(),
                    h_flex()
                        .ml(rem_px(-3.0))
                        .gap(rem_px(4.0))
                        .children(color_buttons),
                    cx,
                ))
            })
            .child(
                kit::dialog_buttons()
                    .when_some(tag_id, |row, tag| {
                        row.child(
                            Button::new("create-tag-delete")
                                .danger()
                                .label(rust_i18n::t!("tag_delete").to_string())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.process_actions(vec![
                                        Action::DeleteTag(tag),
                                        Action::CloseCreateTagOverlay,
                                    ]);
                                    cx.notify();
                                })),
                        )
                        .child(div().flex_1())
                    })
                    .child(
                        Button::new("create-tag-confirm")
                            .primary()
                            .disabled(!can_create)
                            .label(if editing {
                                rust_i18n::t!("tag_save").to_string()
                            } else {
                                rust_i18n::t!("tag_create").to_string()
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.submit_create_tag(cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("create-tag-cancel")
                            .label(rust_i18n::t!("tag_cancel").to_string())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.process_actions(vec![Action::CloseCreateTagOverlay]);
                                cx.notify();
                            })),
                    ),
            );

        self.modal(
            "scrim-create-tag",
            panel,
            |this| this.process_actions(vec![Action::CloseCreateTagOverlay]),
            |this, _, cx| this.submit_create_tag(cx),
            cx,
        )
    }

    fn submit_create_tag(&mut self, cx: &mut Context<Self>) {
        let name = self
            .create_tag_input
            .as_ref()
            .map(|input| input.read(cx).value().trim().to_string())
            .unwrap_or_else(|| self.state.profile_ui.new_tag_name.trim().to_string());
        if name.is_empty() {
            return;
        }
        let color = self.state.profile_ui.new_tag_color;
        if let Some(tag) = self.state.profile_ui.editing_tag {
            self.process_actions(vec![
                Action::RenameTag { tag, name },
                Action::CloseCreateTagOverlay,
            ]);
            return;
        }
        let profile = if self.state.profile_ui.new_tag_global {
            None
        } else {
            Some(self.state.profiles.active().name.clone())
        };
        self.process_actions(vec![
            Action::CreateTag {
                name,
                color,
                profile,
            },
            Action::CloseCreateTagOverlay,
        ]);
    }
}
