//! Header of a pane. First row: history, path, tools and the filter field. Second
//! row: the folder's name with a live summary, the view switcher and its options.

use crate::app::App;
use crate::input::action::Action;
use crate::ui::dock::drag::{tab_drag_entity, TabDrag};
use crate::ui::drag_hover::{
    drag_hover_recorder, drag_hover_recorder_with_drop, location_drop_command, DragHoverCommand,
    DragHoverId, DragHoverKind,
};
use crate::ui::humanize;
use crate::ui::icons::{icon, AtlasIcon};
use crate::ui::kit::{self, Ink, Segment, SegmentLabels, GLIDE, TOOLBAR_HEIGHT, TOOL_SIZE};
use crate::ui::motion::MotionFeedbackExt as _;
use crate::ui::surface::{chrome_ui_font, line_width, shape_text};
use crate::ui::tooltips::shortcut_tooltip;
use crate::ui::{rem_px, BASE_PX};
use atlas_model::file_entry::{place_name, SortColumn, SortDir};
use atlas_model::location::Location;
use atlas_model::pane::{FolderOrder, TabId};
use atlas_model::settings::ViewMode;
use atlas_model::tab::{GroupBy, LoadState, SearchStatus};
use gpui::prelude::*;
use gpui::ColorExt as _;
use gpui::{
    div, px, AnimationExt as _, AnyElement, Bounds, Context, Div, Entity, FontWeight, Keystroke,
    MouseButton, Pixels, SharedString, Stateful, Window,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::InputState;
use gpui_component::menu::{ContextMenuExt, DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_component::slider::{Slider, SliderEvent, SliderState, SliderValue};
use gpui_component::tooltip::Tooltip;
use gpui_component::{h_flex, v_flex, ElementExt, Icon, Sizable as _};
use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;

const TITLE_HEIGHT: f32 = 40.0;
/// Below these sizes the title row folds into the toolbar.
const COMPACT_WIDTH: f32 = 420.0;
const COMPACT_HEIGHT: f32 = 320.0;
/// Below this width the buttons touch, and the forward arrow leaves its place to the title.
const CROWDED_WIDTH: f32 = 260.0;
/// Below this width what is left of the title could not be read: it keeps a row of its own.
const UNTITLED_WIDTH: f32 = 200.0;
/// Below this width the back arrow and the preview's button, which have a shortcut, make room for
/// the others beside the window buttons.
const TIGHT_WIDTH: f32 = 160.0;
/// Below this width the view switcher stops spelling out the current view.
const NARROW_WIDTH: f32 = 620.0;
const FILTER_WIDTH: f32 = 210.0;

const CRUMB_TEXT: f32 = 13.0;
const CRUMB_PAD: f32 = 6.0;
const CRUMB_MAX: f32 = 180.0;
const CRUMB_CHEVRON: f32 = 14.0;
const CRUMB_ICON: f32 = 22.0;
/// Below this room the path gives its icon's place to the folder's name.
const CRUMB_ICON_ROOM: f32 = 180.0;
/// The menu that holds the first folders of a path when they do not fit.
const CRUMBS_HIDDEN: f32 = 22.0;
/// Ancestors shown before the current folder; the rest waits behind "…".
const CRUMB_ANCESTORS: usize = 3;

const VIEWS: [(ViewMode, AtlasIcon, &str); 5] = [
    (ViewMode::Grid, AtlasIcon::Grid, "view_grid"),
    (ViewMode::Details, AtlasIcon::Details, "view_details"),
    (ViewMode::Miller, AtlasIcon::Columns, "view_columns"),
    (ViewMode::List, AtlasIcon::List, "view_list"),
    (ViewMode::Tree, AtlasIcon::TreeStructure, "view_tree"),
];

/// One step of the path. Ghosts are the deeper folders this pane just came from.
#[derive(Clone)]
struct Crumb {
    label: SharedString,
    location: Location,
    /// Folder whose children the chevron before this crumb lists.
    parent: Option<PathBuf>,
    ghost: bool,
}

impl Crumb {
    fn new(label: impl Into<SharedString>, location: Location) -> Self {
        Self {
            label: label.into(),
            location,
            parent: None,
            ghost: false,
        }
    }

    fn dir(label: impl Into<SharedString>, dir: &Path, parent: Option<PathBuf>) -> Self {
        Self {
            parent,
            ..Self::new(label, Location::Directory(dir.to_path_buf()))
        }
    }
}

struct PaneFilter {
    input: Entity<InputState>,
    active: bool,
    filtering: bool,
    status: Option<SharedString>,
    error: Option<SharedString>,
}

struct NavButton {
    id: &'static str,
    glyph: AtlasIcon,
    enabled: bool,
    action: Action,
    hover: DragHoverCommand,
    title: &'static str,
    desc: &'static str,
    shortcut: &'static [&'static str],
}

impl App {
    /// Shown and not slid away. Both settings close it, so they share one state.
    pub(crate) fn sidebar_open(&self) -> bool {
        self.state.settings.show_sidebar
            && !self.state.settings.sidebar_collapsed
            && !self.sidebar_squeezed
    }

    pub(crate) fn render_pane_header(
        &mut self,
        pane: TabId,
        tabs: usize,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ink = kit::ink(cx);
        // Beside the pane that has the keyboard, like the title of a window behind another.
        let mut title = ink;
        if self.state.focused_tile != pane {
            title.fg = title.muted;
        }
        let zoom = f32::from(window.rem_size()) / BASE_PX;
        let instant = self.still();
        let width = f32::from(bounds.size.width) / zoom;
        let compact =
            width < COMPACT_WIDTH || f32::from(bounds.size.height) / zoom < COMPACT_HEIGHT;
        let clearance = if self.show_client_titlebar(window) {
            crate::ui::window_chrome::controls_clearance(bounds, window.viewport_size().width, zoom)
        } else {
            px(0.0)
        };
        let top = f32::from(bounds.top()) < crate::ui::dock::GUTTER + TOOLBAR_HEIGHT * zoom;
        let at_left = top && f32::from(bounds.left()) < 100.0 * zoom;
        let free = width - f32::from(clearance) / zoom;
        let crowded = free < CROWDED_WIDTH;
        let untitled = free < UNTITLED_WIDTH;
        let tight = free < TIGHT_WIDTH;
        let at_right = top
            && self
                .dock_root_bounds
                .is_some_and(|dock| bounds.right() >= dock.right() - px(2.0));
        let several_panes = self.state.all_pane_tile_ids().len() > tabs;
        // The previous header's drop targets go; the new ones register as they prepaint.
        self.pending_drag_hover_targets.retain(|target| {
            !matches!(
                target.id,
                DragHoverId::Breadcrumb(tab, _) | DragHoverId::Chrome(_, tab) if tab == pane
            )
        });

        self.sync_pane_visibility(pane);
        let filter = self.sync_pane_filter(pane, window, cx);
        let view = cx.entity();

        // The sidebar's own button slides away with it; this one takes over.
        let sidebar_button = kit::glide(
            "header-sidebar",
            if at_left && !self.sidebar_open() {
                1.0
            } else {
                0.0
            },
            GLIDE,
            instant,
            window,
            cx,
        );
        let toolbar = h_flex()
            .id("pane-toolbar")
            .w_full()
            .h(rem_px(TOOLBAR_HEIGHT))
            .flex_none()
            .pl(rem_px(10.0))
            .pr(px(10.0 * zoom) + clearance)
            .gap(rem_px(if crowded { 0.0 } else { 4.0 }))
            .items_center()
            .when(sidebar_button > 0.01, |s| {
                let open = view.clone();
                s.child(
                    div()
                        .flex_none()
                        .w(rem_px(TOOL_SIZE * sidebar_button))
                        .overflow_hidden()
                        .opacity(sidebar_button.min(1.0))
                        .child(
                            kit::tool_button(
                                "header-show-sidebar",
                                AtlasIcon::SidebarSimple,
                                false,
                                true,
                                cx,
                            )
                            .aria_label(rust_i18n::t!("sidebar_expand"))
                            .tooltip(tip("sidebar_expand"))
                            .on_mouse_down(
                                MouseButton::Left,
                                move |_, _, cx| {
                                    open.update(cx, |this, cx| {
                                        this.process_actions(vec![Action::ToggleSidebar]);
                                        cx.notify();
                                    });
                                },
                            ),
                        ),
                )
            })
            .children(
                self.render_history_buttons(pane, cx)
                    .into_iter()
                    .take(if tight {
                        0
                    } else if crowded {
                        1
                    } else {
                        2
                    }),
            )
            .child(if untitled {
                div().flex_1().into_any_element()
            } else {
                let view = view.clone();
                let crumbs = div()
                    .flex_1()
                    .min_w(px(0.0))
                    .h_full()
                    .child(
                        kit::measured(move |bounds, window, cx| {
                            view.update(cx, |this, cx| {
                                let width = f32::from(bounds.size.width);
                                this.render_crumbs(pane, width, title, window, cx)
                            })
                        })
                        .size_full(),
                    )
                    .into_any_element();
                if compact {
                    self.with_pane_marks(pane, crumbs, instant, title, cx)
                } else {
                    crumbs
                }
            })
            .children(self.render_pane_tools(pane, cx))
            .child(self.render_filter(pane, filter, free, ink, instant, window, cx))
            .when(compact, |s| {
                s.child(self.render_view_options(pane, true, window, cx))
            })
            .when(at_right && !tight, |s| {
                let toggle = view.clone();
                let on = self.state.settings.show_inspector;
                s.child(
                    kit::tool_button(
                        "header-inspector",
                        AtlasIcon::SidebarSimpleRight,
                        on,
                        true,
                        cx,
                    )
                    .aria_label(rust_i18n::t!("cmd_view_inspector_title"))
                    .tooltip(tip("cmd_view_inspector_title"))
                    .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                        toggle.update(cx, |this, cx| {
                            this.process_actions(vec![Action::ToggleInspector]);
                            cx.notify();
                        });
                    }),
                )
            })
            .when(clearance > px(0.0), |s| {
                s.child(crate::ui::window_chrome::divider(clearance, zoom, cx))
            })
            .when(several_panes && tabs == 1, |s| {
                let close = view.clone();
                s.child(
                    kit::tool_button("header-close", AtlasIcon::X, false, true, cx)
                        .aria_label(rust_i18n::t!("cmd_pane_close_title"))
                        .tooltip(tip("cmd_pane_close_title"))
                        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                            close.update(cx, |this, cx| {
                                this.process_actions(vec![Action::CloseTab(pane)]);
                                cx.notify();
                            });
                        }),
                )
            });

        let focus = view.clone();
        v_flex()
            .id("pane-header")
            .w_full()
            .flex_none()
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                focus.update(cx, |this, cx| {
                    if this.state.focused_tile != pane {
                        this.activate_tab(pane);
                        cx.notify();
                    }
                });
            })
            .child(toolbar)
            .when(!compact || untitled, |s| {
                let row = h_flex()
                    .w_full()
                    .h(rem_px(TITLE_HEIGHT))
                    .flex_none()
                    .pl(rem_px(16.0))
                    .pr(rem_px(10.0))
                    .gap(rem_px(12.0))
                    .items_center()
                    .child(self.render_title(pane, instant, title, cx));
                if compact {
                    return s.child(row);
                }
                s.child(
                    row.child(
                        h_flex()
                            .flex_none()
                            .gap(rem_px(4.0))
                            .items_center()
                            .on_prepaint_child(crate::ui::overlays::guide_anchor(
                                crate::ui::overlays::ANCHOR_VIEWS,
                                &view,
                            ))
                            .child(self.render_view_switcher(
                                pane,
                                width >= NARROW_WIDTH,
                                instant,
                                window,
                                cx,
                            ))
                            .child(self.render_view_options(pane, false, window, cx)),
                    ),
                )
            })
            .into_any_element()
    }

    /// Mirror the per-tab toggles into the tab state, whose cached filtering and
    /// counts read them.
    fn sync_pane_visibility(&mut self, pane: TabId) {
        let Some((files, folders, branch)) = self
            .tab_data_for(pane)
            .map(|tab| (tab.show_files, tab.show_folders, tab.is_branch_view))
        else {
            return;
        };
        if let Some(state) = self.state.tab_states.get_mut(&pane) {
            state.set_visibility(files, folders);
            state.is_branch_view = branch;
            state.refresh_miller_visibility();
        }
    }

    fn sync_pane_filter(
        &mut self,
        pane: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> PaneFilter {
        let query = self
            .state
            .tab_states
            .get(&pane)
            .map(|state| state.search.query.clone())
            .unwrap_or_default();
        let input = self
            .search_inputs
            .entry(pane)
            .or_insert_with(|| {
                crate::ui::text_input::single_line(
                    window,
                    cx,
                    rust_i18n::t!("filter_placeholder").into_owned(),
                    query.clone(),
                )
            })
            .clone();
        let value = input.read(cx).value().to_string();
        if let Some(state) = self.state.tab_states.get_mut(&pane) {
            // `sync_overlay_focus` keeps the keyboard in the field while the filter is active.
            state.search.focus = false;
            if value != query {
                state.search.active |= !value.is_empty();
                state.search.query.clone_from(&value);
            }
        }
        if value != query {
            self.refresh_search_in_place(pane);
        }
        let Some(state) = self.state.tab_states.get_mut(&pane) else {
            return PaneFilter {
                input,
                active: false,
                filtering: false,
                status: None,
                error: None,
            };
        };
        let active = state.search.active;
        let filtering = active && !value.trim().is_empty();
        let error = state.search.error.clone().map(SharedString::from);
        let status = if error.is_some() {
            Some("!".into())
        } else if state.search.status == SearchStatus::Searching {
            Some("…".into())
        } else if filtering {
            Some(humanize::grouped(state.visible_indices().len() as u64).into())
        } else {
            None
        };
        PaneFilter {
            input,
            active,
            filtering,
            status,
            error,
        }
    }

    fn render_history_buttons(&self, pane: TabId, cx: &mut Context<Self>) -> [AnyElement; 2] {
        let (back, forward) = self.tab_data_for(pane).map_or((false, false), |tab| {
            (!tab.history.is_empty(), !tab.history_forward.is_empty())
        });
        let recent: Vec<(SharedString, Location)> = self
            .recent_locations_for_pane(pane)
            .into_iter()
            .map(|location| (self.location_label(&location), location))
            .collect();
        [
            NavButton {
                id: "pane-back",
                glyph: AtlasIcon::CaretLeft,
                enabled: back,
                action: Action::NavigateBack(pane),
                hover: DragHoverCommand::NavigateBack(pane),
                title: "tooltip_nav_back_title",
                desc: "tooltip_nav_back_desc",
                shortcut: &["alt-left"],
            },
            NavButton {
                id: "pane-forward",
                glyph: AtlasIcon::CaretRight,
                enabled: forward,
                action: Action::NavigateForward(pane),
                hover: DragHoverCommand::NavigateForward(pane),
                title: "tooltip_nav_forward_title",
                desc: "tooltip_nav_forward_desc",
                shortcut: &["alt-right"],
            },
        ]
        .map(|button| nav_button(button, pane, cx.entity(), recent.clone(), cx))
    }

    fn render_pane_tools(&self, pane: TabId, cx: &mut Context<Self>) -> Option<AnyElement> {
        let watcher_failed = self.watcher_failed(pane);
        let commands = self.pinned_header_commands(cx);
        if !watcher_failed && commands.is_empty() {
            return None;
        }
        let view = cx.entity();
        Some(
            h_flex()
                .flex_none()
                .gap(rem_px(4.0))
                .items_center()
                .when(watcher_failed, |s| {
                    let view = view.clone();
                    s.child(
                        kit::tool_button(
                            "watcher-refresh",
                            AtlasIcon::ArrowClockwise,
                            false,
                            true,
                            cx,
                        )
                        .aria_label(rust_i18n::t!("watcher_auto_refresh_disabled_help"))
                        .tooltip(tip("watcher_auto_refresh_disabled_help"))
                        .on_mouse_down(
                            MouseButton::Left,
                            move |_, _, cx| {
                                view.update(cx, |this, cx| {
                                    this.process_actions(vec![Action::Refresh(pane)]);
                                    this.notify_all_panes(cx);
                                    cx.notify();
                                });
                            },
                        ),
                    )
                })
                .children(commands.into_iter().map(|(id, title, glyph)| {
                    let view = view.clone();
                    kit::tool_button(
                        SharedString::from(format!("pinned-{id}")),
                        glyph,
                        false,
                        true,
                        cx,
                    )
                    .aria_label(title.clone())
                    .tooltip(move |window, cx| Tooltip::new(title.clone()).build(window, cx))
                    .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                        view.update(cx, |this, cx| {
                            this.run_pinned_header_command(pane, &id, cx);
                            this.notify_all_panes(cx);
                            cx.notify();
                        });
                    })
                }))
                .into_any_element(),
        )
    }

    /// The name of the open folder.
    pub(crate) fn pane_title(&self, pane: TabId) -> SharedString {
        self.location_crumbs(pane)
            .into_iter()
            .rev()
            .find(|crumb| !crumb.ghost)
            .map_or_else(
                || rust_i18n::t!("fallback_tab_title").to_string().into(),
                |crumb| crumb.label,
            )
    }

    fn pane_loading(&self, pane: TabId) -> bool {
        self.state.tab_states.get(&pane).is_some_and(|state| {
            matches!(state.load_state, LoadState::Loading)
                || state
                    .miller
                    .columns
                    .iter()
                    .any(|column| matches!(column.load_state, LoadState::Loading))
        }) || self.tree_loading.iter().any(|(tab, _)| *tab == pane)
    }

    /// A folder without a live watcher no longer refreshes by itself.
    pub(crate) fn watcher_failed(&self, pane: TabId) -> bool {
        self.tab_data_for(pane)
            .is_some_and(|tab| matches!(tab.location, Location::Directory(_)))
            && !self.watchers.contains_key(&pane)
    }

    /// The magnifier opens in place into a field, like the Finder's.
    fn render_filter(
        &self,
        pane: TabId,
        filter: PaneFilter,
        width: f32,
        ink: Ink,
        instant: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = kit::glide(
            "header-filter",
            if filter.active { 1.0 } else { 0.0 },
            GLIDE,
            instant,
            window,
            cx,
        );
        let field = FILTER_WIDTH.min(width * 0.45).max(TOOL_SIZE);
        let view = cx.entity();
        let search = view.clone();
        let tint = if filter.filtering {
            ink.accent
        } else {
            ink.fg.opacity(0.82)
        };
        h_flex()
            .id("pane-filter")
            .flex_none()
            .h(rem_px(TOOL_SIZE))
            .w(rem_px(TOOL_SIZE + (field - TOOL_SIZE) * open))
            .overflow_hidden()
            .items_center()
            .rounded(rem_px(TOOL_SIZE * 0.5))
            .bg(ink.fill.opacity(open.clamp(0.0, 1.0)))
            .block_mouse_except_scroll()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.activate_tab(pane);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .when(filter.active, |s| {
                s.capture_key_down(cx.listener(
                    move |this, ev: &gpui::KeyDownEvent, _window, cx| {
                        match ev.keystroke.key.as_str() {
                            "escape" => {
                                this.activate_tab(pane);
                                this.process_actions(vec![Action::CloseSearchInPlace]);
                            }
                            "enter" => this.open_cursor(),
                            "down" => this.nav_down(false, false),
                            "up" => this.nav_up(false, false),
                            _ => return,
                        }
                        this.notify_pane(pane, cx);
                        cx.stop_propagation();
                        cx.notify();
                    },
                ))
            })
            .child(
                div()
                    .id("filter-open")
                    .role(gpui::Role::Button)
                    .aria_label(rust_i18n::t!("tooltip_filter_files"))
                    .flex()
                    .flex_none()
                    .size(rem_px(TOOL_SIZE))
                    .items_center()
                    .justify_center()
                    .rounded(rem_px(kit::ROW_RADIUS))
                    .when(!filter.active, |s| {
                        s.hover(move |s| s.bg(ink.hover))
                            .active(move |s| s.bg(ink.pressed))
                            .tooltip(tip("tooltip_filter_files"))
                            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                                search.update(cx, |this, cx| {
                                    this.activate_tab(pane);
                                    this.process_actions(vec![Action::OpenSearchInPlace]);
                                    cx.notify();
                                });
                            })
                    })
                    .child(icon(AtlasIcon::Search, 15.0, tint)),
            )
            // There from the first frame: what is typed before it has opened must reach it.
            .when(filter.active || open > 0.02, |s| {
                s.child(
                    h_flex()
                        .flex_1()
                        .min_w(px(0.0))
                        .items_center()
                        .gap(rem_px(4.0))
                        .pr(rem_px(8.0))
                        .opacity(open.clamp(0.0, 1.0))
                        .child(
                            div().flex_1().min_w(px(0.0)).child(
                                crate::ui::text_input::flat(&filter.input)
                                    .xsmall()
                                    .px_0()
                                    .text_size(rem_px(CRUMB_TEXT)),
                            ),
                        )
                        .children(filter.status.map(|status| {
                            div()
                                .id("filter-status")
                                .flex_none()
                                .text_size(rem_px(11.5))
                                .text_color(if filter.error.is_some() {
                                    gpui::red()
                                } else {
                                    ink.muted
                                })
                                .when_some(filter.error, |s, error| {
                                    s.tooltip(move |window, cx| {
                                        Tooltip::new(error.clone()).build(window, cx)
                                    })
                                })
                                .child(status)
                        }))
                        .child(
                            div()
                                .id("filter-close")
                                .role(gpui::Role::Button)
                                .aria_label(rust_i18n::t!("properties_close"))
                                .flex()
                                .flex_none()
                                .size(rem_px(16.0))
                                .items_center()
                                .justify_center()
                                .rounded_full()
                                .bg(ink.pressed)
                                .hover(move |s| s.bg(ink.fg.opacity(0.22)))
                                .child(icon(AtlasIcon::X, 9.0, ink.fg.opacity(0.7)))
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    window.prevent_default();
                                    cx.stop_propagation();
                                    view.update(cx, |this, cx| {
                                        this.activate_tab(pane);
                                        this.process_actions(vec![Action::CloseSearchInPlace]);
                                        this.notify_pane(pane, cx);
                                        cx.notify();
                                    });
                                }),
                        ),
                )
            })
            .into_any_element()
    }

    /// Dragging `handle` carries the pane, as dragging a tab does.
    fn carry_pane(
        &mut self,
        handle: Stateful<Div>,
        pane: TabId,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        if self.state.all_pane_tile_ids().len() < 2 {
            return handle;
        }
        let view = cx.entity();
        handle.on_drag(
            TabDrag {
                pane_id: pane,
                content: self.get_or_make_file_panel(pane, cx).into(),
                size: self.pane_view_bounds.get(&pane).map(|bounds| bounds.size),
            },
            move |drag, _, _, cx| {
                view.update(cx, |this, cx| {
                    this.animate_pane_drag(drag.pane_id, true);
                    this.state.dragging_pane = Some(drag.pane_id);
                    this.state.drag_pending = false;
                    cx.notify();
                });
                tab_drag_entity(drag.pane_id, drag.content.clone(), drag.size, cx)
            },
        )
    }

    /// Folder name, and beside it what it holds or what is selected in it.
    fn render_title(
        &mut self,
        pane: TabId,
        instant: bool,
        ink: Ink,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = self.pane_title(pane);
        let summary = self.pane_summary(pane);
        let name = div()
            .id("pane-title")
            .min_w(px(0.0))
            .truncate()
            .text_size(rem_px(20.0))
            .font_weight(FontWeight::BOLD)
            .letter_spacing(px(-0.2))
            .text_color(ink.fg)
            .child(title.clone());
        let name = self.carry_pane(name, pane, cx);
        let name = if instant {
            name.into_any_element()
        } else {
            name.with_animation(
                SharedString::from(format!("title-{title}")),
                crate::ui::motion::animation(140),
                |s, t| {
                    s.opacity(0.35 + 0.65 * t)
                        .paint_offset(gpui::point(px(4.0 * (1.0 - t)), px(0.0)))
                },
            )
            .into_any_element()
        };
        let line = rem_px(32.0);
        let title = h_flex()
            .min_w(px(0.0))
            // Without room for both, the summary wraps out of sight and the name stays whole.
            .flex_wrap()
            .h(line)
            .overflow_hidden()
            .gap_x(rem_px(10.0))
            .items_end()
            .line_height(line)
            .child(name)
            .child(
                div()
                    .flex_none()
                    // Onto the title's baseline.
                    .pb(rem_px(3.5))
                    .line_height(rem_px(20.0))
                    .text_size(rem_px(12.5))
                    .text_color(ink.muted)
                    .child(summary),
            )
            .into_any_element();
        self.with_pane_marks(pane, title, instant, ink, cx)
    }

    /// `lead`, then what the pane is busy with and the way out of a flattened folder.
    fn with_pane_marks(
        &self,
        pane: TabId,
        lead: AnyElement,
        instant: bool,
        ink: Ink,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let branch = self
            .tab_data_for(pane)
            .is_some_and(|tab| tab.is_branch_view);
        let view = cx.entity();
        h_flex()
            .flex_1()
            .min_w(px(0.0))
            .h_full()
            .gap(rem_px(10.0))
            .items_center()
            .child(lead)
            .when(self.pane_loading(pane), |s| {
                let spinner = div()
                    .flex_none()
                    .child(crate::ui::loading_spinner::loading_spinner(
                        ink.muted, !instant,
                    ));
                s.child(if instant {
                    spinner.into_any_element()
                } else {
                    // Most listings are done long before it would show.
                    spinner
                        .with_animation(
                            "pane-loading",
                            gpui::Animation::new(std::time::Duration::from_millis(400)),
                            |s, t| s.opacity(((t - 0.6) / 0.4).max(0.0)),
                        )
                        .into_any_element()
                })
            })
            .when(branch, |s| {
                s.child(
                    h_flex()
                        .id("branch-badge")
                        .flex_none()
                        .gap(rem_px(4.0))
                        .items_center()
                        .px(rem_px(8.0))
                        .h(rem_px(20.0))
                        .rounded_full()
                        .bg(ink.accent.opacity(0.14))
                        .hover(move |s| s.bg(ink.accent.opacity(0.22)))
                        .text_size(rem_px(11.5))
                        .text_color(ink.accent)
                        .child(rust_i18n::t!("branch_view_badge").to_string())
                        .child(icon(AtlasIcon::X, 9.0, ink.accent))
                        .tooltip(|window, cx| {
                            shortcut_tooltip(
                                rust_i18n::t!("branch_view_leave"),
                                "",
                                &["ctrl-b"],
                                window,
                                cx,
                            )
                        })
                        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                            view.update(cx, |this, cx| {
                                this.process_actions(vec![Action::ToggleBranchView(pane)]);
                                this.flush_dirty_panes(cx);
                            });
                        }),
                )
            })
            .into_any_element()
    }

    /// The live line beside the title.
    fn pane_summary(&mut self, pane: TabId) -> SharedString {
        let mode = self
            .tab_data_for(pane)
            .map(|tab| tab.view_mode.clone())
            .unwrap_or_default();
        let flat = self.flat_visible_counts(pane);
        let Some(state) = self.state.tab_states.get(&pane) else {
            return Default::default();
        };
        if matches!(state.load_state, LoadState::Error(_)) {
            return Default::default();
        }
        // The title names the folder of the last column, whichever has the keyboard.
        let columns = &state.miller.columns;
        let elsewhere = mode == ViewMode::Miller && state.miller.focused + 1 < columns.len();
        let counts = if mode == ViewMode::Miller {
            columns
                .last()
                .map(|column| {
                    column.visible_counts(&state.filter, state.show_files, state.show_folders)
                })
                .unwrap_or_default()
        } else {
            flat
        };
        let items = counts.folders_shown + counts.files_shown;
        let laid_out = (mode == ViewMode::Tree).then(|| self.tree_selection_totals(pane));
        let totals = laid_out.flatten();
        let (selected, bytes) = if elsewhere {
            (0, 0)
        } else {
            totals.unwrap_or_else(|| state.selection_totals(&mode))
        };
        let summary = if selected > 0 {
            let count = humanize::count_selected(selected);
            if bytes == 0 {
                count
            } else {
                format!("{count} · {}", humanize::format_size(bytes))
            }
        } else {
            humanize::count_items(items)
        };
        summary.into()
    }

    fn render_view_switcher(
        &self,
        pane: TabId,
        labels: bool,
        instant: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mode = self
            .tab_data_for(pane)
            .map(|tab| tab.view_mode.clone())
            .unwrap_or_default();
        let selected = VIEWS.iter().position(|(view, _, _)| *view == mode);
        let segments = VIEWS
            .iter()
            .map(|(_, glyph, label)| Segment {
                icon: Some(*glyph),
                label: rust_i18n::t!(*label).into_owned().into(),
            })
            .collect();
        let view = cx.entity();
        kit::segmented(
            "view-switcher",
            selected.unwrap_or_default(),
            segments,
            if labels {
                SegmentLabels::Selected
            } else {
                SegmentLabels::Never
            },
            instant,
            Rc::new(move |index, _, cx| {
                view.update(cx, |this, cx| this.show_view(pane, index, cx));
            }),
            window,
            cx,
        )
    }

    fn show_view(&mut self, pane: TabId, index: usize, cx: &mut Context<Self>) {
        self.activate_tab(pane);
        if self.set_pane_view_mode(pane, VIEWS[index].0.clone()) {
            self.notify_pane(pane, cx);
        }
        cx.notify();
    }

    fn render_view_options(
        &mut self,
        pane: TabId,
        with_views: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let slider = self.thumbnail_slider(pane, window, cx);
        let view = cx.entity();
        div()
            .flex_none()
            .block_mouse_except_scroll()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                Button::new("view-options")
                    .ghost()
                    .size(rem_px(TOOL_SIZE))
                    .rounded(crate::ui::rem_px_abs(kit::ROW_RADIUS, window))
                    .child(icon(
                        AtlasIcon::DotsThree,
                        18.0,
                        kit::ink(cx).fg.opacity(0.82),
                    ))
                    .tooltip(rust_i18n::t!("ctx_view").into_owned())
                    .dropdown_menu_with_anchor(gpui::Anchor::TopRight, move |menu, window, cx| {
                        view_options_menu(menu, pane, with_views, &view, &slider, window, cx)
                    }),
            )
            .into_any_element()
    }

    fn thumbnail_slider(
        &mut self,
        pane: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<SliderState> {
        let size = self
            .tab_data_for(pane)
            .map_or(self.state.settings.thumbnail_size, |tab| tab.thumbnail_size);
        let slider = if let Some(slider) = self.pane_zoom_sliders.get(&pane) {
            slider.clone()
        } else {
            let slider = cx.new(|_| {
                SliderState::new()
                    .min(64.0)
                    .max(384.0)
                    .step(8.0)
                    .default_value(size)
            });
            let changes = cx.subscribe(&slider, move |this, _, event: &SliderEvent, cx| {
                let (SliderEvent::Change(value) | SliderEvent::Release(value)) = event;
                if this.set_pane_grid_thumbnail_size(pane, value.end()) {
                    this.notify_pane(pane, cx);
                }
                cx.notify();
            });
            self.pane_zoom_sliders.insert(pane, slider.clone());
            self.pane_zoom_slider_subs.insert(pane, changes);
            slider
        };
        if (slider.read(cx).value().end() - size).abs() > 4.0 {
            slider.update(cx, |slider, cx| {
                slider.set_value(SliderValue::Single(size), window, cx);
            });
        }
        slider
    }

    /// The path as a row of steps. The current folder always shows; ancestors that do
    /// not fit wait behind "…", then come the ghosts of the folder last left behind.
    fn render_crumbs(
        &mut self,
        pane: TabId,
        width: f32,
        ink: Ink,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let zoom = f32::from(window.rem_size()) / BASE_PX;
        let crumbs = self.location_crumbs(pane);
        let Some(current) = crumbs.iter().rposition(|crumb| !crumb.ghost) else {
            return div().into_any_element();
        };
        let regular = chrome_ui_font(window);
        let medium = gpui::Font {
            weight: FontWeight::MEDIUM,
            ..regular.clone()
        };
        let widths: Vec<f32> = crumbs
            .iter()
            .enumerate()
            .map(|(index, crumb)| {
                let font = if index == current { &medium } else { &regular };
                let label = crumb.label.clone();
                let line = shape_text(label, font, px(CRUMB_TEXT * zoom), ink.fg, window);
                ((line_width(&line) / zoom).ceil() + 2.0 * CRUMB_PAD).min(CRUMB_MAX)
            })
            .collect();
        let room = width / zoom;
        let place = (room >= CRUMB_ICON_ROOM).then(|| {
            let glyph = location_icon(&crumbs[current].location);
            div()
                .flex()
                .flex_none()
                .w(rem_px(CRUMB_ICON))
                .justify_center()
                .child(icon(glyph, 15.0, ink.muted))
        });
        let room = room - if place.is_some() { CRUMB_ICON } else { 0.0 };
        let shown = visible_crumbs(&widths, current, room);
        let view = cx.entity();
        // Where the name would be cut it stands alone: the menu of the pane goes up as well.
        let tight = room < widths[current] + CRUMBS_HIDDEN + CRUMB_CHEVRON;
        let hidden = if tight {
            Vec::new()
        } else {
            crumbs[..shown.start].to_vec()
        };
        let mut row = h_flex()
            .size_full()
            .items_center()
            .overflow_hidden()
            .text_size(rem_px(CRUMB_TEXT))
            .children(place);
        if !hidden.is_empty() {
            let view = view.clone();
            row = row.child(
                div().flex_none().block_mouse_except_scroll().child(
                    Button::new("crumbs-hidden")
                        .ghost()
                        .size(rem_px(CRUMBS_HIDDEN))
                        .rounded(crate::ui::rem_px_abs(6.0, window))
                        .child(icon(AtlasIcon::DotsThree, 14.0, ink.muted))
                        .dropdown_menu(move |menu, _, _| {
                            hidden.iter().rev().fold(menu, |menu, crumb| {
                                let view = view.clone();
                                let location = crumb.location.clone();
                                menu.item(
                                    PopupMenuItem::new(crumb.label.clone())
                                        .icon(
                                            Icon::empty()
                                                .path(location_icon(&crumb.location).path()),
                                        )
                                        .on_click(move |_, _, cx| {
                                            go_to(&view, pane, location.clone(), cx);
                                        }),
                                )
                            })
                        }),
                ),
            );
        }
        for index in shown {
            let crumb = &crumbs[index];
            if index > 0 && !tight {
                row = row.child(crumb_chevron(pane, index, crumb, ink, &view));
            }
            let step = crumb_step(pane, index, crumb, index == current, ink, &view);
            row = row.child(if index == current {
                self.carry_pane(step, pane, cx)
            } else {
                step
            });
        }
        row.into_any_element()
    }

    fn location_crumbs(&self, pane: TabId) -> Vec<Crumb> {
        let Some(location) = self.effective_pane_location(pane) else {
            return Vec::new();
        };
        match &location {
            Location::Directory(dir) => {
                let trail = self
                    .tab_data_for(pane)
                    .and_then(|tab| tab.breadcrumb_trail.as_deref());
                crumbs_with_ghosts(dir, trail)
            }
            Location::Archive { archive, inner } => {
                let mut crumbs = archive.parent().map(path_crumbs).unwrap_or_default();
                let step = |label: String, inner: PathBuf| {
                    Crumb::new(
                        label,
                        Location::Archive {
                            archive: archive.clone(),
                            inner,
                        },
                    )
                };
                crumbs.push(step(
                    atlas_core::util::display::display_name(archive),
                    PathBuf::new(),
                ));
                let mut walked = PathBuf::new();
                for part in inner.components() {
                    walked.push(part.as_os_str());
                    crumbs.push(step(
                        part.as_os_str().to_string_lossy().into_owned(),
                        walked.clone(),
                    ));
                }
                crumbs
            }
            #[cfg(feature = "provider-host")]
            Location::Remote { id, path } => {
                let name = self
                    .state
                    .cloud
                    .remote(id)
                    .map_or_else(|| id.clone(), |remote| remote.name.clone());
                let step = |label: String, path: String| {
                    Crumb::new(
                        label,
                        Location::Remote {
                            id: id.clone(),
                            path,
                        },
                    )
                };
                let mut crumbs = vec![step(name, String::new())];
                let mut walked = String::new();
                for part in path.split('/').filter(|part| !part.is_empty()) {
                    if !walked.is_empty() {
                        walked.push('/');
                    }
                    walked.push_str(part);
                    crumbs.push(step(
                        atlas_model::remote_path::file_name(part),
                        walked.clone(),
                    ));
                }
                crumbs
            }
            other => vec![Crumb::new(self.location_label(other), other.clone())],
        }
    }

    /// Tag names come from the tag cache and the recycle bin is localized: never the
    /// sentinel path those virtual locations carry.
    fn location_label(&self, location: &Location) -> SharedString {
        match location {
            Location::Directory(dir) => Some(humanize::folder_name(dir).into()),
            Location::Tag(id) => self
                .state
                .tag_cache
                .def(*id)
                .map(|def| def.name.to_string().into()),
            Location::RecycleBin => Some(rust_i18n::t!("sidebar_recycle_bin").into_owned().into()),
            _ => None,
        }
        .unwrap_or_else(|| location.display_path().display().to_string().into())
    }

    fn recent_locations_for_pane(&self, pane: TabId) -> Vec<Location> {
        let Some(tab) = self.tab_data_for(pane) else {
            return Vec::new();
        };
        let mut seen = HashSet::from([self
            .effective_pane_location(pane)
            .unwrap_or_else(|| tab.location.clone())]);
        let folders = self.recent_folders();
        tab.history
            .iter()
            .rev()
            .chain(tab.history_forward.iter().rev())
            .cloned()
            .chain(folders.iter().rev().cloned().map(Location::Directory))
            .filter(|location| seen.insert(location.clone()))
            .take(6)
            .collect()
    }
}

fn tip(key: &'static str) -> impl Fn(&mut Window, &mut gpui::App) -> gpui::AnyView + 'static {
    move |window, cx| Tooltip::new(rust_i18n::t!(key).into_owned()).build(window, cx)
}

fn go_to(view: &Entity<App>, pane: TabId, location: Location, cx: &mut gpui::App) {
    view.update(cx, |this, cx| {
        this.activate_tab(pane);
        this.process_actions(vec![Action::NavigateLocation {
            tab: pane,
            location,
        }]);
        this.flush_dirty_panes(cx);
    });
}

fn nav_button(
    button: NavButton,
    pane: TabId,
    view: Entity<App>,
    recent: Vec<(SharedString, Location)>,
    cx: &gpui::App,
) -> AnyElement {
    let click = view.clone();
    let secondary = view.clone();
    let action = button.action;
    kit::tool_button(button.id, button.glyph, false, button.enabled, cx)
        .aria_label(rust_i18n::t!(button.title))
        .when(button.enabled, |s| {
            s.on_prepaint_child(drag_hover_recorder(
                DragHoverId::Chrome(button.id, pane),
                DragHoverKind::Folder,
                button.hover,
                &view,
            ))
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                click.update(cx, |this, cx| {
                    this.activate_tab(pane);
                    this.process_actions(vec![action.clone()]);
                    this.flush_dirty_panes(cx);
                });
            })
        })
        .tooltip(move |window, cx| {
            shortcut_tooltip(
                rust_i18n::t!(button.title),
                rust_i18n::t!(button.desc),
                button.shortcut,
                window,
                cx,
            )
        })
        .on_mouse_down(MouseButton::Right, move |_, _, cx| {
            secondary.update(cx, |this, cx| this.close_ctx_menu(cx));
        })
        .context_menu(move |menu, _, _| {
            if recent.is_empty() {
                return menu.label(rust_i18n::t!("no_recent_history"));
            }
            recent.iter().fold(
                menu.label(rust_i18n::t!("recent_places")),
                |menu, (label, location)| {
                    let view = view.clone();
                    let location = location.clone();
                    menu.item(
                        PopupMenuItem::new(label.clone())
                            .icon(Icon::empty().path(location_icon(&location).path()))
                            .on_click(move |_, _, cx| go_to(&view, pane, location.clone(), cx)),
                    )
                },
            )
        })
        .into_any_element()
}

fn crumb_step(
    pane: TabId,
    index: usize,
    crumb: &Crumb,
    current: bool,
    ink: Ink,
    view: &Entity<App>,
) -> Stateful<Div> {
    let location = crumb.location.clone();
    let click = view.clone();
    let drop = location_drop_command(&location);
    let (dropped, files) = (view.clone(), drop.clone());
    let (external, external_files) = (view.clone(), drop.clone());
    div()
        .id(("crumb", index))
        .role(gpui::Role::Button)
        .aria_label(crumb.label.clone())
        .flex_none()
        .max_w(rem_px(CRUMB_MAX))
        .h(rem_px(24.0))
        .px(rem_px(CRUMB_PAD))
        .rounded(rem_px(6.0))
        .flex()
        .items_center()
        .block_mouse_except_scroll()
        .bg(ink.hover.opacity(0.0))
        .motion_feedback()
        .hover(move |s| s.bg(ink.hover))
        .text_color(if current { ink.fg } else { ink.muted })
        .when(current, |s| {
            s.font_weight(FontWeight::MEDIUM)
                .flex_shrink(1.0)
                .min_w(px(0.0))
        })
        .child(div().min_w(px(0.0)).truncate().child(crumb.label.clone()))
        .on_prepaint_child(drag_hover_recorder_with_drop(
            DragHoverId::Breadcrumb(pane, location.display_path()),
            DragHoverKind::Folder,
            DragHoverCommand::Process(Action::NavigateLocation {
                tab: pane,
                location: location.clone(),
            }),
            drop,
            view,
        ))
        .map(|s| {
            if current {
                // The folder already shown: edit the path instead, once it is clear that
                // the press does not start a drag.
                s.on_click(move |_, _, cx| {
                    click.update(cx, |this, cx| {
                        this.activate_tab(pane);
                        this.open_location_finder_or_editor();
                        cx.notify();
                    });
                })
            } else {
                s.on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    go_to(&click, pane, location.clone(), cx);
                })
            }
        })
        .on_drop::<crate::ui::root::DraggedFiles>(move |drag, _, cx| {
            let paths = drag.paths.clone();
            dropped.update(cx, |this, cx| {
                this.execute_drag_hover_drop_command(files.clone(), paths, true);
                cx.notify();
            });
        })
        .on_drop::<gpui::ExternalPaths>(move |paths, _, cx| {
            let paths = paths.paths().to_vec();
            external.update(cx, |this, cx| {
                this.execute_drag_hover_drop_command(external_files.clone(), paths, false);
                cx.notify();
            });
        })
}

fn crumb_chevron(
    pane: TabId,
    index: usize,
    crumb: &Crumb,
    ink: Ink,
    view: &Entity<App>,
) -> impl IntoElement {
    let view = view.clone();
    div()
        .id(("crumb-chevron", index))
        .flex()
        .flex_none()
        .w(rem_px(CRUMB_CHEVRON))
        .h(rem_px(20.0))
        .items_center()
        .justify_center()
        .rounded(rem_px(4.0))
        .child(icon(AtlasIcon::CaretRight, 9.0, ink.muted.opacity(0.7)))
        .when_some(crumb.parent.clone(), |s, dir| {
            s.block_mouse_except_scroll()
                .hover(move |s| s.bg(ink.hover))
                .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    let (dir, at) = (dir.clone(), ev.position);
                    view.update(cx, |this, cx| {
                        this.activate_tab(pane);
                        this.open_breadcrumb_menu(pane, dir, at, window, cx);
                    });
                })
        })
}

fn view_options_menu(
    menu: PopupMenu,
    pane: TabId,
    with_views: bool,
    view: &Entity<App>,
    slider: &Entity<SliderState>,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let app = view.read(cx);
    let Some(tab) = app.tab_data_for(pane) else {
        return menu;
    };
    let mode = tab.view_mode.clone();
    let (sort_col, sort_dir) = (tab.sort_col, tab.sort_dir);
    let (group, order) = (tab.group_by, tab.folder_order);
    let (folders, files, branch) = (tab.show_folders, tab.show_files, tab.is_branch_view);
    let hidden = app.state.settings.show_hidden;
    let recycled = matches!(tab.location, Location::RecycleBin);
    let [hide_keys, tab_keys, right_keys, below_keys] =
        ["view.hidden", "tab.new", "pane.split-h", "pane.split-v"]
            .map(|command| app.command_shortcut_keystroke(command));
    // The folder the header names, which in columns is the last one open.
    let place = app.effective_pane_location(pane);
    let favorite = place.as_ref().and_then(Location::fs_dir).map(|dir| {
        let saved = app
            .state
            .profiles
            .active()
            .bookmarks
            .iter()
            .position(|bookmark| bookmark.path == dir);
        match saved {
            Some(index) => ("sidebar_remove_bookmark", Action::RemoveBookmark(index)),
            None => (
                "tooltip_bookmark_add_title",
                Action::AddBookmark {
                    name: humanize::folder_name(dir),
                    path: dir.to_path_buf(),
                },
            ),
        }
    });

    let item = {
        let view = view.clone();
        Rc::new(
            move |key: &str, keys: Option<Keystroke>, checked: bool, action: Action| {
                let view = view.clone();
                kit::menu_item(rust_i18n::t!(key).into_owned(), keys)
                    .checked(checked)
                    .on_click(move |_, _, cx| {
                        view.update(cx, |this, cx| {
                            this.activate_tab(pane);
                            this.process_actions(vec![action.clone()]);
                            this.flush_dirty_panes(cx);
                        });
                    })
            },
        )
    };

    let mut menu = menu.min_w(px(210.0));
    if with_views {
        // A pane this small may not have the room for its path.
        let up = item(
            "cmd_nav_parent_title",
            None,
            false,
            Action::NavigateUp(pane),
        );
        let top = place.as_ref().and_then(Location::ascend).is_none();
        menu = menu.item(up.disabled(top)).separator();
        for (index, (view_mode, glyph, label)) in VIEWS.iter().enumerate() {
            let view = view.clone();
            menu = menu.item(
                PopupMenuItem::new(rust_i18n::t!(*label).into_owned())
                    .icon(Icon::empty().path(glyph.path()))
                    .checked(*view_mode == mode)
                    .on_click(move |_, _, cx| {
                        view.update(cx, |this, cx| this.show_view(pane, index, cx));
                    }),
            );
        }
        menu = menu.separator();
    }

    let sort = item.clone();
    let grouped = item.clone();
    let ordered = item.clone();
    menu = menu
        .submenu(
            rust_i18n::t!("ctx_sort_by"),
            window,
            cx,
            move |menu, _, _| {
                let columns = [
                    ("column_name", SortColumn::Name),
                    ("column_modified", SortColumn::Modified),
                    ("column_size", SortColumn::Size),
                    ("column_type", SortColumn::Extension),
                ];
                let menu = columns.into_iter().fold(menu, |menu, (key, col)| {
                    let checked = sort_col == col;
                    menu.item(sort(
                        key,
                        None,
                        checked,
                        Action::SetSort { col, dir: sort_dir },
                    ))
                });
                [
                    ("ctx_sort_ascending", SortDir::Asc),
                    ("ctx_sort_descending", SortDir::Desc),
                ]
                .into_iter()
                .fold(menu.separator(), |menu, (key, dir)| {
                    menu.item(sort(
                        key,
                        None,
                        sort_dir == dir,
                        Action::SetSort { col: sort_col, dir },
                    ))
                })
            },
        )
        .submenu(rust_i18n::t!("group_by"), window, cx, move |menu, _, _| {
            let common = [
                GroupBy::None,
                GroupBy::Name,
                GroupBy::Type,
                GroupBy::Date,
                GroupBy::Created,
                GroupBy::Accessed,
                GroupBy::Size,
            ];
            let recycle = [GroupBy::Deleted, GroupBy::Origin];
            common
                .into_iter()
                .chain(recycle.into_iter().filter(|_| recycled))
                .fold(menu, |menu, mode| {
                    menu.item(grouped(
                        mode.label_key(),
                        None,
                        mode == group,
                        Action::SetGroupBy(mode),
                    ))
                })
        })
        .submenu(
            rust_i18n::t!("folder_order_choose"),
            window,
            cx,
            move |menu, _, _| {
                FolderOrder::ALL.into_iter().fold(menu, |menu, choice| {
                    menu.item(ordered(
                        choice.label_key(),
                        None,
                        choice == order,
                        Action::SetFolderOrder(pane, choice),
                    ))
                })
            },
        )
        .separator()
        .item(item(
            "properties_folders",
            None,
            folders,
            Action::ToggleShowFolders(pane),
        ))
        .item(item(
            "properties_files",
            None,
            files,
            Action::ToggleShowFiles(pane),
        ))
        .item(item(
            "sp_show_hidden",
            hide_keys,
            hidden,
            Action::ToggleHidden,
        ))
        .item(item(
            "branch_view_badge",
            None,
            branch,
            Action::ToggleBranchView(pane),
        ))
        .separator()
        .item(item(
            "cmd_tab_new_title",
            tab_keys,
            false,
            Action::NewTab(pane),
        ))
        .item(item(
            "cmd_pane_split_h_title",
            right_keys,
            false,
            Action::SplitHorizontalFocused,
        ))
        .item(item(
            "cmd_pane_split_v_title",
            below_keys,
            false,
            Action::SplitVerticalFocused,
        ));
    if let Some((key, action)) = favorite {
        menu = menu.item(item(key, None, false, action));
    }
    if mode == ViewMode::Grid {
        let slider = slider.clone();
        menu = menu.separator().item(
            PopupMenuItem::element(move |_, cx| {
                let ink = kit::ink(cx);
                h_flex()
                    .w_full()
                    .py(rem_px(4.0))
                    .gap(rem_px(10.0))
                    .items_center()
                    .child(icon(AtlasIcon::Image, 11.0, ink.muted))
                    .child(
                        div()
                            .flex_1()
                            .child(Slider::new(&slider).bg(ink.accent).text_color(ink.accent)),
                    )
                    .child(icon(AtlasIcon::Image, 18.0, ink.muted))
            })
            // The row itself is not a command: only its slider reacts.
            .disabled(true),
        );
    }
    menu
}

fn location_icon(location: &Location) -> AtlasIcon {
    match location {
        Location::Directory(dir) if dir.parent().is_none() => AtlasIcon::HardDrive,
        Location::Directory(_) => AtlasIcon::Folder,
        Location::Archive { .. } => AtlasIcon::FileZip,
        Location::Tag(_) => AtlasIcon::Tag,
        Location::RecycleBin => AtlasIcon::Trash,
        #[cfg(feature = "provider-host")]
        Location::Remote { .. } => AtlasIcon::Cloud,
    }
}

/// Crumbs that fit in `room`: the current one, then its nearest ancestors, then the
/// ghosts after it. All widths are at 100 % zoom.
fn visible_crumbs(widths: &[f32], current: usize, room: f32) -> std::ops::Range<usize> {
    // A chevron follows the menu of the folders left out.
    const MORE: f32 = CRUMBS_HIDDEN + CRUMB_CHEVRON;
    let (mut start, mut end) = (current, current + 1);
    let mut used = widths[current];
    while start > 0 && current - start < CRUMB_ANCESTORS {
        let next = used + widths[start - 1] + CRUMB_CHEVRON;
        let more = if start > 1 { MORE } else { 0.0 };
        if next + more > room {
            break;
        }
        used = next;
        start -= 1;
    }
    if start > 0 {
        used += MORE;
    }
    while end < widths.len() && used + widths[end] + CRUMB_CHEVRON <= room {
        used += widths[end] + CRUMB_CHEVRON;
        end += 1;
    }
    start..end
}

fn path_crumbs(path: &Path) -> Vec<Crumb> {
    let mut crumbs = path_steps(path);
    for crumb in &mut crumbs {
        let known = |dir| humanize::volume_name(dir).or_else(|| place_name(dir));
        if let Some(name) = crumb.location.fs_dir().and_then(known) {
            crumb.label = name.into();
        }
    }
    crumbs
}

fn path_steps(path: &Path) -> Vec<Crumb> {
    // A private vault shows its own name in place of its hidden mount point.
    if let Some(root) = atlas_core::vault::live::mount_root(path) {
        let mut crumbs = vec![Crumb::dir(
            atlas_core::util::display::display_name(&root),
            &root,
            None,
        )];
        let mut current = root.clone();
        for part in path
            .strip_prefix(&root)
            .into_iter()
            .flat_map(Path::components)
        {
            let parent = current.clone();
            current.push(part.as_os_str());
            crumbs.push(Crumb::dir(
                part.as_os_str().to_string_lossy().into_owned(),
                &current,
                Some(parent),
            ));
        }
        return crumbs;
    }
    let mut crumbs: Vec<Crumb> = Vec::new();
    let mut current = PathBuf::new();
    for part in path.components() {
        let parent = (!current.as_os_str().is_empty()).then(|| current.clone());
        match part {
            Component::Prefix(prefix) => {
                current.push(prefix.as_os_str());
                crumbs.push(Crumb::dir(prefix_label(prefix), &current, parent));
            }
            Component::RootDir => {
                current.push(part.as_os_str());
                if let Some(volume) = crumbs.last_mut() {
                    volume.location = Location::Directory(current.clone());
                } else {
                    crumbs.push(Crumb::dir(
                        std::path::MAIN_SEPARATOR.to_string(),
                        &current,
                        None,
                    ));
                }
            }
            Component::Normal(name) => {
                current.push(name);
                crumbs.push(Crumb::dir(
                    name.to_string_lossy().into_owned(),
                    &current,
                    parent,
                ));
            }
            _ => {}
        }
    }
    crumbs
}

fn prefix_label(prefix: std::path::PrefixComponent<'_>) -> String {
    #[cfg(windows)]
    if let Some(label) = atlas_core::util::display::unc_share_label(prefix.kind()) {
        return label;
    }
    prefix.as_os_str().to_string_lossy().into_owned()
}

fn crumbs_with_ghosts(path: &Path, trail: Option<&Path>) -> Vec<Crumb> {
    let target = trail
        .filter(|trail| *trail != path && trail.starts_with(path))
        .unwrap_or(path);
    let mut crumbs = path_crumbs(target);
    for crumb in &mut crumbs {
        crumb.ghost = crumb
            .location
            .fs_dir()
            .is_some_and(|dir| dir != path && dir.starts_with(path));
    }
    crumbs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_current_crumb_always_shows_and_ancestors_come_before_ghosts() {
        let widths = [60.0; 8];
        assert_eq!(visible_crumbs(&widths, 5, 10.0), 5..6);
        assert_eq!(visible_crumbs(&widths, 5, 169.0), 5..6);
        assert_eq!(visible_crumbs(&widths, 5, 170.0), 4..6);
        assert_eq!(visible_crumbs(&widths, 5, 2000.0), 2..8);
        assert_eq!(visible_crumbs(&widths, 0, 2000.0), 0..8);
        // The last ancestor needs no "…" beside it.
        assert_eq!(visible_crumbs(&widths, 1, 134.0), 0..2);
    }

    #[test]
    fn ghosts_keep_clickable_full_paths_and_ignore_other_branches() {
        let current = Path::new("/users/me");
        let trail = current.join("developer/atlas");
        let crumbs = crumbs_with_ghosts(current, Some(&trail));
        let ghosts: Vec<_> = crumbs.iter().filter(|crumb| crumb.ghost).collect();
        assert_eq!(ghosts.len(), 2);
        assert_eq!(ghosts[0].label, "developer");
        assert_eq!(ghosts[1].location, Location::Directory(trail));
        assert!(crumbs_with_ghosts(current, Some(Path::new("/other/atlas")))
            .iter()
            .all(|crumb| !crumb.ghost));
    }

    #[test]
    fn the_crumbs_shown_fit_in_their_room() {
        let widths = [60.0, 50.0, 90.0, 110.0, 70.0, 40.0];
        for (current, room) in (3..6).flat_map(|current| (0..600).map(move |room| (current, room)))
        {
            let shown = visible_crumbs(&widths, current, room as f32);
            assert!(shown.contains(&current));
            // As they are laid out: a chevron before each folder but the root.
            let chevrons = shown.clone().filter(|index| *index > 0).count() as f32;
            let menu = if shown.start > 0 { CRUMBS_HIDDEN } else { 0.0 };
            let used = widths[shown.clone()].iter().sum::<f32>() + chevrons * CRUMB_CHEVRON + menu;
            assert!(
                used <= room as f32 || shown.len() == 1,
                "{shown:?} in {room}"
            );
        }
        assert_eq!(visible_crumbs(&widths, 3, 600.0), 0..6);
    }

    #[cfg(windows)]
    #[test]
    fn windows_crumbs_are_absolute_including_the_volume_root() {
        let crumbs = path_crumbs(Path::new(r"C:\Users\me"));
        assert_eq!(
            crumbs[0].location,
            Location::Directory(PathBuf::from(r"C:\"))
        );
        assert!(crumbs
            .iter()
            .all(|crumb| crumb.location.fs_dir().unwrap().is_absolute()));
    }

    #[cfg(windows)]
    #[test]
    fn wsl_crumbs_show_the_distro_and_keep_unc_navigation() {
        let root = Path::new(r"\\wsl.localhost\Arch\");
        let path = root.join("home").join("me");
        let crumbs = path_crumbs(&path);
        let labels: Vec<_> = crumbs.iter().map(|crumb| crumb.label.as_ref()).collect();
        assert_eq!(labels, ["Arch", "home", "me"]);
        assert_eq!(crumbs[0].location, Location::Directory(root.into()));
        assert_eq!(crumbs[2].location, Location::Directory(path));
    }
}
