//! Notifications: one card per message, the newest on top, under the window's toolbars.

use super::activity::Activity;
use crate::app::App;
use crate::ui::icons::{icon, AtlasIcon};
use crate::ui::{kit, rem_px};
use atlas_model::overlay::{Toast, ToastKind};
use gpui::prelude::*;
use gpui::ColorExt as _;
use gpui::{
    canvas, div, point, px, size, AnyElement, AvailableSpace, Context, Entity, FontWeight, Pixels,
    SharedString, Window,
};
use gpui_component::{h_flex, v_flex, ActiveTheme as _};
use std::time::Instant;

const WIDTH: f32 = 330.0;
const GAP: f32 = 8.0;
/// Below the two rows that head a pane, on the line where its files begin.
const TOP: f32 = crate::ui::dock::GUTTER + 2.0 * kit::TOOLBAR_HEIGHT + 6.0;
/// The close button rides on the card's corner.
const CLOSE: f32 = 20.0;
const CLOSE_OVERHANG: f32 = 7.0;
/// "Clear all" is worth a button from this many messages on.
const MANY: usize = 3;
const CLEAR_HEIGHT: f32 = 26.0;

pub(super) fn render_toasts(
    app: &Entity<App>,
    instant: bool,
    window: &mut Window,
    cx: &mut Context<Activity>,
) -> Option<AnyElement> {
    let toasts = app.read(cx).state.overlay.op_errors.clone();
    if toasts.is_empty() {
        return None;
    }
    let zoom = f32::from(window.rem_size()) / crate::ui::BASE_PX;
    let many = toasts.len() >= MANY;
    let mut cards: Vec<(u64, AnyElement)> = Vec::new();
    for toast in &toasts {
        cards.push((toast.id, toast_card(toast, app, instant, window, cx)));
    }
    let first = if many { CLEAR_HEIGHT + GAP } else { 0.0 } - CLOSE_OVERHANG;
    let stack = canvas(
        move |bounds, window, cx| {
            let room = size(bounds.size.width.into(), AvailableSpace::MinContent);
            let heights: Vec<f32> = cards
                .iter_mut()
                .map(|(_, card)| f32::from(card.layout_as_root(room, window, cx).height))
                .collect();
            let gap = (GAP - CLOSE_OVERHANG) * zoom;
            // The newest is drawn last, over those it pushes down.
            for (index, (id, card)) in cards.iter_mut().enumerate() {
                let above: f32 = heights[index + 1..].iter().map(|height| height + gap).sum();
                let y = kit::glide(
                    ("toast-y", *id),
                    first * zoom + above,
                    kit::GLIDE,
                    instant,
                    window,
                    cx,
                );
                card.prepaint_at(bounds.origin + point(px(0.0), px(y)), window, cx);
            }
            cards
        },
        |_, cards, window, cx| {
            for (_, mut card) in cards {
                card.paint(window, cx);
            }
        },
    )
    .size_full();
    let clear = many.then(|| {
        let app = app.clone();
        let ink = kit::ink(cx);
        let shown = kit::appear("toasts-clear", kit::GLIDE, instant, window, cx);
        kit::floating(
            div().id("toasts-clear").absolute().top_0().right_0(),
            CLEAR_HEIGHT / 2.0,
            cx,
        )
        .flex()
        .items_center()
        .h(rem_px(CLEAR_HEIGHT))
        .px(rem_px(12.0))
        .text_size(rem_px(12.0))
        .font_weight(FontWeight::MEDIUM)
        .occlude()
        .opacity(shown.clamp(0.0, 1.0))
        .fade_out(kit::SHEET_EXIT)
        .hover(move |button| button.text_color(ink.accent))
        .on_click(move |_, _, cx| {
            app.update(cx, |app, cx| {
                app.state.overlay.op_errors.clear();
                cx.notify();
            });
        })
        .child(rust_i18n::t!("overlay_close_all").into_owned())
    });
    let width = rem_px(WIDTH + CLOSE_OVERHANG).to_pixels(window.rem_size());
    Some(
        div()
            .absolute()
            .top(rem_px(TOP))
            .bottom_0()
            .right(rem_px(24.0))
            .w(width.min(window.viewport_size().width - px(48.0)))
            .child(stack)
            .children(clear)
            .into_any_element(),
    )
}

fn toast_card(
    toast: &Toast,
    app: &Entity<App>,
    instant: bool,
    window: &mut Window,
    cx: &mut Context<Activity>,
) -> AnyElement {
    let id = toast.id;
    let ink = kit::ink(cx);
    let theme = cx.theme();
    let (glyph, tint) = match toast.kind {
        ToastKind::Error => (AtlasIcon::Warning, theme.danger),
        ToastKind::Info => (AtlasIcon::Info, ink.accent),
    };
    let entered = kit::appear(("toast-in", id), kit::SHEET, instant, window, cx);
    let (title, rest) = headline(&toast.message);
    let dismiss = {
        let app = app.clone();
        move |cx: &mut gpui::App| {
            app.update(cx, |app, cx| {
                let toasts = &mut app.state.overlay.op_errors;
                toasts.retain(|toast| toast.id != id);
                // The card under the pointer is gone: nothing else would let them go.
                for toast in toasts {
                    toast.hold(false, Instant::now());
                }
                cx.notify();
            });
        }
    };
    let link = toast.link.clone().map(|(label, url)| {
        let dismiss = dismiss.clone();
        div()
            .id("link")
            .self_start()
            .mt(rem_px(6.0))
            .text_size(rem_px(12.0))
            .line_height(rem_px(16.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(ink.accent)
            .hover(move |link| link.text_color(ink.accent.opacity(0.7)))
            .on_click(move |_, _, cx| {
                cx.open_url(&url);
                dismiss(cx);
            })
            .child(label)
    });
    let card = kit::floating(h_flex(), kit::CARD_RADIUS, cx)
        .items_start()
        .gap(rem_px(10.0))
        .px(rem_px(14.0))
        .py(rem_px(12.0))
        .child(icon(glyph, 18.0, tint))
        .child(
            v_flex()
                .flex_1()
                .min_w(px(0.0))
                .child(
                    div()
                        .text_size(rem_px(13.0))
                        .line_height(rem_px(18.0))
                        .font_weight(FontWeight::MEDIUM)
                        .line_clamp(3)
                        .text_ellipsis()
                        .child(title.to_string()),
                )
                .when(!rest.is_empty(), |text| {
                    text.child(
                        div()
                            .mt(rem_px(2.0))
                            .text_size(rem_px(12.0))
                            .line_height(rem_px(16.0))
                            .text_color(ink.muted)
                            .line_clamp(3)
                            .text_ellipsis()
                            .child(rest.to_string()),
                    )
                })
                .children(link),
        );
    let hovered = SharedString::from(format!("toast-{id}"));
    let close = kit::floating(div().id("close"), CLOSE / 2.0, cx)
        .absolute()
        .top_0()
        .left_0()
        .size(rem_px(CLOSE))
        .flex()
        .items_center()
        .justify_center()
        .invisible()
        .group_hover(hovered.clone(), |close| close.visible())
        .on_click(move |_, _, cx| dismiss(cx))
        .child(icon(AtlasIcon::X, 10.0, ink.muted));
    let app = app.clone();
    let slide = rem_px(64.0 * (1.0 - entered)).to_pixels(window.rem_size());
    div()
        .id(hovered.clone())
        .group(hovered)
        .relative()
        .w_full()
        .pl(rem_px(CLOSE_OVERHANG))
        .pt(rem_px(CLOSE_OVERHANG))
        .occlude()
        .opacity(entered.clamp(0.0, 1.0))
        .paint_offset(point(slide, Pixels::ZERO))
        .fade_out(kit::SHEET_EXIT)
        // They all wait, or the others would slide away from under the pointer.
        .on_hover(move |held, _, cx| {
            app.update(cx, |app, _| {
                for toast in &mut app.state.overlay.op_errors {
                    toast.hold(*held, Instant::now());
                }
            });
            crate::ui_wake::wake();
        })
        .child(card)
        .child(close)
        .into_any_element()
}

/// The first sentence or line of a message, and what follows it. A full stop inside
/// quotation marks belongs to a name.
fn headline(message: &str) -> (&str, &str) {
    let message = message.trim();
    let mut quoted = false;
    let end = message.char_indices().find_map(|(at, letter)| {
        match letter {
            '«' | '“' => quoted = true,
            '»' | '”' => quoted = false,
            _ => {}
        }
        let stop = letter == '.' && !quoted && message[at + 1..].starts_with(' ');
        (stop || letter == '\n').then_some(at)
    });
    let (title, rest) = message.split_at(end.unwrap_or(message.len()));
    (
        title.strip_suffix('.').unwrap_or(title),
        rest.trim_start_matches(['.', ' ', '\n']),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn the_first_sentence_is_the_title() {
        assert_eq!(headline("Copie terminée."), ("Copie terminée", ""));
        assert_eq!(headline("Atlas 1.2 est prêt"), ("Atlas 1.2 est prêt", ""));
        assert_eq!(
            headline("Supprimé des favoris. Le dossier reste à sa place."),
            ("Supprimé des favoris", "Le dossier reste à sa place.")
        );
        assert_eq!(
            headline("« M. Dupont.pdf » est verrouillé\nRéessayez."),
            ("« M. Dupont.pdf » est verrouillé", "Réessayez.")
        );
    }

    #[test]
    fn a_message_waits_for_the_pointer() {
        let mut toast = Toast::new("Copié".into(), ToastKind::Info);
        let late = Instant::now() + Duration::from_secs(60);
        assert!(!toast.alive(late));
        toast.hold(true, late);
        assert!(toast.alive(late));
        toast.hold(false, late);
        assert!(toast.alive(late + Duration::from_secs(1)));
        assert!(!toast.alive(late + Duration::from_secs(3)));
    }
}
