//! What a preview shows, shared by the side panel and Quick Look: the selected items, what
//! is known about them, and the picture, the page or the icon that stands for them.

use crate::app::folder_counts::is_network_path;
use crate::app::{App, PreviewEditor};
use crate::ui::file_icons::FileIcon;
use crate::ui::humanize::{count_items, format_date, format_size};
use crate::ui::kit::{self, Ink};
use crate::ui::thumbs::{thumbnail_size, THUMB_MAX_EDGE};
use crate::ui::{rem_px, rem_px_abs};
use atlas_model::file_entry::{file_category, FileEntry, FileKind};
use atlas_model::preview_cache::{
    is_audio_ext, is_image_ext, is_model_ext, is_video_ext, PreviewRequest, PreviewResult,
    MULTI_PREVIEW_LIMIT,
};
use gpui::prelude::*;
use gpui::{
    canvas, div, px, AnyElement, Bounds, Context, Corners, Div, Edges, FontWeight, Hsla, Pixels,
    RenderImage, ScrollHandle, SharedString, StyleRefinement, Window,
};
use gpui_component::input::Input;
use gpui_component::text::{TextView, TextViewStyle};
use gpui_component::tooltip::Tooltip;
use gpui_component::{h_flex, v_flex, ActiveTheme as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

/// How long the previous preview may stand in, dimmed, for the next one.
const HOLD: Duration = Duration::from_millis(100);
/// Shown until a value has been read, so the lines below it stay where they are.
const UNKNOWN: &str = "—";

/// One item of the selection, or the folder being browsed.
#[derive(Clone, Hash)]
pub(crate) struct Item {
    pub path: PathBuf,
    pub name: SharedString,
    pub kind: FileKind,
    pub extension: Option<String>,
    pub size: Option<u64>,
    pub modified: Option<SystemTime>,
    /// A real local folder: its whole content can be weighed.
    pub weighable: bool,
}

impl Item {
    fn of(entry: &FileEntry) -> Self {
        let (path, kind) = (entry.path(), entry.kind());
        Self {
            weighable: kind == FileKind::Dir
                && !entry.is_symlink()
                && path.parent().is_some()
                && !is_network_path(&path)
                && !atlas_core::vault::live::is_private(&path),
            name: entry.shown_name().into_owned().into(),
            extension: entry.extension().map(|ext| ext.to_string()),
            size: entry.size(),
            modified: entry.modified,
            path,
            kind,
        }
    }

    pub(crate) fn is_dir(&self) -> bool {
        self.kind == FileKind::Dir
    }

    pub(crate) fn extension(&self) -> &str {
        self.extension.as_deref().unwrap_or_default()
    }

    /// "Image PNG", "Dossier".
    pub(crate) fn kind_label(&self) -> String {
        let key = file_category(&self.kind, self.extension.as_deref());
        let kind = rust_i18n::t!(key);
        match &self.extension {
            Some(ext)
                if self.kind == FileKind::File
                    && !matches!(key, "file_kind_code" | "file_kind_application") =>
            {
                let ext = ext.to_uppercase();
                // English writes "PNG image", French "Image PNG".
                let lower = kind.to_lowercase();
                rust_i18n::t!("inspector_kind_ext", kind = kind, lower = lower, ext = ext)
                    .into_owned()
            }
            _ => kind.into_owned(),
        }
    }

    /// Its preview should be a page or a picture, not only its icon.
    pub(crate) fn has_content(&self) -> bool {
        self.has_faithful_thumbnail()
            || matches!(
                file_category(&self.kind, self.extension.as_deref()),
                "file_kind_code"
                    | "file_kind_document"
                    | "file_kind_spreadsheet"
                    | "file_kind_presentation"
            )
    }

    /// Its thumbnail in the file list is the preview itself, only smaller.
    fn has_faithful_thumbnail(&self) -> bool {
        let ext = self.extension();
        !self.is_dir()
            && (is_image_ext(ext) || is_video_ext(ext) || is_model_ext(ext) || ext == "pdf")
    }
}

/// What the previews describe.
#[derive(Clone, Hash)]
pub(crate) struct Subject {
    pub paths: Vec<PathBuf>,
    /// The item, or the few that stand for a larger selection, pictures first.
    pub items: Vec<Item>,
    folders: usize,
    size: u64,
    /// Nothing is selected: this is the folder itself.
    pub browsed: bool,
}

impl Subject {
    pub(crate) fn single(&self) -> Option<&Item> {
        self.items.first().filter(|_| self.paths.len() == 1)
    }

    pub(crate) fn title(&self) -> SharedString {
        self.single().map_or_else(
            || count_items(self.paths.len()).into(),
            |item| item.name.clone(),
        )
    }
}

/// Picture, page or icon standing for an item.
#[derive(Clone)]
pub(crate) enum Visual {
    Picture {
        texture: Arc<RenderImage>,
        /// Size of the original, which may be larger than its texture.
        natural: (f32, f32),
        /// A sheet of paper keeps nearly square corners.
        sheet: bool,
    },
    /// Text, code, a document or a table.
    Page,
    Icon,
}

pub(crate) struct Stage {
    pub visual: Visual,
    pub opacity: f32,
    /// False while something else may still take its place.
    pub settled: bool,
}

/// Label and value.
pub(crate) type Fact = (String, String);

impl App {
    pub(crate) fn preview_subject(&self) -> Option<Subject> {
        let (tab, data) = self
            .state
            .active_tab_state()
            .zip(self.state.active_tab_data())?;
        let entries = tab.selected_entries(&data.view_mode);
        if entries.is_empty() {
            let path = data.location.fs_dir()?.to_path_buf();
            let name = crate::ui::humanize::folder_name(&path);
            return Some(Subject {
                paths: vec![path.clone()],
                items: vec![Item {
                    path,
                    name: name.into(),
                    kind: FileKind::Dir,
                    extension: None,
                    size: None,
                    modified: None,
                    weighable: false,
                }],
                folders: 1,
                size: 0,
                browsed: true,
            });
        }
        let pictured = |entry: &&&FileEntry| {
            entry.extension().as_deref().is_some_and(|ext| {
                is_image_ext(ext) || is_video_ext(ext) || is_audio_ext(ext) || is_model_ext(ext)
            })
        };
        let rest = |entry: &&&FileEntry| !pictured(entry);
        Some(Subject {
            paths: entries.iter().map(|entry| entry.path()).collect(),
            items: entries
                .iter()
                .filter(pictured)
                .chain(entries.iter().filter(rest))
                .take(MULTI_PREVIEW_LIMIT)
                .map(|entry| Item::of(entry))
                .collect(),
            folders: entries
                .iter()
                .filter(|entry| entry.kind() == FileKind::Dir)
                .count(),
            size: entries.iter().filter_map(|entry| entry.size()).sum(),
            browsed: false,
        })
    }

    /// "Image PNG · 2,3 Mo", "Dossier · 12 éléments", "10 fichiers, 2 dossiers · 34 Mo".
    pub(crate) fn preview_subtitle(&self, subject: &Subject) -> String {
        let mut parts = Vec::new();
        if let Some(item) = subject.single() {
            parts.push(item.kind_label());
            if item.is_dir() {
                parts.extend(
                    self.folder_items(&item.path)
                        .map(|items| count_items(items as usize)),
                );
            } else {
                parts.extend(item.size.map(format_size));
            }
        } else {
            let files = subject.paths.len() - subject.folders;
            if files > 0 && subject.folders > 0 {
                let files = match files {
                    1 => rust_i18n::t!("inspector_files_one"),
                    _ => rust_i18n::t!("inspector_files_count", count = files),
                };
                let folders = match subject.folders {
                    1 => rust_i18n::t!("inspector_folders_one"),
                    count => rust_i18n::t!("inspector_folders_count", count = count),
                };
                parts.push(format!("{files}, {folders}"));
            }
            if subject.size > 0 {
                parts.push(format_size(subject.size));
            }
        }
        parts.join(" · ")
    }

    /// The loaded result, once it is the one of the selected item.
    pub(crate) fn current_preview(&self) -> Option<&PreviewResult> {
        let wanted = match self.state.active_preview_request()? {
            PreviewRequest::Single(path) | PreviewRequest::ArchiveSingle { inner: path, .. } => {
                path
            }
            PreviewRequest::Multiple { .. } => return None,
        };
        let (tab, preview) = (self.state.focused_tile, &self.state.preview);
        preview
            .results
            .get(&tab)
            .filter(|_| preview.result_paths.get(&tab) == Some(&wanted))
    }

    /// Why there is no picture, when that is worth saying.
    pub(crate) fn preview_problem(&self) -> Option<String> {
        let offline = rust_i18n::t!("preview_cloud_offline");
        match self.current_preview()? {
            PreviewResult::Error(reason) if *reason == offline => Some(offline.into_owned()),
            PreviewResult::Error(_) => Some(rust_i18n::t!("inspector_unavailable").into_owned()),
            _ => None,
        }
    }

    /// What is known about an item, in Finder's order.
    pub(crate) fn preview_facts(&self, item: &Item) -> Vec<Fact> {
        let result = self.current_preview();
        let native = match self.state.preview.metadata.get(&self.state.focused_tile) {
            Some((path, rows)) if *path == item.path => rows.as_slice(),
            _ => &[],
        };
        let read = |key: &'static str| {
            let label = rust_i18n::t!(key);
            native
                .iter()
                .find(|(known, _)| *known == label)
                .map(|(_, value)| value.clone())
        };
        let exif = match result {
            Some(PreviewResult::Image { exif, .. }) => exif.as_slice(),
            _ => &[],
        };
        let shot = |name: &str| {
            exif.iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.trim_matches(['"', ' ']).to_string())
                .filter(|value| !value.is_empty())
        };
        let mut facts: Vec<Fact> = Vec::new();
        // `awaited` lines are there from the start; the others only when they have a value.
        let mut add = |key: &'static str, value: Option<String>, awaited: bool| {
            if let Some(value) = value.or_else(|| awaited.then(|| UNKNOWN.to_string())) {
                facts.push((rust_i18n::t!(key).into_owned(), value));
            }
        };

        let loading = result.is_none();
        let modified = item.modified.map(format_date);
        add("inspector_created", read("inspector_created"), loading);
        add(
            "inspector_modified_label",
            modified.or_else(|| read("inspector_modified_label")),
            loading,
        );
        let weight = self.folder_weight(&item.path);
        if item.weighable {
            let weight = weight.map_or_else(
                || rust_i18n::t!("inspector_measuring").into_owned(),
                format_size,
            );
            add("inspector_size_label", Some(weight), true);
        }
        let ext = item.extension();
        let (video, model) = (is_video_ext(ext), is_model_ext(ext));
        let dimensions = match result {
            Some(PreviewResult::Image {
                original_width,
                original_height,
                ..
            }) if !video && !model => Some(format!("{original_width} × {original_height}")),
            _ => shot("Resolution"),
        };
        add(
            "inspector_dimensions",
            dimensions,
            loading && (is_image_ext(ext) || video),
        );
        add("inspector_triangles", shot("Triangles"), false);
        let sound = match result {
            Some(PreviewResult::Audio {
                title,
                artist,
                album,
                duration_secs,
                bitrate,
                ..
            }) => {
                add("inspector_track", title.clone(), false);
                add("inspector_artist", artist.clone(), false);
                add("inspector_album", album.clone(), false);
                Some((*duration_secs, *bitrate))
            }
            _ => None,
        };
        let duration = sound
            .filter(|(secs, _)| *secs > 0)
            .map(|(secs, _)| clock(secs))
            .or_else(|| shot("Duration"));
        add(
            "inspector_duration",
            duration,
            loading && (video || is_audio_ext(ext)),
        );
        let bitrate = sound.and_then(|(_, rate)| rate);
        add(
            "inspector_bitrate",
            bitrate.map(|rate| format!("{rate} kbit/s")),
            false,
        );
        if let Some(PreviewResult::Table {
            headers,
            rows,
            truncated: false,
        }) = result
        {
            let shape = rust_i18n::t!(
                "inspector_table_shape",
                rows = rows.len(),
                cols = headers.len()
            );
            add("inspector_content", Some(shape.into_owned()), false);
        }
        // Windows names the camera and the date of a photo itself, further down.
        if !cfg!(windows) {
            let camera = match (shot("Make"), shot("Model")) {
                (Some(make), Some(model)) if !model.starts_with(&make) => {
                    Some(format!("{make} {model}"))
                }
                (make, model) => model.or(make),
            };
            add("inspector_camera", camera, false);
            add(
                "inspector_taken",
                shot("DateTimeOriginal").and_then(|date| taken(&date)),
                false,
            );
        }
        let exposure = [
            ("ExposureTime", "", " s"),
            ("FNumber", "f/", ""),
            ("PhotographicSensitivity", "ISO ", ""),
            ("FocalLength", "", " mm"),
        ]
        .into_iter()
        .filter_map(|(name, before, after)| Some(format!("{before}{}{after}", shot(name)?)))
        .collect::<Vec<_>>()
        .join(" · ");
        add(
            "inspector_exposure",
            (!exposure.is_empty()).then_some(exposure),
            false,
        );
        let place = item.path.parent().map(|place| {
            #[cfg(feature = "ui-lab")]
            if let Some(place) = crate::ui::preview_lab::shots::windows_path(place) {
                return place;
            }
            place.display().to_string()
        });
        add(
            "inspector_location",
            place.filter(|place| !place.is_empty()),
            false,
        );
        for (label, value) in native {
            let told = facts.iter().any(|(known, said)| {
                known == label
                    || digest(said) == digest(value)
                    || said.split(" × ").any(|side| side == value)
            });
            if !told {
                facts.push((label.clone(), value.clone()));
            }
        }
        facts
    }

    /// What to draw for `item` right now. The previous preview stays a moment, then the icon
    /// takes over, and the content fades in when it lands. `id` names the caller, `shown` is
    /// the longest edge it draws in pixels; without `fade` the content is simply there.
    pub(crate) fn preview_stage(
        &mut self,
        id: &'static str,
        item: &Item,
        shown: f32,
        fade: bool,
        window: &mut Window,
        cx: &mut gpui::App,
    ) -> Stage {
        let arrival = SharedString::from(format!("{id}-in-{}", item.path.display()));
        if self.current_preview().is_some() {
            let visual = self.loaded_visual(shown);
            let opacity = match visual {
                Visual::Icon => 1.0,
                _ => 0.5 + 0.5 * kit::appear(arrival, kit::GLIDE, !fade, window, cx).min(1.0),
            };
            return Stage {
                visual,
                opacity,
                settled: true,
            };
        }
        if item.is_dir() {
            return Stage {
                visual: Visual::Icon,
                opacity: 1.0,
                settled: true,
            };
        }
        // The list already has this picture: at its final size, the full one then replaces
        // it unnoticed.
        let thumbnail = self
            .grid_thumbnail(&item.path)
            .filter(|_| item.has_faithful_thumbnail());
        if let Some(texture) = thumbnail {
            kit::glide(arrival, 1.0, kit::GLIDE, true, window, cx);
            let (width, height) = texture_size(&texture);
            // A thumbnail that was cut down to its limit stands for a larger picture.
            let grow = if width.max(height) >= THUMB_MAX_EDGE as f32 {
                16.0
            } else {
                1.0
            };
            return Stage {
                visual: Visual::Picture {
                    texture,
                    natural: (width * grow, height * grow),
                    sheet: item.extension() == "pdf",
                },
                opacity: 1.0,
                settled: true,
            };
        }
        let key = SharedString::from(format!("{id}-wait-{}", item.path.display()));
        let since = *window
            .use_keyed_state(key, cx, |_, _| Instant::now())
            .read(cx);
        if since.elapsed() < HOLD {
            window.request_animation_frame();
            let visual = self.loaded_visual(shown);
            if !matches!(visual, Visual::Icon) {
                return Stage {
                    visual,
                    opacity: 0.55,
                    settled: false,
                };
            }
        }
        Stage {
            visual: Visual::Icon,
            opacity: 1.0,
            settled: false,
        }
    }

    /// What the stored result can show, whichever item it belongs to.
    fn loaded_visual(&mut self, shown: f32) -> Visual {
        let (natural, sheet) = match self.state.preview.results.get(&self.state.focused_tile) {
            Some(PreviewResult::Image {
                original_width,
                original_height,
                ..
            }) => ((*original_width as f32, *original_height as f32), false),
            Some(PreviewResult::Pdf { width, height, .. }) => {
                ((*width as f32, *height as f32), true)
            }
            Some(PreviewResult::Audio {
                cover: Some(cover), ..
            }) => ((cover.width as f32, cover.height as f32), false),
            Some(PreviewResult::Text { text, .. }) if !text.trim().is_empty() => {
                return Visual::Page
            }
            Some(PreviewResult::Markdown { .. } | PreviewResult::Table { .. }) => {
                return Visual::Page
            }
            _ => return Visual::Icon,
        };
        self.focused_preview_texture(shown)
            .map_or(Visual::Icon, |texture| Visual::Picture {
                texture,
                natural,
                sheet,
            })
    }

    /// Text, code, documents and tables, filling the box it is put in and scrolling there.
    /// `side` is the room left on both sides of a text. Each kind of page ends with an empty
    /// line, which the fade at the bottom may cover.
    pub(crate) fn preview_page(
        &self,
        id: &'static str,
        text_size: f32,
        side: f32,
        editor: &mut Option<PreviewEditor>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tab = self.state.focused_tile;
        let path = self.shown_preview_path(tab).unwrap_or_default();
        let (ease, boost) = crate::app::scroll_smooth_params(self.state.settings.scroll_smoothness);
        let page = match self.state.preview.results.get(&tab) {
            Some(PreviewResult::Text { text, .. }) => {
                if editor.as_ref().is_none_or(|open| open.path != path) {
                    *editor = Some(crate::ui::inspector::open_editor(path, text, window, cx));
                }
                let Some(open) = editor else {
                    return div().into_any_element();
                };
                open.state
                    .update(cx, |state, _| state.set_scroll_smooth(ease, boost));
                // The editor keeps 10 px of its own on either side of the text.
                let side = rem_px_abs(side, window) - px(10.0);
                Input::new(&open.state)
                    .disabled(true)
                    .appearance(false)
                    .h_full()
                    .px(side.max(px(0.0)))
                    .pt(rem_px(12.0))
                    .pb(px(0.0))
                    .text_size(rem_px(text_size))
                    .font_family(cx.theme().mono_font_family.clone())
                    .into_any_element()
            }
            Some(PreviewResult::Markdown { source, .. }) => {
                let theme = cx.theme();
                let mut style = TextViewStyle::default()
                    .paragraph_gap(gpui::rems(0.6))
                    .heading_font_size(|level, base| match level {
                        1 => base * 1.45,
                        2 => base * 1.2,
                        3 => base * 1.05,
                        _ => base,
                    });
                style.heading_base_font_size = rem_px_abs(text_size + 1.0, window);
                style.highlight_theme = theme.highlight_theme.clone();
                style.is_dark = theme.mode.is_dark();
                style.code_block = StyleRefinement::default()
                    .text_size(rem_px(text_size))
                    .rounded(rem_px(8.0))
                    .bg(kit::ink(cx).fill);
                TextView::markdown(
                    SharedString::from(format!("{id}-{}", path.display())),
                    format!("{source}\n\n\u{a0}"),
                )
                .style(style)
                .selectable(true)
                .scrollable(true)
                .scroll_smooth(ease, boost)
                .size_full()
                .px(rem_px(side))
                .pt(rem_px(14.0))
                .text_size(rem_px(text_size))
                .line_height(gpui::relative(1.5))
                .into_any_element()
            }
            Some(PreviewResult::Table { headers, rows, .. }) => {
                self.preview_table(id, &path, (headers, rows), window, cx)
            }
            _ => div().into_any_element(),
        };
        div()
            .size_full()
            .overflow_hidden()
            // What lies past the bottom edge melts away instead of being cut.
            .overflow_fade(Edges {
                bottom: rem_px(26.0).into(),
                ..Default::default()
            })
            .child(page)
            .into_any_element()
    }

    fn preview_table(
        &self,
        id: &'static str,
        path: &Path,
        (headers, rows): (&[String], &[Vec<String>]),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ink = kit::ink(cx);
        // Another file starts from its first column.
        let key = SharedString::from(format!("{id}-{}", path.display()));
        let scroll = window.use_keyed_state(key.clone(), cx, |_, _| ScrollHandle::new());
        let scroll = scroll.read(cx).clone();
        let tab = self.state.focused_tile;
        let columns: Arc<[TableColumn]> = table_columns(headers, rows).into();
        let line = {
            let columns = columns.clone();
            move |cells: &[String]| {
                h_flex()
                    .h_full()
                    .children(columns.iter().enumerate().map(|(index, column)| {
                        div()
                            .flex_none()
                            .w(rem_px(column.width))
                            .px(rem_px(10.0))
                            .truncate()
                            .when(column.number, |cell| cell.text_right())
                            .child(cells.get(index).cloned().unwrap_or_default())
                    }))
            }
        };
        let width = columns.iter().map(|column| column.width).sum::<f32>();
        let app = cx.weak_entity();
        let header = line(headers);
        div()
            .id(key)
            .size_full()
            .overflow_x_scroll()
            .overflow_fade(kit::soft_ends(&scroll))
            .track_scroll(&scroll)
            .restrict_scroll_to_axis()
            .text_size(rem_px(12.0))
            .child(
                v_flex()
                    .h_full()
                    .w(rem_px(width))
                    .min_w_full()
                    .child(
                        div()
                            .flex_none()
                            .h(rem_px(28.0))
                            .bg(ink.fill)
                            .border_b_1()
                            .border_color(ink.hairline)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(header),
                    )
                    .child(
                        gpui::uniform_list(
                            SharedString::from(format!("{id}-rows")),
                            rows.len() + usize::from(!rows.is_empty()),
                            move |range, _, cx| {
                                let app = app.upgrade();
                                let app = app.as_ref().map(|app| app.read(cx));
                                let rows = app.and_then(|app| app.state.preview.results.get(&tab));
                                let Some(PreviewResult::Table { rows, .. }) = rows else {
                                    return Vec::new();
                                };
                                range
                                    .filter_map(|index| rows.get(index))
                                    .map(|cells| {
                                        div()
                                            .h(rem_px(26.0))
                                            .border_b_1()
                                            .border_color(ink.hairline)
                                            .child(line(cells))
                                    })
                                    .collect()
                            },
                        )
                        .flex_1()
                        .min_h(px(0.0)),
                    ),
            )
            .into_any_element()
    }

    /// An item as its folder draws it, at `edge` pixels: its thumbnail, or its real icon.
    pub(crate) fn preview_icon(&mut self, item: &Item, edge: f32, ink: Ink) -> AnyElement {
        let icon = Self::file_icon_ref_for_path(item.path.clone(), item.is_dir());
        self.maybe_request_file_icon(&icon);
        let icon = self.file_icon_for_entry(&item.path, &item.kind, item.extension.as_deref());
        match icon {
            FileIcon::PreviewTexture(texture) if !item.is_dir() => {
                fitted_art(texture, (edge, edge), ink.hairline)
            }
            icon => icon.element(edge, ink.muted),
        }
    }

    /// A few items of a larger selection in a loose pile, the first one on top. It is `edge`
    /// wide and a quarter less tall.
    pub(crate) fn preview_stack(&mut self, subject: &Subject, edge: f32, ink: Ink) -> AnyElement {
        /// Centre and size of each card in parts of the whole, from the bottom to the top.
        const PILE: [&[(f32, f32, f32)]; 3] = [
            &[(0.5, 0.5, 0.8)],
            &[(0.6, 0.47, 0.66), (0.44, 0.6, 0.74)],
            &[(0.34, 0.5, 0.6), (0.64, 0.47, 0.64), (0.49, 0.6, 0.72)],
        ];
        let Some(pile) = subject.items.len().checked_sub(1).and_then(|n| PILE.get(n)) else {
            return div().into_any_element();
        };
        let tall = edge * 0.75;
        let pictures = self.focused_multi_textures();
        let cards: Vec<_> = pile
            .iter()
            .zip(subject.items.iter().rev())
            .map(|((x, y, part), item)| {
                let (width, height) = (edge * part, tall * part);
                let art = match pictures.iter().find(|(path, _)| *path == item.path) {
                    Some((_, texture)) => {
                        fitted_art(texture.clone(), (width, height), ink.hairline)
                    }
                    None => self.preview_icon(item, height, ink),
                };
                div()
                    .absolute()
                    .left(rem_px(edge * x - width * 0.5))
                    .top(rem_px(tall * y - height * 0.5))
                    .w(rem_px(width))
                    .h(rem_px(height))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(art)
            })
            .collect();
        div()
            .relative()
            .flex_none()
            .w(rem_px(edge))
            .h(rem_px(tall))
            .children(cards)
            .into_any_element()
    }
}

pub(crate) fn texture_size(texture: &RenderImage) -> (f32, f32) {
    let size = texture.size(0);
    (
        i32::from(size.width).max(1) as f32,
        i32::from(size.height).max(1) as f32,
    )
}

/// Logos and stickers have an outline of their own: no frame around them.
fn is_cut_out(texture: &RenderImage) -> bool {
    let (width, height) = texture_size(texture);
    let (width, height) = (width as usize, height as usize);
    let last_row = (height - 1) * width;
    texture.as_bytes(0).is_some_and(|bytes| {
        [0, width - 1, last_row, last_row + width - 1]
            .into_iter()
            .any(|pixel| bytes.get(pixel * 4 + 3).is_some_and(|alpha| *alpha < 250))
    })
}

/// A picture with rounded corners, a hairline and a soft shadow.
pub(crate) fn paint_art(
    window: &mut Window,
    texture: &Arc<RenderImage>,
    bounds: Bounds<Pixels>,
    radius: Pixels,
    hairline: Hsla,
) {
    let framed = !is_cut_out(texture);
    let corners = Corners::all(if framed { radius } else { px(0.0) });
    // Pictures draw above every other shape of their layer: the hairline needs its own.
    window.paint_layer(bounds, |window| {
        if framed {
            window.paint_drop_shadows(bounds, corners, &kit::art_shadow());
        }
        let _ = window.paint_image(bounds, bounds, corners, texture.clone(), 0, false);
    });
    if framed {
        window.paint_layer(bounds, |window| {
            let outline = gpui::outline(bounds, hairline, gpui::BorderStyle::default());
            window.paint_quad(outline.corner_radii(corners));
        });
    }
}

/// [`paint_art`] over the whole element.
pub(crate) fn art(texture: Arc<RenderImage>, radius: f32, hairline: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let radius = rem_px_abs(radius, window);
            paint_art(window, &texture, bounds, radius, hairline);
        },
    )
    .size_full()
}

/// A picture whole inside a box.
pub(crate) fn fitted_art(
    texture: Arc<RenderImage>,
    room: (f32, f32),
    hairline: Hsla,
) -> AnyElement {
    let (width, height) = texture_size(&texture);
    let (width, height) = thumbnail_size(width, height, room.0, room.1);
    div()
        .flex_none()
        .w(rem_px(width))
        .h(rem_px(height))
        .child(art(texture, 5.0, hairline))
        .into_any_element()
}

/// Label on the left, value on the right and a hairline between two lines. In a `narrow`
/// column the value goes under its label.
pub(crate) fn fact_rows(facts: Vec<Fact>, narrow: bool, ink: Ink) -> Div {
    v_flex()
        .w_full()
        .text_size(rem_px(12.0))
        .line_height(rem_px(16.0))
        .children(
            facts
                .into_iter()
                .enumerate()
                .map(|(index, (label, value))| {
                    let long = value.chars().count() > 26;
                    // The end of a path says where the item is, not its root.
                    let place = Path::new(&value).is_absolute();
                    let whole = SharedString::from(value);
                    let value = div()
                        .id(SharedString::from(format!("fact-{label}")))
                        .min_w(px(0.0))
                        .truncate()
                        .when(place, |value| value.text_ellipsis_start())
                        .when(!narrow, |value| value.text_right())
                        .child(whole.clone())
                        .when(long, |value| {
                            value.tooltip(move |window, cx| {
                                Tooltip::new(whole.clone()).build(window, cx)
                            })
                        });
                    let label = div().flex_none().text_color(ink.muted).child(label);
                    let row = if narrow {
                        v_flex().gap(rem_px(1.0)).child(label).child(value)
                    } else {
                        h_flex()
                            .justify_between()
                            .gap(rem_px(12.0))
                            .child(label)
                            .child(value)
                    };
                    row.w_full()
                        .py(rem_px(6.0))
                        .when(index > 0, |row| row.border_t_1().border_color(ink.hairline))
                }),
        )
}

struct TableColumn {
    width: f32,
    /// Figures line up on the right.
    number: bool,
}

/// Columns as wide as what they hold, within reason: one long cell must not push every
/// other column out of view.
fn table_columns(headers: &[String], rows: &[Vec<String>]) -> Vec<TableColumn> {
    (0..headers.len())
        .map(|column| {
            let cells = || rows.iter().take(60).filter_map(|row| row.get(column));
            let longest = headers
                .get(column)
                .into_iter()
                .chain(cells())
                .map(|cell| cell.chars().count())
                .max()
                .unwrap_or(0);
            TableColumn {
                width: (longest as f32 * 6.8 + 24.0).clamp(56.0, 260.0),
                number: cells().any(|cell| !cell.is_empty())
                    && cells().all(|cell| cell.chars().all(|c| !c.is_alphabetic())),
            }
        })
        .collect()
}

/// Width and height a page would like, in points: Quick Look sizes itself to what it shows.
pub(crate) fn page_size(result: Option<&PreviewResult>) -> (f32, f32) {
    match result {
        Some(PreviewResult::Table { headers, rows, .. }) => {
            let columns = table_columns(headers, rows);
            let width = columns.iter().map(|column| column.width).sum::<f32>();
            (width, 28.0 + 26.0 * (rows.len() + 1) as f32)
        }
        Some(PreviewResult::Text { text, .. }) => (760.0, 36.0 + 20.0 * lines(text, 90, 1.0)),
        // Two blocks are closer to each other than the empty line between them says.
        Some(PreviewResult::Markdown { source, .. }) => {
            (720.0, 36.0 + 20.0 * lines(source, 96, 0.5))
        }
        _ => (760.0, 560.0),
    }
}

/// Lines once wrapped at `width` characters, an empty one counting for `empty`; no need to
/// go past a full window.
fn lines(text: &str, width: usize, empty: f32) -> f32 {
    text.lines()
        .take(200)
        .map(|line| match line.chars().take(width * 200).count() {
            0 => empty,
            count => count.div_ceil(width) as f32,
        })
        .sum()
}

/// "3:12", "1:02:45".
fn clock(seconds: u64) -> String {
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// Date of a photo, "2026-05-12 14:03:22" in its own data.
fn taken(date: &str) -> Option<String> {
    let date = chrono::NaiveDateTime::parse_from_str(date, "%Y-%m-%d %H:%M:%S").ok()?;
    let date = date.and_local_timezone(chrono::Local).earliest()?;
    Some(format_date(date.into()))
}

/// What two ways of writing one value share: "00:03:12" and "3:12", "960 x 640" and "960 × 640".
fn digest(value: &str) -> String {
    let figures: String = value.chars().filter(char::is_ascii_digit).collect();
    if figures.is_empty() {
        value.trim().to_lowercase()
    } else {
        figures.trim_start_matches('0').to_string()
    }
}

/// Word and PowerPoint text arrives as bare blocks: set as Markdown, it reads like a page.
pub(crate) fn readable(result: PreviewResult) -> PreviewResult {
    let (mut blocks, truncated) = match result {
        PreviewResult::Document {
            blocks, truncated, ..
        } => {
            let titled = blocks.len() > 1 && blocks.first().is_some_and(|b| b.chars().count() < 80);
            let blocks: Vec<_> = blocks
                .iter()
                .enumerate()
                .map(|(index, block)| {
                    let mark = if index == 0 && titled { "# " } else { "" };
                    format!("{mark}{}", escape_markdown(block))
                })
                .collect();
            (blocks, truncated)
        }
        PreviewResult::Presentation { slides, truncated } => {
            let slides = slides
                .iter()
                .map(|slide| {
                    let body = slide.body.iter().map(|line| escape_markdown(line));
                    let body = body.map(|line| format!("- {line}")).collect::<Vec<_>>();
                    format!(
                        "## {}\n\n{}",
                        escape_markdown(&slide.title),
                        body.join("\n")
                    )
                })
                .collect::<Vec<_>>();
            (vec![slides.join("\n\n---\n\n")], truncated)
        }
        other => return other,
    };
    if truncated {
        blocks.push(format!("*{}*", rust_i18n::t!("preview_truncated")));
    }
    PreviewResult::Markdown {
        blocks: Vec::new(),
        source: blocks.join("\n\n"),
        base_uri: String::new(),
    }
}

/// Plain text that Markdown shows as it is.
fn escape_markdown(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.trim().chars() {
        match c {
            '\n' => escaped.push_str("  "),
            c if c.is_ascii_punctuation() => escaped.push('\\'),
            _ => {}
        }
        escaped.push(c);
    }
    escaped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_never_turns_into_markup() {
        assert_eq!(escape_markdown("# 1. *Oui*"), r"\# 1\. \*Oui\*");
        assert_eq!(escape_markdown(" Un\nDeux "), "Un  \nDeux");
        let page = readable(PreviewResult::Document {
            title: String::new(),
            blocks: vec!["Contrat".into(), "Entre A_B et C".into()],
            truncated: false,
        });
        let PreviewResult::Markdown { source, .. } = page else {
            panic!("a document reads as a page")
        };
        assert_eq!(source, "# Contrat\n\nEntre A\\_B et C");
    }

    #[test]
    fn a_value_written_by_windows_is_not_repeated() {
        assert_eq!(digest("00:03:12"), digest(&clock(192)));
        assert_eq!(digest("960 x 640"), digest("960 × 640"));
        assert_ne!(digest("Fjord"), digest("Dune"));
        assert_eq!(clock(3765), "1:02:45");
    }

    #[test]
    fn a_page_is_as_tall_as_its_wrapped_lines() {
        let text = format!("Un\n\n{}", "a".repeat(100));
        assert_eq!(lines(&text, 50, 1.0), 4.0);
        assert_eq!(lines(&text, 50, 0.5), 3.5);
        assert_eq!(lines("", 50, 1.0), 0.0);
    }

    #[test]
    fn figures_align_and_long_cells_stay_in_view() {
        let rows = vec![vec!["1 200,50 €".to_string(), "x".repeat(400)]];
        let columns = table_columns(&["Prix".into(), "Note".into()], &rows);
        assert!(columns[0].number && !columns[1].number);
        assert_eq!(columns[1].width, 260.0);
    }
}
