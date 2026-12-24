//! Protected folders: locking one up, opening it, changing who may, taking the lock off.
//! Where a folder cannot open as a normal one, the same card lists what it holds.

use crate::app::vault::{Dialog, Phase, PrivatePreview, MIN_PASSWORD};
use crate::app::App;
use crate::ui::humanize::format_size;
use crate::ui::icons::{icon, AtlasIcon};
use crate::ui::text_input::bordered;
use crate::ui::{kit, rem_px};
use atlas_model::file_entry::FileKind;
use gpui::prelude::*;
use gpui::ColorExt as _;
use gpui::{div, point, px, AnyElement, Context, Div, MouseButton, SharedString, Stateful, Window};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::checkbox::Checkbox;
use gpui_component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Sizable as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;

const LIST_ROW: f32 = 32.0;

type Act = fn(&mut App, &mut Window, &mut Context<App>);

fn lock_tile(size: f32) -> Div {
    kit::glyph_tile(AtlasIcon::Lock, kit::hue::GRAY, size)
}

// The builders below stay apart: together they would outgrow the stack of Windows debug builds.
impl App {
    /// Under the panes for as long as a protected folder is open like a normal one.
    #[inline(never)]
    pub(crate) fn render_private_session_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let name = self.open_vault_name()?;
        let ink = kit::ink(cx);
        let bar = h_flex()
            .flex_none()
            .h(rem_px(36.0))
            .px(rem_px(12.0))
            .gap(rem_px(8.0))
            .text_size(rem_px(12.0))
            .text_color(ink.muted)
            .child(icon(AtlasIcon::LockOpen, 14.0, ink.muted))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .truncate()
                    .child(rust_i18n::t!("vault_open", name = name).to_string()),
            )
            .child(
                Button::new("vault-bar-manage")
                    .small()
                    .ghost()
                    .label(rust_i18n::t!("vault_manage").to_string())
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.manage_native_vault(window, cx);
                    })),
            )
            .child(
                Button::new("vault-bar-lock")
                    .small()
                    .label(rust_i18n::t!("vault_lock").to_string())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.close_native_vault(false);
                        cx.notify();
                    })),
            );
        Some(bar.into_any_element())
    }

    /// What the preview panel shows of a protected folder.
    #[inline(never)]
    pub(crate) fn render_locked_vault_preview(
        &self,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        v_flex()
            .flex_1()
            .min_h(px(0.0))
            .items_center()
            .justify_center()
            .gap(rem_px(14.0))
            .p(rem_px(20.0))
            .text_center()
            .child(lock_tile(56.0))
            .child(kit::dialog_text(
                rust_i18n::t!("vault_locked_hint").to_string(),
                cx,
            ))
            .child(
                Button::new("vault-preview-unlock")
                    .label(rust_i18n::t!("vault_context_unlock").to_string())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.try_open_vault(&path);
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    pub(crate) fn render_vault(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.ensure_vault_inputs(window, cx);
        let Some(d) = self.vault.as_ref() else {
            return div().into_any_element();
        };
        let (phase, refused) = (d.phase, d.refused);
        let content = if phase == Phase::Browse {
            self.vault_browser(d, window, cx)
        } else {
            self.vault_form(d, window, cx)
        };
        let buttons = vault_buttons(d, cx);

        let instant = cx.reduce_motion();
        let shown = kit::appear(
            ("vault-phase", phase as usize),
            kit::GLIDE,
            instant,
            window,
            cx,
        );
        let width = match phase {
            Phase::Browse => 560.0,
            Phase::Manage => 420.0,
            _ => 380.0,
        };
        let width = kit::glide("vault-width", width, kit::SHEET, instant, window, cx);
        let mut panel = kit::dialog("vault", width, instant, window, cx);
        let shake = refused.and_then(|(_, at)| shake(at.elapsed().as_secs_f32()));
        if let Some(offset) = shake.filter(|_| !instant) {
            window.request_animation_frame();
            let offset = rem_px(offset).to_pixels(window.rem_size());
            panel = panel.paint_offset(point(offset, px(0.0)));
        }
        let panel = panel
            .child(kit::dialog_body(
                "vault-body",
                // From half: the card is never empty while its height changes.
                content.opacity((0.5 + 0.5 * shown).min(1.0)),
            ))
            .child(buttons)
            .on_mouse_move(cx.listener(|this, _, _, _| this.touch_vault()))
            .capture_key_down(cx.listener(|this, _, _, _| this.touch_vault()));
        let panel = self.dialog_keys(
            panel,
            Self::cancel_vault,
            |this, window, cx| match this.vault.as_ref().map(|d| d.phase) {
                Some(Phase::Browse) => this.vault_preview_selected(cx),
                // Taking the protection off is never one keystroke away.
                Some(Phase::Restore) | None => {}
                Some(_) => this.submit_vault(window, cx),
            },
            cx,
        );
        let (view, focus) = (cx.entity(), self.overlay_focus(cx));
        // A click outside would throw away a password being typed.
        self.overlay_scrim_custom(
            "scrim-vault",
            view,
            |_| {},
            focus,
            panel.into_any_element(),
            cx,
        )
    }

    #[inline(never)]
    fn vault_form(&self, d: &Dialog, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (title, text) = match d.phase {
            Phase::Create => ("vault_protect_title", "vault_protect_text"),
            Phase::Unlock => ("vault_unlock_title", "vault_unlock_text"),
            Phase::Restore => ("vault_restore_title", "vault_restore_text"),
            _ => ("vault_manage_title", "vault_manage_text"),
        };
        let form = v_flex().gap(rem_px(14.0)).child(kit::dialog_header(
            lock_tile(40.0),
            rust_i18n::t!(title, name = d.name).to_string(),
            rust_i18n::t!(text).to_string(),
            cx,
        ));
        if d.busy && d.phase != Phase::Unlock {
            return form.child(vault_progress(d, window, cx));
        }

        let labels: &[&str] = match d.phase {
            Phase::Create => &["vault_password", "vault_confirm_password"],
            Phase::Manage => &[
                "vault_current_password",
                "vault_new_password",
                "vault_confirm_password",
            ],
            _ => &["vault_password"],
        };
        let typed = d.typed(cx);
        // A new password is judged again at each letter, the current one when it is tried.
        let problem = d.password_problem(&typed);
        let fields = labels.iter().zip(&d.inputs).zip(&typed).enumerate();
        let fields = fields.map(|(index, ((label, input), typed))| {
            let refused = d.refused.is_some_and(|(field, _)| field == index);
            let why = problem.and_then(|(field, why)| (field == index).then_some(why));
            let (note, wrong) = match d.new_password() {
                Some(new) if index == new => {
                    let judged = index == 0 || !typed.is_empty();
                    (judged.then(|| strength(typed)), refused && why.is_some())
                }
                Some(new) if index > new => (why.filter(|_| refused), true),
                _ => (d.error.filter(|_| refused), true),
            };
            let note = note.map(|note| {
                let note = rust_i18n::t!(note).to_string();
                if wrong {
                    kit::field_error(note, cx)
                } else {
                    kit::field_note(note, cx)
                }
            });
            let input = bordered(input).mask_toggle().disabled(d.busy);
            // Alone, the field carries its name inside.
            let field = if d.phase == Phase::Unlock {
                v_flex().gap(rem_px(6.0)).child(input)
            } else {
                kit::field(rust_i18n::t!(*label).to_string(), input, cx)
            };
            field.children(note)
        });
        let form = form.children(fields.collect::<Vec<_>>());
        let form = if d.new_password().is_some() {
            form.children(self.vault_profiles(d, cx))
        } else {
            form
        };
        form.children(vault_outcome(d, cx))
    }

    /// Which profiles see the folder. The one in use always does.
    fn vault_profiles(&self, d: &Dialog, cx: &mut Context<Self>) -> Option<Div> {
        let profiles = &self.state.profiles;
        if profiles.profiles.len() < 2 {
            return None;
        }
        let boxes = profiles.profiles.iter().map(|profile| {
            let id = profile.id.clone();
            Checkbox::new(SharedString::from(format!("vault-profile-{id}")))
                .label(profile.name.clone())
                .checked(d.profiles.contains(&id))
                .disabled(id == profiles.active().id)
                .on_click(cx.listener(move |this, on: &bool, _, cx| {
                    if let Some(d) = &mut this.vault {
                        if *on {
                            d.profiles.insert(id.clone());
                        } else {
                            d.profiles.remove(&id);
                        }
                    }
                    cx.notify();
                }))
        });
        let boxes = v_flex()
            .gap(rem_px(8.0))
            .py(rem_px(2.0))
            .children(boxes.collect::<Vec<_>>());
        let label = rust_i18n::t!("vault_visible_to").to_string();
        let note = rust_i18n::t!("vault_visibility_hint").to_string();
        Some(kit::field(label, boxes, cx).child(kit::field_note(note, cx)))
    }

    #[inline(never)]
    fn vault_browser(&self, d: &Dialog, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let ink = kit::ink(cx);
        let find = |id: Option<&String>| d.session.as_ref()?.entry(id?);
        let selected = find(d.selected.as_ref());
        let shown = if d.preview.is_some() {
            selected
        } else {
            find(d.parents.last())
        };
        let nested = !d.parents.is_empty() || d.preview.is_some();
        let ready = !d.busy;
        let tool = |id: &'static str, glyph, label: &str, on: bool, act: Act| {
            Button::new(id)
                .ghost()
                .size(rem_px(28.0))
                .p_0()
                .child(icon(
                    glyph,
                    16.0,
                    ink.fg.opacity(if on { 0.8 } else { 0.3 }),
                ))
                .tooltip(rust_i18n::t!(label).to_string())
                .disabled(!on)
                .on_click(cx.listener(move |this, _, window, cx| {
                    act(this, window, cx);
                    cx.notify();
                }))
        };
        let list = d.preview.is_none();
        // The glyphs line up with the list below, not the room around them.
        let toolbar = h_flex()
            .mr(rem_px(-4.0))
            .gap(rem_px(2.0))
            .child(if nested {
                tool(
                    "vault-back",
                    AtlasIcon::CaretLeft,
                    "vault_back",
                    ready,
                    |this, _, _| this.leave_vault_folder(),
                )
                .ml(rem_px(-4.0))
                .into_any_element()
            } else {
                kit::glyph_tile(AtlasIcon::LockOpen, kit::hue::GRAY, 24.0)
                    .mr(rem_px(6.0))
                    .into_any_element()
            })
            .child(
                kit::dialog_title(shown.map_or(&d.name, |entry| &entry.name).clone())
                    .flex_1()
                    .min_w(px(0.0))
                    .truncate(),
            )
            .when(list, |row| {
                row.child(tool(
                    "vault-import",
                    AtlasIcon::Plus,
                    "vault_import",
                    ready,
                    |this, _, cx| this.vault_import_picker(false, cx),
                ))
                .child(tool(
                    "vault-import-folder",
                    AtlasIcon::FolderOpen,
                    "vault_import_folder",
                    ready,
                    |this, _, cx| this.vault_import_picker(true, cx),
                ))
                .child(tool(
                    "vault-preview",
                    AtlasIcon::Eye,
                    "vault_preview",
                    selected.is_some_and(|entry| !entry.directory),
                    |this, _, cx| this.vault_preview_selected(cx),
                ))
            })
            .child(tool(
                "vault-export",
                AtlasIcon::TrayArrowDown,
                "vault_export",
                ready,
                |this, _, cx| this.vault_export_picker(cx),
            ))
            .when(list, |row| {
                row.child(tool(
                    "vault-access",
                    AtlasIcon::Gear,
                    "vault_manage",
                    ready,
                    |this, window, cx| this.vault_phase(Phase::Manage, window, cx),
                ))
            });

        let count = d.entries().len();
        let area = div()
            .h(rem_px(300.0))
            .rounded(rem_px(10.0))
            .rounded_smoothing_ios()
            .bg(ink.fill);
        let area = match &d.preview {
            _ if d.busy => area
                .flex()
                .items_center()
                .justify_center()
                .child(vault_progress(d, window, cx).w(rem_px(240.0)).text_center()),
            Some(PrivatePreview::Image(image)) => area.p(rem_px(8.0)).child(
                gpui::img(image.clone())
                    .size_full()
                    .object_fit(gpui::ObjectFit::Contain),
            ),
            Some(PrivatePreview::Text(text)) => area.child(
                kit::scroll_area("vault-text", window, cx)
                    .size_full()
                    .p(rem_px(12.0))
                    .font_family("Geist Mono")
                    .text_size(rem_px(12.0))
                    .child(text.chars().take(20_000).collect::<String>()),
            ),
            None if count == 0 => {
                area.flex()
                    .items_center()
                    .justify_center()
                    .child(kit::dialog_text(
                        rust_i18n::t!("vault_empty").to_string(),
                        cx,
                    ))
            }
            None => area.p(rem_px(4.0)).child(
                gpui::uniform_list(
                    "vault-entries",
                    count,
                    cx.processor(|this, range, _, cx| this.vault_rows(range, cx)),
                )
                .size_full(),
            ),
        };
        let body = v_flex().gap(rem_px(12.0)).child(toolbar);
        // Windows opens the folder like any other one once it has the driver for it.
        let driver = ["vault_driver_missing", "vault_driver_install_failed"];
        if cfg!(windows) && d.error.is_some_and(|error| driver.contains(&error)) {
            return body.child(driver_note(d, cx)).child(area);
        }
        body.child(area).children(vault_outcome(d, cx))
    }

    fn vault_rows(
        &self,
        range: std::ops::Range<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let Some(d) = self.vault.as_ref() else {
            return Vec::new();
        };
        let ink = kit::ink(cx);
        let on_accent = cx.theme().accent_foreground;
        let entries = d.entries();
        let rows = entries.get(range).unwrap_or(&[]).iter().map(|entry| {
            let selected = d.selected.as_ref() == Some(&entry.id);
            let name = Path::new(&entry.name);
            let kind = if entry.directory {
                FileKind::Dir
            } else {
                FileKind::File
            };
            let extension = name.extension().and_then(|ext| ext.to_str());
            let art = self
                .file_icon_for_entry(name, &kind, extension)
                .element(18.0, ink.muted);
            let quiet = if selected {
                on_accent.opacity(0.8)
            } else {
                ink.muted
            };
            let (id, pressed) = (entry.id.clone(), entry.id.clone());
            let row = h_flex().id(SharedString::from(format!("vault-row-{id}")));
            kit::tab_stop(row, cx)
                .role(gpui::Role::Button)
                .aria_label(entry.name.clone())
                .aria_selected(selected)
                .w_full()
                .h(rem_px(LIST_ROW))
                .px(rem_px(8.0))
                .gap(rem_px(8.0))
                .rounded(rem_px(7.0))
                .map(|row| {
                    if selected {
                        row.bg(ink.accent).text_color(on_accent)
                    } else {
                        row.hover(|row| row.bg(ink.hover))
                    }
                })
                .child(art)
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .truncate()
                        .child(entry.name.clone()),
                )
                .when(!entry.directory, |row| {
                    row.child(
                        div()
                            .flex_none()
                            .text_size(rem_px(12.0))
                            .text_color(quiet)
                            .child(format_size(entry.size)),
                    )
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                        if let Some(d) = &mut this.vault {
                            d.selected = Some(id.clone());
                        }
                        if event.click_count == 2 {
                            this.vault_preview_selected(cx);
                        }
                        cx.notify();
                    }),
                )
                // From the keyboard: once to select, twice to open.
                .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                    if !event.is_keyboard() {
                        return;
                    }
                    if selected {
                        this.vault_preview_selected(cx);
                    } else if let Some(d) = &mut this.vault {
                        d.selected = Some(pressed.clone());
                    }
                    cx.notify();
                }))
        });
        rows.collect()
    }
}

/// What the last job came to, unless a field already says it.
fn vault_outcome(d: &Dialog, cx: &Context<App>) -> Option<Div> {
    let text = |key: &str| rust_i18n::t!(key).to_string();
    match (d.error, d.notice) {
        (Some(error), _) if d.refused.is_none() => Some(kit::field_error(text(error), cx)),
        (None, Some(notice)) => Some(kit::field_note(text(notice), cx)),
        _ => None,
    }
}

fn vault_progress(d: &Dialog, window: &mut Window, cx: &mut Context<App>) -> Div {
    let (done, total) = (
        d.control.completed.load(Relaxed),
        d.control.total.load(Relaxed),
    );
    let text = if total > 0 {
        rust_i18n::t!(
            "vault_progress",
            done = format_size(done),
            total = format_size(total)
        )
    } else {
        rust_i18n::t!("vault_working")
    };
    let part = (total > 0).then(|| done as f32 / total as f32);
    let instant = cx.reduce_motion();
    v_flex()
        .gap(rem_px(8.0))
        .child(kit::progress("vault-progress", part, instant, window, cx))
        .child(kit::field_note(text.to_string(), cx))
}

#[inline(never)]
fn vault_buttons(d: &Dialog, cx: &Context<App>) -> Div {
    let row = kit::dialog_buttons();
    if d.phase == Phase::Browse && !d.busy {
        return row.child(
            Button::new("vault-lock")
                .label(rust_i18n::t!("vault_lock").to_string())
                .on_click(cx.listener(|this, _, window, cx| this.close_vault(window, cx))),
        );
    }
    // Only the unlocking keeps its fields while it works: the rest shows how far it is.
    let working = d.busy && d.phase != Phase::Unlock;
    let action = match d.phase {
        Phase::Create => "vault_protect_action",
        Phase::Unlock => "vault_unlock_action",
        Phase::Restore => "vault_restore_action",
        _ => "vault_save_action",
    };
    row.when(d.phase == Phase::Manage && !d.busy, |row| {
        row.child(
            Button::new("vault-restore")
                .label(rust_i18n::t!("vault_remove_protection").to_string())
                .on_click(cx.listener(|this, _, window, cx| {
                    this.vault_phase(Phase::Restore, window, cx);
                })),
        )
        .child(div().flex_1())
    })
    .when(!working, |row| {
        row.child(
            Button::new("vault-submit")
                .map(|button| {
                    if d.phase == Phase::Restore {
                        button.danger()
                    } else {
                        button.primary()
                    }
                })
                .when(d.busy, |button| {
                    button
                        .icon(gpui_component::IconName::LoaderCircle)
                        .loading(true)
                })
                .label(rust_i18n::t!(action).to_string())
                .on_click(cx.listener(|this, _, window, cx| this.submit_vault(window, cx))),
        )
    })
    .child(
        Button::new("vault-cancel")
            .label(rust_i18n::t!("overlay_cancel").to_string())
            .on_click(cx.listener(|this, _, window, cx| this.cancel_vault(window, cx))),
    )
}

/// Offers the driver that lets Windows open the folder like any other.
#[inline(never)]
fn driver_note(d: &Dialog, cx: &Context<App>) -> Div {
    let text = |key: &str| rust_i18n::t!(key).to_string();
    let content = v_flex()
        .p(rem_px(12.0))
        .gap(rem_px(8.0))
        .line_height(rem_px(18.0))
        .children(d.error.map(text))
        .child(kit::field_note(
            text("vault_driver_external_instructions"),
            cx,
        ))
        .child(
            h_flex()
                .justify_between()
                .child(
                    Button::new("vault-driver-license")
                        .small()
                        .ghost()
                        .ml(rem_px(-10.0))
                        .label(text("vault_driver_license"))
                        .on_click(|_, _, cx| {
                            cx.open_url("https://github.com/winfsp/winfsp/blob/v2.1/License.txt");
                        }),
                )
                .child(
                    Button::new("vault-driver-install")
                        .small()
                        .label(text("vault_install_driver"))
                        .on_click(cx.listener(|this, _, _, cx| this.install_vault_driver(cx))),
                ),
        );
    kit::group([content.into_any_element()], cx)
}

/// How well a new password would hold, in plain words.
///
/// ponytail: looks at its length and variety, not at lists of leaked passwords, which would
/// need a dictionary.
fn strength(password: &str) -> &'static str {
    let length = password.chars().count();
    let variety = password.chars().collect::<std::collections::HashSet<_>>();
    if length < MIN_PASSWORD {
        "vault_strength_short"
    } else if variety.len() < 6 || password.chars().all(|c| c.is_ascii_digit()) {
        "vault_strength_weak"
    } else if length < 16 {
        "vault_strength_fair"
    } else {
        "vault_strength_strong"
    }
}

/// Sideways offset of a card that says no, `seconds` after it did, until it is over.
fn shake(seconds: f32) -> Option<f32> {
    const LENGTH: f32 = 0.42;
    let left = 1.0 - seconds / LENGTH;
    (left > 0.0).then(|| 10.0 * left * (3.0 * std::f32::consts::TAU * (1.0 - left)).sin())
}

#[cfg(test)]
mod tests {
    use super::{shake, strength};

    #[test]
    fn long_is_not_enough_for_a_strong_password() {
        assert_eq!(strength("cahier bleu"), "vault_strength_short");
        assert_eq!(strength("aaaaaaaaaaaaaaaaaaaa"), "vault_strength_weak");
        assert_eq!(strength("12345678901234567890"), "vault_strength_weak");
        assert_eq!(strength("cahier bleu 7"), "vault_strength_fair");
        assert_eq!(strength("douze grues de papier"), "vault_strength_strong");
    }

    #[test]
    fn a_refusal_shakes_both_ways_and_stops() {
        let offsets: Vec<_> = (0..42).filter_map(|i| shake(i as f32 * 0.01)).collect();
        assert!(offsets.iter().all(|offset| offset.abs() <= 10.0));
        assert!(offsets.iter().any(|offset| *offset > 5.0));
        assert!(offsets.iter().any(|offset| *offset < -5.0));
        assert_eq!(shake(0.5), None);
    }
}
