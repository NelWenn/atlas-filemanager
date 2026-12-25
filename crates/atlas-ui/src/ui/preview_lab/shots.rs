//! Hidden-window captures of every main screen, in light and dark.
//!
//! `cargo run -p atlas-ui --example ui_shots --features ui-lab -- <outdir> [scene filter…]`
//! `ATLAS_SHOTS_THEMES` overrides the comma separated theme list. All file activity stays in
//! `<outdir>`: demo files are written there and the configuration is isolated.
//!
//! `ATLAS_SHOTS_FILM=1` turns animations on and films the last step of each scene instead:
//! one picture per drawn frame, named after the milliseconds elapsed. A scene that still asks for
//! frames four seconds later fails.
//!
//! `ATLAS_SHOTS_SIZE=480x360` draws the scenes in a window of that size, and
//! `ATLAS_SHOTS_LANGUAGE=es` in that language instead of French.
//!
//! `ATLAS_SHOTS_LEAVE=escape` presses that key in each scene instead: whatever was open must give
//! the keyboard back to the files.

use super::{
    click_control, key, mouse_down, mouse_up, select_named, setup_shots, stored_zip, type_text,
};
use crate::app::App;
use crate::input::action::Action;
use crate::ui::settings_palette::Category;
use crate::ui::shell_context_menu::diagnostic;
use crate::ui::theme_editor::own_theme;
use anyhow::Context as _;
use atlas_model::file_entry::FileKind;
use atlas_model::ops::{OpError, OpErrorKind, OpKind};
use atlas_model::preview_cache::{ImageData, PreviewResult};
use atlas_model::settings::{Settings, ViewMode};
use atlas_model::tag_cache::{TagDef, TagId};
use gpui::{point, px, size, AppContext as _, Entity, Window, WindowBounds, WindowOptions};
use gpui_component::{menu::in_popup_menu, Root, ThemeRegistry, TitleBar};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[path = "readme_shots.rs"]
mod readme_shots;
pub(crate) use readme_shots::windows_path;

type Step = fn(&Entity<App>, &Path, &mut Window, &mut gpui::App) -> anyhow::Result<()>;

struct Scene {
    name: &'static str,
    size: (f32, f32),
    /// Runs once the first listing is on screen.
    setup: Step,
    /// Runs after `setup` settled, for states that need a drawn frame first.
    then: Option<Step>,
}

const WIDE: (f32, f32) = (1200., 780.);

/// The smallest window Atlas allows.
const SMALL: (f32, f32) = (900., 560.);

fn act(view: &Entity<App>, cx: &mut gpui::App, actions: Vec<Action>) {
    view.update(cx, |app, cx| {
        app.process_actions(actions);
        app.notify_all_panes(cx);
        cx.notify();
    });
}

fn mode(view: &Entity<App>, cx: &mut gpui::App, mode: ViewMode) {
    act(view, cx, vec![Action::SetViewMode(mode)]);
}

const PHOTOS: &[&str] = &[
    "Photos/Dune au crépuscule.png",
    "Photos/Fjord.png",
    "Photos/Forêt.png",
    "Photos/Lac gelé.png",
    "Photos/Désert blanc.png",
];

fn convert(
    view: &Entity<App>,
    root: &Path,
    cx: &mut gpui::App,
    files: &[&str],
) -> anyhow::Result<()> {
    let sources = files.iter().map(|file| root.join(file)).collect();
    view.update(cx, |app, cx| {
        app.open_converter_for(sources);
        cx.notify();
    });
    Ok(())
}

/// The disk panel in one of its states, over invented figures.
fn disk(view: &Entity<App>, state: &str, cx: &mut gpui::App) -> anyhow::Result<()> {
    crate::ui::cleanup::diagnostic::stage(view, state, cx);
    Ok(())
}

fn converter(
    view: &Entity<App>,
    cx: &mut gpui::App,
    state: &str,
    done: usize,
) -> anyhow::Result<()> {
    view.update(cx, |app, cx| {
        crate::ui::converter::stage::show(app, state, done);
        cx.notify();
    });
    Ok(())
}

fn go(view: &Entity<App>, cx: &mut gpui::App, path: PathBuf) {
    let tab = view.read(cx).state.focused_tile;
    act(view, cx, vec![Action::Navigate { tab, path }]);
}

fn select(view: &Entity<App>, cx: &mut gpui::App, name: &str) -> anyhow::Result<()> {
    anyhow::ensure!(select_named(view, name, cx), "{name} is not listed");
    Ok(())
}

fn select_rows(view: &Entity<App>, cx: &mut gpui::App, rows: &[usize]) {
    view.update(cx, |app, cx| {
        let tab = app.state.focused_tile;
        if let Some(state) = app.state.tab_states.get_mut(&tab) {
            let selection = if state.miller.columns.is_empty() {
                &mut state.selection
            } else {
                let column = state.miller.focused;
                &mut state.miller.columns[column].selection
            };
            selection.selected = rows.iter().copied().collect();
            selection.keyboard_cursor = rows.first().copied();
        }
        app.settle_columns(tab);
        app.notify_pane(tab, cx);
    });
}

/// The arrows move in an open menu, however many frames were drawn since it opened.
fn menu_by_keyboard(window: &mut Window, cx: &mut gpui::App) -> anyhow::Result<()> {
    for _ in 0..3 {
        draw(window, cx);
    }
    key("down", window, cx)?;
    key("down", window, cx)?;
    draw(window, cx);
    anyhow::ensure!(in_popup_menu(window), "the menu lost the keyboard");
    Ok(())
}

fn rename(view: &Entity<App>, window: &mut Window, cx: &mut gpui::App) {
    view.update(cx, |app, cx| app.begin_rename(window, cx));
}

/// A second pane beside the first, in a window too small for two.
fn narrow_split(view: &Entity<App>, cx: &mut gpui::App, path: PathBuf, view_mode: ViewMode) {
    mode(view, cx, view_mode.clone());
    let pane = view.read(cx).state.focused_tile;
    act(view, cx, vec![Action::OpenDirInRightSplit { pane, path }]);
    mode(view, cx, view_mode);
}

/// Opens folders from column to column, each once its parent is listed.
fn walk(view: &Entity<App>, cx: &mut gpui::App, names: &'static [&'static str]) {
    let view = view.clone();
    cx.spawn(async move |cx| {
        for (column, name) in names.iter().enumerate() {
            for _ in 0..20 {
                cx.background_executor()
                    .timer(Duration::from_millis(20))
                    .await;
                let opened = cx.update(|cx| {
                    let state = &view.read(cx).state;
                    let tile = state.focused_tile;
                    let columns = state.tab_states.get(&tile).map(|tab| &tab.miller.columns);
                    let listed = columns.and_then(|columns| columns.get(column));
                    let idx = listed.and_then(|listed| {
                        let mut files = listed.entries.iter();
                        files.position(|file| file.name.to_string() == *name)
                    });
                    if let Some(idx) = idx {
                        act(&view, cx, vec![Action::MillerSelect { tile, column, idx }]);
                    }
                    idx.is_some()
                });
                if opened {
                    break;
                }
            }
        }
    })
    .detach();
}

fn preview(view: &Entity<App>, cx: &mut gpui::App, path: PathBuf) {
    view.update(cx, |app, cx| {
        let tab = app.state.focused_tile;
        app.state.settings.show_inspector = true;
        app.load_preview_gpui(tab, path);
        app.notify_all_panes(cx);
        cx.notify();
    });
}

/// Selects a file and hands over its preview ready-made: the demo files are hollow.
fn show(
    view: &Entity<App>,
    cx: &mut gpui::App,
    name: &str,
    result: PreviewResult,
) -> anyhow::Result<()> {
    select(view, cx, name)?;
    view.update(cx, |app, cx| {
        let tab = app.state.focused_tile;
        let path = app.state.selected_paths().pop().context("no selection")?;
        let created = crate::ui::humanize::format_date(std::time::SystemTime::now());
        let created = (rust_i18n::t!("inspector_created").into_owned(), created);
        app.state.settings.show_inspector = true;
        let preview = &mut app.state.preview;
        preview.paths.insert(tab, path.clone());
        preview.metadata.insert(tab, (path.clone(), vec![created]));
        preview.result_paths.insert(tab, path);
        preview.results.insert(tab, result);
        cx.notify();
        Ok(())
    })
}

/// First page of a report, as a PDF renderer would return it.
fn pdf_page() -> PreviewResult {
    let (width, height) = (724, 1024);
    let page = image::RgbaImage::from_fn(width, height, |x, y| {
        let inside = |left: u32, top: u32, w: u32, h: u32| {
            (left..left + w).contains(&x) && (top..top + h).contains(&y)
        };
        let line = y >= 400 && y < 900 && (y - 400) % 26 < 8 && x >= 80;
        let end = if (y.saturating_sub(400) / 26) % 6 == 5 {
            360
        } else {
            640
        };
        let ink = if inside(80, 96, 330, 34) || inside(80, 146, 220, 34) {
            28
        } else if inside(80, 200, 180, 12) || (line && x < end) {
            150
        } else if inside(80, 244, 564, 110) {
            226
        } else {
            255
        };
        image::Rgba([ink, ink, ink, 255])
    });
    PreviewResult::Pdf {
        rgba: page.into_raw(),
        width: width as usize,
        height: height as usize,
    }
}

fn quick_look(view: &Entity<App>, cx: &mut gpui::App) {
    act(view, cx, vec![Action::ToggleQuickLook]);
}

/// A theme with colours of its own, light or dark like the one being captured.
fn other_theme(view: &Entity<App>, cx: &mut gpui::App) {
    let dark = crate::ui::kit::ink(cx).dark;
    let name = if dark { "Atlas Nord" } else { "Atlas Rosé" };
    act(view, cx, vec![Action::SetTheme(name.into())]);
}

/// Atlas under another of its icons.
fn wear(view: &Entity<App>, icon: &str, color: Option<&str>, cx: &mut gpui::App) {
    view.update(cx, |app, cx| {
        app.state.settings.app_icon = icon.into();
        app.state.settings.app_icon_color = color.map(str::to_owned);
        cx.notify();
    });
}

/// One step of the welcome.
fn welcome<const STEP: usize>(
    view: &Entity<App>,
    _: &Path,
    _: &mut Window,
    cx: &mut gpui::App,
) -> anyhow::Result<()> {
    act(view, cx, vec![Action::OpenGettingStarted]);
    view.update(cx, |app, _| app.state.overlay.getting_started_step = STEP);
    Ok(())
}

/// One page of the guide, with a few topics already practised.
fn guide<const TOPIC: usize>(
    view: &Entity<App>,
    _: &Path,
    _: &mut Window,
    cx: &mut gpui::App,
) -> anyhow::Result<()> {
    view.update(cx, |app, _| {
        app.state.settings.guide_done = vec!["goto".into(), "views".into(), "tags".into()];
    });
    act(view, cx, vec![Action::OpenGuide(TOPIC)]);
    Ok(())
}

/// The coach waiting on one step of a topic.
fn coach<const TOPIC: usize, const STEP: usize>(
    view: &Entity<App>,
    _: &Path,
    _: &mut Window,
    cx: &mut gpui::App,
) -> anyhow::Result<()> {
    mode(view, cx, ViewMode::Grid);
    view.update(cx, |app, cx| {
        app.guide_set_step(TOPIC, STEP);
        cx.notify();
    });
    Ok(())
}

fn focus_root(view: &Entity<App>, window: &mut Window, cx: &mut gpui::App) {
    let focus = view.read(cx).focus_handle.clone();
    focus.focus(window, cx);
}

/// Settings open on `page`, the pointer out of the way.
fn settings(
    view: &Entity<App>,
    page: Category,
    window: &mut Window,
    cx: &mut gpui::App,
) -> anyhow::Result<()> {
    focus_root(view, window, cx);
    view.update(cx, |app, cx| {
        app.open_settings(page, None);
        cx.notify();
    });
    window.simulate_mouse_move(point(px(4.), px(4.)), cx);
    Ok(())
}

/// Settings open at one setting, or on the page it leads to.
fn settings_at(
    view: &Entity<App>,
    id: &'static str,
    window: &mut Window,
    cx: &mut gpui::App,
) -> anyhow::Result<()> {
    focus_root(view, window, cx);
    act(view, cx, vec![Action::OpenSettingAt(id)]);
    window.simulate_mouse_move(point(px(4.), px(4.)), cx);
    Ok(())
}

fn type_hex(
    view: &Entity<App>,
    code: &str,
    window: &mut Window,
    cx: &mut gpui::App,
) -> anyhow::Result<()> {
    view.update(cx, |app, cx| app.settings_type_hex(window, cx));
    window.draw(cx).clear(cx);
    type_text(code, window, cx)
}

/// Every key the sheet answers to, on real settings.
fn settings_by_keyboard(
    view: &Entity<App>,
    _: &Path,
    window: &mut Window,
    cx: &mut gpui::App,
) -> anyhow::Result<()> {
    let press = |keys: &[&str], window: &mut Window, cx: &mut gpui::App| -> anyhow::Result<()> {
        for name in keys {
            key(name, window, cx)?;
            window.draw(cx).clear(cx);
        }
        Ok(())
    };
    macro_rules! check {
        ($what:expr, |$app:ident| $test:expr) => {{
            let $app = view.read(cx);
            anyhow::ensure!($test, "keyboard: {}", $what);
        }};
    }
    let before = view.read(cx).state.settings.clone();
    press(&["right"], window, cx)?;
    check!("the first result of a search answers", |app| {
        app.state.settings.global_zoom > before.global_zoom
    });
    press(&["left"], window, cx)?;
    check!("Left puts the zoom back", |app| {
        (app.state.settings.global_zoom - before.global_zoom).abs() < 1e-3
    });
    press(&["escape"], window, cx)?;
    check!("Escape clears the search", |app| {
        app.settings_ui.rows.first() == Some(&"language")
    });
    press(&["down", "down"], window, cx)?;
    check!("arrows walk the pages", |app| {
        app.settings_ui.category == Category::Files
    });
    press(&["tab", "down", "down", "space"], window, cx)?;
    check!("Space flips the switch of the third row", |app| {
        app.state.settings.show_hidden != before.show_hidden
    });
    press(&["space", "up", "up", "right"], window, cx)?;
    check!("Space flips it back", |app| {
        app.state.settings.show_hidden == before.show_hidden
    });
    check!("Right goes to the next segment", |app| {
        app.state.settings.view_mode != before.view_mode
    });
    press(&["left"], window, cx)?;
    check!("Left returns to the previous one", |app| {
        app.state.settings.view_mode == before.view_mode
    });
    press(&["tab", "up", "tab"], window, cx)?;
    check!("Tab returns to the pages", |app| {
        app.settings_ui.category == Category::Appearance
    });
    press(&["down", "down", "enter"], window, cx)?;
    check!("Enter opens the page of a row", |app| {
        app.settings_ui
            .drill
            .as_ref()
            .is_some_and(|drill| drill.setting == "theme")
    });
    press(&["escape"], window, cx)?;
    check!("Escape goes back one level", |app| {
        app.settings_ui.drill.is_none() && app.state.overlay.show_settings
    });
    Ok(())
}

/// The page of the profile without the mouse: its name, its picture, its colour.
fn profile_by_keyboard(
    view: &Entity<App>,
    root: &Path,
    window: &mut Window,
    cx: &mut gpui::App,
) -> anyhow::Result<()> {
    let press = |keys: &[&str], window: &mut Window, cx: &mut gpui::App| -> anyhow::Result<()> {
        for name in keys {
            key(name, window, cx)?;
            window.draw(cx).clear(cx);
        }
        Ok(())
    };
    let name = |cx: &gpui::App| view.read(cx).state.profiles.active().name.clone();
    press(&["tab", "enter"], window, cx)?;
    type_text("Camille", window, cx)?;
    window.draw(cx).clear(cx);
    press(&["down"], window, cx)?;
    anyhow::ensure!(name(cx) == "Camille", "the name is kept on leaving it");
    press(&["up", "enter"], window, cx)?;
    type_text(" ", window, cx)?;
    press(&["escape"], window, cx)?;
    anyhow::ensure!(name(cx) == "Camille", "an empty name is not kept");
    anyhow::ensure!(
        view.read(cx).state.overlay.show_settings,
        "Escape only leaves the field"
    );
    let photo = crate::ui::personalize::import_picture(&root.join("Photos/Dune au crépuscule.png"));
    anyhow::ensure!(photo.is_some(), "the picture is copied");
    view.update(cx, |app, _| {
        let profile = app.state.profiles.active_mut();
        profile.set_scoped::<atlas_model::profiles::ProfilePictureFeature>(&photo);
    });
    window.draw(cx).clear(cx);
    // Down to the picture, then to the button that removes it.
    press(&["down", "right"], window, cx)
}

/// File search over the demo folder alone: its real index would list the folders of this
/// computer.
fn search(view: &Entity<App>, root: &Path, window: &mut Window, cx: &mut gpui::App) {
    focus_root(view, window, cx);
    act(view, cx, vec![Action::OpenGotoBar]);
    view.update(cx, |app, _| {
        app.nucleo.reset();
        atlas_core::fs::index::build_index_scoped(root.into(), app.nucleo.injector());
        app.goto_index_root = Some((app.goto_default_root(), false));
    });
}

/// Follow transfers with an account, as when its worker reports them.
#[cfg(feature = "provider-host")]
fn follow(
    view: &Entity<App>,
    cx: &mut gpui::App,
    transfers: &[(&str, atlas_model::cloud_model::TransferState, u64, u64)],
) {
    use atlas_model::cloud_model::{Transfer, TransferKind, TransferState};
    let snapshot = |state: &dyn Fn(usize) -> TransferState| {
        let build =
            |(id, (label, _, done, total)): (usize, &(&str, TransferState, u64, u64))| Transfer {
                id: id as u64,
                kind: if id == 0 {
                    TransferKind::Upload
                } else {
                    TransferKind::Download
                },
                label: (*label).into(),
                remote_id: "Drive".into(),
                remote_path: (*label).into(),
                local_path: (*label).into(),
                state: state(id),
                bytes_done: *done,
                bytes_total: *total,
                retries: 0,
                open_on_done: false,
                delete_source: false,
                source: None,
            };
        transfers.iter().enumerate().map(build).collect::<Vec<_>>()
    };
    view.update(cx, |app, cx| {
        let since = Instant::now().checked_sub(Duration::from_secs(40));
        let since = since.unwrap_or_else(Instant::now);
        app.state
            .cloud
            .follow(snapshot(&|_| TransferState::Running), since);
        app.state
            .cloud
            .follow(snapshot(&|id| transfers[id].1.clone()), Instant::now());
        cx.notify();
    });
}

/// Open the extensions with a made-up store, away from the network.
fn open_extensions(view: &Entity<App>, cx: &mut gpui::App, details: Option<&str>) {
    let store = [
        ("cloud", "", "9.0.0", ""),
        ("icon-manager", "", "0.3.0", ""),
        (
            "raw-photos",
            "Photos RAW",
            "1.4.2",
            "Affiche les fichiers CR3, NEF et ARW comme des photos, avec leur exposition",
        ),
        (
            "git-status",
            "État Git",
            "0.9.1",
            "Signale dans la liste les fichiers modifiés, ajoutés ou en conflit",
        ),
        (
            "barcode",
            "Étiquettes à code-barres",
            "2.0.0",
            "Imprime une planche d’étiquettes pour les dossiers choisis",
        ),
    ];
    view.update(cx, |app, cx| {
        app.handle_ext_action(crate::app::ext::ExtAction::OpenManager(true));
        let remote =
            store.map(
                |(id, name, version, description)| atlas_model::ext_model::RemoteExtension {
                    id: id.into(),
                    name: name.into(),
                    description: description.into(),
                    author: "Studio Nord".into(),
                    icon_url: None,
                    latest_version: version.into(),
                    download_url: String::new(),
                    sha256: String::new(),
                },
            );
        app.state.ext.remote = Some(remote.into());
        app.state.ext.busy.insert("git-status".into());
        app.state.ext.manager_tab = atlas_model::ext_state::ExtManagerTab::Marketplace;
        app.state.ext.details = details.map(Into::into);
        cx.notify();
    });
}

/// Hold a file over `at`, as in the middle of a drag.
/// Press on a file and carry it, with what is selected.
fn drag_files(from: (f32, f32), to: (f32, f32), window: &mut Window, cx: &mut gpui::App) {
    let from = point(px(from.0), px(from.1));
    mouse_down(from, window, cx);
    draw(window, cx);
    for position in [from + point(px(12.), px(12.)), point(px(to.0), px(to.1))] {
        window.dispatch_event(
            gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
                position,
                pressed_button: Some(gpui::MouseButton::Left),
                modifiers: Default::default(),
            }),
            cx,
        );
        draw(window, cx);
    }
}

fn drag_over(
    view: &Entity<App>,
    file: PathBuf,
    at: (f32, f32),
    window: &mut Window,
    cx: &mut gpui::App,
) {
    view.update(cx, |app, cx| {
        app.active_external_drag = Some(crate::ui::drag::ActiveExternalDrag {
            paths: vec![file],
            archive_items: None,
        });
        app.begin_drag_hover();
        app.drag_hover.cursor = Some(point(px(at.0), px(at.1)));
        app.notify_all_panes(cx);
        cx.notify();
    });
    draw(window, cx);
    draw(window, cx);
    // The folder below would open before the picture is taken.
    view.update(cx, |app, _| {
        app.drag_hover.entered_at = Some(Instant::now() + Duration::from_secs(60));
    });
}

/// Run a copy, then end it.
fn end_copy(view: &Entity<App>, root: &Path, errors: &[OpError], cx: &mut gpui::App) {
    view.update(cx, |app, cx| {
        let dest = root.join("Projets");
        let (id, _) = app.begin_op(OpKind::Copy, &root.join("Photos"), 12, Some(&dest));
        if let Some(op) = app.state.ops.active_ops.get_mut(&id) {
            op.started_at -= Duration::from_secs(9);
        }
        app.end_op(id, false, true, errors);
        // Long enough for the slowest picture.
        if let Some(ended) = app.state.ops.ended.last_mut() {
            ended.at += Duration::from_secs(60);
        }
        cx.notify();
    });
}
const SCENES: &[Scene] = &[
    Scene {
        name: "grid",
        size: WIDE,
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::Grid);
            Ok(())
        },
        then: Some(|view, _, _, cx| select(view, cx, "Design System")),
    },
    Scene {
        name: "details",
        size: WIDE,
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::Details);
            Ok(())
        },
        then: Some(|view, _, _, cx| select(view, cx, "Budget 2026.xlsx")),
    },
    Scene {
        name: "list",
        size: WIDE,
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::List);
            Ok(())
        },
        then: Some(|view, _, _, cx| select(view, cx, "Budget 2026.xlsx")),
    },
    Scene {
        name: "list-multi",
        size: WIDE,
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::List);
            Ok(())
        },
        then: Some(|view, _, window, cx| {
            select_rows(view, cx, &[2, 3, 4, 8, 12, 13]);
            window.simulate_mouse_move(point(px(340.), px(300.)), cx);
            Ok(())
        }),
    },
    Scene {
        // The longest name, in the last column: its field may not leave the pane.
        name: "grid-rename",
        size: WIDE,
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::Grid);
            Ok(())
        },
        then: Some(|view, _, window, cx| {
            select(view, cx, "Maquette finale (validée par le client) v12.fig")?;
            rename(view, window, cx);
            Ok(())
        }),
    },
    Scene {
        name: "list-rename",
        size: WIDE,
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::List);
            Ok(())
        },
        then: Some(|view, _, window, cx| {
            select(view, cx, "Budget 2026.xlsx")?;
            rename(view, window, cx);
            Ok(())
        }),
    },
    Scene {
        name: "list-split",
        size: (900., 620.),
        setup: |view, root, _, cx| {
            narrow_split(view, cx, root.join("Projets"), ViewMode::List);
            Ok(())
        },
        then: Some(|view, _, _, cx| {
            select_rows(view, cx, &[1, 2]);
            Ok(())
        }),
    },
    Scene {
        name: "list-long",
        size: WIDE,
        setup: |view, root, _, cx| {
            go(view, cx, root.join("Projets/Site vitrine/assets"));
            mode(view, cx, ViewMode::List);
            Ok(())
        },
        then: Some(|view, _, _, cx| {
            view.update(cx, |app, _| {
                let pane = app.state.focused_tile;
                let scroll = app.scroll_handle_for(pane);
                let base = scroll.0.borrow().base_handle.clone();
                base.set_offset(point(px(-60.), px(0.)));
            });
            select_rows(view, cx, &[30, 31, 52]);
            Ok(())
        }),
    },
    Scene {
        name: "list-groups",
        size: WIDE,
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::List);
            let group = atlas_model::tab::GroupBy::Type;
            act(view, cx, vec![Action::SetGroupBy(group)]);
            Ok(())
        },
        then: Some(|view, _, _, cx| select(view, cx, "Budget 2026.xlsx")),
    },
    Scene {
        name: "miller",
        size: WIDE,
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::Miller);
            Ok(())
        },
        then: Some(|view, _, _, cx| {
            walk(view, cx, &["Projets", "Application mobile"]);
            Ok(())
        }),
    },
    Scene {
        name: "miller-multi",
        size: WIDE,
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::Miller);
            walk(view, cx, &["Projets", "Application mobile"]);
            Ok(())
        },
        then: Some(|view, _, window, cx| {
            view.update(cx, |app, _| {
                let tab = app.state.focused_tile;
                if let Some(state) = app.state.tab_states.get_mut(&tab) {
                    state.miller.focused = 1;
                }
            });
            select_rows(view, cx, &[0, 1, 2, 4]);
            window.simulate_mouse_move(point(px(340.), px(300.)), cx);
            Ok(())
        }),
    },
    // The columns beside a pressed row stay while it is held, so that it can go into them;
    // letting go without moving opens the row instead.
    Scene {
        name: "miller-drag",
        size: WIDE,
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::Miller);
            walk(view, cx, &["Projets", "Application mobile"]);
            Ok(())
        },
        then: Some(|view, _, window, cx| {
            let columns = |cx: &gpui::App| {
                let state = &view.read(cx).state;
                let tab = state.tab_states.get(&state.focused_tile);
                tab.map_or(0, |tab| tab.miller.columns.len())
            };
            drag_files((300., 293.), (560., 163.), window, cx);
            anyhow::ensure!(cx.has_active_drag(), "the file is not carried");
            anyhow::ensure!(view.read(cx).rubber.is_none(), "a marquee started");
            anyhow::ensure!(columns(cx) == 3, "the drag closed columns");
            Ok(())
        }),
    },
    Scene {
        name: "miller-click",
        size: WIDE,
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::Miller);
            walk(view, cx, &["Projets", "Application mobile"]);
            Ok(())
        },
        then: Some(|view, root, window, cx| {
            let shown = |cx: &gpui::App| {
                let state = &view.read(cx).state;
                let tab = state.tab_states.get(&state.focused_tile);
                let columns = tab.map(|tab| tab.miller.columns.iter());
                let folders = columns.into_iter().flatten();
                let folders = folders.filter_map(|column| column.location.fs_dir());
                folders.map(PathBuf::from).collect::<Vec<_>>()
            };
            let photos = point(px(300.), px(215.));
            mouse_down(photos, window, cx);
            anyhow::ensure!(shown(cx).len() == 3, "the press closed columns");
            mouse_up(photos, window, cx);
            let opened = [root.to_path_buf(), root.join("Photos")];
            anyhow::ensure!(shown(cx) == opened, "the release did not open the folder");
            Ok(())
        }),
    },
    Scene {
        name: "miller-rename",
        size: WIDE,
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::Miller);
            walk(view, cx, &["Projets", "Cahier des charges.docx"]);
            Ok(())
        },
        then: Some(|view, _, window, cx| {
            rename(view, window, cx);
            Ok(())
        }),
    },
    Scene {
        name: "miller-split",
        size: (900., 620.),
        setup: |view, root, _, cx| {
            narrow_split(view, cx, root.join("Projets"), ViewMode::Miller);
            Ok(())
        },
        then: Some(|view, _, _, cx| {
            walk(view, cx, &["Application mobile"]);
            Ok(())
        }),
    },
    Scene {
        name: "tree",
        size: WIDE,
        setup: |view, root, _, cx| {
            mode(view, cx, ViewMode::Tree);
            act(
                view,
                cx,
                vec![Action::ToggleTreeExpand(root.join("Projets"))],
            );
            Ok(())
        },
        then: Some(|view, root, _, cx| {
            let path = root.join("Projets/Application mobile");
            act(view, cx, vec![Action::ToggleTreeExpand(path)]);
            select_rows(view, cx, &[14]);
            Ok(())
        }),
    },
    Scene {
        name: "tree-multi",
        size: WIDE,
        setup: |view, root, _, cx| {
            mode(view, cx, ViewMode::Tree);
            let paths = ["Projets", "Projets/Application mobile", "Factures"];
            let open = paths.map(|path| Action::ToggleTreeExpand(root.join(path)));
            act(view, cx, open.into());
            Ok(())
        },
        then: Some(|view, _, window, cx| {
            select_rows(view, cx, &[6, 7, 8, 9, 12, 14]);
            window.simulate_mouse_move(point(px(560.), px(540.)), cx);
            Ok(())
        }),
    },
    Scene {
        name: "tree-rename",
        size: WIDE,
        setup: |view, root, _, cx| {
            mode(view, cx, ViewMode::Tree);
            let path = root.join("Projets");
            act(view, cx, vec![Action::ToggleTreeExpand(path)]);
            Ok(())
        },
        then: Some(|view, _, window, cx| {
            select_rows(view, cx, &[9]);
            rename(view, window, cx);
            Ok(())
        }),
    },
    Scene {
        name: "tree-split",
        size: (900., 620.),
        setup: |view, root, _, cx| {
            narrow_split(view, cx, root.join("Projets"), ViewMode::Tree);
            let path = root.join("Projets/Application mobile");
            act(view, cx, vec![Action::ToggleTreeExpand(path)]);
            Ok(())
        },
        then: Some(|view, _, _, cx| {
            select_rows(view, cx, &[1, 2]);
            Ok(())
        }),
    },
    Scene {
        name: "photos",
        size: WIDE,
        setup: |view, root, _, cx| {
            go(view, cx, root.join("Photos"));
            mode(view, cx, ViewMode::Grid);
            Ok(())
        },
        then: Some(|view, _, _, cx| select(view, cx, "Dune au crépuscule.png")),
    },
    Scene {
        name: "inspector",
        size: WIDE,
        setup: |view, root, _, cx| {
            go(view, cx, root.join("Photos"));
            mode(view, cx, ViewMode::Grid);
            Ok(())
        },
        then: Some(|view, root, _, cx| {
            select(view, cx, "Dune au crépuscule.png")?;
            preview(view, cx, root.join("Photos").join("Dune au crépuscule.png"));
            Ok(())
        }),
    },
    Scene {
        name: "inspector-text",
        size: WIDE,
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::Details);
            Ok(())
        },
        then: Some(|view, root, _, cx| {
            select(view, cx, "Notes de réunion.md")?;
            preview(view, cx, root.join("Notes de réunion.md"));
            Ok(())
        }),
    },
    Scene {
        name: "inspector-code",
        size: WIDE,
        setup: |view, root, _, cx| {
            go(view, cx, root.join("Projets/Site vitrine"));
            mode(view, cx, ViewMode::Details);
            Ok(())
        },
        then: Some(|view, root, _, cx| {
            select(view, cx, "export.py")?;
            preview(view, cx, root.join("Projets/Site vitrine/export.py"));
            Ok(())
        }),
    },
    Scene {
        name: "inspector-table",
        size: WIDE,
        setup: |view, root, _, cx| {
            go(view, cx, root.join("Projets/Site vitrine"));
            mode(view, cx, ViewMode::Details);
            Ok(())
        },
        then: Some(|view, root, _, cx| {
            select(view, cx, "audience.csv")?;
            preview(view, cx, root.join("Projets/Site vitrine/audience.csv"));
            Ok(())
        }),
    },
    Scene {
        name: "inspector-folder",
        size: WIDE,
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::Grid);
            Ok(())
        },
        then: Some(|view, root, _, cx| {
            select(view, cx, "Projets")?;
            preview(view, cx, root.join("Projets"));
            Ok(())
        }),
    },
    Scene {
        name: "inspector-several",
        size: WIDE,
        setup: |view, root, _, cx| {
            go(view, cx, root.join("Photos"));
            mode(view, cx, ViewMode::Grid);
            Ok(())
        },
        then: Some(|view, _, _, cx| {
            view.update(cx, |app, cx| {
                let tab = app.state.focused_tile;
                if let Some(state) = app.state.tab_states.get_mut(&tab) {
                    state.selection.selected = (0..5).collect();
                }
                app.state.settings.show_inspector = true;
                app.notify_pane(tab, cx);
                cx.notify();
            });
            Ok(())
        }),
    },
    Scene {
        name: "inspector-unknown",
        size: WIDE,
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::Details);
            Ok(())
        },
        then: Some(|view, root, _, cx| {
            let name = "Maquette finale (validée par le client) v12.fig";
            select(view, cx, name)?;
            preview(view, cx, root.join(name));
            Ok(())
        }),
    },
    Scene {
        name: "inspector-error",
        size: WIDE,
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::Details);
            Ok(())
        },
        then: Some(|view, _, _, cx| {
            let reason = "invalid Zip archive: Could not find EOCD";
            show(
                view,
                cx,
                "Budget 2026.xlsx",
                PreviewResult::Error(reason.into()),
            )
        }),
    },
    Scene {
        name: "inspector-audio",
        size: WIDE,
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::Details);
            Ok(())
        },
        then: Some(|view, _, _, cx| {
            let cover = photo([240., 120., 90.], [90., 40., 120.], [20., 20., 50.], 0.5);
            let cover = image::imageops::crop_imm(&cover, 160, 0, 640, 640).to_image();
            show(
                view,
                cx,
                "Interview — version longue.mp3",
                PreviewResult::Audio {
                    title: Some("Interview de septembre".into()),
                    artist: Some("Atelier Nord".into()),
                    album: Some("Conversations".into()),
                    duration_secs: 1932,
                    bitrate: Some(192),
                    cover: Some(ImageData {
                        rgba: cover.into_raw(),
                        width: 640,
                        height: 640,
                    }),
                },
            )
        }),
    },
    Scene {
        name: "inspector-video",
        size: WIDE,
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::Details);
            Ok(())
        },
        then: Some(|view, _, _, cx| {
            let frame = photo([60., 110., 160.], [250., 200., 150.], [20., 50., 60.], 0.35);
            let frame = image::imageops::crop_imm(&frame, 0, 50, 960, 540).to_image();
            show(
                view,
                cx,
                "Démo de l’application.mp4",
                PreviewResult::Image {
                    rgba: frame.into_raw(),
                    width: 960,
                    height: 540,
                    original_width: 960,
                    original_height: 540,
                    exif: vec![
                        ("Resolution".into(), "1920 × 1080".into()),
                        ("Duration".into(), "2:47".into()),
                    ],
                },
            )
        }),
    },
    Scene {
        name: "inspector-pdf",
        size: WIDE,
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::Details);
            Ok(())
        },
        then: Some(|view, _, _, cx| show(view, cx, "Rapport annuel.pdf", pdf_page())),
    },
    Scene {
        name: "inspector-narrow",
        size: (960., 640.),
        setup: |view, root, _, cx| {
            go(view, cx, root.join("Photos"));
            mode(view, cx, ViewMode::Grid);
            Ok(())
        },
        then: Some(|view, root, _, cx| {
            view.update(cx, |app, _| {
                app.state.settings.inspector_width = 200.;
                let photo = root.join("Photos/Fjord.png");
                app.state.tag_cache.assign_local(TagId(-2), &[photo]);
            });
            select(view, cx, "Fjord.png")?;
            preview(view, cx, root.join("Photos/Fjord.png"));
            Ok(())
        }),
    },
    Scene {
        name: "quick-look-image",
        size: WIDE,
        setup: |view, root, _, cx| {
            go(view, cx, root.join("Photos"));
            mode(view, cx, ViewMode::Grid);
            Ok(())
        },
        then: Some(|view, _, window, cx| {
            focus_root(view, window, cx);
            select(view, cx, "Désert blanc.png")?;
            key("space", window, cx)?;
            draw(window, cx);
            if let Some(look) = view.read(cx).quick_look.clone() {
                let app = Some("Photos".into());
                look.update(cx, |look, _| look.opens_with.insert("png".into(), app));
            }
            // An arrow goes on to the next picture, in the view behind too.
            key("right", window, cx)?;
            let app = view.read(cx);
            let next = app.selected_paths().pop().context("no selection")?;
            anyhow::ensure!(
                app.quick_look_open && next.ends_with("Dune au crépuscule.png"),
                "{next:?}"
            );
            Ok(())
        }),
    },
    Scene {
        name: "quick-look-text",
        size: WIDE,
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::Details);
            Ok(())
        },
        then: Some(|view, _, _, cx| {
            select(view, cx, "Notes de réunion.md")?;
            quick_look(view, cx);
            Ok(())
        }),
    },
    Scene {
        name: "quick-look-code",
        size: WIDE,
        setup: |view, root, _, cx| {
            go(view, cx, root.join("Projets/Site vitrine"));
            mode(view, cx, ViewMode::Details);
            Ok(())
        },
        then: Some(|view, _, _, cx| {
            select(view, cx, "export.py")?;
            quick_look(view, cx);
            Ok(())
        }),
    },
    Scene {
        name: "quick-look-folder",
        size: WIDE,
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::Grid);
            Ok(())
        },
        then: Some(|view, _, _, cx| {
            select(view, cx, "Projets")?;
            quick_look(view, cx);
            Ok(())
        }),
    },
    Scene {
        name: "quick-look-audio",
        size: WIDE,
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::Details);
            Ok(())
        },
        then: Some(|view, _, _, cx| {
            show(
                view,
                cx,
                "Interview — version longue.mp3",
                PreviewResult::Audio {
                    title: Some("Interview de septembre".into()),
                    artist: Some("Atelier Nord".into()),
                    album: None,
                    duration_secs: 1932,
                    bitrate: Some(192),
                    cover: None,
                },
            )?;
            quick_look(view, cx);
            Ok(())
        }),
    },
    Scene {
        name: "quick-look-pdf",
        size: WIDE,
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::Details);
            Ok(())
        },
        then: Some(|view, _, _, cx| {
            show(view, cx, "Rapport annuel.pdf", pdf_page())?;
            quick_look(view, cx);
            Ok(())
        }),
    },
    Scene {
        name: "split",
        size: WIDE,
        setup: |view, root, _, cx| {
            mode(view, cx, ViewMode::Grid);
            let pane = view.read(cx).state.focused_tile;
            act(
                view,
                cx,
                vec![Action::OpenDirInRightSplit {
                    pane,
                    path: root.join("Photos"),
                }],
            );
            Ok(())
        },
        then: Some(|view, root, _, cx| {
            act(
                view,
                cx,
                vec![Action::NewTabWithPath {
                    pane: view.read(cx).state.focused_tile,
                    path: root.join("Projets"),
                }],
            );
            Ok(())
        }),
    },
    Scene {
        name: "tabs",
        size: WIDE,
        setup: |view, root, _, cx| {
            mode(view, cx, ViewMode::Grid);
            for name in ["Photos", "Projets"] {
                let pane = view.read(cx).state.focused_tile;
                act(
                    view,
                    cx,
                    vec![Action::NewTabWithPath {
                        pane,
                        path: root.join(name),
                    }],
                );
            }
            Ok(())
        },
        then: None,
    },
    Scene {
        name: "tabs-crowded",
        size: (900., 620.),
        setup: |view, root, _, cx| {
            for name in [
                "Photos", "Projets", "Musique", "Copies", "Factures", "Vide", "Photos", "Projets",
            ] {
                let pane = view.read(cx).state.focused_tile;
                let path = root.join(name);
                act(view, cx, vec![Action::NewTabWithPath { pane, path }]);
            }
            let middle = view.read(cx).state.all_pane_tile_ids()[4];
            act(view, cx, vec![Action::FocusTab(middle)]);
            Ok(())
        },
        then: None,
    },
    Scene {
        name: "collapsed",
        size: (900., 620.),
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::Grid);
            act(view, cx, vec![Action::ToggleSidebar]);
            Ok(())
        },
        then: None,
    },
    // A sidebar that was only peeking, kept open: it does not move, the panes do.
    Scene {
        name: "sidebar-kept",
        size: (900., 620.),
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::Grid);
            let peek = Action::SetSidebarPeek(true);
            act(view, cx, vec![Action::ToggleSidebar, peek]);
            Ok(())
        },
        then: Some(|view, _, _, cx| {
            act(view, cx, vec![Action::ToggleSidebar]);
            Ok(())
        }),
    },
    Scene {
        name: "no-sidebar",
        size: (900., 620.),
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::Details);
            act(view, cx, vec![Action::ToggleSidebar]);
            Ok(())
        },
        then: None,
    },
    Scene {
        name: "empty",
        size: (900., 620.),
        setup: |view, root, _, cx| {
            go(view, cx, root.join("Vide"));
            Ok(())
        },
        then: None,
    },
    Scene {
        name: "denied",
        size: (900., 620.),
        setup: |view, _, _, cx| {
            go(view, cx, "/private/var/root".into());
            Ok(())
        },
        then: None,
    },
    Scene {
        name: "context-menu",
        size: WIDE,
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::Details);
            Ok(())
        },
        then: Some(|view, root, window, cx| {
            select(view, cx, "Budget 2026.xlsx")?;
            let path = root.join("Budget 2026.xlsx");
            view.update(cx, |app, cx| {
                app.open_ctx_menu(vec![path], point(px(520.), px(260.)), window, cx);
                cx.notify();
            });
            Ok(())
        }),
    },
    Scene {
        name: "context-background",
        size: WIDE,
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::Grid);
            Ok(())
        },
        then: Some(|view, root, window, cx| {
            let dir = root.to_path_buf();
            view.update(cx, |app, cx| {
                app.open_background_ctx_menu(Some(dir), point(px(620.), px(240.)), window, cx);
            });
            draw(window, cx);
            diagnostic::open_submenu(view, &rust_i18n::t!("ctx_view"), false, cx)
        }),
    },
    Scene {
        name: "context-submenu",
        size: WIDE,
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::Details);
            Ok(())
        },
        then: Some(|view, root, window, cx| {
            select(view, cx, "Projets")?;
            let path = root.join("Projets");
            view.update(cx, |app, cx| {
                app.state
                    .tag_cache
                    .assign_local(TagId(-3), std::slice::from_ref(&path));
                app.open_ctx_menu(vec![path], point(px(420.), px(150.)), window, cx);
            });
            draw(window, cx);
            diagnostic::open_submenu(view, &rust_i18n::t!("sidebar_tags"), true, cx)
        }),
    },
    Scene {
        name: "context-filter",
        size: WIDE,
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::Details);
            Ok(())
        },
        then: Some(|view, root, window, cx| {
            select(view, cx, "Budget 2026.xlsx")?;
            let path = root.join("Budget 2026.xlsx");
            diagnostic::open_waiting_for_shell(view, path, window, cx)?;
            diagnostic::shell_answers(view, cx);
            draw(window, cx);
            type_text("co", window, cx)
        }),
    },
    Scene {
        name: "context-shell",
        size: WIDE,
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::Details);
            Ok(())
        },
        then: Some(|view, root, window, cx| {
            select(view, cx, "Budget 2026.xlsx")?;
            let path = root.join("Budget 2026.xlsx");
            diagnostic::open_waiting_for_shell(view, path, window, cx)?;
            draw(window, cx);
            diagnostic::open_submenu(view, &rust_i18n::t!("open_with"), false, cx)?;
            draw(window, cx);
            // The answer comes once "Open with" is open: no row may move.
            diagnostic::shell_answers(view, cx);
            Ok(())
        }),
    },
    Scene {
        name: "context-short",
        size: (900., 400.),
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::Details);
            Ok(())
        },
        then: Some(|view, root, window, cx| {
            select(view, cx, "Site web.zip")?;
            let path = root.join("Site web.zip");
            diagnostic::open_waiting_for_shell(view, path, window, cx)?;
            diagnostic::shell_answers(view, cx);
            draw(window, cx);
            // The last row, out of sight until the arrow key brings it.
            key("up", window, cx)?;
            key("right", window, cx)
        }),
    },
    Scene {
        name: "launcher",
        size: WIDE,
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::Grid);
            Ok(())
        },
        then: Some(|_, _, window, cx| {
            click_control("sidebar-atlas-trigger", window, cx)?;
            menu_by_keyboard(window, cx)
        }),
    },
    Scene {
        name: "goto",
        size: WIDE,
        setup: |view, root, _, cx| {
            for folder in [
                "Projets/Site vitrine",
                "Musique",
                "Factures/2026",
                "Photos",
                "",
            ] {
                go(view, cx, root.join(folder));
            }
            Ok(())
        },
        then: Some(|view, root, window, cx| {
            search(view, root, window, cx);
            Ok(())
        }),
    },
    Scene {
        name: "goto-results",
        size: WIDE,
        setup: |view, root, window, cx| {
            search(view, root, window, cx);
            Ok(())
        },
        then: Some(|_, _, window, cx| type_text("pro", window, cx)),
    },
    Scene {
        name: "goto-places",
        size: WIDE,
        setup: |view, root, window, cx| {
            search(view, root, window, cx);
            Ok(())
        },
        then: Some(|_, _, window, cx| type_text("mus", window, cx)),
    },
    Scene {
        name: "goto-none",
        size: WIDE,
        setup: |view, root, window, cx| {
            search(view, root, window, cx);
            Ok(())
        },
        then: Some(|_, _, window, cx| type_text("Voyage à Lisbonne", window, cx)),
    },
    Scene {
        name: "goto-contents",
        size: WIDE,
        setup: |view, root, window, cx| {
            view.update(cx, |app, _| {
                app.state.profiles.active_mut().search_in_content = true;
            });
            search(view, root, window, cx);
            Ok(())
        },
        then: Some(|_, _, window, cx| type_text("maquette", window, cx)),
    },
    Scene {
        name: "commands",
        size: WIDE,
        setup: |view, _, window, cx| {
            focus_root(view, window, cx);
            act(view, cx, vec![Action::OpenPalette]);
            Ok(())
        },
        then: None,
    },
    Scene {
        name: "commands-search",
        size: WIDE,
        setup: |view, _, window, cx| {
            focus_root(view, window, cx);
            act(view, cx, vec![Action::OpenPalette]);
            Ok(())
        },
        then: Some(|_, _, window, cx| type_text("onglet", window, cx)),
    },
    Scene {
        name: "commands-none",
        size: WIDE,
        setup: |view, _, window, cx| {
            focus_root(view, window, cx);
            act(view, cx, vec![Action::OpenPalette]);
            Ok(())
        },
        then: Some(|_, _, window, cx| type_text("zzzz", window, cx)),
    },
    // Tab spells out every command; a shortcut is being recorded that another one has.
    Scene {
        name: "commands-shortcut",
        size: WIDE,
        setup: |view, _, window, cx| {
            focus_root(view, window, cx);
            act(view, cx, vec![Action::OpenPalette]);
            Ok(())
        },
        then: Some(|view, _, window, cx| {
            key("tab", window, cx)?;
            act(
                view,
                cx,
                vec![Action::StartCommandShortcutCapture("tab.new".into())],
            );
            view.update(cx, |app, cx| {
                app.command_shortcut_conflict = Some("tab.close".into());
                cx.notify();
            });
            Ok(())
        }),
    },
    Scene {
        name: "ext-palette",
        size: WIDE,
        setup: |view, _, window, cx| {
            focus_root(view, window, cx);
            view.update(cx, |app, cx| {
                let overlay = &mut app.state.overlay;
                overlay.show_ext_palette = true;
                overlay.ext_palette_items = ["Material", "Seti", "Minimal", "Contrasté"]
                    .map(str::to_string)
                    .to_vec();
                overlay.ext_palette_state.reset();
                cx.notify();
            });
            Ok(())
        },
        then: None,
    },
    Scene {
        name: "settings",
        size: WIDE,
        setup: |view, _, window, cx| settings(view, Category::General, window, cx),
        then: None,
    },
    Scene {
        name: "settings-appearance",
        size: WIDE,
        setup: |view, _, window, cx| settings(view, Category::Appearance, window, cx),
        then: None,
    },
    Scene {
        name: "settings-accent",
        size: WIDE,
        setup: |view, _, window, cx| {
            view.update(cx, |app, _| {
                app.state.settings.accent_override = Some("#7A4FD6".into());
                app.theme_dirty = true;
            });
            settings(view, Category::Appearance, window, cx)
        },
        then: Some(|view, _, window, cx| type_hex(view, "0E8F6E", window, cx)),
    },
    Scene {
        name: "settings-icon",
        size: WIDE,
        setup: |view, _, window, cx| {
            wear(view, "folder", Some(crate::app_icon::ACCENT), cx);
            settings_at(view, "app-icon", window, cx)
        },
        then: None,
    },
    Scene {
        name: "settings-icon-mixed",
        size: WIDE,
        setup: |view, _, window, cx| {
            wear(view, "globe", Some("#7A4FD6"), cx);
            settings_at(view, "app-icon-color", window, cx)
        },
        then: Some(|view, _, window, cx| type_hex(view, "0E8F6E", window, cx)),
    },
    Scene {
        name: "settings-icon-search",
        size: WIDE,
        setup: |view, _, window, cx| {
            wear(view, "folder", None, cx);
            settings(view, Category::General, window, cx)
        },
        then: Some(|_, _, window, cx| type_text("icône", window, cx)),
    },
    Scene {
        name: "settings-profile",
        size: WIDE,
        setup: |view, _, window, cx| settings(view, Category::Profile, window, cx),
        then: None,
    },
    Scene {
        name: "settings-profile-keys",
        size: WIDE,
        setup: |view, _, window, cx| settings(view, Category::Profile, window, cx),
        then: Some(profile_by_keyboard),
    },
    Scene {
        name: "settings-files",
        size: WIDE,
        setup: |view, _, window, cx| settings(view, Category::Files, window, cx),
        then: None,
    },
    Scene {
        name: "settings-files-end",
        size: WIDE,
        setup: |view, _, window, cx| settings(view, Category::Files, window, cx),
        // From the first page into its rows, then up: the arrows wrap to the last one.
        then: Some(|_, _, window, cx| {
            key("tab", window, cx)?;
            key("up", window, cx)
        }),
    },
    Scene {
        name: "settings-layout",
        size: WIDE,
        setup: |view, _, window, cx| settings(view, Category::Layout, window, cx),
        then: None,
    },
    Scene {
        name: "settings-performance",
        size: WIDE,
        setup: |view, _, window, cx| settings(view, Category::Performance, window, cx),
        then: None,
    },
    Scene {
        name: "settings-about",
        size: WIDE,
        setup: |view, _, window, cx| settings(view, Category::About, window, cx),
        then: None,
    },
    Scene {
        name: "settings-small",
        size: (720., 460.),
        setup: |view, _, window, cx| settings(view, Category::Appearance, window, cx),
        then: None,
    },
    Scene {
        name: "settings-search",
        size: WIDE,
        setup: |view, _, window, cx| settings(view, Category::General, window, cx),
        then: Some(|_, _, window, cx| type_text("apercu", window, cx)),
    },
    Scene {
        name: "settings-empty",
        size: WIDE,
        setup: |view, _, window, cx| settings(view, Category::General, window, cx),
        then: Some(|_, _, window, cx| type_text("zzzz", window, cx)),
    },
    Scene {
        name: "settings-menu",
        size: WIDE,
        setup: |view, _, window, cx| settings_at(view, "default-sort", window, cx),
        then: Some(|_, _, window, cx| key("enter", window, cx)),
    },
    Scene {
        name: "settings-fonts",
        size: WIDE,
        setup: |view, _, window, cx| settings_at(view, "font-family", window, cx),
        then: Some(|_, _, window, cx| {
            key("enter", window, cx)?;
            type_text("a", window, cx)
        }),
    },
    Scene {
        name: "settings-shortcuts",
        size: WIDE,
        setup: |view, _, window, cx| settings_at(view, "shortcuts", window, cx),
        then: None,
    },
    Scene {
        name: "settings-recording",
        size: WIDE,
        setup: |view, _, window, cx| settings_at(view, "shortcuts", window, cx),
        then: Some(|_, _, window, cx| key("enter", window, cx)),
    },
    Scene {
        name: "settings-conflict",
        size: WIDE,
        setup: |view, _, window, cx| settings_at(view, "shortcuts", window, cx),
        then: Some(|_, _, window, cx| {
            key("enter", window, cx)?;
            // Renames, by default.
            key("f2", window, cx)
        }),
    },
    Scene {
        name: "settings-keyboard",
        size: WIDE,
        setup: |view, _, window, cx| {
            settings(view, Category::General, window, cx)?;
            // The field is made by the first frame and gets the keyboard with the second.
            draw(window, cx);
            draw(window, cx);
            type_text("zoom", window, cx)
        },
        then: Some(settings_by_keyboard),
    },
    Scene {
        name: "theme-picker",
        size: WIDE,
        setup: |view, _, window, cx| settings_at(view, "theme", window, cx),
        then: Some(|_, _, window, cx| {
            window.simulate_mouse_move(point(px(4.), px(4.)), cx);
            Ok(())
        }),
    },
    Scene {
        name: "theme-editor-start",
        size: WIDE,
        setup: |view, _, window, cx| settings_at(view, "theme-editor", window, cx),
        then: None,
    },
    Scene {
        name: "filter",
        size: WIDE,
        setup: |view, _, window, cx| {
            mode(view, cx, ViewMode::Details);
            focus_root(view, window, cx);
            Ok(())
        },
        then: Some(|view, _, window, cx| {
            key("ctrl-f", window, cx)?;
            // The very next frame shows the field, with the keyboard.
            window.draw(cx).clear(cx);
            anyhow::ensure!(
                !view.read(cx).focus_handle.is_focused(window),
                "the filter opened without the keyboard"
            );
            type_text("bud", window, cx)
        }),
    },
    Scene {
        name: "properties",
        size: WIDE,
        setup: |view, root, _, cx| {
            select(view, cx, "Budget 2026.xlsx")?;
            properties(view, cx, root, &["Budget 2026.xlsx"]);
            Ok(())
        },
        then: Some(|view, root, _, cx| {
            view.update(cx, |app, cx| {
                let tags = vec![TagId(-1), TagId(-3)];
                let path = root.join("Budget 2026.xlsx");
                app.state.tag_cache.for_path.insert(path, tags);
                cx.notify();
            });
            Ok(())
        }),
    },
    Scene {
        name: "properties-tags",
        size: WIDE,
        setup: |view, root, _, cx| {
            properties(view, cx, root, &["Budget 2026.xlsx"]);
            Ok(())
        },
        then: Some(|view, root, window, cx| {
            view.update(cx, |app, cx| {
                let paths = vec![root.join("Budget 2026.xlsx")];
                app.open_tag_picker(point(px(560.), px(470.)), paths, window, cx);
            });
            Ok(())
        }),
    },
    Scene {
        name: "properties-small",
        size: SMALL,
        setup: |view, root, _, cx| {
            properties(view, cx, root, &["Budget 2026.xlsx"]);
            Ok(())
        },
        then: None,
    },
    Scene {
        name: "properties-folder",
        size: WIDE,
        setup: |view, root, _, cx| {
            properties(view, cx, root, &["Projets"]);
            Ok(())
        },
        then: None,
    },
    Scene {
        name: "properties-multi",
        size: WIDE,
        setup: |view, root, _, cx| {
            let names = [
                "Photos/Fjord.png",
                "Présentation produit.pptx",
                "Maquette finale (validée par le client) v12.fig",
                "Factures",
                "Rapport annuel.pdf",
                "Interview — version longue.mp3",
                "prototype.py",
                "Site web.zip",
            ];
            properties(view, cx, root, &names);
            Ok(())
        },
        then: None,
    },
    Scene {
        name: "create-tag",
        size: WIDE,
        setup: |view, _, _, cx| {
            act(
                view,
                cx,
                vec![Action::OpenCreateTagOverlay { global: true }],
            );
            Ok(())
        },
        then: None,
    },
    Scene {
        name: "delete-forever",
        size: WIDE,
        setup: |view, root, _, cx| {
            let paths = vec![root.join("Rapport annuel.pdf")];
            let to_trash = false;
            act(view, cx, vec![Action::Delete { paths, to_trash }]);
            Ok(())
        },
        then: None,
    },
    Scene {
        name: "delete-forever-many",
        size: WIDE,
        setup: |view, root, _, cx| {
            let names = ["Site web.zip", "Rapport annuel.pdf", "Budget 2026.xlsx"];
            let paths = names.map(|name| root.join(name)).to_vec();
            let to_trash = false;
            act(view, cx, vec![Action::Delete { paths, to_trash }]);
            Ok(())
        },
        then: None,
    },
    Scene {
        name: "empty-bin",
        size: WIDE,
        setup: |view, _, _, cx| {
            act(view, cx, vec![Action::EmptyRecycleBin]);
            Ok(())
        },
        then: None,
    },
    Scene {
        name: "conflict",
        size: WIDE,
        setup: |view, root, _, cx| {
            let dest = root.join("Copies");
            let old = std::fs::File::options()
                .write(true)
                .open(dest.join("Budget 2026.xlsx"))?;
            old.set_modified(std::time::SystemTime::now() - Duration::from_secs(3 * 86_400))?;
            copy(view, cx, root, &["Budget 2026.xlsx"], dest);
            Ok(())
        },
        then: None,
    },
    Scene {
        name: "conflict-many",
        size: WIDE,
        setup: |view, root, _, cx| {
            let names = ["Site web.zip", "Rapport annuel.pdf", "Budget 2026.xlsx"];
            copy(view, cx, root, &names, root.join("Copies"));
            Ok(())
        },
        then: None,
    },
    Scene {
        name: "conflict-folder",
        size: WIDE,
        setup: |view, root, _, cx| {
            let dest = root.with_file_name("Disque externe");
            std::fs::create_dir_all(dest.join("Photos"))?;
            copy(view, cx, root, &["Photos"], dest);
            Ok(())
        },
        then: None,
    },
    Scene {
        name: "toasts",
        size: WIDE,
        setup: |view, _, _, cx| {
            view.update(cx, |app, cx| {
                app.toast_info("3 éléments copiés dans « Projets »".to_string());
                app.toast_error("Impossible d’ouvrir « Archive.zip »".to_string());
                cx.notify();
            });
            Ok(())
        },
        then: None,
    },
    Scene {
        name: "toast",
        size: WIDE,
        setup: |view, _, _, cx| {
            view.update(cx, |app, cx| {
                let error = OpError {
                    path: "Photos de vacances".into(),
                    kind: OpErrorKind::NotEnoughSpace {
                        needed: "12,4 Go".into(),
                        free: "3,1 Go".into(),
                    },
                };
                app.toast_error(crate::app::ops::op_error_text(&error));
                cx.notify();
            });
            Ok(())
        },
        then: Some(|_, _, window, cx| {
            window.simulate_mouse_move(point(px(1010.), px(140.)), cx);
            Ok(())
        }),
    },
    Scene {
        name: "toasts-many",
        size: WIDE,
        setup: |view, _, _, cx| {
            view.update(cx, |app, cx| {
                app.toast_info("Le thème d’icônes est appliqué".to_string());
                app.toast_error(
                    "« Interview — version longue.mp3 » est utilisé par un autre programme."
                        .to_string(),
                );
                app.toast_info(rust_i18n::t!("sidebar_bookmark_removed").into_owned());
                app.toast_info("Atlas 0.4 est disponible".to_string());
                if let Some(toast) = app.state.overlay.op_errors.back_mut() {
                    toast.link = Some(("Télécharger".into(), String::new()));
                }
                cx.notify();
            });
            Ok(())
        },
        then: None,
    },
    Scene {
        name: "batch-rename",
        size: WIDE,
        setup: |view, _, _, cx| {
            act(view, cx, vec![Action::SelectAll, Action::OpenBatchRename]);
            Ok(())
        },
        then: Some(|_, _, window, cx| {
            type_text("de ", window, cx)?;
            key("tab", window, cx)?;
            type_text("d_", window, cx)
        }),
    },
    Scene {
        name: "batch-add",
        size: WIDE,
        setup: |view, root, _, cx| {
            go(view, cx, root.join("Photos"));
            Ok(())
        },
        then: Some(|view, _, window, cx| {
            act(view, cx, vec![Action::SelectAll, Action::OpenBatchRename]);
            draw(window, cx);
            draw(window, cx);
            key("ctrl-tab", window, cx)?;
            draw(window, cx);
            type_text(" Islande", window, cx)
        }),
    },
    Scene {
        name: "batch-number",
        size: WIDE,
        setup: |view, root, _, cx| {
            go(view, cx, root.join("Photos"));
            Ok(())
        },
        then: Some(|view, _, window, cx| {
            act(view, cx, vec![Action::SelectAll, Action::OpenBatchRename]);
            draw(window, cx);
            draw(window, cx);
            key("ctrl-tab", window, cx)?;
            draw(window, cx);
            key("ctrl-tab", window, cx)
        }),
    },
    Scene {
        name: "batch-conflict",
        size: WIDE,
        setup: |view, root, _, cx| {
            go(view, cx, root.join("Photos"));
            Ok(())
        },
        then: Some(|view, _, window, cx| {
            act(view, cx, vec![Action::SelectAll, Action::OpenBatchRename]);
            draw(window, cx);
            draw(window, cx);
            type_text("Fjord", window, cx)?;
            key("tab", window, cx)?;
            type_text("Forêt", window, cx)
        }),
    },
    Scene {
        name: "getting-started",
        size: WIDE,
        setup: welcome::<0>,
        then: None,
    },
    Scene {
        name: "welcome-profile",
        size: WIDE,
        setup: welcome::<1>,
        then: None,
    },
    Scene {
        name: "welcome-look",
        size: WIDE,
        setup: welcome::<2>,
        then: None,
    },
    Scene {
        name: "welcome-icon",
        size: WIDE,
        setup: |view, directory, window, cx| {
            wear(view, "folder", None, cx);
            welcome::<3>(view, directory, window, cx)
        },
        then: None,
    },
    Scene {
        name: "welcome-view",
        size: WIDE,
        setup: welcome::<4>,
        then: None,
    },
    Scene {
        name: "welcome-ready",
        size: WIDE,
        setup: welcome::<5>,
        then: None,
    },
    Scene {
        name: "welcome-keys",
        size: WIDE,
        setup: welcome::<0>,
        // Continue, type a name, continue, pick the dark look, continue, pick the second icon,
        // continue, pick the third view, then reach a button with Tab.
        then: Some(|_, _, window, cx| {
            let press = |keys: &str, window: &mut Window, cx: &mut gpui::App| {
                window.draw(cx).clear(cx);
                key(keys, window, cx)
            };
            press("enter", window, cx)?;
            window.draw(cx).clear(cx);
            type_text("Studio", window, cx)?;
            for keys in ["enter", "3", "right", "2", "enter", "3", "tab", "tab"] {
                press(keys, window, cx)?;
            }
            Ok(())
        }),
    },
    Scene {
        name: "guide",
        size: WIDE,
        setup: guide::<0>,
        then: None,
    },
    Scene {
        name: "guide-commands",
        size: WIDE,
        setup: guide::<1>,
        then: None,
    },
    Scene {
        name: "guide-views",
        size: WIDE,
        setup: guide::<2>,
        then: None,
    },
    Scene {
        name: "guide-panes",
        size: WIDE,
        setup: guide::<3>,
        then: None,
    },
    Scene {
        name: "guide-convert",
        size: WIDE,
        setup: guide::<4>,
        then: None,
    },
    Scene {
        name: "guide-analyze",
        size: WIDE,
        setup: guide::<5>,
        then: None,
    },
    Scene {
        name: "guide-vault",
        size: WIDE,
        setup: guide::<6>,
        then: None,
    },
    Scene {
        name: "guide-tags",
        size: WIDE,
        setup: guide::<7>,
        then: None,
    },
    Scene {
        name: "guide-cloud",
        size: WIDE,
        setup: guide::<8>,
        then: None,
    },
    Scene {
        name: "guide-themes",
        size: WIDE,
        setup: guide::<9>,
        then: None,
    },
    Scene {
        name: "guide-extensions",
        size: WIDE,
        setup: guide::<10>,
        then: None,
    },
    Scene {
        name: "guide-keys",
        size: WIDE,
        setup: guide::<0>,
        then: Some(|_, _, window, cx| {
            for keys in ["down", "down", "enter"] {
                key(keys, window, cx)?;
                window.draw(cx).clear(cx);
            }
            Ok(())
        }),
    },
    Scene {
        name: "coach-search",
        size: WIDE,
        setup: coach::<0, 0>,
        then: None,
    },
    Scene {
        name: "coach-views",
        size: WIDE,
        setup: coach::<2, 0>,
        then: None,
    },
    Scene {
        name: "coach-preview",
        size: WIDE,
        setup: coach::<2, 3>,
        then: None,
    },
    Scene {
        name: "coach-panes",
        size: WIDE,
        setup: coach::<3, 1>,
        then: None,
    },
    Scene {
        name: "coach-drives",
        size: WIDE,
        setup: coach::<5, 0>,
        then: None,
    },
    Scene {
        name: "coach-tags",
        size: WIDE,
        setup: coach::<7, 0>,
        then: None,
    },
    // The first step opens a dialog: the next one, which points at the sidebar, waits.
    Scene {
        name: "coach-waits",
        size: WIDE,
        setup: coach::<7, 0>,
        then: Some(|view, _, _, cx| {
            act(
                view,
                cx,
                vec![Action::OpenCreateTagOverlay { global: false }],
            );
            Ok(())
        }),
    },
    Scene {
        name: "coach-returns",
        size: WIDE,
        setup: |view, directory, window, cx| {
            coach::<7, 0>(view, directory, window, cx)?;
            act(
                view,
                cx,
                vec![Action::OpenCreateTagOverlay { global: false }],
            );
            Ok(())
        },
        then: Some(|view, _, _, cx| {
            act(view, cx, vec![Action::CloseCreateTagOverlay]);
            Ok(())
        }),
    },
    Scene {
        name: "coach-cloud",
        size: WIDE,
        setup: coach::<8, 0>,
        then: None,
    },
    Scene {
        name: "coach-settings",
        size: WIDE,
        setup: coach::<9, 0>,
        then: None,
    },
    Scene {
        name: "coach-icons",
        size: WIDE,
        setup: coach::<9, 2>,
        then: None,
    },
    Scene {
        name: "coach-palette",
        size: WIDE,
        setup: coach::<1, 0>,
        then: Some(|view, _, _, cx| {
            act(view, cx, vec![Action::OpenPalette]);
            Ok(())
        }),
    },
    Scene {
        name: "coach-theme",
        size: WIDE,
        setup: coach::<9, 0>,
        then: Some(|view, _, _, cx| {
            act(view, cx, vec![Action::OpenSettings]);
            Ok(())
        }),
    },
    Scene {
        name: "welcome-other-theme",
        size: WIDE,
        setup: |view, directory, window, cx| {
            other_theme(view, cx);
            welcome::<2>(view, directory, window, cx)
        },
        then: None,
    },
    Scene {
        name: "guide-other-theme",
        size: WIDE,
        setup: |view, directory, window, cx| {
            other_theme(view, cx);
            guide::<2>(view, directory, window, cx)
        },
        then: None,
    },
    Scene {
        name: "welcome-small",
        size: (900., 560.),
        setup: welcome::<2>,
        then: None,
    },
    Scene {
        name: "guide-small",
        size: (900., 560.),
        setup: guide::<2>,
        then: None,
    },
    Scene {
        name: "extensions",
        size: WIDE,
        setup: |view, _, _, cx| {
            act(view, cx, vec![Action::OpenExtManager]);
            Ok(())
        },
        then: None,
    },
    Scene {
        name: "ext-store",
        size: WIDE,
        setup: |view, _, _, cx| {
            open_extensions(view, cx, None);
            Ok(())
        },
        then: None,
    },
    Scene {
        name: "ext-details",
        size: WIDE,
        setup: |view, _, _, cx| {
            open_extensions(view, cx, None);
            Ok(())
        },
        then: Some(|view, _, _, cx| {
            open_extensions(view, cx, Some("icon-manager"));
            Ok(())
        }),
    },
    Scene {
        name: "ext-unreachable",
        size: WIDE,
        setup: |view, _, _, cx| {
            open_extensions(view, cx, None);
            view.update(cx, |app, _| app.state.ext.remote = None);
            Ok(())
        },
        then: None,
    },
    Scene {
        name: "hover",
        size: WIDE,
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::Grid);
            Ok(())
        },
        then: Some(|_, _, window, cx| {
            window.simulate_mouse_move(point(px(620.), px(160.)), cx);
            Ok(())
        }),
    },
    Scene {
        name: "hover-close",
        size: WIDE,
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::Grid);
            Ok(())
        },
        then: Some(|_, _, window, cx| {
            window.simulate_mouse_move(point(px(1196.), px(4.)), cx);
            Ok(())
        }),
    },
    Scene {
        name: "hover-maximize",
        size: WIDE,
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::Grid);
            Ok(())
        },
        then: Some(|_, _, window, cx| {
            window.simulate_mouse_move(point(px(1136.), px(30.)), cx);
            Ok(())
        }),
    },
    Scene {
        name: "multi",
        size: WIDE,
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::Details);
            Ok(())
        },
        then: Some(|view, _, _, cx| {
            view.update(cx, |app, cx| {
                let tab = app.state.focused_tile;
                if let Some(state) = app.state.tab_states.get_mut(&tab) {
                    state.selection.selected = [2, 3, 4, 8, 12, 13].into_iter().collect();
                }
                app.notify_pane(tab, cx);
            });
            Ok(())
        }),
    },
    Scene {
        name: "view-options",
        size: WIDE,
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::Grid);
            Ok(())
        },
        then: Some(|_, _, window, cx| {
            let at = point(px(1168.), px(72.));
            mouse_down(at, window, cx);
            mouse_up(at, window, cx);
            menu_by_keyboard(window, cx)
        }),
    },
    Scene {
        name: "section-menu",
        size: WIDE,
        // The menu is made once the click has been dealt with.
        setup: |view, _, window, cx| {
            mode(view, cx, ViewMode::Grid);
            let (position, button) = (point(px(50.), px(408.)), gpui::MouseButton::Right);
            window.simulate_mouse_move(position, cx);
            window.dispatch_event(
                gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                    position,
                    button,
                    modifiers: Default::default(),
                    click_count: 1,
                    first_mouse: false,
                }),
                cx,
            );
            Ok(())
        },
        then: Some(|_, _, window, cx| menu_by_keyboard(window, cx)),
    },
    Scene {
        name: "type-filter",
        size: WIDE,
        setup: |view, _, window, cx| {
            mode(view, cx, ViewMode::Details);
            focus_root(view, window, cx);
            Ok(())
        },
        then: Some(|view, _, window, cx| {
            view.update(cx, |app, cx| {
                let pane = app.state.focused_tile;
                app.open_type_filter_menu(pane, point(px(960.), px(130.)), window, cx);
            });
            Ok(())
        }),
    },
    Scene {
        name: "breadcrumb-menu",
        size: WIDE,
        setup: |view, root, _, cx| {
            go(view, cx, root.join("Projets"));
            Ok(())
        },
        then: Some(|view, root, window, cx| {
            let root = root.to_path_buf();
            view.update(cx, |app, cx| {
                let pane = app.state.focused_tile;
                app.open_breadcrumb_menu(pane, root, point(px(697.), px(30.)), window, cx);
            });
            Ok(())
        }),
    },
    Scene {
        name: "tag-picker",
        size: WIDE,
        setup: |view, root, _, cx| {
            select(view, cx, "Rapport annuel.pdf")?;
            preview(view, cx, root.join("Rapport annuel.pdf"));
            Ok(())
        },
        then: Some(|view, root, window, cx| {
            let paths = vec![root.join("Rapport annuel.pdf")];
            view.update(cx, |app, cx| {
                app.state.tag_cache.assign_local(TagId(-1), &paths);
                app.open_tag_picker(point(px(882.), px(746.)), paths, window, cx);
            });
            Ok(())
        }),
    },
    Scene {
        name: "tooltip",
        size: WIDE,
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::Details);
            Ok(())
        },
        then: Some(|_, _, window, cx| {
            window.simulate_mouse_move(point(px(268.), px(22.)), cx);
            Ok(())
        }),
    },
    Scene {
        name: "file-tooltip",
        size: WIDE,
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::Grid);
            Ok(())
        },
        then: Some(|_, _, window, cx| {
            // The card under the pointer first, then its tooltip.
            for x in [350., 352.] {
                window.simulate_mouse_move(point(px(x), px(180.)), cx);
                draw(window, cx);
            }
            Ok(())
        }),
    },
    Scene {
        name: "transfers",
        size: WIDE,
        setup: |view, root, _, cx| {
            view.update(cx, |app, cx| {
                for (kind, name, count, bytes) in [
                    (OpKind::Copy, "Photos", 12, (245_000_000, 1_290_000_000)),
                    (OpKind::Trash, "Musique", 1, (0, 0)),
                ] {
                    let (id, cancel) =
                        app.begin_op(kind, &root.join(name), count, Some(&root.join("Projets")));
                    // The worker that would hold it, so that the operation can be stopped.
                    std::mem::forget(cancel);
                    if let Some(op) = app.state.ops.active_ops.get_mut(&id) {
                        (op.bytes_done, op.bytes_total) = bytes;
                        op.started_at -= Duration::from_secs(9);
                    }
                }
                cx.notify();
            });
            Ok(())
        },
        then: None,
    },
    Scene {
        name: "transfer-done",
        size: WIDE,
        setup: |_, _, _, _| Ok(()),
        then: Some(|view, root, _, cx| {
            end_copy(view, root, &[], cx);
            Ok(())
        }),
    },
    Scene {
        name: "transfer-failed",
        size: WIDE,
        setup: |_, _, _, _| Ok(()),
        then: Some(|view, root, _, cx| {
            let error = OpError {
                path: "Interview — version longue.mp3".into(),
                kind: OpErrorKind::InUse,
            };
            end_copy(view, root, &[error], cx);
            Ok(())
        }),
    },
    #[cfg(feature = "provider-host")]
    Scene {
        name: "transfers-cloud",
        size: WIDE,
        setup: |view, _, _, cx| {
            use atlas_model::cloud_model::TransferState as State;
            follow(
                view,
                cx,
                &[
                    (
                        "Présentation produit.pptx",
                        State::Running,
                        31_000_000,
                        48_000_000,
                    ),
                    (
                        "Séminaire — captation complète.mov",
                        State::Paused,
                        1_900_000_000,
                        6_400_000_000,
                    ),
                    ("Factures 2025.zip", State::Queued, 0, 81_000_000),
                    ("Budget.xlsx", State::Queued, 0, 210_000),
                    (
                        "Contrat.docx",
                        State::Failed("Le serveur n’a pas répondu.".into()),
                        0,
                        0,
                    ),
                ],
            );
            Ok(())
        },
        then: None,
    },
    #[cfg(feature = "provider-host")]
    Scene {
        name: "transfers-reduced",
        size: WIDE,
        setup: |view, _, _, cx| {
            use atlas_model::cloud_model::TransferState as State;
            let transfer = (
                "Présentation produit.pptx",
                State::Running,
                31_000_000,
                48_000_000,
            );
            follow(view, cx, &[transfer]);
            Ok(())
        },
        then: Some(|view, _, _, cx| {
            if let Some(activity) = view.read(cx).activity.clone() {
                activity.update(cx, |activity, cx| {
                    activity.reduced = true;
                    cx.notify();
                });
            }
            Ok(())
        }),
    },
    Scene {
        name: "drag",
        size: WIDE,
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::Grid);
            select_rows(view, cx, &[8, 7, 9]);
            Ok(())
        },
        then: Some(|_, _, window, cx| {
            drag_files((630., 335.), (770., 190.), window, cx);
            Ok(())
        }),
    },
    Scene {
        name: "drag-one",
        size: WIDE,
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::Details);
            select(view, cx, "Rapport annuel.pdf")
        },
        then: Some(|_, _, window, cx| {
            drag_files((330., 498.), (520., 210.), window, cx);
            Ok(())
        }),
    },
    Scene {
        name: "drop-tile",
        size: WIDE,
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::Grid);
            Ok(())
        },
        then: Some(|view, root, window, cx| {
            drag_over(
                view,
                root.join("Budget 2026.xlsx"),
                (620., 160.),
                window,
                cx,
            );
            Ok(())
        }),
    },
    Scene {
        name: "drop-row",
        size: WIDE,
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::Details);
            Ok(())
        },
        then: Some(|view, root, window, cx| {
            drag_over(
                view,
                root.join("Budget 2026.xlsx"),
                (520., 210.),
                window,
                cx,
            );
            Ok(())
        }),
    },
    Scene {
        name: "feedback",
        size: WIDE,
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::Details);
            let pane = view.read(cx).state.focused_tile;
            act(view, cx, vec![Action::ToggleShowFolders(pane)]);
            Ok(())
        },
        then: Some(|view, root, _, cx| {
            view.update(cx, |app, cx| {
                let paths = |names: &[&str]| names.iter().map(|n| root.join(n)).collect::<Vec<_>>();
                let mut feedback = app.operation_feedback.borrow_mut();
                feedback.begin(1, paths(&["Notes de réunion.md", "Rapport annuel.pdf"]));
                feedback.complete(paths(&["Projets", "Budget 2026.xlsx"]), Instant::now());
                drop(feedback);
                app.update_hidden_operation_notices();
                app.notify_all_panes(cx);
                cx.notify();
            });
            Ok(())
        }),
    },
    Scene {
        name: "ext-prompt",
        size: WIDE,
        setup: |view, root, _, cx| {
            use atlas_model::ext_model::{CommandRef, ExtKind, Manifest};
            let manifest: Manifest = serde_json::from_value(serde_json::json!({
                "id": "images",
                "name": "Outils d’image",
            }))?;
            let command = serde_json::from_value(serde_json::json!({
                "id": "resize",
                "title": "Redimensionner les images…",
                "requires": ["magick"],
                "prompts": [
                    { "name": "width", "label": "Largeur maximale", "default": "1600" },
                    { "name": "suffix", "label": "Suffixe du fichier", "default": "_petit" },
                ],
            }))?;
            let paths = vec![root.join("Photos").join("Fjord.png")];
            view.update(cx, |app, cx| {
                app.ext_registry
                    .extensions
                    .push(atlas_core::ext::registry::Extension {
                        manifest,
                        dir: PathBuf::new(),
                        enabled: true,
                        builtin: false,
                        icon: None,
                    });
                app.state.ext.pending = Some(atlas_model::ext_state::PendingCommand {
                    cmd: CommandRef {
                        ext_id: "images".into(),
                        ext_dir: PathBuf::new(),
                        kind: ExtKind::Declarative,
                        sidecar: None,
                        command,
                        tools: Default::default(),
                    },
                    paths,
                    answers: vec![
                        ("width".into(), "Largeur maximale".into(), "1600".into()),
                        (
                            "suffix".into(),
                            "Suffixe du fichier".into(),
                            "_petit".into(),
                        ),
                    ],
                });
                cx.notify();
            });
            Ok(())
        },
        then: None,
    },
    Scene {
        name: "rename-profile",
        size: WIDE,
        setup: |view, _, _, cx| {
            act(view, cx, vec![Action::OpenRenameProfile]);
            Ok(())
        },
        then: None,
    },
    #[cfg(feature = "provider-host")]
    Scene {
        name: "add-cloud",
        size: WIDE,
        setup: |view, _, _, cx| {
            use crate::app::cloud::CloudAction;
            let open = Action::Cloud(CloudAction::ShowAddDialog(true));
            act(view, cx, vec![open]);
            Ok(())
        },
        then: None,
    },
    #[cfg(feature = "provider-host")]
    Scene {
        name: "add-cloud-sign-in",
        size: WIDE,
        setup: |view, _, _, cx| {
            let open = Action::Cloud(crate::app::cloud::CloudAction::ShowAddDialog(true));
            act(view, cx, vec![open]);
            Ok(())
        },
        then: Some(|view, _, window, cx| {
            let service = atlas_model::cloud_state::AddRemoteKind::GoogleDrive;
            view.update(cx, |app, cx| {
                app.choose_cloud_service(Some(service), window, cx);
            });
            Ok(())
        }),
    },
    #[cfg(feature = "provider-host")]
    Scene {
        name: "add-cloud-advanced",
        size: WIDE,
        setup: |view, _, window, cx| {
            use atlas_model::cloud_state::AddRemoteKind::GoogleDrive;
            add_cloud(view, GoogleDrive, window, cx);
            view.update(cx, |app, _| {
                app.state.cloud.add_form.show_oauth_advanced = true
            });
            Ok(())
        },
        then: None,
    },
    #[cfg(feature = "provider-host")]
    Scene {
        name: "add-cloud-error",
        size: WIDE,
        setup: |view, _, window, cx| {
            use atlas_model::cloud_state::AddRemoteKind::Sftp;
            add_cloud(view, Sftp, window, cx);
            Ok(())
        },
        then: Some(|_, _, window, cx| key("enter", window, cx)),
    },
    #[cfg(feature = "provider-host")]
    Scene {
        name: "add-cloud-connecting",
        size: WIDE,
        setup: |view, _, window, cx| {
            use atlas_model::cloud_state::AddRemoteKind::Smb;
            add_cloud(view, Smb, window, cx);
            view.update(cx, |app, _| {
                let cloud = &mut app.state.cloud;
                cloud.add_form.host = "nas.local".into();
                cloud.add_form.user = "camille".into();
                cloud.add_form.password = SECRET.into();
                cloud.share_connecting = true;
            });
            Ok(())
        },
        then: None,
    },
    #[cfg(feature = "provider-host")]
    Scene {
        name: "rename-remote",
        size: WIDE,
        setup: |view, _, _, cx| {
            use crate::app::cloud::CloudAction;
            use atlas_model::cloud_model::{AccessKind, CloudRemote, RemoteKind, RemoteStatus};
            view.update(cx, |app, _| {
                app.state.cloud.remotes = vec![CloudRemote {
                    id: "bureau".into(),
                    name: "Serveur du bureau".into(),
                    kind: RemoteKind::Sftp {
                        host: "nas.local".into(),
                        port: 22,
                        user: "theo".into(),
                    },
                    access: AccessKind::Access,
                    auto_mount: false,
                    status: RemoteStatus::Idle,
                    quota: Some((412_000_000_000, 1_000_000_000_000)),
                }];
            });
            act(
                view,
                cx,
                vec![Action::Cloud(CloudAction::StartRenameRemote(
                    "bureau".into(),
                ))],
            );
            Ok(())
        },
        then: None,
    },
    Scene {
        name: "vault",
        size: WIDE,
        setup: unlock,
        then: None,
    },
    Scene {
        name: "vault-wrong",
        size: WIDE,
        setup: unlock,
        then: Some(|view, _, window, cx| unlocked(view, "onze grues", window, cx)),
    },
    Scene {
        name: "vault-opening",
        size: WIDE,
        setup: unlock,
        then: Some(|view, _, _, cx| {
            view.update(cx, |app, cx| {
                if let Some(dialog) = &mut app.vault {
                    dialog.busy = true;
                    dialog.inputs.clear();
                }
                cx.notify();
            });
            Ok(())
        }),
    },
    Scene {
        name: "vault-open",
        size: WIDE,
        setup: unlock,
        then: Some(|view, _, window, cx| unlocked(view, SECRET, window, cx)),
    },
    Scene {
        name: "vault-preview",
        size: WIDE,
        setup: unlock,
        then: Some(|view, _, window, cx| {
            unlocked(view, SECRET, window, cx)?;
            view.update(cx, |app, cx| app.vault_preview_selected(cx));
            Ok(())
        }),
    },
    Scene {
        name: "vault-manage",
        size: WIDE,
        setup: unlock,
        then: Some(|view, _, window, cx| {
            unlocked(view, SECRET, window, cx)?;
            view.update(cx, |app, cx| {
                app.vault_phase(crate::app::vault::Phase::Manage, window, cx);
            });
            Ok(())
        }),
    },
    Scene {
        name: "vault-restore",
        size: WIDE,
        setup: unlock,
        then: Some(|view, _, window, cx| {
            unlocked(view, SECRET, window, cx)?;
            view.update(cx, |app, cx| {
                app.vault_phase(crate::app::vault::Phase::Restore, window, cx);
            });
            Ok(())
        }),
    },
    Scene {
        name: "vault-create",
        size: WIDE,
        setup: |view, root, _, cx| {
            let folder = root.join("Factures");
            view.update(cx, |app, cx| {
                let other = atlas_model::profiles::Profile::new("Travail");
                app.state.profiles.profiles.push(other);
                app.request_vault(folder, crate::app::vault::Phase::Create);
                cx.notify();
            });
            Ok(())
        },
        then: Some(|_, _, window, cx| type_text(SECRET, window, cx)),
    },
    Scene {
        name: "vault-mismatch",
        size: WIDE,
        setup: |view, root, _, cx| {
            let folder = root.join("Factures");
            view.update(cx, |app, cx| {
                app.request_vault(folder, crate::app::vault::Phase::Create);
                cx.notify();
            });
            Ok(())
        },
        then: Some(|_, _, window, cx| {
            type_text(SECRET, window, cx)?;
            key("enter", window, cx)
        }),
    },
    Scene {
        name: "vault-locked",
        size: WIDE,
        setup: |view, root, _, cx| {
            let folder = protected_files(view, root, cx)?;
            go(view, cx, root.with_file_name("Coffre"));
            preview(view, cx, folder);
            Ok(())
        },
        then: Some(|view, _, _, cx| {
            view.update(cx, |app, cx| {
                let tab = app.state.focused_tile;
                if let Some(state) = app.state.tab_states.get_mut(&tab) {
                    state.selection.selected = std::iter::once(0).collect();
                }
                app.notify_pane(tab, cx);
                cx.notify();
            });
            Ok(())
        }),
    },
    Scene {
        name: "vault-protecting",
        size: WIDE,
        setup: |view, root, _, cx| {
            use std::sync::atomic::Ordering::Relaxed;
            let folder = root.join("Factures");
            view.update(cx, |app, cx| {
                app.request_vault(folder, crate::app::vault::Phase::Create);
                if let Some(dialog) = &mut app.vault {
                    dialog.busy = true;
                    dialog.control.total.store(232_000, Relaxed);
                    dialog.control.completed.store(148_000, Relaxed);
                }
                cx.notify();
            });
            Ok(())
        },
        then: None,
    },
    Scene {
        name: "converter",
        size: WIDE,
        setup: |view, root, _, cx| convert(view, root, cx, &["Photos/Fjord.png"]),
        then: None,
    },
    Scene {
        name: "converter-many",
        size: WIDE,
        setup: |view, root, _, cx| convert(view, root, cx, PHOTOS),
        then: Some(|view, _, _, cx| converter(view, cx, "engines", 0)),
    },
    Scene {
        name: "converter-document",
        size: WIDE,
        setup: |view, root, _, cx| convert(view, root, cx, &["Contrat de prestation.docx"]),
        then: Some(|view, _, _, cx| converter(view, cx, "installing", 0)),
    },
    Scene {
        name: "converter-actions",
        size: WIDE,
        setup: |view, root, _, cx| convert(view, root, cx, &["Photos/Fjord.png"]),
        then: Some(|view, _, _, cx| converter(view, cx, "actions", 0)),
    },
    Scene {
        name: "converter-none",
        size: WIDE,
        setup: |view, root, _, cx| {
            convert(
                view,
                root,
                cx,
                &["Photos/Fjord.png", "Site web.zip", "Notes de réunion.md"],
            )
        },
        then: None,
    },
    Scene {
        name: "converter-running",
        size: WIDE,
        setup: |view, root, _, cx| convert(view, root, cx, PHOTOS),
        then: Some(|view, _, _, cx| converter(view, cx, "running", 2)),
    },
    Scene {
        name: "converter-running-one",
        size: WIDE,
        setup: |view, root, _, cx| convert(view, root, cx, &["Photos/Fjord.png"]),
        then: Some(|view, _, _, cx| converter(view, cx, "running", 0)),
    },
    Scene {
        name: "converter-reduced",
        size: WIDE,
        setup: |view, root, _, cx| convert(view, root, cx, PHOTOS),
        then: Some(|view, _, _, cx| converter(view, cx, "reduced", 2)),
    },
    Scene {
        name: "converter-done",
        size: WIDE,
        setup: |view, root, _, cx| convert(view, root, cx, PHOTOS),
        then: Some(|view, _, _, cx| converter(view, cx, "done", 5)),
    },
    Scene {
        name: "converter-done-one",
        size: WIDE,
        setup: |view, root, _, cx| convert(view, root, cx, &["Photos/Fjord.png"]),
        then: Some(|view, _, _, cx| converter(view, cx, "done", 1)),
    },
    Scene {
        name: "converter-error",
        size: WIDE,
        setup: |view, root, _, cx| convert(view, root, cx, PHOTOS),
        then: Some(|view, _, _, cx| converter(view, cx, "done", 3)),
    },
    Scene {
        name: "converter-error-one",
        size: WIDE,
        setup: |view, root, _, cx| convert(view, root, cx, &["Photos/Fjord.png"]),
        then: Some(|view, _, _, cx| converter(view, cx, "done", 0)),
    },
    Scene {
        name: "cleanup",
        size: WIDE,
        setup: |view, _, _, cx| disk(view, "clean", cx),
        then: None,
    },
    Scene {
        name: "cleanup-looking",
        size: WIDE,
        setup: |view, _, _, cx| disk(view, "looking", cx),
        then: None,
    },
    Scene {
        name: "cleanup-files",
        size: WIDE,
        setup: |view, _, _, cx| disk(view, "files", cx),
        then: None,
    },
    Scene {
        name: "cleanup-review",
        size: WIDE,
        setup: |view, _, _, cx| disk(view, "confirm", cx),
        then: None,
    },
    Scene {
        name: "cleanup-running",
        size: WIDE,
        setup: |view, _, _, cx| disk(view, "cleaning", cx),
        then: None,
    },
    Scene {
        name: "cleanup-done",
        size: WIDE,
        setup: |view, _, _, cx| disk(view, "cleaned", cx),
        then: None,
    },
    Scene {
        name: "cleanup-nothing",
        size: WIDE,
        setup: |view, _, _, cx| disk(view, "nothing", cx),
        then: None,
    },
    Scene {
        name: "space-lens",
        size: WIDE,
        setup: |view, _, _, cx| disk(view, "map", cx),
        then: None,
    },
    Scene {
        name: "space-lens-selected",
        size: WIDE,
        setup: |view, _, _, cx| disk(view, "selected", cx),
        then: None,
    },
    Scene {
        name: "space-lens-folder",
        size: WIDE,
        setup: |view, _, _, cx| disk(view, "folder", cx),
        then: None,
    },
    Scene {
        name: "space-lens-list",
        size: WIDE,
        setup: |view, _, _, cx| disk(view, "list", cx),
        then: None,
    },
    Scene {
        name: "space-lens-growing",
        size: WIDE,
        setup: |view, _, _, cx| disk(view, "growing", cx),
        then: None,
    },
    Scene {
        name: "space-lens-scanning",
        size: WIDE,
        setup: |view, _, _, cx| disk(view, "scanning", cx),
        then: None,
    },
    Scene {
        name: "space-lens-empty",
        size: WIDE,
        setup: |view, _, _, cx| disk(view, "empty", cx),
        then: None,
    },
    Scene {
        name: "space-lens-failed",
        size: WIDE,
        setup: |view, _, _, cx| disk(view, "failed", cx),
        then: None,
    },
    Scene {
        name: "theme-editor",
        size: WIDE,
        setup: |view, _, window, cx| settings_at(view, "theme-editor", window, cx),
        then: Some(|view, _, window, cx| {
            click_control("sp-theme-copy", window, cx)?;
            window.draw(cx).clear(cx);
            type_hex(view, "B4472E", window, cx)?;
            window.simulate_mouse_move(point(px(4.), px(4.)), cx);
            Ok(())
        }),
    },
    Scene {
        // The smallest window there is.
        name: "theme-editor-small",
        size: (900., 560.),
        setup: |view, _, window, cx| settings_at(view, "theme-editor", window, cx),
        then: Some(|view, _, window, cx| {
            click_control("sp-theme-copy", window, cx)?;
            window.draw(cx).clear(cx);
            type_hex(view, "F00", window, cx)?;
            // Another colour takes the place of the one whose code was being typed.
            click_control("sp-row-theme-background", window, cx)?;
            window.draw(cx).clear(cx);
            let search = view.update(cx, |app, cx| app.settings_search_input(window, cx));
            let focus = gpui::Focusable::focus_handle(search.read(cx), cx);
            anyhow::ensure!(
                focus.is_focused(window),
                "the keyboard left with the hex field"
            );
            // What quitting does with a colour set a moment ago.
            view.update(cx, |app, _| app.save_theme_now());
            let theme = view.read(cx).state.profiles.active().theme.clone();
            let accent = own_theme(&theme).and_then(|(_, saved)| saved.colors.accent);
            anyhow::ensure!(
                accent.is_some_and(|code| code.starts_with("#FF0000")),
                "the last colour is not on disk"
            );
            window.simulate_mouse_move(point(px(4.), px(4.)), cx);
            Ok(())
        }),
    },
    // Two panes, a sidebar and a preview in the smallest window anyone would use.
    Scene {
        name: "narrow",
        size: (760., 520.),
        setup: |view, root, _, cx| {
            mode(view, cx, ViewMode::Details);
            let pane = view.read(cx).state.focused_tile;
            act(
                view,
                cx,
                vec![Action::OpenDirInRightSplit {
                    pane,
                    path: root.join("Photos"),
                }],
            );
            Ok(())
        },
        then: Some(|view, root, _, cx| {
            preview(view, cx, root.join("Photos").join("Fjord.png"));
            Ok(())
        }),
    },
    // A touchpad that keeps going once the last file is reached.
    Scene {
        name: "bounce",
        size: (760., 420.),
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::Grid);
            view.update(cx, |app, _| {
                let pane = app.state.focused_tile;
                let scroll = app.scroll_handle_for(pane).0.borrow().base_handle.clone();
                scroll.scroll_to_bottom();
            });
            Ok(())
        },
        then: Some(|_, _, window, cx| {
            let position = point(px(520.), px(260.));
            window.simulate_mouse_move(position, cx);
            window.dispatch_event(
                gpui::PlatformInput::ScrollWheel(gpui::ScrollWheelEvent {
                    position,
                    delta: gpui::ScrollDelta::PreciseLines(point(0., -8.5)),
                    ..Default::default()
                }),
                cx,
            );
            Ok(())
        }),
    },
    // Halfway down: rows melt under the header.
    Scene {
        name: "scrolled",
        size: (760., 420.),
        setup: |view, _, _, cx| {
            mode(view, cx, ViewMode::Details);
            Ok(())
        },
        then: Some(|view, _, _, cx| {
            view.update(cx, |app, cx| {
                let pane = app.state.focused_tile;
                let scroll = app.scroll_handle_for(pane).0.borrow().base_handle.clone();
                scroll.set_offset(point(px(0.), px(-86.)));
                app.notify_all_panes(cx);
            });
            Ok(())
        }),
    },
    Scene {
        name: "zoomed",
        size: WIDE,
        setup: |view, _, window, cx| {
            mode(view, cx, ViewMode::Grid);
            view.update(cx, |app, cx| {
                app.state.settings.global_zoom = 1.5;
                app.apply_active_theme(window, cx);
                cx.notify();
            });
            Ok(())
        },
        then: Some(|view, _, _, cx| select(view, cx, "Budget 2026.xlsx")),
    },
    Scene {
        name: "escape",
        size: WIDE,
        setup: |view, _, window, cx| {
            focus_root(view, window, cx);
            act(view, cx, vec![Action::OpenPalette]);
            Ok(())
        },
        then: Some(|_, _, window, cx| key("escape", window, cx)),
    },
];

fn photo(top: [f32; 3], bottom: [f32; 3], hill: [f32; 3], sun: f32) -> image::RgbaImage {
    image::RgbaImage::from_fn(960, 640, |x, y| {
        let (u, v) = (x as f32 / 960., y as f32 / 640.);
        let mix = |a: [f32; 3], b: [f32; 3], t: f32| -> [f32; 3] {
            std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t.clamp(0., 1.))
        };
        let mut color = mix(top, bottom, v * 1.4);
        let glow = ((u - sun).powi(2) * 2.2 + (v - 0.42).powi(2)).sqrt();
        color = mix([255., 244., 214.], color, (glow * 7. - 0.35).max(0.));
        for (depth, base) in [(0.45, 0.58), (0.72, 0.70), (1.0, 0.84)] {
            let ridge = base + 0.05 * (u * 9. * depth + depth * 7.).sin() + 0.03 * (u * 21.).cos();
            if v > ridge {
                color = mix(color, hill, 0.35 + 0.3 * depth);
            }
        }
        image::Rgba([color[0] as u8, color[1] as u8, color[2] as u8, 255])
    })
}

/// A believable French workspace, so spacing and truncation are judged on real names.
fn demo_workspace(root: &Path) -> anyhow::Result<()> {
    let dirs = [
        "Projets/Application mobile/Écrans",
        "Projets/Application mobile/Icônes",
        "Projets/Site vitrine/assets",
        "Projets/Identité visuelle",
        "Photos",
        "Design System/Composants",
        "Factures/2026",
        "Musique",
        "Copies",
        "Vide",
    ];
    for dir in dirs {
        std::fs::create_dir_all(root.join(dir))?;
    }
    for (name, bytes) in [
        ("Budget 2026.xlsx", 48_213),
        ("Contrat de prestation.docx", 88_120),
        ("Présentation produit.pptx", 4_812_330),
        ("Interview — version longue.mp3", 6_120_440),
        ("Démo de l’application.mp4", 18_330_021),
        ("Maquette finale (validée par le client) v12.fig", 912_300),
        ("Rapport annuel.pdf", 1_204_118),
        ("prototype.py", 4_120),
        ("Copies/Budget 2026.xlsx", 40_000),
        ("Copies/Site web.zip", 1_000),
        ("Factures/2026/Facture 0147.pdf", 120_400),
        ("Factures/2026/Facture 0148.pdf", 118_022),
        ("Projets/Identité visuelle/Charte.pdf", 2_204_118),
        ("Projets/Site vitrine/index.html", 9_204),
        ("Projets/Cahier des charges.docx", 61_440),
        ("Projets/Planning.xlsx", 22_528),
    ] {
        std::fs::write(root.join(name), vec![b'a'; bytes])?;
    }
    // Enough of them to fill several columns.
    for kind in ["Bandeau", "Icône", "Logo", "Motif", "Visuel"] {
        for number in 1..=22 {
            let name = format!("{kind} {number:02}.svg");
            std::fs::write(root.join("Projets/Site vitrine/assets").join(name), b"")?;
        }
    }
    std::fs::write(
        root.join("Notes de réunion.md"),
        "# Notes de réunion\n\nPoint hebdomadaire du **lundi**.\n\n## Décisions\n\n- Valider la maquette de la page d’accueil\n- Livrer la version bêta avant le 15 janvier\n- Prévoir un test utilisateur\n\n> Rien n’est urgent, tout est important.\n\n```rust\nfn main() {\n    println!(\"Bonjour\");\n}\n```\n",
    )?;
    std::fs::write(
        root.join("Projets/Site vitrine/export.py"),
        "\"\"\"Prépare le site avant sa mise en ligne.\"\"\"\n\nfrom pathlib import Path\nimport shutil\n\nSOURCE = Path(\"assets\")\nSORTIE = Path(\"public\")\n\n\ndef exporter(page: Path) -> int:\n    # Les images sont copiées telles quelles.\n    cible = SORTIE / page.name\n    if page.suffix in {\".png\", \".svg\"}:\n        shutil.copy(page, cible)\n        return cible.stat().st_size\n    texte = page.read_text(encoding=\"utf-8\")\n    cible.write_text(texte.strip(), encoding=\"utf-8\")\n    return len(texte)\n\n\nif __name__ == \"__main__\":\n    SORTIE.mkdir(exist_ok=True)\n    total = sum(exporter(page) for page in SOURCE.iterdir())\n    print(f\"{total} octets exportés\")\n",
    )?;
    let days: String = (1..=28)
        .map(|day| {
            let visits = 840 + (day * 137) % 390;
            format!(
                "{day:02}/09/2026;{visits};{},{};Paris\n",
                visits / 9,
                day % 10
            )
        })
        .collect();
    std::fs::write(
        root.join("Projets/Site vitrine/audience.csv"),
        format!("Date;Visites;Durée moyenne;Ville principale\n{days}"),
    )?;
    std::fs::write(
        root.join("Site web.zip"),
        stored_zip(&[
            ("index.html", b"<h1>Bonjour</h1>".as_slice()),
            ("style.css", b"body{}".as_slice()),
        ]),
    )?;
    let photos: [(&str, [f32; 3], [f32; 3], [f32; 3], f32); 6] = [
        (
            "Dune au crépuscule.png",
            [92., 84., 160.],
            [255., 170., 120.],
            [120., 60., 60.],
            0.62,
        ),
        (
            "Fjord.png",
            [120., 180., 230.],
            [220., 238., 246.],
            [30., 74., 92.],
            0.2,
        ),
        (
            "Lac gelé.png",
            [150., 196., 236.],
            [244., 248., 255.],
            [96., 130., 170.],
            0.8,
        ),
        (
            "Forêt.png",
            [170., 214., 190.],
            [246., 240., 200.],
            [24., 84., 58.],
            0.45,
        ),
        (
            "Désert blanc.png",
            [246., 200., 160.],
            [255., 236., 214.],
            [196., 130., 88.],
            0.3,
        ),
        (
            "Nuit d’été.png",
            [22., 26., 66.],
            [90., 84., 160.],
            [14., 18., 40.],
            0.7,
        ),
    ];
    for (name, top, bottom, hill, sun) in photos {
        let path = root.join("Photos").join(name);
        if !path.exists() {
            photo(top, bottom, hill, sun).save(path)?;
        }
    }
    Ok(())
}

/// Copies `names` where some of them are already taken.
fn copy(view: &Entity<App>, cx: &mut gpui::App, root: &Path, names: &[&str], dest: PathBuf) {
    let paths = names.iter().map(|name| root.join(name)).collect();
    act(view, cx, vec![Action::CopyTo { paths, dest }]);
}

fn properties(view: &Entity<App>, cx: &mut gpui::App, root: &Path, names: &[&str]) {
    let paths = names.iter().map(|name| root.join(name)).collect();
    view.update(cx, |app, cx| {
        app.open_properties(paths);
        cx.notify();
    });
}

/// The form of one service.
#[cfg(feature = "provider-host")]
fn add_cloud(
    view: &Entity<App>,
    kind: atlas_model::cloud_state::AddRemoteKind,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    use crate::app::cloud::CloudAction;
    let open = Action::Cloud(CloudAction::ShowAddDialog(true));
    act(view, cx, vec![open]);
    view.update(cx, |app, cx| {
        app.choose_cloud_service(Some(kind), window, cx);
    });
}

const SECRET: &str = "douze grues de papier";

/// Private files, apart from those the other scenes show, once protected by [`SECRET`].
fn protected_files(view: &Entity<App>, root: &Path, cx: &mut gpui::App) -> anyhow::Result<PathBuf> {
    let place = root.with_file_name("Coffre");
    let _ = std::fs::remove_dir_all(&place);
    let folder = place.join("Factures");
    std::fs::create_dir_all(folder.join("2025"))?;
    std::fs::create_dir_all(folder.join("2026"))?;
    std::fs::write(folder.join("Relevé bancaire.pdf"), vec![b'a'; 184_220])?;
    std::fs::write(folder.join("Codes.txt"), "Portail : 4417\nAlarme : 2098\n")?;
    let photo = root.join("Photos").join("Fjord.png");
    std::fs::copy(photo, folder.join("Passeport.png"))?;
    let active = view.read(cx).state.profiles.active().id.clone();
    let control = atlas_core::vault::Control::default();
    let profiles = vec![active.clone()];
    let session = atlas_core::vault::protect(&folder, SECRET, profiles, &active, &control)?;
    Ok(session.root().to_path_buf())
}

/// Asks for the password of [`protected_files`]. Only Windows knows their name beforehand.
fn unlock(
    view: &Entity<App>,
    root: &Path,
    _: &mut Window,
    cx: &mut gpui::App,
) -> anyhow::Result<()> {
    let folder = protected_files(view, root, cx)?;
    view.update(cx, |app, cx| {
        app.request_vault(folder, crate::app::vault::Phase::Unlock);
        if let Some(dialog) = &mut app.vault {
            dialog.name = "Factures".into();
        }
        cx.notify();
    });
    Ok(())
}

/// Types the password, opens the folder and selects its first item.
fn unlocked(
    view: &Entity<App>,
    password: &str,
    window: &mut Window,
    cx: &mut gpui::App,
) -> anyhow::Result<()> {
    type_text(password, window, cx)?;
    key("enter", window, cx)?;
    view.update(cx, |app, cx| {
        while app.vault.as_ref().is_some_and(|dialog| dialog.busy) {
            std::thread::sleep(Duration::from_millis(10));
            app.poll_vault();
        }
        if let Some(dialog) = &mut app.vault {
            let first = dialog.entries().into_iter().find(|entry| !entry.directory);
            dialog.selected = first.map(|entry| entry.id.clone());
        }
        cx.notify();
    });
    Ok(())
}

fn draw(window: &mut Window, cx: &mut gpui::App) {
    window.simulate_next_frame(cx);
    window.refresh();
    window.draw(cx).clear(cx);
}

/// The file icons are decoded, the preview and the names asked for are there: a busy machine
/// takes its time.
fn landed(app: &App) -> bool {
    let (tab, preview) = (app.state.focused_tile, &app.state.preview);
    let bar = &app.state.overlay;
    let searching = bar.show_goto_bar
        && !app.state.profiles.active().search_in_content
        && !bar.goto_state.query.trim().is_empty()
        && app.goto_snapshot.is_pending();
    let folder = app.type_icons.for_entry(&FileKind::Dir, None);
    !searching
        && i32::from(folder.full.size(0).width) > 1
        && preview.paths.get(&tab) == preview.result_paths.get(&tab)
}

/// Let async listings, thumbnails and icon decodes land while drawing real frames.
macro_rules! settle {
    ($cx:expr, $window:expr, $view:expr, $frames:expr) => {
        for _ in 0..$frames {
            $cx.background_executor()
                .timer(Duration::from_millis(40))
                .await;
            $window.update($cx, |_, window, cx| {
                $view.update(cx, |app, cx| {
                    app.notify_all_panes(cx);
                    cx.notify();
                });
                draw(window, cx);
            })?;
        }
    };
}

pub fn run(directory: PathBuf, filters: Vec<String>) -> anyhow::Result<()> {
    std::fs::create_dir_all(&directory)?;
    let directory = directory.canonicalize()?;
    let directory = PathBuf::from(directory.to_string_lossy().trim_start_matches(r"\\?\"));
    let fixture = directory.join("Espace de travail");
    let _ = std::fs::remove_dir_all(&fixture);
    demo_workspace(&fixture)?;
    std::env::set_var("ATLAS_CONFIG_DIR", directory.join("config"));
    std::env::set_var("ATLAS_DISABLE_SEARCH_SERVICE", "1");
    // Each window indexes the home folder on this pool: the search of a later scene would wait.
    std::env::set_var("RAYON_NUM_THREADS", "64");
    let language = std::env::var("ATLAS_SHOTS_LANGUAGE");
    crate::set_language(language.as_deref().unwrap_or("fr"));
    let film = std::env::var_os("ATLAS_SHOTS_FILM").is_some();
    let sized: Option<(f32, f32)> = std::env::var("ATLAS_SHOTS_SIZE")
        .ok()
        .and_then(|text| text.split_once('x').map(|(w, h)| (w.parse(), h.parse())))
        .and_then(|(w, h)| Some((w.ok()?, h.ok()?)));
    let themes =
        std::env::var("ATLAS_SHOTS_THEMES").unwrap_or_else(|_| "Atlas Day,Atlas Night".to_string());
    let themes: Vec<String> = themes.split(',').map(str::to_string).collect();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        // Unoptimized search and cloud futures overflow the default 2 MB.
        .thread_stack_size(16 << 20)
        .build()?;
    let rt = runtime.handle().clone();
    let result = std::rc::Rc::new(std::cell::RefCell::new(Ok(())));
    let final_result = result.clone();
    gpui_platform::application()
        .with_assets(crate::assets::AtlasAssets)
        .run(move |cx| {
            gpui_component::init(cx);
            crate::bind_shortcuts(cx);
            if let Err(error) = cx.text_system().add_fonts(crate::assets::bundled_fonts()) {
                eprintln!("fonts: {error:#}");
            }
            if let Err(error) = ThemeRegistry::global_mut(cx)
                .load_themes_from_str(include_str!("../../../assets/themes/atlas-themes.json"))
            {
                eprintln!("themes: {error:#}");
            }
            cx.spawn(async move |cx| {
                let mut failed = Vec::new();
                for theme in &themes {
                    for scene in SCENES.iter().chain(readme_shots::SCENES) {
                        if !filters.is_empty() && !filters.iter().any(|filter| filter == scene.name)
                        {
                            continue;
                        }
                        let fixture = readme_shots::home(scene.name, &fixture);
                        let slug = theme.to_lowercase().replace(' ', "-");
                        let room = sized.unwrap_or(scene.size);
                        let started = Instant::now();
                        let shot: anyhow::Result<()> = async {
                            let fixture = fixture?;
                            let mut app = None;
                            let handle = cx.update(|cx| {
                                cx.open_window(
                                    WindowOptions {
                                        show: false,
                                        focus: false,
                                        titlebar: Some(TitleBar::title_bar_options()),
                                        // Out of reach of the real pointer, which would hover it:
                                        // only a corner is on the screen, as macOS needs one.
                                        window_bounds: Some(WindowBounds::Windowed(
                                            gpui::Bounds::new(
                                                point(px(2. - room.0), px(2. - room.1)),
                                                size(px(room.0), px(room.1)),
                                            ),
                                        )),
                                        ..Default::default()
                                    },
                                    |window, cx| {
                                        let view = cx.new(|cx| {
                                            App::new(
                                                rt.clone(),
                                                Settings {
                                                    autosave_session: false,
                                                    getting_started_seen: true,
                                                    disable_animations: !film,
                                                    show_inspector: false,
                                                    inspector_width: 340.,
                                                    ..Default::default()
                                                },
                                                Instant::now(),
                                                vec![fixture.clone()],
                                                window,
                                                cx,
                                            )
                                        });
                                        app = Some(view.clone());
                                        cx.new(|cx| Root::new(view, window, cx))
                                    },
                                )
                            })?;
                            let view = app.context("window without app")?;
                            let window: gpui::AnyWindowHandle = handle.into();
                            // Each window decodes its icons again, slowly on a busy machine: a
                            // picture taken before the end shows none. The tags on disk, none
                            // either, are read by then and no longer replace those below.
                            for _ in 0..500 {
                                let blank = view.read_with(cx, |app, _| {
                                    let icon =
                                        app.type_icons.get(crate::ui::icons::FileTypeIcon::File);
                                    icon.small.size(0).width.0 == 1
                                });
                                if !blank {
                                    break;
                                }
                                cx.background_executor()
                                    .timer(Duration::from_millis(40))
                                    .await;
                            }
                            window.update(cx, |_, window, cx| {
                                // What the last scene carried belongs to the application.
                                cx.stop_active_drag(window);
                                window.set_a11y_forced(true);
                                view.update(cx, |app, cx| {
                                    app.set_theme(theme.clone());
                                    app.apply_active_theme(window, cx);
                                    app.state.tag_cache.defs = [
                                        ("Important", [255, 69, 58], 12),
                                        ("En cours", [255, 159, 10], 47),
                                        ("Validé", [48, 209, 88], 8),
                                        ("Personnel", [10, 132, 255], 126),
                                    ]
                                    .into_iter()
                                    .enumerate()
                                    .map(|(index, (name, color, files))| TagDef {
                                        id: TagId(-1 - index as i64),
                                        name: name.into(),
                                        color,
                                        profile: None,
                                        files,
                                    })
                                    .collect();
                                    cx.notify();
                                });
                            })?;
                            settle!(cx, window, view, 14);
                            if scene.then.is_some() {
                                window.update(cx, |_, window, cx| {
                                    (scene.setup)(&view, &fixture, window, cx)
                                })??;
                                settle!(cx, window, view, 14);
                            }
                            let last = scene.then.unwrap_or(scene.setup);
                            window
                                .update(cx, |_, window, cx| last(&view, &fixture, window, cx))??;
                            if film {
                                let (start, mut frames) = (Instant::now(), Vec::new());
                                while frames.len() < 24 && start.elapsed().as_millis() < 700 {
                                    // Only what asked to be redrawn is: a frozen view would show.
                                    frames.push(window.update(cx, |_, window, cx| {
                                        window.simulate_next_frame(cx);
                                        window.draw(cx).clear(cx);
                                        let at = start.elapsed().as_millis();
                                        window.render_to_image().map(|image| (at, image))
                                    })??);
                                    cx.background_executor()
                                        .timer(Duration::from_millis(6))
                                        .await;
                                }
                                for (at, image) in frames {
                                    let name = format!("{}-{slug}-{at:04}.png", scene.name);
                                    image.save(directory.join(name))?;
                                }
                                // Once the motion is over, nothing may keep asking for frames.
                                let (end, mut quiet) = (Instant::now(), 0);
                                while quiet < 15 {
                                    anyhow::ensure!(
                                        end.elapsed().as_secs() < 4,
                                        "still drawing at rest"
                                    );
                                    cx.background_executor()
                                        .timer(Duration::from_millis(20))
                                        .await;
                                    window.update(cx, |_, window, cx| {
                                        window.simulate_next_frame(cx);
                                    })?;
                                    let asked = window.update(cx, |_, window, cx| {
                                        let asked = window.is_dirty();
                                        if asked {
                                            window.draw(cx).clear(cx);
                                        }
                                        asked
                                    })?;
                                    quiet = if asked { 0 } else { quiet + 1 };
                                }
                                window.update(cx, |_, window, _| window.remove_window())?;
                                return Ok(());
                            }
                            settle!(cx, window, view, 14);
                            if let Ok(leave) = std::env::var("ATLAS_SHOTS_LEAVE") {
                                let open = |app: &App, window: &Window| {
                                    let menu = app.ctx_menu.is_some() || in_popup_menu(window);
                                    let menu = menu.then(|| "menu".to_owned());
                                    menu.or(app.active_claim().map(|claim| format!("{claim:?}")))
                                };
                                let was_open = window
                                    .update(cx, |_, window, cx| open(view.read(cx), window))?;
                                for _ in 0..4 {
                                    window
                                        .update(cx, |_, window, cx| key(&leave, window, cx))??;
                                    settle!(cx, window, view, 14);
                                }
                                let left = window.update(cx, |_, window, cx| {
                                    let app = view.read(cx);
                                    let files = app.focus_handle.is_focused(window);
                                    let left = open(app, window);
                                    window.remove_window();
                                    left.or((!files).then(|| "the keyboard is lost".to_owned()))
                                })?;
                                if let (Some(was), Some(left)) = (was_open, left) {
                                    anyhow::bail!("{leave} in {was}: {left}");
                                }
                                return Ok(());
                            }
                            for _ in 0..150 {
                                if window.update(cx, |_, _, cx| landed(view.read(cx)))? {
                                    break;
                                }
                                settle!(cx, window, view, 1);
                            }
                            // What landed since the last frame still has to be drawn.
                            settle!(cx, window, view, 2);
                            window.update(cx, |_, window, _| -> anyhow::Result<()> {
                                window
                                    .render_to_image()?
                                    .save(directory.join(format!("{}-{slug}.png", scene.name)))?;
                                window.remove_window();
                                Ok(())
                            })??;
                            Ok(())
                        }
                        .await;
                        match shot {
                            Ok(()) => eprintln!(
                                "[shots] {} {slug} {} ms",
                                scene.name,
                                started.elapsed().as_millis()
                            ),
                            Err(error) => {
                                eprintln!("[shots] {} {slug} FAILED: {error:#}", scene.name);
                                failed.push(format!("{} {slug}: {error:#}", scene.name));
                            }
                        }
                    }
                    for scene in setup_shots::SCENES {
                        if !filters.is_empty() && !filters.iter().any(|filter| filter == scene.0) {
                            continue;
                        }
                        let shot = setup_shots::shoot(*scene, theme, sized, film, &directory, cx);
                        if let Err(error) = shot.await {
                            eprintln!("[shots] {} {theme} FAILED: {error:#}", scene.0);
                            failed.push(format!("{} {theme}: {error:#}", scene.0));
                        }
                    }
                }
                if !failed.is_empty() {
                    *result.borrow_mut() = Err(anyhow::anyhow!(failed.join("\n")));
                }
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        });
    let outcome = std::mem::replace(&mut *final_result.borrow_mut(), Ok(()));
    outcome
}
