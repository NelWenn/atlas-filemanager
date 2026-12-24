//! Renames a connection, on the same card as a profile.

use super::rename_profile::typed_name;
use crate::app::cloud::CloudAction;
use crate::app::App;
use crate::ui::kit;
use gpui::{AnyElement, Context, Entity, FocusHandle, Focusable, Window};
use gpui_component::input::InputState;

impl App {
    fn renamed_remote(&self) -> Option<&atlas_model::cloud_model::CloudRemote> {
        let cloud = &self.state.cloud;
        cloud.remote(cloud.renaming_remote_id.as_deref()?)
    }

    /// Return (or lazily create) the rename input seeded with the remote's current name.
    fn rename_remote_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let name = self.renamed_remote().map(|remote| remote.name.clone());
        self.rename_remote_input
            .get_or_insert_with(|| {
                let name = name.unwrap_or_default();
                crate::ui::text_input::single_line_selected(window, cx, "", name)
            })
            .clone()
    }

    /// Focus handle for the overlay-focus arbiter.
    pub(crate) fn rename_remote_focus(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> FocusHandle {
        self.rename_remote_input(window, cx)
            .read(cx)
            .focus_handle(cx)
    }

    pub(crate) fn render_rename_remote(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let input = self.rename_remote_input(window, cx);
        let service = self
            .renamed_remote()
            .map_or("", |remote| remote.kind.label());
        let header = kit::dialog_header(
            super::add_cloud::service_face(service, 40.0),
            rust_i18n::t!("cloud_rename_title").to_string(),
            service,
            cx,
        );
        self.rename_dialog(
            header,
            &input,
            |this| this.handle_cloud_action(CloudAction::CancelRenameRemote),
            |this, _, cx| {
                if let Some(name) = typed_name(this.rename_remote_input.as_ref(), cx) {
                    this.handle_cloud_action(CloudAction::SubmitRenameRemote(name));
                }
            },
            window,
            cx,
        )
    }
}
