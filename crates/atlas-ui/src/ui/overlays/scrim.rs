//! Shared overlay scrim/backdrop builders for the bespoke modals.
#![allow(clippy::too_many_lines)] // reason: cohesive overlay kept whole

use crate::app::App;
use crate::input::action::Action;
use crate::ui::window_chrome::Caption;
use gpui::prelude::*;
use gpui::{
    deferred, px, AnyElement, Context, Div, Entity, FocusHandle, KeyDownEvent, MouseButton,
    SharedString, Stateful, Window,
};
use gpui_component::{v_flex, ActiveTheme as _};

impl App {
    /// Full-window backdrop + centered panel, closing via a fixed `Action` on
    /// backdrop click. `top` positions the panel near the top (fuzzy bars) vs center.
    #[allow(clippy::unused_self)] // method form for call-site symmetry with other overlay_* builders
    pub(crate) fn overlay_scrim(
        &mut self,
        view: Entity<Self>,
        close_action: Action,
        _focus: FocusHandle,
        panel: AnyElement,
        top: bool,
        _cx: &mut Context<Self>,
    ) -> AnyElement {
        let id: SharedString = match &close_action {
            Action::ClosePalette => "scrim-palette".into(),
            _ => "scrim-goto".into(),
        };
        // Search and command palettes sit above the workspace without recoloring it.
        let v = view.clone();
        let scrim = scrim_base(id, view, top, false)
            .on_mouse_down(MouseButton::Left, move |_ev, _w, cx| {
                let close = close_action.clone();
                v.update(cx, |this, cx| {
                    this.process_actions(vec![close]);
                    cx.notify();
                });
            })
            .child(panel);
        deferred(scrim).into_any_element()
    }

    /// Puts a [`crate::ui::kit::dialog`] on screen with its keys. Esc and a click outside
    /// `close` it, Enter runs `submit`.
    pub(crate) fn modal(
        &mut self,
        scrim: &'static str,
        panel: Stateful<Div>,
        close: fn(&mut Self),
        submit: fn(&mut Self, &mut Window, &mut Context<Self>),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let focus = self.overlay_focus(cx);
        let panel = self.dialog_keys(panel, move |this, _, _| close(this), submit, cx);
        let view = cx.entity();
        self.overlay_scrim_custom(scrim, view, close, focus, panel.into_any_element(), cx)
    }

    /// Esc and Enter for a dialog. A button reached with Tab answers to Enter by itself.
    pub(crate) fn dialog_keys(
        &mut self,
        panel: Stateful<Div>,
        close: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        submit: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let focus = self.overlay_focus(cx);
        panel.track_focus(&focus).capture_key_down(cx.listener(
            move |this, ev: &KeyDownEvent, window, cx| {
                match ev.keystroke.key.as_str() {
                    "escape" => close(this, window, cx),
                    "enter"
                        if this.any_text_input_focused(window, cx) || focus.is_focused(window) =>
                    {
                        submit(this, window, cx);
                    }
                    _ => return,
                }
                cx.stop_propagation();
                cx.notify();
            },
        ))
    }

    /// Variant whose close runs an arbitrary mutation (for overlays without a
    /// dedicated close `Action`, e.g. settings / batch rename).
    #[allow(clippy::unused_self)] // method form for call-site symmetry with other overlay_* builders
    pub(crate) fn overlay_scrim_custom(
        &mut self,
        id: &'static str,
        view: Entity<Self>,
        close: impl Fn(&mut Self) + 'static,
        _focus: FocusHandle,
        panel: AnyElement,
        _cx: &mut Context<Self>,
    ) -> AnyElement {
        let scrim = scrim_base(SharedString::from(id), view.clone(), false, true)
            .on_mouse_down(MouseButton::Left, move |_ev, _w, cx| {
                view.update(cx, |this, cx| {
                    close(this);
                    cx.notify();
                });
            })
            .child(panel);
        deferred(scrim).into_any_element()
    }
}

/// The backdrop that fills the window and places its child: nothing behind it reacts, but the
/// window can still be moved, minimized or closed. It outlives a dismissal just long enough to
/// fade away with whatever it holds.
fn scrim_base(id: SharedString, app: Entity<App>, top: bool, dim: bool) -> Stateful<Div> {
    v_flex()
        .id(id)
        .absolute()
        .inset_0()
        .size_full()
        .items_center()
        .occlude()
        .fade_out(crate::ui::kit::SHEET_EXIT)
        .map(|scrim| {
            if top {
                scrim.pt(px(48.))
            } else {
                scrim.justify_center()
            }
        })
        .when(dim, |scrim| scrim.child(dim_layer()))
        .child(Caption { app, strip: dim })
}

/// Tells the workspace apart from the dialog in front of it.
fn dim_layer() -> impl IntoElement {
    use gpui::AnimationExt as _;
    let veil = gpui::canvas(
        |_, _, _| {},
        |bounds, (), window, cx| {
            window.paint_quad(gpui::fill(bounds, cx.theme().overlay));
        },
    );
    // A canvas has no opacity of its own.
    let veil = gpui::div().absolute().inset_0().child(veil.size_full());
    veil.with_animation(
        "dim",
        crate::ui::motion::animation(160),
        gpui::Styled::opacity,
    )
}
