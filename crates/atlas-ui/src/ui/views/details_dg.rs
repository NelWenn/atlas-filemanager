//! Where the columns of the Details view are.
//! The model owns the preferences; header, rows, rename and input share this projection.
//! Resizing follows the pointer directly, reordering glides on springs.

use crate::app::{App, ColWidths, DetailsColumn, COLUMN_MIN};
use crate::ui::dg::table::{fit_columns, ColumnSpec};
use crate::ui::views::details::{DetailsColumnLayout, DetailsRowLayout, CELL_PAD, NAME_X};
use atlas_model::clamp::ClampLenient;
use atlas_model::pane::TabId;
use gpui::{SharedString, Window};
use std::time::Instant;

fn column_index(column: DetailsColumn) -> usize {
    match column {
        DetailsColumn::Size => 0,
        DetailsColumn::Modified => 1,
        DetailsColumn::Type => 2,
    }
}

pub(crate) fn responsive_layout(
    available: f32,
    zoom: f32,
    preferred: ColWidths,
    order: &[DetailsColumn; 3],
) -> DetailsRowLayout {
    let zoom = if zoom.is_finite() && zoom > 0.0 {
        zoom
    } else {
        1.0
    };
    let preferred = preferred.projected(available);
    let minimum = COLUMN_MIN.map(|minimum| minimum * zoom);
    let spec = |preferred, minimum, priority| ColumnSpec {
        preferred,
        minimum,
        priority,
    };
    // The kind goes first, then the size: the name and the date are what one looks for.
    // Spare room stays at the end, so dragging the name's divider is always effective.
    let [name, size, modified, type_w] = fit_columns(
        available,
        [
            spec(preferred.name, minimum[0], 3),
            spec(preferred.size, minimum[1], 1),
            spec(preferred.modified, minimum[2], 2),
            spec(preferred.type_w, minimum[3], 0),
        ],
        4,
    );
    let mut x = name;
    let mut columns = Vec::with_capacity(3);
    for &column in order {
        let (w, readable) = match column {
            DetailsColumn::Size => (size, minimum[1]),
            DetailsColumn::Modified => (modified, minimum[2]),
            DetailsColumn::Type => (type_w, minimum[3]),
        };
        if w > 0.0 {
            columns.push(DetailsColumnLayout {
                column,
                x,
                w,
                // Any narrower it would cut a size or a date: it goes altogether.
                opacity: if w > readable * 0.95 { 1.0 } else { 0.0 },
            });
        }
        x += w;
    }
    let name_x = NAME_X * zoom;
    DetailsRowLayout {
        name_x,
        name_col_w: (name - name_x - CELL_PAD * zoom).max(0.0),
        name_right: name,
        columns,
    }
}

struct ColumnMotion {
    positions: [crate::ui::dg::motion::RetainedSpring; 3],
    available: f32,
}

pub(crate) fn presented_layout(
    app: &App,
    pane: TabId,
    available: f32,
    zoom: f32,
    window: &mut Window,
    cx: &mut gpui::App,
) -> (DetailsRowLayout, DetailsRowLayout) {
    let _perf = crate::perf::span("details.layout.columns");
    let prefs = app.details_prefs_for(pane);
    let mut layout = responsive_layout(available, zoom, prefs.widths, &prefs.order);
    for column in &mut layout.columns {
        let key = format!("details-column-{}-{:?}", pane.0, column.column);
        column.opacity = crate::ui::kit::glide(
            SharedString::from(key),
            column.opacity,
            crate::ui::motion::TABLE_SPRING,
            app.still(),
            window,
            cx,
        )
        .clamp(0.0, 1.0);
    }
    layout.columns.retain(|column| column.opacity > 0.0);
    // Once the last one has gone, the names take the whole line.
    if layout.columns.is_empty() {
        layout.name_col_w += available - layout.name_right;
        layout.name_right = available;
    }
    let state = window.use_keyed_state(
        SharedString::from(format!("details-column-motion-{}", pane.0)),
        cx,
        |_, _| ColumnMotion {
            positions: std::array::from_fn(|i| {
                let x = layout
                    .columns
                    .iter()
                    .find(|c| column_index(c.column) == i)
                    .map_or(layout.name_right, |c| c.x);
                crate::ui::dg::motion::RetainedSpring::new(x, Instant::now())
            }),
            available,
        },
    );
    // The header follows the pointer directly; the rows chase it on the spring.
    let mut header = layout.clone();
    let active = state.update(cx, |state, _| {
        let now = Instant::now();
        let direct =
            app.still() || app.col_resize.is_some() || (state.available - available).abs() > 0.01;
        let mut active = false;
        for i in 0..3 {
            let mut target = layout
                .columns
                .iter()
                .find(|c| column_index(c.column) == i)
                .map_or(layout.name_right, |c| c.x);
            let position = &mut state.positions[i];
            let attached = app.col_drag_pane == Some(pane)
                && app.col_dragging.is_some_and(|c| column_index(c) == i);
            if attached {
                let width = layout
                    .columns
                    .iter()
                    .find(|c| column_index(c.column) == i)
                    .map_or(0.0, |c| c.w);
                target = (app.col_drag_x - app.col_drag_grab_x).clamp_lenient(
                    layout.name_right,
                    (available - width).max(layout.name_right),
                );
            }
            let (value, running) = position.sample(target, direct, now);
            active |= running;
            if let Some(column) = layout
                .columns
                .iter_mut()
                .find(|c| column_index(c.column) == i)
            {
                column.x = value;
            }
            if let Some(column) = header
                .columns
                .iter_mut()
                .find(|c| column_index(c.column) == i)
            {
                column.x = if attached { target } else { value };
            }
        }
        state.available = available;
        active
    });
    if active {
        window.request_animation_frame();
    }
    (layout, header)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proportions_scale_with_pane_and_survive_saved_preferences() {
        let mut widths = ColWidths::default();
        widths.resize("name", DetailsColumn::DEFAULT_ORDER, 400.0, 1300.0);
        let restored: ColWidths =
            serde_json::from_str(&serde_json::to_string(&widths).unwrap()).unwrap();
        let full = restored.projected(1300.0);
        let half = restored.projected(650.0);
        assert!((full.name - 400.0).abs() < 0.001);
        assert!((half.name - 200.0).abs() < 0.001);
        assert!((full.name + full.size + full.modified + full.type_w - 1300.0).abs() < 0.001);
        let legacy: ColWidths =
            serde_json::from_str(r#"{"name":300,"size":90,"modified":150,"type_w":110}"#).unwrap();
        assert_eq!(legacy.projected(1300.0).name, 300.0);
    }

    #[test]
    fn a_divider_trades_space_with_the_next_column_on_screen() {
        let order = [
            DetailsColumn::Modified,
            DetailsColumn::Size,
            DetailsColumn::Type,
        ];
        let before = ColWidths::default();
        let mut after = before;
        after.resize("name", order, before.name + 30.0, 650.0);
        assert_eq!(after.modified, before.modified - 30.0);
        assert_eq!((after.size, after.type_w), (before.size, before.type_w));
        // The last column has only its left neighbour to trade with.
        after.resize("type", order, before.type_w + 10.0, 650.0);
        assert_eq!(after.size, before.size - 10.0);
    }

    #[test]
    fn collapse_preserves_custom_order_and_primary_gutter() {
        let layout = responsive_layout(
            286.0,
            1.0,
            ColWidths::default(),
            &[
                DetailsColumn::Type,
                DetailsColumn::Modified,
                DetailsColumn::Size,
            ],
        );
        // Too narrow for four: the kind has closed, the rest keep their order.
        assert_eq!(layout.name_right, COLUMN_MIN[0]);
        assert_eq!(layout.columns.len(), 2);
        assert_eq!(layout.columns[0].column, DetailsColumn::Modified);
        assert_eq!(layout.columns[1].column, DetailsColumn::Size);
        assert_eq!(layout.columns[1].x + layout.columns[1].w, 286.0);
        assert!(layout.columns[1].opacity < layout.columns[0].opacity);
        assert_eq!(
            responsive_layout(
                10.0,
                1.0,
                ColWidths::default(),
                &DetailsColumn::DEFAULT_ORDER
            )
            .name_col_w,
            0.0
        );
    }
}
