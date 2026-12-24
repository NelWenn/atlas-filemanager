//! The left sidebar. It lies on the window itself: a fixed top zone, sections of places,
//! bookmarks, tags, drives and shares, the shelf, and the profile at the bottom.

use crate::app::nav::NavKind;
use crate::app::App as AtlasApp;
use crate::input::action::Action;
use crate::ui::drag_hover::{sidebar_scroll_recorder, DragHoverDropCommand, DragHoverId};
use crate::ui::icons::{is_windows_theme, AtlasIcon};
use crate::ui::sidebar_pill::{PillCell, SelectionPill};
use crate::ui::sidebar_rows::{place_folders, visible_places, Rows, SidebarStyle};
use crate::ui::sidebar_rows::{RECENT, ROW_TEXT, SIDE};
use crate::ui::{kit, rem_px};
#[cfg(all(feature = "provider-host", windows))]
use crate::InstallWinFspForRemote;
use crate::{
    OpenPropertiesForPath, OpenRecycleBinProperties, OpenSpaceLensForPath, OpenThisPcProperties,
    SidebarDeleteTag, SidebarEmptyRecycleBin, SidebarHideSection, SidebarMoveSectionDown,
    SidebarMoveSectionUp, SidebarNewGlobalTag, SidebarNewProfileTag, SidebarOpenRecycleBin,
    SidebarOpenRecycleBinNewTab, SidebarRemoveBookmark, SidebarRenameTag, SidebarResetSections,
    SidebarTogglePlace, SidebarToggleSection,
};
#[cfg(feature = "provider-host")]
use crate::{RemoveCloudRemote, RemoveNetworkShare, StartRenameCloudRemote};
use atlas_model::file_entry::FileKind;
use atlas_model::location::Location;
use atlas_model::profiles::SectionKind;
use gpui::prelude::*;
use gpui::{
    div, px, AnyElement, App, Context, Div, Entity, FocusHandle, MouseButton, SharedString,
    WeakEntity, Window,
};
use gpui_component::scroll::ScrollableElement;
use gpui_component::tooltip::Tooltip;
use gpui_component::{h_flex, v_flex, ElementExt};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

pub(crate) struct SidebarPanel {
    app: WeakEntity<AtlasApp>,
    /// Menus send their actions back to whatever had the focus when they opened.
    focus: FocusHandle,
    scroll: gpui::ScrollHandle,
    shelf_scroll: gpui::ScrollHandle,
    spot: PillCell,
    /// Drawn under this panel by whoever places it.
    pub pill: Entity<SelectionPill>,
    /// App changes for many reasons that do not show here (pane animations, hovers,
    /// previews): only a new fingerprint rebuilds this panel.
    fingerprint: u64,
}

impl SidebarPanel {
    pub fn new(app: &Entity<AtlasApp>, cx: &mut Context<Self>) -> Self {
        cx.observe(app, |this: &mut Self, app, cx| this.refresh(&app, cx))
            .detach();

        // Discovery workers can finish while App is otherwise idle, and folders change
        // behind its back. Unchanged snapshots never repaint.
        cx.spawn(async move |this, cx| loop {
            smol::Timer::after(Duration::from_secs(1)).await;
            let alive = this.update(cx, |this, cx| {
                let Some(app) = this.app.upgrade() else {
                    return;
                };
                if cx.active_window().is_some() {
                    app.update(cx, |app, _| {
                        let folders = counted_folders(app);
                        app.count_folders(folders);
                    });
                }
                this.refresh(&app, cx);
            });
            if alive.is_err() {
                break;
            }
        })
        .detach();

        let spot = PillCell::default();
        Self {
            app: app.downgrade(),
            focus: cx.focus_handle(),
            scroll: gpui::ScrollHandle::new(),
            shelf_scroll: gpui::ScrollHandle::new(),
            pill: cx.new(|_| SelectionPill::new(spot.clone())),
            spot,
            // `new` runs while App is leased by its root render, so the first
            // observer callback fills this in.
            fingerprint: 0,
        }
    }

    fn refresh(&mut self, app: &Entity<AtlasApp>, cx: &mut Context<Self>) {
        let next = fingerprint(app.read(cx));
        if self.fingerprint != next {
            self.fingerprint = next;
            crate::perf::count("sidebar.invalidate.changed");
            cx.notify();
        } else {
            crate::perf::count("sidebar.invalidate.skipped");
        }
    }
}

/// Folders whose rows say how many items they hold.
fn counted_folders(app: &AtlasApp) -> Vec<PathBuf> {
    let profile = app.state.profiles.active();
    let hidden = profile.scoped::<atlas_model::profiles::HiddenPlacesFeature>();
    visible_places(&hidden)
        .into_iter()
        .map(|(.., path)| path)
        .chain(
            profile
                .bookmarks
                .iter()
                .map(|bookmark| bookmark.path.clone()),
        )
        .chain(app.recent_folders().into_iter().rev().take(RECENT))
        .collect()
}

/// Hash only state that can alter the sidebar's visual tree or active markers.
fn fingerprint(app: &AtlasApp) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let state = &app.state;

    state.settings.global_zoom.to_bits().hash(&mut hasher);
    app.still().hash(&mut hasher);
    state.settings.font_size.to_bits().hash(&mut hasher);
    state.settings.font_family.hash(&mut hasher);
    state.settings.scroll_smoothness.to_bits().hash(&mut hasher);
    app.recycle_bin_full.hash(&mut hasher);
    #[cfg(windows)]
    app.shell_recycle_bin_icon()
        .map(|texture| texture.id)
        .hash(&mut hasher);
    crate::ui::sidebar_shelf::drag_over(app).hash(&mut hasher);
    app.drag_hover_maybe_active().hash(&mut hasher);
    match app.active_drag_hover_drop_command() {
        Some(DragHoverDropCommand::InsertBookmarks(index)) => Some(index),
        _ => None,
    }
    .hash(&mut hasher);
    state.profiles.active_idx.hash(&mut hasher);

    for profile in &state.profiles.profiles {
        profile.name.hash(&mut hasher);
        profile.theme.hash(&mut hasher);
        for bookmark in &profile.bookmarks {
            bookmark.name.hash(&mut hasher);
            bookmark.path.hash(&mut hasher);
        }
        for section in &profile.sidebar_sections {
            section.kind.label().hash(&mut hasher);
            section.collapsed.hash(&mut hasher);
            section.hidden.hash(&mut hasher);
        }
    }
    state
        .profiles
        .active()
        .scoped::<atlas_model::profiles::HiddenPlacesFeature>()
        .hash(&mut hasher);
    for folder in counted_folders(app) {
        app.folder_items(&folder).hash(&mut hasher);
    }

    match state.active_tab_data() {
        Some(tab) => tab.location.hash(&mut hasher),
        None => 0u8.hash(&mut hasher),
    }

    // Shelf items retain the textures they were built with,
    // so hash exactly what their previews draw.
    let tex_id = |tex: Option<Arc<gpui::RenderImage>>| tex.map(|tex| tex.id);
    if !state.sidebar_drop_zone.is_empty() {
        tex_id(app.icon_tex_for_entry(&FileKind::Dir, None)).hash(&mut hasher);
    }
    for item in &state.sidebar_drop_zone {
        item.path.hash(&mut hasher);
        item.from_self.hash(&mut hasher);
        tex_id(app.grid_thumbnail(&item.path)).hash(&mut hasher);
        let extension = item
            .path
            .extension()
            .and_then(|ext| ext.to_str())
            .map(str::to_ascii_lowercase);
        tex_id(app.icon_tex_for_entry(&FileKind::File, extension.as_deref())).hash(&mut hasher);
    }

    // HashSet iteration order is not stable; sort before hashing so a
    // selection update changes the fingerprint without causing false rebuilds.
    let mut selected: Vec<_> = app.dropzone_selection.selected.iter().collect();
    selected.sort_unstable();
    selected.hash(&mut hasher);

    // Recent folders are capped in the renderer, so hash only the same visible
    // suffix rather than making every historical entry invalidate the panel.
    let recent = app.recent_folders();
    recent.len().hash(&mut hasher);
    for path in recent.iter().rev().take(RECENT) {
        path.hash(&mut hasher);
    }

    for tag in state.tag_cache.visible_defs(&state.profiles.active().name) {
        tag.id.hash(&mut hasher);
        tag.name.hash(&mut hasher);
        tag.color.hash(&mut hasher);
        tag.profile.hash(&mut hasher);
        tag.files.hash(&mut hasher);
    }
    // These are sidebar resources, not the entire file-pane thumbnail cache.
    // A delivered sidebar image must invalidate its host even if navigation
    // did not change; unrelated file thumbnails must leave the sidebar cached.
    let bookmarks = &state.profiles.active().bookmarks;
    let folders = bookmarks.iter().map(|bookmark| bookmark.path.clone());
    let folders = folders.chain(recent.iter().rev().take(RECENT).cloned());
    let folders = folders.chain(place_folders().into_iter().filter_map(|(.., path)| path));
    for path in folders.chain(atlas_core::fs::paths::list_wsl_roots()) {
        path.hash(&mut hasher);
        tex_id(app.grid_thumbnail(&path)).hash(&mut hasher);
    }
    #[cfg(feature = "provider-host")]
    for (name, path) in crate::ui::sidebar_rows::native_cloud_folders() {
        name.hash(&mut hasher);
        path.hash(&mut hasher);
        tex_id(app.grid_thumbnail(&path)).hash(&mut hasher);
    }
    for drive in atlas_core::fs::mounts::list_drives() {
        drive.mount_point.hash(&mut hasher);
        drive.label.hash(&mut hasher);
        drive.total_bytes.hash(&mut hasher);
        drive.available_bytes.hash(&mut hasher);
        tex_id(app.grid_thumbnail(&drive.mount_point)).hash(&mut hasher);
    }
    for remote in &state.cloud.remotes {
        use atlas_model::cloud_model::RemoteStatus;
        remote.id.hash(&mut hasher);
        remote.name.hash(&mut hasher);
        std::mem::discriminant(&remote.status).hash(&mut hasher);
        match &remote.status {
            RemoteStatus::Mounted(path) => path.hash(&mut hasher),
            RemoteStatus::BrowseFallback(message) | RemoteStatus::Error(message) => {
                message.hash(&mut hasher)
            }
            _ => {}
        }
    }
    state.cloud.network_shares.hash(&mut hasher);
    app.discovered_hosts.hash(&mut hasher);
    app.network_scanning.hash(&mut hasher);
    app.network_scanned_once.hash(&mut hasher);

    // Cloud is extension-driven rather than AppState-driven, but its presence
    // changes what rows are emitted inside the Network section.
    app.ext_registry
        .has_sidebar_section("cloud")
        .hash(&mut hasher);

    #[cfg(target_os = "linux")]
    for dev in atlas_core::fs::udisks::list_removable() {
        dev.dev.hash(&mut hasher);
        dev.label.hash(&mut hasher);
        dev.mount_point.hash(&mut hasher);
    }

    hasher.finish()
}

/// Runs an app action from a menu item or a button of the sidebar.
pub(crate) fn act(app: &Entity<AtlasApp>, action: Action, cx: &mut App) {
    app.update(cx, |app, cx| {
        app.process_actions(vec![action]);
        app.flush_dirty_panes(cx);
        cx.notify();
    });
}

impl SidebarPanel {
    fn act(&self, action: Action, cx: &mut Context<Self>) {
        if let Some(app) = self.app.upgrade() {
            act(&app, action, cx);
        }
    }

    /// Context menus dispatch actions from wherever they were opened, so their handlers
    /// sit on the ancestor of every row.
    fn with_menu_actions(&self, panel: Div, cx: &mut Context<Self>) -> Div {
        let panel = panel
            .on_action(cx.listener(|this, action: &SidebarToggleSection, _, cx| {
                this.act(Action::ToggleSidebarSection(action.index), cx);
            }))
            .on_action(cx.listener(|this, action: &SidebarHideSection, _, cx| {
                let index = action.index;
                this.act(
                    Action::SetSidebarSectionHidden {
                        index,
                        hidden: true,
                    },
                    cx,
                );
            }))
            .on_action(cx.listener(|this, action: &SidebarMoveSectionUp, _, cx| {
                this.act(Action::MoveSidebarSectionUp(action.index), cx);
            }))
            .on_action(cx.listener(|this, action: &SidebarMoveSectionDown, _, cx| {
                this.act(Action::MoveSidebarSectionDown(action.index), cx);
            }))
            .on_action(cx.listener(|this, action: &SidebarTogglePlace, _, cx| {
                this.act(Action::TogglePlaceHidden(action.place.clone()), cx);
            }))
            .on_action(cx.listener(|this, _: &SidebarResetSections, _, cx| {
                this.act(Action::ResetSidebarSections, cx);
            }))
            .on_action(cx.listener(|this, _: &SidebarNewGlobalTag, _, cx| {
                this.act(Action::OpenCreateTagOverlay { global: true }, cx);
            }))
            .on_action(cx.listener(|this, _: &SidebarNewProfileTag, _, cx| {
                this.act(Action::OpenCreateTagOverlay { global: false }, cx);
            }))
            .on_action(cx.listener(|this, action: &SidebarDeleteTag, _, cx| {
                this.act(Action::DeleteTag(action.tag), cx);
            }))
            .on_action(cx.listener(|this, action: &SidebarRenameTag, _, cx| {
                let action = Action::OpenRenameTagOverlay {
                    tag: action.tag,
                    name: action.name.clone(),
                    color: action.color,
                    global: action.global,
                };
                this.act(action, cx);
            }))
            .on_action(cx.listener(|this, action: &SidebarRemoveBookmark, _, cx| {
                this.act(Action::RemoveBookmark(action.index), cx);
            }))
            .on_action(cx.listener(|this, _: &SidebarEmptyRecycleBin, _, cx| {
                this.act(Action::EmptyRecycleBin, cx);
            }))
            .on_action(cx.listener(|this, action: &OpenSpaceLensForPath, _, cx| {
                this.with_app(cx, |app, cx| app.open_disk_cleanup(action.path.clone(), cx));
            }))
            .on_action(cx.listener(|this, action: &OpenPropertiesForPath, _, cx| {
                this.with_app(cx, |app, _| app.open_properties(vec![action.path.clone()]));
            }))
            .on_action(|_: &OpenThisPcProperties, _, _| {
                crate::ui::shell_context_menu::show_this_pc_properties();
            })
            .on_action(|_: &OpenRecycleBinProperties, _, _| {
                crate::ui::shell_context_menu::show_recycle_bin_properties();
            })
            .on_action(cx.listener(|this, _: &SidebarOpenRecycleBin, _, cx| {
                this.with_app(cx, |app, _| {
                    let pane = app.state.focused_tile;
                    app.navigate_to(pane, Location::RecycleBin, NavKind::Push);
                });
            }))
            .on_action(cx.listener(|this, _: &SidebarOpenRecycleBinNewTab, _, cx| {
                this.with_app(cx, |app, _| {
                    let pane = app.state.focused_tile;
                    app.open_new_tab_location(pane, Location::RecycleBin);
                });
            }));
        #[cfg(feature = "provider-host")]
        let panel = {
            use crate::app::cloud::CloudAction;
            let panel = panel
                .on_action(cx.listener(|this, action: &RemoveCloudRemote, _, cx| {
                    let action = CloudAction::RemoveRemote(action.id.clone());
                    this.with_app(cx, |app, _| app.handle_cloud_action(action));
                }))
                .on_action(cx.listener(|this, action: &StartRenameCloudRemote, _, cx| {
                    let action = CloudAction::StartRenameRemote(action.id.clone());
                    this.with_app(cx, |app, _| app.handle_cloud_action(action));
                }))
                .on_action(cx.listener(|this, action: &RemoveNetworkShare, _, cx| {
                    this.with_app(cx, |app, _| app.ask_to_remove_network_share(&action.path));
                }));
            #[cfg(windows)]
            let panel =
                panel.on_action(cx.listener(|this, action: &InstallWinFspForRemote, _, cx| {
                    let retry_id = Some(action.id.clone());
                    this.with_app(cx, |app, _| {
                        let _ = app
                            .cloud_tx
                            .send(atlas_core::cloud::CloudCmd::InstallWinFsp { retry_id });
                    });
                }));
            panel
        };
        panel
    }

    fn with_app(
        &self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut AtlasApp, &mut Context<AtlasApp>),
    ) {
        if let Some(app) = self.app.upgrade() {
            app.update(cx, |app, cx| {
                change(app, cx);
                cx.notify();
            });
        }
    }
}

impl Render for SidebarPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::perf::count("render.sidebar");
        let Some(app) = self.app.upgrade() else {
            return div().into_any_element();
        };
        // Replace geometry only when this retained view rebuilds. App renders
        // alone must preserve the shelf's occlusion and selection rectangles.
        app.update(cx, |this, _| {
            this.dropzone_rects.clear();
            this.pending_drag_hover_targets
                .retain(|target| !matches!(target.id, DragHoverId::Sidebar(_)));
        });
        let (sections, profile, smooth, windows_theme, here) = {
            let app = app.read(cx);
            let profile = app.state.profiles.active();
            (
                profile.sidebar_sections.clone(),
                profile.name.clone(),
                crate::app::scroll_smooth_params(app.state.settings.scroll_smoothness),
                is_windows_theme(&profile.theme),
                app.state.active_tab_data().map(|tab| tab.location.clone()),
            )
        };
        self.scroll.set_smooth(smooth.0, smooth.1);
        self.spot.restart(here.as_ref());
        let ink = kit::ink(cx);
        let rows = Rows {
            app: app.clone(),
            style: SidebarStyle { ink, windows_theme },
            here,
            spot: self.spot.clone(),
            panel: cx.entity_id(),
        };

        let mut list = v_flex()
            .w_full()
            .px(rem_px(SIDE))
            .pt(rem_px(2.0))
            .pb(rem_px(12.0))
            .on_prepaint_child(self.spot.record_region());
        let count = sections.len();
        let mut any = false;
        for (index, section) in sections.iter().enumerate() {
            if section.hidden
                || (section.kind == SectionKind::Linux
                    && atlas_core::fs::paths::list_wsl_roots().is_empty())
            {
                continue;
            }
            // Sections the guide coach can spotlight publish their bounds.
            let anchor = match section.kind {
                SectionKind::Drives => Some((crate::ui::overlays::ANCHOR_DRIVES, "drives:body")),
                SectionKind::Tags => Some((crate::ui::overlays::ANCHOR_TAGS, "tags:body")),
                SectionKind::Cloud => Some((crate::ui::overlays::ANCHOR_CLOUD, "cloud:body")),
                _ => None,
            };
            let spotlight = |id: &'static str, content: AnyElement| {
                div()
                    .w_full()
                    .on_prepaint_child(crate::ui::overlays::guide_anchor(id, &app))
                    .child(content)
                    .into_any_element()
            };
            let mut header = rows.section_header(index, count, section, !any, cx);
            let mut body = rows.section_body(&section.kind, cx);
            if let Some((header_id, body_id)) = anchor {
                header = spotlight(header_id, header);
                body = spotlight(body_id, body);
            }
            any = true;
            list = list
                .child(header)
                .child(crate::ui::reveal::DisclosureBody::new(
                    SharedString::from(format!("sidebar-disclosure-{profile}-{:?}", section.kind)),
                    !section.collapsed,
                    body,
                ));
        }
        if !any {
            list = list.child(
                div()
                    .p(rem_px(8.0))
                    .text_size(rem_px(12.0))
                    .text_color(ink.muted)
                    .child(rust_i18n::t!("sidebar_all_sections_hidden").into_owned()),
            );
        }

        let scroller = div()
            .id("sidebar-scroll")
            .relative()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .on_prepaint_child(sidebar_scroll_recorder(app.clone(), self.scroll.clone()))
            .child(
                div()
                    .id("sidebar-scroll-content")
                    .size_full()
                    .overflow_y_scroll()
                    .overflow_fade(kit::soft_ends(&self.scroll))
                    .track_scroll(&self.scroll)
                    .child(list),
            )
            .vertical_scrollbar(&self.scroll);

        self.with_menu_actions(v_flex(), cx)
            .size_full()
            .track_focus(&self.focus)
            .text_size(rem_px(ROW_TEXT))
            .text_color(ink.fg)
            // The top row is drawn by the root, which can fade it as the panel slides.
            .child(div().flex_none().h(rem_px(kit::TOOLBAR_HEIGHT)))
            .child(scroller)
            .child(crate::ui::sidebar_shelf::shelf(
                &rows,
                &self.shelf_scroll,
                cx,
            ))
            .child(crate::ui::sidebar_menu::footer(&app, window, cx))
            .into_any_element()
    }
}

/// First row of the sidebar: the name of the app, as at the head of any window of the system,
/// then its buttons. Whatever holds no button still drags the window. `shown` is how far the
/// sidebar is out.
pub(crate) fn top_zone(shown: f32, state: &AtlasApp, cx: &Context<AtlasApp>) -> impl IntoElement {
    let app = cx.entity();
    let button = |id: &'static str, glyph, label: &'static str, command: &'static str, action| {
        let shortcut = state.command_shortcut_keystroke(command);
        let app = app.clone();
        let action: Action = action;
        kit::tool_button(id, glyph, false, true, cx)
            .aria_label(rust_i18n::t!(label))
            .tooltip(move |window, cx| {
                Tooltip::new(rust_i18n::t!(label).into_owned())
                    .key_binding(shortcut.clone().map(gpui_component::kbd::Kbd::new))
                    .build(window, cx)
            })
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                act(&app, action.clone(), cx);
            })
    };
    h_flex()
        .absolute()
        .top_0()
        .left_0()
        .w_full()
        .h(rem_px(kit::TOOLBAR_HEIGHT))
        .px(rem_px(SIDE))
        .gap(rem_px(2.0))
        .items_center()
        .opacity(((shown - 0.6) / 0.4).clamp(0.0, 1.0))
        .child(
            h_flex()
                .flex_1()
                .min_w(px(0.0))
                .pl(rem_px(10.0))
                .gap(rem_px(8.0))
                .child(
                    gpui::img("icons/atlas-app-icon.png")
                        .flex_none()
                        .size(rem_px(18.0)),
                )
                .child(div().truncate().text_size(rem_px(ROW_TEXT)).child("Atlas")),
        )
        .child(button(
            "sidebar-open-goto",
            AtlasIcon::Search,
            "cmd_nav_goto_title",
            "nav.goto",
            Action::OpenGotoBar,
        ))
        .child(button(
            "sidebar-collapse-toggle",
            AtlasIcon::SidebarSimple,
            "cmd_view_sidebar_title",
            "view.sidebar",
            Action::ToggleSidebar,
        ))
}
