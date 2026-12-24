//! The converter sheet: the files, what they can become, then how it went.
//! Reduced, it is a pill at the bottom right of the window.

use super::{family, Choice, Family, Mode, Phase, RingAction, Session};
use crate::app::App;
use crate::ui::humanize::format_size;
use crate::ui::icons::{icon, AtlasIcon};
use crate::ui::loading_spinner::loading_spinner;
use crate::ui::{kit, rem_px};
use atlas_core::convert::actions::Action;
use atlas_core::convert::{Backend, ConversionOption, Outcome, Report, Tool, Tools};
use atlas_core::ext::tool_package::Progress;
use atlas_model::file_entry::FileKind;
use gpui::prelude::*;
use gpui::ColorExt as _;
use gpui::{
    deferred, div, px, AnyElement, ClickEvent, Context, Div, Entity, KeyDownEvent, MouseButton,
    NavigationDirection, SharedString, WeakEntity, Window,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Sizable as _};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::Ordering;

const WIDTH: f32 = 540.0;
/// Format tiles on one line.
const COLUMNS: usize = 6;
/// Files listed before the list scrolls.
const FILE_ROWS: usize = 7;

pub(super) fn text(key: &str) -> String {
    rust_i18n::t!(key).into_owned()
}

/// "1 fichier créé", "3 fichiers créés".
fn created_text(count: usize) -> String {
    match count {
        0 => text("convert_done_none"),
        1 => text("convert_done_one"),
        _ => rust_i18n::t!("convert_done_other", count = count).into_owned(),
    }
}

/// What a toast says when nobody is looking at the sheet.
pub(super) fn ready_text(report: &Report) -> String {
    match report.outputs().as_slice() {
        [output] => rust_i18n::t!("convert_ready", name = file_name(output)).into_owned(),
        outputs => created_text(outputs.len()),
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

/// The pages of a document come in a folder; everything else that is created has an extension.
fn is_folder(output: &Path) -> bool {
    output.extension().is_none()
}

/// An action that a file did not need is no failure, though the engine reports both alike.
// ponytail: told by the words of `convert::actions`; give the engine typed errors if more come.
fn needless(error: &str) -> Option<&'static str> {
    if error.starts_with("Already optimized") {
        Some("convert_kept_light")
    } else if error.starts_with("Already ") {
        Some("convert_kept_small")
    } else {
        None
    }
}

/// Why a file was left as it is. Real failures keep the words of the engine or the system.
fn reason(error: &str) -> String {
    needless(error).map_or_else(|| crate::ui::humanize::reason(error).to_string(), text)
}

/// How many files gave nothing, and whether something really went wrong with them.
fn missed(report: &Report) -> (String, bool) {
    let errors = report.outcomes.iter().filter_map(|outcome| match outcome {
        Outcome::Failed { error, .. } => Some(error),
        _ => None,
    });
    let (kept, wrong): (Vec<_>, Vec<_>) = errors.partition(|error| needless(error).is_some());
    let failed = !wrong.is_empty();
    let count = if failed { wrong.len() } else { kept.len() };
    let sentence = match (failed, count) {
        (true, 1) => text("convert_failed_one"),
        (true, _) => rust_i18n::t!("convert_failed_other", count = count).into_owned(),
        (false, 1) => text("convert_needless_one"),
        (false, _) => rust_i18n::t!("convert_needless_other", count = count).into_owned(),
    };
    (sentence, failed)
}

/// "PNG, JPG" for a selection, each kind once.
fn kinds(paths: &[PathBuf]) -> String {
    let mut kinds: Vec<String> = Vec::new();
    for path in paths {
        let kind = path
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_uppercase();
        if !kind.is_empty() && !kinds.contains(&kind) {
            kinds.push(kind);
        }
    }
    if kinds.len() > 3 {
        kinds.truncate(3);
        kinds.push("…".into());
    }
    kinds.join(", ")
}

fn action_title(action: &RingAction) -> String {
    match action {
        RingAction::Native(action) => text(match action {
            Action::Resize => "ring_action_resize",
            Action::RotateRight => "ring_action_rotate_right",
            Action::RotateLeft => "ring_action_rotate_left",
            Action::StripMetadata => "ring_action_strip",
            Action::Compress => "ring_action_compress",
            Action::CompressPdf => "ring_action_compress_pdf",
        }),
        RingAction::Extension { title, .. } => title.trim_end_matches('…').to_string(),
    }
}

fn action_text(action: &RingAction) -> String {
    match action {
        RingAction::Native(action) => text(match action {
            Action::Resize => "ring_desc_resize",
            Action::RotateRight | Action::RotateLeft => "ring_desc_rotate",
            Action::StripMetadata => "ring_desc_strip",
            Action::Compress => "ring_desc_compress",
            Action::CompressPdf => "ring_desc_compress_pdf",
        }),
        RingAction::Extension { extension, .. } => {
            rust_i18n::t!("ring_desc_extension", extension = extension).into_owned()
        }
    }
}

fn action_glyph(action: &RingAction) -> AtlasIcon {
    match action {
        RingAction::Native(Action::Resize) => AtlasIcon::ArrowsLeftRight,
        RingAction::Native(Action::RotateRight) => AtlasIcon::ArrowClockwise,
        RingAction::Native(Action::RotateLeft) => AtlasIcon::ArrowCounterClockwise,
        RingAction::Native(Action::StripMetadata) => AtlasIcon::Tag,
        RingAction::Native(Action::Compress | Action::CompressPdf) => AtlasIcon::Leaf,
        RingAction::Extension { .. } => AtlasIcon::PuzzlePiece,
    }
}

fn family_title(family: Family) -> String {
    text(match family {
        Family::Images => "convert_family_images",
        Family::Documents => "convert_family_documents",
        Family::Data => "convert_family_data",
        Family::Audio => "convert_family_audio",
        Family::Video => "convert_family_video",
        Family::Subtitles => "convert_family_subtitles",
        Family::Archives => "convert_family_archives",
    })
}

/// Runs of formats of one family: family and length.
fn families(options: &[ConversionOption]) -> Vec<(Family, usize)> {
    let mut runs: Vec<(Family, usize)> = Vec::new();
    for option in options {
        let family = family(option.target.extension);
        match runs.last_mut() {
            Some((last, len)) if *last == family => *len += 1,
            _ => runs.push((family, 1)),
        }
    }
    runs
}

/// Where an arrow up or down lands among blocks of tiles, `COLUMNS` to a line.
fn tile_above_or_below(blocks: &[usize], current: usize, down: bool) -> usize {
    let mut lines = Vec::new();
    let mut first = 0;
    for len in blocks {
        for start in (first..first + len).step_by(COLUMNS) {
            lines.push(start..(start + COLUMNS).min(first + len));
        }
        first += len;
    }
    let Some(line) = lines.iter().position(|line| line.contains(&current)) else {
        return current;
    };
    let target = if down { line + 1 } else { line.wrapping_sub(1) };
    let Some(target) = lines.get(target) else {
        return current;
    };
    (target.start + current - lines[line].start).min(target.end - 1)
}

/// What the chosen route does with the settings, and the caveat worth reading.
pub(super) struct RouteInfo {
    backend: Option<Backend>,
    pub(super) quality: bool,
    pub(super) edge: bool,
    note: Option<&'static str>,
}

pub(super) fn route_info(source: &Path, option: &ConversionOption, tools: &Tools) -> RouteInfo {
    let backend = atlas_core::convert::route(source, option.target, tools);
    let dst = option.target.extension;
    let quality = match backend {
        Some(Backend::Image | Backend::Vector | Backend::PdfPages) => dst == "jpg",
        Some(Backend::External(Tool::Magick)) => {
            matches!(dst, "jpg" | "webp" | "avif" | "heic" | "jxl")
        }
        Some(Backend::SystemAudio) => matches!(dst, "mp3" | "aac" | "m4a"),
        Some(
            Backend::SystemVideo | Backend::External(Tool::Ffmpeg) | Backend::External(Tool::Opus),
        ) => true,
        _ => false,
    };
    let edge = matches!(
        backend,
        Some(
            Backend::Image
                | Backend::Vector
                | Backend::PdfPages
                | Backend::SystemVideo
                | Backend::External(Tool::Magick)
        )
    );
    let note = match backend {
        Some(Backend::PdfPages) => Some("convert_all_pages_note"),
        Some(Backend::SystemPdfText) => Some("convert_pdf_ocr_note"),
        Some(Backend::External(Tool::PdfText)) => Some("convert_pdf_text_note"),
        Some(Backend::OfficePackage) => Some("convert_word_package_note"),
        Some(Backend::Sheet) => Some("convert_first_sheet"),
        Some(Backend::Data) => Some("convert_data_note"),
        Some(Backend::Subtitles) if matches!(dst, "lrc" | "smi") => {
            Some("convert_subtitle_linear_note")
        }
        Some(Backend::Subtitles) => Some("convert_subtitle_note"),
        Some(Backend::Contacts) => Some("convert_contacts_note"),
        Some(Backend::Book) => Some("convert_book_note"),
        Some(Backend::Pcm) => Some("convert_pcm_note"),
        Some(Backend::Flac) => Some("convert_flac_note"),
        Some(Backend::SystemAudio) => Some("convert_windows_audio_note"),
        Some(Backend::SystemVideo) => Some("convert_windows_video_note"),
        Some(Backend::External(Tool::Opus)) => Some("convert_opus_note"),
        Some(Backend::Text) => Some("convert_doc_text_note"),
        Some(Backend::Vector) if dst == "pdf" => Some("convert_svg_pdf_note"),
        Some(Backend::Image | Backend::Vector | Backend::External(Tool::Magick))
            if dst == "jpg" =>
        {
            Some("convert_jpeg_note")
        }
        Some(Backend::Image) if dst == "webp" => Some("convert_webp_note"),
        _ => None,
    };
    RouteInfo {
        backend,
        quality,
        edge,
        note,
    }
}

/// Own view of the sheet: its springs and spinners redraw it alone, never `App` and the
/// file panes that observe it (see `palette_host`).
pub(crate) struct ConverterHost {
    app: WeakEntity<App>,
    is_rendering: bool,
}

impl ConverterHost {
    fn new(app: &Entity<App>, cx: &mut Context<Self>) -> Self {
        cx.observe(app, |this: &mut Self, _, cx| {
            if !this.is_rendering {
                cx.notify();
            }
        })
        .detach();
        Self {
            app: app.downgrade(),
            is_rendering: false,
        }
    }
}

impl Render for ConverterHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.is_rendering = true;
        let sheet = self
            .app
            .update(cx, |app, cx| app.render_converter(window, cx))
            .unwrap_or_else(|_| div().into_any_element());
        self.is_rendering = false;
        sheet
    }
}

/// What a control of the sheet does: change the session, then redraw the sheet alone.
fn pick(
    cx: &Context<App>,
    change: impl Fn(&mut App, usize) + 'static,
) -> Rc<dyn Fn(usize, &mut Window, &mut gpui::App)> {
    let app = cx.weak_entity();
    Rc::new(move |index, _, cx| {
        let _ = app.update(cx, |app, cx| {
            change(app, index);
            app.redraw_converter(cx);
        });
    })
}

fn click(
    cx: &Context<App>,
    change: impl Fn(&mut App) + 'static,
) -> impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static {
    let change = pick(cx, move |app, _| change(app));
    move |_, window, cx| change(0, window, cx)
}

/// Opens a page in the browser.
fn open_page(app: &App, url: String) {
    app.rt.spawn_blocking(move || {
        let _ = open::that(url);
    });
}

impl App {
    pub(crate) fn converter_layer(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let app = cx.entity();
        self.request_converter_faces(0..3);
        let session = self.converter.as_mut()?;
        let host = session
            .host
            .get_or_insert_with(|| cx.new(|cx| ConverterHost::new(&app, cx)));
        Some(host.clone().into_any_element())
    }

    fn redraw_converter(&self, cx: &mut Context<Self>) {
        match self.converter.as_ref().and_then(|s| s.host.as_ref()) {
            Some(host) => host.update(cx, |_, cx| cx.notify()),
            // Closed: toasts and panes may have changed with it.
            None => cx.notify(),
        }
    }

    /// Alt+Left / mouse Back: one step back in the flow (results, choices, closed).
    pub(crate) fn converter_back(&mut self) {
        let Some(session) = self.converter.as_mut() else {
            return;
        };
        match session.phase {
            Phase::Finished(_) => session.phase = Phase::Choosing,
            Phase::Running { .. } => {}
            _ => self.dismiss_converter(),
        }
    }

    pub(crate) fn handle_converter_key(&mut self, event: &KeyDownEvent) -> bool {
        let Some(session) = self.converter.as_mut().filter(|s| s.visible()) else {
            return false;
        };
        let choosing = matches!(session.phase, Phase::Choosing);
        let finished = matches!(session.phase, Phase::Finished(_));
        let (count, mode) = (session.len(), session.mode);
        let last = count.saturating_sub(1);
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        let plain = !modifiers.alt && !modifiers.control && !modifiers.platform;
        let current = session.selected.min(last);
        let choices = session.choices();
        let stop = session.stop.min(choices.len());
        match key {
            "escape" => self.dismiss_converter(),
            "left" if modifiers.alt => self.converter_back(),
            "enter" if choosing && count == 0 => self.zip_instead(),
            // Alt+Right / mouse Forward: advance, i.e. convert with what is selected.
            "enter" | "right" if choosing && (key == "enter" || modifiers.alt) => {
                self.start_conversion();
            }
            "enter" if finished => self.converter = None,
            "i" if choosing && modifiers.alt => self.activate_selected_conversion_engine(),
            "m" if choosing && plain => self.set_converter_mode(match mode {
                Mode::Convert => Mode::Actions,
                Mode::Actions => Mode::Convert,
            }),
            _ if !choosing || count == 0 => {}
            "tab" => {
                let step = if modifiers.shift { choices.len() } else { 1 };
                session.stop = (stop + step) % (choices.len() + 1);
            }
            // On a line under the tiles, up and down leave it; left and right change it.
            "up" if stop > 0 => session.stop = stop - 1,
            "down" if stop > 0 => session.stop = (stop + 1).min(choices.len()),
            "left" | "right" | "space" if stop > 0 => {
                let choice = choices[stop - 1];
                let (values, used) = choice.values(&session.settings, &session.action_settings);
                match key {
                    "left" => session.change(choice, used.saturating_sub(1)),
                    "right" if used + 1 < values.len() => session.change(choice, used + 1),
                    "space" if choice == Choice::Folder => self.choose_conversion_directory(),
                    _ => {}
                }
            }
            "left" => session.selected = current.saturating_sub(1),
            "right" => session.selected = (current + 1).min(last),
            "up" | "pageup" | "down" | "pagedown" => {
                let blocks: Vec<usize> = match mode {
                    Mode::Convert => families(&session.catalog).iter().map(|run| run.1).collect(),
                    Mode::Actions => vec![1; count],
                };
                let down = matches!(key, "down" | "pagedown");
                session.choose(tile_above_or_below(&blocks, current, down));
                // Under the last tiles come the lines of what is selected.
                if key == "down" && session.selected == current {
                    session.stop = choices.len().min(1);
                }
            }
            "home" => session.choose(0),
            "end" => session.choose(last),
            digit => {
                if let Some(index) = digit.parse::<usize>().ok().and_then(|n| n.checked_sub(1)) {
                    if plain && index < count {
                        session.choose(index);
                    }
                }
            }
        }
        true
    }

    fn render_converter(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let instant = self.still();
        let focus = self.overlay_focus(cx);
        let Some(session) = self.converter.as_ref() else {
            return div().into_any_element();
        };
        if session.minimized {
            return self.converter_pill(session, instant, window, cx);
        }
        let (body, buttons) = match &session.phase {
            Phase::Discovering | Phase::Choosing => {
                self.converter_choice(session, instant, window, cx)
            }
            Phase::Running { .. } => self.converter_running(session, instant, window, cx),
            Phase::Finished(report) => self.converter_finished(session, report, cx),
        };
        let body = body.map(|body| {
            v_flex()
                .relative()
                .min_h(px(0.0))
                .child(
                    div()
                        .id("converter-body")
                        .min_h(px(0.0))
                        .overflow_y_scroll()
                        .overflow_fade(kit::soft_ends(&session.scroll))
                        .track_scroll(&session.scroll)
                        .child(body),
                )
                .vertical_scrollbar(&session.scroll)
        });
        let panel = kit::dialog("converter", WIDTH, instant, window, cx)
            .gap(rem_px(16.0))
            .key_context(crate::input::shortcuts::OWN_TAB)
            .track_focus(&focus)
            .accessibility_id("converter")
            .role(gpui::Role::Dialog)
            .aria_label(text("convert_title"))
            .capture_key_down(cx.listener(|app, event, _, cx| {
                if app.handle_converter_key(event) {
                    cx.stop_propagation();
                    app.redraw_converter(cx);
                }
            }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|app, _, _, cx| {
                    app.converter_back();
                    app.redraw_converter(cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                cx.listener(|app, _, _, cx| {
                    app.start_conversion();
                    app.redraw_converter(cx);
                }),
            )
            .child(self.converter_header(session, instant, window, cx))
            .children(body)
            .child(buttons);
        self.overlay_scrim_custom(
            "converter-scrim",
            cx.entity(),
            Self::dismiss_converter,
            focus,
            panel.into_any_element(),
            cx,
        )
    }

    /// Asks for the thumbnails of these files; what is known or on its way is left alone. The
    /// grid only asks for those in its own view, and what was just created has none yet.
    fn request_converter_faces(&mut self, files: Range<usize>) {
        let Some(session) = self.converter.as_ref().filter(|session| session.visible()) else {
            return;
        };
        let faces: Vec<PathBuf> = files
            .filter_map(|index| session.file(index))
            .filter(|path| path.extension().is_some() && !self.thumb_textures.contains_key(*path))
            .cloned()
            .collect();
        if faces.is_empty() {
            return;
        }
        if let Ok(mut wanted) = self.thumb_wanted.lock() {
            wanted.extend(faces.iter().cloned());
        }
        for path in &faces {
            let extension = path.extension().unwrap_or_default().to_string_lossy();
            if atlas_model::preview_cache::is_image_ext(&extension.to_ascii_lowercase()) {
                self.request_thumbnail(path);
            } else {
                #[cfg(target_os = "windows")]
                self.request_shell_thumbnail(path);
            }
        }
    }

    /// Icon of a file, or of the first three of a selection, one behind the other.
    fn converter_art(&self, paths: &[PathBuf], stats: &[(bool, u64)], cx: &gpui::App) -> Div {
        const SIZE: f32 = 44.0;
        const STEP: f32 = 7.0;
        let shown = paths.len().clamp(1, 3);
        let ink = kit::ink(cx);
        div()
            .relative()
            .flex_none()
            // Document art has margins of its own; pictures fill their square.
            .when(
                paths
                    .first()
                    .is_some_and(|path| self.grid_thumbnail(path).is_none()),
                |art| art.mx(rem_px(-6.0)),
            )
            .w(rem_px(SIZE + STEP * (shown - 1) as f32))
            .h(rem_px(SIZE))
            .children(
                paths
                    .iter()
                    .take(shown)
                    .enumerate()
                    .rev()
                    .map(|(index, path)| {
                        let depth = index as f32;
                        let size = SIZE - 6.0 * depth;
                        let folder = stats.get(index).is_some_and(|stat| stat.0);
                        let face = match self.grid_thumbnail(path) {
                            // Like prints in a pile. The hairline parts white pages from the sheet.
                            Some(picture) => div()
                                .relative()
                                .size(rem_px(size))
                                .child(
                                    gpui::img(picture)
                                        .size_full()
                                        .object_fit(gpui::ObjectFit::Cover)
                                        .rounded(rem_px(8.0)),
                                )
                                .child(
                                    div()
                                        .absolute()
                                        .inset_0()
                                        .rounded(rem_px(8.0))
                                        .border_1()
                                        .border_color(ink.hairline),
                                )
                                .into_any_element(),
                            None => self.converter_icon(path, folder, size, ink.fg),
                        };
                        div()
                            .absolute()
                            .left(rem_px(depth * (STEP + 6.0)))
                            .top(rem_px(3.0 * depth))
                            .opacity(1.0 - 0.15 * depth)
                            .child(face)
                    }),
            )
    }

    fn converter_icon(&self, path: &Path, folder: bool, size: f32, fg: gpui::Hsla) -> AnyElement {
        let extension = path
            .extension()
            .map(|extension| extension.to_string_lossy().to_ascii_lowercase());
        let kind = if folder {
            FileKind::Dir
        } else {
            FileKind::File
        };
        self.file_icon_for_entry(path, &kind, extension.as_deref())
            .element(size, fg)
    }

    fn converter_header(
        &self,
        session: &Session,
        instant: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let sources = &session.sources;
        let ink = kit::ink(cx);
        let mut art = self.converter_art(sources, &session.stats, cx);
        let named = |paths: &[PathBuf]| match paths {
            [path] => file_name(path),
            _ => rust_i18n::t!("convert_files", count = paths.len()).into_owned(),
        };
        let (title, detail) = match &session.phase {
            Phase::Discovering | Phase::Choosing => {
                let bytes: u64 = session.stats.iter().map(|stat| stat.1).sum();
                let mut detail = kinds(sources);
                if bytes > 0 && !session.stats.iter().any(|stat| stat.0) {
                    if !detail.is_empty() {
                        detail.push_str(" · ");
                    }
                    detail.push_str(&format_size(bytes));
                }
                (named(sources), detail)
            }
            Phase::Running {
                done,
                total,
                cancel,
                ..
            } => {
                let title = match session.mode {
                    Mode::Convert => session.catalog.get(session.selected).map(|option| {
                        rust_i18n::t!("convert_running_to", format = option.target.label)
                            .into_owned()
                    }),
                    Mode::Actions => session.actions.get(session.selected).map(action_title),
                };
                let detail = if cancel.load(Ordering::Relaxed) {
                    text("convert_cancelling")
                } else if sources.len() == 1 {
                    file_name(&sources[0])
                } else {
                    rust_i18n::t!("convert_progress", done = done, total = total).into_owned()
                };
                (title.unwrap_or_default(), detail)
            }
            Phase::Finished(report) => {
                let outputs = report.outputs();
                let failed = report.errors().len();
                if !outputs.is_empty() {
                    let stats: Vec<_> = outputs.iter().map(|path| (is_folder(path), 0)).collect();
                    art = self.converter_art(&outputs, &stats, cx);
                }
                let place = match outputs.first().and_then(|output| output.parent()) {
                    Some(folder) if outputs.iter().all(|o| o.parent() == Some(folder)) => {
                        rust_i18n::t!("convert_saved_in", folder = file_name(folder)).into_owned()
                    }
                    Some(_) => text("convert_saved_beside"),
                    None => String::new(),
                };
                let title = match (outputs.as_slice(), failed) {
                    ([], _) if sources.len() == 1 => named(sources),
                    (_, 0) => ready_text(report),
                    _ => created_text(outputs.len()),
                };
                let detail = match report.outcomes.as_slice() {
                    [Outcome::Failed { error, .. }] if needless(error).is_some() => reason(error),
                    [Outcome::Failed { .. }] => text("convert_failed_this"),
                    _ if failed == 0 => place,
                    _ => missed(report).0,
                };
                (title, detail)
            }
        };
        // Both sides have something to offer: let the user pick one.
        let both = matches!(session.phase, Phase::Choosing | Phase::Discovering)
            && !session.catalog.is_empty()
            && !session.actions.is_empty();
        let switch = both.then(|| {
            let segments = ["ring_mode_convert", "ring_mode_actions"].map(|key| kit::Segment {
                icon: None,
                label: text(key).into(),
            });
            let selected = usize::from(session.mode == Mode::Actions);
            let on_select = pick(cx, |app, index| {
                app.set_converter_mode(if index == 0 {
                    Mode::Convert
                } else {
                    Mode::Actions
                });
            });
            let labels = kit::SegmentLabels::Always;
            kit::segmented(
                "converter-mode",
                selected,
                segments.into(),
                labels,
                instant,
                on_select,
                window,
                cx,
            )
        });
        h_flex()
            .flex_none()
            .items_center()
            .gap(rem_px(12.0))
            .child(art)
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap(rem_px(1.0))
                    .child(kit::dialog_title(title).truncate())
                    .when(!detail.is_empty(), |column| {
                        column.child(
                            div()
                                .truncate()
                                .text_size(rem_px(12.0))
                                .line_height(rem_px(16.0))
                                .font_features(kit::figures())
                                .text_color(ink.muted)
                                .child(detail),
                        )
                    }),
            )
            .children(switch)
            .into_any_element()
    }

    /// Formats or actions, the options of the selected one, and the button that starts.
    fn converter_choice(
        &self,
        session: &Session,
        instant: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Option<AnyElement>, AnyElement) {
        let ink = kit::ink(cx);
        let cancel = Button::new("converter-cancel")
            .label(text("overlay_cancel"))
            .tab_stop(false)
            .on_click(click(cx, Self::dismiss_converter));
        let engines = self.converter_engines(session, instant, window, cx);
        let searching = matches!(session.phase, Phase::Discovering);
        if session.len() == 0 {
            let body = if searching {
                h_flex()
                    .h(rem_px(180.0))
                    .items_center()
                    .justify_center()
                    .gap(rem_px(8.0))
                    .text_color(ink.muted)
                    .child(loading_spinner(ink.muted, !instant))
                    .child(text("convert_discovering"))
                    .into_any_element()
            } else {
                v_flex()
                    .gap(rem_px(14.0))
                    .child(
                        v_flex()
                            .gap(rem_px(2.0))
                            .child(kit::section_title(text("convert_no_formats")))
                            .child(kit::dialog_text(text("convert_no_formats_hint"), cx)),
                    )
                    .when(!engines.is_empty(), |body| {
                        body.child(kit::group(engines, cx))
                    })
                    .into_any_element()
            };
            let zip = (!searching).then(|| {
                Button::new("convert-zip")
                    .primary()
                    .label(text("convert_pack_zip"))
                    .tab_stop(false)
                    .on_click(click(cx, Self::zip_instead))
            });
            let buttons = kit::dialog_buttons().children(zip).child(cancel);
            return (Some(body), buttons.into_any_element());
        }

        let (choices, ready) = match session.mode {
            Mode::Convert => (
                format_tiles(session, cx),
                session
                    .catalog
                    .get(session.selected)
                    .is_some_and(ConversionOption::available),
            ),
            Mode::Actions => (action_rows(session, cx), true),
        };
        let (options, note) = converter_options(session, instant, window, cx);
        let body = v_flex()
            .gap(rem_px(16.0))
            .child(choices)
            .when(!options.is_empty(), |body| {
                body.child(
                    v_flex()
                        .gap(rem_px(8.0))
                        .child(kit::group(options, cx))
                        .children(note.map(|note| {
                            div()
                                .px(rem_px(12.0))
                                .text_size(rem_px(12.0))
                                .line_height(rem_px(16.0))
                                .text_color(ink.muted)
                                .child(text(note))
                        })),
                )
            })
            .when(!engines.is_empty(), |body| {
                body.child(kit::group(engines, cx))
            });
        let count = session.sources.len();
        let label = match (session.mode, count) {
            (Mode::Convert, 1) => text("convert_apply"),
            (Mode::Convert, _) => rust_i18n::t!("convert_apply_many", count = count).into_owned(),
            (Mode::Actions, 1) => text("ring_apply"),
            (Mode::Actions, _) => rust_i18n::t!("ring_apply_many", count = count).into_owned(),
        };
        let start = Button::new("converter-start")
            .primary()
            .label(label)
            .disabled(!ready || searching)
            .tab_stop(false)
            .on_click(click(cx, Self::start_conversion));
        let buttons = kit::dialog_buttons().child(start).child(cancel);
        (Some(body.into_any_element()), buttons.into_any_element())
    }

    /// Engines this selection could use: to install, to enable, or being installed.
    fn converter_engines(
        &self,
        session: &Session,
        instant: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let muted = cx.theme().muted_foreground;
        let danger = cx.theme().danger;
        let small =
            |id: SharedString, label: String| Button::new(id).label(label).small().tab_stop(false);
        let row = |title: String, detail: Option<String>, controls: Vec<AnyElement>| {
            h_flex()
                .px(rem_px(12.0))
                .py(rem_px(8.0))
                .gap(rem_px(8.0))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w(px(0.0))
                        .child(title)
                        .children(detail.map(|detail| {
                            div()
                                .text_size(rem_px(12.0))
                                .line_height(rem_px(16.0))
                                .font_features(kit::figures())
                                .text_color(muted)
                                .child(detail)
                        })),
                )
                .children(controls)
                .into_any_element()
        };
        let mut rows = Vec::new();
        if let Some(package) = &session.package {
            let name = package.tool.name();
            let cancelling = package.cancel.load(Ordering::Relaxed);
            let (amount, fraction) = match package.progress {
                Progress::Download { bytes, total } => (
                    Some(total.map_or_else(
                        || format_size(bytes),
                        |total| {
                            rust_i18n::t!(
                                "convert_progress",
                                done = format_size(bytes),
                                total = format_size(total)
                            )
                            .into_owned()
                        },
                    )),
                    total.map(|total| bytes as f32 / total.max(1) as f32),
                ),
                Progress::Extracting => (None, None),
            };
            let title = if cancelling {
                text("convert_cancelling")
            } else {
                rust_i18n::t!("convert_package_extracting", engine = name).into_owned()
            };
            let cancel = small("converter-package-cancel".into(), text("convert_stop"))
                .disabled(cancelling)
                .on_click(click(cx, Self::cancel_conversion_package));
            rows.push(
                v_flex()
                    .pb(rem_px(12.0))
                    .child(row(title, amount, vec![cancel.into_any_element()]))
                    .child(div().px(rem_px(12.0)).child(kit::progress(
                        "converter-package",
                        fraction,
                        instant,
                        window,
                        cx,
                    )))
                    .into_any_element(),
            );
            return rows;
        }
        if let Some(error) = &session.package_error {
            rows.push(
                div()
                    .px(rem_px(12.0))
                    .py(rem_px(8.0))
                    .text_size(rem_px(12.0))
                    .line_height(rem_px(16.0))
                    .text_color(danger)
                    .child(error.clone())
                    .into_any_element(),
            );
        }
        // What the selected format lacks, then what would add more formats.
        let missing = session
            .catalog
            .get(session.selected)
            .filter(|_| session.mode == Mode::Convert)
            .map_or(&[][..], |option| &option.missing);
        for (tool, needed) in missing
            .iter()
            .map(|tool| (*tool, true))
            .chain(session.locked.iter().map(|tool| (*tool, false)))
        {
            let name = tool.name();
            let title = if needed {
                rust_i18n::t!("convert_needs", engine = name).into_owned()
            } else {
                rust_i18n::t!("convert_more_formats", engine = name).into_owned()
            };
            let id = |part: &str| SharedString::from(format!("converter-{part}-{name}"));
            if let Some(provider) = session.disabled_providers.get(&tool) {
                let provider = provider.clone();
                let label = rust_i18n::t!("convert_enable_package", engine = name).into_owned();
                let enable = small(id("enable"), label).on_click(click(cx, move |app| {
                    app.handle_ext_action(crate::app::ext::ExtAction::SetEnabled {
                        id: provider.clone(),
                        enabled: true,
                    });
                }));
                rows.push(row(title, None, vec![enable.into_any_element()]));
            } else if let Some(request) = session.installers.get(&tool) {
                let package = &request.tool;
                let mut detail = rust_i18n::t!(
                    "convert_package_size",
                    size = format_size(package.download_bytes)
                )
                .into_owned();
                if package.installed_bytes > 0 {
                    detail = rust_i18n::t!(
                        "convert_package_disk",
                        download = format_size(package.download_bytes),
                        size = format_size(package.installed_bytes)
                    )
                    .into_owned();
                }
                let mut controls = Vec::new();
                if !package.license.is_empty() {
                    let url = package.license_url.clone();
                    controls.push(
                        small(id("license"), text("convert_license"))
                            .ghost()
                            .tooltip(package.license.clone())
                            .on_click(click(cx, move |app| open_page(app, url.clone())))
                            .into_any_element(),
                    );
                }
                controls.push(
                    small(id("install"), text("ext_install"))
                        .on_click(click(cx, move |app| app.install_conversion_engine(tool)))
                        .into_any_element(),
                );
                rows.push(row(title, Some(detail), controls));
            } else if needed {
                let label = rust_i18n::t!("convert_get_engine", engine = name).into_owned();
                let get = small(id("get"), label)
                    .on_click(click(cx, move |app| open_page(app, tool.url().to_string())));
                let again = small(id("again"), text("convert_rescan"))
                    .ghost()
                    .on_click(click(cx, Self::refresh_conversion_tools));
                rows.push(row(
                    title,
                    None,
                    vec![again.into_any_element(), get.into_any_element()],
                ));
            }
        }
        rows
    }

    fn converter_running(
        &self,
        session: &Session,
        instant: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Option<AnyElement>, AnyElement) {
        let Phase::Running {
            done,
            total,
            cancel,
            ..
        } = &session.phase
        else {
            return (None, div().into_any_element());
        };
        let count = session.sources.len();
        // One file has no steps to show: the line sweeps until it is done.
        let fraction = (count > 1).then(|| *done as f32 / (*total).max(1) as f32);
        let body = v_flex()
            .gap(rem_px(16.0))
            .child(kit::progress(
                "converter-progress",
                fraction,
                instant,
                window,
                cx,
            ))
            .when(count > 1, |body| {
                body.child(converter_files(count, 38.0, cx))
            });
        let buttons = kit::dialog_buttons()
            .child(
                Button::new("converter-stop")
                    .label(text("convert_stop"))
                    .disabled(cancel.load(Ordering::Relaxed))
                    .tab_stop(false)
                    .on_click(click(cx, Self::cancel_conversion)),
            )
            .child(
                Button::new("converter-reduce")
                    .label(text("convert_minimize"))
                    .tab_stop(false)
                    .on_click(click(cx, Self::dismiss_converter)),
            );
        (Some(body.into_any_element()), buttons.into_any_element())
    }

    fn converter_finished(
        &self,
        session: &Session,
        report: &Report,
        cx: &mut Context<Self>,
    ) -> (Option<AnyElement>, AnyElement) {
        let failed = !report.errors().is_empty();
        let body = match report.outcomes.as_slice() {
            // The header has the name of a file that is alone: only a failure is left to explain.
            [Outcome::Failed { error, .. }] if needless(error).is_none() => {
                let cross = icon(AtlasIcon::X, 14.0, cx.theme().danger);
                let why = h_flex()
                    .items_start()
                    .px(rem_px(12.0))
                    .py(rem_px(10.0))
                    .gap(rem_px(10.0))
                    .line_height(rem_px(18.0))
                    .child(h_flex().flex_none().h(rem_px(18.0)).child(cross))
                    .child(div().flex_1().min_w(px(0.0)).child(reason(error)));
                Some(kit::group([why.into_any_element()], cx).into_any_element())
            }
            [_] => None,
            files => Some(converter_files(
                files.len(),
                if failed { 52.0 } else { 38.0 },
                cx,
            )),
        };
        let reveal = !report.outputs().is_empty();
        let again = Button::new("converter-again")
            .label(text(if session.mode == Mode::Convert {
                "convert_again"
            } else {
                "ring_again"
            }))
            .tab_stop(false)
            .on_click(click(cx, Self::converter_back));
        let buttons = kit::dialog_buttons()
            .child(again)
            .child(div().flex_1())
            .when(reveal, |row| {
                row.child(
                    Button::new("converter-reveal")
                        .label(text("convert_reveal"))
                        .tab_stop(false)
                        .on_click(click(cx, Self::reveal_conversion)),
                )
            })
            .child(
                Button::new("converter-done")
                    .primary()
                    .label(text("convert_done"))
                    .tab_stop(false)
                    .on_click(click(cx, |app| app.converter = None)),
            );
        (body, buttons.into_any_element())
    }

    /// One file of the running or finished list. Reads the session live, so only the
    /// rows in view cost anything however long the selection is.
    fn converter_file(&self, index: usize, height: f32, cx: &gpui::App) -> AnyElement {
        let ink = kit::ink(cx);
        let Some(session) = &self.converter else {
            return div().into_any_element();
        };
        let check = || icon(AtlasIcon::Check, 14.0, cx.theme().success);
        let instant = self.still();
        let Some(path) = session.file(index) else {
            return div().into_any_element();
        };
        let mut folder = false;
        let (state, detail) = match &session.phase {
            Phase::Running {
                active, finished, ..
            } => {
                let state = if finished.contains(path) {
                    check()
                } else if active.contains(path) {
                    loading_spinner(ink.muted, !instant)
                } else {
                    div()
                        .text_size(rem_px(12.0))
                        .text_color(ink.muted)
                        .child(text("convert_waiting"))
                        .into_any_element()
                };
                (state, None)
            }
            Phase::Finished(report) => match report.outcomes.get(index) {
                Some(Outcome::Created { .. }) => {
                    folder = is_folder(path);
                    (check(), None)
                }
                Some(Outcome::Failed { error, .. }) => {
                    let state = if needless(error).is_some() {
                        icon(AtlasIcon::Check, 14.0, ink.muted)
                    } else {
                        icon(AtlasIcon::X, 14.0, cx.theme().danger)
                    };
                    (state, Some(reason(error)))
                }
                _ => (div().into_any_element(), Some(text("convert_cancelled"))),
            },
            _ => return div().into_any_element(),
        };
        h_flex()
            .id(("converter-file", index))
            .relative()
            .w_full()
            .h(rem_px(height))
            .px(rem_px(12.0))
            .gap(rem_px(10.0))
            .when(index > 0, |row| {
                row.child(
                    div()
                        .absolute()
                        .top_0()
                        .left(rem_px(12.0))
                        .right(rem_px(12.0))
                        .h(px(1.0))
                        .bg(ink.hairline),
                )
            })
            .child(self.converter_icon(path, folder, 20.0, ink.fg))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.0))
                    .child(div().truncate().child(file_name(path)))
                    .children(detail.clone().map(|detail| {
                        div()
                            .truncate()
                            .text_size(rem_px(12.0))
                            .line_height(rem_px(16.0))
                            .text_color(ink.muted)
                            .child(detail)
                    })),
            )
            .child(state)
            .when_some(detail, |row, detail| {
                row.tooltip(move |window, cx| {
                    gpui_component::tooltip::Tooltip::new(detail.clone()).build(window, cx)
                })
            })
            .into_any_element()
    }

    /// The transfers card shares this corner: it is the one that rises above the pill.
    fn converter_pill(
        &self,
        session: &Session,
        instant: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let openness = kit::appear("converter-pill", kit::SHEET, instant, window, cx);
        let (state, label, bar) = match &session.phase {
            Phase::Running { done, total, .. } => {
                let fraction = (*total > 1).then(|| *done as f32 / (*total).max(1) as f32);
                let label = if *total > 1 {
                    rust_i18n::t!("convert_pill", done = done, total = total).into_owned()
                } else {
                    text("convert_pill_one")
                };
                let bar = kit::progress("converter-pill-bar", fraction, instant, window, cx);
                (None, label, Some(bar.w(rem_px(64.0))))
            }
            Phase::Finished(report) => {
                let (label, failed) = missed(report);
                let hue = if failed {
                    cx.theme().danger
                } else {
                    kit::ink(cx).muted
                };
                (Some(icon(AtlasIcon::Info, 16.0, hue)), label, None)
            }
            _ => (None, text("convert_title"), None),
        };
        let running = session.running();
        let pill = h_flex()
            .id("converter-pill")
            .accessibility_id("converter-pill")
            .role(gpui::Role::Button)
            .aria_label(label.clone())
            .absolute()
            .right(rem_px(24.0))
            .bottom(rem_px(24.0))
            .h(rem_px(44.0))
            .pl(rem_px(16.0))
            .pr(rem_px(8.0))
            .gap(rem_px(10.0))
            .text_size(rem_px(13.0))
            .font_features(kit::figures())
            .occlude()
            .fade_out(kit::SHEET_EXIT)
            .tooltip(|window, cx| {
                gpui_component::tooltip::Tooltip::new(text("convert_show")).build(window, cx)
            })
            .on_click(click(cx, |app| {
                if let Some(session) = &mut app.converter {
                    session.minimized = false;
                }
            }))
            .children(state)
            .child(label)
            .children(bar)
            .child(
                kit::tool_button("converter-pill-close", AtlasIcon::X, false, true, cx)
                    .rounded_full()
                    .aria_label(text(if running {
                        "convert_stop"
                    } else {
                        "convert_close"
                    }))
                    .tooltip(move |window, cx| {
                        let key = if running {
                            "convert_stop"
                        } else {
                            "convert_close"
                        };
                        gpui_component::tooltip::Tooltip::new(text(key)).build(window, cx)
                    })
                    .on_click(click(cx, |app| {
                        app.cancel_conversion();
                        app.dismiss_converter();
                    })),
            );
        deferred(kit::sheet_motion(kit::floating(pill, 22.0, cx), openness)).into_any_element()
    }
}

/// List of the files at work or done with, live from the session.
fn converter_files(count: usize, height: f32, cx: &Context<App>) -> AnyElement {
    let app = cx.weak_entity();
    div()
        .rounded(rem_px(10.0))
        .rounded_smoothing_ios()
        .bg(kit::ink(cx).fill)
        .h(rem_px(height * count.min(FILE_ROWS) as f32))
        .child(
            gpui::uniform_list("converter-files", count, move |range, _, cx| {
                let Some(app) = app.upgrade() else {
                    return Vec::new();
                };
                app.update(cx, |app, _| app.request_converter_faces(range.clone()));
                range
                    .map(|index| app.read(cx).converter_file(index, height, cx))
                    .collect()
            })
            .size_full(),
        )
        .into_any_element()
}

fn format_tiles(session: &Session, cx: &Context<App>) -> AnyElement {
    let ink = kit::ink(cx);
    let on_accent = cx.theme().accent_foreground;
    let mut first = 0;
    v_flex()
        .gap(rem_px(12.0))
        .children(families(&session.catalog).into_iter().map(|(family, len)| {
            let tiles = (first..first + len).map(|index| {
                let option = &session.catalog[index];
                let selected = index == session.selected;
                let engine = option
                    .engines
                    .iter()
                    .filter(|engine| **engine != "Atlas")
                    .copied()
                    .collect::<Vec<_>>()
                    .join(", ");
                div()
                    .id(("converter-format", index))
                    .accessibility_id(SharedString::from(format!(
                        "converter-format-{}",
                        option.target.extension
                    )))
                    .role(gpui::Role::RadioButton)
                    .aria_label(option.target.label)
                    .aria_selected(selected)
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(rem_px(34.0))
                    .rounded(rem_px(8.0))
                    .bg(if selected { ink.accent } else { ink.fill })
                    .text_color(if selected {
                        on_accent
                    } else if option.available() {
                        ink.fg
                    } else {
                        ink.muted
                    })
                    .when(!selected, |tile| {
                        tile.hover(move |tile| tile.bg(ink.pressed))
                    })
                    .on_mouse_down(MouseButton::Left, {
                        let choose = pick(cx, |app, index| {
                            if let Some(session) = &mut app.converter {
                                session.choose(index);
                            }
                        });
                        move |_, window, cx| {
                            cx.stop_propagation();
                            choose(index, window, cx);
                        }
                    })
                    .when(!engine.is_empty(), |tile| {
                        tile.tooltip(move |window, cx| {
                            let with = rust_i18n::t!("convert_with", engine = engine).into_owned();
                            gpui_component::tooltip::Tooltip::new(with).build(window, cx)
                        })
                    })
                    .child(option.target.label)
            });
            let tiles = div()
                .grid()
                .grid_cols(COLUMNS as u16)
                .gap(rem_px(8.0))
                .children(tiles);
            first += len;
            v_flex()
                .gap(rem_px(6.0))
                .child(kit::field_label(family_title(family), cx))
                .child(tiles)
        }))
        .into_any_element()
}

fn action_rows(session: &Session, cx: &Context<App>) -> AnyElement {
    let ink = kit::ink(cx);
    let on_accent = cx.theme().accent_foreground;
    v_flex()
        .gap(rem_px(2.0))
        .children(session.actions.iter().enumerate().map(|(index, action)| {
            let selected = index == session.selected;
            let (fg, muted) = if selected {
                (on_accent, on_accent.opacity(0.8))
            } else {
                (ink.fg, ink.muted)
            };
            let title = action_title(action);
            h_flex()
                .id(("converter-action", index))
                .accessibility_id(SharedString::from(format!("converter-action-{index}")))
                .role(gpui::Role::RadioButton)
                .aria_label(title.clone())
                .aria_selected(selected)
                .items_center()
                .gap(rem_px(12.0))
                .px(rem_px(12.0))
                .py(rem_px(7.0))
                .rounded(rem_px(10.0))
                .rounded_smoothing_ios()
                .text_color(fg)
                .when(selected, |row| row.bg(ink.accent))
                .when(!selected, |row| row.hover(move |row| row.bg(ink.hover)))
                .on_mouse_down(MouseButton::Left, {
                    let choose = pick(cx, |app, index| {
                        if let Some(session) = &mut app.converter {
                            session.choose(index);
                        }
                    });
                    move |_, window, cx| {
                        cx.stop_propagation();
                        choose(index, window, cx);
                    }
                })
                .child(icon(
                    action_glyph(action),
                    18.0,
                    if selected { fg } else { ink.accent },
                ))
                .child(
                    v_flex().flex_1().min_w(px(0.0)).child(title).child(
                        div()
                            .text_size(rem_px(12.0))
                            .line_height(rem_px(16.0))
                            .text_color(muted)
                            .child(action_text(action)),
                    ),
                )
        }))
        .into_any_element()
}

/// Only what the selected format or action listens to, then the name and place of the
/// result. The note says what gets lost on the way, if anything does.
fn converter_options(
    session: &Session,
    instant: bool,
    window: &mut Window,
    cx: &mut Context<App>,
) -> (Vec<AnyElement>, Option<&'static str>) {
    let source = &session.sources[0];
    let stem = source.file_stem().unwrap_or_default().to_string_lossy();
    let choices = session.choices();
    let mut rows = Vec::new();
    for (index, choice) in choices.iter().copied().enumerate() {
        let (values, used) = choice.values(&session.settings, &session.action_settings);
        let label = match choice {
            Choice::Quality | Choice::ActionQuality => "convert_quality",
            Choice::Edge => "convert_dimensions",
            Choice::ActionEdge => "ring_max_edge",
            // It comes after the name of the result.
            Choice::Folder => continue,
        };
        let segments = values.iter().map(|value| kit::Segment {
            icon: None,
            label: match choice {
                Choice::Edge if *value == 0 => text("convert_original"),
                Choice::Edge => format!("{value}\u{a0}px"),
                Choice::ActionEdge => value.to_string(),
                _ => rust_i18n::t!("convert_percent", value = value).into_owned(),
            }
            .into(),
        });
        let control = kit::segmented(
            SharedString::from(format!("converter-{choice:?}")),
            used,
            segments.collect(),
            kit::SegmentLabels::Always,
            instant,
            pick(cx, move |app, index| {
                if let Some(session) = &mut app.converter {
                    session.change(choice, index);
                }
            }),
            window,
            cx,
        );
        let control = kit::ringed(control, session.stop == index + 1, cx);
        rows.push(kit::group_row(text(label), control).into_any_element());
    }
    let (result, note) = match session.mode {
        Mode::Convert => {
            let Some(option) = session.catalog.get(session.selected) else {
                return (rows, None);
            };
            let info = route_info(source, option, &session.tools);
            let result = if info.backend == Some(Backend::PdfPages) {
                rust_i18n::t!("convert_output_folder", name = stem).into_owned()
            } else {
                format!("{stem}.{}", option.target.extension)
            };
            (result, info.note)
        }
        Mode::Actions => {
            let Some(RingAction::Native(action)) = session.actions.get(session.selected) else {
                return (rows, None);
            };
            let suffix = match action {
                Action::Resize => format!("-{}px", session.action_settings.edge),
                Action::RotateRight | Action::RotateLeft => "-rotated".to_string(),
                Action::StripMetadata => "-clean".to_string(),
                Action::Compress | Action::CompressPdf => "-compressed".to_string(),
            };
            let extension = source.extension().unwrap_or_default().to_string_lossy();
            (format!("{stem}{suffix}.{extension}"), None)
        }
    };
    let muted = cx.theme().muted_foreground;
    let value = |value: String| {
        div()
            .min_w(px(0.0))
            .truncate()
            .text_color(muted)
            .child(value)
    };
    let result = if session.sources.len() == 1 {
        result
    } else {
        format!("{result}, …")
    };
    rows.push(
        kit::group_row(
            text("convert_output_label"),
            value(result).max_w(rem_px(340.0)),
        )
        .into_any_element(),
    );
    let custom = session.settings.output_dir.as_deref();
    let place = custom.map_or_else(|| text("convert_beside"), file_name);
    rows.push(
        kit::group_row(
            text("convert_destination_label"),
            h_flex()
                .max_w(rem_px(340.0))
                .gap(rem_px(8.0))
                .child(value(place))
                .children(custom.map(|_| {
                    kit::tool_button(
                        "converter-place-reset",
                        AtlasIcon::ArrowCounterClockwise,
                        false,
                        true,
                        cx,
                    )
                    .aria_label(text("convert_reset"))
                    .tooltip(|window, cx| {
                        gpui_component::tooltip::Tooltip::new(text("convert_reset"))
                            .build(window, cx)
                    })
                    .on_click(click(cx, |app| {
                        if let Some(session) = &mut app.converter {
                            session.settings.output_dir = None;
                        }
                    }))
                }))
                .child(kit::ringed(
                    Button::new("converter-place")
                        .label(text("convert_folder"))
                        .small()
                        .tab_stop(false)
                        .on_click(click(cx, App::choose_conversion_directory)),
                    session.stop == choices.len(),
                    cx,
                )),
        )
        .into_any_element(),
    );
    (rows, note)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrows_cross_blocks_of_tiles_and_stop_at_the_ends() {
        // Two lines of images (6 + 2), then one of four documents.
        let blocks = [8, 4];
        assert_eq!(tile_above_or_below(&blocks, 1, true), 7);
        assert_eq!(tile_above_or_below(&blocks, 5, true), 7);
        assert_eq!(tile_above_or_below(&blocks, 7, true), 9);
        assert_eq!(tile_above_or_below(&blocks, 9, true), 9);
        assert_eq!(tile_above_or_below(&blocks, 11, false), 7);
        assert_eq!(tile_above_or_below(&blocks, 3, false), 3);
        assert_eq!(tile_above_or_below(&[], 0, true), 0);
    }

    #[test]
    fn formats_gather_by_family_around_their_best_one() {
        let options = ["docx", "jpg", "txt", "png"]
            .iter()
            .filter_map(|extension| {
                let target = atlas_core::convert::FORMATS
                    .iter()
                    .find(|format| format.extension == *extension)?;
                Some(ConversionOption {
                    target,
                    missing: Vec::new(),
                    engines: Vec::new(),
                })
            })
            .collect();
        let options = super::super::by_family(options);
        let order: Vec<_> = options.iter().map(|o| o.target.extension).collect();
        assert_eq!(order, ["docx", "txt", "jpg", "png"]);
        assert_eq!(
            families(&options),
            [(Family::Documents, 2), (Family::Images, 2)]
        );
    }
}
