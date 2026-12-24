//! Group heading shared by every file view: chevron, label, count.
//! Headers are few, so they are plain absolutely-placed elements over the canvas;
//! the canvas only reserves their cells.
use crate::app::App;
use crate::input::action::Action;
use atlas_model::{grouping::GroupHeader, pane::TabId};
use gpui::{
    div, prelude::*, AnyElement, Entity, FontWeight, Hsla, MouseButton, Pixels, SharedString,
};
use gpui_component::h_flex;

/// Height of a header band in the wrapped Grid, before zoom.
pub(crate) const GROUP_BAND_H: f32 = 34.0;

#[derive(Clone, Copy)]
pub(crate) struct GroupHeaderColors {
    pub fg: Hsla,
    pub muted: Hsla,
}

/// `left/top/width/height` are content-space pixels already scaled by zoom;
/// no width means the header runs to the right edge.
pub(crate) fn group_header(
    pane: TabId,
    header: &GroupHeader,
    view: &Entity<App>,
    colors: GroupHeaderColors,
    (left, top, width, height): (Pixels, Pixels, Option<Pixels>, Pixels),
) -> AnyElement {
    let id = header.id.clone();
    let toggle = view.clone();
    let label_text = if header.label.starts_with("group_") || header.label.starts_with("file_kind_")
    {
        rust_i18n::t!(&header.label).into_owned()
    } else {
        header.label.clone()
    };
    h_flex()
        .id(SharedString::from(format!(
            "group-header-{}-{}",
            pane.0, header.id
        )))
        .absolute()
        .left(left)
        .top(top)
        .h(height)
        .map(|el| match width {
            Some(width) => el.w(width),
            None => el.right_0(),
        })
        .pl(crate::ui::rem_px(12.0))
        .pr(crate::ui::rem_px(16.0))
        .gap(crate::ui::rem_px(4.0))
        .items_center()
        // Blocks clicks to the canvas below (no select/rubber-band) but lets the wheel through.
        .block_mouse_except_scroll()
        .child(crate::ui::reveal::chevron(
            SharedString::from(format!("group-chevron-{}-{}", pane.0, header.id)),
            !header.collapsed,
            colors.muted,
        ))
        .child(
            div()
                .flex_none()
                // Where the names below start.
                .pl(crate::ui::rem_px(5.0))
                .text_size(crate::ui::rem_px(13.0))
                .text_color(colors.fg)
                .font_weight(FontWeight::SEMIBOLD)
                .child(SharedString::from(label_text)),
        )
        .child(
            div()
                .flex_none()
                .pl(crate::ui::rem_px(4.0))
                .text_size(crate::ui::rem_px(12.0))
                .text_color(colors.muted)
                .child(crate::ui::humanize::grouped(header.count as u64)),
        )
        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
            cx.stop_propagation();
            toggle.update(cx, |app, cx| {
                app.activate_tab(pane);
                app.process_actions(vec![Action::ToggleGroup {
                    tab: pane,
                    id: id.clone(),
                }]);
                app.flush_dirty_panes(cx);
            });
        })
        .into_any_element()
}
