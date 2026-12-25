//! The left of the installer: Atlas as it will be, in one scene that stays from the first page
//! to the last and answers every choice.

use super::engine::Stage;
use super::{Page, Setup};
use crate::app::theme::shown_theme;
use crate::app_icon;
use crate::ui::overlays::mini_window::{mini_window, Look};
use crate::ui::{kit, personalize, rem_px};
use atlas_model::settings::ViewMode;
use gpui::prelude::*;
use gpui::{
    div, hsla, linear_color_stop, linear_gradient, px, BoxShadow, Context, Div, FontWeight, Pixels,
    SharedString, Stateful, Window,
};
use gpui_component::{floating_shadow, h_flex, ActiveTheme as _};
use std::time::Duration;

/// The miniature of the window. Everything else is placed from its corners.
const ATLAS: (f32, f32) = (284.0, 184.6);
/// The icon stands on the lower right corner, larger while it is what is asked.
const ICON: f32 = 104.0;
const ICON_ASKED: f32 = 136.0;
const ICON_ALONE: f32 = 128.0;
const PILL: f32 = 40.0;
/// One look gives way to the next.
const BLEND: Duration = Duration::from_millis(180);

fn mix(from: f32, to: f32, share: f32) -> f32 {
    from + (to - from) * share
}

/// The accent as light on a wall, strongest in the corner the window buttons are not in.
pub(super) fn backdrop(cx: &gpui::App) -> Div {
    let ink = kit::ink(cx);
    let light = |turn: f32, lightness: f32, alpha: f32| {
        let hue = ink.accent.hue.into_positive_degrees() / 360.0 + turn;
        let saturation = ink.accent.saturation.min(0.85);
        hsla(hue.rem_euclid(1.0), saturation, lightness, alpha)
    };
    let (near, far) = if ink.dark {
        (light(0.0, 0.40, 0.55), light(0.07, 0.22, 0.25))
    } else {
        (light(0.0, 0.70, 0.60), light(0.07, 0.86, 0.45))
    };
    div().absolute().inset_0().bg(linear_gradient(
        150.0,
        linear_color_stop(near, 0.0),
        linear_color_stop(far, 1.0),
    ))
}

impl Setup {
    pub(super) fn scene(
        &self,
        width: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (page, still) = (self.page(), self.still());
        let removed = self.uninstall && page == Page::Done && !matches!(self.outcome, Some(Err(_)));
        let alone = page == Page::Working || self.uninstall;
        let mut glide =
            |key: &'static str, target: f32| kit::glide(key, target, kit::SHEET, still, window, cx);
        // 1 with the window there, 0 when the icon is alone.
        let open = glide("scene-open", if alone { 0.0 } else { 1.0 });
        let edge = match page {
            _ if alone => ICON_ALONE,
            Page::Icon => ICON_ASKED,
            _ => ICON,
        };
        let shown_edge = glide("scene-icon", edge);
        let face = glide("scene-face", if page == Page::Profile { 1.0 } else { 0.0 });
        let present = glide("scene-present", if removed { 0.0 } else { 1.0 });
        let entrance = kit::appear("scene", kit::SHEET, still, window, cx);
        let there = open.clamp(0.0, 1.0);

        let choices = &self.choices;
        let theme = shown_theme(choices.theme(), self.dark());
        let look = Look::of(theme, personalize::accent(&choices.settings), cx);
        let dark = kit::ink(cx).dark;
        // A look has a name of its own, so that the last one can fade over it.
        let accent = choices.settings.accent_override.as_deref().unwrap_or("own");
        let atlas = div()
            .id(SharedString::from(format!("{theme} {accent} {dark}")))
            .fade_out(BLEND)
            .absolute()
            .inset_0()
            .child(mini_window(look, &ViewMode::Grid, ATLAS.0).shadow(floating_shadow(dark)));

        let color = app_icon::color(&choices.settings, cx.theme().accent);
        let icon_id = choices.settings.app_icon.clone();
        let icon_name = format!("icon {icon_id} {:?}", color.map(kit::hex));
        let pop = kit::appear(
            SharedString::from(icon_name.clone()),
            kit::SHEET,
            still,
            window,
            cx,
        );
        let left = mix((ATLAS.0 - edge) / 2.0, ATLAS.0 - edge + 14.0, open);
        let top = mix((ATLAS.1 - edge) / 2.0 - 12.0, ATLAS.1 - edge * 0.62, open);
        let icon = div()
            .absolute()
            .left(rem_px(left))
            .top(rem_px(top))
            .size(rem_px(edge))
            .opacity(mix(0.3, 1.0, present))
            .scale(shown_edge / edge * mix(0.86, 1.0, entrance.min(pop)))
            // What it stands on: a shadow flat on the ground, under a picture of any shape.
            .child(
                div()
                    .absolute()
                    .left(rem_px(edge * 0.2))
                    .bottom(rem_px(edge * 0.14))
                    .w(rem_px(edge * 0.6))
                    .h(rem_px(edge * 0.04))
                    .rounded_full()
                    .shadow(vec![BoxShadow::new(
                        px(0.0),
                        px(edge * 0.07),
                        hsla(0.0, 0.0, 0.0, if dark { 0.6 } else { 0.3 }),
                    )
                    .blur_radius(px(edge * 0.09))]),
            )
            .child(
                div()
                    .id(SharedString::from(icon_name))
                    .fade_out(BLEND)
                    .child(app_icon::picture(&icon_id, color, edge, window, cx)),
            );

        let name = self.choices.shown_name();
        let face_edge = 26.0;
        let avatar = personalize::avatar(
            &name,
            choices.color().map(kit::rgb),
            choices.picture(),
            face_edge,
            window,
            cx,
        );
        let mut paper = cx.theme().popover;
        paper.alpha = 1.0;
        let pill = h_flex()
            .absolute()
            .left(rem_px(mix(-14.0, -6.0, face)))
            .top(rem_px(ATLAS.1 - PILL * 0.55))
            .h(rem_px(PILL))
            .max_w(rem_px(170.0))
            .pl(rem_px(7.0))
            .pr(rem_px(16.0))
            .gap(rem_px(9.0))
            .rounded_full()
            .bg(paper)
            .shadow(floating_shadow(dark))
            .opacity(there)
            .scale(mix(0.9, 1.0, open) * mix(1.0, 1.1, face))
            .child(avatar)
            .child(
                div()
                    .min_w(px(0.0))
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .child(name),
            );

        let working = page == Page::Working;
        let share = match self.stage {
            Some(Stage::Copying(share)) => Some(share),
            // What follows the copy is short.
            Some(Stage::Registering) if !self.uninstall => Some(1.0),
            _ => None,
        };
        let progress = working.then(|| {
            div()
                .id("scene-progress")
                .fade_out(BLEND)
                .absolute()
                .left(rem_px((ATLAS.0 - 168.0) / 2.0))
                .top(rem_px(ATLAS.1 / 2.0 + 72.0))
                .w(rem_px(168.0))
                // It comes once the window has made way.
                .opacity(1.0 - there)
                .child(kit::progress(
                    "scene-progress-bar",
                    share,
                    still,
                    window,
                    cx,
                ))
        });

        div()
            .id("scene")
            // The pages say it all in words.
            .aria_hidden()
            .absolute()
            .left_0()
            .top_0()
            .h_full()
            .w(width)
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .relative()
                    // The icon and the name hang below the window: the whole is centred.
                    .top(rem_px(mix(0.0, -16.0, open)))
                    .w(rem_px(ATLAS.0))
                    .h(rem_px(ATLAS.1))
                    .opacity(entrance.clamp(0.0, 1.0))
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .opacity(there)
                            .scale(mix(0.86, 1.0, open) * mix(0.94, 1.0, entrance))
                            .child(atlas),
                    )
                    .child(pill)
                    .child(icon)
                    .children(progress),
            )
    }
}
