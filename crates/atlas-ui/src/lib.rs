//! `atlas-ui`: the gpui application layer — the `App` entity, views, overlays,
//! input/actions and platform glue. Depends on `atlas-core` (backends) and
//! `atlas-model` (state); the binary (`src/main.rs`) is a thin launcher over
//! [`run`].
//!
// reason: gpui's actions! macro derives PartialEq (not Eq) on every action struct.
#![allow(clippy::derive_partial_eq_without_eq)]
// Panic-free stdio: std's print macros panic when the stream is a closed
// pipe, and a panic aborts the whole GUI process. These shadow the prelude
// macros for every module of this crate and drop write errors instead.
#[allow(unused_macros)]
macro_rules! println {
    ($($arg:tt)*) => {{
        use ::std::io::Write as _;
        let _ = ::std::writeln!(::std::io::stdout(), $($arg)*);
    }};
}
#[allow(unused_macros)]
macro_rules! eprintln {
    ($($arg:tt)*) => {{
        use ::std::io::Write as _;
        let _ = ::std::writeln!(::std::io::stderr(), $($arg)*);
    }};
}
#[allow(unused_macros)]
macro_rules! print {
    ($($arg:tt)*) => {{
        use ::std::io::Write as _;
        let _ = ::std::write!(::std::io::stdout(), $($arg)*);
    }};
}
#[allow(unused_macros)]
macro_rules! eprint {
    ($($arg:tt)*) => {{
        use ::std::io::Write as _;
        let _ = ::std::write!(::std::io::stderr(), $($arg)*);
    }};
}

rust_i18n::i18n!("locales", fallback = "en");

mod input;

#[cfg(test)]
mod color_input_tests;

pub mod app;
pub(crate) mod app_icon;
pub mod assets;
/// Platform drag-and-drop: neutral types + Windows OLE implementation.
pub(crate) mod dnd;
pub(crate) mod icon_theme;
pub(crate) mod perf;
mod setup;
#[cfg(windows)]
pub(crate) mod shell_file_operation;
/// Windows shell context-menu integration (IContextMenu enumeration + invoke).
#[cfg(target_os = "windows")]
pub(crate) mod shell_menu;
/// Windows Shell thumbnail cache access via IShellItemImageFactory.
#[cfg(target_os = "windows")]
pub(crate) mod shell_thumb;
pub mod ui;
pub(crate) mod ui_wake;

use gpui::{px, size, App as GpuiApp, AppContext as _, KeyBinding, WindowBounds, WindowOptions};
use gpui_component::{Root, ThemeRegistry, TitleBar};
use std::time::Instant;

gpui::actions!(
    atlas,
    [
        Quit,
        NewTab,
        CloseTab,
        NextTab,
        PrevTab,
        NavUp,
        NavDown,
        NavHome,
        NavEnd,
        NavPageUp,
        NavPageDown,
        ExtendUp,
        ExtendDown,
        OpenSelected,
        SelectAllItems,
        RenameSelected,
        // Phase D: overlays / panels / view toggles.
        OpenPalette,
        OpenGotoBar,
        OpenSearchInPlace,
        ToggleInspector,
        ToggleSidebar,
        ToggleHidden,
        OpenSettings,
        OpenExtManager,
        CloseOverlays,
        // Phase D: pane structure.
        CloseFocusedPane,
        FocusNextPane,
        SplitHorizontal,
        SplitVertical,
        // Phase D: history / location / refresh.
        Undo,
        Redo,
        RefreshTab,
        EditLocation,
        NavBack,
        NavForward,
        NavParent,
        DeleteToTrash,
        DeletePermanent,
        SidebarNewGlobalTag,
        SidebarNewProfileTag,
        // Bottom-bar view selector (per-pane dropdown).
        ViewModeDetails,
        ViewModeGrid,
        ViewModeList,
        ViewModeMiller,
        ZoomIn,
        ZoomOut,
        ZoomReset,
    ]
);

#[cfg(feature = "provider-host")]
#[derive(gpui::Action, Clone, PartialEq, Eq, serde::Deserialize)]
#[action(namespace = atlas, no_json)]
pub struct RemoveCloudRemote {
    pub id: String,
}

#[cfg(feature = "provider-host")]
#[derive(gpui::Action, Clone, PartialEq, Eq, serde::Deserialize)]
#[action(namespace = atlas, no_json)]
pub struct StartRenameCloudRemote {
    pub id: String,
}

#[cfg(all(feature = "provider-host", windows))]
#[derive(gpui::Action, Clone, PartialEq, Eq, serde::Deserialize)]
#[action(namespace = atlas, no_json)]
pub struct InstallWinFspForRemote {
    pub id: String,
}

#[cfg(feature = "provider-host")]
#[derive(gpui::Action, Clone, PartialEq, Eq, serde::Deserialize)]
#[action(namespace = atlas, no_json)]
pub struct RemoveNetworkShare {
    pub path: String,
}

#[derive(gpui::Action, Clone, PartialEq, Eq, serde::Deserialize)]
#[action(namespace = atlas, no_json)]
pub struct SidebarToggleSection {
    pub index: usize,
}

#[derive(gpui::Action, Clone, PartialEq, Eq, serde::Deserialize)]
#[action(namespace = atlas, no_json)]
pub struct SidebarHideSection {
    pub index: usize,
}

/// Show or hide one Places row from the section header menu.
#[derive(gpui::Action, Clone, PartialEq, Eq, serde::Deserialize)]
#[action(namespace = atlas, no_json)]
pub struct SidebarTogglePlace {
    pub place: String,
}

#[derive(gpui::Action, Clone, PartialEq, Eq, serde::Deserialize)]
#[action(namespace = atlas, no_json)]
pub struct SidebarMoveSectionUp {
    pub index: usize,
}

#[derive(gpui::Action, Clone, PartialEq, Eq, serde::Deserialize)]
#[action(namespace = atlas, no_json)]
pub struct SidebarMoveSectionDown {
    pub index: usize,
}

#[derive(gpui::Action, Clone, PartialEq, Eq, serde::Deserialize)]
#[action(namespace = atlas, no_json)]
pub struct SidebarResetSections;

#[derive(gpui::Action, Clone, PartialEq, Eq, serde::Deserialize)]
#[action(namespace = atlas, no_json)]
pub struct OpenSpaceLensForPath {
    pub path: std::path::PathBuf,
}

#[derive(gpui::Action, Clone, PartialEq, Eq, serde::Deserialize)]
#[action(namespace = atlas, no_json)]
pub struct OpenPropertiesForPath {
    pub path: std::path::PathBuf,
}

#[derive(gpui::Action, Clone, PartialEq, Eq, serde::Deserialize)]
#[action(namespace = atlas, no_json)]
pub struct OpenThisPcProperties;

#[derive(gpui::Action, Clone, PartialEq, Eq, serde::Deserialize)]
#[action(namespace = atlas, no_json)]
pub struct SidebarOpenRecycleBin;

#[derive(gpui::Action, Clone, PartialEq, Eq, serde::Deserialize)]
#[action(namespace = atlas, no_json)]
pub struct SidebarOpenRecycleBinNewTab;

#[derive(gpui::Action, Clone, PartialEq, Eq, serde::Deserialize)]
#[action(namespace = atlas, no_json)]
pub struct SidebarEmptyRecycleBin;

#[derive(gpui::Action, Clone, PartialEq, Eq, serde::Deserialize)]
#[action(namespace = atlas, no_json)]
pub struct OpenRecycleBinProperties;

#[derive(gpui::Action, Clone, PartialEq, Eq, serde::Deserialize)]
#[action(namespace = atlas, no_json)]
pub struct SidebarDeleteTag {
    pub tag: atlas_model::tag_cache::TagId,
}

#[derive(gpui::Action, Clone, PartialEq, Eq, serde::Deserialize)]
#[action(namespace = atlas, no_json)]
pub struct SidebarRenameTag {
    pub tag: atlas_model::tag_cache::TagId,
    pub name: String,
    pub color: [u8; 3],
    pub global: bool,
}

#[derive(gpui::Action, Clone, PartialEq, Eq, serde::Deserialize)]
#[action(namespace = atlas, no_json)]
pub struct SidebarRemoveBookmark {
    pub index: usize,
}

/// Launch the gpui application. The caller owns the tokio runtime and passes its
/// handle in; gpui drives the UI on the calling (main) thread.
pub fn run(
    handle: tokio::runtime::Handle,
    app_started: Instant,
    on_quit: Option<Box<dyn FnOnce() + 'static>>,
    initial_paths: Vec<std::path::PathBuf>,
) {
    run_with_options(handle, app_started, on_quit, initial_paths, false);
}

/// The installer, or the uninstaller, in a window of its own; `quiet` does the work without one.
/// Returns whether it went well.
pub fn run_setup(uninstall: bool, quiet: bool) -> bool {
    setup::run(uninstall, quiet)
}

/// Launch the gpui application, optionally starting in warm-resident background
/// mode (`start_in_background = true`, no initial window, low trimmed RAM,
/// instant Named Pipe window opens).
pub fn run_with_options(
    handle: tokio::runtime::Handle,
    app_started: Instant,
    on_quit: Option<Box<dyn FnOnce() + 'static>>,
    initial_paths: Vec<std::path::PathBuf>,
    start_in_background: bool,
) {
    let run_started = Instant::now();
    #[cfg(feature = "ui-lab")]
    let initial_paths = crate::ui::preview_lab::prepare(initial_paths);

    let warm_resident = start_in_background
        || std::env::var("ATLAS_WARM_RESIDENT")
            .is_ok_and(|value| value == "1" || value.eq_ignore_ascii_case("true"));

    // Kick off independent startup I/O and asset decoding in parallel with
    // Direct3D 11 / DirectWrite initialization so they finish for free while
    // the GPU device comes up.
    atlas_core::fs::mounts::warm_drives(crate::ui_wake::redraw);
    atlas_core::fs::paths::warm_wsl_roots(crate::ui_wake::redraw);
    let type_icons = crate::app::type_icons::TypeIconCache::start_prewarm(crate::ui_wake::redraw);
    let shared_type_icons = type_icons.clone();
    let preload_session =
        initial_paths.is_empty() && std::env::var_os("ATLAS_TAB_TRANSFER_TOKEN").is_none();
    let startup_io = std::thread::Builder::new()
        .name("atlas-startup-io".into())
        // Build rust-i18n's translation table on a fresh 4 MiB stack so it
        // never overflows the UI layout recursion and overlaps DX11 init.
        .stack_size(4 * 1024 * 1024)
        .spawn(move || {
            let settings = load_settings();
            set_language(settings.language.as_deref().unwrap_or("en"));
            let _ = rust_i18n::available_locales!();
            let profiles = atlas_core::util::config::load_profiles();
            let restored_tree = if preload_session {
                atlas_core::util::config::load_session()
            } else {
                None
            };
            let ext_enabled = atlas_core::util::config::load_ext_enabled();
            #[cfg(feature = "provider-host")]
            let cloud_remotes = atlas_core::util::config::load_cloud_remotes();
            #[cfg(feature = "provider-host")]
            let network_shares = atlas_core::util::config::load_network_shares();
            app::PreloadedStartup {
                settings,
                profiles,
                restored_tree,
                ext_enabled,
                #[cfg(feature = "provider-host")]
                cloud_remotes,
                #[cfg(feature = "provider-host")]
                network_shares,
                type_icons,
            }
        });
    tracing::info!(
        total_ms = app_started.elapsed().as_millis(),
        phase_ms = run_started.elapsed().as_millis(),
        "startup: prewarm dispatched"
    );

    let mut application = gpui_platform::application().with_assets(crate::assets::AtlasAssets);
    // On Windows, the last window closed decides (see `on_window_closed` below): the tray icon
    // can come and go while Atlas runs.
    if warm_resident || cfg!(windows) {
        application = application.with_quit_mode(gpui::QuitMode::Explicit);
    }
    application.run(move |cx: &mut GpuiApp| {
        let gpui_started = Instant::now();
        gpui_component::init(cx);
        if let Err(err) = cx.text_system().add_fonts(crate::assets::bundled_fonts()) {
            tracing::warn!(?err, "failed to load bundled Geist fonts");
        }
        tracing::info!(
            total_ms = app_started.elapsed().as_millis(),
            phase_ms = gpui_started.elapsed().as_millis(),
            "startup: gpui init"
        );

        // Register the bundled Atlas themes (Mac-minimal set) and watch the user
        // themes dir for custom `ThemeSet` JSON files. The active profile's theme is
        // applied before the first render.
        let themes_started = Instant::now();
        let json = include_str!("../assets/themes/atlas-themes.json");
        match ThemeRegistry::global_mut(cx).load_themes_from_str(json) {
            Ok(()) => {
                eprintln!(
                    "[atlas] {} themes registered",
                    ThemeRegistry::global(cx).themes().len()
                );
            }
            Err(err) => {
                eprintln!("[atlas] FAILED to load bundled themes: {err:#}");
            }
        }
        // CRITICAL: Load bundled themes immediately in-memory so the active profile
        // theme is available on the first frame. Filesystem sync and directory watching
        // for custom user themes are deferred to the background so they do not block startup.
        let themes_dir = atlas_core::util::config::themes_dir();
        cx.spawn(async move |cx| {
            let target = themes_dir.join("atlas-themes.json");
            let up_to_date = std::fs::read(&target).ok().as_deref() == Some(json.as_bytes());
            if !up_to_date {
                if let Err(err) = std::fs::create_dir_all(&themes_dir)
                    .and_then(|()| std::fs::write(&target, json))
                {
                    tracing::error!(?err, "failed to persist bundled themes to themes_dir");
                }
            }
            _ = cx.update(|cx| {
                if let Err(err) = ThemeRegistry::watch_dir(themes_dir, cx, |cx| {
                    cx.refresh_windows();
                }) {
                    tracing::error!(?err, "failed to watch themes dir");
                }
            });
        })
        .detach();

        tracing::info!(
            total_ms = app_started.elapsed().as_millis(),
            phase_ms = themes_started.elapsed().as_millis(),
            "startup: themes"
        );

        bind_shortcuts(cx);
        cx.on_action(|_: &Quit, cx: &mut GpuiApp| {
            // Keep copied files available to other apps after Atlas exits.
            #[cfg(windows)]
            crate::dnd::windows::ole_clipboard::flush();
            cx.quit();
        });
        #[cfg(windows)]
        cx.on_window_closed(move |cx, _| {
            if !cx.windows().is_empty() {
                return;
            }
            if !warm_resident && !atlas_win_space::tray::is_enabled() {
                return cx.quit();
            }
            // Resident without a window: about 15 to 25 MB, once the window has let go.
            cx.spawn(async move |cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(500))
                    .await;
                if cx.update(|cx| cx.windows().is_empty()) {
                    atlas_win_space::single_instance::trim_working_set();
                }
            })
            .detach();
        })
        .detach();

        #[cfg(feature = "ui-lab")]
        let hidden_preview_lab = std::env::var_os("ATLAS_PREVIEW_LAB").is_some();
        #[cfg(not(feature = "ui-lab"))]
        let hidden_preview_lab = false;
        let preloaded = startup_io.ok().and_then(|t| t.join().ok());
        #[cfg(windows)]
        let in_tray = preloaded
            .as_ref()
            .is_some_and(|p| p.settings.run_in_system_tray);
        #[cfg(windows)]
        cx.set_app_identity(atlas_win_space::APP_ID, "Atlas");
        #[cfg(windows)]
        let icon = app_icon::put_on(cx);
        if !start_in_background {
            open_atlas_window(
                cx,
                handle.clone(),
                preloaded,
                shared_type_icons.clone(),
                app_started,
                initial_paths,
                hidden_preview_lab,
            );
            if !hidden_preview_lab {
                cx.activate(true);
            }
        } else {
            #[cfg(windows)]
            atlas_win_space::single_instance::trim_working_set();
            tracing::info!(
                total_ms = app_started.elapsed().as_millis(),
                "startup: warm resident ready (background)"
            );
        }

        // Single-instance Named Pipe server: incoming `atlas.exe` launches open
        // a new window directly on this warm GPUI host (~35-55 ms) instead of
        // paying cold D3D11/DirectWrite/process initialization again.
        #[cfg(windows)]
        {
            use atlas_win_space::tray::{self, TrayCommand, TrayLabels};
            let (ipc_tx, ipc_rx) = flume::unbounded::<Vec<std::path::PathBuf>>();
            atlas_win_space::single_instance::start_server(move |paths| {
                let _ = ipc_tx.send(paths);
            });
            let open_window = move |cx: &mut GpuiApp, paths: Vec<std::path::PathBuf>| {
                let icons = shared_type_icons.clone();
                let preloaded = load_warm_preloaded(paths.is_empty(), icons.clone());
                let (handle, now) = (handle.clone(), Instant::now());
                open_atlas_window(cx, handle, Some(preloaded), icons, now, paths, false);
                cx.activate(true);
            };
            let open_warm = open_window.clone();
            cx.spawn(async move |cx| {
                while let Ok(paths) = ipc_rx.recv_async().await {
                    cx.update(|cx| open_warm(cx, paths));
                }
            })
            .detach();

            // Icon in the notification area (Settings → General → Run in system tray).
            let (tray_tx, tray_rx) = flume::unbounded();
            tray::init(
                || TrayLabels {
                    open: rust_i18n::t!("tray_open").into_owned(),
                    new_window: rust_i18n::t!("tray_new_window").into_owned(),
                    settings: rust_i18n::t!("tray_settings").into_owned(),
                    quit: rust_i18n::t!("tray_quit").into_owned(),
                },
                move |command| {
                    let _ = tray_tx.send(command);
                },
            );
            tray::set_icon(icon.as_deref());
            tray::set_enabled(in_tray);
            cx.spawn(async move |cx| {
                while let Ok(command) = tray_rx.recv_async().await {
                    cx.update(|cx| {
                        if command == TrayCommand::Quit {
                            crate::dnd::windows::ole_clipboard::flush();
                            tray::shutdown();
                            return cx.quit();
                        }
                        if command == TrayCommand::NewWindow || cx.windows().is_empty() {
                            open_window(cx, Vec::new());
                            if command != TrayCommand::OpenSettings {
                                return;
                            }
                        }
                        let window = cx.active_window().or_else(|| cx.windows().pop());
                        if let Some(window) = window {
                            let _ = window.update(cx, |_, window, cx| {
                                window.activate();
                                if command == TrayCommand::OpenSettings {
                                    window.dispatch_action(Box::new(OpenSettings), cx);
                                }
                            });
                        }
                    });
                }
            })
            .detach();
        }

        if let Some(on_quit) = on_quit {
            let mut on_quit_opt = Some(on_quit);
            cx.on_app_quit(move |_| {
                let cb = on_quit_opt.take();
                async move {
                    if let Some(cb) = cb {
                        cb();
                    }
                }
            })
            .detach();
        }
    });
}

/// The shortcuts that never change. The others are looked up in the commands of the profile.
pub(crate) fn bind_shortcuts(cx: &mut GpuiApp) {
    cx.bind_keys([
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-q", Quit, None),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-q", Quit, None),
        KeyBinding::new("up", NavUp, Some("Atlas")),
        KeyBinding::new("down", NavDown, Some("Atlas")),
        KeyBinding::new("shift-up", ExtendUp, Some("Atlas")),
        KeyBinding::new("shift-down", ExtendDown, Some("Atlas")),
        KeyBinding::new("home", NavHome, Some("Atlas")),
        KeyBinding::new("end", NavEnd, Some("Atlas")),
        KeyBinding::new("pageup", NavPageUp, Some("Atlas")),
        KeyBinding::new("pagedown", NavPageDown, Some("Atlas")),
        KeyBinding::new("ctrl-tab", NextTab, Some("Atlas")),
        KeyBinding::new("ctrl-shift-tab", PrevTab, Some("Atlas")),
        // Phase D: overlays / panels / toggles.
        KeyBinding::new("ctrl-f", OpenSearchInPlace, Some("Atlas")),
        KeyBinding::new("escape", CloseOverlays, Some("Atlas")),
        // Phase D: pane structure.
        KeyBinding::new("alt-tab", FocusNextPane, Some("Atlas")),
        // Phase D: history / location / refresh.
        KeyBinding::new("ctrl-r", RefreshTab, Some("Atlas")),
        KeyBinding::new("ctrl-l", EditLocation, Some("Atlas")),
        KeyBinding::new("alt-up", NavParent, Some("Atlas")),
        // Open/rename/refresh and file clipboard keys resolve through the
        // profile command registry, so remapping removes the old binding.
        // Text input clipboard bindings remain owned by Input context.
    ]);
}

/// The saved settings, in the system's language until another one is chosen.
/// The app and the component kit each keep the language of the interface.
pub(crate) fn set_language(code: &str) {
    rust_i18n::set_locale(code);
    gpui_component::set_locale(code);
    crate::ui::humanize::name_places();
}

fn load_settings() -> atlas_model::settings::Settings {
    let mut settings = atlas_core::util::config::load_settings();
    settings.language.get_or_insert_with(|| {
        closest_language(&sys_locale::get_locale().unwrap_or_default()).to_string()
    });
    settings
}

/// The closest language to the system's among those Atlas is translated to.
fn closest_language(system: &str) -> &'static str {
    let codes = || {
        crate::ui::settings_palette::LANGUAGES
            .iter()
            .map(|(code, _)| *code)
    };
    let mut tag = system.replace('_', "-");
    if tag.starts_with("zh") && ["Hant", "TW", "HK", "MO"].iter().any(|t| tag.contains(t)) {
        return "zh-TW";
    }
    loop {
        if let Some(code) = codes().find(|code| code.eq_ignore_ascii_case(&tag)) {
            return code;
        }
        let Some(end) = tag.rfind('-') else { break };
        tag.truncate(end);
    }
    codes()
        .find(|code| code.split('-').next() == Some(tag.as_str()))
        .unwrap_or("en")
}

#[cfg(test)]
#[test]
fn starts_in_the_closest_language() {
    for (system, expected) in [
        ("fr-FR", "fr"),
        ("fr_CA.UTF-8", "fr"),
        ("pt-PT", "pt-BR"),
        ("zh-Hans-CN", "zh-CN"),
        ("zh-HK", "zh-TW"),
        ("en-GB", "en"),
        ("eo", "en"),
        ("", "en"),
    ] {
        assert_eq!(closest_language(system), expected, "{system}");
    }
}

#[cfg(windows)]
fn load_warm_preloaded(
    restore_session: bool,
    type_icons: crate::app::type_icons::TypeIconCache,
) -> app::PreloadedStartup {
    let settings = load_settings();
    let profiles = atlas_core::util::config::load_profiles();
    let restored_tree = if restore_session {
        atlas_core::util::config::load_session()
    } else {
        None
    };
    let ext_enabled = atlas_core::util::config::load_ext_enabled();
    #[cfg(feature = "provider-host")]
    let cloud_remotes = atlas_core::util::config::load_cloud_remotes();
    #[cfg(feature = "provider-host")]
    let network_shares = atlas_core::util::config::load_network_shares();
    app::PreloadedStartup {
        settings,
        profiles,
        restored_tree,
        ext_enabled,
        #[cfg(feature = "provider-host")]
        cloud_remotes,
        #[cfg(feature = "provider-host")]
        network_shares,
        type_icons,
    }
}

/// A third of a laptop's screen, so that every snap layout stays on offer.
const MIN_WINDOW_SIZE: gpui::Size<gpui::Pixels> = size(px(480.), px(360.));

/// Where a new main window opens: cascaded off an open Atlas window (this
/// process's frontmost one, else the one that spawned this process), else the
/// placement saved at the last close, else `None` (caller centers it).
fn restored_window_bounds(cx: &mut GpuiApp) -> Option<(WindowBounds, gpui::DisplayId)> {
    // Asking the window for its display matters on mixed-DPI setups, where
    // window and display rectangles are in different logical scales.
    let open_window = cx
        .window_stack()
        .and_then(|stack| stack.first().copied())
        .or_else(|| cx.active_window())
        .or_else(|| cx.windows().last().copied())
        .and_then(|handle| {
            cx.update_window(handle, |_, window, cx| {
                (window.window_bounds(), window.display(cx))
            })
            .ok()
        });
    match open_window {
        Some((from, display)) => cascade_from(cx, from, display),
        None => parent_window_bounds().and_then(|from| cascade_from(cx, from, None)),
    }
    .or_else(|| saved_window_bounds(cx))
}

const CASCADE_ENV: &str = "ATLAS_CASCADE_FROM";

/// Placement of the window the user last had in front, as `x,y,w,h,maximized`.
static LAST_PLACEMENT: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Remember the active window's placement so a window opened from it, which may
/// be a separate process, can cascade from it. Called while rendering.
pub(crate) fn note_window_placement(window: &gpui::Window) {
    if !window.is_window_active() {
        return;
    }
    let (b, maximized) = match window.window_bounds() {
        WindowBounds::Windowed(b) | WindowBounds::Fullscreen(b) => (b, false),
        WindowBounds::Maximized(b) => (b, true),
    };
    let value = format!(
        "{},{},{},{},{}",
        f32::from(b.origin.x),
        f32::from(b.origin.y),
        f32::from(b.size.width),
        f32::from(b.size.height),
        u8::from(maximized)
    );
    if let Ok(mut last) = LAST_PLACEMENT.lock() {
        *last = Some(value);
    }
}

/// Hand this window's placement to a process about to open a new window.
pub(crate) fn pass_window_placement(command: &mut std::process::Command) {
    match LAST_PLACEMENT.lock().ok().and_then(|last| last.clone()) {
        Some(value) => command.env(CASCADE_ENV, value),
        None => command.env_remove(CASCADE_ENV),
    };
}

fn parent_window_bounds() -> Option<WindowBounds> {
    parse_placement(&std::env::var(CASCADE_ENV).ok()?)
}

fn parse_placement(value: &str) -> Option<WindowBounds> {
    let n: Vec<f32> = value.split(',').filter_map(|v| v.parse().ok()).collect();
    let [x, y, w, h, maximized] = n[..] else {
        return None;
    };
    let bounds = gpui::Bounds::new(gpui::point(px(x), px(y)), size(px(w), px(h)));
    Some(if maximized != 0. {
        WindowBounds::Maximized(bounds)
    } else {
        WindowBounds::Windowed(bounds)
    })
}

/// One axis of the cascade: step forward, or back when that would leave the
/// display, and always keep the window inside `[low, high]` when it fits.
fn cascade_axis(pos: f32, len: f32, low: f32, high: f32) -> f32 {
    const STEP: f32 = 48.;
    let next = if pos + STEP + len > high {
        pos - STEP
    } else {
        pos + STEP
    };
    next.min(high - len).max(low)
}

/// Same size as `from`, shifted 48 px right and down so its title bar stays
/// clickable. Near the right/bottom edge it shifts left/up instead, and it is
/// always kept wholly on the display holding `from`.
fn cascade_from(
    cx: &GpuiApp,
    from: WindowBounds,
    display: Option<std::rc::Rc<dyn gpui::PlatformDisplay>>,
) -> Option<(WindowBounds, gpui::DisplayId)> {
    let (bounds, maximized) = match from {
        WindowBounds::Windowed(b) | WindowBounds::Fullscreen(b) => (b, false),
        WindowBounds::Maximized(b) => (b, true),
    };
    let (x, y, w, h) = (
        f32::from(bounds.origin.x),
        f32::from(bounds.origin.y),
        f32::from(bounds.size.width),
        f32::from(bounds.size.height),
    );
    // The display holding most of the window decides which edges to avoid;
    // `display` is that display when the window itself could be asked.
    let overlap = |d: &std::rc::Rc<dyn gpui::PlatformDisplay>| {
        let o = d.bounds().intersect(&bounds);
        f32::from(o.size.width) * f32::from(o.size.height)
    };
    let displays = cx.displays();
    let display = match display {
        Some(display) => display,
        None => displays
            .iter()
            .max_by(|a, b| overlap(a).total_cmp(&overlap(b)))?
            .clone(),
    };
    let area = display.bounds();
    let (left, top) = (f32::from(area.origin.x), f32::from(area.origin.y));
    let (right, bottom) = (
        left + f32::from(area.size.width),
        top + f32::from(area.size.height),
    );
    let cascaded = gpui::Bounds::new(
        gpui::point(
            px(cascade_axis(x, w, left, right)),
            px(cascade_axis(y, h, top, bottom)),
        ),
        bounds.size,
    );
    Some((
        if maximized {
            WindowBounds::Maximized(cascaded)
        } else {
            WindowBounds::Windowed(cascaded)
        },
        display.id(),
    ))
}

fn usable_display_bounds(display: &dyn gpui::PlatformDisplay) -> gpui::Bounds<gpui::Pixels> {
    let visible = display.visible_bounds();
    if f32::from(visible.size.width) > 0. && f32::from(visible.size.height) > 0. {
        visible
    } else {
        display.bounds()
    }
}

/// Center a window of `desired` size inside `area`, shrinking it to fit when
/// `area` is smaller (for example on a 1080p display at 150% DPI scaling where
/// the logical working area is 1280×680 or 1280×720).
fn fit_centered_bounds(
    desired: gpui::Size<gpui::Pixels>,
    area: gpui::Bounds<gpui::Pixels>,
) -> gpui::Bounds<gpui::Pixels> {
    let width = f32::from(desired.width).min(f32::from(area.size.width));
    let height = f32::from(desired.height).min(f32::from(area.size.height));
    let origin_x = f32::from(area.origin.x) + ((f32::from(area.size.width) - width) / 2.).max(0.);
    let origin_y = f32::from(area.origin.y) + ((f32::from(area.size.height) - height) / 2.).max(0.);
    gpui::Bounds::new(
        gpui::point(px(origin_x), px(origin_y)),
        size(px(width), px(height)),
    )
}

fn default_window_bounds(cx: &GpuiApp) -> WindowBounds {
    centered_bounds(size(px(1280.), px(800.)), cx)
}

/// In the middle of the main screen, and no larger than what is free there.
fn centered_bounds(desired: gpui::Size<gpui::Pixels>, cx: &GpuiApp) -> WindowBounds {
    if let Some(display) = cx.primary_display() {
        let area = usable_display_bounds(display.as_ref());
        if f32::from(area.size.width) > 0. && f32::from(area.size.height) > 0. {
            return WindowBounds::Windowed(fit_centered_bounds(desired, area));
        }
    }
    WindowBounds::centered(desired, cx)
}

/// Placement saved at the last close, or `None` (first run, or the saved spot is
/// no longer on any connected display, e.g. an unplugged monitor).
fn saved_window_bounds(cx: &GpuiApp) -> Option<(WindowBounds, gpui::DisplayId)> {
    let saved = atlas_core::util::config::load_window_state()?;
    let bounds = gpui::Bounds::new(
        gpui::point(px(saved.x), px(saved.y)),
        size(px(saved.width), px(saved.height)).max(&MIN_WINDOW_SIZE),
    );
    // The backend accepts bounds only on the display holding their center.
    let display = cx
        .displays()
        .into_iter()
        .find(|display| display.bounds().contains(&bounds.center()))?;
    // The title bar must be reachable, or the window could not be dragged back.
    let title_bar = gpui::Bounds::new(bounds.origin, size(bounds.size.width, px(40.)));
    let visible = usable_display_bounds(display.as_ref()).intersect(&title_bar);
    if f32::from(visible.size.width) < 100. || f32::from(visible.size.height) < 20. {
        return None;
    }
    Some((
        if saved.maximized {
            WindowBounds::Maximized(bounds)
        } else {
            WindowBounds::Windowed(bounds)
        },
        display.id(),
    ))
}

fn save_window_placement(window: &gpui::Window) {
    save_bounds(window.window_bounds());
}

/// Save the last placement seen while rendering, for exits that never reach the
/// title-bar close callback (Ctrl+Q, closing the last tab).
pub(crate) fn save_last_placement() {
    let last = LAST_PLACEMENT.lock().ok().and_then(|last| last.clone());
    if let Some(bounds) = last.as_deref().and_then(parse_placement) {
        save_bounds(bounds);
    }
}

fn save_bounds(bounds: WindowBounds) {
    use atlas_core::util::config::{save_window_state, WindowState};
    let (bounds, maximized) = match bounds {
        WindowBounds::Windowed(b) => (b, false),
        WindowBounds::Maximized(b) => (b, true),
        // Fullscreen is not restored; remember the normal size instead.
        WindowBounds::Fullscreen(b) => (b, false),
    };
    save_window_state(&WindowState {
        x: bounds.origin.x.into(),
        y: bounds.origin.y.into(),
        width: bounds.size.width.into(),
        height: bounds.size.height.into(),
        maximized,
    });
}

#[allow(clippy::too_many_arguments)]
fn open_atlas_window(
    cx: &mut GpuiApp,
    handle: tokio::runtime::Handle,
    preloaded: Option<app::PreloadedStartup>,
    fallback_type_icons: crate::app::type_icons::TypeIconCache,
    app_started: Instant,
    initial_paths: Vec<std::path::PathBuf>,
    hidden_preview_lab: bool,
) {
    let show_titlebar = preloaded
        .as_ref()
        .map(|p| p.settings.show_titlebar)
        .unwrap_or_else(|| atlas_core::util::config::load_settings().show_titlebar);
    let placement = restored_window_bounds(cx);
    let window_options = WindowOptions {
        // Windows delivers demand-driven frames through WM_PAINT. A hidden
        // window may never receive it, so visibility cannot wait for a frame.
        show: !hidden_preview_lab,
        focus: !hidden_preview_lab,
        // Atlas is already demand-driven (0 FPS when idle), so never cap
        // active scrolling/hovering/loading frames to 30 FPS when unfocused.
        inactive_frame_interval: None,
        titlebar: Some(TitleBar::title_bar_options()),
        // On Linux (X11/Muffin/Cinnamon, Xfwm, Wayland xdg-decoration), GPUI
        // defaults `window_decorations: None` to `Server`, which paints a native
        // OS titlebar on top of Atlas's integrated controls (double controls).
        // Keep `None` on Windows/macOS so platform defaults stay untouched.
        window_decorations: {
            #[cfg(target_os = "linux")]
            {
                Some(if show_titlebar {
                    gpui::WindowDecorations::Client
                } else {
                    gpui::WindowDecorations::Server
                })
            }
            #[cfg(not(target_os = "linux"))]
            {
                let _ = show_titlebar;
                None
            }
        },
        window_bounds: Some(
            placement
                .as_ref()
                .map_or_else(|| default_window_bounds(cx), |(bounds, _)| *bounds),
        ),
        // Bounds are logical pixels of one display; without its id they would be
        // checked against the primary display and discarded.
        display_id: placement.map(|(_, display)| display),
        window_min_size: Some(MIN_WINDOW_SIZE),
        app_id: Some("atlas".to_string()),
        ..Default::default()
    };

    let window_started = Instant::now();
    if let Err(err) = cx.open_window(window_options, move |window, cx| {
        tracing::info!(
            total_ms = app_started.elapsed().as_millis(),
            phase_ms = window_started.elapsed().as_millis(),
            "startup: window callback"
        );
        window.set_window_title("Atlas");
        let initial_paths = initial_paths.clone();
        let view = cx.new(|cx| {
            if let Some(preloaded) = preloaded {
                app::App::new_with_preloaded(
                    handle,
                    preloaded,
                    app_started,
                    initial_paths,
                    window,
                    cx,
                )
            } else {
                let settings = load_settings();
                let profiles = atlas_core::util::config::load_profiles();
                let preload_session = initial_paths.is_empty()
                    && std::env::var_os("ATLAS_TAB_TRANSFER_TOKEN").is_none();
                let restored_tree = if preload_session {
                    atlas_core::util::config::load_session()
                } else {
                    None
                };
                let ext_enabled = atlas_core::util::config::load_ext_enabled();
                #[cfg(feature = "provider-host")]
                let cloud_remotes = atlas_core::util::config::load_cloud_remotes();
                #[cfg(feature = "provider-host")]
                let network_shares = atlas_core::util::config::load_network_shares();
                app::App::new_with_preloaded(
                    handle,
                    app::PreloadedStartup {
                        settings,
                        profiles,
                        restored_tree,
                        ext_enabled,
                        #[cfg(feature = "provider-host")]
                        cloud_remotes,
                        #[cfg(feature = "provider-host")]
                        network_shares,
                        type_icons: fallback_type_icons,
                    },
                    app_started,
                    initial_paths,
                    window,
                    cx,
                )
            }
        });
        // Apply the active theme before Root::new / first draw so frame 1
        // does not invalidate and rebuild all retained views mid-render.
        view.update(cx, |app, cx| {
            if app.theme_dirty {
                app.theme_dirty = false;
                app.apply_active_theme(window, cx);
            }
        });
        #[cfg(feature = "ui-lab")]
        crate::ui::preview_lab::install(&view, window, cx);
        app::App::schedule_startup_cleanup(cx);
        if !hidden_preview_lab {
            let win_handle = window.window_handle();
            cx.spawn(async move |cx| {
                for delay_ms in [40u64, 160u64] {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(delay_ms))
                        .await;
                    let active = cx
                        .update_window(win_handle, |_, window, _| {
                            if !window.is_window_active() {
                                window.activate();
                            }
                            window.is_window_active()
                        })
                        .unwrap_or(true);
                    tracing::info!(delay_ms, active, "startup: focus check");
                    if active {
                        break;
                    }
                }
            })
            .detach();
        }
        // Autosave: persist settings/session/profiles when the app is
        // about to quit, gated by the user's autosave-session setting.
        let weak_app = view.downgrade();
        let closing_app = view.downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            let allowed = closing_app
                .update(cx, |app, cx| {
                    let allowed = app.close_native_vault(false);
                    // The title-bar close destroys the window (and this
                    // view) before `on_app_quit` runs, so persist here.
                    if allowed {
                        app.save_on_quit();
                    }
                    cx.notify();
                    allowed
                })
                .unwrap_or(true);
            if allowed && !hidden_preview_lab {
                save_window_placement(window);
            }
            allowed
        });
        cx.on_app_quit(move |cx| {
            #[cfg(feature = "ui-lab")]
            if std::env::var_os("ATLAS_PREVIEW_LAB").is_some() {
                return std::future::ready(());
            }
            weak_app.update(cx, |app, _cx| app.save_on_quit()).ok();
            // Windows still open means the title-bar close did not save placement.
            if !hidden_preview_lab && !cx.windows().is_empty() {
                save_last_placement();
            }
            atlas_core::util::config::flush();
            // OS end-session exits the process from inside gpui, so this,
            // not the end of `main`, is the last orderly point.
            #[cfg(windows)]
            {
                atlas_win_space::tray::shutdown();
                atlas_win_space::crash::mark_clean_exit();
            }
            std::future::ready(())
        })
        .detach();
        let checkpoint_app = view.downgrade();
        cx.spawn(async move |cx| loop {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(60))
                .await;
            if checkpoint_app
                .update(cx, |app, _| app.autosave_checkpoint())
                .is_err()
            {
                break;
            }
        })
        .detach();
        // The top-level window view must be `Root` (mount point for
        // gpui-component overlays, modals and notifications).
        cx.new(|cx| Root::new(view, window, cx))
    }) {
        tracing::error!(?err, "failed to open window");
    }
    tracing::info!(
        total_ms = app_started.elapsed().as_millis(),
        phase_ms = window_started.elapsed().as_millis(),
        "startup: open window"
    );
}
#[cfg(feature = "ui-lab")]
pub fn run_vault_diagnostic(directory: std::path::PathBuf) -> anyhow::Result<()> {
    app::vault::diagnostic::run(directory)
}

#[cfg(test)]
mod cascade_tests {
    use super::{cascade_axis, fit_centered_bounds};
    use gpui::{point, px, size, Bounds};

    #[test]
    fn steps_forward_when_there_is_room() {
        assert_eq!(cascade_axis(100., 900., 0., 1920.), 148.);
    }

    #[test]
    fn steps_back_near_the_far_edge() {
        // 1000 + 900 + 48 > 1920, so go back instead.
        assert_eq!(cascade_axis(1000., 900., 0., 1920.), 952.);
    }

    #[test]
    fn stays_inside_the_display() {
        // Wider than the display: pinned to the near edge.
        assert_eq!(cascade_axis(10., 1300., 0., 1080.), 0.);
        // Stepping back would cross the near edge: clamped to it.
        assert_eq!(cascade_axis(20., 1070., 0., 1080.), 0.);
    }

    #[test]
    fn default_window_clamps_to_high_dpi_work_area() {
        // 1920x1080 at 150% DPI scaling => 1280x680 logical work area.
        let area = Bounds::new(point(px(0.), px(0.)), size(px(1280.), px(680.)));
        let fitted = fit_centered_bounds(size(px(1280.), px(800.)), area);
        assert_eq!(fitted.origin, point(px(0.), px(0.)));
        assert_eq!(fitted.size, size(px(1280.), px(680.)));
    }

    #[test]
    fn default_window_centers_on_larger_display() {
        let area = Bounds::new(point(px(0.), px(0.)), size(px(1920.), px(1040.)));
        let fitted = fit_centered_bounds(size(px(1280.), px(800.)), area);
        assert_eq!(fitted.origin, point(px(320.), px(120.)));
        assert_eq!(fitted.size, size(px(1280.), px(800.)));
    }
}
