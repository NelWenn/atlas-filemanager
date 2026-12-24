//! Preview panel on the right: what the focused pane has selected, large, then what is known
//! about it, its tags and a few quiet actions. Like the sidebar, it lies on the window itself.
//!
//! `state.preview` holds decoded results only; the textures made from them live in `App`.

use crate::app::{App, PreviewEditor};
use crate::input::action::Action;
use crate::ui::icons::{icon, AtlasIcon};
use crate::ui::kit::{self, Ink};
use crate::ui::preview_content::{art, fact_rows, Subject, Visual};
use crate::ui::rem_px;
use crate::ui::thumbs::thumbnail_size;
use atlas_model::app_state::BgResult;
use atlas_model::layout_tree::TileId;
use atlas_model::preview_cache::{
    MultiPreviewKey, MultiPreviewState, PreviewRequest, PreviewResult,
};
use gpui::prelude::*;
use gpui::ColorExt as _;
use gpui::{
    div, AnyElement, ClickEvent, Context, Entity, FontWeight, Point, RenderImage, SharedString,
    WeakEntity, Window,
};
use gpui_component::tooltip::Tooltip;
use gpui_component::{h_flex, v_flex, ElementExt as _};
use std::cell::Cell;
use std::collections::{hash_map::DefaultHasher, HashSet};
use std::hash::{BuildHasher, BuildHasherDefault, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Room on both sides of what the panel shows.
const SIDE: f32 = 12.0;
/// Below this, labels and values no longer fit side by side.
const NARROW: f32 = 224.0;

/// Retained host for the preview body. The root still owns the panel shell and
/// resize/close animation, while this entity only re-renders when the focused
/// preview's visual fingerprint changes.
pub(crate) struct InspectorHost {
    app: WeakEntity<App>,
    fingerprint: u64,
    is_rendering: bool,
}

impl InspectorHost {
    pub(crate) fn new(app: Entity<App>, initial_fp: u64, cx: &mut Context<Self>) -> Self {
        cx.observe(&app, |this: &mut Self, app, cx| {
            if this.is_rendering {
                return;
            }
            let next = preview_fingerprint(app.read(cx));
            if this.fingerprint != next {
                this.fingerprint = next;
                crate::perf::count("inspector.invalidate.changed");
                cx.notify();
            } else {
                crate::perf::count("inspector.invalidate.skipped");
            }
        })
        .detach();
        Self {
            app: app.downgrade(),
            fingerprint: initial_fp,
            is_rendering: false,
        }
    }
}

impl Render for InspectorHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.is_rendering = true;
        let el = match self.app.upgrade() {
            Some(app) => {
                let (el, fp) = app.update(cx, |app, cx| {
                    crate::perf::count("render.inspector_body");
                    let el = app.render_inspector(window, cx);
                    let fp = preview_fingerprint(app);
                    (el, fp)
                });
                self.fingerprint = fp;
                el
            }
            None => div().into_any_element(),
        };
        self.is_rendering = false;
        el
    }
}

/// Selected items whose paths are compared one by one.
const SPELLED_OUT: usize = 100;

/// Everything the panel draws from, so nothing else in the app can repaint it. Contents are
/// told apart by the address of their buffer: a new result always comes in a new one.
fn preview_fingerprint(app: &App) -> u64 {
    let mut hasher = DefaultHasher::new();
    let settings = &app.state.settings;
    settings.show_inspector.hash(&mut hasher);
    if !settings.show_inspector {
        return hasher.finish();
    }
    let profile = app.state.profiles.active();
    profile.theme.hash(&mut hasher);
    profile.name.hash(&mut hasher);
    settings.global_zoom.to_bits().hash(&mut hasher);
    settings.inspector_width.to_bits().hash(&mut hasher);
    app.inspector_resize.is_some().hash(&mut hasher);
    rust_i18n::locale().hash(&mut hasher);

    let tab = app.state.focused_tile;
    tab.hash(&mut hasher);
    let list = app.state.active_tab_state().zip(app.state.chosen());
    if let Some((list, rows)) = list.filter(|(_, rows)| rows.len() > SPELLED_OUT) {
        // This runs at each change in the app: a long selection is told by its rows.
        let each = BuildHasherDefault::<DefaultHasher>::default();
        let mixed = rows.iter().fold(0, |all, row| all ^ each.hash_one(row));
        let icons = (app.icon_cache.len(), app.state.tag_cache.revision);
        (rows.len(), mixed, list.entries_version, icons).hash(&mut hasher);
    } else if let Some(subject) = app.preview_subject() {
        app.state.active_preview_request().hash(&mut hasher);
        subject.hash(&mut hasher);
        for path in &subject.paths {
            app.state.tag_cache.tags_of(path).hash(&mut hasher);
        }
        for item in &subject.items {
            let icon = app.file_icon_for_entry(&item.path, &item.kind, item.extension.as_deref());
            icon.texture().map(|icon| icon.id).hash(&mut hasher);
            app.folder_items(&item.path).hash(&mut hasher);
            app.folder_weight(&item.path).hash(&mut hasher);
        }
    }
    for tag in app.state.tag_cache.visible_defs(&profile.name) {
        (tag.id, &tag.name, tag.color).hash(&mut hasher);
    }

    let preview = &app.state.preview;
    preview.result_paths.get(&tab).hash(&mut hasher);
    preview.metadata.get(&tab).hash(&mut hasher);
    let content = preview.results.get(&tab).map(|result| {
        let buffer = match result {
            PreviewResult::Image { rgba, .. } | PreviewResult::Pdf { rgba, .. } => rgba.as_ptr(),
            PreviewResult::Text { text, .. } => text.as_ptr(),
            PreviewResult::Markdown { source, .. } => source.as_ptr(),
            _ => std::ptr::null(),
        };
        (std::mem::discriminant(result), buffer)
    });
    content.hash(&mut hasher);
    let pictures = preview.multi.get(&tab).map(|multi| multi.images.len());
    pictures.hash(&mut hasher);
    hasher.finish()
}

impl App {
    /// Get-or-create the retained preview body host. The surrounding panel
    /// remains in `root.rs` so width and exit animations continue to work.
    pub(crate) fn ensure_inspector_host(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Entity<InspectorHost> {
        if let Some(host) = &self.inspector_host {
            return host.clone();
        }
        let app = cx.entity();
        let initial_fp = preview_fingerprint(self);
        let host = cx.new(|cx| InspectorHost::new(app, initial_fp, cx));
        self.inspector_host = Some(host.clone());
        host
    }
}

fn preview_source_name(path: &Path) -> PathBuf {
    #[cfg(feature = "provider-host")]
    if path.to_string_lossy().starts_with("remote-preview:") {
        return atlas_model::remote_path::file_name(&path.to_string_lossy()).into();
    }
    path.to_path_buf()
}

fn preview_language(ext: &str) -> &'static str {
    match ext.to_ascii_lowercase().as_str() {
        "rs" => "rust",
        "js" | "jsx" | "mjs" | "cjs" => "javascript",
        "ts" | "tsx" | "mts" | "cts" => "typescript",
        "py" | "pyw" => "python",
        "go" => "go",
        "java" => "java",
        "c" | "h" => "c",
        "cc" | "cpp" | "cxx" | "hpp" => "cpp",
        "cs" | "csx" => "c_sharp",
        "rb" | "rake" => "ruby",
        "php" => "php",
        "swift" => "swift",
        "kt" | "kts" => "kotlin",
        "sh" | "bash" | "zsh" => "bash",
        "ps1" => "powershell",
        "html" | "htm" | "xhtml" => "html",
        "css" | "scss" | "sass" | "less" => "css",
        "json" | "jsonc" | "json5" => "json",
        "toml" => "toml",
        "yaml" | "yml" => "yaml",
        "xml" | "svg" => "xml",
        "md" | "markdown" | "mdx" => "markdown",
        "sql" => "sql",
        "zig" => "zig",
        "lua" => "lua",
        "dart" => "dart",
        "vue" => "vue",
        "svelte" => "svelte",
        "astro" => "astro",
        "dockerfile" | "containerfile" => "dockerfile",
        "makefile" => "makefile",
        _ => "text",
    }
}

/// Upload tightly-packed RGBA8 (`width*height*4`) to a gpui `RenderImage`. gpui's
/// renderer expects BGRA, so we swap R/B per pixel (same as gpui's own decoder).
pub fn rgba_to_render_image(rgba: &[u8], width: usize, height: usize) -> Option<Arc<RenderImage>> {
    if width == 0 || height == 0 || rgba.len() < width * height * 4 {
        return None;
    }
    let mut buf = rgba[..width * height * 4].to_vec();
    for pixel in buf.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    bgra_to_render_image(buf, width, height)
}

/// Wraps pixels already in gpui's BGRA order, without a copy.
pub fn bgra_to_render_image(
    bgra: Vec<u8>,
    width: usize,
    height: usize,
) -> Option<Arc<RenderImage>> {
    if width == 0 || height == 0 {
        return None;
    }
    let image = image::RgbaImage::from_raw(width as u32, height as u32, bgra)?;
    let frame = image::Frame::new(image);
    Some(Arc::new(RenderImage::new(vec![frame])))
}

/// One pixel for each block of `step` by `step`. The renderer only blends neighbours, so a
/// picture or a page of text shown much smaller than it is would sparkle.
fn averaged(rgba: &[u8], width: usize, height: usize, step: usize) -> (Vec<u8>, usize, usize) {
    let (small_w, small_h) = (width / step, height / step);
    let mut small = Vec::with_capacity(small_w * small_h * 4);
    for y in 0..small_h {
        for x in 0..small_w {
            let (mut color, mut alpha) = ([0u32; 3], 0u32);
            for row in y * step..(y + 1) * step {
                let start = (row * width + x * step) * 4;
                let block = rgba.get(start..start + step * 4).unwrap_or_default();
                for pixel in block.chunks_exact(4) {
                    // Clear pixels have no colour to share.
                    let weight = u32::from(pixel[3]);
                    alpha += weight;
                    for (sum, value) in color.iter_mut().zip(pixel) {
                        *sum += u32::from(*value) * weight;
                    }
                }
            }
            small.extend(color.map(|sum| (sum / alpha.max(1)) as u8));
            small.push((alpha / (step * step) as u32) as u8);
        }
    }
    (small, small_w, small_h)
}

/// Read-only text with its syntax colours.
pub(crate) fn open_editor(
    path: PathBuf,
    text: &str,
    window: &mut Window,
    cx: &mut gpui::App,
) -> PreviewEditor {
    let source = preview_source_name(&path);
    let kind = source.extension().or_else(|| source.file_name());
    let kind = kind.unwrap_or_default().to_string_lossy();
    let state = crate::ui::text_input::code_editor(window, cx, preview_language(&kind), text);
    let colors = crate::ui::syntax_provider::AtlasSyntaxTokensProvider::new(kind);
    state.update(cx, |state, _| {
        state.lsp.semantic_tokens_provider = Some(Rc::new(colors));
    });
    PreviewEditor { state, path }
}

/// Stops the background work it was handed to once nobody waits for it any more.
pub(crate) struct StopOnDrop(Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

impl App {
    /// Is the preview panel visible? It is window-level and always previews the
    /// focused pane, so moving focus between panes never opens or closes it.
    pub(crate) fn preview_visible_for_focused(&self) -> bool {
        self.state.settings.show_inspector
    }

    fn preview_wanted(&self) -> bool {
        self.state.settings.show_inspector || self.quick_look_open
    }

    /// Decides what should be previewed for the focused tab and starts a debounced load.
    pub(crate) fn sync_active_preview_gpui(&mut self) {
        let tab = self.state.focused_tile;
        if !self.preview_wanted() {
            self.preview_delay.cancel();
            self.preview_sizing = None;
            return;
        }
        let Some(request) = self.state.active_preview_request() else {
            self.preview_delay.cancel();
            self.state.clear_preview(tab);
            return;
        };
        let preview = &self.state.preview;
        let loaded = match &request {
            PreviewRequest::Single(path) | PreviewRequest::ArchiveSingle { inner: path, .. } => {
                preview.paths.get(&tab) == Some(path)
            }
            PreviewRequest::Multiple { key, .. } => preview
                .multi
                .get(&tab)
                .is_some_and(|multi| multi.key == *key),
        };
        if loaded {
            self.preview_delay.cancel();
            return;
        }
        self.preview_delay
            .schedule(tab, request, &self.rt, self.tx.clone());
    }

    pub(crate) fn load_delayed_preview(
        &mut self,
        tab: TileId,
        request: PreviewRequest,
        generation: u64,
    ) {
        if !self.preview_delay.accepts(tab, &request, generation) {
            return;
        }
        self.preview_delay.cancel();
        if self.state.focused_tile != tab
            || !self.preview_wanted()
            || self.state.active_preview_request().as_ref() != Some(&request)
        {
            return;
        }
        match request {
            PreviewRequest::Single(path) => self.load_preview_gpui(tab, path),
            PreviewRequest::ArchiveSingle { archive, inner } => {
                self.load_archive_preview_gpui(tab, archive, inner);
            }
            PreviewRequest::Multiple { key, paths } => {
                self.load_multi_preview_gpui(tab, key, paths);
            }
        }
    }

    pub(crate) fn load_preview_gpui(&mut self, tab: TileId, path: PathBuf) {
        #[cfg(feature = "provider-host")]
        if self.load_cloud_preview_for_selection() {
            return;
        }
        if self.state.preview.paths.get(&tab) == Some(&path) {
            return;
        }
        // `results` stays until the new one lands so the preview never flashes
        // empty; `result_paths` tells the renderers which file it belongs to.
        self.state.preview.paths.insert(tab, path.clone());
        self.state.preview.metadata.remove(&tab);
        self.state.preview.multi.remove(&tab);
        self.weigh_folder(tab, &path);
        let tx = self.tx.clone();
        if atlas_core::vault::live::is_private(&path) {
            self.rt.spawn(async move {
                atlas_core::fs::preview::load_preview(tab, path, tx).await;
            });
            return;
        }
        if atlas_core::fs::preview::is_cloud_placeholder(&path) {
            let _ = tx.send(BgResult::PreviewReady {
                tab,
                path,
                result: PreviewResult::Error(rust_i18n::t!("preview_cloud_offline").into_owned()),
            });
            return;
        }
        self.load_preview_metadata(tab, path.clone());
        let extension = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default();
        if let Some(cmd) = self.ext_registry.previewer_for(extension) {
            atlas_core::ext::runner::run_preview(&self.rt, tx, cmd, tab, path);
        } else if let Some((extension, missing)) =
            self.ext_registry.missing_preview_tools_for(extension)
        {
            let missing = missing.join(", ");
            let install = self
                .ext_registry
                .missing_preview_tool_install_for(&extension);
            let Some(request) = install else {
                let reason = format!("{extension} needs {missing}");
                let result = PreviewResult::Error(reason);
                let _ = tx.send(BgResult::PreviewReady { tab, path, result });
                return;
            };
            // The icon stands in until the tool is there; the preview then loads again.
            tracing::info!(%extension, %missing, "installing preview tools");
            let tool = request.tool.name.clone();
            self.rt.spawn(async move {
                let result =
                    atlas_core::ext::marketplace::install_tool(request.provider_dir, request.tool)
                        .await
                        .map(|_| ())
                        .map_err(|e| e.to_string());
                let _ = tx.send(BgResult::ExtToolInstalled {
                    tool,
                    tab,
                    path,
                    result,
                });
            });
        } else {
            #[cfg(windows)]
            if atlas_model::preview_cache::is_video_ext(&extension.to_lowercase()) {
                // Explorer's thumbnail cache is near-instant; ffmpeg is the fallback.
                self.rt.spawn(async move {
                    let p = path.clone();
                    let fast = tokio::task::spawn_blocking(move || {
                        let probe_path = p.clone();
                        let probe = std::thread::spawn(move || {
                            atlas_core::fs::preview::video_exif(&probe_path)
                        });
                        let thumb = crate::shell_thumb::shell_thumbnail(&p, 1024);
                        (thumb, probe.join().unwrap_or_default())
                    })
                    .await
                    .ok();
                    if let Some((Some((rgba, width, height)), exif)) = fast {
                        let result = PreviewResult::Image {
                            rgba,
                            width,
                            height,
                            original_width: width,
                            original_height: height,
                            exif,
                        };
                        let _ = tx.send(BgResult::PreviewReady { tab, path, result });
                    } else {
                        atlas_core::fs::preview::load_preview(tab, path, tx).await;
                    }
                });
                return;
            }
            self.rt.spawn(async move {
                atlas_core::fs::preview::load_preview(tab, path, tx).await;
            });
        }
    }

    /// Dates first, at once; what Windows knows of the file follows.
    fn load_preview_metadata(&self, tab: TileId, path: PathBuf) {
        let tx = self.tx.clone();
        self.rt.spawn(async move {
            let mut rows = Vec::new();
            if let Ok(meta) = tokio::fs::metadata(&path).await {
                for (key, time) in [
                    ("inspector_created", meta.created()),
                    ("inspector_modified_label", meta.modified()),
                ] {
                    let written = time.map(crate::ui::humanize::format_date);
                    rows.extend(written.map(|date| (rust_i18n::t!(key).into_owned(), date)));
                }
            }
            let send = |properties| {
                let _ = tx.send(BgResult::PreviewMetadataReady {
                    tab,
                    path: path.clone(),
                    properties,
                });
            };
            send(rows.clone());
            let native = atlas_core::fs::preview::metadata::load(path.clone()).await;
            if !native.is_empty() {
                rows.extend(native);
                send(rows);
            }
        });
    }

    /// Counts and weighs the selected folder in the background; the next selection stops it.
    pub(crate) fn weigh_folder(&mut self, tab: TileId, path: &Path) {
        self.preview_sizing = None;
        let subject = self.preview_subject();
        let folder = subject.as_ref().and_then(Subject::single);
        if !folder.is_some_and(|folder| folder.weighable && folder.path == path) {
            return;
        }
        self.count_folders([path.to_path_buf()]);
        if self.folder_size_cache.contains_key(path) {
            return;
        }
        let op_id = self.state.tab_states.get(&tab).map(|ts| ts.last_nav_op_id);
        let (Some(op_id), folder, tx) = (op_id, path.to_path_buf(), self.tx.clone()) else {
            return;
        };
        let cancel = Arc::new(AtomicBool::new(false));
        self.preview_sizing = Some(StopOnDrop(cancel.clone()));
        self.rt.spawn_blocking(move || {
            atlas_core::fs::folder_sizes::resolve_folder_sizes(
                &[folder],
                &HashSet::new(),
                &cancel,
                |sizes| {
                    let _ = tx.send(BgResult::FolderSizesReady { tab, op_id, sizes });
                },
            );
        });
    }

    fn load_archive_preview_gpui(&mut self, tab: TileId, archive: PathBuf, inner: PathBuf) {
        if self.state.preview.paths.get(&tab) == Some(&inner) {
            return;
        }
        self.preview_sizing = None;
        self.state.preview.paths.insert(tab, inner.clone());
        self.state.preview.multi.remove(&tab);
        let tx = self.tx.clone();
        self.rt.spawn(async move {
            atlas_core::fs::preview::load_archive_preview(tab, archive, inner, tx).await;
        });
    }

    fn load_multi_preview_gpui(&mut self, tab: TileId, key: MultiPreviewKey, paths: Vec<PathBuf>) {
        self.preview_sizing = None;
        self.state.clear_preview(tab);
        self.preview_textures.remove(&tab);
        self.multi_textures.remove(&tab);
        self.state.preview.multi.insert(
            tab,
            MultiPreviewState {
                key: key.clone(),
                paths: paths.clone(),
                images: Vec::with_capacity(paths.len()),
            },
        );
        for (index, path) in paths.into_iter().enumerate() {
            let tx = self.tx.clone();
            let key = key.clone();
            self.rt.spawn(async move {
                atlas_core::fs::preview::load_multi_thumbnail(tab, key, index, path, tx).await;
            });
        }
    }

    /// Path the stored preview result belongs to; during a load this is still
    /// the previous file while `paths` already names the next one.
    pub(crate) fn shown_preview_path(&self, tab: TileId) -> Option<PathBuf> {
        let preview = &self.state.preview;
        preview
            .result_paths
            .get(&tab)
            .or_else(|| preview.paths.get(&tab))
            .cloned()
    }

    /// Texture of the stored result for a longest edge of `shown` pixels.
    pub(crate) fn focused_preview_texture(&mut self, shown: f32) -> Option<Arc<RenderImage>> {
        let tab = self.state.focused_tile;
        let path = self.shown_preview_path(tab)?;
        let (rgba, width, height) = match self.state.preview.results.get(&tab)? {
            PreviewResult::Image {
                rgba,
                width,
                height,
                ..
            }
            | PreviewResult::Pdf {
                rgba,
                width,
                height,
            } => (rgba, *width, *height),
            PreviewResult::Audio {
                cover: Some(cover), ..
            } => (&cover.rgba, cover.width, cover.height),
            _ => return None,
        };
        let step = (width.max(height) as f32 / shown.max(1.0)) as usize;
        let step = step.min(width.min(height)).max(1);
        let cache = self.preview_textures.entry(tab).or_default();
        if cache.0 != path {
            *cache = (path, Vec::new());
        }
        let textures = &mut cache.1;
        if let Some((_, texture)) = textures.iter().find(|(known, _)| *known == step) {
            return Some(texture.clone());
        }
        let texture = if step > 1 {
            let (small, width, height) = averaged(rgba, width, height, step);
            rgba_to_render_image(&small, width, height)?
        } else {
            rgba_to_render_image(rgba, width, height)?
        };
        textures.push((step, texture.clone()));
        self.preview_on_gpu.push(texture.clone());
        Some(texture)
    }

    /// Textures of the pictures standing for several selected items, as they arrive.
    pub(crate) fn focused_multi_textures(&mut self) -> Vec<(PathBuf, Arc<RenderImage>)> {
        let tab = self.state.focused_tile;
        let Some(multi) = self.state.preview.multi.get(&tab) else {
            return Vec::new();
        };
        let textures = self.multi_textures.entry(tab).or_default();
        for (path, image) in &multi.images {
            if textures.iter().any(|(known, _)| known == path) {
                continue;
            }
            if let Some(texture) = rgba_to_render_image(&image.rgba, image.width, image.height) {
                self.preview_on_gpu.push(texture.clone());
                textures.push((path.clone(), texture));
            }
        }
        textures.clone()
    }

    /// The renderer keeps every picture it was given until told otherwise. Whoever has just
    /// drawn a preview calls this: those that nothing holds any more go with the next frame.
    pub(crate) fn release_previews(&mut self, window: &Window) {
        self.release_pictures(false, window);
    }

    /// The same for thumbnails. A pane that is not drawn again may still show some of them.
    pub(crate) fn release_thumbnails(&mut self, window: &Window) {
        let gone = self.thumb_textures.take_gone();
        if !gone.is_empty() {
            self.preview_on_gpu.extend(gone);
            self.release_pictures(true, window);
        }
    }

    fn release_pictures(&mut self, shown: bool, window: &Window) {
        let unused = |texture: &mut Arc<RenderImage>| Arc::strong_count(texture) == 1;
        let done: Vec<_> = self.preview_on_gpu.extract_if(.., unused).collect();
        if !done.is_empty() {
            window.on_next_frame(move |window, cx| {
                for texture in done {
                    cx.drop_image(texture, Some(&mut *window));
                }
                if shown {
                    window.refresh();
                }
            });
        }
    }

    // ── Rendering ────────────────────────────────────────────────────────────

    pub(crate) fn render_inspector(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.sync_active_preview_gpui();
        self.sync_selection_tags();
        let ink = kit::ink(cx);
        let panel = v_flex()
            .id("preview-panel")
            .accessibility_id("preview-panel")
            .role(gpui::Role::Complementary)
            .aria_label(rust_i18n::t!("inspector_title").into_owned())
            .size_full()
            .text_size(rem_px(13.0))
            .text_color(ink.fg);
        let Some(subject) = self.preview_subject() else {
            let empty = div()
                .text_color(ink.muted)
                .child(rust_i18n::t!("inspector_no_selection").into_owned());
            return panel
                .items_center()
                .justify_center()
                .child(empty)
                .into_any_element();
        };
        let locked = subject
            .single()
            .filter(|item| atlas_core::vault::is_private_path(&item.path));
        if let Some(item) = locked {
            return panel
                .child(self.render_locked_vault_preview(item.path.clone(), cx))
                .into_any_element();
        }
        let room = self.inspector_width / self.state.settings.global_zoom - 2.0 * SIDE;
        let hero = self.render_preview_hero(&subject, room, ink, window, cx);
        let facts = subject
            .single()
            .map(|item| self.preview_facts(item))
            .unwrap_or_default();
        let section = |title: &str| {
            let title = rust_i18n::t!(title).into_owned();
            v_flex().child(kit::section_title(title))
        };
        let details = kit::scroll_area("preview-details", window, cx)
            .flex()
            .flex_col()
            .flex_1()
            .px(rem_px(SIDE))
            .pt(rem_px(14.0))
            .pb(rem_px(20.0))
            .gap(rem_px(18.0))
            .child(self.render_preview_title(&subject, ink))
            .when(!facts.is_empty(), |details| {
                details.child(
                    section("inspector_information")
                        .gap(rem_px(2.0))
                        .child(fact_rows(facts, room < NARROW, ink)),
                )
            })
            .children(
                self.render_preview_tags(&subject, ink, cx)
                    .map(|tags| section("inspector_tags").gap(rem_px(8.0)).child(tags)),
            );
        self.release_previews(window);
        panel
            .child(hero)
            .child(details)
            .when(!subject.browsed, |panel| {
                panel.child(self.render_preview_actions(subject.paths, ink, cx))
            })
            .into_any_element()
    }

    /// The preview itself, across the top of the panel.
    fn render_preview_hero(
        &mut self,
        subject: &Subject,
        room: f32,
        ink: Ink,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let instant = self.still();
        let tall = f32::from(window.viewport_size().height) / self.state.settings.global_zoom;
        let highest = (tall * 0.42).max(160.0);
        let icon = if room < NARROW { 96.0 } else { 128.0 };
        let pile = room.min(264.0);
        let shown = room.max(highest) * self.state.settings.global_zoom * window.scale_factor();
        let stage = subject
            .single()
            .map(|item| self.preview_stage("inspector", item, shown, !instant, window, cx));
        let target = match stage.as_ref().map(|stage| &stage.visual) {
            Some(Visual::Picture { natural, .. }) => {
                let (width, height) = thumbnail_size(natural.0, natural.1, room, highest);
                // A small picture floats in the middle; one as wide as the panel starts at
                // its top, level with the card beside it.
                if width < room - 1.0 {
                    height.max(140.0)
                } else {
                    height
                }
            }
            Some(Visual::Page) => (room * 1.25).min(tall * 0.5),
            Some(Visual::Icon) => icon + 32.0,
            None => pile * 0.75,
        };
        // While the next preview loads, the panel keeps the shape it had.
        let shape = window.use_keyed_state("inspector-shape", cx, |_, _| target);
        if stage.as_ref().is_none_or(|stage| stage.settled) {
            shape.update(cx, |shape, _| *shape = target);
        }
        let resting = *shape.read(cx);
        let height = 100.0
            * kit::glide(
                "inspector-hero",
                resting / 100.0,
                kit::PANEL,
                instant || self.inspector_resize.is_some(),
                window,
                cx,
            );
        let mut opacity = 1.0;
        let content = match (stage, subject.single()) {
            (Some(stage), Some(item)) => {
                opacity = stage.opacity;
                match stage.visual {
                    Visual::Picture {
                        texture,
                        natural,
                        sheet,
                    } => {
                        let (width, height) = thumbnail_size(natural.0, natural.1, room, height);
                        let radius = if sheet { 4.0 } else { 10.0 };
                        div()
                            .flex_none()
                            .w(rem_px(width))
                            .h(rem_px(height))
                            .child(art(texture, radius, ink.hairline))
                            .into_any_element()
                    }
                    Visual::Page => self.render_preview_sheet(ink, window, cx),
                    // The name below belongs to the icon: all the room is above it.
                    Visual::Icon => div()
                        .pt(rem_px(32.0))
                        .child(self.preview_icon(item, icon, ink))
                        .into_any_element(),
                }
            }
            _ => self.preview_stack(subject, pile, ink),
        };
        div()
            .flex_none()
            .w_full()
            .h(rem_px(height))
            .px(rem_px(SIDE))
            .flex()
            .items_center()
            .justify_center()
            .opacity(opacity)
            .child(content)
            .into_any_element()
    }

    /// Text and tables on a sheet of paper that fades out at the bottom.
    fn render_preview_sheet(
        &mut self,
        ink: Ink,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut editor = self.preview_editor.take();
        let page = self.preview_page("inspector-page", 12.0, 15.0, &mut editor, window, cx);
        self.preview_editor = editor;
        div()
            .size_full()
            // It reaches into the window's caption, where the pointer would drag the window.
            .block_mouse_except_scroll()
            .rounded(rem_px(10.0))
            .rounded_smoothing_ios()
            .bg(kit::raised_card(cx))
            .border_1()
            .border_color(ink.hairline)
            .shadow(kit::art_shadow())
            .child(page)
            .into_any_element()
    }

    /// Name, kind and size; why there is no picture, when there should be one.
    fn render_preview_title(&self, subject: &Subject, ink: Ink) -> gpui::Div {
        let second = |text: String| {
            div()
                .text_size(rem_px(12.0))
                .line_height(rem_px(17.0))
                .text_color(ink.muted)
                .child(text)
        };
        let subtitle = self.preview_subtitle(subject);
        v_flex()
            .gap(rem_px(2.0))
            .child(
                div()
                    .text_size(rem_px(15.0))
                    .line_height(rem_px(20.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .line_clamp(3)
                    .child(subject.title()),
            )
            .children(Some(subtitle).filter(|text| !text.is_empty()).map(second))
            .children(self.preview_problem().map(second))
    }

    /// Tags every selected item wears, and the button that adds one.
    fn render_preview_tags(
        &self,
        subject: &Subject,
        ink: Ink,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let paths = &subject.paths;
        if paths
            .iter()
            .any(|path| atlas_core::vault::live::is_private(path))
        {
            return None;
        }
        let cache = &self.state.tag_cache;
        let chips: Vec<_> = cache
            .visible_defs(&self.state.profiles.active().name)
            .filter(|tag| {
                paths
                    .iter()
                    .all(|path| cache.tags_of(path).contains(&tag.id))
            })
            .map(|tag| {
                let [r, g, b] = tag.color.map(u32::from);
                let (id, paths) = (tag.id, paths.clone());
                let remove = rust_i18n::t!("inspector_remove_tag", name = tag.name).into_owned();
                let button = SharedString::from(format!("preview-remove-tag-{}", id.0));
                h_flex()
                    .h(rem_px(22.0))
                    .pl(rem_px(8.0))
                    .pr(rem_px(3.0))
                    .gap(rem_px(5.0))
                    .rounded_full()
                    .bg(ink.fill)
                    .child(
                        div()
                            .flex_none()
                            .size(rem_px(8.0))
                            .rounded_full()
                            .bg(gpui::rgb((r << 16) | (g << 8) | b)),
                    )
                    .child(
                        div()
                            .max_w(rem_px(120.0))
                            .truncate()
                            .child(tag.name.clone()),
                    )
                    .child(
                        div()
                            .id(button.clone())
                            .accessibility_id(button)
                            .role(gpui::Role::Button)
                            .aria_label(remove.clone())
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(rem_px(16.0))
                            .rounded_full()
                            .hover(|button| button.bg(ink.pressed))
                            .child(icon(AtlasIcon::X, 9.0, ink.muted))
                            .tooltip(move |window, cx| {
                                Tooltip::new(remove.clone()).build(window, cx)
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let (tag, paths) = (id, paths.clone());
                                this.process_actions([Action::UnassignTagFromFiles { tag, paths }]);
                                cx.notify();
                            })),
                    )
            })
            .collect();
        let label = rust_i18n::t!("inspector_add_tag").into_owned();
        let bare = chips.is_empty();
        let paths = paths.clone();
        // The picker opens from the middle of the button, wherever it was clicked.
        let middle = Rc::new(Cell::new(Point::default()));
        let measured = middle.clone();
        let add = h_flex()
            .id("preview-add-tag")
            .accessibility_id("preview-add-tag")
            .role(gpui::Role::Button)
            .aria_label(label.clone())
            .h(rem_px(22.0))
            .justify_center()
            .gap(rem_px(5.0))
            .rounded_full()
            .bg(ink.fill)
            .hover(|button| button.bg(ink.pressed))
            .text_color(ink.muted)
            .child(icon(AtlasIcon::Plus, 11.0, ink.muted))
            .map(|button| {
                if bare {
                    button.pl(rem_px(7.0)).pr(rem_px(10.0)).child(label)
                } else {
                    button
                        .w(rem_px(22.0))
                        .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
                }
            })
            .on_prepaint_child(move |bounds, _, _| measured.set(bounds.center()))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_tag_picker(middle.get(), paths.clone(), window, cx);
                cx.notify();
            }));
        Some(
            h_flex()
                .flex_wrap()
                .gap(rem_px(6.0))
                .text_size(rem_px(12.0))
                .children(chips)
                .child(add)
                .into_any_element(),
        )
    }

    fn render_preview_actions(
        &self,
        paths: Vec<PathBuf>,
        ink: Ink,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let button = |id: &'static str, glyph: AtlasIcon, label: &'static str| {
            let label = rust_i18n::t!(label).into_owned();
            kit::tool_button(id, glyph, false, true, cx)
                .accessibility_id(id)
                .role(gpui::Role::Button)
                .aria_label(label.clone())
                .flex_1()
                .h(rem_px(46.0))
                .flex_col()
                .gap(rem_px(4.0))
                .text_size(rem_px(11.0))
                .line_height(rem_px(14.0))
                .whitespace_nowrap()
                .text_color(ink.fg.opacity(0.82))
                .child(label)
        };
        let open = button("preview-open", AtlasIcon::ArrowUpRight, "inspector_open");
        let look = button("preview-quick-look", AtlasIcon::Eye, "cmd_quick_look_title");
        let more = button("preview-more", AtlasIcon::DotsThree, "inspector_more");
        let opened = paths.clone();
        h_flex()
            .flex_none()
            .px(rem_px(SIDE - 4.0))
            .pb(rem_px(4.0))
            .gap(rem_px(4.0))
            .child(open.on_click(cx.listener(move |this, _, _, cx| {
                this.process_actions([Action::Open(opened.clone())]);
                cx.notify();
            })))
            .child(look.on_click(cx.listener(|this, _, _, cx| {
                this.process_actions([Action::ToggleQuickLook]);
                cx.notify();
            })))
            .child(
                more.on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    this.open_ctx_menu(paths.clone(), event.position(), window, cx);
                    cx.notify();
                })),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::averaged;

    #[test]
    fn clear_pixels_leave_no_dark_rim_when_a_picture_shrinks() {
        // Two opaque red pixels beside two clear black ones, then a column that is left over.
        let red = [200, 10, 0, 255];
        let clear = [0, 0, 0, 0];
        let rows = [red, clear, red, clear, red, clear].concat();
        let (small, width, height) = averaged(&rows, 3, 2, 2);
        assert_eq!((width, height), (1, 1));
        assert_eq!(small, [200, 10, 0, 127]);
    }
}
