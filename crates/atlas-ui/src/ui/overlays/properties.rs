//! What an item is, where it is, its tags and who may open it, for one item or several.

use crate::app::App;
use crate::ui::humanize::{count_items, format_date, format_size, grouped};
use crate::ui::icons::{icon, AtlasIcon};
use crate::ui::loading_spinner::loading_spinner;
use crate::ui::sidebar_rows::drive_icon;
use crate::ui::{kit, rem_px};
use atlas_core::fs::properties::read_properties;
use atlas_model::app_state::BgResult;
use atlas_model::file_entry::{file_category, FileKind};
use atlas_model::overlay::{FolderContent, PropertiesState, PropertyRow};
use gpui::prelude::*;
use gpui::{div, px, AnyElement, Context, SharedString, Window};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::{h_flex, v_flex, ElementExt as _, Sizable as _};
use std::cell::Cell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant, SystemTime};

const FACE: f32 = 56.0;
const LIST_ROW: f32 = 28.0;

impl App {
    pub(crate) fn open_properties(&mut self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        self.close_properties();
        // ponytail: one stat per item, on the click. Read them on a thread if thousands of
        // network files ever make it felt.
        let mut rows: Vec<_> = paths.iter().map(|path| read_properties(path)).collect();
        // The Recycle Bin of Windows keeps its files under names of its own.
        let recycled = self.selected_recycle_items().into_iter();
        let mut origins: HashMap<_, _> = recycled.map(|(path, _, origin)| (path, origin)).collect();
        for row in &mut rows {
            if let Some(origin) = origins.remove(&row.path) {
                if let Some(name) = origin.file_name() {
                    row.name = name.to_string_lossy().into_owned();
                }
                row.origin = Some(origin);
            } else if let Some(name) = atlas_model::file_entry::place_name(&row.path) {
                row.name = name;
            }
        }
        let content = self.count_content(&rows);
        self.request_tags(paths);
        self.state.overlay.properties = Some(PropertiesState {
            rows,
            content,
            saving: false,
        });
    }

    fn close_properties(&mut self) {
        let state = self.state.overlay.properties.take();
        if let Some(content) = state.and_then(|state| state.content) {
            content.cancel.store(true, Relaxed);
        }
    }

    /// Counts what the folders hold on a thread, which wakes the window as the total grows.
    fn count_content(&self, rows: &[PropertyRow]) -> Option<std::sync::Arc<FolderContent>> {
        let folders: Vec<_> = rows
            .iter()
            .filter(|row| row.kind == FileKind::Dir && !is_volume(&row.path))
            .map(|row| row.path.clone())
            .collect();
        if folders.is_empty() {
            return None;
        }
        let content = std::sync::Arc::new(FolderContent::default());
        let (total, wake) = (content.clone(), self.tx.clone());
        self.rt.spawn_blocking(move || {
            let mut shown = Instant::now();
            for folder in &folders {
                atlas_core::fs::folder_sizes::walk_dir(folder, &total.cancel, |bytes| {
                    total.bytes.fetch_add(bytes, Relaxed);
                    total.items.fetch_add(1, Relaxed);
                    if shown.elapsed() >= Duration::from_millis(100) {
                        shown = Instant::now();
                        let _ = wake.send(BgResult::DialogWake);
                    }
                });
            }
            total.counted.store(true, Relaxed);
            let _ = wake.send(BgResult::DialogWake);
        });
        Some(content)
    }

    /// Gives or takes one permission on every item, at once.
    #[cfg(unix)]
    fn set_permission(&mut self, mask: u32, on: bool, cx: &mut Context<Self>) {
        let Some(state) = self.state.overlay.properties.as_mut() else {
            return;
        };
        let edits: Vec<_> = state
            .rows
            .iter_mut()
            .enumerate()
            .filter(|(_, row)| !row.is_symlink)
            .filter_map(|(index, row)| {
                let permissions = row.permissions.as_mut()?;
                permissions.edited_mode = if on {
                    permissions.mode | mask
                } else {
                    permissions.mode & !mask
                };
                (permissions.edited_mode != permissions.mode)
                    .then(|| (index, row.path.clone(), permissions.clone()))
            })
            .collect();
        if state.saving || edits.is_empty() {
            return;
        }
        state.saving = true;
        let task = cx.background_executor().spawn(async move {
            edits
                .into_iter()
                .map(|(index, path, permissions)| {
                    let refused =
                        atlas_core::fs::properties::apply_permissions(&path, &permissions).err();
                    let mut row = read_properties(&path);
                    row.error = refused.map(|error| error.to_string()).or(row.error);
                    (index, row)
                })
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let rows = task.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(state) = this.state.overlay.properties.as_mut() {
                    for (index, fresh) in rows {
                        // The window may have moved on to other items meanwhile.
                        if let Some(row) = state.rows.get_mut(index) {
                            if row.path == fresh.path {
                                *row = fresh;
                            }
                        }
                    }
                    state.saving = false;
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Picture of a file for a dialog: its thumbnail once there is one, its icon until then.
    pub(crate) fn file_face(&mut self, path: &Path, kind: &FileKind, size: f32) -> AnyElement {
        use atlas_model::preview_cache::{is_audio_ext, is_image_ext};
        let extension = extension_of(path);
        if matches!(kind, FileKind::File) {
            if let Ok(mut wanted) = self.thumb_wanted.lock() {
                wanted.insert(path.to_path_buf());
            }
            if extension
                .as_deref()
                .is_some_and(|ext| is_image_ext(ext) || is_audio_ext(ext))
            {
                self.request_thumbnail(path);
            } else {
                #[cfg(target_os = "windows")]
                self.request_shell_thumbnail(path);
            }
        }
        self.file_icon_for_entry(path, kind, extension.as_deref())
            .element(size, gpui::transparent_black())
    }

    pub(crate) fn render_properties(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // Out of the state while it is drawn: a selection can be too long to copy each frame.
        let Some(state) = self.state.overlay.properties.take() else {
            return div().into_any_element();
        };
        let header = self.properties_header(&state, cx);
        let body = v_flex()
            .gap(rem_px(14.0))
            .child(self.properties_facts(&state, cx))
            .when(state.rows.len() > 1, |body| {
                body.child(properties_list(state.rows.len(), cx))
            })
            .children(self.properties_tags(&state.rows, cx));
        #[cfg(unix)]
        let body = body.children(self.properties_permissions(&state, cx));
        let error = state.rows.iter().find_map(|row| row.error.as_ref());
        let body = body.when_some(error, |body, detail| {
            let text = rust_i18n::t!("properties_error", detail = detail).to_string();
            body.child(kit::field_error(text, cx))
        });
        self.state.overlay.properties = Some(state);

        let instant = cx.reduce_motion();
        let panel = kit::dialog("properties", 360.0, instant, window, cx)
            .child(header)
            .child(kit::dialog_body("properties-body", body))
            .child(
                kit::dialog_buttons()
                    .when(cfg!(windows), |row| {
                        row.child(
                            Button::new("properties-system")
                                .label(rust_i18n::t!("properties_system").to_string())
                                .on_click(cx.listener(|this, _, _, _| this.show_system_sheet())),
                        )
                        .child(div().flex_1())
                    })
                    .child(
                        Button::new("properties-close")
                            .primary()
                            .label(rust_i18n::t!("properties_close").to_string())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.close_properties();
                                cx.notify();
                            })),
                    ),
            );
        self.modal(
            "scrim-properties",
            panel,
            Self::close_properties,
            |this, _, _| this.close_properties(),
            cx,
        )
    }

    /// The sheet of the system, for what Atlas leaves to it: security, previous versions,
    /// compatibility.
    fn show_system_sheet(&self) {
        use crate::ui::shell_context_menu::{show_properties, show_properties_multi};
        let rows = self.state.overlay.properties.iter().flat_map(|s| &s.rows);
        let paths: Vec<_> = rows.map(|row| row.path.clone()).collect();
        match paths.as_slice() {
            [path] => show_properties(path),
            paths => show_properties_multi(paths),
        }
    }

    fn properties_header(&mut self, state: &PropertiesState, cx: &Context<Self>) -> AnyElement {
        let size = total_size(state).map(format_size);
        let (art, title, detail) = match state.rows.as_slice() {
            [row] => {
                let (art, name, size) = match volume(&row.path) {
                    Some(drive) => (
                        kit::glyph_tile(drive_icon(&drive), kit::hue::GRAY, FACE)
                            .into_any_element(),
                        crate::ui::humanize::drive_name(&drive),
                        Some(format_size(drive.total_bytes)),
                    ),
                    None => {
                        let art = self.file_face(&row.path, &row.kind, FACE);
                        (art, row.name.clone(), size)
                    }
                };
                let detail = [size, row.modified.map(format_date)].into_iter().flatten();
                (art, name, detail.collect::<Vec<_>>().join(" · "))
            }
            rows => {
                // The first items, fanned like a pile of sheets.
                let pile = rows.iter().take(3).enumerate().map(|(depth, row)| {
                    let shift = rem_px(8.0 * (2 - depth) as f32);
                    div()
                        .absolute()
                        .left(shift)
                        .top(shift)
                        .child(self.file_face(&row.path, &row.kind, FACE - 16.0))
                });
                let mut pile: Vec<_> = pile.collect();
                pile.reverse();
                (
                    div()
                        .relative()
                        .flex_none()
                        .size(rem_px(FACE))
                        .children(pile)
                        .into_any_element(),
                    count_items(rows.len()),
                    size.unwrap_or_default(),
                )
            }
        };
        kit::dialog_header(art, title, detail, cx).into_any_element()
    }

    fn properties_facts(&self, state: &PropertiesState, cx: &Context<Self>) -> AnyElement {
        let text = |value: String| div().truncate().child(value).into_any_element();
        let date = |time: Option<SystemTime>| time.map(|time| text(format_date(time)));
        let mut facts: Vec<(&str, Option<AnyElement>)> = Vec::new();
        let volume = state.rows.first().and_then(|row| volume(&row.path));
        if let [row] = state.rows.as_slice() {
            let extension = extension_of(&row.path).filter(|_| row.kind == FileKind::File);
            let kind = match volume {
                Some(_) => "properties_drive",
                None => file_category(&row.kind, extension.as_deref()),
            };
            let kind = rust_i18n::t!(kind).to_string();
            facts.push((
                "properties_type",
                Some(text(match extension {
                    Some(extension) => format!("{kind} · {}", extension.to_uppercase()),
                    None => kind,
                })),
            ));
        }
        if let Some(volume) = volume.filter(|_| state.rows.len() == 1) {
            facts.push((
                "properties_capacity",
                Some(text(exact_size(volume.total_bytes))),
            ));
            facts.push((
                "properties_available",
                Some(text(exact_size(volume.available_bytes))),
            ));
        }
        let counting = state
            .content
            .as_ref()
            .is_some_and(|content| !content.counted.load(Relaxed));
        let size = total_size(state).map(|bytes| {
            h_flex()
                .justify_end()
                .gap(rem_px(6.0))
                .when(counting, |row| {
                    let spinner = loading_spinner(kit::ink(cx).muted, !cx.reduce_motion());
                    row.child(spinner)
                })
                .child(div().min_w(px(0.0)).truncate().child(exact_size(bytes)))
                .into_any_element()
        });
        facts.push(("properties_size", size));
        if let ([_], Some(content)) = (state.rows.as_slice(), &state.content) {
            let count = content.items.load(Relaxed) as usize;
            facts.push(("properties_content", Some(text(count_items(count)))));
        }
        let recycled = state.rows.iter().any(|row| row.origin.is_some());
        facts.push((
            if recycled {
                "group_origin"
            } else {
                "properties_location"
            },
            common_parent(&state.rows).map(|parent| {
                let parent: SharedString = parent.display().to_string().into();
                let full = parent.clone();
                div()
                    .id("properties-location")
                    .overflow_hidden()
                    .whitespace_nowrap()
                    // The end of a path says more than its beginning.
                    .text_ellipsis_start()
                    .tooltip(move |window, cx| {
                        gpui_component::tooltip::Tooltip::new(full.clone()).build(window, cx)
                    })
                    .child(parent)
                    .into_any_element()
            }),
        ));
        if let [row] = state.rows.as_slice() {
            let target = row.link_target.as_ref();
            facts.extend([
                (
                    "properties_link_target",
                    target.map(|target| text(target.display().to_string())),
                ),
                ("properties_created", date(row.created)),
                ("properties_modified", date(row.modified)),
                ("properties_accessed", date(row.accessed)),
                (
                    "properties_readonly",
                    row.readonly
                        .then(|| text(rust_i18n::t!("properties_yes").to_string())),
                ),
            ]);
        }
        let ink = kit::ink(cx);
        let rows = facts.into_iter().filter_map(|(label, value)| {
            let row = h_flex()
                .min_h(rem_px(30.0))
                .px(rem_px(12.0))
                .gap(rem_px(16.0))
                .child(div().flex_none().child(rust_i18n::t!(label).to_string()))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_right()
                        .text_color(ink.muted)
                        .child(value?),
                );
            Some(row.into_any_element())
        });
        section("properties_general", kit::group(rows, cx), cx)
    }

    fn properties_tags(&self, rows: &[PropertyRow], cx: &Context<Self>) -> Option<AnyElement> {
        let private = atlas_core::vault::live::is_private;
        if rows.iter().any(|row| private(&row.path)) {
            return None;
        }
        let ink = kit::ink(cx);
        let cache = &self.state.tag_cache;
        let chips: Vec<_> = cache
            .visible_defs(&self.state.profiles.active().name)
            .filter(|tag| {
                rows.iter()
                    .all(|row| cache.tags_of(&row.path).contains(&tag.id))
            })
            .map(|tag| {
                let [r, g, b] = tag.color.map(u32::from);
                h_flex()
                    .h(rem_px(24.0))
                    .px(rem_px(9.0))
                    .gap(rem_px(6.0))
                    .rounded(rem_px(7.0))
                    .bg(ink.fill)
                    .text_size(rem_px(12.0))
                    .child(
                        div()
                            .flex_none()
                            .size(rem_px(8.0))
                            .rounded_full()
                            .bg(gpui::rgb((r << 16) | (g << 8) | b)),
                    )
                    .child(
                        div()
                            .max_w(rem_px(160.0))
                            .truncate()
                            .child(tag.name.clone()),
                    )
            })
            .collect();
        let add = rust_i18n::t!("inspector_add_tag").to_string();
        let middle = Rc::new(Cell::new(gpui::Point::default()));
        let measured = middle.clone();
        let add = Button::new("properties-add-tag")
            .xsmall()
            .h(rem_px(24.0))
            .px(rem_px(7.0))
            .child(icon(AtlasIcon::Plus, 12.0, ink.muted))
            .map(|button| {
                if chips.is_empty() {
                    button.child(add)
                } else {
                    button.tooltip(add)
                }
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                let rows = this.state.overlay.properties.iter().flat_map(|s| &s.rows);
                let paths = rows.map(|row| row.path.clone()).collect();
                this.open_tag_picker(middle.get(), paths, window, cx);
            }));
        let row = h_flex().flex_wrap().gap(rem_px(6.0)).children(chips).child(
            div()
                .on_prepaint_child(move |bounds, _, _| measured.set(bounds.center()))
                .child(add),
        );
        Some(section("sidebar_tags", row, cx))
    }

    /// Who may read, write and run the items. A box is checked when all of them agree.
    #[cfg(unix)]
    fn properties_permissions(
        &self,
        state: &PropertiesState,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        const RIGHTS: [(&str, u32); 3] = [
            ("properties_read", 4),
            ("properties_write", 2),
            ("properties_execute", 1),
        ];
        let modes: Vec<_> = state
            .rows
            .iter()
            .filter(|row| !row.is_symlink)
            .filter_map(|row| Some(row.permissions.as_ref()?.edited_mode))
            .collect();
        if modes.is_empty() {
            return None;
        }
        let cell = || div().flex().flex_none().justify_center().w(rem_px(68.0));
        let line = |label: String| {
            h_flex()
                .h(rem_px(LIST_ROW))
                .child(div().flex_1().min_w(px(0.0)).truncate().child(label))
        };
        let head = line(String::new())
            .h(rem_px(22.0))
            .text_size(rem_px(11.0))
            .text_color(kit::ink(cx).muted)
            .children(RIGHTS.map(|(right, _)| cell().child(rust_i18n::t!(right).to_string())));
        let people = [
            ("properties_owner", 6),
            ("properties_group", 3),
            ("properties_others", 0),
        ];
        let lines = people.map(|(who, shift)| {
            line(rust_i18n::t!(who).to_string()).children(RIGHTS.map(|(_, bit)| {
                let mask = bit << shift;
                cell().child(
                    gpui_component::checkbox::Checkbox::new(("permission", mask))
                        .checked(modes.iter().all(|mode| mode & mask != 0))
                        .on_click(cx.listener(move |this, on: &bool, _, cx| {
                            this.set_permission(mask, *on, cx);
                        })),
                )
            }))
        });
        let table = v_flex()
            .py(rem_px(6.0))
            .pl(rem_px(12.0))
            .pr(rem_px(4.0))
            .child(head)
            .children(lines)
            .into_any_element();
        Some(section(
            "properties_permissions",
            kit::group([table], cx),
            cx,
        ))
    }
}

/// The items of a selection, one line each.
fn properties_list(count: usize, cx: &Context<App>) -> AnyElement {
    // A row cut in half says that there are more.
    let shown = if count > 6 { 5.5 } else { count as f32 };
    let rows = gpui::uniform_list(
        "properties-items",
        count,
        cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
            let ink = kit::ink(cx);
            let state = this.state.overlay.properties.as_ref();
            let rows = state.and_then(|state| state.rows.get(range)).unwrap_or(&[]);
            rows.iter()
                .map(|row| {
                    let extension = extension_of(&row.path);
                    let art = this
                        .file_icon_for_entry(&row.path, &row.kind, extension.as_deref())
                        .element(16.0, ink.muted);
                    h_flex()
                        .w_full()
                        .h(rem_px(LIST_ROW))
                        .px(rem_px(12.0))
                        .gap(rem_px(8.0))
                        .child(art)
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .truncate()
                                .child(row.name.clone()),
                        )
                        .children(row.size.map(|size| {
                            div()
                                .flex_none()
                                .text_size(rem_px(12.0))
                                .text_color(ink.muted)
                                .child(format_size(size))
                        }))
                })
                .collect::<Vec<_>>()
        }),
    )
    .h(rem_px(LIST_ROW * shown + 8.0))
    .py(rem_px(4.0));
    section(
        "properties_items",
        kit::group([rows.into_any_element()], cx),
        cx,
    )
}

fn section(label: &str, content: impl IntoElement, cx: &Context<App>) -> AnyElement {
    kit::field(rust_i18n::t!(label).to_string(), content, cx).into_any_element()
}

fn extension_of(path: &Path) -> Option<String> {
    Some(path.extension()?.to_str()?.to_ascii_lowercase())
}

fn volume(path: &Path) -> Option<atlas_core::fs::mounts::DriveInfo> {
    atlas_core::fs::mounts::list_drives()
        .into_iter()
        .find(|drive| drive.mount_point == path)
}

/// Its capacity says more than a count of its files, which would read the whole disk.
fn is_volume(path: &Path) -> bool {
    path.parent().is_none() || volume(path).is_some()
}

fn common_parent(rows: &[PropertyRow]) -> Option<&Path> {
    fn parent(row: &PropertyRow) -> Option<&Path> {
        row.origin.as_ref().unwrap_or(&row.path).parent()
    }
    let first = parent(rows.first()?)?;
    rows.iter()
        .all(|row| parent(row) == Some(first))
        .then_some(first)
}

/// Bytes of the files and of what the folders hold, `None` for a link or a volume.
fn total_size(state: &PropertiesState) -> Option<u64> {
    let folders = state
        .content
        .as_ref()
        .map(|content| content.bytes.load(Relaxed));
    let files = state.rows.iter().filter_map(|row| row.size);
    files.chain(folders).reduce(u64::saturating_add)
}

/// "48 Ko (48 213 octets)".
fn exact_size(bytes: u64) -> String {
    let exact = rust_i18n::t!("properties_bytes", count = grouped(bytes));
    format!("{} ({exact})", format_size(bytes))
}
