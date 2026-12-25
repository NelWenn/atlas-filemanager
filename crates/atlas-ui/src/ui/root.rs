//! Root gpui view: the window shell and the recursive render of the pane/tab/split
//! tree (`state::layout_tree`), replacing `egui_tiles`.
//!
//! - `Container::Tabs`  → a `TabBar` + the active pane's content.
//! - `Container::Linear`→ a `Resizable` group (h/v) with one panel per child.
//! - `Tile::Pane`       → the file listing for that tab (click-to-focus).
//!
//! Structural change emits an `Action`/calls an `App` method; the tree never mutates
//! itself during rendering.

use crate::app::App;
use crate::input::action::Action;
use crate::ui::drag_hover::drag_hover_layer;
use crate::ui::interactions::{ctrl_scroll_layer, rubber_layer};
use crate::ui::kit;
use crate::ui::overlay_focus::OverlayClaim;
use crate::ui::BASE_PX;
use atlas_model::pane::TabId;
use atlas_model::settings::ViewMode;
use gpui::prelude::*;
use gpui::ColorExt as _;
use gpui::{div, px, Context, Entity, MouseButton, MouseDownEvent, NavigationDirection, Window};
use gpui_component::{h_flex, v_flex, ActiveTheme, ElementExt as _};
use std::path::PathBuf;

/// Phase F: payload for an internal file drag (paths dragged between panes / onto
/// folders).
#[derive(Clone)]
pub struct DraggedFiles {
    pub(crate) paths: Vec<PathBuf>,
}

/// Internal cloud drag. Virtual object addresses never enter CF_HDROP or the
/// local filesystem transfer engine.
#[derive(Clone)]
pub(crate) struct DraggedCloudFiles {
    pub account: String,
    pub paths: Vec<PathBuf>,
}

/// Phase F (Windows): placeholder drag view used instead of `DraggedFiles` when the
/// OLE drag-and-drop path (`DoDragDrop`) takes over. Returns an invisible zero-size
/// element so gpui has no ghost to paint. The OLE drag loop provides its own OS
/// cursor feedback.  Using a *distinct type* ensures no `on_drop::<DraggedFiles>`
/// fires when the synthetic `WM_LBUTTONUP` is injected to clear `cx.active_drag`.
#[cfg(windows)]
#[derive(Clone)]
pub(crate) struct DragNoop;

#[cfg(windows)]
impl Render for DragNoop {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

#[allow(dead_code)]
pub(crate) fn pane_bounds_recorder(
    pane: TabId,
    view: &Entity<App>,
) -> impl Fn(gpui::Bounds<gpui::Pixels>, &mut Window, &mut gpui::App) + 'static {
    let view = view.clone();
    move |bounds, _window, cx| {
        crate::perf::count("prepaint.pane_bounds");
        let should_update = view.read(cx).pane_view_bounds.get(&pane).copied() != Some(bounds);
        if should_update {
            view.update(cx, |this, _| {
                this.pane_view_bounds.insert(pane, bounds);
            });
        }
    }
}

/// Phase F: record the pane's window-space rect every frame so the OLE drop target
/// can route external file drops to the correct pane directory.  The recorded zones
/// are committed to `dnd.zones` at the start of the next render frame (one-frame lag
/// is invisible; layout is stable between frames).
///
/// On non-Windows this is a no-op closure (`push_pane_zone` has a `#[cfg(windows)]`
/// body) so the `when(cfg!(windows), …)` gate in each chain is purely for clarity.
pub(crate) fn zone_recorder(
    pane_id: TabId,
    view: &Entity<App>,
) -> impl Fn(gpui::Bounds<gpui::Pixels>, &mut Window, &mut gpui::App) + 'static {
    let view = view.clone();
    move |bounds, _window, cx| {
        crate::perf::count("prepaint.zone");
        view.read(cx).push_pane_zone(pane_id, bounds);
    }
}

/// Rest on the window's edge this long before the hidden sidebar peeks in.
const PEEK_OPEN: std::time::Duration = std::time::Duration::from_millis(280);
/// Grace after leaving the peek, so a brief slip past its edge doesn't close it.
const PEEK_CLOSE: std::time::Duration = std::time::Duration::from_millis(220);

/// Side panels give way before panes get narrower than this.
const PANE_MIN: f32 = 240.0;
const PREVIEW_MIN: f32 = 180.0;

/// How a `window` shares its width: whether a sidebar still fits beside the panes, and
/// what those leave to the panels. The preview narrows first, then the sidebar leaves.
fn side_panels(
    window: f32,
    sidebar: f32,
    preview_shown: bool,
    columns: usize,
    zoom: f32,
) -> (bool, f32) {
    let gutter = crate::ui::dock::GUTTER;
    let free = window - gutter - columns as f32 * (PANE_MIN * zoom + gutter);
    let preview = if preview_shown {
        PREVIEW_MIN * zoom + gutter
    } else {
        0.0
    };
    (free >= sidebar + gutter + preview, free - gutter)
}

impl App {
    /// The sidebar lies on the window itself and slides out past its edge. Its panel keeps
    /// its bounds the whole way, so only the panes beside it are laid out again. Comes with
    /// the width they leave to it.
    fn render_sidebar_slot(
        &mut self,
        still: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (gpui::AnyElement, f32) {
        let skip = crate::perf::skip_sidebar();
        let open = self.sidebar_open() && !skip;
        // A dialog comes in front of everything, a peeking sidebar included.
        self.sidebar_peek &= !open && !self.window_covered();
        let peeking = self.sidebar_peek && !skip;
        let still = still || self.sidebar_resize.is_some();
        let goal = if open { 1.0 } else { 0.0 };
        let openness = kit::glide("sidebar-open", goal, kit::PANEL, still, window, cx);
        let peek = kit::glide(
            "sidebar-peek",
            if peeking { 1.0 } else { 0.0 },
            kit::PANEL,
            still || open,
            window,
            cx,
        );
        self.sidebar_width_animating = openness != goal;
        self.sidebar_pinned &= self.sidebar_width_animating;
        // Kept open from a peek it is already in place, and stays in front of the panes that
        // make room for it.
        let floats = peek > 0.0 || self.sidebar_pinned;
        let shown = if self.sidebar_pinned {
            1.0
        } else {
            peek.max(openness)
        };

        let gutter = crate::ui::dock::GUTTER;
        let width = self.state.settings.sidebar_width * f32::from(window.rem_size()) / BASE_PX;
        let taken = (width + gutter) * openness;
        let slot = div().relative().flex_none().h_full().w(px(taken));
        // A hidden sidebar waits behind the window's edge, for the pointer or a file drag.
        let edge = (!open && !skip).then(|| {
            div()
                .id("sidebar-edge")
                .absolute()
                .left(px(-gutter))
                .top(crate::ui::rem_px(kit::TOOLBAR_HEIGHT))
                .bottom_0()
                .w(px(gutter))
                .on_hover(cx.listener(|this, hovered: &bool, _window, cx| {
                    this.sidebar_edge_hover(*hovered, cx);
                }))
                .on_prepaint_child(crate::ui::drag_hover::drag_hover_recorder(
                    crate::ui::drag_hover::DragHoverId::Sidebar("edge-peek".into()),
                    crate::ui::drag_hover::DragHoverKind::Nav,
                    crate::ui::drag_hover::DragHoverCommand::Process(Action::SetSidebarPeek(true)),
                    &cx.entity(),
                ))
        });
        if shown <= 0.0 {
            // It must not keep catching drops where it used to be.
            self.sidebar_scroll_region = None;
            self.dropzone_bounds = None;
            self.dropzone_rects.clear();
            self.pending_drag_hover_targets.retain(|target| {
                !matches!(target.id, crate::ui::drag_hover::DragHoverId::Sidebar(_))
            });
            return (slot.children(edge).into_any_element(), taken);
        }

        let panel = match &self.sidebar_panel {
            Some(panel) => panel.clone(),
            None => {
                let app = cx.entity();
                let panel = cx.new(|cx| crate::ui::sidebar::SidebarPanel::new(&app, cx));
                self.sidebar_panel = Some(panel.clone());
                panel
            }
        };
        // Hiding it cleared its hit geometry; a retained view only records it again
        // when it is drawn afresh.
        if self.sidebar_scroll_region.is_none() {
            panel.update(cx, |_, cx| cx.notify());
        }
        let pill = panel.read(cx).pill.clone();
        let panel = gpui::AnyView::from(panel).cached(gpui::StyleRefinement::default().size_full());
        // Floating over files, the panel needs a surface of its own. As the panes leave it
        // room, its shadow goes first, which would show through, then the surface.
        let surface = floats.then(|| {
            let left = (1.0 - openness).max(0.0);
            let (surface, raised) = ((4.0 * left).min(1.0), (4.0 * left - 1.0).clamp(0.0, 1.0));
            let mut shadow = gpui_component::floating_shadow(cx.theme().mode.is_dark());
            for layer in &mut shadow {
                layer.color = layer.color.opacity(raised);
            }
            let mut ground = cx.theme().popover;
            ground.alpha = surface;
            div()
                .absolute()
                .inset_0()
                .rounded(crate::ui::rem_px(kit::CARD_RADIUS))
                .rounded_smoothing_ios()
                .bg(ground)
                .border_1()
                .border_color(cx.theme().border.opacity(surface))
                .shadow(shadow)
        });
        let place = div()
            .id("sidebar-shell")
            .absolute()
            .top_0()
            .left_0()
            .w(px(width))
            .h_full()
            .paint_offset(gpui::point(px((shown - 1.0) * (width + gutter)), px(0.0)))
            .children(surface)
            .child(pill)
            .child(panel)
            .child(crate::ui::sidebar::top_zone(shown, self, window, cx));
        let content = if floats {
            let place =
                place
                    .occlude()
                    .on_hover(cx.listener(|this, hovered: &bool, _window, cx| {
                        this.sidebar_peek_hover(*hovered, cx);
                    }));
            gpui::deferred(place).priority(1usize).into_any_element()
        } else {
            place.into_any_element()
        };
        let slot = slot.children(edge).child(content);
        let slot = crate::ui::layout_region::layout_region("sidebar", slot);
        (slot.into_any_element(), taken)
    }

    /// Mirror of the sidebar on the right: same spring, same constant bounds.
    fn render_inspector_slot(
        &mut self,
        still: bool,
        widest: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let visible = self.preview_visible_for_focused();
        let goal = if visible { 1.0 } else { 0.0 };
        let openness = kit::glide(
            "inspector-open",
            goal,
            kit::PANEL,
            still || self.inspector_resize.is_some(),
            window,
            cx,
        );
        self.inspector_animating = openness != goal;
        if openness <= 0.0 || crate::perf::skip_inspector() {
            return None;
        }
        crate::perf::count("render.inspector");
        let gutter = crate::ui::dock::GUTTER;
        let zoom = f32::from(window.rem_size()) / BASE_PX;
        let least = PREVIEW_MIN * zoom;
        let width = (self.state.settings.inspector_width * zoom).clamp(least, widest.max(least));
        self.inspector_width = width;
        let travel = width + gutter;
        let accent = cx.theme().primary;
        let resizing = self.inspector_resize.is_some();
        // The grab zone reaches into the gutter, so the edge is easy to hit.
        let resizer = (visible && !self.inspector_animating).then(|| {
            div()
                .id("inspector-resize-handle")
                .accessibility_id("inspector-resize-handle")
                .role(gpui::Role::Splitter)
                .absolute()
                .left(-px(6.0))
                .top_0()
                .w(px(12.0))
                .h_full()
                .group("inspector-resize")
                .cursor_col_resize()
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, _window, cx| {
                        this.inspector_resize = Some(crate::app::InspectorResizeState {
                            start_x: f32::from(ev.position.x),
                            start_width: width / zoom,
                        });
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(9.0))
                        .top_0()
                        .w(px(2.0))
                        .h_full()
                        .rounded(px(1.0))
                        .when(resizing, |s| s.bg(accent))
                        .group_hover("inspector-resize", move |s| s.bg(accent.opacity(0.5))),
                )
        });
        let content = gpui::AnyView::from(self.ensure_inspector_host(cx))
            .cached(gpui::StyleRefinement::default().size_full());
        // The window buttons stand above it.
        let head = if self.show_client_titlebar(window) {
            kit::TOOLBAR_HEIGHT
        } else {
            0.0
        };
        let slot = div()
            .relative()
            .flex_none()
            .h_full()
            .w(px(travel * openness))
            .child(
                div()
                    .absolute()
                    .top(crate::ui::rem_px(head))
                    .bottom_0()
                    .right_0()
                    .w(px(width))
                    .paint_offset(gpui::point(px((1.0 - openness) * travel), px(0.0)))
                    .child(content),
            )
            .children(resizer);
        Some(crate::ui::layout_region::layout_region("inspector", slot).into_any_element())
    }

    fn sidebar_edge_hover(&mut self, hovered: bool, cx: &mut Context<Self>) {
        if hovered {
            self.schedule_sidebar_peek(true, PEEK_OPEN, cx);
        } else if !self.sidebar_peek {
            self.sidebar_peek_task = None;
        }
    }

    fn sidebar_peek_hover(&mut self, hovered: bool, cx: &mut Context<Self>) {
        if hovered {
            self.sidebar_peek_task = None;
        } else {
            self.schedule_sidebar_peek(false, PEEK_CLOSE, cx);
        }
    }

    fn schedule_sidebar_peek(
        &mut self,
        open: bool,
        after: std::time::Duration,
        cx: &mut Context<Self>,
    ) {
        self.sidebar_peek_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(after).await;
            let _ = this.update(cx, |this, cx| {
                this.process_actions([Action::SetSidebarPeek(open)]);
                cx.notify();
            });
        }));
    }
}

impl Render for App {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let frame = crate::perf::next_frame();
        crate::perf::count("render.app");
        crate::icon_theme::set_icon_scale(window.scale_factor());
        crate::note_window_placement(window);
        self.sync_focus_paint(cx);
        crate::perf::frame_summary(frame, || {
            let mut panes = 0;
            let mut tabs = 0;
            let mut linear = 0;
            let mut tab_children = 0;
            let mut linear_children = 0;
            for (_, tile) in self.state.pane_tree.tiles.iter() {
                match tile {
                    atlas_model::layout_tree::Tile::Pane(_) => panes += 1,
                    atlas_model::layout_tree::Tile::Container(
                        atlas_model::layout_tree::Container::Tabs(t),
                    ) => {
                        tabs += 1;
                        tab_children += t.children.len();
                    }
                    atlas_model::layout_tree::Tile::Container(
                        atlas_model::layout_tree::Container::Linear(l),
                    ) => {
                        linear += 1;
                        linear_children += l.children.len();
                    }
                }
            }
            // Track which interaction was active when the frame was drawn; slow
            // frames with cause=none mean hover or another untracked notification.
            let mut cause = String::new();
            if self.dock_resize.is_some() {
                cause.push_str("drag_split,");
            }
            if !self.dock_split_animations.is_empty() {
                cause.push_str("anim_split,");
            }
            if !self.pane_animations.is_empty() {
                cause.push_str("anim_pane,");
            }
            if !self.pane_closing.is_empty() {
                cause.push_str("closing,");
            }
            if cause.is_empty() {
                cause.push_str("none");
            } else {
                cause.pop();
            }
            format!(
                "cause={cause} panes={panes} tabs={tabs} linear={linear} tab_children={tab_children} linear_children={linear_children} panels={} signals={} row_rect_panes={} row_rects={} pane_bounds={} dock_bounds={} pending_zones={} dirty={} dirty_all={} closing={}",
                self.file_panel_cache.len(),
                self.pane_signals.len(),
                self.row_rects.borrow().len(),
                self.row_rects.borrow().values().map(Vec::len).sum::<usize>(),
                self.pane_view_bounds.len(),
                self.dock_linear_bounds.len(),
                self.pending_pane_zones.borrow().len(),
                self.dirty_panes.len(),
                self.dirty_all_panes,
                self.pane_closing.len()
            )
        });
        if crate::perf::ui_lab_active() {
            // Keep sampling through the quiet gaps between deterministic actions.
            window.request_animation_frame();
        }
        if let Some(action) = crate::perf::ui_lab_action() {
            crate::perf::event(|| format!("ui_lab action={action:?}"));
            match action {
                crate::perf::UiLabAction::SetDetails => {
                    self.process_actions(vec![crate::input::action::Action::SetViewMode(
                        atlas_model::settings::ViewMode::Details,
                    )]);
                }
                crate::perf::UiLabAction::SplitHorizontal => {
                    self.process_actions(vec![
                        crate::input::action::Action::SplitHorizontalFocused,
                    ]);
                }
                crate::perf::UiLabAction::ClosePane => {
                    self.process_actions(vec![crate::input::action::Action::CloseFocusedPane]);
                }
                crate::perf::UiLabAction::SetGrid => {
                    self.process_actions(vec![crate::input::action::Action::SetViewMode(
                        atlas_model::settings::ViewMode::Grid,
                    )]);
                }
                crate::perf::UiLabAction::Quit => cx.quit(),
            }
        }
        let _perf = crate::perf::span_detail("app.render", || {
            format!(
                "frame={frame} tiles={} panels={} dirty={} dirty_all={} closing={}",
                self.state.pane_tree.tiles.iter().count(),
                self.file_panel_cache.len(),
                self.dirty_panes.len(),
                self.dirty_all_panes,
                self.pane_closing.len()
            )
        });
        if !self.startup_first_render_logged {
            self.startup_first_render_logged = true;
            tracing::info!(
                total_ms = self.startup_started.elapsed().as_millis(),
                "startup: first render"
            );
        }
        let viewport_size = window.viewport_size();
        if self
            .last_viewport_size
            .is_some_and(|last| last != viewport_size)
        {
            self.window_resize_suppress_until =
                Some(std::time::Instant::now() + std::time::Duration::from_millis(180));
            // The retained inspector body computes image/text geometry from
            // `Window::viewport_size()`, which is not part of AppState. A
            // window resize is therefore an explicit invalidation even when
            // the focused preview data itself is unchanged.
            if let Some(host) = &self.inspector_host {
                host.update(cx, |_, cx| cx.notify());
            }
        }
        self.last_viewport_size = Some(viewport_size);
        let zoom = f32::from(window.rem_size()) / BASE_PX;
        let (fits, room) = side_panels(
            f32::from(viewport_size.width),
            self.state.settings.sidebar_width * zoom,
            self.preview_visible_for_focused(),
            self.state.pane_tree.columns(),
            zoom,
        );
        self.sidebar_squeezed = !fits;
        let suppress_resize_animations = self.suppress_window_resize_animations();
        // Drain any results that arrived between the 60Hz background loop and this
        // render frame.  The startup loop already calls cx.notify() when dirty; the
        // drain here handles the narrow window where results arrive mid-frame.
        // We do NOT call cx.notify() again — that would schedule a redundant render
        // cycle on top of the one that is already executing right now.
        {
            let _perf = crate::perf::span("app.render.drain_bg_state");
            self.drain_bg_results_state_only();
            self.tick_eco_mode(window);
            self.release_thumbnails(window);
        }
        // A pane that is not drawn again keeps its geometry: only what left the screen goes.
        // The sidebar is retained independently. Its geometry stays valid
        // until SidebarPanel actually rebuilds; clearing it here lets targets
        // scrolled behind the dropzone receive its clicks and file drops.
        if self.rubber.is_none() && !self.drag_hover_maybe_active() {
            let shown = self.state.pane_tree.visible_panes();
            self.row_rects
                .borrow_mut()
                .retain(|pane, _| shown.contains(pane));
            self.pane_view_bounds.retain(|pane, _| shown.contains(pane));
        }
        self.dock_linear_bounds.clear();
        {
            // Retained views own their hit geometry. Preserve it across OLE
            // callbacks and remove targets when their owner stops being visible.
            let tree = &self.state.pane_tree;
            let closing = &self.tab_closing;
            let pane_closing = &self.pane_closing;
            let sidebar_visible =
                (self.sidebar_open() || self.sidebar_peek) && !crate::perf::skip_sidebar();
            let breadcrumb_menu_visible = self.breadcrumb_menu.is_some();
            if !self.pending_drag_hover_targets.is_empty() {
                let visible_panes: std::collections::HashSet<_> = tree
                    .tiles
                    .iter()
                    .filter_map(|(_, tile)| match tile {
                        atlas_model::layout_tree::Tile::Container(
                            atlas_model::layout_tree::Container::Tabs(tabs),
                        ) => tabs.active,
                        _ => None,
                    })
                    .collect();
                crate::ui::drag_hover::retain_visible_drop_targets(
                    &mut self.pending_drag_hover_targets,
                    |tab| {
                        matches!(
                            tree.tiles.get(tab),
                            Some(atlas_model::layout_tree::Tile::Pane(_))
                        ) && !closing.contains_key(&tab)
                            && !pane_closing.contains_key(&tab)
                    },
                    |tab| visible_panes.contains(&tab),
                    sidebar_visible,
                    breadcrumb_menu_visible,
                );
            }
        }
        self.prune_pane_animations();
        self.prune_pane_layout_animations();
        // Note: no App-level `request_animation_frame` here. Each animating `FilePanel`
        // self-drives its own frames via `with_animation`, so the whole App tree no
        // longer re-renders every animation frame (was the stutter source under many
        // panes). FLIP starts re-trigger a frame from the pane's `on_prepaint`.
        // DockHost drives the retained paint clip for closing panes. FilePanel
        // has no separate exit animation; notifying it here invalidates the
        // cached pane (and its ancestors) on every close frame.
        // Phase F (Windows): publish last frame's pane drop-zones to the OLE drop
        // target, then clear the vec so this frame re-populates it via on_prepaint.
        // One frame of lag is harmless — layout is stable between frames.
        #[cfg(windows)]
        if let Some(dnd) = &self.dnd {
            if let Some(mut z) = dnd.zones.lock().or_else(atlas_model::sync::recover).ok() {
                let zones = std::mem::take(&mut *self.pending_pane_zones.borrow_mut());
                z.update(zones);
            }
        }
        // Apply a pending theme switch (profile restore / switch / user selection)
        // before reading colors so this frame paints with the new palette.
        if self.theme_dirty {
            self.theme_dirty = false;
            self.apply_active_theme(window, cx);
            // Rebuild retained content after the global palette has been updated.
            self.notify_all_panes(cx);
            self.pane_tabs_fp.clear();
            if let Some(sidebar) = &self.sidebar_panel {
                sidebar.update(cx, |_, cx| cx.notify());
            }
            if let Some(inspector) = &self.inspector_host {
                inspector.update(cx, |_, cx| cx.notify());
            }
            if let Some(dock) = &self.dock_host {
                dock.update(cx, |_, cx| cx.notify());
            }
        }
        if let Some((pane, path, select_all)) = self.pending_rename.clone() {
            let needs_scroll = self
                .state
                .tab_states
                .get(&pane)
                .is_some_and(|ts| ts.selection.scroll_to_selected);
            if needs_scroll && self.scroll_selected_into_view(pane, gpui::ScrollStrategy::Nearest) {
                if let Some(ts) = self.state.tab_states.get_mut(&pane) {
                    ts.selection.scroll_to_selected = false;
                }
            }
            let ready = self.state.tab_states.get(&pane).is_some_and(|ts| {
                if self
                    .tab_data_for(pane)
                    .is_some_and(|tab| tab.view_mode == atlas_model::settings::ViewMode::Miller)
                {
                    return ts
                        .miller
                        .columns
                        .get(ts.miller.focused)
                        .and_then(|col| {
                            col.selection
                                .keyboard_cursor
                                .or_else(|| col.selection.selected.iter().copied().next())
                                .and_then(|idx| col.entries.get(idx))
                        })
                        .is_some_and(|entry| entry.path() == path);
                }
                let cursor = ts
                    .selection
                    .keyboard_cursor
                    .or_else(|| ts.selection.selected.iter().copied().next());
                let tree = self.selection_is_tree(pane);
                let cursor_path = cursor.and_then(|idx| ts.selection_path(tree, idx));
                !ts.selection.scroll_to_selected && cursor_path.is_some_and(|p| p == path)
            });
            if ready {
                self.pending_rename = None;
                self.state.focused_tile = pane;
                self.begin_rename(window, cx);
                if select_all {
                    if let Some(edit) = self.rename_edit.as_mut() {
                        let len = edit.input.read(cx).value().chars().count() as u32;
                        edit.initial_select_chars = Some(len);
                    }
                }
            }
        }
        // (Rename-profile is now a normal overlay layer rendered by `render_overlays`
        // + focused via the overlay-focus arbiter; no render-time dialog open.)
        cx.set_reduce_motion(self.still());
        let (fg, _muted, _status_border, root_bg) = {
            let t = cx.theme();
            (t.foreground, t.muted_foreground, t.border, t.background)
        };
        // Breathing room so cards never touch the window edges.
        let inset = px(crate::ui::dock::GUTTER);
        let caption_height =
            inset + crate::ui::rem_px(kit::TOOLBAR_HEIGHT).to_pixels(window.rem_size());
        let still = self.still() || suppress_resize_animations;
        self.sync_linux_window_decorations(window, cx);
        let show_client_titlebar = self.show_client_titlebar(window);
        let center_content = {
            let _perf = crate::perf::span("app.render.center_dock");
            // Host the dock in its own view so split/resize animations
            // (`request_animation_frame`) re-render only the dock, not all of App.
            // Focus is owned exclusively by `sync_overlay_focus` (avoiding focus
            // ping-pong between untracked FilePanel handles and the App root).
            crate::ui::layout_region::layout_region(
                "dock",
                self.ensure_dock_host(cx).into_any_element(),
            )
            .into_any_element()
        };
        // A sidebar that no longer fits slides away even while the window is being resized.
        let (sidebar, taken) = self.render_sidebar_slot(self.still(), window, cx);
        let sidebar_resizer = (self.sidebar_open() && !crate::perf::skip_sidebar()).then(|| {
            div()
                .absolute()
                .left(-px(6.))
                .top_0()
                .w(px(12.))
                .h_full()
                .cursor_col_resize()
                .block_mouse_except_scroll()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseDownEvent, _window, cx| {
                        this.sidebar_resize = Some(crate::app::SidebarResizeState {
                            start_x: f32::from(ev.position.x),
                            start_width: this.state.settings.sidebar_width,
                        });
                        cx.stop_propagation();
                    }),
                )
        });
        let inspector = self.render_inspector_slot(still, room - taken, window, cx);
        let overlays = if crate::perf::skip_overlays() {
            crate::perf::count("render.overlays.skipped");
            Vec::new()
        } else {
            crate::perf::count("render.overlays");
            let _perf = crate::perf::span("app.render.overlays");
            self.render_overlays(window, cx)
                .into_iter()
                .map(|el| {
                    crate::ui::layout_region::layout_region("overlays", el).into_any_element()
                })
                .collect()
        };
        // While a modal owns the keyboard (an overlay or inline rename), drop the
        // "Atlas" key context so its nav/open shortcuts don't resolve and fire on the
        // file pane behind the overlay. The overlay's own `capture_key_down` (and the
        // focused input) drive the keys instead.
        // Single source of truth (includes the right-click menu + rename overlay,
        // which were previously missing — that let arrow keys reach the pane).
        let key_ctx = if self.modal_overlay_active() {
            "AtlasModal"
        } else {
            "Atlas"
        };

        let view = cx.entity();
        let mouse_back_view = view.clone();
        let mouse_forward_view = view.clone();

        v_flex()
            .size_full()
            // gpui-component's Root already paints `background` under this view.
            // Painting a translucent canvas twice would double its density.
            .when(root_bg.alpha >= 0.999, |s| s.bg(root_bg))
            .relative()
            .text_color(fg)
            .text_sm()
            .font_family(self.state.settings.font_family.clone())
            .key_context(key_ctx)
            .track_focus(&self.focus_handle)
            .on_modifiers_changed({
                let view = view.clone();
                move |_ev, window, cx| {
                    window.refresh();
                    view.update(cx, |_, cx| cx.notify());
                }
            })
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                move |_ev, _window, cx| {
                    mouse_back_view.update(cx, |this, cx| {
                        let tile = this.state.focused_tile;
                        this.navigate_back(tile);
                        cx.notify();
                    });
                    cx.stop_propagation();
                },
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                move |_ev, _window, cx| {
                    mouse_forward_view.update(cx, |this, cx| {
                        let tile = this.state.focused_tile;
                        this.navigate_forward(tile);
                        cx.notify();
                    });
                    cx.stop_propagation();
                },
            )
            .on_action(cx.listener(|this, _: &crate::NavUp, _w, cx| {
                this.nav_up(false, false);
                this.notify_pane(this.state.focused_tile, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::NavDown, _w, cx| {
                this.nav_down(false, false);
                this.notify_pane(this.state.focused_tile, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::ExtendUp, _w, cx| {
                this.nav_up(true, false);
                this.notify_pane(this.state.focused_tile, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::ExtendDown, _w, cx| {
                this.nav_down(true, false);
                this.notify_pane(this.state.focused_tile, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::NavHome, _w, cx| {
                this.nav_home(false, false);
                this.notify_pane(this.state.focused_tile, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::NavEnd, _w, cx| {
                this.nav_end(false, false);
                this.notify_pane(this.state.focused_tile, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::NavPageUp, _w, cx| {
                this.nav_page(false, false, false);
                this.notify_pane(this.state.focused_tile, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::NavPageDown, _w, cx| {
                this.nav_page(true, false, false);
                this.notify_pane(this.state.focused_tile, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::OpenSelected, _w, cx| {
                this.open_cursor();
                this.notify_pane(this.state.focused_tile, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::SelectAllItems, _w, cx| {
                this.process_actions(vec![Action::SelectAll]);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::RenameSelected, window, cx| {
                this.begin_rename(window, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::NewTab, _w, cx| {
                this.process_actions(vec![Action::NewTabFocused]);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::CloseTab, _w, cx| {
                this.process_actions(vec![Action::CloseFocusedTab]);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::NextTab, _w, cx| {
                this.focus_next_tab();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::PrevTab, _w, cx| {
                this.focus_prev_tab();
                cx.notify();
            }))
            // Phase D: overlays / panels / toggles.
            .on_action(cx.listener(|this, _: &crate::OpenPalette, _w, cx| {
                this.process_actions(vec![Action::OpenPalette]);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::OpenGotoBar, _w, cx| {
                this.process_actions(vec![Action::OpenGotoBar]);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::OpenSearchInPlace, _w, cx| {
                this.process_actions(vec![Action::OpenSearchInPlace]);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::ViewModeDetails, _w, cx| {
                this.process_actions(vec![Action::SetViewMode(ViewMode::Details)]);
                this.flush_dirty_panes(cx);
            }))
            .on_action(cx.listener(|this, _: &crate::ViewModeGrid, _w, cx| {
                this.process_actions(vec![Action::SetViewMode(ViewMode::Grid)]);
                this.flush_dirty_panes(cx);
            }))
            .on_action(cx.listener(|this, _: &crate::ViewModeList, _w, cx| {
                this.process_actions(vec![Action::SetViewMode(ViewMode::List)]);
                this.flush_dirty_panes(cx);
            }))
            .on_action(cx.listener(|this, _: &crate::ViewModeMiller, _w, cx| {
                this.process_actions(vec![Action::SetViewMode(ViewMode::Miller)]);
                this.flush_dirty_panes(cx);
            }))
            .on_action(cx.listener(|this, _: &crate::ZoomIn, _w, cx| {
                this.process_actions(vec![crate::input::action::Action::ZoomIn]);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::ZoomOut, _w, cx| {
                this.process_actions(vec![crate::input::action::Action::ZoomOut]);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::ZoomReset, _w, cx| {
                this.process_actions(vec![crate::input::action::Action::ZoomReset]);
                cx.notify();
            }))
            // Type-to-filter: plain characters typed while no text field has focus
            // open/extend the focused pane's local fuzzy filter. Captured at the
            // window root because keyboard focus often rests on untracked handles
            // (Dock panels), so per-pane listeners never see these keys.
            .capture_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, window, cx| {
                if gpui_component::menu::in_popup_menu(window) {
                    return;
                }
                let editing_shortcut = this.command_shortcut_capture.is_some();
                if this.handle_global_command_shortcut_key(ev, window, cx) {
                    cx.stop_propagation();
                    // Command shortcuts (selection.next/previous/etc.) mutate a pane's
                    // TabState directly and have no `cx` of their own — without this the
                    // focused pane's `.cached()` file view never lands in `dirty_views`,
                    // so keyboard nav appears to "lag" until an unrelated repaint catches
                    // the accumulated cursor moves up.
                    if !editing_shortcut && this.ctx_menu.is_none() {
                        this.notify_pane(this.state.focused_tile, cx);
                    }
                    cx.notify();
                    return;
                }
                let pane_filter_active = this
                    .state
                    .tab_states
                    .get(&this.state.focused_tile)
                    .is_some_and(|ts| ts.search.active);
                if this.state.settings.vim_mode
                    && !pane_filter_active
                    && crate::input::shortcuts::is_vim_navigation_key(
                        ev.keystroke.key.as_str(),
                        ev.keystroke.modifiers.shift,
                    )
                {
                    return;
                }
                this.handle_global_type_to_filter(ev, window, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::ToggleInspector, _w, cx| {
                this.process_actions(vec![Action::ToggleInspector]);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::ToggleSidebar, window, cx| {
                let _ = window;
                this.process_actions(vec![Action::ToggleSidebar]);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::ToggleHidden, _w, cx| {
                this.process_actions(vec![Action::ToggleHidden]);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::OpenSettings, _w, cx| {
                this.process_actions(vec![Action::OpenSettings]);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::OpenExtManager, _w, cx| {
                this.process_actions(vec![Action::OpenExtManager]);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::CloseOverlays, _w, cx| {
                this.process_actions(vec![Action::CloseOverlays]);
                this.notify_pane(this.state.focused_tile, cx);
                cx.notify();
            }))
            // Phase D: pane structure.
            .on_action(cx.listener(|this, _: &crate::CloseFocusedPane, _w, cx| {
                this.process_actions(vec![Action::CloseFocusedPane]);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::FocusNextPane, _w, cx| {
                this.process_actions(vec![Action::FocusNextPane]);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::SplitHorizontal, _w, cx| {
                this.process_actions(vec![Action::SplitHorizontalFocused]);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::SplitVertical, _w, cx| {
                this.process_actions(vec![Action::SplitVerticalFocused]);
                cx.notify();
            }))
            // Phase D: history / location / refresh.
            .on_action(cx.listener(|this, _: &crate::Undo, _w, cx| {
                this.process_actions(vec![Action::Undo]);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::Redo, _w, cx| {
                this.process_actions(vec![Action::Redo]);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::RefreshTab, _w, cx| {
                let t = this.state.focused_tile;
                this.process_actions(vec![Action::Refresh(t)]);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::EditLocation, _w, cx| {
                this.open_location_finder_or_editor();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::NavBack, _w, cx| {
                let t = this.state.focused_tile;
                this.process_actions(vec![Action::NavigateBack(t)]);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::NavForward, _w, cx| {
                let t = this.state.focused_tile;
                this.process_actions(vec![Action::NavigateForward(t)]);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::NavParent, _w, cx| {
                let t = this.state.focused_tile;
                this.process_actions(vec![Action::NavigateUp(t)]);
                cx.notify();
            }))
            // Phase D: clipboard / delete on the current selection.
            .on_action(cx.listener(|this, _: &crate::DeleteToTrash, _w, cx| {
                if this
                    .state
                    .active_tab_data()
                    .map_or(false, |t| t.location.is_archive())
                {
                    this.toast_error(rust_i18n::t!("root_delete_archive_error").into());
                    cx.notify();
                    return;
                }
                let paths = this.selected_paths();
                if !paths.is_empty() {
                    this.process_actions(vec![Action::Delete {
                        paths,
                        to_trash: true,
                    }]);
                }
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::DeletePermanent, _w, cx| {
                if this
                    .state
                    .active_tab_data()
                    .map_or(false, |t| t.location.is_archive())
                {
                    this.toast_error(rust_i18n::t!("root_delete_archive_error").into());
                    cx.notify();
                    return;
                }
                let paths = this.selected_paths();
                if !paths.is_empty() {
                    this.process_actions(vec![Action::Delete {
                        paths,
                        to_trash: false,
                    }]);
                }
                cx.notify();
            }))
            .on_action(
                cx.listener(|this, _: &gpui_component::input::Copy, _w, cx| {
                    this.copy_focused();
                    cx.notify();
                }),
            )
            .on_action(cx.listener(|this, _: &gpui_component::input::Cut, _w, cx| {
                this.cut_focused();
                cx.notify();
            }))
            .on_action(
                cx.listener(|this, _: &gpui_component::input::Paste, _w, cx| {
                    this.paste_focused();
                    cx.notify();
                }),
            )
            .on_drop::<crate::ui::sidebar_bookmarks::BookmarkDrag>(cx.listener(
                |this, drag, window, cx| {
                    this.remove_bookmark_reference(drag, window.mouse_position());
                    cx.notify();
                },
            ))
            .on_drop::<DraggedCloudFiles>(cx.listener(|this, drag, window, cx| {
                #[cfg(feature = "provider-host")]
                this.drop_cloud_files(drag, window.mouse_position(), window.modifiers().shift);
                #[cfg(not(feature = "provider-host"))]
                let _ = (this, drag, window);
                cx.stop_propagation();
                cx.notify();
            }))
            // Behind the workspace: foreground controls block caption hit testing,
            // while padding and gaps stay draggable even in very narrow splits.
            // The files stay in reach while they are filtered or renamed, and so does the window.
            .children(
                (show_client_titlebar
                    && matches!(
                        self.active_claim(),
                        None | Some(OverlayClaim::SearchFilter | OverlayClaim::InlineRename)
                    ))
                .then(|| crate::ui::window_chrome::drag_region(caption_height)),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_h(px(0.))
                    .p(inset)
                    .child(sidebar)
                    .child(
                        v_flex()
                            .relative()
                            .flex_1()
                            .h_full()
                            .min_w(px(0.))
                            .child(div().flex_1().min_h_0().child(center_content))
                            .children(self.render_private_session_bar(cx))
                            .children(sidebar_resizer),
                    )
                    .children(inspector),
            )
            // Phase5: overlay layers (goto bar, palette, settings, paste conflict, …).
            .children(self.render_hidden_operation_notices(window, cx))
            .children(overlays)
            // Phase C: global rubber-band motor (invisible canvas, registers window-wide
            // mouse move/up listeners that fire even outside the pane hitbox).
            .child(rubber_layer(cx.entity()))
            .child(ctrl_scroll_layer(cx.entity()))
            .child({
                let view = cx.entity();
                gpui::canvas(
                    |_, _, _| {},
                    move |_, _, _, cx| {
                        if !view.read(cx).view_scroll_pending.is_empty() {
                            view.update(cx, |this, cx| this.apply_view_scroll(cx));
                        }
                    },
                )
                .absolute()
                .size(px(0.0))
            })
            .children(self.render_drag_hover_blink(window, cx))
            .child(drag_hover_layer(cx.entity()))
            .children(show_client_titlebar.then(|| {
                use crate::ui::window_chrome::{window_controls, Control};
                window_controls(&Control::ALL, window, cx)
            }))
    }
}

/// Shared Ctrl+scroll handler for every pane container. Plain scrolls are ignored
/// (the virtualized list scrolls itself); Ctrl+scroll routes to `pane_ctrl_scroll`.
pub(crate) fn ctrl_scroll(
    ev: &gpui::ScrollWheelEvent,
    pane_id: TabId,
    view: &Entity<App>,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    if !(ev.modifiers.control || ev.modifiers.platform) {
        return;
    }
    window.prevent_default();
    cx.stop_propagation();
    let dy = match ev.delta {
        gpui::ScrollDelta::Pixels(p) => f32::from(p.y),
        gpui::ScrollDelta::Lines(l) | gpui::ScrollDelta::PreciseLines(l) => l.y,
    };
    if dy == 0.0 {
        return;
    }
    view.update(cx, |this, cx| {
        this.pane_ctrl_scroll(pane_id, dy);
        cx.notify();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn side_panels_yield_before_the_panes() {
        // Room for everything.
        assert_eq!(side_panels(1200.0, 220.0, true, 1, 1.0), (true, 936.0));
        // Half a laptop screen, two panes and a preview: the sidebar leaves.
        assert_eq!(side_panels(756.0, 220.0, true, 2, 1.0), (false, 244.0));
        assert!(side_panels(756.0, 220.0, false, 2, 1.0).0);
        // Drawn larger, everything needs more room.
        assert!(side_panels(700.0, 220.0, true, 1, 1.0).0);
        assert!(!side_panels(700.0, 330.0, true, 1, 1.5).0);
    }
}
