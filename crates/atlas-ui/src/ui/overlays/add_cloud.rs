//! Adds a connection: first the service, then what it takes to sign in, on the same card.
//!
//! On submit the fields go to `AddRemoteForm`, then to the cloud worker through
//! `CloudAction::SubmitAddRemote`. On Windows, SMB skips the worker and connects through the
//! OS (`App::connect_network_share`).

use crate::app::cloud::CloudAction;
use crate::app::App;
use crate::ui::icons::{icon, AtlasIcon};
use crate::ui::text_input::{bordered, single_line};
use crate::ui::{kit, rem_px, reveal};
use atlas_core::cloud::AccessKind;
use atlas_model::cloud_state::{AddRemoteField, AddRemoteForm, AddRemoteKind};
use atlas_model::network_share::{default_share_name, server_of};
use gpui::prelude::*;
use gpui::{div, px, AnyElement, Context, Entity, FocusHandle, Focusable, SharedString, Window};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::InputState;
use gpui_component::{h_flex, v_flex, Disableable as _, Sizable as _};

const CLOUDS: [(&str, AddRemoteKind); 3] = [
    ("Google Drive", AddRemoteKind::GoogleDrive),
    ("OneDrive", AddRemoteKind::OneDrive),
    ("Dropbox", AddRemoteKind::Dropbox),
];
/// With the words that say what each of them is.
const SERVERS: [(&str, AddRemoteKind, &str); 4] = [
    ("SMB", AddRemoteKind::Smb, "cloud_service_smb"),
    ("SFTP", AddRemoteKind::Sftp, "cloud_service_sftp"),
    ("WebDAV", AddRemoteKind::WebDav, "cloud_service_webdav"),
    ("FTP", AddRemoteKind::Ftp, "cloud_service_ftp"),
];

/// The form's inputs, for as long as one service is chosen.
#[derive(Clone)]
pub(crate) struct CloudAddInputs {
    name: Entity<InputState>,
    host: Entity<InputState>,
    port: Entity<InputState>,
    user: Entity<InputState>,
    password: Entity<InputState>,
    client_id: Entity<InputState>,
    client_secret: Entity<InputState>,
}

/// On Windows, SMB goes through the OS like File Explorer's "Map network
/// drive" instead of rclone, so it takes a share path and needs no WinFsp.
const fn native_smb(kind: AddRemoteKind) -> bool {
    cfg!(windows) && matches!(kind, AddRemoteKind::Smb)
}

/// Example host and usual port of each service. Where the address says it all, no port.
const fn examples(kind: AddRemoteKind) -> (&'static str, &'static str) {
    match kind {
        AddRemoteKind::Smb if native_smb(kind) => (r"\\nas\media", ""),
        AddRemoteKind::Smb => ("nas.local", "445"),
        AddRemoteKind::Ftp => ("ftp.example.com", "21"),
        AddRemoteKind::WebDav => ("https://example.com/dav", ""),
        _ => ("example.com", "22"),
    }
}

const fn server_glyph(kind: AddRemoteKind) -> AtlasIcon {
    match kind {
        AddRemoteKind::Smb => AtlasIcon::HardDrives,
        AddRemoteKind::WebDav => AtlasIcon::GlobeSimple,
        AddRemoteKind::Ftp => AtlasIcon::Folder,
        _ => AtlasIcon::TerminalWindow,
    }
}

/// Face of the service called `label`: its logo, or a tile for the plain servers.
pub(super) fn service_face(label: &str, size: f32) -> AnyElement {
    let logo = match label {
        "Google Drive" => "icons/brands/google-drive.svg",
        "OneDrive" => "icons/brands/onedrive.svg",
        "Dropbox" => "icons/brands/dropbox.svg",
        _ => {
            let server = SERVERS.iter().find(|(name, ..)| *name == label);
            let glyph = server.map_or(AtlasIcon::Cloud, |(_, kind, _)| server_glyph(*kind));
            return kit::glyph_tile(glyph, kit::hue::GRAY, size).into_any_element();
        }
    };
    gpui::img(logo)
        .flex_none()
        .size(rem_px(size))
        .into_any_element()
}

impl App {
    /// The fields of the chosen service, starting from what the form already knows.
    fn cloud_fields(
        &mut self,
        kind: AddRemoteKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> CloudAddInputs {
        if let Some(inputs) = &self.cloud_add_inputs {
            return inputs.clone();
        }
        let form = self.state.cloud.add_form.clone();
        let (host, port) = examples(kind);
        let optional = rust_i18n::t!("field_optional").to_string();
        let user = if native_smb(kind) { &optional } else { "" };
        let user = single_line(window, cx, user, form.user);
        let password = single_line(window, cx, "", form.password);
        let client_secret = single_line(window, cx, &optional, form.oauth_client_secret);
        for secret in [&password, &client_secret] {
            secret.update(cx, |input, cx| input.set_masked(true, window, cx));
        }
        let inputs = CloudAddInputs {
            client_id: single_line(window, cx, &optional, form.oauth_client_id),
            client_secret,
            name: single_line(window, cx, optional, form.name),
            host: single_line(window, cx, host, form.host),
            port: single_line(window, cx, port, form.port),
            user,
            password,
        };
        self.cloud_add_inputs.insert(inputs).clone()
    }

    fn read_cloud_fields(&mut self, cx: &Context<Self>) {
        if let Some(inputs) = &self.cloud_add_inputs {
            let value = |input: &Entity<InputState>| input.read(cx).value().to_string();
            let form = &mut self.state.cloud.add_form;
            form.name = value(&inputs.name);
            form.host = value(&inputs.host);
            form.port = value(&inputs.port);
            form.user = value(&inputs.user);
            form.password = value(&inputs.password);
            form.oauth_client_id = value(&inputs.client_id);
            form.oauth_client_secret = value(&inputs.client_secret);
        }
    }

    pub(crate) fn cloud_add_focus(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> FocusHandle {
        let Some(kind) = self.state.cloud.add_form.kind else {
            return self.overlay_focus(cx);
        };
        let inputs = self.cloud_fields(kind, window, cx);
        let first = if kind.is_oauth() {
            inputs.name
        } else {
            inputs.host
        };
        first.read(cx).focus_handle(cx)
    }

    /// Also forgets what was typed, the password first of all.
    pub(crate) fn close_add_cloud(&mut self) {
        let cloud = &mut self.state.cloud;
        cloud.show_add_dialog = false;
        // A share connection still in flight is dropped when it answers.
        cloud.share_connecting = false;
        cloud.add_form = AddRemoteForm::default();
        cloud.add_error = None;
        cloud.last_error = None;
        self.cloud_add_inputs = None;
    }

    /// Goes to the form of a service, or back to the list of them with `None`.
    pub(crate) fn choose_cloud_service(
        &mut self,
        kind: Option<AddRemoteKind>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.read_cloud_fields(cx);
        self.cloud_add_inputs = None;
        let form = &mut self.state.cloud.add_form;
        form.kind = kind;
        // It belongs to the service it was typed for.
        form.port.clear();
        self.state.cloud.add_error = None;
        self.state.cloud.last_error = None;
        let panel = self.overlay_focus(cx);
        window.focus(&panel, cx);
        cx.notify();
    }

    fn submit_add_cloud(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let kind = self.state.cloud.add_form.kind;
        if kind.is_none() || self.cloud_busy() {
            return;
        }
        self.read_cloud_fields(cx);
        #[cfg(windows)]
        if kind.is_some_and(native_smb) {
            self.connect_network_share(cx);
            return;
        }
        self.state.cloud.add_error = None;
        self.handle_cloud_action(CloudAction::SubmitAddRemote);
        // What was typed stays while a refusal is shown.
        if !self.state.cloud.show_add_dialog {
            self.close_add_cloud();
        }
    }

    fn cloud_busy(&self) -> bool {
        self.state.cloud.share_connecting || self.cloud_download().is_some()
    }

    /// The connection program on its way. Shares opened through Windows never wait for it.
    fn cloud_download(&self) -> Option<(u64, u64)> {
        let cloud = &self.state.cloud;
        let needed = cloud.add_form.kind.is_some_and(|kind| !native_smb(kind));
        cloud.rclone_progress.filter(|_| needed)
    }

    pub(crate) fn render_add_cloud(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let instant = cx.reduce_motion();
        let kind = self.state.cloud.add_form.kind;
        let (step, content) = match kind {
            None => ("add-cloud-services", self.cloud_services(cx)),
            Some(kind) => ("add-cloud-form", self.cloud_form(kind, window, cx)),
        };
        let shown = kit::appear(step, kit::GLIDE, instant, window, cx);
        let connecting = self.state.cloud.share_connecting;
        let buttons = kit::dialog_buttons()
            .when(kind.is_some(), |row| {
                row.child(
                    Button::new("add-cloud-back")
                        .disabled(connecting)
                        .label(rust_i18n::t!("overlay_back").to_string())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.choose_cloud_service(None, window, cx);
                        })),
                )
                .child(div().flex_1())
            })
            .when(kind.is_some(), |row| {
                let connect = if connecting {
                    "cloud_connecting"
                } else {
                    "cloud_connect"
                };
                row.child(
                    Button::new("add-cloud-connect")
                        .primary()
                        .when(connecting, |button| {
                            button
                                .icon(gpui_component::IconName::LoaderCircle)
                                .loading(true)
                        })
                        .disabled(!connecting && self.cloud_busy())
                        .label(rust_i18n::t!(connect).to_string())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.submit_add_cloud(window, cx);
                            cx.notify();
                        })),
                )
            })
            .child(
                Button::new("add-cloud-cancel")
                    .label(rust_i18n::t!("overlay_cancel").to_string())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.close_add_cloud();
                        cx.notify();
                    })),
            );
        let panel = kit::dialog("add-cloud", 400.0, instant, window, cx)
            .child(kit::dialog_body(
                "add-cloud-body",
                // From half: the card is never empty while its height changes.
                content.opacity((0.5 + 0.5 * shown).min(1.0)),
            ))
            .child(buttons);
        self.modal(
            "scrim-add-cloud",
            panel,
            Self::close_add_cloud,
            Self::submit_add_cloud,
            cx,
        )
    }

    fn cloud_services(&self, cx: &mut Context<Self>) -> gpui::Div {
        let ink = kit::ink(cx);
        let tile = |label: &'static str, kind: AddRemoteKind, content: gpui::Div| {
            Button::new(label)
                .flex_1()
                .min_w(px(0.0))
                .p(rem_px(12.0))
                .rounded(px(10.0))
                .child(content.w_full())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.choose_cloud_service(Some(kind), window, cx);
                }))
        };
        let clouds = CLOUDS.map(|(label, kind)| {
            let content = v_flex()
                .items_center()
                .gap(rem_px(8.0))
                .child(service_face(label, 32.0))
                .child(label);
            tile(label, kind, content).h(rem_px(88.0))
        });
        let servers = SERVERS.map(|(label, kind, hint)| {
            let words = v_flex()
                .min_w(px(0.0))
                .line_height(rem_px(16.0))
                .child(label)
                .child(
                    div()
                        .truncate()
                        .text_size(rem_px(11.0))
                        .text_color(ink.muted)
                        .child(rust_i18n::t!(hint).to_string()),
                );
            let content = h_flex()
                .gap(rem_px(10.0))
                .child(icon(server_glyph(kind), 18.0, ink.fg))
                .child(words);
            tile(label, kind, content).h(rem_px(52.0))
        });
        let [smb, sftp, webdav, ftp] = servers;
        let row = || h_flex().gap(rem_px(8.0));
        v_flex()
            .gap(rem_px(14.0))
            .child(
                v_flex()
                    .gap(rem_px(2.0))
                    .child(kit::dialog_title(
                        rust_i18n::t!("cloud_add_title").to_string(),
                    ))
                    .child(kit::dialog_text(
                        rust_i18n::t!("cloud_add_text").to_string(),
                        cx,
                    )),
            )
            .child(row().children(clouds))
            .child(kit::field(
                rust_i18n::t!("cloud_servers").to_string(),
                v_flex()
                    .gap(rem_px(8.0))
                    .child(row().child(smb).child(sftp))
                    .child(row().child(webdav).child(ftp)),
                cx,
            ))
    }

    fn cloud_form(
        &mut self,
        kind: AddRemoteKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let inputs = self.cloud_fields(kind, window, cx);
        let cloud = &self.state.cloud;
        let waiting = cloud.share_connecting;
        let error = |about: AddRemoteField| {
            let error = cloud
                .add_error
                .as_ref()
                .filter(|(field, _)| *field == about);
            error.map(|(_, text)| kit::field_error(text.clone(), cx))
        };
        let field = |label: &str, input: &Entity<InputState>| {
            let label = rust_i18n::t!(label).to_string();
            kit::field(label, bordered(input).disabled(waiting), cx)
        };
        let label =
            |&(label, service): &(&'static str, AddRemoteKind)| (service == kind).then_some(label);
        let servers = SERVERS.map(|(label, kind, _)| (label, kind));
        let service = CLOUDS.iter().chain(&servers).find_map(label);
        let service = service.unwrap_or_default();
        let (title, hint) = if kind.is_oauth() {
            let hint = rust_i18n::t!("cloud_oauth_hint").to_string();
            ("cloud_sign_in_title", hint)
        } else {
            ("cloud_server_title", String::new())
        };

        let form = v_flex().gap(rem_px(14.0)).child(kit::dialog_header(
            service_face(service, 40.0),
            rust_i18n::t!(title, service = service).to_string(),
            hint,
            cx,
        ));
        let form = if kind.is_oauth() {
            let form = form.child(field("cloud_field_name", &inputs.name));
            if kind == AddRemoteKind::GoogleDrive {
                let own = v_flex()
                    .pt(rem_px(10.0))
                    .gap(rem_px(14.0))
                    .child(field("cloud_field_client_id", &inputs.client_id))
                    .child(field("cloud_field_client_secret", &inputs.client_secret))
                    .child(kit::field_note(
                        rust_i18n::t!("cloud_oauth_custom_hint").to_string(),
                        cx,
                    ));
                form.child(self.cloud_advanced(own, cx))
            } else {
                form
            }
        } else {
            let host = if native_smb(kind) {
                field("cloud_field_share", &inputs.host)
                    .children(self.network_shares(&inputs, cx))
                    .child(kit::field_note(
                        rust_i18n::t!("cloud_share_hint").to_string(),
                        cx,
                    ))
            } else {
                let port = !examples(kind).1.is_empty();
                h_flex()
                    .gap(rem_px(8.0))
                    .child(field("cloud_field_host", &inputs.host).flex_1())
                    .when(port, |row| {
                        row.child(field("cloud_field_port", &inputs.port).w(rem_px(76.0)))
                    })
            };
            let host = v_flex().gap(rem_px(6.0)).child(host);
            let sign_in = h_flex()
                .gap(rem_px(8.0))
                .child(field("cloud_field_user", &inputs.user).flex_1())
                .child(field("cloud_field_password", &inputs.password).flex_1());
            let sign_in = v_flex().gap(rem_px(6.0)).child(sign_in);
            form.child(host.children(error(AddRemoteField::Host)))
                .child(sign_in.children(error(AddRemoteField::SignIn)))
                .child(field("cloud_field_name", &inputs.name))
        };
        let download = self.cloud_download();
        let problem = cloud.last_error.clone();
        let form = if kind.is_oauth() || native_smb(kind) {
            form
        } else {
            form.child(self.cloud_access(window, cx))
        };
        form.when_some(download, |form, (done, total)| {
            let done = (total > 0).then(|| done as f32 / total as f32);
            let label = rust_i18n::t!("cloud_downloading_rclone").to_string();
            form.child(
                v_flex()
                    .gap(rem_px(6.0))
                    .child(kit::progress(
                        "cloud-download",
                        done,
                        cx.reduce_motion(),
                        window,
                        cx,
                    ))
                    .child(kit::field_note(label, cx)),
            )
        })
        .children(problem.map(|text| kit::field_error(text, cx)))
    }

    /// What only few people need, behind a row that opens it.
    fn cloud_advanced(&self, content: gpui::Div, cx: &mut Context<Self>) -> gpui::Div {
        let open = self.state.cloud.add_form.show_oauth_advanced;
        let ink = kit::ink(cx);
        let row = h_flex()
            .id("cloud-advanced")
            .gap(rem_px(4.0))
            .cursor_pointer()
            .child(reveal::chevron(
                "cloud-advanced-chevron".into(),
                open,
                ink.muted,
            ))
            .child(kit::field_label(
                rust_i18n::t!("cloud_oauth_advanced").to_string(),
                cx,
            ))
            .on_click(cx.listener(|this, _, _, cx| {
                let form = &mut this.state.cloud.add_form;
                form.show_oauth_advanced = !form.show_oauth_advanced;
                cx.notify();
            }));
        v_flex()
            .child(kit::tab_stop(row, cx))
            .child(reveal::DisclosureBody::new(
                "cloud-advanced-body",
                open,
                // Not built while closed: Tab would go through fields nobody sees.
                div().when(open, |body| body.child(content)),
            ))
    }

    /// Who will see the files: every app, or Atlas alone.
    fn cloud_access(&self, window: &mut Window, cx: &mut Context<Self>) -> gpui::Div {
        const CHOICES: [(AccessKind, &str, &str); 2] = [
            (
                AccessKind::Mount,
                "cloud_access_mount",
                "cloud_access_mount_tip",
            ),
            (
                AccessKind::Access,
                "cloud_access_browse",
                "cloud_access_browse_tip",
            ),
        ];
        let access = self.state.cloud.add_form.access;
        let selected = CHOICES.iter().position(|(kind, ..)| *kind == access);
        let selected = selected.unwrap_or_default();
        let segments = CHOICES.map(|(_, label, _)| kit::Segment {
            icon: None,
            label: SharedString::from(rust_i18n::t!(label).to_string()),
        });
        let view = cx.entity();
        let control = kit::segmented(
            "cloud-access",
            selected,
            segments.into(),
            kit::SegmentLabels::Always,
            cx.reduce_motion(),
            std::rc::Rc::new(move |choice, _, cx| {
                view.update(cx, |this, cx| {
                    this.state.cloud.add_form.access = CHOICES[choice].0;
                    cx.notify();
                });
            }),
            window,
            cx,
        );
        let label = rust_i18n::t!("cloud_access_label").to_string();
        let note = rust_i18n::t!(CHOICES[selected].2).to_string();
        kit::field(label, h_flex().child(control), cx).child(kit::field_note(note, cx))
    }

    /// Shares the typed server was seen to offer: one click fills in the path and the name.
    fn network_shares(&self, inputs: &CloudAddInputs, cx: &Context<Self>) -> Option<AnyElement> {
        let host = inputs.host.read(cx).value().to_string();
        let server = server_of(&host).trim().to_ascii_lowercase();
        let shares = self.network_host_shares.get(&server)?;
        let shares = shares.iter().map(|share| {
            let (inputs, share) = (inputs.clone(), share.clone());
            let name = default_share_name(&share).to_string();
            Button::new(SharedString::from(format!("share-{share}")))
                .small()
                .label(name.clone())
                .on_click(move |_, window, cx| {
                    let fill =
                        |input: &Entity<InputState>, value: &str, window: &mut _, cx: &mut _| {
                            input.update(cx, |input, cx| {
                                input.set_value(value.to_string(), window, cx);
                            });
                        };
                    fill(&inputs.host, &share, window, cx);
                    fill(&inputs.name, &name, window, cx);
                })
        });
        Some(
            h_flex()
                .flex_wrap()
                .gap(rem_px(6.0))
                .children(shares)
                .into_any_element(),
        )
    }
}
