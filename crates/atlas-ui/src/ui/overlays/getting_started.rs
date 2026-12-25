//! First-run welcome: a sheet over the real window, one idea per step. Every choice
//! applies at once to the window behind it, and none of them is mandatory.

use super::mini_window::{mini_card, mini_window, Look};
use crate::app::App;
use crate::app_icon;
use crate::input::action::Action;
use crate::ui::personalize::{self, heading, HUES, LOOKS};
use crate::ui::{kit, rem_px};
use atlas_model::profiles::ProfileColorFeature;
use atlas_model::settings::{Appearance, ViewMode};
use gpui::prelude::*;
use gpui::{
    div, px, AnyElement, ColorExt as _, Context, Div, Entity, FocusHandle, Focusable as _,
    KeyDownEvent, Window,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::InputState;
use gpui_component::{h_flex, v_flex};
use std::rc::Rc;

const WIDTH: f32 = 640.0;
/// What the first profile is called until someone names it: it says nothing to anyone.
const FACTORY_PROFILE: &str = "Default";
pub(crate) const SETUP_PROFILE_STEP: usize = 1;
const LOOK_STEP: usize = 2;
const ICON_STEP: usize = 3;
const VIEW_STEP: usize = 4;
const READY_STEP: usize = 5;

/// The position of a choice is its digit key.
const VIEWS: [(ViewMode, &str); 4] = [
    (ViewMode::Grid, "view_grid"),
    (ViewMode::Details, "view_details"),
    (ViewMode::Miller, "view_columns"),
    (ViewMode::List, "view_list"),
];

/// How much of its full width the sheet has in this window: its pictures shrink with it.
fn fit(window: &Window) -> f32 {
    let room = window.viewport_size().width - px(32.0);
    (room / rem_px(WIDTH).to_pixels(window.rem_size())).min(1.0)
}

/// Opening and closing pages: a picture, then the words.
fn cover(art: impl IntoElement, title: &str, text: &str, cx: &gpui::App) -> Div {
    v_flex()
        .w_full()
        .min_h(gpui::relative(1.0))
        .items_center()
        .justify_center()
        .py(rem_px(16.0))
        .gap(rem_px(28.0))
        .child(art)
        .child(heading(title, text, cx))
}

/// The pages between: the words on top, the choice in the middle of what is left.
fn question(choice: impl IntoElement, title: &str, text: &str, cx: &gpui::App) -> Div {
    v_flex()
        .w_full()
        .min_h(gpui::relative(1.0))
        .items_center()
        .pt(rem_px(28.0))
        .pb(rem_px(8.0))
        .gap(rem_px(16.0))
        .child(heading(title, text, cx))
        .child(
            v_flex()
                .flex_1()
                .items_center()
                .justify_center()
                .child(choice),
        )
}

impl App {
    pub(crate) fn render_getting_started(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let step = self.state.overlay.getting_started_step.min(READY_STEP);
        let instant = self.still();
        let position = kit::glide(
            "getting-started-step",
            step as f32,
            kit::GLIDE,
            instant,
            window,
            cx,
        );
        let mut pages = div().relative().flex_1().w_full().overflow_hidden();
        for page in 0..=READY_STEP {
            let away = page as f32 - position;
            // The page on its way in takes the keyboard before it shows.
            if away.abs() < 0.999 || page == step {
                pages = pages.child(
                    kit::scroll_area(("setup-page", page), window, cx)
                        .absolute()
                        .top_0()
                        .left(gpui::relative(away))
                        .size_full()
                        .opacity(1.0 - away.abs())
                        .child(self.setup_page(page, window, cx)),
                );
            }
        }
        let focus = self.overlay_focus(cx);
        let sheet = kit::dialog("getting-started", WIDTH, instant, window, cx)
            .role(gpui::Role::Dialog)
            .aria_modal(true)
            .aria_label(rust_i18n::t!("cmd_sys_getting_started_title").to_string())
            .h(rem_px(528.0))
            .p_0()
            .gap_0()
            .track_focus(&focus)
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if this.setup_key(ev, window, cx) {
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .child(pages)
            .child(self.setup_footer(step, position, kit::narrow(window), cx));

        let view = cx.entity();
        self.overlay_scrim_custom(
            "scrim-getting-started",
            view,
            |_| {},
            focus,
            sheet.into_any_element(),
            cx,
        )
    }

    fn setup_page(&mut self, page: usize, window: &mut Window, cx: &mut Context<Self>) -> Div {
        match page {
            0 => cover(
                app_icon::logo(&self.state.settings, 128.0, window, cx),
                "welcome_title",
                "welcome_text",
                cx,
            ),
            SETUP_PROFILE_STEP => question(
                self.setup_profile(window, cx),
                "welcome_profile_title",
                "welcome_profile_text",
                cx,
            ),
            LOOK_STEP => question(
                self.setup_look(fit(window), cx),
                "welcome_look_title",
                "welcome_look_text",
                cx,
            ),
            ICON_STEP => question(
                self.setup_icon(window, cx),
                "welcome_icon_title",
                "welcome_icon_text",
                cx,
            ),
            VIEW_STEP => question(
                self.setup_view(126.0 * fit(window), cx),
                "welcome_view_title",
                "welcome_view_text",
                cx,
            ),
            _ => cover(
                mini_window(Look::current(cx), &self.setup_view_mode(), 232.0)
                    .shadow(kit::card_shadow(kit::ink(cx).dark)),
                "welcome_ready_title",
                "welcome_ready_text",
                cx,
            ),
        }
    }

    fn setup_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let input = self.getting_started_profile_input(window, cx);
        let color = self.setup_profile_color();
        let name = self.setup_profile_name(cx);
        let (_, _, picture) = self.profile_face(self.state.profiles.active_idx);
        let covered = picture.is_some();
        let pictures = personalize::picture_choices(covered, window, cx);
        let pick_color = cx.processor(|this, color, _, cx| {
            this.set_profile_color(color);
            cx.notify();
        });
        let pick_picture = cx.processor(|this, from, _, cx| this.change_profile_picture(from, cx));
        let face = personalize::avatar(&name, Some(kit::rgb(color)), picture, 88.0, window, cx);
        v_flex()
            .items_center()
            .child(face)
            .child(
                personalize::picture_buttons(pictures, None, Rc::new(pick_picture), cx)
                    .mt(rem_px(12.0)),
            )
            .child(
                div()
                    .mt(rem_px(24.0))
                    .w(rem_px(260.0))
                    .child(crate::ui::text_input::bordered(&input)),
            )
            .child(
                personalize::profile_colors(Some(color), Rc::new(pick_color), cx)
                    .mt(rem_px(16.0))
                    // A picture leaves nothing of the colour to be seen.
                    .when(covered, |colors| colors.invisible()),
            )
    }

    /// Light or dark, the theme, the accent; `fit` is how much of their full size they have.
    fn setup_look(&self, fit: f32, cx: &mut Context<Self>) -> Div {
        let theme = &self.state.profiles.active().theme;
        let settings = &self.state.settings;
        let pick_look = cx.processor(|this, appearance, _, cx| {
            this.setup_set_look(appearance, cx);
        });
        let pick_theme = cx.processor(|this, theme, _, cx| {
            this.process_actions([Action::SetTheme(theme)]);
            this.notify_all_panes(cx);
            cx.notify();
        });
        let pick_accent = cx.processor(|this, accent, _, cx| {
            this.state.settings.accent_override = accent;
            this.theme_dirty = true;
            this.save();
            this.notify_all_panes(cx);
            cx.notify();
        });
        let looks = personalize::looks(theme, settings, 112.0 * fit, Rc::new(pick_look), cx);
        let themes = personalize::themes(theme, settings, 72.0 * fit, 5, Rc::new(pick_theme), cx);
        v_flex()
            .items_center()
            .gap(rem_px(16.0))
            .child(looks)
            .child(themes)
            .child(personalize::accents(
                theme,
                settings,
                Rc::new(pick_accent),
                cx,
            ))
    }

    fn setup_icon(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let settings = &self.state.settings;
        let pick_icon = cx.processor(|this, id: &str, _, cx| this.setup_set_icon(id, cx));
        let pick_color = cx.processor(|this, color, _, cx| {
            this.state.settings.app_icon_color = color;
            this.setup_icon_changed(cx);
        });
        let icons = personalize::icons(settings, 64.0, Some(4), Rc::new(pick_icon), window, cx);
        let colors = personalize::icon_colors(settings, Rc::new(pick_color), cx);
        // Its place is kept, so that nothing moves from one icon to the next.
        let colored = app_icon::takes_color(&settings.app_icon);
        v_flex()
            .items_center()
            .gap(rem_px(20.0))
            .child(icons)
            .child(colors.when(!colored, |colors| colors.invisible()))
    }

    fn setup_set_icon(&mut self, id: &str, cx: &mut Context<Self>) {
        self.state.settings.app_icon = id.into();
        self.setup_icon_changed(cx);
    }

    fn setup_icon_changed(&mut self, cx: &mut Context<Self>) {
        self.theme_dirty = true;
        self.save();
        cx.notify();
    }

    fn setup_view(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let look = Look::current(cx);
        let current = self.setup_choice(cx);
        let cards = VIEWS.map(|(mode, label)| {
            let art = mini_card(look, &mode, width, width * 0.86);
            (art, rust_i18n::t!(label).to_string().into())
        });
        let pick = cx.processor(|this, index, _, cx| {
            this.setup_pick(index, cx);
            cx.notify();
        });
        let chosen = Some(current);
        personalize::pictures(
            "view",
            cards.into(),
            13.0,
            chosen,
            VIEWS.len(),
            Rc::new(pick),
            cx,
        )
        .gap(rem_px(10.0))
    }

    fn setup_footer(
        &self,
        step: usize,
        position: f32,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let ink = kit::ink(cx);
        let dots = || {
            let dots = (0..=READY_STEP).map(|page| {
                let near = 1.0 - (page as f32 - position).abs().min(1.0);
                div()
                    .size(rem_px(6.0))
                    .rounded_full()
                    .bg(ink.fg.opacity(0.16 + 0.54 * near))
            });
            let row = h_flex().justify_center().gap(rem_px(8.0));
            row.children(dots)
        };
        let ready = step == READY_STEP;
        h_flex()
            .relative()
            .flex_none()
            .h(rem_px(68.0))
            .px(rem_px(20.0))
            .gap(rem_px(8.0))
            .when(!narrow, |bar| bar.child(dots().absolute().inset_0()))
            .when(step > 0, |bar| {
                bar.child(
                    Button::new("setup-back")
                        .label(rust_i18n::t!("overlay_back").to_string())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.setup_go(step - 1, window, cx);
                            cx.notify();
                        })),
                )
            })
            // Between the buttons, where they leave the middle no room.
            .child(div().flex_1().when(narrow, |space| space.child(dots())))
            .child(if ready {
                Button::new("setup-guide")
                    .label(rust_i18n::t!("welcome_guide").to_string())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.finish_setup(true, cx);
                        cx.notify();
                    }))
            } else {
                Button::new("setup-skip")
                    .ghost()
                    .label(rust_i18n::t!("getting_started_secondary").to_string())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.finish_setup(false, cx);
                        cx.notify();
                    }))
            })
            .child(
                Button::new("setup-next")
                    .primary()
                    .label(if ready {
                        rust_i18n::t!("welcome_start").to_string()
                    } else {
                        rust_i18n::t!("getting_started_next").to_string()
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if ready {
                            this.finish_setup(false, cx);
                        } else {
                            this.setup_go(step + 1, window, cx);
                        }
                        cx.notify();
                    })),
            )
    }

    /// Keyboard of the sheet. Returns whether the key was consumed.
    fn setup_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let keys = &ev.keystroke;
        if keys.modifiers.control || keys.modifiers.alt || keys.modifiers.platform {
            return false;
        }
        let step = self.state.overlay.getting_started_step;
        let typing = step == SETUP_PROFILE_STEP;
        // Enter belongs to a button reached with Tab.
        let on_button =
            !self.any_text_input_focused(window, cx) && !self.overlay_focus(cx).is_focused(window);
        let choices = match step {
            LOOK_STEP => LOOKS.len(),
            ICON_STEP => app_icon::ICONS.len(),
            VIEW_STEP => VIEWS.len(),
            _ => 0,
        };
        match keys.key.as_str() {
            "escape" => self.finish_setup(false, cx),
            // The arrows, to the colour or the picture it is on.
            "enter" | "left" | "right" | "up" | "down" if on_button => return false,
            "enter" if step >= READY_STEP => self.finish_setup(false, cx),
            "enter" => self.setup_go(step + 1, window, cx),
            "right" if !typing => self.setup_go(step + 1, window, cx),
            "left" if !typing => self.setup_go(step.saturating_sub(1), window, cx),
            "down" if choices > 0 => self.setup_pick((self.setup_choice(cx) + 1) % choices, cx),
            "up" if choices > 0 => {
                self.setup_pick((self.setup_choice(cx) + choices - 1) % choices, cx);
            }
            digit if choices > 0 => match digit.parse::<usize>() {
                Ok(digit @ 1..) => self.setup_pick(digit - 1, cx),
                _ => return false,
            },
            _ => return false,
        }
        true
    }

    /// Move to `target`, keeping the name and colour shown when leaving the profile.
    fn setup_go(&mut self, target: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.overlay.getting_started_step == SETUP_PROFILE_STEP {
            self.submit_getting_started_profile(cx);
        }
        self.state.overlay.getting_started_step = target.min(READY_STEP);
        // The control that had the keyboard may leave with its page.
        window.focus(&self.overlay_focus(cx), cx);
    }

    /// Leave the welcome; `tour` opens the guide in its place.
    fn finish_setup(&mut self, tour: bool, cx: &mut Context<Self>) {
        if self.state.overlay.getting_started_step == SETUP_PROFILE_STEP {
            self.submit_getting_started_profile(cx);
        }
        self.process_actions([Action::CloseGettingStarted]);
        if tour {
            self.process_actions([Action::OpenGuide(0)]);
        }
    }

    /// The first profile comes with an English name.
    pub(crate) fn name_factory_profile(&mut self) {
        let mut profiles = self.state.profiles.profiles.iter();
        if let Some(index) = profiles.position(|profile| profile.name == FACTORY_PROFILE) {
            let name = rust_i18n::t!("getting_started_profile_placeholder");
            self.rename_profile(index, name);
        }
    }

    pub(crate) fn close_getting_started(&mut self) {
        // The page that asks for a name may have been skipped.
        self.name_factory_profile();
        self.state.overlay.show_getting_started = false;
        self.getting_started_profile_input = None;
        if !self.state.settings.getting_started_seen {
            self.state.settings.getting_started_seen = true;
            atlas_core::util::config::save_settings(&self.state.settings);
        }
    }

    /// Which of the open step's choices is the current one.
    fn setup_choice(&self, cx: &gpui::App) -> usize {
        let settings = &self.state.settings;
        match self.state.overlay.getting_started_step {
            VIEW_STEP => {
                let mode = self.setup_view_mode();
                let current = VIEWS.iter().position(|(view, _)| *view == mode);
                current.unwrap_or(VIEWS.len())
            }
            ICON_STEP => app_icon::position(&settings.app_icon),
            _ => personalize::look_position(&self.state.profiles.active().theme, settings, cx),
        }
    }

    /// Apply the `ix`th choice of the open step to the window behind.
    fn setup_pick(&mut self, ix: usize, cx: &mut Context<Self>) {
        match self.state.overlay.getting_started_step {
            LOOK_STEP => {
                if let Some((appearance, _)) = LOOKS.get(ix) {
                    self.setup_set_look(*appearance, cx);
                }
                return;
            }
            ICON_STEP => {
                if let Some(icon) = app_icon::ICONS.get(ix) {
                    self.setup_set_icon(icon.id, cx);
                }
                return;
            }
            VIEW_STEP => {
                let Some((mode, _)) = VIEWS.get(ix) else {
                    return;
                };
                if self.setup_view_mode() != *mode {
                    self.process_actions([Action::SetViewMode(mode.clone())]);
                }
            }
            _ => return,
        }
        self.notify_all_panes(cx);
    }

    fn setup_set_look(&mut self, appearance: Appearance, cx: &mut Context<Self>) {
        self.process_actions([Action::SetAppearance(appearance)]);
        self.notify_all_panes(cx);
        cx.notify();
    }

    fn setup_view_mode(&self) -> ViewMode {
        self.state.active_tab_data().map_or_else(
            || self.state.settings.view_mode.clone(),
            |tab| tab.view_mode.clone(),
        )
    }

    fn setup_profile_color(&self) -> u32 {
        self.state
            .profiles
            .active()
            .scoped::<ProfileColorFeature>()
            .unwrap_or(HUES[0].0)
    }

    fn submit_getting_started_profile(&mut self, cx: &mut Context<Self>) {
        self.set_profile_color(self.setup_profile_color());
        let name = self.setup_profile_name(cx);
        if name != self.state.profiles.active().name {
            self.rename_active_profile(name);
        }
    }

    /// Name being typed, or the active profile's.
    fn setup_profile_name(&self, cx: &gpui::App) -> String {
        self.getting_started_profile_input
            .as_ref()
            .map(|input| input.read(cx).value().trim().to_string())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| self.state.profiles.active().name.clone())
    }

    fn getting_started_profile_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some(input) = &self.getting_started_profile_input {
            return input.clone();
        }
        let suggested = rust_i18n::t!("getting_started_profile_placeholder").to_string();
        // Offer a real name, ready to type over.
        let name = match self.state.profiles.active().name.as_str() {
            FACTORY_PROFILE => suggested.clone(),
            name => name.to_string(),
        };
        let input = crate::ui::text_input::single_line_selected(window, cx, suggested, name);
        // The avatar follows the name as it is typed.
        cx.observe(&input, |_, _, cx| cx.notify()).detach();
        self.getting_started_profile_input = Some(input.clone());
        input
    }

    pub(crate) fn getting_started_profile_focus(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> FocusHandle {
        self.getting_started_profile_input(window, cx)
            .read(cx)
            .focus_handle(cx)
    }
}
