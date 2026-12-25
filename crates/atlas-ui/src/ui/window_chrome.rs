//! Windows' own window controls and a native caption area behind the top row.
//! This layer floats over the shell and never changes the workspace's insets.

use crate::app::App;
use crate::ui::dock::GUTTER;
use crate::ui::icons::AtlasIcon;
use crate::ui::kit::{self, ROW_RADIUS, TOOLBAR_HEIGHT, TOOL_SIZE};
use crate::ui::motion::MotionFeedbackExt as _;
use crate::ui::rem_px;
use gpui::prelude::*;
use gpui::ColorExt as _;
use gpui::{
    div, px, svg, AnyElement, Bounds, Entity, MouseButton, Pixels, Window, WindowControlArea,
};
use gpui_component::{ActiveTheme as _, InteractiveElementExt};

const CONTROL_GLYPH: f32 = 12.0;
/// Between two buttons, and beside the last one: those of the toolbars.
const CONTROL_GAP: f32 = 4.0;
const CONTROL_SIDE: f32 = 10.0;
/// Before the first one, with the margin of the row it is on: see [`divider`].
const CONTROL_LEAD: f32 = 6.0;
/// Width of the three buttons on their card, then from the edge of the window, at 100 % zoom.
const CONTROLS_ON_CARD: f32 = CONTROL_LEAD + 3.0 * TOOL_SIZE + 2.0 * CONTROL_GAP + CONTROL_SIDE;
pub(crate) const CONTROLS_WIDTH: f32 = CONTROLS_ON_CARD + GUTTER;

impl App {
    /// Keep Linux X11/Wayland WM decorations synchronized with `settings.show_titlebar`.
    /// When integrated controls are enabled we request CSD (`_MOTIF_WM_HINTS` on X11,
    /// xdg-decoration CSD on Wayland); when disabled we hand the titlebar back to the WM.
    pub(crate) fn sync_linux_window_decorations(
        &self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        #[cfg(target_os = "linux")]
        {
            let desired = if self.state.settings.show_titlebar {
                gpui::WindowDecorations::Client
            } else {
                gpui::WindowDecorations::Server
            };
            let applied = window.use_keyed_state(
                gpui::SharedString::from("atlas-linux-window-decorations"),
                cx,
                |_, _| None::<gpui::WindowDecorations>,
            );
            if *applied.read(cx) != Some(desired) {
                applied.update(cx, |slot, _| *slot = Some(desired));
                window.request_decorations(desired);
            }
        }
        #[cfg(not(target_os = "linux"))]
        let _ = (window, cx);
    }

    /// True when Atlas should draw its own integrated window controls and caption drag
    /// chrome. On Linux we also verify that the WM actually granted CSD (`Decorations::Client`),
    /// so non-composited X11 WMs or compositors that force server decorations never end up
    /// showing duplicate window controls.
    pub(crate) fn show_client_titlebar(&self, window: &Window) -> bool {
        if !self.state.settings.show_titlebar {
            return false;
        }
        #[cfg(target_os = "linux")]
        {
            matches!(
                window.window_decorations(),
                gpui::Decorations::Client { .. }
            )
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = window;
            true
        }
    }
}

/// The window buttons, and the strip that moves the window, for a layer that covers them both. It goes
/// under the dialog of that layer, which may reach over it.
#[derive(IntoElement)]
pub(crate) struct Caption {
    pub app: Entity<App>,
    /// Beside a palette, a press on the strip puts the palette away instead.
    pub strip: bool,
}

impl RenderOnce for Caption {
    fn render(self, window: &mut Window, cx: &mut gpui::App) -> impl IntoElement {
        let shown = self.app.read(cx).show_client_titlebar(window);
        let height = px(GUTTER) + rem_px(TOOLBAR_HEIGHT).to_pixels(window.rem_size());
        div()
            .absolute()
            .inset_0()
            .children((shown && self.strip).then(|| drag_region(height)))
            .children(shown.then(|| window_controls(&Control::ALL, window, cx)))
    }
}

/// Horizontal room the window buttons take from a row in a window this wide. Only the
/// top-right row gives any, growing continuously as the preview slides away beside it.
pub(crate) fn controls_clearance(row: Bounds<Pixels>, window_width: Pixels, zoom: f32) -> Pixels {
    let below = row.top() >= px(GUTTER + TOOLBAR_HEIGHT * zoom);
    if below {
        return px(0.0);
    }
    (row.right() - (window_width - px(GUTTER + CONTROLS_ON_CARD * zoom))).max(px(0.0))
}

/// Parts the tools of a row from the window buttons it makes room for, which look the same: a
/// pane has a button to close it too. It fades as the preview slides between them.
pub(crate) fn divider(clearance: Pixels, zoom: f32, cx: &gpui::App) -> impl IntoElement {
    div()
        .absolute()
        .right(clearance + px((CONTROL_SIDE - CONTROL_LEAD) / 2.0 * zoom))
        .w(px(1.0))
        .h(rem_px(16.0))
        .bg(kit::ink(cx).hairline)
        .opacity((f32::from(clearance) / (CONTROLS_ON_CARD * zoom)).min(1.0))
}

#[derive(Clone, Copy)]
pub(crate) enum Control {
    Minimize,
    Maximize,
    Close,
}

impl Control {
    pub(crate) const ALL: [Self; 3] = [Self::Minimize, Self::Maximize, Self::Close];
}

/// A real caption hitbox, separate from tabs and window buttons. Windows handles
/// dragging, double-click maximize/restore and the caption menu natively; the
/// `on_mouse_move` fallback rescues drags if a first click ever lands before
/// `WM_NCHITTEST` refreshes `mouse_hit_test`.
pub(crate) fn drag_region(height: Pixels) -> impl IntoElement {
    thread_local! {
        static CAPTION_DRAG_ARMED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    div()
        .id("window-drag-region")
        .absolute()
        .top_0()
        .left_0()
        .w_full()
        .h(height)
        .window_control_area(WindowControlArea::Drag)
        .on_mouse_down(MouseButton::Left, |_, _, _| {
            CAPTION_DRAG_ARMED.with(|armed| armed.set(true));
        })
        .on_mouse_up(MouseButton::Left, |_, _, _| {
            CAPTION_DRAG_ARMED.with(|armed| armed.set(false));
        })
        .on_mouse_move(|ev, window, cx| {
            let armed = CAPTION_DRAG_ARMED.with(|a| a.get());
            if ev.pressed_button == Some(MouseButton::Left) && armed && !cx.has_active_drag() {
                CAPTION_DRAG_ARMED.with(|a| a.set(false));
                window.start_window_move();
            } else if ev.pressed_button != Some(MouseButton::Left) {
                CAPTION_DRAG_ARMED.with(|a| a.set(false));
            }
        })
        .when(!cfg!(windows), |s| {
            s.on_double_click(|_, window, _| window.titlebar_double_click())
        })
}

/// The buttons of the window, where Windows has them and drawn as the others of the toolbar.
/// Each answers in all the room around it, up to the edges of the window, so that the very
/// corner still closes it.
pub(crate) fn window_controls(controls: &[Control], window: &Window, cx: &gpui::App) -> AnyElement {
    let ink = kit::ink(cx);
    let danger = cx.theme().danger;
    let maximized = window.is_maximized();
    let control = |action: &Control| {
        let action = *action;
        let (id, area, label, glyph) = match action {
            Control::Minimize => (
                "wc-min",
                WindowControlArea::Min,
                "window_minimize",
                AtlasIcon::CaptionMinimize,
            ),
            Control::Maximize if maximized => (
                "wc-max",
                WindowControlArea::Max,
                "window_restore",
                AtlasIcon::CaptionRestore,
            ),
            Control::Maximize => (
                "wc-max",
                WindowControlArea::Max,
                "window_maximize",
                AtlasIcon::CaptionMaximize,
            ),
            Control::Close => (
                "wc-close",
                WindowControlArea::Close,
                "window_close",
                AtlasIcon::CaptionClose,
            ),
        };
        let rest = ink.fg.opacity(0.82);
        let closes = matches!(action, Control::Close);
        let (hover, pressed, lit) = if closes {
            (danger.opacity(0.14), danger.opacity(0.22), danger)
        } else {
            (ink.hover, ink.pressed, rest)
        };
        div()
            .id(id)
            .group(id)
            .role(gpui::Role::Button)
            .aria_label(rust_i18n::t!(label).to_string())
            .flex_none()
            .h_full()
            .pt(px(GUTTER))
            .px(rem_px(CONTROL_GAP / 2.0))
            .when(closes, |s| {
                s.pr(px(GUTTER) + rem_px(CONTROL_SIDE).to_pixels(window.rem_size()))
            })
            .flex()
            .items_center()
            .child(
                div()
                    .id("button")
                    .size(rem_px(TOOL_SIZE))
                    .rounded(rem_px(ROW_RADIUS))
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(hover.opacity(0.0))
                    .motion_feedback()
                    .group_hover(id, move |s| s.bg(hover))
                    .group_active(id, move |s| s.bg(pressed))
                    .child(
                        svg()
                            .path(glyph.path())
                            .id("glyph")
                            .flex_none()
                            .size(rem_px(CONTROL_GLYPH))
                            .text_color(rest)
                            .motion_feedback()
                            .group_hover(id, move |s| s.text_color(lit)),
                    ),
            )
            // Windows owns these non-client controls, including maximize's Snap UI.
            .when(cfg!(windows), |s| s.window_control_area(area))
            .when(!cfg!(windows), |s| {
                s.on_mouse_down(MouseButton::Left, |_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                })
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    match action {
                        Control::Minimize => window.minimize_window(),
                        Control::Maximize => window.zoom_window(),
                        Control::Close => {
                            crate::save_last_placement();
                            window.remove_window();
                        }
                    }
                })
            })
    };
    let height = px(GUTTER) + rem_px(TOOLBAR_HEIGHT).to_pixels(window.rem_size());
    div()
        .id("titlebar")
        .absolute()
        .top_0()
        .right_0()
        .h(height)
        .flex()
        .block_mouse_except_scroll()
        .children(controls.iter().map(control))
        // Where there is no Close, its place stays: the others are where the hand knows them.
        .when(!matches!(controls.last(), Some(Control::Close)), |row| {
            let close = rem_px(CONTROL_GAP / 2.0 + TOOL_SIZE + CONTROL_SIDE);
            row.pr(px(GUTTER) + close.to_pixels(window.rem_size()))
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, size};

    #[test]
    fn only_the_top_right_row_makes_room_for_the_window_buttons() {
        let window = px(1200.0);
        let row = |right: f32, y: f32| {
            Bounds::new(point(px(right - 400.0), px(y)), size(px(400.0), px(44.0)))
        };
        let full = controls_clearance(row(1192.0, 8.0), window, 1.0);
        assert_eq!(full, px(CONTROLS_WIDTH - GUTTER));
        // The preview sliding in moves the row and its clearance continuously.
        assert_eq!(
            controls_clearance(row(1162.0, 8.0), window, 1.0),
            full - px(30.0)
        );
        assert_eq!(controls_clearance(row(920.0, 8.0), window, 1.0), px(0.0));
        assert_eq!(controls_clearance(row(1192.0, 420.0), window, 1.0), px(0.0));
        assert!(controls_clearance(row(1192.0, 8.0), window, 2.0) > full);
    }
}
