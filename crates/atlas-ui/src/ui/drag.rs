//! Shared file drag-and-drop wiring used by every view's rows/cells.
//!
//! Drags the full selection, through the Windows OLE path on Windows; each view
//! attaches it with [`FileDragSource`].

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::prelude::*;
#[cfg(any(not(windows), test))]
use gpui::ExternalDragPayload;
use gpui::{div, img, point, px, AnyDrag, Context, CursorStyle, Entity, RenderImage, Window};

use crate::app::App;
#[cfg(windows)]
use crate::ui::root::DragNoop;
#[cfg(not(windows))]
use crate::ui::root::DraggedFiles;
use atlas_model::file_entry::FileKind;
use atlas_model::pane::TabId;

/// Edge of the picture of a dragged file, and what each one lying under it adds.
const FACE: f32 = 64.0;
const STEP: f32 = 6.0;
const BADGE: f32 = 20.0;
/// The whole picture: room at the top right for the pile and its badge.
const EDGE: f32 = FACE + 2.0 * STEP + BADGE / 2.0;
/// Where the pointer holds it.
const GRIP: (f32, f32) = (FACE * 0.5, EDGE - FACE * 0.4);

/// What follows the pointer, as in the Finder: the first files, piled, and how many there are.
#[derive(Clone)]
pub(crate) struct DragPicture {
    pub(crate) image: Arc<RenderImage>,
    #[cfg_attr(not(windows), allow(dead_code))]
    scale: f32,
}

impl DragPicture {
    /// `files` are those of `pane`, where they are selected; `held` is the one under the pointer.
    pub(crate) fn new(
        app: &App,
        pane: TabId,
        held: &Path,
        files: &[PathBuf],
        scale: f32,
    ) -> Option<Self> {
        let shown = app.state.tab_states.get(&pane).zip(app.tab_data_for(pane));
        let selected = shown.map_or_else(Vec::new, |(state, tab)| {
            state.selected_entries(&tab.view_mode)
        });
        let below = files.iter().map(PathBuf::as_path);
        let faces: Vec<_> = std::iter::once(held)
            .chain(below.filter(|path| *path != held))
            .take(3)
            .filter_map(|path| {
                // Nothing on the disk tells the folders of an archive or of a cloud account.
                let entry = selected.iter().find(|entry| entry.is_at(path));
                let folder = entry.map_or_else(|| path.is_dir(), |e| e.kind() == FileKind::Dir);
                let file = App::file_icon_ref_for_path(path.to_path_buf(), folder);
                app.file_icon_for_entry(path, &file.kind, file.extension.as_deref())
                    .texture_for_size(FACE)
            })
            .collect();
        let image = pile(&faces, files.len(), scale)?;
        Some(Self { image, scale })
    }

    /// The place of the pointer in it, in device pixels.
    #[cfg(windows)]
    pub(crate) fn grip(&self) -> (i32, i32) {
        let dots = |points: f32| (points * self.scale).round() as i32;
        (dots(GRIP.0), dots(GRIP.1))
    }

    #[cfg(all(test, windows))]
    pub(crate) fn sample() -> Self {
        let image = pile(&[], 2, 1.0).expect("a badge alone");
        Self { image, scale: 1.0 }
    }
}

/// Straight BGRA in device pixels: what GPUI and the Windows shell both take.
fn pile(faces: &[Arc<RenderImage>], count: usize, scale: f32) -> Option<Arc<RenderImage>> {
    use resvg::tiny_skia::{Pixmap, PixmapPaint, Transform};
    use resvg::usvg::{Options, Tree};
    let edge = (EDGE * scale).round() as u32;
    let (mut files, mut sheet) = (Pixmap::new(edge, edge)?, Pixmap::new(edge, edge)?);
    let (solid, still) = (PixmapPaint::default(), Transform::identity());
    for (depth, face) in faces.iter().enumerate().rev() {
        let face = fitted(face, FACE * scale)?;
        let shift = STEP * scale * depth as f32;
        let left = (FACE * scale - face.width() as f32) / 2.0 + shift;
        let bottom = (FACE * scale - face.height() as f32) / 2.0 + shift;
        let top = edge as f32 - bottom - face.height() as f32;
        let (left, top) = (left.round() as i32, top.round() as i32);
        files.draw_pixmap(left, top, face.as_ref(), &solid, still, None);
    }
    // The place they go to shows through.
    let paint = PixmapPaint {
        opacity: 0.85,
        ..solid
    };
    sheet.draw_pixmap(0, 0, files.as_ref(), &paint, still, None);
    if count > 1 {
        let wide = BADGE + 7.0 * count.ilog10() as f32;
        let (left, round, middle) = (EDGE - wide, BADGE / 2.0, EDGE - wide / 2.0);
        let badge = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="{EDGE}" height="{EDGE}">
<rect x="{left}" width="{wide}" height="{BADGE}" rx="{round}" fill="#ff3b30"/>
<text x="{middle}" y="14.4" text-anchor="middle" font-family="Geist" font-size="12.5"
fill="#fff" stroke="#fff" stroke-width=".5">{count}</text></svg>"##
        );
        let mut options = Options::default();
        for font in crate::assets::bundled_fonts() {
            options.fontdb_mut().load_font_data(font.into_owned());
        }
        let badge = Tree::from_str(&badge, &options).ok()?;
        resvg::render(
            &badge,
            Transform::from_scale(scale, scale),
            &mut sheet.as_mut(),
        );
    }
    crate::app::icon_loader::texture_of(sheet)
}

/// A texture as tiny-skia wants it, in a square of `edge`.
fn fitted(face: &RenderImage, edge: f32) -> Option<resvg::tiny_skia::Pixmap> {
    use image::imageops::{resize, FilterType};
    let size = face.size(0);
    let (width, height) = (size.width.0 as u32, size.height.0 as u32);
    let mut art = image::RgbaImage::from_raw(width, height, face.as_bytes(0)?.to_vec())?;
    for px in art.pixels_mut() {
        let [b, g, r, a] = px.0;
        let faded = |v: u8| ((u16::from(v) * u16::from(a) + 127) / 255) as u8;
        px.0 = [faded(r), faded(g), faded(b), a];
    }
    let fit = edge / width.max(height) as f32;
    let fit = |side: u32| ((side as f32 * fit).round() as u32).max(1);
    let (width, height) = (fit(width), fit(height));
    let art = resize(&art, width, height, FilterType::Triangle);
    let size = resvg::tiny_skia::IntSize::from_wh(width, height)?;
    resvg::tiny_skia::Pixmap::from_vec(art.into_raw(), size)
}

/// The picture, for the drags GPUI draws. A marquee starts as a drag of nothing.
pub(crate) struct DragGhost(Option<DragPicture>);

impl DragGhost {
    pub(crate) fn new(picture: Option<DragPicture>, cx: &mut gpui::App) -> Entity<Self> {
        cx.new(|cx| {
            cx.on_release(|ghost: &mut Self, cx| {
                if let Some(picture) = ghost.0.take() {
                    cx.drop_image(picture.image, None);
                }
            })
            .detach();
            Self(picture)
        })
    }

    /// Around `payload`, under the pointer.
    pub(crate) fn drag<T: 'static>(
        payload: T,
        picture: Option<DragPicture>,
        cursor_style: Option<CursorStyle>,
        cx: &mut gpui::App,
    ) -> AnyDrag {
        AnyDrag::new(payload, Self::new(picture, cx))
            .offset(point(px(GRIP.0), px(GRIP.1)))
            .cursor_style(cursor_style)
    }
}

impl Render for DragGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let image = self.0.as_ref().map(|picture| picture.image.clone());
        div().children(image.map(|image| img(image).size(px(EDGE))))
    }
}

/// Active outgoing drag session state used to resolve external (OS) payloads
/// when an Atlas drag leaves the window.
#[derive(Clone, Debug, Default)]
pub(crate) struct ActiveExternalDrag {
    pub(crate) paths: Vec<PathBuf>,
    pub(crate) archive_items: Option<Vec<(PathBuf, PathBuf)>>,
}

/// A drag that carries nothing. On Windows the OLE path draws it, so it is an invisible
/// [`DragNoop`], a type no `on_drop::<DraggedFiles>` handler matches: otherwise gpui's
/// synthetic mouse-up (injected after `DoDragDrop`) would fire a second, native drop and
/// move the file even when OLE was cancelled. Elsewhere gpui paints a [`DragGhost`].
pub(crate) fn empty_any_drag(cx: &mut gpui::App) -> AnyDrag {
    #[cfg(windows)]
    {
        AnyDrag::new(DragNoop, cx.new(|_| DragNoop))
    }
    #[cfg(not(windows))]
    {
        DragGhost::drag(DraggedFiles { paths: Vec::new() }, None, None, cx)
    }
}

pub(crate) fn build_file_any_drag(
    view: &Entity<App>,
    item: Option<(TabId, usize)>,
    anchor: PathBuf,
    cursor_style: Option<CursorStyle>,
    window: &mut Window,
    cx: &mut gpui::App,
) -> AnyDrag {
    let scale = window.scale_factor();
    if !view.update(cx, |app, _| app.prepare_selection_file_drag()) {
        tracing::info!(anchor = %anchor.display(), "dnd file drag blocked by active rubber");
        return empty_any_drag(cx);
    }
    #[cfg(feature = "provider-host")]
    {
        let source = {
            let app = view.read(&*cx);
            let pane = item.map_or(app.state.focused_tile, |(pane, _)| pane);
            match app.tab_data_for(pane).map(|tab| &tab.location) {
                Some(atlas_model::location::Location::Remote { id, .. }) => {
                    Some((pane, id.clone()))
                }
                _ => None,
            }
        };
        if let Some((pane, account)) = source {
            let (payload, picture) = view.update(cx, |app, cx| {
                app.pending_folder_click = None;
                app.state.focused_tile = pane;
                if let Some((_, index)) = item {
                    app.ensure_drag_selection(pane, index);
                }
                let mut paths = app.selected_paths_for_pane(pane);
                if paths.is_empty() || !paths.contains(&anchor) {
                    paths = vec![anchor.clone()];
                }
                app.begin_cloud_drag();
                cx.notify();
                let picture = DragPicture::new(app, pane, &anchor, &paths, scale);
                (
                    crate::ui::root::DraggedCloudFiles { account, paths },
                    picture,
                )
            });
            return DragGhost::drag(payload, picture, cursor_style, cx);
        }
    }
    // Recycle Bin rows carry mangled `$R` payload paths and remote rows carry
    // virtual paths — an OS drag would ship garbage. Block at the source.
    {
        use atlas_model::location::Location;
        let source_pane = item.map(|(pane, _)| pane);
        let blocked_key = {
            let app = view.read(&*cx);
            let pane = source_pane.unwrap_or(app.state.focused_tile);
            match app.tab_data_for(pane).map(|t| &t.location) {
                Some(Location::RecycleBin) => Some("dnd_recycle_drag_blocked"),
                _ => None,
            }
        };
        if let Some(key) = blocked_key {
            view.update(cx, |app, cx| {
                let msg = if key == "dnd_recycle_drag_blocked" {
                    rust_i18n::t!("dnd_recycle_drag_blocked")
                } else {
                    rust_i18n::t!("dnd_remote_drag_blocked")
                };
                app.toast_error(msg.into_owned());
                cx.notify();
            });
            return empty_any_drag(cx);
        }
    }
    view.update(cx, |app, cx| {
        app.pending_folder_click = None;
        if let Some((pane, idx)) = item {
            app.state.focused_tile = pane;
            app.ensure_drag_selection(pane, idx);
        }
        app.begin_drag_hover();
        cx.notify();
    });
    // Full multi-selection at drag-start time for the dragged pane.
    let (paths, archive_items) = {
        let app = view.read(&*cx);
        let mut arc = if let Some((pane, _)) = item {
            app.state.selected_archive_items_for_pane(pane)
        } else {
            app.state.selected_archive_items()
        };
        // Fallback: single-entry archive drag when the selection set is empty.
        if let Some(ref mut items) = arc {
            if items.is_empty() {
                let archive = if let Some((pane, _)) = item {
                    app.tab_data_for(pane)
                } else {
                    app.state.active_tab_data()
                }
                .and_then(|t| t.location.as_archive().map(|(a, _)| a.to_path_buf()));
                if let Some(archive) = archive {
                    items.push((archive, anchor.clone()));
                }
            }
        }
        // Archive tabs: entry paths are virtual (nothing on disk) — passing
        // them as real paths would raise one "path does not exist" error per
        // selected item. The extraction drag rides on `arc` alone.
        let p = if arc.is_some() {
            Vec::new()
        } else {
            let p = if let Some((pane, _)) = item {
                app.selected_paths_for_pane(pane)
            } else {
                app.state.selected_paths()
            };
            if p.is_empty() || !p.contains(&anchor) {
                vec![anchor.clone()]
            } else {
                p
            }
        };
        (p, arc)
    };
    let picture = {
        let app = view.read(&*cx);
        let pane = item.map_or(app.state.focused_tile, |(pane, _)| pane);
        let inner = archive_items.iter().flatten().map(|(_, inner)| inner);
        let files: Vec<_> = paths.iter().chain(inner).cloned().collect();
        DragPicture::new(app, pane, &anchor, &files, scale)
    };
    // Windows: schedule DoDragDrop via PostMessage so it runs AFTER this closure
    // returns and gpui's App RefCell is no longer borrowed (prevents a
    // "RefCell already borrowed" panic from DoDragDrop's nested message loop).
    #[cfg(windows)]
    {
        tracing::info!(paths = paths.len(), "dnd file drag source triggered");
        view.read(&*cx)
            .trigger_os_drag(paths, archive_items, picture);
        // Invisible zero-size placeholder; OLE shows the picture and a
        // synthetic WM_LBUTTONUP clears gpui's active_drag without firing any
        // on_drop handler (DragNoop has no matching handlers).
        AnyDrag::new(DragNoop, cx.new(|_| DragNoop)).cursor_style(cursor_style)
    }
    #[cfg(not(windows))]
    {
        let ext_view = view.clone();
        let ext_paths = paths.clone();
        view.update(cx, |app, _cx| {
            app.active_external_drag = Some(ActiveExternalDrag {
                paths: paths.clone(),
                archive_items,
            });
        });
        DragGhost::drag(DraggedFiles { paths }, picture, cursor_style, cx).external_payload(
            move |_window, cx| {
                resolve_external_drag_payload(&ext_view, &DraggedFiles { paths: ext_paths }, cx)
            },
        )
    }
}

/// Extension trait on interactive elements to cleanly attach Atlas file drag behavior.
/// Ensures correct selection resolution from the dragging pane, compact mouse offset
/// for the ghost badge, and proper internal payload propagation on Linux/macOS.
pub trait FileDragSource: gpui::StatefulInteractiveElement {
    fn on_file_drag_details(self, view: Entity<App>, pane: TabId) -> Self {
        self.on_drag_alt(move |cursor_offset, cursor_style, window, cx| {
            let item = {
                let app = view.read(&*cx);
                app.details_hit
                    .get(&pane)
                    .and_then(|model| model.hit_entry_at_content_offset(cursor_offset))
                    .and_then(|idx| {
                        app.details_row_selected(pane, idx).then(|| {
                            app.state
                                .tab_states
                                .get(&pane)
                                .and_then(|ts| ts.entries.get(idx))
                                .map(|entry| (idx, entry.path()))
                        })?
                    })
            };

            let Some((idx, anchor)) = item else {
                tracing::debug!("dnd details content drag ignored outside selected row");
                return empty_any_drag(cx);
            };

            build_file_any_drag(&view, Some((pane, idx)), anchor, cursor_style, window, cx)
        })
    }

    fn on_file_drag_grid(self, view: Entity<App>, pane: TabId) -> Self {
        self.on_drag_alt(move |cursor_offset, cursor_style, window, cx| {
            let item = {
                let app = view.read(&*cx);
                app.grid_hit
                    .get(&pane)
                    .and_then(|model| model.hit_entry_at_content_offset(cursor_offset))
                    .and_then(|idx| {
                        app.details_row_selected(pane, idx).then(|| {
                            app.state
                                .tab_states
                                .get(&pane)
                                .and_then(|ts| ts.entries.get(idx))
                                .map(|entry| (idx, entry.path()))
                        })?
                    })
            };

            let Some((idx, anchor)) = item else {
                tracing::debug!("dnd grid content drag ignored outside selected cell");
                return empty_any_drag(cx);
            };

            build_file_any_drag(&view, Some((pane, idx)), anchor, cursor_style, window, cx)
        })
    }

    fn on_file_drag_list(self, view: Entity<App>, pane: TabId) -> Self {
        self.on_drag_alt(move |cursor_offset, cursor_style, window, cx| {
            let item = {
                let app = view.read(&*cx);
                app.list_hit
                    .get(&pane)
                    .and_then(|model| model.hit_entry_at_content_offset(cursor_offset))
                    .and_then(|idx| {
                        app.details_row_selected(pane, idx).then(|| {
                            app.state
                                .tab_states
                                .get(&pane)
                                .and_then(|ts| ts.entries.get(idx))
                                .map(|entry| (idx, entry.path()))
                        })?
                    })
            };

            let Some((idx, anchor)) = item else {
                tracing::debug!("dnd list content drag ignored outside selected cell");
                return empty_any_drag(cx);
            };

            build_file_any_drag(&view, Some((pane, idx)), anchor, cursor_style, window, cx)
        })
    }
}

impl<E: gpui::StatefulInteractiveElement> FileDragSource for E {}

/// Staging directory for extracting virtual archive items for external OS DnD:
/// `$XDG_CACHE_HOME/atlas/dnd_staging` (falling back to `~/.cache/atlas/dnd_staging` or `$TMP/atlas/dnd_staging`).
pub(crate) fn dnd_staging_dir() -> PathBuf {
    if let Some(portable) = atlas_core::util::config::portable_root() {
        return portable.join("cache").join("dnd_staging");
    }
    let base = std::env::var_os("XDG_CACHE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs::cache_dir().unwrap_or_else(std::env::temp_dir));
    base.join("atlas").join("dnd_staging")
}

/// Extracts virtual archive entries into a local temporary staging directory
/// so that external applications can read the real files on disk.
/// Returns a list of `(dest_path, is_dir)`.
pub(crate) fn extract_archive_items_to_staging(
    items: &[(PathBuf, PathBuf)],
) -> Vec<(PathBuf, bool)> {
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let session_dir = dnd_staging_dir().join(format!("drag_{}_{}", std::process::id(), timestamp));
    #[allow(clippy::disallowed_methods)]
    if let Err(e) = std::fs::create_dir_all(&session_dir) {
        tracing::warn!(
            "Failed to create dnd staging dir {}: {e}",
            session_dir.display()
        );
        return Vec::new();
    }

    let mut by_archive: std::collections::HashMap<&Path, Vec<&Path>> =
        std::collections::HashMap::new();
    for (archive, inner) in items {
        by_archive
            .entry(archive.as_path())
            .or_default()
            .push(inner.as_path());
    }

    let mut extracted = Vec::new();
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut errors = Vec::new();

    for (archive_path, inners) in by_archive {
        let Some(provider) = atlas_core::fs::archive::open(archive_path) else {
            tracing::warn!(archive = %archive_path.display(), "Failed to open archive for external drag extraction");
            continue;
        };
        for inner in inners {
            let name = inner
                .file_name()
                .unwrap_or_else(|| std::ffi::OsStr::new("extracted"));
            let dest = session_dir.join(name);
            crate::app::fs_sync::extract_entry_recursive(
                provider.as_ref(),
                inner,
                &dest,
                &cancel,
                &mut errors,
            );
            if dest.exists() {
                let is_dir = dest.is_dir();
                extracted.push((dest, is_dir));
            }
        }
    }
    if !errors.is_empty() {
        tracing::warn!(?errors, "Errors extracting archive items for external drag");
    }
    extracted
}

/// Resolves the [`ExternalDragPayload`] to hand to the platform (Wayland / macOS)
/// when an Atlas drag leaves the window.
#[cfg(not(windows))]
pub(crate) fn resolve_external_drag_payload(
    view: &Entity<App>,
    drag_view: &DraggedFiles,
    cx: &mut gpui::App,
) -> Option<ExternalDragPayload> {
    let (paths, archive_items) = {
        let app = view.read(&*cx);
        if let Some(active) = app.active_external_drag.as_ref() {
            (active.paths.clone(), active.archive_items.clone())
        } else if !drag_view.paths.is_empty() {
            (drag_view.paths.clone(), app.state.selected_archive_items())
        } else {
            (
                app.state.selected_paths(),
                app.state.selected_archive_items(),
            )
        }
    };

    let mut entries = Vec::new();

    for p in paths {
        let p = if p.is_absolute() {
            p
        } else if let Ok(abs) = p.canonicalize() {
            abs
        } else {
            p
        };
        if p.exists() {
            let is_dir = p.is_dir();
            entries.push((p, is_dir));
        }
    }

    if let Some(items) = archive_items {
        if !items.is_empty() {
            let extracted = extract_archive_items_to_staging(&items);
            entries.extend(extracted);
        }
    }

    let mut seen = std::collections::HashSet::new();
    entries.retain(|(p, _)| seen.insert(p.clone()));

    if entries.is_empty() {
        tracing::debug!("dnd external drag payload empty: no valid paths or archive items");
        return None;
    }

    tracing::info!(
        count = entries.len(),
        "dnd external drag payload resolved for OS drag"
    );
    Some(ExternalDragPayload::Files(gpui::FileDragPaths::new(
        entries,
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::FileDragPaths;

    #[test]
    fn a_pile_says_how_many_it_holds() {
        // Straight BGRA, as every texture.
        let blue = image::RgbaImage::from_pixel(64, 32, image::Rgba([255, 0, 0, 255]));
        let face = Arc::new(RenderImage::new(vec![image::Frame::new(blue)]));
        let at = |image: &RenderImage, x: f32, y: f32| {
            let side = image.size(0).width.0 as usize;
            let i = ((y * 2.0) as usize * side + (x * 2.0) as usize) * 4;
            image.as_bytes(0).unwrap()[i..i + 4].to_vec()
        };
        let badge = (EDGE - 3.0, BADGE / 2.0);

        let one = pile(std::slice::from_ref(&face), 1, 2.0).unwrap();
        assert_eq!(one.size(0).width.0, (EDGE * 2.0) as i32);
        let held = at(&one, GRIP.0, EDGE - FACE / 2.0);
        assert_eq!(held[..3], [255, 0, 0]);
        assert!((200..255).contains(&held[3]), "see-through: {}", held[3]);
        assert_eq!(at(&one, badge.0, badge.1)[3], 0);

        let many = pile(&[face.clone(), face.clone(), face], 12, 2.0).unwrap();
        assert_eq!(at(&many, badge.0, badge.1), [0x30, 0x3b, 0xff, 255]);
    }

    #[test]
    fn test_dnd_staging_dir_resolution() {
        let staging = dnd_staging_dir();
        assert!(staging.ends_with(Path::new("atlas").join("dnd_staging")));
    }

    #[test]
    fn test_extract_archive_items_empty() {
        let extracted = extract_archive_items_to_staging(&[]);
        assert!(extracted.is_empty());
    }

    #[test]
    fn test_extract_archive_items_nonexistent_archive() {
        let items = vec![(
            PathBuf::from("/nonexistent/atlas_dummy_archive.zip"),
            PathBuf::from("test.txt"),
        )];
        let extracted = extract_archive_items_to_staging(&items);
        assert!(extracted.is_empty());
    }

    #[test]
    fn test_file_drag_paths_entries() {
        let entries = vec![
            (PathBuf::from("/tmp/atlas_test_file.txt"), false),
            (PathBuf::from("/tmp/atlas_test_dir"), true),
        ];
        let file_drag_paths = FileDragPaths::new(entries.clone());
        assert_eq!(file_drag_paths.entries(), &entries[..]);
    }

    #[test]
    fn test_staging_with_real_files_and_filtering() {
        let tmp = std::env::temp_dir().join(format!("atlas_dnd_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&tmp);
        let file_path = tmp.join("test_file.txt");
        let dir_path = tmp.join("test_dir");
        let nonexistent = tmp.join("nonexistent.txt");

        std::fs::write(&file_path, b"test").unwrap();
        let _ = std::fs::create_dir_all(&dir_path);

        let input_paths = vec![
            file_path.clone(),
            nonexistent,
            dir_path.clone(),
            file_path.clone(), // duplicate
        ];

        let mut entries = Vec::new();
        for p in input_paths {
            if p.exists() {
                let is_dir = p.is_dir();
                entries.push((p, is_dir));
            }
        }
        let mut seen = std::collections::HashSet::new();
        entries.retain(|(p, _)| seen.insert(p.clone()));

        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0], (file_path.clone(), false));
        assert_eq!(entries[1], (dir_path.clone(), true));

        let payload = ExternalDragPayload::Files(FileDragPaths::new(entries));
        let ExternalDragPayload::Files(paths) = payload;
        assert_eq!(paths.entries().len(), 2);
        assert_eq!(paths.entries()[0], (file_path, false));
        assert_eq!(paths.entries()[1], (dir_path, true));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
