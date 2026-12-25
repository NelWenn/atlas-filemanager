//! The right of the installer: the pages side by side on their card, and the buttons below.

use super::engine::Stage;
use super::{page_width, Page, Setup, FOOTER, MARGIN};
use crate::app::theme::{has_two_looks, pinned_appearance, shown_theme, theme_family, with_glass};
use crate::app_icon;
use crate::ui::icons::{icon, AtlasIcon};
use crate::ui::loading_spinner::loading_spinner;
use crate::ui::personalize::{self, Picture};
use crate::ui::{kit, rem_px, text_input};
use atlas_model::profiles::DEFAULT_THEME;
use atlas_model::settings::Appearance;
use gpui::prelude::*;
use gpui::{
    div, px, AnyElement, App, ColorExt as _, Context, Div, Focusable as _, FontWeight, MouseButton,
    Role, SharedString, Window,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::{h_flex, v_flex, ActiveTheme as _, ThemeRegistry};
use std::rc::Rc;

/// Of the pictures on a page: the arrows go up and down by as many.
const THEME_COLUMNS: usize = 5;
const ICON_COLUMNS: usize = 4;
/// Around each picture, for the one that is chosen.
const RING: f32 = 5.0;

/// Pictures side by side from one margin to the other, their rings beyond.
fn picture_width(columns: usize, gap: f32, window: &Window) -> f32 {
    let gaps = (gap + 2.0 * RING) * (columns - 1) as f32;
    (page_width(window) - gaps) / columns as f32
}

fn t(key: &str) -> SharedString {
    rust_i18n::t!(key).to_string().into()
}

fn percent(share: f32) -> SharedString {
    let value = format!("{:.0}", share * 100.0);
    rust_i18n::t!("convert_percent", value = value)
        .to_string()
        .into()
}

/// On a small screen, the choices are drawn closer.
fn short(window: &Window) -> bool {
    window.viewport_size().height < px(560.0)
}

/// The words of a page, and the choice that follows them. The pages that ask nothing have larger
/// words, in the middle; from one question to the next the title stays at the same height.
fn sheet(title: SharedString, text: SharedString, large: bool, window: &Window, cx: &App) -> Div {
    let (size, line, gap) = match large {
        true => (32.0, 40.0, 28.0),
        false if short(window) => (26.0, 32.0, 18.0),
        false => (26.0, 32.0, 32.0),
    };
    let words = v_flex()
        .flex_none()
        .gap(rem_px(8.0))
        .child(
            div()
                .text_size(rem_px(size))
                .line_height(rem_px(line))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
        .child(
            kit::dialog_text(text, cx)
                .text_size(rem_px(14.0))
                .line_height(rem_px(21.0)),
        );
    let sheet = v_flex().w_full().py(rem_px(8.0)).gap(rem_px(gap));
    if large {
        sheet.min_h(gpui::relative(1.0)).justify_center()
    } else {
        // The room above goes first when the window is not as high as it should.
        let height = f32::from(window.viewport_size().height);
        sheet.pt(rem_px((height - 556.0).clamp(8.0, 64.0)))
    }
    .child(words)
}

/// The last colour, not its ring, ends where the other controls do.
fn colors_row(label: &str, colors: Div) -> AnyElement {
    kit::group_row(t(label), colors.mr(rem_px(-4.0))).into_any_element()
}

/// A quiet line with a sign of what it is about.
fn note(glyph: AtlasIcon, text: impl IntoElement, cx: &App) -> Div {
    let muted = kit::ink(cx).muted;
    h_flex()
        .items_start()
        .gap(rem_px(8.0))
        .text_size(rem_px(12.0))
        .line_height(rem_px(16.0))
        .text_color(muted)
        .child(div().flex_none().child(icon(glyph, 16.0, muted)))
        .child(div().flex_1().min_w(px(0.0)).child(text))
}

impl Setup {
    /// What the page says at its top, which is also its name for those who hear it.
    pub(super) fn title(&self, page: Page) -> SharedString {
        let key = match page {
            Page::Welcome if self.uninstall => "setup_uninstall_title",
            Page::Welcome if self.update() => "setup_update_title",
            Page::Welcome => "setup_install_title",
            Page::Look => "welcome_look_title",
            Page::Theme => "settings_theme_preset",
            Page::Icon => "welcome_icon_title",
            Page::Profile => "welcome_profile_title",
            Page::Windows => "setup_windows_title",
            Page::Working if self.uninstall => "setup_uninstalling_title",
            Page::Working if self.update() => "setup_updating_title",
            Page::Working => "setup_installing_title",
            Page::Done => match (&self.outcome, self.uninstall) {
                (Some(Err(_)), true) => "setup_uninstall_failed_title",
                (Some(Err(_)), false) => "setup_failed_title",
                (_, true) => "setup_uninstalled_title",
                (_, false) => "setup_ready_title",
            },
        };
        t(key)
    }

    pub(super) fn page_view(&self, page: Page, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let title = self.title(page);
        match page {
            Page::Welcome => self.welcome(title, window, cx),
            Page::Look => {
                let choice = self.looks(window, cx);
                sheet(title, t("welcome_look_text"), false, window, cx).child(choice)
            }
            Page::Theme => {
                let choice = self.themes(window, cx);
                sheet(title, t("setup_theme_text"), false, window, cx).child(choice)
            }
            Page::Icon => {
                let choice = self.icons(window, cx);
                sheet(title, t("welcome_icon_text"), false, window, cx).child(choice)
            }
            Page::Profile => {
                let choice = self.profile(window, cx);
                sheet(title, t("welcome_profile_text"), false, window, cx).child(choice)
            }
            Page::Windows => {
                let choice = self.windows(window, cx);
                sheet(title, t("setup_windows_text"), false, window, cx).child(choice)
            }
            Page::Working => self.working(title, window, cx),
            Page::Done => self.done(title, window, cx),
        }
    }

    fn welcome(&self, title: SharedString, window: &mut Window, cx: &mut Context<Self>) -> Div {
        if self.uninstall {
            let erase = self.switch_row(
                "setup-erase",
                "setup_erase",
                None,
                self.erase,
                |setup, on| setup.erase = on,
                window,
                cx,
            );
            return sheet(title, t("setup_uninstall_text"), true, window, cx)
                .child(kit::group([erase], cx))
                .children(self.open_note(cx));
        }
        let version = atlas_core::update::APP_VERSION;
        let version: SharedString = match &self.facts.version {
            Some(old) if old != version => format!("{old}  →  {version}").into(),
            _ => version.into(),
        };
        let text = if self.update() {
            "setup_update_text"
        } else {
            "setup_install_text"
        };
        let folder = self.facts.folder.display().to_string();
        let value = |text: SharedString| {
            div()
                .min_w(px(0.0))
                .truncate()
                .text_color(kit::ink(cx).muted)
                .font_features(kit::figures())
                .child(text)
        };
        let facts = [
            kit::group_row(t("setup_version"), value(version)).into_any_element(),
            kit::group_row(t("setup_folder"), value(folder.into())).into_any_element(),
        ];
        sheet(title, t(text), true, window, cx)
            .child(kit::group(facts, cx))
            .child(match self.open_note(cx) {
                Some(open) => open,
                None => note(AtlasIcon::Check, t("setup_no_admin"), cx),
            })
    }

    /// Whoever installs with Atlas open is told what will happen to it.
    fn open_note(&self, cx: &App) -> Option<Div> {
        let text = || note(AtlasIcon::Info, t("setup_atlas_open"), cx);
        self.facts.open.then(text)
    }

    #[allow(clippy::too_many_arguments)] // reason: one line per switch, nothing to group
    fn switch_row(
        &self,
        id: &'static str,
        title: &str,
        text: Option<&str>,
        on: bool,
        set: fn(&mut Self, bool),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let switch = kit::switch(id, on, self.still(), window, cx)
            .aria_label(t(title))
            .on_click(cx.listener(move |setup, _, _, cx| {
                set(setup, !on);
                cx.notify();
            }));
        h_flex()
            .flex_none()
            .min_h(rem_px(46.0))
            .px(rem_px(12.0))
            .py(rem_px(10.0))
            .gap(rem_px(16.0))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap(rem_px(2.0))
                    .child(div().line_height(rem_px(18.0)).child(t(title)))
                    .children(text.map(|text| kit::field_note(t(text), cx))),
            )
            .child(switch)
            .into_any_element()
    }

    fn looks(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let (theme, settings) = (self.choices.theme(), &self.choices.settings);
        let width = picture_width(3, 14.0, window);
        personalize::looks(
            theme,
            settings,
            width,
            Rc::new(cx.processor(Self::set_look)),
            cx,
        )
        .mx(rem_px(-RING))
    }

    fn themes(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (theme, settings) = (self.choices.theme(), &self.choices.settings);
        let width = picture_width(THEME_COLUMNS, 10.0, window);
        let families = personalize::themes(
            theme,
            settings,
            width,
            THEME_COLUMNS,
            Rc::new(cx.processor(Self::set_theme)),
            cx,
        )
        .mx(rem_px(-RING));
        let accents =
            personalize::accents(theme, settings, Rc::new(cx.processor(Self::set_accent)), cx);
        let accents = colors_row("sp_accent", accents);
        let glass = theme_family(theme) != theme;
        let modes = ThemeRegistry::global(cx).themes();
        let mode = |name: &str| modes.get(name).map(|theme| theme.mode);
        // The switch changes nothing else: the Glass version of Atlas Windows is dark.
        let other = with_glass(theme, !glass, cx);
        let other = other.filter(|other| mode(other) == mode(theme));
        let glass = other.map(|other| {
            let switch = kit::switch("setup-glass", glass, self.still(), window, cx)
                .aria_label(t("setup_glass"))
                .on_click(cx.listener(move |setup, _, window, cx| {
                    setup.set_theme(other.clone(), window, cx);
                }));
            kit::group_row(t("setup_glass"), switch).into_any_element()
        });
        v_flex()
            .gap(rem_px(if short(window) { 12.0 } else { 20.0 }))
            .child(families)
            .child(kit::group(std::iter::once(accents).chain(glass), cx))
    }

    fn icons(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let settings = &self.choices.settings;
        let pick = Rc::new(cx.processor(Self::set_icon));
        let size = if short(window) { 48.0 } else { 64.0 };
        let icons = personalize::icons(settings, size, Some(ICON_COLUMNS), pick, window, cx);
        let colors =
            personalize::icon_colors(settings, Rc::new(cx.processor(Self::set_icon_color)), cx);
        let colors = colors_row("sp_profile_color", colors);
        let takes = app_icon::takes_color(&settings.app_icon);
        v_flex()
            .gap(rem_px(16.0))
            .child(icons)
            .children(takes.then(|| kit::group([colors], cx)))
    }

    fn profile(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let choices = &self.choices;
        let (color, picture) = (choices.color(), choices.picture());
        let has = picture.is_some();
        let name = choices.shown_name();
        let face = personalize::avatar(&name, color.map(kit::rgb), picture, 96.0, window, cx);
        let mut sources = personalize::picture_choices(has, window, cx);
        // Not the picture that is already there.
        sources.retain(|(from, _)| match from {
            Picture::File(path) => choices.photo.as_ref() != Some(path),
            _ => true,
        });
        // The input says neither its name nor its text to those who hear the page.
        let input = div()
            .id("setup-name")
            .role(Role::TextInput)
            .aria_label(t("sp_profile_name"))
            .aria_value(choices.name.clone())
            // Tab already stops at the input.
            .track_focus(&self.name.focus_handle(cx).tab_stop(false))
            .child(text_input::bordered(&self.name));
        let words = v_flex()
            .flex_1()
            .min_w(px(0.0))
            .gap(rem_px(12.0))
            .child(kit::field(t("sp_profile_name"), input, cx))
            .child(personalize::picture_buttons(
                sources,
                None,
                Rc::new(cx.processor(Self::set_picture)),
                cx,
            ));
        let colors = personalize::profile_colors(color, Rc::new(cx.processor(Self::set_color)), cx);
        let colors = colors_row("sp_profile_color", colors);
        v_flex()
            .gap(rem_px(28.0))
            .child(h_flex().gap(rem_px(24.0)).child(face).child(words))
            // A picture leaves nothing of the colour to be seen.
            .children((!has).then(|| kit::group([colors], cx)))
    }

    fn windows(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let order = self.order;
        let manager = self.switch_row(
            "setup-default-manager",
            "settings_default_folder_handler",
            Some("setup_default_manager_text"),
            order.default_manager,
            |setup, on| setup.order.default_manager = on,
            window,
            cx,
        );
        let menu = self.switch_row(
            "setup-folder-menu",
            "setup_folder_menu",
            Some("setup_folder_menu_text"),
            order.folder_menu,
            |setup, on| setup.order.folder_menu = on,
            window,
            cx,
        );
        let desktop = self.switch_row(
            "setup-desktop",
            "setup_desktop_shortcut",
            None,
            order.desktop_shortcut,
            |setup, on| setup.order.desktop_shortcut = on,
            window,
            cx,
        );
        v_flex()
            .gap(rem_px(16.0))
            .child(kit::group([manager, menu, desktop], cx))
            .children(self.open_note(cx))
    }

    /// The work, one line per part: what is done, what is being done, what remains.
    fn working(&self, title: SharedString, window: &Window, cx: &App) -> Div {
        let ink = kit::ink(cx);
        let mut parts = vec![
            (Stage::Closing, "setup_stage_closing"),
            (Stage::Copying(0.0), "setup_stage_copying"),
            (Stage::Registering, "setup_stage_registering"),
        ];
        if self.uninstall {
            parts.truncate(1);
            parts.push((Stage::Registering, "setup_stage_restoring"));
            parts.push((Stage::Removing, "setup_stage_removing"));
        }
        if !self.facts.open {
            parts.remove(0);
        }
        let now = parts
            .iter()
            .position(|(part, _)| self.stage.is_some_and(|stage| part.same(stage)))
            .unwrap_or(0);
        let rows = parts.into_iter().enumerate().map(|(at, (_, label))| {
            let mark = if at < now {
                icon(AtlasIcon::Check, 16.0, ink.accent)
            } else if at == now {
                loading_spinner(ink.fg, !self.still())
            } else {
                div()
                    .size(rem_px(5.0))
                    .rounded_full()
                    .bg(ink.fg.opacity(0.25))
                    .into_any_element()
            };
            let share = match self.stage {
                Some(Stage::Copying(share)) if at == now => Some(share),
                _ => None,
            };
            h_flex()
                .h(rem_px(36.0))
                .gap(rem_px(12.0))
                .text_size(rem_px(14.0))
                .text_color(if at > now { ink.muted } else { ink.fg })
                .child(
                    h_flex()
                        .flex_none()
                        .size(rem_px(20.0))
                        .justify_center()
                        .child(mark),
                )
                .child(div().flex_1().min_w(px(0.0)).truncate().child(t(label)))
                .children(share.map(|share| {
                    div()
                        .text_color(ink.muted)
                        .font_features(kit::figures())
                        .child(percent(share))
                }))
        });
        sheet(title, t("setup_working_text"), true, window, cx).child(v_flex().children(rows))
    }

    fn done(&self, title: SharedString, window: &Window, cx: &App) -> Div {
        let installed = match &self.outcome {
            Some(Err(error)) => {
                let text = match (self.uninstall, self.update()) {
                    (true, _) => "setup_uninstall_failed_text",
                    (_, true) => "setup_update_failed_text",
                    _ => "setup_failed_text",
                };
                let reason = h_flex()
                    .gap(rem_px(12.0))
                    .p(rem_px(14.0))
                    .child(icon(AtlasIcon::Warning, 18.0, cx.theme().danger))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .line_height(rem_px(18.0))
                            .child(error.clone()),
                    );
                return sheet(title, t(text), true, window, cx)
                    .child(kit::group([reason.into_any_element()], cx));
            }
            Some(Ok(installed)) => Some(installed),
            None => None,
        };
        let text = match (self.uninstall, self.erase, self.order.desktop_shortcut) {
            (true, true, _) => "setup_uninstalled_all_text",
            (true, ..) => "setup_uninstalled_text",
            (_, _, true) => "setup_ready_desktop_text",
            _ => "setup_ready_text",
        };
        let refused = installed.is_some_and(|installed| installed.refused);
        sheet(title, t(text), true, window, cx)
            .children(refused.then(|| note(AtlasIcon::Info, t("setup_default_refused"), cx)))
    }

    /// Where one is, and the buttons.
    pub(super) fn footer(&self, position: f32, cx: &mut Context<Self>) -> Div {
        let ink = kit::ink(cx);
        let page = self.page();
        let asked = (Page::Look..=Page::Windows).contains(&page);
        let dots = self.track.iter().enumerate();
        let dots = dots.filter(|(_, page)| (Page::Look..=Page::Windows).contains(page));
        let dots = dots.map(|(at, _)| {
            let near = 1.0 - (at as f32 - position).abs().min(1.0);
            div()
                .h(rem_px(6.0))
                .w(rem_px(6.0 + 12.0 * near))
                .rounded_full()
                .bg(ink.fg.opacity(0.16 + 0.54 * near))
        });
        let failed = matches!(self.outcome, Some(Err(_)));
        let (main, other) = match page {
            Page::Welcome if self.uninstall => ("setup_uninstall", Some("overlay_cancel")),
            Page::Welcome if self.update() => ("setup_personalize", Some("setup_update_now")),
            Page::Welcome => ("setup_personalize", Some("setup_install_now")),
            Page::Windows if self.update() => ("setup_update", None),
            Page::Windows => ("setup_install", None),
            Page::Done if failed => ("transfers_retry", Some("sp_close")),
            Page::Done if self.uninstall => ("sp_close", None),
            Page::Done => ("setup_launch", Some("sp_close")),
            _ => ("getting_started_next", None),
        };
        let button = |id: &'static str, label: &str| {
            Button::new(id)
                .label(t(label))
                .h(rem_px(34.0))
                .min_w(rem_px(104.0))
                .px(rem_px(18.0))
        };
        let buttons = (page != Page::Working).then(|| {
            h_flex()
                .gap(rem_px(8.0))
                .when(asked, |row| {
                    row.child(
                        button("setup-back", "overlay_back")
                            .on_click(cx.listener(|setup, _, window, cx| setup.back(window, cx))),
                    )
                })
                .child(
                    button("setup-next", main)
                        .primary()
                        .on_click(cx.listener(|setup, _, window, cx| setup.forward(window, cx))),
                )
                .children(other.map(|label| {
                    button("setup-other", label).on_click(cx.listener(|setup, _, window, cx| {
                        if setup.page() == Page::Welcome && !setup.uninstall {
                            setup.work(window, cx);
                        } else {
                            window.remove_window();
                        }
                    }))
                }))
        });
        h_flex()
            .track_focus(&self.buttons)
            // Beside the buttons, a click leaves the keyboard where it is.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .h(rem_px(FOOTER))
            .px(rem_px(MARGIN))
            .child(
                h_flex()
                    .flex_1()
                    .gap(rem_px(7.0))
                    .when(asked, |row| row.children(dots)),
            )
            .children(buttons)
    }

    pub(super) fn set_look(
        &mut self,
        look: Appearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !has_two_looks(self.choices.theme()) {
            self.choices.set_theme(DEFAULT_THEME);
        }
        self.choices.settings.appearance = look;
        self.dress(window, cx);
    }

    pub(super) fn set_theme(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(look) = pinned_appearance(&name, self.dark()) {
            self.choices.settings.appearance = look;
        }
        self.choices.set_theme(&name);
        self.dress(window, cx);
    }

    pub(super) fn set_accent(
        &mut self,
        accent: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.choices.settings.accent_override = accent;
        self.dress(window, cx);
    }

    pub(super) fn set_icon(&mut self, id: &'static str, _: &mut Window, cx: &mut Context<Self>) {
        self.choices.settings.app_icon = id.to_string();
        cx.notify();
    }

    pub(super) fn set_icon_color(
        &mut self,
        color: Option<String>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.choices.settings.app_icon_color = color;
        cx.notify();
    }

    fn set_color(&mut self, color: u32, _: &mut Window, cx: &mut Context<Self>) {
        self.choices.set_color(color);
        cx.notify();
    }

    fn set_picture(&mut self, from: Picture, window: &mut Window, cx: &mut Context<Self>) {
        match from {
            Picture::None => self.choices.forget_picture(),
            Picture::File(path) => self.choices.photo = Some(path),
            Picture::Ask => {
                cx.spawn_in(window, async move |setup, cx| {
                    if let Some(picture) = personalize::ask_picture().await {
                        let _ = setup.update(cx, |setup, cx| {
                            setup.choices.photo = Some(picture);
                            cx.notify();
                        });
                    }
                })
                .detach();
            }
        }
        cx.notify();
    }

    /// The choices of the page: how many, how many to a row, and the one in use.
    pub(super) fn grid(&self, cx: &App) -> Option<(usize, usize, Option<usize>)> {
        let (theme, settings) = (self.choices.theme(), &self.choices.settings);
        match self.page() {
            Page::Look => {
                let at = personalize::look_position(theme, settings, cx);
                Some((personalize::LOOKS.len(), personalize::LOOKS.len(), Some(at)))
            }
            Page::Theme => {
                let names = personalize::theme_names(cx);
                let shown = theme_family(shown_theme(theme, self.dark()));
                let at = names.iter().position(|name| theme_family(name) == shown);
                Some((names.len(), THEME_COLUMNS, at))
            }
            Page::Icon => {
                let at = app_icon::position(&settings.app_icon);
                Some((app_icon::ICONS.len(), ICON_COLUMNS, Some(at)))
            }
            _ => None,
        }
    }

    /// Takes the choice at that place of the page. Returns whether there is one.
    pub(super) fn pick(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match self.page() {
            Page::Look => match personalize::LOOKS.get(at) {
                Some((look, _)) => self.set_look(*look, window, cx),
                None => return false,
            },
            Page::Theme => match personalize::theme_names(cx).into_iter().nth(at) {
                Some(name) => self.set_theme(name, window, cx),
                None => return false,
            },
            Page::Icon => match app_icon::ICONS.get(at) {
                Some(icon) => self.set_icon(icon.id, window, cx),
                None => return false,
            },
            _ => return false,
        }
        true
    }
}
