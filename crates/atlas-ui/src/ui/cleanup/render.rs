//! The sheet: header, the space map with its list, and the keyboard.
use super::{bubble_map_element::BubbleMap, counted, tr, user_error, CleanupPanel, Row, Tab};
use crate::ui::{
    file_icons::FileIcon,
    humanize::format_size,
    icons::{icon, is_windows_theme, AtlasIcon, FileTypeIcon},
    kit, rem_px,
    window_chrome::Caption,
};
use atlas_model::cleanup::{ScanBackend, ScanStatus};
use gpui::{prelude::*, *};
use gpui_component::{
    button::Button, h_flex, scroll::ScrollableElement as _, tooltip::Tooltip, v_flex, ActiveTheme,
    Disableable,
};
use std::{
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

const WIDTH: f32 = 1120.0;
const HEIGHT: f32 = 740.0;
/// Below this width the list has no room beside the map: a button swaps them.
const NARROW: f32 = 780.0;
const LIST: f32 = 272.0;
const ROW: f32 = 46.0;
/// Left and right edge of everything in the sheet.
const EDGE: f32 = 20.0;

impl Render for CleanupPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let instant = self.instant(cx);
        let zoom = f32::from(window.rem_size()) / crate::ui::BASE_PX;
        let room = kit::sheet_room(WIDTH, window);
        let width = room.width.min(px(WIDTH * zoom));
        let height = room.height.min(px(HEIGHT * zoom));
        let narrow = f32::from(width) < NARROW * zoom;
        let openness = kit::appear("cleanup-panel", kit::SHEET, instant, window, cx);
        let header = self.header(instant, window, cx);
        let page = match self.tab {
            Tab::Map => self.map_page(narrow, instant, window, cx),
            Tab::Cleanup => self.clean_page(instant, window, cx),
        };
        let confirmation = self.confirmation(instant, window, cx);
        let sheet = v_flex()
            .id("cleanup-panel")
            .key_context(crate::input::shortcuts::OWN_TAB)
            .track_focus(&self.focus)
            .role(Role::Dialog)
            .aria_label(tr("cleanup_title"))
            .relative()
            .w(width)
            .h(height)
            .text_size(rem_px(13.0))
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|panel, _, window, cx| {
                    window.focus(&panel.focus, cx);
                    cx.stop_propagation();
                }),
            )
            .on_key_down(cx.listener(|panel, event: &KeyDownEvent, window, cx| {
                if panel.handle_key(event, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .child(header)
            .child(page)
            .children(confirmation);
        let sheet = kit::sheet_motion(kit::floating(sheet, kit::CARD_RADIUS, cx), openness);
        let walk = |backwards| {
            cx.listener(move |panel: &mut Self, _: &MouseDownEvent, _, cx| {
                panel.go_history(backwards, cx);
                cx.stop_propagation();
            })
        };
        div()
            .id("cleanup-scrim")
            .absolute()
            .inset_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .fade_out(kit::SHEET_EXIT)
            .occlude()
            .on_mouse_down(MouseButton::Navigate(NavigationDirection::Back), walk(true))
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                walk(false),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(cx.theme().overlay)
                    .opacity(openness.clamp(0.0, 1.0)),
            )
            .children(
                self.parent
                    .upgrade()
                    .map(|app| Caption { app, strip: true }),
            )
            .child(sheet)
    }
}

impl CleanupPanel {
    pub(super) fn instant(&self, cx: &gpui::App) -> bool {
        let app = self.parent.upgrade();
        cx.reduce_motion() || app.is_some_and(|app| app.read(cx).still())
    }

    /// The icon this file has in the panes. Windows may draw it a little later.
    pub(super) fn file_glyph(&self, path: &Path, folder: bool, cx: &mut gpui::App) -> FileIcon {
        let reference = crate::app::App::file_icon_ref_for_path(path.to_owned(), folder);
        let icon = self.parent.update(cx, |app, _| {
            app.maybe_request_file_icon(&reference);
            app.file_icon(&reference)
        });
        icon.unwrap_or(FileIcon::Builtin {
            kind: reference.kind,
            extension: reference.extension,
        })
    }

    fn header(&self, instant: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let ink = kit::ink(cx);
        let busy = self.busy();
        let category = match self.tab {
            Tab::Map => None,
            Tab::Cleanup => self.category_heading(),
        };
        let (title, detail) = category.unwrap_or_else(|| {
            let room = self.capacity.filter(|(total, _)| *total > 0);
            let room = room.map(|(total, free)| {
                let (free, total) = (format_size(free), format_size(total));
                rust_i18n::t!("cleanup_free_of", free = free, total = total).into_owned()
            });
            (self.drive.to_string(), room.unwrap_or_default())
        });
        let back = !busy
            && match self.tab {
                Tab::Map => self.current != self.volume,
                Tab::Cleanup => self.open_cat.is_some(),
            };
        let back = tool(
            "cleanup-back",
            AtlasIcon::CaretLeft,
            "cleanup_back",
            back,
            cx,
        )
        .when(back, |button| {
            button.on_click(cx.listener(|panel, _, _, cx| {
                match panel.tab {
                    Tab::Map => panel.up(cx),
                    Tab::Cleanup => panel.open_cat = None,
                }
                cx.notify();
            }))
        });
        let refresh = tool(
            "cleanup-refresh",
            AtlasIcon::ArrowClockwise,
            "cleanup_refresh",
            !busy,
            cx,
        )
        .when(!busy, |button| {
            button.on_click(cx.listener(|panel, _, _, cx| {
                panel.fast_requested = cfg!(windows);
                panel.scan(cx);
            }))
        });
        let close = tool(
            "cleanup-close",
            AtlasIcon::X,
            "cleanup_close",
            !self.preparing,
            cx,
        )
        .on_click(cx.listener(|panel, _, window, cx| panel.close(window, cx)));
        let panel = cx.entity().downgrade();
        let tabs = kit::segmented(
            "cleanup-tabs",
            usize::from(self.tab == Tab::Cleanup),
            ["cleanup_map", "cleanup_temp"]
                .into_iter()
                .map(|key| kit::Segment {
                    icon: None,
                    label: tr(key).into(),
                })
                .collect(),
            kit::SegmentLabels::Always,
            instant,
            Rc::new(move |index, _, cx| {
                let tab = if index == 0 { Tab::Map } else { Tab::Cleanup };
                let _ = panel.update(cx, |panel, cx| panel.switch(tab, cx));
            }),
            window,
            cx,
        );
        h_flex()
            .flex_none()
            .h(rem_px(64.0))
            .px(rem_px(16.0))
            .gap(rem_px(12.0))
            .child(
                h_flex()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap(rem_px(8.0))
                    .child(back)
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.0))
                            .child(kit::dialog_title(title).truncate())
                            .when(!detail.is_empty(), |heading| {
                                heading.child(small(detail, ink.muted).truncate())
                            }),
                    ),
            )
            .child(tabs.when(busy, |tabs| tabs.opacity(0.4)))
            .child(
                h_flex()
                    .flex_1()
                    .justify_end()
                    .gap(rem_px(4.0))
                    .child(refresh)
                    .child(close),
            )
            .into_any_element()
    }

    fn map_page(
        &self,
        narrow: bool,
        instant: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ink = kit::ink(cx);
        let total = (self.snapshot.bytes > 0).then(|| format_size(self.snapshot.bytes));
        let swap = SharedString::from(tr(if self.list_only {
            "cleanup_show_map"
        } else {
            "cleanup_show_list"
        }));
        let glyph = if self.list_only {
            AtlasIcon::Grid
        } else {
            AtlasIcon::Details
        };
        let empty = self.rows.is_empty();
        let path = h_flex()
            .flex_none()
            .h(rem_px(28.0))
            .gap(rem_px(12.0))
            .child(self.breadcrumb(cx))
            .when(narrow || self.list_only, |line| {
                line.children(total.clone().map(|total| small(total, ink.muted)))
            })
            .children((!empty).then(|| {
                kit::tool_button("cleanup-view", glyph, false, true, cx)
                    .aria_label(swap.clone())
                    .tooltip(move |window, cx| Tooltip::new(swap.clone()).build(window, cx))
                    .on_click(cx.listener(|panel, _, _, cx| {
                        panel.list_only = !panel.list_only;
                        cx.notify();
                    }))
            }));
        let main = v_flex()
            .flex_1()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .gap(rem_px(8.0))
            .child(path)
            .child(if self.list_only && !empty {
                self.list(cx)
            } else {
                self.map(instant, window, cx)
            });
        let side = (!narrow && !self.list_only && !empty).then(|| {
            v_flex()
                .flex_none()
                .w(rem_px(LIST))
                .min_h(px(0.0))
                .gap(rem_px(8.0))
                .child(
                    h_flex()
                        .flex_none()
                        .h(rem_px(28.0))
                        .px(rem_px(8.0))
                        .gap(rem_px(8.0))
                        .child(
                            small(tr("cleanup_contents"), ink.muted)
                                .flex_1()
                                .font_weight(FontWeight::MEDIUM),
                        )
                        .children(total.map(|total| small(total, ink.muted))),
                )
                .child(self.list(cx))
        });
        v_flex()
            .flex_1()
            .min_h(px(0.0))
            .child(
                h_flex()
                    .flex_1()
                    .min_h(px(0.0))
                    .items_stretch()
                    .px(rem_px(EDGE))
                    .gap(rem_px(20.0))
                    .child(main)
                    .children(side),
            )
            .child(self.footer(instant, window, cx))
            .into_any_element()
    }

    /// The drive, then the folders down to the current one. The middle of a long way is cut.
    fn breadcrumb(&self, cx: &mut Context<Self>) -> Div {
        let mut line = h_flex().flex_1().min_w(px(0.0)).ml(rem_px(-6.0));
        // The title just above names the drive already.
        if self.current == self.volume {
            return line;
        }
        let ink = kit::ink(cx);
        let mut crumbs = vec![(self.drive.clone(), self.volume.clone())];
        if let Ok(below) = self.current.strip_prefix(&self.volume) {
            let mut path = self.volume.clone();
            for part in below.components() {
                path.push(part);
                crumbs.push((super::file_name(&path), path.clone()));
            }
        }
        let last = crumbs.len() - 1;
        let cut = if last > 4 { 1..last - 2 } else { 0..0 };
        for (index, (name, path)) in crumbs.into_iter().enumerate() {
            // The folder just before the cut stands for all of those left out.
            if cut.contains(&index) && index + 1 < cut.end {
                continue;
            }
            let name = if cut.contains(&index) {
                "…".into()
            } else {
                name
            };
            if index > 0 {
                line = line.child(div().flex_none().opacity(0.6).child(icon(
                    AtlasIcon::CaretRight,
                    10.0,
                    ink.muted,
                )));
            }
            line = line.child(
                div()
                    .id(("cleanup-crumb", index))
                    .min_w(px(0.0))
                    .max_w(rem_px(220.0))
                    .px(rem_px(6.0))
                    .py(rem_px(3.0))
                    .rounded(rem_px(6.0))
                    .text_size(rem_px(12.0))
                    .line_height(rem_px(16.0))
                    .truncate()
                    .child(name.clone())
                    .map(|crumb| {
                        if index == last {
                            crumb.font_weight(FontWeight::MEDIUM)
                        } else {
                            crumb
                                .role(Role::Button)
                                .aria_label(name)
                                .text_color(ink.muted)
                                .hover(|crumb| crumb.bg(ink.hover).text_color(ink.fg))
                                .on_click(cx.listener(move |panel, _, _, cx| {
                                    panel.navigate(path.clone(), cx);
                                }))
                        }
                    }),
            );
        }
        line
    }

    fn map(&self, instant: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (mut ground, on_accent) = (theme.popover, theme.accent_foreground);
        ground.alpha = 1.0;
        let windows = self
            .parent
            .upgrade()
            .is_some_and(|app| is_windows_theme(&app.read(cx).state.profiles.active().theme));
        let nodes = self.map_nodes.iter().map(|node| {
            let real = !node.path.as_os_str().is_empty();
            real.then(|| self.file_glyph(&node.path, node.directory, cx))
        });
        let icons = Arc::new(nodes.collect());
        let map = BubbleMap {
            panel: cx.entity().downgrade(),
            root: self.shown.clone(),
            nodes: self.map_nodes.clone(),
            icons,
            revision: self.revision,
            selected: self.selected.clone(),
            hovered: self.hovered.clone(),
            cache: self.map_cache.clone(),
            ink: kit::ink(cx),
            ground,
            on_accent,
            windows,
            instant,
        };
        div()
            .relative()
            .flex_1()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .child(map)
            .children(self.caption(window, cx))
            .when(self.map_nodes.is_empty(), |map| {
                map.child(self.vacancy(instant, window, cx))
            })
            .into_any_element()
    }

    /// Names the disc under the pointer when it is too small to do it itself.
    fn caption(&self, window: &Window, cx: &gpui::App) -> Option<AnyElement> {
        const HALF: f32 = 130.0;
        let zoom = f32::from(window.rem_size()) / crate::ui::BASE_PX;
        let cache = self.map_cache.borrow();
        let (disc, node) = cache.unnamed(self.hovered.as_deref()?)?;
        let room = cache.bounds.size;
        let (half, tall) = (HALF * zoom, 30.0 * zoom);
        let left = (disc.x - half)
            .min(f32::from(room.width) - 2.0 * half)
            .max(0.0);
        let above = disc.y - disc.radius * 1.03 - tall - 6.0 * zoom;
        let top = if above < 0.0 {
            disc.y + disc.radius * 1.03 + 6.0 * zoom
        } else {
            above
        };
        let label = h_flex()
            .h(px(tall))
            .max_w_full()
            .px(rem_px(10.0))
            .gap(rem_px(6.0))
            .text_size(rem_px(12.0))
            .child(div().min_w(px(0.0)).truncate().child(node.name.clone()))
            .child(small(
                format!("{} · {}", node.size, node.share),
                kit::ink(cx).muted,
            ));
        Some(
            h_flex()
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(half * 2.0))
                .justify_center()
                .child(kit::floating(label, 8.0, cx))
                .into_any_element(),
        )
    }

    /// What stands in the middle while there is no disc to show.
    fn vacancy(&self, instant: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let ink = kit::ink(cx);
        let status = self.snapshot.status;
        let message = self.snapshot.message.as_deref().map(tr);
        let name = if self.current == self.volume {
            self.drive.clone()
        } else {
            super::file_name(&self.current)
        };
        let (heading, detail) = match status {
            ScanStatus::Scanning | ScanStatus::Paused => (
                rust_i18n::t!("cleanup_scanning", name = name).into_owned(),
                message.unwrap_or_else(|| self.counted_so_far()),
            ),
            ScanStatus::Complete | ScanStatus::Partial => (
                tr("cleanup_empty"),
                message.unwrap_or_else(|| tr("cleanup_empty_hint")),
            ),
            ScanStatus::Cancelled => (tr("cleanup_cancelled_scan"), String::new()),
            ScanStatus::Failed => (
                rust_i18n::t!("cleanup_failed", name = name).into_owned(),
                message.unwrap_or_default(),
            ),
        };
        let scanning = !status.terminal();
        let art = if matches!(status, ScanStatus::Complete | ScanStatus::Partial) {
            // Folders wear papers until they are known to be empty, which this one is.
            let app = self
                .parent
                .upgrade()
                .filter(|app| !app.read(cx).native_file_icons());
            let empty = app.map(|app| app.read(cx).type_icons.get(FileTypeIcon::EmptyFolder));
            match empty {
                Some(art) => FileIcon::IconTexture(art.into()),
                None => self.file_glyph(&self.current, true, cx),
            }
            .element(72.0, ink.fg)
        } else {
            icon(AtlasIcon::HardDrive, 44.0, ink.muted.opacity(0.7)).into_any_element()
        };
        let again = matches!(status, ScanStatus::Cancelled | ScanStatus::Failed).then(|| {
            Button::new("cleanup-again")
                .label(tr("cleanup_refresh"))
                .tab_stop(false)
                .on_click(cx.listener(|panel, _, _, cx| {
                    panel.fast_requested = cfg!(windows);
                    panel.scan(cx);
                }))
        });
        v_flex()
            .absolute()
            .inset_0()
            .items_center()
            .justify_center()
            .gap(rem_px(12.0))
            .child(art)
            .child(kit::dialog_title(heading).text_center())
            .when(scanning, |column| {
                column.child(
                    kit::progress("cleanup-scan", self.snapshot.progress, instant, window, cx)
                        .w(rem_px(240.0)),
                )
            })
            .when(!detail.is_empty(), |column| {
                column.child(
                    kit::dialog_text(detail, cx)
                        .max_w(rem_px(420.0))
                        .text_center()
                        .font_features(kit::figures()),
                )
            })
            .children(again)
            .into_any_element()
    }

    fn counted_so_far(&self) -> String {
        let files = counted("cleanup_files", self.snapshot.entry_count);
        if self.snapshot.bytes == 0 {
            return files;
        }
        format!("{files} · {}", format_size(self.snapshot.bytes))
    }

    fn footer(&self, instant: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let ink = kit::ink(cx);
        let status = self.snapshot.status;
        let scanning = !status.terminal();
        let picked = self
            .selected
            .as_ref()
            .and_then(|path| self.rows.iter().find(|row| &row.path == path));
        let mut line = h_flex()
            .flex_none()
            .h(rem_px(60.0))
            .px(rem_px(EDGE))
            .gap(rem_px(8.0));
        if let Some(error) = &self.error {
            line = line.child(
                small(user_error(error), cx.theme().danger)
                    .flex_1()
                    .truncate(),
            );
        } else if let Some(row) = picked {
            let share = super::share(row.bytes, self.snapshot.bytes);
            line = line
                .child(
                    self.file_glyph(&row.path, row.directory, cx)
                        .element(28.0, ink.fg),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w(px(0.0))
                        .child(
                            div()
                                .text_size(rem_px(13.0))
                                .line_height(rem_px(18.0))
                                .truncate()
                                .child(row.name.clone()),
                        )
                        .child(small(format!("{} · {share}", row.size), ink.muted).truncate()),
                );
        } else {
            // The middle of an empty map already tells how far it went.
            let shown = !self.map_nodes.is_empty();
            let mut parts = Vec::new();
            if shown {
                parts.push(match status {
                    ScanStatus::Paused => tr("cleanup_paused"),
                    ScanStatus::Cancelled => tr("cleanup_cancelled_scan"),
                    ScanStatus::Scanning => self.counted_so_far(),
                    _ => counted("cleanup_files", self.snapshot.entry_count),
                });
            }
            let left_out = self.snapshot.skipped + self.snapshot.errors;
            if !scanning && left_out > 0 {
                parts.push(counted("cleanup_skipped", left_out));
            }
            if self.snapshot.limited {
                parts.push(tr("cleanup_limited"));
            }
            let progress = (scanning && shown).then(|| {
                kit::progress(
                    "cleanup-scan-line",
                    self.snapshot.progress,
                    instant,
                    window,
                    cx,
                )
                .w(rem_px(120.0))
                .mr(rem_px(4.0))
            });
            let why = SharedString::from(tr("cleanup_skipped_hint"));
            line = line.children(progress).child(
                div()
                    .id("cleanup-status")
                    .flex_1()
                    .min_w(px(0.0))
                    .child(small(parts.join(" · "), ink.muted).truncate())
                    .when(!scanning && left_out > 0, |text| {
                        text.tooltip(move |window, cx| Tooltip::new(why.clone()).build(window, cx))
                    }),
            );
        }
        if picked.is_some() && kit::narrow(window) {
            let ready = !(scanning || self.trashing || self.busy());
            line = line
                .child(
                    tool(
                        "cleanup-reveal",
                        AtlasIcon::FolderOpen,
                        "cleanup_reveal",
                        true,
                        cx,
                    )
                    .on_click(cx.listener(|panel, _, window, cx| panel.reveal(window, cx))),
                )
                .child(
                    tool(
                        "cleanup-trash",
                        AtlasIcon::Trash,
                        "cleanup_trash",
                        ready,
                        cx,
                    )
                    .when(ready, |button| {
                        button.on_click(cx.listener(|panel, _, _, cx| panel.trash_selected(cx)))
                    }),
                );
        } else if picked.is_some() {
            line = line.child(
                Button::new("cleanup-reveal")
                    .label(tr("cleanup_reveal"))
                    .tab_stop(false)
                    .on_click(cx.listener(|panel, _, window, cx| panel.reveal(window, cx))),
            );
            if !scanning {
                line = line.child(
                    Button::new("cleanup-trash")
                        .label(tr("cleanup_trash"))
                        .loading(self.trashing)
                        .disabled(self.trashing || self.busy())
                        .tab_stop(false)
                        .on_click(cx.listener(|panel, _, _, cx| panel.trash_selected(cx))),
                );
            }
        }
        if scanning {
            let paused = status == ScanStatus::Paused;
            // The index of an NTFS disk is read in one go: it cannot be paused.
            if self.snapshot.backend != ScanBackend::NtfsMft {
                line = line.child(
                    Button::new("cleanup-pause")
                        .label(tr(if paused {
                            "cleanup_resume"
                        } else {
                            "cleanup_pause"
                        }))
                        .tab_stop(false)
                        .on_click(cx.listener(move |panel, _, _, _| {
                            if let Some(job) = &panel.job {
                                job.set_paused(!paused);
                            }
                        })),
                );
            }
            line = line.child(
                Button::new("cleanup-stop")
                    .label(tr(if self.cancel_requested {
                        "cleanup_cancelling"
                    } else {
                        "cleanup_stop"
                    }))
                    .disabled(self.cancel_requested)
                    .tab_stop(false)
                    .on_click(cx.listener(|panel, _, _, cx| {
                        panel.cancel_requested = true;
                        if let Some(job) = &panel.job {
                            job.cancel();
                        }
                        cx.notify();
                    })),
            );
        }
        line.into_any_element()
    }

    fn list(&self, cx: &mut Context<Self>) -> AnyElement {
        let rows = self.rows.clone();
        let panel = cx.entity().downgrade();
        let list = uniform_list("cleanup-results", rows.len(), move |range, _, cx| {
            let Some(entity) = panel.upgrade() else {
                return Vec::new();
            };
            entity.update(cx, |panel, cx| {
                range
                    .filter_map(|index| Some(panel.row(index, rows.get(index)?, cx)))
                    .collect()
            })
        })
        .track_scroll(&self.scroll)
        .overflow_fade(kit::soft_ends(&self.scroll.0.borrow().base_handle))
        .size_full();
        div()
            .relative()
            .flex_1()
            .min_h(px(0.0))
            .child(list)
            .vertical_scrollbar(&self.scroll)
            .into_any_element()
    }

    fn row(&self, index: usize, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let ink = kit::ink(cx);
        let selected = self.selected.as_ref() == Some(&row.path);
        let pointed = self.hovered.as_ref() == Some(&row.path);
        let share = (row.bytes as f64 / self.snapshot.bytes.max(1) as f64).clamp(0.0, 1.0) as f32;
        let white = cx.theme().accent_foreground;
        let (fg, muted, track, bar) = if selected {
            (white, white.opacity(0.85), white.opacity(0.3), white)
        } else if row.directory {
            (ink.fg, ink.muted, ink.pressed, ink.accent.opacity(0.8))
        } else {
            (ink.fg, ink.muted, ink.pressed, ink.fg.opacity(0.35))
        };
        let (path, over) = (row.path.clone(), row.path.clone());
        let directory = row.directory;
        let content = h_flex()
            .size_full()
            .min_w(px(0.0))
            .px(rem_px(8.0))
            .gap(rem_px(10.0))
            .rounded(rem_px(kit::ROW_RADIUS))
            .text_color(fg)
            .when(selected, |row| row.bg(ink.accent))
            .when(pointed && !selected, |row| row.bg(ink.hover))
            .child(self.file_glyph(&row.path, directory, cx).element(26.0, fg))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap(rem_px(5.0))
                    .child(
                        h_flex()
                            .w_full()
                            .gap(rem_px(8.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .text_size(rem_px(13.0))
                                    .line_height(rem_px(18.0))
                                    .truncate()
                                    .child(row.name.clone()),
                            )
                            .child(small(row.size.clone(), muted)),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(rem_px(4.0))
                            .rounded_full()
                            .bg(track)
                            .child(
                                div()
                                    .h_full()
                                    .min_w(rem_px(4.0))
                                    .w(relative(share))
                                    .rounded_full()
                                    .bg(bar),
                            ),
                    ),
            );
        div()
            .id(("cleanup-row", index))
            .role(Role::Button)
            .aria_label(format!("{}, {}", row.name, row.size))
            .aria_selected(selected)
            .w_full()
            .h(rem_px(ROW))
            .pb(rem_px(2.0))
            .child(content)
            .on_hover(cx.listener(move |panel, inside: &bool, _, cx| {
                if *inside {
                    panel.hover(Some(over.clone()), cx);
                } else if panel.hovered.as_ref() == Some(&over) {
                    panel.hover(None, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |panel, event: &MouseDownEvent, _, cx| {
                    if event.click_count >= 2 && directory {
                        panel.navigate(path.clone(), cx);
                    } else {
                        panel.select(index);
                    }
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    /// Keyboard for the open panel. Returns true when the key was consumed; the
    /// window root calls this first so the file list behind never sees it.
    pub(crate) fn handle_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;
        if key == "escape" {
            if self.escape(cx) {
                self.close(window, cx);
            }
            return true;
        }
        if mods.alt && matches!(key, "left" | "right") {
            self.go_history(key == "left", cx);
            return true;
        }
        if mods.control || mods.platform || mods.alt {
            return false;
        }
        let ours = matches!(
            key,
            "left"
                | "right"
                | "up"
                | "down"
                | "home"
                | "end"
                | "pageup"
                | "pagedown"
                | "enter"
                | "space"
                | "backspace"
                | "tab"
                | "delete"
        );
        if !ours {
            return false;
        }
        if self.tab == Tab::Cleanup {
            self.clean_key(key, mods.shift, window, cx);
            cx.notify();
            return true;
        }
        let last = self.rows.len().saturating_sub(1);
        let discs = !self.list_only && !self.map_nodes.is_empty();
        match key {
            "left" | "right" | "up" | "down" if discs => {
                let (dx, dy) = match key {
                    "left" => (-1., 0.),
                    "right" => (1., 0.),
                    "up" => (0., -1.),
                    _ => (0., 1.),
                };
                let next: Option<PathBuf> =
                    self.map_cache
                        .borrow()
                        .next(self.selected.as_deref(), dx, dy);
                let row = next.and_then(|next| self.rows.iter().position(|row| row.path == next));
                if let Some(row) = row {
                    self.select(row);
                }
            }
            "enter" | "down" | "right" if self.selected.is_none() => self.select(0),
            "up" | "left" => self.select(self.cursor.saturating_sub(1)),
            "down" | "right" => self.select((self.cursor + 1).min(last)),
            "pageup" => self.select(self.cursor.saturating_sub(8)),
            "pagedown" => self.select((self.cursor + 8).min(last)),
            "home" => self.select(0),
            "end" => self.select(last),
            "backspace" => self.up(cx),
            "enter" => match self.rows.get(self.cursor).cloned() {
                Some(row) if row.directory => self.navigate(row.path, cx),
                Some(_) => self.reveal(window, cx),
                None => {}
            },
            "tab" => self.switch(Tab::Cleanup, cx),
            "delete" if self.snapshot.status.terminal() => self.trash_selected(cx),
            _ => {}
        }
        cx.notify();
        true
    }
}

/// A button that is only a picture: its name shows under the pointer.
fn tool(
    id: &'static str,
    glyph: AtlasIcon,
    key: &str,
    enabled: bool,
    cx: &gpui::App,
) -> Stateful<Div> {
    let name = SharedString::from(tr(key));
    kit::tool_button(id, glyph, false, enabled, cx)
        .aria_label(name.clone())
        .tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx))
}

fn small(text: impl Into<SharedString>, color: Hsla) -> Div {
    div()
        .text_size(rem_px(12.0))
        .line_height(rem_px(16.0))
        .font_features(kit::figures())
        .text_color(color)
        .child(text.into())
}
