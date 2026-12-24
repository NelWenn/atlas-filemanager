//! Sections and rows of the sidebar. Every kind of row shares one shape, one way to open
//! and one way to take files.

use crate::app::nav::NavKind;
use crate::app::App as AtlasApp;
use crate::input::action::Action;
use crate::ui::drag_hover::{
    drag_hover_recorder_with_drop, DragHoverCommand, DragHoverDropCommand, DragHoverId,
    DragHoverKind,
};
use crate::ui::icons::{icon, AtlasIcon};
use crate::ui::kit::Ink;
use crate::ui::motion::MotionFeedbackExt as _;
use crate::ui::rem_px;
use crate::ui::root::DraggedFiles;
use crate::ui::sidebar::act;
use crate::ui::sidebar_ink::{icon_or_texture, RowIcon, RowInk, Trailing, ICON, ICON_GAP};
use crate::ui::sidebar_pill::PillCell;
#[cfg(all(feature = "provider-host", windows))]
use crate::InstallWinFspForRemote;
#[cfg(not(windows))]
use crate::{OpenPropertiesForPath, OpenSpaceLensForPath};
use crate::{
    OpenRecycleBinProperties, OpenThisPcProperties, SidebarDeleteTag, SidebarEmptyRecycleBin,
    SidebarHideSection, SidebarMoveSectionDown, SidebarMoveSectionUp, SidebarNewGlobalTag,
    SidebarNewProfileTag, SidebarOpenRecycleBin, SidebarOpenRecycleBinNewTab,
    SidebarRemoveBookmark, SidebarRenameTag, SidebarResetSections, SidebarTogglePlace,
    SidebarToggleSection,
};
#[cfg(feature = "provider-host")]
use crate::{RemoveCloudRemote, RemoveNetworkShare, StartRenameCloudRemote};
use atlas_model::location::Location;
use atlas_model::profiles::{SectionKind, SidebarSection};
use gpui::prelude::*;
use gpui::ColorExt as _;
use gpui::{
    div, hsla, AnyElement, App, Context, Div, Entity, EntityId, FontWeight, Hsla, MouseButton,
    SharedString, Stateful, Window,
};
use gpui_component::menu::{ContextMenuExt, PopupMenu};
use gpui_component::tooltip::Tooltip;
use gpui_component::{h_flex, v_flex, ElementExt};
use std::path::{Path, PathBuf};

/// Height of a row, and the air between two of them.
pub(crate) const ROW_HEIGHT: f32 = 28.0;
pub(crate) const ROW_GAP: f32 = 2.0;
pub(crate) const ROW_TEXT: f32 = 13.0;
pub(crate) const ROW_RADIUS: f32 = 8.0;
pub(crate) const ROW_INSET: f32 = 8.0;
/// Rows stop short of the panel's edges, so the raised pill can cast its shadow.
pub(crate) const SIDE: f32 = 10.0;
/// Recent folders on show.
pub(crate) const RECENT: usize = 8;

const DANGER: Hsla = hsla(0.01, 0.82, 0.57, 1.0);
#[cfg(feature = "provider-host")]
const SUCCESS: Hsla = hsla(0.375, 0.55, 0.45, 1.0);

#[derive(Clone, Copy)]
pub(crate) struct SidebarStyle {
    pub ink: Ink,
    pub windows_theme: bool,
}

/// What the rows of one drawing share.
#[derive(Clone)]
pub(crate) struct Rows {
    pub app: Entity<AtlasApp>,
    pub style: SidebarStyle,
    pub here: Option<Location>,
    /// Told which row is the current one, and where it stands.
    pub spot: PillCell,
    pub panel: EntityId,
}

/// Receives dropped files through the command that the drag overlay announces.
pub(crate) fn accept_files<E: InteractiveElement + ParentElement>(
    row: E,
    app: &Entity<AtlasApp>,
    id: impl Into<String>,
    kind: DragHoverKind,
    open: DragHoverCommand,
    drop: DragHoverDropCommand,
) -> E {
    let receiver = |drop: DragHoverDropCommand| {
        let app = app.clone();
        move |paths: &[PathBuf], internal: bool, window: &mut Window, cx: &mut App| {
            if is_sidebar_drop_allowed(&app, window.mouse_position(), cx) {
                app.update(cx, |app, cx| {
                    app.execute_drag_hover_drop_command(drop.clone(), paths.to_vec(), internal);
                    cx.notify();
                });
            }
        }
    };
    let (internal, external) = (receiver(drop.clone()), receiver(drop.clone()));
    row.on_prepaint_child(drag_hover_recorder_with_drop(
        DragHoverId::Sidebar(id.into()),
        kind,
        open,
        drop,
        app,
    ))
    .on_drop::<DraggedFiles>(move |files, window, cx| internal(&files.paths, true, window, cx))
    .on_drop::<gpui::ExternalPaths>(move |files, window, cx| {
        external(files.paths(), false, window, cx);
    })
}

/// Rows scrolled under the shelf or out of the panel keep their geometry: they must not
/// catch what is dropped there.
pub(crate) fn is_sidebar_drop_allowed(
    app: &Entity<AtlasApp>,
    pos: gpui::Point<gpui::Pixels>,
    cx: &App,
) -> bool {
    let app = app.read(cx);
    !app.dropzone_bounds
        .is_some_and(|shelf| shelf.contains(&pos))
        && app
            .sidebar_scroll_region
            .as_ref()
            .is_none_or(|(region, _)| region.contains(&pos))
}

impl Rows {
    fn is_here(&self, path: &Path) -> bool {
        self.here.as_ref().and_then(Location::fs_dir) == Some(path)
    }

    /// The shape every row shares. The current one is raised by the pill underneath.
    pub(crate) fn row(
        &self,
        id: &SharedString,
        name: impl Into<SharedString>,
        active: bool,
    ) -> Stateful<Div> {
        let ink = self.style.ink;
        let row = h_flex()
            .id(id.clone())
            .role(gpui::Role::Button)
            .aria_label(name)
            .aria_selected(active)
            .w_full()
            .flex_none()
            .h(rem_px(ROW_HEIGHT))
            .px(rem_px(ROW_INSET))
            .gap(rem_px(ICON_GAP))
            .rounded(rem_px(ROW_RADIUS))
            .block_mouse_except_scroll();
        if active {
            row.font_weight(FontWeight::MEDIUM)
                .on_prepaint_child(self.spot.record_row(id.clone()))
        } else {
            row.motion_feedback()
                .hover(move |s| s.bg(ink.hover))
                .active(move |s| s.bg(ink.pressed))
        }
    }

    /// `path` lends its own icon to the row on themes that use the system's.
    fn ink(
        &self,
        label: impl Into<String>,
        glyph: AtlasIcon,
        path: Option<&Path>,
        active: bool,
        cx: &App,
    ) -> RowInk {
        let SidebarStyle { ink, windows_theme } = self.style;
        let color = if active {
            ink.accent
        } else {
            ink.fg.opacity(0.72)
        };
        let texture = path
            .filter(|_| windows_theme)
            .and_then(|path| self.app.read(cx).grid_thumbnail(path));
        let icon = icon_or_texture(glyph, texture, color);
        RowInk::new(label, icon, ink.fg, windows_theme)
    }

    #[cfg_attr(not(windows), allow(unused_variables))]
    fn asks_system_icon(&self, row: Stateful<Div>, path: &Path) -> Stateful<Div> {
        #[cfg(windows)]
        if self.style.windows_theme {
            let (app, path) = (self.app.clone(), path.to_path_buf());
            return row.on_prepaint_child(move |_, _, cx| {
                app.update(cx, |app, _| app.request_shell_thumbnail_or_icon(&path));
            });
        }
        row
    }

    fn count(&self, items: Option<u32>) -> Option<Trailing> {
        let grouped = |items| crate::ui::humanize::grouped(u64::from(items));
        items.map(|items| Trailing::Text(grouped(items), self.style.ink.muted))
    }

    /// Goes where the row `id` leads, and raises that row rather than its twins.
    fn opens(
        &self,
        id: &SharedString,
        open: impl Fn(&mut AtlasApp, &mut Context<AtlasApp>) + 'static,
    ) -> impl Fn(&mut App) + 'static {
        let (app, spot, id, panel) = (self.app.clone(), self.spot.clone(), id.clone(), self.panel);
        move |cx| {
            spot.pick(id.clone());
            app.update(cx, |app, cx| {
                open(app, cx);
                cx.notify();
            });
            cx.notify(panel);
        }
    }

    fn opens_folder(&self, id: &SharedString, path: &Path) -> impl Fn(&mut App) + 'static {
        let path = path.to_path_buf();
        self.opens(id, move |app, _| {
            let pane = app.state.focused_tile;
            app.navigate(pane, path.clone());
        })
    }

    /// A folder that opens on press, takes files and says how many items it holds.
    fn folder(
        &self,
        id: impl Into<SharedString>,
        label: String,
        glyph: AtlasIcon,
        path: &Path,
        by_order: bool,
        cx: &App,
    ) -> AnyElement {
        let id = id.into();
        let active = self.is_here(path) && self.spot.claim(&id, by_order);
        let open = self.opens_folder(&id, path);
        let (menu, menu_path) = (self.app.clone(), path.to_path_buf());
        let row = self.row(&id, label.clone(), active).child(
            self.ink(label, glyph, Some(path), active, cx)
                .trailing(self.count(self.app.read(cx).folder_items(path)))
                .into_element(),
        );
        self.takes_folder_files(self.asks_system_icon(row, path), &id, path)
            .on_mouse_down(MouseButton::Left, move |_, _, cx| open(cx))
            .on_mouse_down(MouseButton::Right, move |ev, window, cx| {
                cx.stop_propagation();
                menu.update(cx, |app, cx| {
                    app.open_ctx_menu(vec![menu_path.clone()], ev.position, window, cx);
                    cx.notify();
                });
            })
            .into_any_element()
    }

    fn takes_folder_files(
        &self,
        row: Stateful<Div>,
        id: &SharedString,
        path: &Path,
    ) -> Stateful<Div> {
        accept_files(
            row,
            &self.app,
            id.to_string(),
            DragHoverKind::Folder,
            DragHoverCommand::NavigatePath(path.to_path_buf()),
            DragHoverDropCommand::TransferTo(path.to_path_buf()),
        )
    }

    /// What a section says when it has nothing to list.
    fn note(&self, text: impl Into<String>) -> Div {
        let muted = self.style.ink.muted;
        div()
            .w_full()
            .flex()
            .flex_none()
            .h(rem_px(24.0))
            .px(rem_px(ROW_INSET))
            .text_size(rem_px(12.0))
            .child(RowInk::new(text, RowIcon::None, muted, false).into_element())
    }

    /// A quiet row that does something instead of leading somewhere.
    #[cfg(feature = "provider-host")]
    fn command(
        &self,
        id: &'static str,
        label: String,
        glyph: AtlasIcon,
        enabled: bool,
        run: impl Fn(&mut AtlasApp) + 'static,
    ) -> AnyElement {
        let muted = self.style.ink.muted;
        let app = self.app.clone();
        self.row(&id.into(), label.clone(), false)
            .child(RowInk::new(label, RowIcon::Theme(glyph, muted), muted, false).into_element())
            .when(enabled, |row| {
                row.on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    app.update(cx, |app, cx| {
                        run(app);
                        cx.notify();
                    });
                })
            })
            .into_any_element()
    }

    pub(crate) fn section_header(
        &self,
        index: usize,
        count: usize,
        section: &SidebarSection,
        first: bool,
        cx: &App,
    ) -> AnyElement {
        let ink = self.style.ink;
        let kind = section.kind.clone();
        let collapsed = section.collapsed;
        let app = self.app.read(cx);
        let label = section_label(&kind);
        let hidden_places = app
            .state
            .profiles
            .active()
            .scoped::<atlas_model::profiles::HiddenPlacesFeature>();
        let id = SharedString::from(format!("sidebar-section-{index}"));
        let toggle = self.app.clone();
        // Its tools only show under the pointer, except the arrow that says "folded".
        let tool = |shown: bool, id: SharedString, group: SharedString| {
            div()
                .id(id)
                .flex_none()
                .size(rem_px(20.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(rem_px(5.0))
                .opacity(if shown { 1.0 } else { 0.0 })
                .motion_feedback()
                .group_hover(group, |s| s.opacity(1.0))
        };
        let add_tag = (kind == SectionKind::Tags).then(|| {
            let app = self.app.clone();
            let id = SharedString::from(format!("sidebar-tags-add-{index}"));
            tool(false, id, "sidebar-section-header".into())
                .hover(move |s| s.bg(ink.pressed))
                .tooltip(|window, cx| {
                    Tooltip::new(rust_i18n::t!("ctx_new_tag").into_owned()).build(window, cx)
                })
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    act(&app, Action::OpenCreateTagOverlay { global: false }, cx);
                })
                .child(icon(AtlasIcon::Plus, 12.0, ink.muted))
        });
        let arrow = tool(
            collapsed,
            format!("sidebar-section-arrow-{index}").into(),
            "sidebar-section-header".into(),
        )
        .child(crate::ui::reveal::chevron(
            SharedString::from(format!("sidebar-chevron-{kind:?}")),
            !collapsed,
            ink.muted,
        ));
        let header = h_flex()
            .id(id)
            .group("sidebar-section-header")
            .w_full()
            .flex_none()
            .h(rem_px(26.0))
            .when(!first, |header| header.mt(rem_px(14.0)))
            .pl(rem_px(ROW_INSET))
            .pr(rem_px(2.0))
            .block_mouse_except_scroll()
            .text_size(rem_px(11.5))
            .font_weight(FontWeight::SEMIBOLD)
            .child(RowInk::new(label, RowIcon::None, ink.muted, false).into_element())
            .children(add_tag)
            .child(arrow)
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                act(&toggle, Action::ToggleSidebarSection(index), cx);
            })
            .when(kind == SectionKind::Bookmarks, |header| {
                accept_files(
                    header,
                    &self.app,
                    "bookmarks-header",
                    DragHoverKind::Nav,
                    DragHoverCommand::Process(Action::CloseOverlays),
                    DragHoverDropCommand::AddBookmarks,
                )
            });
        header
            .context_menu(move |menu, window, cx| {
                section_menu(
                    menu,
                    index,
                    count,
                    &kind,
                    collapsed,
                    hidden_places.clone(),
                    window,
                    cx,
                )
            })
            .into_any_element()
    }

    pub(crate) fn section_body(&self, kind: &SectionKind, cx: &App) -> AnyElement {
        let list = v_flex().w_full().gap(rem_px(ROW_GAP));
        match kind {
            SectionKind::Places => list.children(self.places(cx)).into_any_element(),
            SectionKind::Bookmarks => self.bookmarks(cx),
            SectionKind::Tags => list.children(self.tags(cx)).into_any_element(),
            SectionKind::Linux => list
                .children(atlas_core::fs::paths::list_wsl_roots().iter().map(|path| {
                    let label = atlas_core::fs::paths::wsl_distro_name(path)
                        .unwrap_or_else(|| path.display().to_string());
                    let id = format!("linux-{}", path.display());
                    self.folder(id, label, AtlasIcon::TerminalWindow, path, true, cx)
                }))
                .into_any_element(),
            SectionKind::Drives => list.children(self.drives(cx)).into_any_element(),
            SectionKind::Recent => self.recent(cx),
            #[cfg(feature = "provider-host")]
            SectionKind::Cloud => list.children(self.network(cx)).into_any_element(),
            #[cfg(not(feature = "provider-host"))]
            SectionKind::Cloud => self
                .note(rust_i18n::t!("sidebar_no_cloud"))
                .into_any_element(),
        }
    }

    fn places(&self, cx: &App) -> Vec<AnyElement> {
        let hidden = self
            .app
            .read(cx)
            .state
            .profiles
            .active()
            .scoped::<atlas_model::profiles::HiddenPlacesFeature>();
        let mut rows: Vec<_> = visible_places(&hidden)
            .into_iter()
            .map(|(key, glyph, label, path)| {
                self.folder(format!("place-{key}"), label, glyph, &path, true, cx)
            })
            .collect();
        if !hidden.iter().any(|place| place == RECYCLE_BIN_PLACE) {
            rows.push(self.recycle_bin(cx));
        }
        rows
    }

    fn recycle_bin(&self, cx: &App) -> AnyElement {
        let SidebarStyle { ink, windows_theme } = self.style;
        let id = SharedString::from("place-recycle-bin");
        let active = self.here == Some(Location::RecycleBin) && self.spot.claim(&id, true);
        #[cfg(windows)]
        let texture = windows_theme
            .then(|| self.app.read(cx).shell_recycle_bin_icon())
            .flatten();
        #[cfg(not(windows))]
        let texture = None;
        let _ = cx;
        let label = rust_i18n::t!("sidebar_recycle_bin");
        let open = self.opens(&id, |app, _| {
            let pane = app.state.focused_tile;
            app.navigate_to(pane, Location::RecycleBin, NavKind::Push);
        });
        let status = self.app.clone();
        let row = self
            .row(&id, label.to_string(), active)
            .child(crate::ui::sidebar_feedback::RecycleIcon {
                app: self.app.clone(),
                texture,
                color: if active {
                    ink.accent
                } else {
                    ink.fg.opacity(0.72)
                },
                windows: windows_theme,
                size: ICON,
            })
            .child(RowInk::new(label, RowIcon::None, ink.fg, windows_theme).into_element())
            .on_prepaint_child(move |_, _, cx| {
                status.update(cx, |app, _| {
                    app.request_recycle_bin_status(false);
                    if windows_theme {
                        app.request_shell_recycle_bin_icon();
                    }
                });
            })
            .on_mouse_down(MouseButton::Left, move |_, _, cx| open(cx));
        accept_files(
            row,
            &self.app,
            id.to_string(),
            DragHoverKind::Nav,
            DragHoverCommand::NavigateLocation(Location::RecycleBin),
            DragHoverDropCommand::TrashPaths,
        )
        .context_menu(|menu, _, _| {
            let menu = menu
                .menu(rust_i18n::t!("root_open"), Box::new(SidebarOpenRecycleBin))
                .menu(
                    rust_i18n::t!("palette_open_new_tab"),
                    Box::new(SidebarOpenRecycleBinNewTab),
                )
                .separator()
                .menu(
                    rust_i18n::t!("cmd_recycle_empty_title"),
                    Box::new(SidebarEmptyRecycleBin),
                );
            if !cfg!(windows) {
                return menu;
            }
            menu.separator().menu(
                rust_i18n::t!("root_properties"),
                Box::new(OpenRecycleBinProperties),
            )
        })
        .into_any_element()
    }

    fn bookmarks(&self, cx: &App) -> AnyElement {
        let profile = self.app.read(cx).state.profiles.active();
        let items: Vec<_> = profile
            .bookmarks
            .iter()
            .map(|bookmark| (bookmark.name.clone(), bookmark.path.clone()))
            .collect();
        // The rows are built later, so the current one has to be known by now.
        let active = items.iter().position(|(_, path)| {
            self.is_here(path) && self.spot.claim(&bookmark_id(&profile.name, path), true)
        });
        let empty = items.is_empty().then(|| {
            accept_files(
                self.note(rust_i18n::t!("sidebar_no_bookmarks")),
                &self.app,
                "empty-bookmarks",
                DragHoverKind::Nav,
                DragHoverCommand::Process(Action::CloseOverlays),
                DragHoverDropCommand::AddBookmarks,
            )
        });
        v_flex()
            .w_full()
            .children(empty)
            .child(crate::ui::sidebar_bookmarks::BookmarkCollection {
                items,
                rows: self.clone(),
                active,
            })
            .into_any_element()
    }

    /// Unlike the other rows it opens on release: a press may start moving it around.
    pub(crate) fn bookmark(
        &self,
        index: usize,
        label: String,
        path: &Path,
        profile: &str,
        active: bool,
        cx: &App,
    ) -> AnyElement {
        let id = bookmark_id(profile, path);
        let drag = crate::ui::sidebar_bookmarks::BookmarkDrag {
            path: path.to_path_buf(),
            profile: profile.to_string(),
            label: label.clone(),
        };
        let drag_app = self.app.clone();
        let open = self.opens_folder(&id, path);
        let row = self.row(&id, label.clone(), active).child(
            self.ink(label, AtlasIcon::Folder, Some(path), active, cx)
                .trailing(self.count(self.app.read(cx).folder_items(path)))
                .into_element(),
        );
        accept_files(
            self.asks_system_icon(row, path),
            &self.app,
            id.to_string(),
            DragHoverKind::Nav,
            DragHoverCommand::NavigatePath(path.to_path_buf()),
            DragHoverDropCommand::TransferTo(path.to_path_buf()),
        )
        .on_drag(drag, move |drag, _, _, cx| {
            drag_app.update(cx, |app, cx| {
                app.begin_bookmark_drag();
                cx.notify();
            });
            cx.new(|_| drag.clone())
        })
        .on_click(move |_, _, cx| open(cx))
        .context_menu(move |menu, _, _| {
            menu.menu(
                rust_i18n::t!("sidebar_remove_bookmark"),
                Box::new(SidebarRemoveBookmark { index }),
            )
        })
        .into_any_element()
    }

    fn tags(&self, cx: &App) -> Vec<AnyElement> {
        let state = &self.app.read(cx).state;
        let rows: Vec<_> = state
            .tag_cache
            .visible_defs(&state.profiles.active().name)
            .map(|tag| self.tag(tag))
            .collect();
        if rows.is_empty() {
            return vec![self
                .note(rust_i18n::t!("sidebar_no_tags"))
                .into_any_element()];
        }
        rows
    }

    fn tag(&self, tag: &atlas_model::tag_cache::TagDef) -> AnyElement {
        let SidebarStyle { ink, windows_theme } = self.style;
        let (tag_id, color, global) = (tag.id, tag.color, tag.profile.is_none());
        let id = SharedString::from(format!("tag-{}", tag_id.0));
        let active = self.here == Some(Location::Tag(tag_id)) && self.spot.claim(&id, true);
        let [r, g, b] = color.map(u32::from);
        let swatch = gpui::rgb_to_hsla(gpui::rgb((r << 16) | (g << 8) | b));
        let open = self.opens(&id, move |app, _| {
            let pane = app.state.focused_tile;
            app.open_tag_results(pane, tag_id);
        });
        let name = tag.name.clone();
        let row = self
            .row(&id, name.to_string(), active)
            .child(
                RowInk::new(&*name, RowIcon::Swatch(swatch), ink.fg, windows_theme)
                    .trailing(self.count(Some(tag.files).filter(|files| *files > 0)))
                    .into_element(),
            )
            .when(global, |row| {
                row.tooltip(|window, cx| {
                    Tooltip::new(rust_i18n::t!("tag_global_hint").into_owned()).build(window, cx)
                })
            })
            .on_mouse_down(MouseButton::Left, move |_, _, cx| open(cx));
        accept_files(
            row,
            &self.app,
            id.to_string(),
            DragHoverKind::Nav,
            DragHoverCommand::OpenTag(tag_id),
            DragHoverDropCommand::AssignTag(tag_id),
        )
        .context_menu(move |menu, _, _| {
            menu.menu(
                rust_i18n::t!("tag_rename"),
                Box::new(SidebarRenameTag {
                    tag: tag_id,
                    name: name.clone(),
                    color,
                    global,
                }),
            )
            .menu(
                rust_i18n::t!("tag_delete"),
                Box::new(SidebarDeleteTag { tag: tag_id }),
            )
        })
        .into_any_element()
    }

    fn drives(&self, cx: &App) -> Vec<AnyElement> {
        #[cfg(target_os = "linux")]
        let removable = atlas_core::fs::udisks::list_removable();
        #[cfg(not(target_os = "linux"))]
        let removable: Vec<atlas_core::fs::udisks::RemovableDevice> = Vec::new();
        let mut rows: Vec<_> = atlas_core::fs::mounts::list_drives()
            .into_iter()
            .filter(|drive| {
                !removable
                    .iter()
                    .any(|device| device.mount_point.as_ref() == Some(&drive.mount_point))
            })
            .map(|drive| self.drive(&drive, cx))
            .collect();
        rows.extend(removable.iter().map(|device| self.removable(device)));
        if rows.is_empty() {
            rows.push(
                self.note(rust_i18n::t!("sidebar_no_drives"))
                    .into_any_element(),
            );
        }
        rows
    }

    /// A volume, with a small gauge of the room it has left.
    fn drive(&self, drive: &atlas_core::fs::mounts::DriveInfo, cx: &App) -> AnyElement {
        let ink = self.style.ink;
        let path = drive.mount_point.clone();
        let id = SharedString::from(format!("drive-{}", path.display()));
        let active = self.is_here(&path) && self.spot.claim(&id, true);
        let name = crate::ui::humanize::drive_name(drive);
        let used = drive.used_fraction();
        let gauge = (drive.total_bytes > 0).then(|| {
            let color = if used > 0.9 {
                DANGER
            } else {
                ink.fg.opacity(0.5)
            };
            Trailing::Meter(used, color)
        });
        let free = crate::ui::humanize::format_size(drive.available_bytes);
        let free = rust_i18n::t!("sidebar_free_space", size = free).into_owned();
        let open = self.opens_folder(&id, &path);
        let row = self
            .row(&id, name.clone(), active)
            .child(
                self.ink(&name, drive_icon(drive), Some(&path), active, cx)
                    .trailing(gauge)
                    .into_element(),
            )
            .when(drive.total_bytes > 0, |row| {
                row.tooltip(move |window, cx| Tooltip::new(free.clone()).build(window, cx))
            })
            .on_mouse_down(MouseButton::Left, move |_, _, cx| open(cx));
        let row = self.takes_folder_files(self.asks_system_icon(row, &path), &id, &path);
        // Windows has verbs of its own for volumes (eject, format, BitLocker…).
        #[cfg(windows)]
        {
            let app = self.app.clone();
            row.on_mouse_down(MouseButton::Right, move |ev, window, cx| {
                cx.stop_propagation();
                app.update(cx, |app, cx| {
                    app.open_ctx_menu(vec![path.clone()], ev.position, window, cx);
                    cx.notify();
                });
            })
            .into_any_element()
        }
        #[cfg(not(windows))]
        row.context_menu(move |menu, _, _| {
            menu.menu(
                rust_i18n::t!("sidebar_analyze_space"),
                Box::new(OpenSpaceLensForPath { path: path.clone() }),
            )
            .menu(
                rust_i18n::t!("root_properties"),
                Box::new(OpenPropertiesForPath { path: path.clone() }),
            )
        })
        .into_any_element()
    }

    /// A Linux device that can be plugged in without being mounted yet.
    fn removable(&self, device: &atlas_core::fs::udisks::RemovableDevice) -> AnyElement {
        let ink = self.style.ink;
        let id = SharedString::from(format!("removable-{}", device.dev));
        let mounted = device.mount_point.clone();
        let active =
            mounted.as_deref().is_some_and(|path| self.is_here(path)) && self.spot.claim(&id, true);
        let color = if active {
            ink.accent
        } else {
            ink.fg.opacity(if mounted.is_some() { 0.72 } else { 0.42 })
        };
        let toggle_mount = {
            let (app, dev, mounted) = (self.app.clone(), device.dev.clone(), mounted.is_some());
            move |cx: &mut App| {
                app.update(cx, |app, _| {
                    if mounted {
                        app.unmount_device(dev.clone());
                    } else {
                        app.mount_device(dev.clone());
                    }
                });
            }
        };
        let (glyph, tip) = if mounted.is_some() {
            (AtlasIcon::Minus, rust_i18n::t!("cloud_ctx_unmount"))
        } else {
            (AtlasIcon::Plus, rust_i18n::t!("cloud_ctx_mount"))
        };
        let tip = tip.into_owned();
        let button = div()
            .id(SharedString::from(format!("eject-btn-{}", device.dev)))
            .flex_none()
            .size(rem_px(20.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(rem_px(5.0))
            .motion_feedback()
            .hover(move |s| s.bg(ink.pressed))
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .on_mouse_down(MouseButton::Left, {
                let toggle_mount = toggle_mount.clone();
                move |_, _, cx| {
                    cx.stop_propagation();
                    toggle_mount(cx);
                }
            })
            .child(icon(glyph, 12.0, ink.muted));
        let row = self
            .row(&id, device.label.to_string(), active)
            .child(
                RowInk::new(
                    &*device.label,
                    RowIcon::Theme(AtlasIcon::Usb, color),
                    ink.fg,
                    self.style.windows_theme,
                )
                .trailing(Trailing::Text(device.size.clone(), ink.muted))
                .into_element(),
            )
            .child(button);
        match mounted {
            Some(path) => {
                let open = self.opens_folder(&id, &path);
                row.on_mouse_down(MouseButton::Left, move |_, _, cx| open(cx))
            }
            None => row.on_mouse_down(MouseButton::Left, move |_, _, cx| toggle_mount(cx)),
        }
        .into_any_element()
    }

    fn recent(&self, cx: &App) -> AnyElement {
        let app = self.app.read(cx);
        let items = app
            .recent_folders()
            .iter()
            .rev()
            .take(RECENT)
            .map(|path| {
                let label = crate::ui::humanize::folder_name(path);
                let id = format!("recent-{}", path.display());
                crate::ui::sidebar_collection::ReferenceItem {
                    path: path.clone(),
                    content: self.folder(id, label.clone(), AtlasIcon::Folder, path, false, cx),
                    label,
                }
            })
            .collect();
        crate::ui::sidebar_collection::ReferenceCollection {
            id: SharedString::from(format!(
                "recent-reference-motion-{}",
                app.state.profiles.active().name
            )),
            app: self.app.clone(),
            items,
            extent: ROW_HEIGHT,
            gap: ROW_GAP,
            horizontal: false,
            icon: AtlasIcon::Folder,
            color: self.style.ink.muted,
            windows: self.style.windows_theme,
            empty: Some(
                self.note(rust_i18n::t!("sidebar_no_recent"))
                    .into_any_element(),
            ),
        }
        .into_any_element()
    }
}

#[cfg(feature = "provider-host")]
impl Rows {
    fn network(&self, cx: &App) -> Vec<AnyElement> {
        let app = self.app.read(cx);
        let cloud = app.ext_registry.has_sidebar_section("cloud");
        let mut rows = Vec::new();
        if cloud {
            rows.extend(native_cloud_folders().into_iter().map(|(label, path)| {
                let id = format!("native-cloud-{}", path.display());
                self.folder(id, label, AtlasIcon::Cloud, &path, true, cx)
            }));
        }
        rows.extend(app.state.cloud.network_shares.iter().map(|s| self.share(s)));
        if cloud {
            rows.extend(app.state.cloud.remotes.iter().map(|r| self.remote(r)));
        }
        rows.extend(app.discovered_hosts.iter().map(|host| self.host(host)));
        let scanning = app.network_scanning;
        if app.network_scanned_once && !scanning && app.discovered_hosts.is_empty() {
            rows.push(
                self.note(rust_i18n::t!("sidebar_network_no_devices"))
                    .into_any_element(),
            );
        }
        rows.push(
            self.command(
                "network-scan-row",
                if scanning {
                    rust_i18n::t!("sidebar_scanning_network")
                } else {
                    rust_i18n::t!("sidebar_scan_network")
                }
                .into_owned(),
                AtlasIcon::GlobeSimple,
                !scanning,
                AtlasApp::scan_network_hosts,
            ),
        );
        if cloud {
            rows.push(self.command(
                "cloud-add-row",
                rust_i18n::t!("cloud_add_row").into_owned(),
                AtlasIcon::Plus,
                true,
                |app| {
                    app.handle_cloud_action(crate::app::cloud::CloudAction::ShowAddDialog(true));
                },
            ));
        }
        rows
    }

    /// A share opened through the system (`\\server\share`). The shell is never asked for its
    /// icon or its menu: a server that is switched off would hold them up.
    fn share(&self, share: &atlas_model::network_share::NetworkShare) -> AnyElement {
        let SidebarStyle { ink, windows_theme } = self.style;
        let path = PathBuf::from(&share.path);
        let id = SharedString::from(format!("network-share-{}", share.path));
        let active = self.is_here(&path) && self.spot.claim(&id, true);
        let color = if active {
            ink.accent
        } else {
            ink.fg.opacity(0.72)
        };
        let open = self.opens_folder(&id, &path);
        let row = self
            .row(&id, share.name.to_string(), active)
            .child(
                RowInk::new(
                    &*share.name,
                    RowIcon::Theme(AtlasIcon::HardDrives, color),
                    ink.fg,
                    windows_theme,
                )
                .into_element(),
            )
            .on_mouse_down(MouseButton::Left, move |_, _, cx| open(cx));
        let share = share.path.clone();
        self.takes_folder_files(row, &id, &path)
            .context_menu(move |menu, _, _| {
                menu.menu(
                    rust_i18n::t!("cloud_ctx_remove"),
                    Box::new(RemoveNetworkShare {
                        path: share.clone(),
                    }),
                )
            })
            .into_any_element()
    }

    /// An online account: browsed in place, or mounted as a folder.
    fn remote(&self, remote: &atlas_model::cloud_model::CloudRemote) -> AnyElement {
        use crate::app::cloud::{remote_sentinel, CloudAction};
        use atlas_model::cloud_model::RemoteStatus;

        let SidebarStyle { ink, windows_theme } = self.style;
        let remote_id = remote.id.clone();
        let id = SharedString::from(format!("cloud-remote-{remote_id}"));
        let current = match (&self.here, &remote.status) {
            (Some(Location::Remote { id, path }), _) => *id == remote_id && path.is_empty(),
            (_, RemoteStatus::Mounted(path)) => self.is_here(path),
            _ => false,
        };
        let active = current && self.spot.claim(&id, true);
        let status = |key: &'static str| rust_i18n::t!(key).into_owned();
        let busy = |key| Some(Trailing::Text(status(key), ink.muted));
        let (trailing, tip) = match &remote.status {
            RemoteStatus::Idle => (None, None),
            RemoteStatus::Connecting => (busy("cloud_status_connecting"), None),
            RemoteStatus::Mounting => (busy("cloud_status_mounting"), None),
            RemoteStatus::Mounted(_) => (
                Some(Trailing::Dot(SUCCESS)),
                Some(status("cloud_status_mounted")),
            ),
            RemoteStatus::BrowseFallback(_) => (None, Some(status("cloud_status_browse"))),
            RemoteStatus::Error(message) => (
                Some(Trailing::Dot(DANGER)),
                Some(format!("{} · {message}", status("cloud_status_error"))),
            ),
        };
        // Mounted accounts take files through their folder, the others at their root.
        let (open, files) = match &remote.status {
            RemoteStatus::Connecting | RemoteStatus::Mounting => (None, PathBuf::new()),
            RemoteStatus::Mounted(path) => (
                Some(CloudAction::OpenMount(remote_id.clone())),
                path.clone(),
            ),
            _ => (
                Some(CloudAction::OpenAccess(remote_id.clone())),
                remote_sentinel(&remote_id, ""),
            ),
        };
        let color = if active {
            ink.accent
        } else {
            ink.fg.opacity(0.72)
        };
        let row = self
            .row(&id, remote.name.to_string(), active)
            .child(
                RowInk::new(
                    &*remote.name,
                    RowIcon::Theme(AtlasIcon::Cloud, color),
                    ink.fg,
                    windows_theme,
                )
                .trailing(trailing)
                .into_element(),
            )
            .when_some(tip, |row, tip| {
                row.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            })
            .when_some(open, |row, action| {
                let action = Action::Cloud(action);
                let press = action.clone();
                let open = self.opens(&id, move |app, _| app.process_actions([press.clone()]));
                accept_files(
                    row,
                    &self.app,
                    id.to_string(),
                    DragHoverKind::Nav,
                    DragHoverCommand::Process(action),
                    DragHoverDropCommand::TransferTo(files),
                )
                .on_mouse_down(MouseButton::Left, move |_, _, cx| open(cx))
            });
        #[cfg(windows)]
        let mountable = matches!(remote.status, RemoteStatus::BrowseFallback(_));
        row.context_menu(move |menu, _, _| {
            let menu = menu
                .menu(
                    rust_i18n::t!("cloud_ctx_rename"),
                    Box::new(StartRenameCloudRemote {
                        id: remote_id.clone(),
                    }),
                )
                .menu(
                    rust_i18n::t!("cloud_ctx_remove"),
                    Box::new(RemoveCloudRemote {
                        id: remote_id.clone(),
                    }),
                );
            #[cfg(windows)]
            if mountable {
                return menu.menu(
                    rust_i18n::t!("cloud_ctx_install_winfsp"),
                    Box::new(InstallWinFspForRemote {
                        id: remote_id.clone(),
                    }),
                );
            }
            menu
        })
        .into_any_element()
    }

    /// A machine that announced itself on the local network.
    fn host(&self, host: &atlas_model::network_share::DiscoveredHost) -> AnyElement {
        let SidebarStyle { ink, windows_theme } = self.style;
        let id = SharedString::from(format!("net-host-{}-{}", host.host, host.name));
        let (app, target) = (self.app.clone(), host.clone());
        let services = Some(host.services.join(" · ")).filter(|services| !services.is_empty());
        self.row(&id, host.name.to_string(), false)
            .child(
                RowInk::new(
                    &*host.name,
                    RowIcon::Theme(AtlasIcon::Monitor, ink.fg.opacity(0.72)),
                    ink.fg,
                    windows_theme,
                )
                .trailing(services.map(|services| Trailing::Text(services, ink.muted)))
                .into_element(),
            )
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                app.update(cx, |app, cx| {
                    app.open_discovered_host(target.clone());
                    cx.notify();
                });
            })
            .into_any_element()
    }
}

pub(crate) fn bookmark_id(profile: &str, path: &Path) -> SharedString {
    format!("bookmark-{profile}-{}", path.display()).into()
}

fn section_label(kind: &SectionKind) -> String {
    match kind {
        SectionKind::Places => rust_i18n::t!("sidebar_places"),
        SectionKind::Bookmarks => rust_i18n::t!("sidebar_bookmarks"),
        SectionKind::Tags => rust_i18n::t!("sidebar_tags"),
        SectionKind::Linux => rust_i18n::t!("sidebar_linux"),
        SectionKind::Drives => rust_i18n::t!("sidebar_drives"),
        SectionKind::Cloud => rust_i18n::t!("sidebar_cloud"),
        SectionKind::Recent => rust_i18n::t!("sidebar_recent"),
    }
    .into_owned()
}

#[allow(clippy::too_many_arguments)]
fn section_menu(
    menu: PopupMenu,
    index: usize,
    count: usize,
    kind: &SectionKind,
    collapsed: bool,
    hidden_places: Vec<String>,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let fold = if collapsed {
        rust_i18n::t!("sidebar_expand")
    } else {
        rust_i18n::t!("sidebar_collapse")
    };
    let mut menu = menu
        .menu(fold, Box::new(SidebarToggleSection { index }))
        .menu(
            rust_i18n::t!("sidebar_hide_section"),
            Box::new(SidebarHideSection { index }),
        )
        .separator();
    if index > 0 {
        menu = menu.menu(
            rust_i18n::t!("sidebar_move_up"),
            Box::new(SidebarMoveSectionUp { index }),
        );
    }
    if index + 1 < count {
        menu = menu.menu(
            rust_i18n::t!("sidebar_move_down"),
            Box::new(SidebarMoveSectionDown { index }),
        );
    }
    if *kind == SectionKind::Places {
        // Each place can be shown or hidden on its own (#93).
        menu = menu.separator().submenu(
            rust_i18n::t!("sidebar_show_places"),
            window,
            cx,
            move |menu, _, _| {
                place_keys().into_iter().fold(menu, |menu, (key, label)| {
                    menu.menu_with_check(
                        label,
                        !hidden_places.iter().any(|place| place == key),
                        Box::new(SidebarTogglePlace {
                            place: key.to_string(),
                        }),
                    )
                })
            },
        );
    }
    menu = menu.separator().menu(
        rust_i18n::t!("sidebar_restore_order"),
        Box::new(SidebarResetSections),
    );
    match kind {
        SectionKind::Tags => menu
            .separator()
            .menu(
                rust_i18n::t!("sidebar_new_global_tag"),
                Box::new(SidebarNewGlobalTag),
            )
            .menu(
                rust_i18n::t!("sidebar_new_profile_tag"),
                Box::new(SidebarNewProfileTag),
            ),
        SectionKind::Drives if cfg!(windows) => menu.separator().menu(
            rust_i18n::t!("root_properties"),
            Box::new(OpenThisPcProperties),
        ),
        _ => menu,
    }
}

pub(crate) fn drive_icon(drive: &atlas_core::fs::mounts::DriveInfo) -> AtlasIcon {
    if drive.is_removable {
        AtlasIcon::Usb
    } else if drive.is_system {
        AtlasIcon::HardDriveSystem
    } else {
        AtlasIcon::HardDrive
    }
}

/// Key of the Recycle Bin among the places (see [`visible_places`]).
const RECYCLE_BIN_PLACE: &str = "recycle-bin";

/// Every place as (key, label), in sidebar order, the Recycle Bin last.
fn place_keys() -> Vec<(&'static str, String)> {
    let mut places: Vec<_> = place_folders()
        .into_iter()
        .map(|(key, _, label, _)| (key, label))
        .collect();
    places.push((
        RECYCLE_BIN_PLACE,
        rust_i18n::t!("sidebar_recycle_bin").into_owned(),
    ));
    places
}

pub(crate) fn place_folders() -> [(&'static str, AtlasIcon, String, Option<PathBuf>); 7] {
    use AtlasIcon::{Audio, Download, House, Image, Monitor, TextFile, Video};
    [
        ("home", House, "sidebar_home", dirs::home_dir()),
        ("desktop", Monitor, "sidebar_desktop", dirs::desktop_dir()),
        (
            "documents",
            TextFile,
            "sidebar_documents",
            dirs::document_dir(),
        ),
        (
            "downloads",
            Download,
            "sidebar_downloads",
            dirs::download_dir(),
        ),
        ("pictures", Image, "sidebar_pictures", dirs::picture_dir()),
        ("music", Audio, "sidebar_music", dirs::audio_dir()),
        ("videos", Video, "sidebar_videos", dirs::video_dir()),
    ]
    .map(|(key, glyph, label, path)| (key, glyph, rust_i18n::t!(label).into_owned(), path))
}

/// The places to draw as (key, icon, label, folder): known to the system and not hidden by
/// the user (#93).
pub(crate) fn visible_places(hidden: &[String]) -> Vec<(&'static str, AtlasIcon, String, PathBuf)> {
    place_folders()
        .into_iter()
        .filter(|(key, ..)| !hidden.iter().any(|place| place == key))
        .filter_map(|(key, glyph, label, folder)| folder.map(|path| (key, glyph, label, path)))
        .collect()
}

#[cfg(feature = "provider-host")]
pub(crate) fn native_cloud_folders() -> Vec<(String, PathBuf)> {
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    #[derive(Default)]
    struct Snapshot {
        folders: Vec<(String, PathBuf)>,
        updated: Option<Instant>,
        pending: bool,
    }
    static CACHE: OnceLock<Mutex<Snapshot>> = OnceLock::new();
    let mut cache = CACHE
        .get_or_init(|| Mutex::new(Snapshot::default()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if !cache.pending
        && cache
            .updated
            .is_none_or(|last| last.elapsed() >= Duration::from_secs(10))
    {
        cache.pending = true;
        std::thread::spawn(|| {
            let folders = scan_native_cloud_folders();
            let mut cache = CACHE
                .get()
                .unwrap()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            cache.folders = folders;
            cache.updated = Some(Instant::now());
            cache.pending = false;
        });
    }
    cache.folders.clone()
}

fn scan_native_cloud_folders() -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    let mut push = |label: &str, path: Option<PathBuf>| {
        let Some(path) = path else {
            return;
        };
        if !path.is_dir() || out.iter().any(|(_, p)| *p == path) {
            return;
        }
        out.push((label.to_string(), path));
    };

    push("OneDrive", std::env::var_os("OneDrive").map(PathBuf::from));
    push(
        "OneDrive",
        std::env::var_os("OneDriveCommercial").map(PathBuf::from),
    );
    push(
        "OneDrive",
        std::env::var_os("OneDriveConsumer").map(PathBuf::from),
    );

    if let Some(home) = dirs::home_dir() {
        push("Google Drive", Some(home.join("Google Drive")));
        push("iCloud Drive", Some(home.join("iCloudDrive")));
        push("MEGA", Some(home.join("MEGA")));
        push("MEGA", Some(home.join("MEGAsync")));
        push("MEGA", Some(home.join("MEGA Sync")));

        #[cfg(target_os = "macos")]
        {
            let cloud_storage = home.join("Library").join("CloudStorage");
            if let Ok(entries) = std::fs::read_dir(cloud_storage) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    let name = entry.file_name().to_string_lossy().to_string();
                    if name.starts_with("GoogleDrive") {
                        push("Google Drive", Some(path));
                    } else if name.starts_with("OneDrive") {
                        push("OneDrive", Some(path));
                    } else if name == "iCloudDrive" {
                        push("iCloud Drive", Some(path));
                    }
                }
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        for letter in b'A'..=b'Z' {
            let root = PathBuf::from(format!("{}:\\", letter as char));
            push("Google Drive", Some(root.join("My Drive")));
        }
    }

    out
}

#[cfg(test)]
mod hidden_places_tests {
    use super::{place_folders, place_keys, visible_places, RECYCLE_BIN_PLACE};

    #[test]
    fn a_hidden_place_leaves_the_sidebar_and_the_rest_stay() {
        let all = visible_places(&[]);
        let every_key: Vec<String> = place_keys()
            .into_iter()
            .map(|(key, _)| key.into())
            .collect();
        assert!(visible_places(&every_key).is_empty());
        assert_eq!(
            every_key.last().map(String::as_str),
            Some(RECYCLE_BIN_PLACE)
        );
        // Folders the OS doesn't report (e.g. no Desktop on a server) are skipped anyway.
        if let Some((key, _, label, _)) = place_folders()
            .into_iter()
            .find(|(.., folder)| folder.is_some())
        {
            let rest = visible_places(&[key.to_string()]);
            assert_eq!(rest.len(), all.len() - 1);
            assert!(rest.iter().all(|(_, _, other, _)| *other != label));
        }
    }
}
