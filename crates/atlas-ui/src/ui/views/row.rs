//! What the List, Tree and Columns views share: the pane around their body, and one file's
//! line, painted like a row of the table. Sizes are at zoom 1.

use super::rename;
use crate::app::App;
use crate::ui::drag_hover::{
    DragHoverCommand, DragHoverDropCommand, DragHoverId, DragHoverKind, DragHoverTarget,
};
use crate::ui::file_icons::{FileIcon, FileIconRef};
use crate::ui::icons::AtlasIcon;
use crate::ui::kit::{self, Ink};
use crate::ui::layout_region::{layout_region, timed_layout_region, PANE_VIEWPORT_TIMINGS};
use crate::ui::root::{pane_bounds_recorder, zone_recorder};
use crate::ui::surface::{paint_rounded_corners, paint_svg_icon, shape_name};
use crate::ui::views::details::NAME_TEXT;
use crate::ui::views::details_element::row_content_epoch;
use atlas_model::file_entry::{FileEntry, FileKind};
use atlas_model::pane::TabId;
use gpui::prelude::*;
use gpui::ColorExt as _;
use gpui::{
    div, point, px, size, AnyElement, App as GpuiApp, Bounds, Context, Corners, DispatchPhase,
    Entity, Font, FontWeight, Hitbox, Hsla, MouseMoveEvent, Pixels, Point, SharedString, TextAlign,
    WeakEntity, Window,
};
use gpui_component::input::InputState;
use gpui_component::{v_flex, ElementExt};
use std::path::PathBuf;

const ICON: f32 = 18.0;
/// From the start of the icon to the name.
pub(super) const NAME_X: f32 = ICON + 7.0;

#[derive(Clone)]
pub(super) struct FileRow {
    pub path: PathBuf,
    pub name: SharedString,
    pub icon: FileIcon,
    pub folder: bool,
    pub hidden: bool,
    pub symlink: bool,
    pub selected: bool,
    pub cursor: bool,
    pub hovered: bool,
    /// Files dragged over this folder are about to open it.
    pub blinking: bool,
    pub editing: bool,
    /// The selection goes on in the row above, in the row below.
    pub joins: (bool, bool),
    pub opacity: f32,
    /// False while a removed row fades out.
    pub interactive: bool,
}

/// What the rows of one view are painted with.
pub(super) struct RowInk<'a> {
    pub app: &'a WeakEntity<App>,
    pub ink: Ink,
    pub font: &'a Font,
    /// Fill of a selected row and the ink on it.
    pub selection: (Hsla, Hsla),
    pub zoom: f32,
}

impl FileRow {
    /// A file at rest: the view adds its selection, its cursor and its hover.
    pub fn new(file: &FileEntry, pane: TabId, app: &App) -> Self {
        let path = file.path();
        let folder = matches!(file.kind(), FileKind::Dir);
        Self {
            name: file.shown_name().into_owned().into(),
            icon: app.row_icon_for_entry(&path, &file.kind(), file.extension().as_deref()),
            folder,
            hidden: file.is_hidden(),
            symlink: file.is_symlink(),
            selected: false,
            cursor: false,
            hovered: false,
            blinking: folder
                && app.drag_hover.blink_id.as_ref()
                    == Some(&DragHoverId::Folder(pane, path.clone())),
            editing: rename::active_input_for_path(app, pane, &path).is_some(),
            joins: (false, false),
            opacity: 1.0,
            interactive: true,
            path,
        }
    }

    /// A row that is leaving takes no more part in anything.
    pub fn present(&mut self, opacity: f32, interactive: bool) {
        self.opacity = opacity;
        self.interactive = interactive;
        if !interactive {
            (self.cursor, self.hovered, self.blinking) = (false, false, false);
        }
    }

    /// `pill` is what the row fills. The icon starts at `icon_x`, the name stops at `right`,
    /// and `more` paints the rest of the line in the row's muted ink.
    pub fn paint(
        &self,
        with: &RowInk,
        pill: Bounds<Pixels>,
        (icon_x, right): (Pixels, Pixels),
        window: &mut Window,
        cx: &mut GpuiApp,
        more: impl FnOnce(Hsla, &mut Window, &mut GpuiApp),
    ) {
        let opacity = self.opacity * rename::cut_path_opacity(with.app, &self.path, cx);
        window.with_element_opacity(Some(opacity), |window| {
            window.paint_layer(pill, |window| {
                self.paint_line(with, pill, (icon_x, right), window, cx, more);
            });
        });
    }

    fn paint_line(
        &self,
        with: &RowInk,
        pill: Bounds<Pixels>,
        (icon_x, right): (Pixels, Pixels),
        window: &mut Window,
        cx: &mut GpuiApp,
        more: impl FnOnce(Hsla, &mut Window, &mut GpuiApp),
    ) {
        let z = with.zoom;
        let ink = &with.ink;
        let radius = px(kit::ROW_RADIUS * z);
        let (fg, muted) = if self.selected {
            (with.selection.1, with.selection.1.opacity(0.9))
        } else {
            (ink.fg, ink.muted)
        };
        if self.selected {
            let corners = kit::run_corners(self.joins.0, self.joins.1, radius);
            paint_rounded_corners(window, pill, corners, with.selection.0);
        } else if self.blinking {
            paint_rounded_corners(window, pill, Corners::all(radius), ink.accent.opacity(0.22));
        } else if self.hovered {
            paint_rounded_corners(window, pill, Corners::all(radius), ink.hover);
        }
        if self.cursor && !self.selected {
            window.paint_quad(
                gpui::outline(pill, ink.accent.opacity(0.65), Default::default())
                    .corner_radii(Corners::all(radius)),
            );
        }
        if self.interactive {
            crate::ui::operation_feedback::paint_file_feedback(
                with.app,
                &self.path,
                pill,
                ink.accent,
                kit::ROW_RADIUS * z,
                window,
                cx,
            );
        }

        let edge = px(ICON * z);
        let slot = Bounds::new(
            point(icon_x, pill.center().y - edge * 0.5),
            size(edge, edge),
        );
        let name = name_bounds(pill, icon_x, right, z);
        window.with_element_opacity(self.hidden.then_some(rename::HIDDEN_OPACITY), |window| {
            let art = self.paint_icon(slot, ink, muted, window, cx);
            if self.symlink {
                let badge = if self.selected && with.selection.0.alpha >= 1.0 {
                    with.selection.0
                } else {
                    kit::raised_card(cx)
                };
                window.paint_layer(art, |window| {
                    rename::paint_symlink_badge(window, cx, art, badge, fg);
                });
            }
            if name.size.width > px(15.0 * z) && !self.editing {
                let (text, room) = (px(NAME_TEXT * z), name.size.width.into());
                let line = shape_name(&self.name, with.font, text, fg, room, window);
                let height = name.size.height;
                let _ = line.paint(name.origin, height, TextAlign::Left, None, window, cx);
            }
            more(muted, window, cx);
        });
    }

    /// Returns the bounds of the picture, for its badge.
    fn paint_icon(
        &self,
        slot: Bounds<Pixels>,
        ink: &Ink,
        muted: Hsla,
        window: &mut Window,
        cx: &mut GpuiApp,
    ) -> Bounds<Pixels> {
        match &self.icon {
            FileIcon::PreviewTexture(texture) => {
                return crate::ui::thumbs::paint_preview(window, texture, slot, ink.hairline);
            }
            FileIcon::IconTexture(texture) => {
                let texture = texture.for_size(slot.size.width.into());
                let _ = window.paint_image(slot, slot, Corners::default(), texture, 0, false);
            }
            FileIcon::Builtin { .. } => {
                let glyph = if self.folder {
                    AtlasIcon::Folder
                } else {
                    AtlasIcon::File
                };
                paint_svg_icon(window, cx, slot, glyph.path(), muted);
            }
        }
        slot
    }
}

/// The box of a name, as high as its row.
pub(super) fn name_bounds(
    row: Bounds<Pixels>,
    icon_x: Pixels,
    right: Pixels,
    zoom: f32,
) -> Bounds<Pixels> {
    let left = icon_x + px(NAME_X * zoom);
    Bounds::new(
        point(left, row.top()),
        size((right - left).max(px(0.0)), row.size.height),
    )
}

/// The rename field, its text exactly over the painted name.
pub(super) fn rename_field(
    input: &Entity<InputState>,
    view: &Entity<App>,
    name: Bounds<Pixels>,
    zoom: f32,
    window: &mut Window,
    cx: &GpuiApp,
) -> AnyElement {
    // Its focus ring stays inside the row.
    let height = name.size.height - px(8.0 * zoom);
    let text = px(NAME_TEXT * zoom);
    let pad = px(rename::FIELD_PAD * zoom);
    let value = input.read(cx).value();
    let room = f32::from(name.size.width + pad * 2.0);
    div()
        .absolute()
        .left(name.left() - pad)
        .top(name.center().y - height * 0.5)
        .w(px(rename::input_width(
            &value,
            room,
            text,
            FontWeight::NORMAL,
            window,
        )))
        .h(height)
        .child(rename::input_element(input, view, height, text, window, cx))
        .into_any_element()
}

/// The hover of one pane: another pane's is left alone, and only this one repaints.
///
/// Files also move under a resting pointer. The one that leaves it goes dark at once; the one
/// that comes lights up as soon as `origin`, where the files start, holds still.
#[allow(clippy::too_many_arguments)]
pub(super) fn follow_pointer<T: Copy + PartialEq + 'static>(
    app: WeakEntity<App>,
    pane: TabId,
    hitbox: Hitbox,
    origin: Point<Pixels>,
    slot: fn(&mut App) -> &mut Option<(TabId, T)>,
    hit: impl Fn(&App, Point<Pixels>) -> Option<T> + 'static,
    window: &mut Window,
    cx: &mut GpuiApp,
) {
    // Where the files were last painted, and whether the pointer is dragging something.
    let last = window.use_keyed_state(("pointer", pane.0), cx, |_, _| (origin, false));
    let follow = move |at, still: bool, window: &Window, cx: &mut GpuiApp| {
        let inside = hitbox.is_hovered(window);
        let changed = app.update(cx, |app, _| {
            let under = inside.then(|| hit(app, at)).flatten().map(|on| (pane, on));
            let last = slot(app);
            let ours = last.is_some_and(|(owner, _)| owner == pane);
            let next = under.filter(|_| still || *last == under);
            let changed = *last != next && (next.is_some() || ours);
            if changed {
                *last = next;
            }
            // Something still waits for the files to stop.
            changed || next != under
        });
        changed.unwrap_or(false)
    };
    let (was, dragging) = last.update(cx, |last, _| {
        let was = *last;
        last.0 = origin;
        was
    });
    if !dragging && follow(window.mouse_position(), was == origin, window, cx) {
        window.request_animation_frame();
    }
    let owner = window.current_view();
    window.on_mouse_event::<MouseMoveEvent>(move |ev, phase, window, cx| {
        if phase == DispatchPhase::Capture {
            last.update(cx, |last, _| last.1 = ev.dragging());
        } else if !ev.dragging() && follow(ev.position, true, window, cx) {
            gpui_component::tooltip::Tooltip::dismiss(window, cx);
            cx.notify(owner);
        }
    });
}

/// Folders on screen take dropped files and open when the drag lingers on them.
pub(super) fn register_folders(
    app: &mut App,
    pane: TabId,
    has_drag: bool,
    folders: impl IntoIterator<Item = (PathBuf, Bounds<Pixels>)>,
) {
    app.pending_drag_hover_targets
        .retain(|target| !matches!(target.id, DragHoverId::Folder(tab, _) if tab == pane));
    if !app.is_drag_active(has_drag) {
        return;
    }
    for (path, bounds) in folders {
        app.register_drag_hover_target(DragHoverTarget {
            id: DragHoverId::Folder(pane, path.clone()),
            bounds,
            kind: DragHoverKind::Folder,
            command: DragHoverCommand::NavigatePathIn(pane, path.clone()),
            drop_command: Some(DragHoverDropCommand::TransferTo(path)),
        });
    }
}

pub(super) fn icon_ref(file: &FileEntry) -> FileIconRef {
    FileIconRef {
        path: file.path(),
        kind: file.kind(),
        extension: file.extension().map(|ext| ext.to_string().into()),
    }
}

/// The epoch of a pane's rows, and whether they must land at once. A press that is not yet
/// a marquee leaves motion alone.
pub(super) fn settle(app: &App, pane: TabId, cx: &GpuiApp) -> (u64, bool) {
    let tab = app.state.tab_states.get(&pane);
    let epoch = tab.map_or(0, |tab| row_content_epoch(tab, app.type_filters.get(&pane)));
    let filtering =
        tab.is_some_and(|tab| tab.search.is_filtering() || !tab.filter.trim().is_empty());
    let instant = cx.reduce_motion()
        || filtering
        || app.rename_edit.is_some()
        || app.rubber.as_ref().is_some_and(|rubber| rubber.started)
        || cx.has_active_drag()
        || app.drag_hover_maybe_active()
        || app.active_external_drag.is_some();
    (epoch, instant)
}

/// What the line of a file already tells in full.
#[derive(Clone, Copy, Default)]
pub(super) struct Told {
    pub name: bool,
    pub size: bool,
    pub modified: bool,
}

/// The name of the file under the pointer, then what its line does not tell. None when that
/// would only repeat the line.
///
/// Beside the rows rather than around them: gpui only shows another tooltip under another
/// id, and that id changing above the rows would reset their state.
pub(super) fn tooltip(
    scope: &'static str,
    pane: TabId,
    target: usize,
    file: &FileEntry,
    told: Told,
) -> Option<AnyElement> {
    let folder = matches!(file.kind(), FileKind::Dir);
    // Zero is what a folder weighs until it has been measured.
    let size = file.size().filter(|size| !folder || *size > 0);
    let size = size.filter(|_| !told.size);
    let modified = file.modified.filter(|_| !told.modified);
    if told.name && size.is_none() && modified.is_none() {
        return None;
    }
    let name = file.shown_name().into_owned();
    let overlay = div()
        .id(SharedString::from(format!(
            "{scope}-tip-{}-{target}",
            pane.0
        )))
        .absolute()
        .inset_0()
        .tooltip(move |window, cx| {
            crate::ui::tooltips::entry_hover_tooltip(name.clone(), size, modified, window, cx)
        });
    Some(overlay.into_any_element())
}

/// Whether the name of a file has the room to be read whole.
pub(super) fn name_fits(file: &FileEntry, room: f32, zoom: f32, window: &mut Window) -> bool {
    let (name, size) = (file.shown_name(), px(NAME_TEXT * zoom));
    rename::text_width(&name, size, FontWeight::NORMAL, window) <= room
}

impl App {
    /// The file being renamed in this pane, and its field.
    pub(super) fn renaming(&self, pane: TabId) -> Option<(PathBuf, Entity<InputState>)> {
        self.rename_edit
            .as_ref()
            .filter(|edit| edit.pane == pane)
            .map(|edit| (edit.path.clone(), edit.input.clone()))
    }

    /// The pane around a view: its background, its drop zone, and a body built for the room
    /// there really is.
    pub(super) fn view_frame(
        &self,
        pane: TabId,
        body: fn(&mut App, TabId, Bounds<Pixels>, &mut Window, &mut Context<App>) -> AnyElement,
        cx: &Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        let owner = view.clone();
        let content = kit::measured(move |bounds, window, cx| {
            // A pane folding away is not worth shaping text for.
            if bounds.size.width < px(12.0) || bounds.size.height < px(12.0) {
                return gpui::Empty.into_any_element();
            }
            owner.update(cx, |app, cx| body(app, pane, bounds, window, cx))
        })
        .size_full();
        super::pane_background_interactions(
            v_flex().id(("pane", pane.0)).size_full().overflow_hidden(),
            &view,
            pane,
        )
        .when(cfg!(windows), |el| {
            el.on_prepaint_child(zone_recorder(pane, &view))
        })
        .on_prepaint_child(pane_bounds_recorder(pane, &view))
        .child(timed_layout_region(
            "pane.viewport",
            PANE_VIEWPORT_TIMINGS,
            layout_region(
                "pane.viewport_body",
                self.transition_viewport(pane, content),
            ),
        ))
        .into_any_element()
    }
}
