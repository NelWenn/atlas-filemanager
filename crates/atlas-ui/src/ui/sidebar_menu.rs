//! The foot of the sidebar: the profile in use, whose menu holds everything that concerns
//! the app as a whole, and the way to the settings.

use crate::app::App as AtlasApp;
use crate::input::action::Action;
use crate::ui::icons::{icon, AtlasIcon};
use crate::ui::kit;
use crate::ui::rem_px;
use crate::ui::sidebar::act;
use crate::ui::sidebar_rows::SIDE;
use gpui::prelude::*;
use gpui::{div, App, Context, Entity, FontWeight, MouseButton, Window};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::kbd::Kbd;
use gpui_component::menu::{DropdownMenu, PopupMenu, PopupMenuItem};
use gpui_component::tooltip::Tooltip;
use gpui_component::{h_flex, ActiveTheme, Icon};

const HEIGHT: f32 = 44.0;

pub(crate) fn footer(
    app: &Entity<AtlasApp>,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let ink = kit::ink(cx);
    let profile = app.read(cx).state.profiles.active().name.clone();
    let color = app.read(cx).profile_color();
    let initial = profile
        .chars()
        .find(|c| c.is_alphanumeric())
        .map_or_else(|| "A".to_string(), |c| c.to_uppercase().collect());
    let label = h_flex()
        .w_full()
        .gap(rem_px(8.0))
        .child(
            div()
                .flex()
                .flex_none()
                .size(rem_px(22.0))
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(color.unwrap_or(ink.accent))
                .text_size(rem_px(11.0))
                .font_weight(FontWeight::BOLD)
                .text_color(color.map_or(cx.theme().accent_foreground, |_| gpui::white()))
                .child(initial),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(rem_px(13.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(ink.fg)
                .child(profile.clone()),
        )
        .child(icon(AtlasIcon::CaretDown, 11.0, ink.muted));
    let (rename, menu_app, settings) = (app.clone(), app.clone(), app.clone());
    let settings_key = app.read(cx).command_shortcut_keystroke("sys.settings");
    h_flex()
        .flex_none()
        .w_full()
        .h(rem_px(HEIGHT))
        .px(rem_px(SIDE))
        .gap(rem_px(4.0))
        .child(
            div()
                .id("sidebar-atlas-trigger")
                .accessibility_id("sidebar-atlas-trigger")
                .role(gpui::Role::Button)
                .aria_label(profile)
                .flex_1()
                .min_w_0()
                .on_mouse_down(MouseButton::Left, move |ev, _, cx| {
                    if ev.click_count == 2 {
                        act(&rename, Action::OpenRenameProfile, cx);
                    }
                })
                .child(
                    Button::new("sidebar-profile")
                        .ghost()
                        .w_full()
                        .h(rem_px(32.0))
                        .px(rem_px(5.0))
                        .rounded(crate::ui::rem_px_abs(
                            crate::ui::sidebar_rows::ROW_RADIUS,
                            window,
                        ))
                        .child(label)
                        .dropdown_menu_with_anchor(
                            gpui::Anchor::BottomLeft,
                            move |menu, window, cx| app_menu(menu, &menu_app, window, cx),
                        ),
                ),
        )
        .child(
            kit::tool_button("sidebar-settings", AtlasIcon::Gear, false, true, cx)
                .aria_label(rust_i18n::t!("settings_title"))
                .tooltip(move |window, cx| {
                    Tooltip::new(rust_i18n::t!("settings_title").into_owned())
                        .key_binding(settings_key.clone().map(Kbd::new))
                        .build(window, cx)
                })
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    act(&settings, Action::OpenSettings, cx);
                }),
        )
}

fn app_menu(
    menu: PopupMenu,
    app: &Entity<AtlasApp>,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let (names, active) = {
        let profiles = &app.read(cx).state.profiles;
        let names: Vec<_> = profiles.profiles.iter().map(|p| p.name.clone()).collect();
        (names, profiles.active_idx)
    };
    let menu = names.iter().cloned().enumerate().fold(
        menu.min_w(gpui::px(240.0))
            .label(rust_i18n::t!("atlas_menu_profiles").into_owned()),
        |menu, (index, name)| {
            let app = app.clone();
            menu.item(
                PopupMenuItem::new(name)
                    .checked(index == active)
                    .on_click(move |_, _, cx| act(&app, Action::SwitchProfile(index), cx)),
            )
        },
    );
    let menu = menu
        .separator()
        .item(command(
            app,
            "sidebar_profile_new",
            AtlasIcon::Plus,
            Action::CreateProfile(String::new()),
        ))
        .item(command(
            app,
            "sidebar_profile_rename",
            AtlasIcon::PencilSimple,
            Action::OpenRenameProfileAt(active),
        ))
        .item(command(
            app,
            "sidebar_profile_duplicate",
            AtlasIcon::Copy,
            Action::DuplicateProfile(active),
        ));
    // A profile is gone for good: its removal takes a second step, which names it.
    let menu = if names.len() > 1 {
        let app = app.clone();
        menu.submenu_with_icon(
            Some(Icon::empty().path(AtlasIcon::Trash.path())),
            rust_i18n::t!("sidebar_profile_delete").into_owned(),
            window,
            cx,
            move |menu, _, _| {
                names
                    .iter()
                    .cloned()
                    .enumerate()
                    .fold(menu, |menu, (index, name)| {
                        let app = app.clone();
                        menu.item(PopupMenuItem::new(name).on_click(move |_, _, cx| {
                            act(&app, Action::DeleteProfile(index), cx);
                        }))
                    })
            },
        )
    } else {
        menu
    };
    let menu = menu
        .separator()
        .item(with_shortcut(
            app,
            "atlas_menu_command_palette",
            AtlasIcon::Command,
            "sys.palette",
            Action::OpenPalette,
            cx,
        ))
        .item(with_shortcut(
            app,
            "ext_manager_title",
            AtlasIcon::PuzzlePiece,
            "ext.manager",
            Action::OpenExtManager,
            cx,
        ));
    #[cfg(any(windows, target_os = "linux"))]
    let menu = {
        #[cfg(windows)]
        let (label, setting) = ("settings_win_e", "win-e");
        #[cfg(target_os = "linux")]
        let (label, setting) = ("settings_default_fm", "default-file-manager");
        let toggle = Action::ToggleSetting(setting);
        menu.item(
            command(app, label, AtlasIcon::AppWindow, toggle).checked(app.read(cx).win_e_enabled),
        )
    };
    let menu = if atlas_model::edition::current() == atlas_model::edition::Edition::Full {
        menu
    } else {
        menu.separator()
            .item(command(
                app,
                "atlas_menu_activate_license",
                AtlasIcon::Lock,
                Action::ActivateLicense,
            ))
            .item(command(
                app,
                "atlas_menu_get_premium",
                AtlasIcon::Star,
                Action::GetPremium,
            ))
    };
    menu.separator()
        .item(with_shortcut(
            app,
            "settings_title",
            AtlasIcon::Gear,
            "sys.settings",
            Action::OpenSettings,
            cx,
        ))
        .item(command(
            app,
            "settings_about",
            AtlasIcon::Info,
            Action::OpenSettingsAbout,
        ))
}

fn command(
    app: &Entity<AtlasApp>,
    label: &'static str,
    glyph: AtlasIcon,
    action: Action,
) -> PopupMenuItem {
    let app = app.clone();
    PopupMenuItem::new(rust_i18n::t!(label).into_owned())
        .icon(Icon::empty().path(glyph.path()))
        .on_click(move |_, _, cx| act(&app, action.clone(), cx))
}

/// The same, with the keys that do it at the right.
fn with_shortcut(
    app: &Entity<AtlasApp>,
    label: &'static str,
    glyph: AtlasIcon,
    shortcut: &str,
    action: Action,
    cx: &App,
) -> PopupMenuItem {
    let keys = app.read(cx).command_shortcut_keystroke(shortcut);
    let app = app.clone();
    kit::menu_item(rust_i18n::t!(label).into_owned(), keys)
        .icon(Icon::empty().path(glyph.path()))
        .on_click(move |_, _, cx| act(&app, action.clone(), cx))
}
