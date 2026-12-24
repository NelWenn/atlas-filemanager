//! Real GPUI dispatch and GPU captures without taking over the user's desktop.
use super::{
    App, AtlasCmd, CtxAct, CtxItem, UiItemKind, UiNativeItem, MORE_GROUP, OPEN_WITH_GROUP,
};
use anyhow::{ensure, Context as _};
use gpui::prelude::*;
use gpui::{
    point, px, size, Entity, Focusable as _, Keystroke, Window, WindowBounds, WindowOptions,
};
use gpui_component::{Root, ThemeRegistry, TitleBar};
use std::{path::PathBuf, time::Instant};

fn native(id: u32, title: &str, kind: UiItemKind) -> UiNativeItem {
    UiNativeItem {
        id,
        title: title.into(),
        verb: None,
        icon: None,
        kind,
        disabled: false,
    }
}

/// The items a Windows shell adds, for checks on every system.
fn shell_items() -> Vec<UiNativeItem> {
    let leaf = |id, title| native(id, title, UiItemKind::Normal);
    let app = |id, title, rgb: [u8; 3]| {
        let disc = image::RgbaImage::from_fn(32, 32, |x, y| {
            let (x, y) = (x as f32 - 15.5, y as f32 - 15.5);
            let inside = x.hypot(y) < 14.0;
            image::Rgba([rgb[2], rgb[1], rgb[0], if inside { 255 } else { 0 }])
        });
        let icon = gpui::RenderImage::new(vec![image::Frame::new(disc)]);
        UiNativeItem {
            icon: Some(std::sync::Arc::new(icon)),
            ..leaf(id, title)
        }
    };
    vec![
        UiNativeItem {
            verb: Some("openwith".into()),
            ..native(
                100,
                "Native chooser in any language",
                UiItemKind::Submenu {
                    children: Some(vec![
                        app(101, "Excel", [33, 115, 70]),
                        app(110, "LibreOffice Calc", [16, 124, 65]),
                        app(111, "Bloc-notes", [0, 120, 212]),
                        native(0, "", UiItemKind::Separator),
                        leaf(102, "Choisir une autre application…"),
                    ]),
                },
            )
        },
        app(103, "Ouvrir avec Notepad++", [140, 200, 60]),
        leaf(104, "Analyser avec Microsoft Defender…"),
        native(0, "", UiItemKind::Separator),
        UiNativeItem {
            kind: UiItemKind::Submenu {
                children: Some(vec![
                    leaf(106, "Ouvrir l'archive"),
                    leaf(107, "Ajouter à l'archive…"),
                ]),
            },
            ..app(105, "7-Zip", [142, 142, 147])
        },
        leaf(108, "Copier en tant que chemin d'accès"),
        leaf(109, "Restaurer les versions précédentes"),
    ]
}

/// Open the menu of `path` as on Windows, where the shell has yet to answer.
pub(crate) fn open_waiting_for_shell(
    app: &Entity<App>,
    path: PathBuf,
    window: &mut Window,
    cx: &mut gpui::App,
) -> anyhow::Result<()> {
    app.update(cx, |app, cx| {
        app.open_ctx_menu(vec![path], point(px(400.), px(140.)), window, cx);
        let menu = app.ctx_menu.as_mut().context("menu did not open")?;
        #[cfg(windows)]
        if let Some(worker) = &app.shell_menu {
            worker.send(crate::shell_menu::ShellMenuRequest::Dismiss { id: menu.menu_id });
        }
        // Ignore late events from the real shell build during this deterministic check.
        menu.menu_id += 1_000_000_000;
        menu.native.clear();
        menu.loading = true;
        menu.stale = false;
        menu.open_with = true;
        menu.more = true;
        menu.desktop_apps.clear();
        app.ctx_rebuild(cx);
        Ok(())
    })
}

pub(crate) fn shell_answers(app: &Entity<App>, cx: &mut gpui::App) {
    app.update(cx, |app, cx| app.ctx_native_arrived(shell_items(), cx));
}

/// Open the submenu called `name`, as the Right key or a resting pointer does on its row.
pub(crate) fn open_submenu(
    app: &Entity<App>,
    name: &str,
    from_keyboard: bool,
    cx: &mut gpui::App,
) -> anyhow::Result<()> {
    app.update(cx, |app, cx| {
        let row = app
            .ctx_root_items()
            .iter()
            .position(|item| item.label.as_ref() == name)
            .with_context(|| format!("no submenu {name}"))?;
        app.ctx_open_level(0, row, from_keyboard, cx);
        Ok(())
    })
}

pub(crate) fn prepare_open_with(
    app: &Entity<App>,
    path: PathBuf,
    window: &mut Window,
    cx: &mut gpui::App,
) -> anyhow::Result<()> {
    open_waiting_for_shell(app, path, window, cx)?;
    app.update(cx, |app, _| {
        let menu = app.ctx_menu.as_mut().context("menu did not open")?;
        menu.desktop_apps = (1..=8)
            .map(|i| {
                atlas_core::fs::desktop_apps::DesktopApp::parse_str(
                    &format!("test-{i}.desktop"),
                    &format!(
                        "[Desktop Entry]\nType=Application\nName=Application {i}\nExec=fixture-only %F\n"
                    ),
                )
                .context("fixture application did not parse")
            })
            .collect::<anyhow::Result<_>>()?;
        anyhow::Ok(())
    })?;
    shell_answers(app, cx);
    app.update(cx, |app, cx| {
        // Down to the "Open with" row.
        app.ctx_step(true, cx);
        app.ctx_step(true, cx);
        let root = &app.ctx_menu.as_ref().context("menu closed")?.levels[0];
        ensure!(
            root.selected
                .is_some_and(|row| matches!(root.items[row].act, CtxAct::Submenu(OPEN_WITH_GROUP))),
            "Open with is not the second row"
        );
        Ok(())
    })
}

pub(crate) fn check_open_with(
    app: &Entity<App>,
    expanded: bool,
    cx: &gpui::App,
) -> anyhow::Result<()> {
    let app = app.read(cx);
    let menu = app.ctx_menu.as_ref().context("menu closed")?;
    let group = |item: &&CtxItem| matches!(item.act, CtxAct::Submenu(OPEN_WITH_GROUP));
    let native = |items: &[CtxItem], ids: &[u32]| {
        items
            .iter()
            .filter(|item| matches!(item.act, CtxAct::Native(id) if ids.contains(&id)))
            .count()
    };
    let root = &menu.levels[0].items;
    ensure!(
        root.iter().filter(group).count() == 1,
        "Expected exactly one Open with group"
    );
    ensure!(
        native(root, &[100, 101, 102, 103]) == 0
            && native(&app.ctx_group_items(MORE_GROUP), &[100, 101, 102, 103]) == 0,
        "Native Open with escaped the group"
    );
    ensure!(
        menu.levels.len() == if expanded { 2 } else { 1 },
        "Applications must stay in their submenu"
    );
    if expanded {
        let open = &menu.levels[1];
        let apps = |item: &&CtxItem| matches!(item.act, CtxAct::DesktopApp { .. });
        ensure!(
            open.items.iter().filter(apps).count() == 8,
            "All eight applications must be reachable"
        );
        ensure!(
            native(&open.items, &[101, 102, 103]) == 3,
            "Native application chooser disappeared"
        );
        ensure!(
            menu.active == 1 && open.selected == Some(0),
            "The keyboard did not step into the submenu"
        );
    }
    ensure!(
        app.ctx_search_items("Application 8").iter().any(
            |item| matches!(&item.act, CtxAct::DesktopApp { app, .. } if app.name == "Application 8")
        ),
        "Search lost the eighth app"
    );
    Ok(())
}

fn draw(window: &mut Window, cx: &mut gpui::App) {
    window.simulate_next_frame(cx);
    window.refresh();
    window.draw(cx).clear(cx);
}

fn key(value: &str, window: &mut Window, cx: &mut gpui::App) -> anyhow::Result<()> {
    window.dispatch_keystroke(Keystroke::parse(value)?, cx);
    draw(window, cx);
    Ok(())
}

fn type_text(value: &str, window: &mut Window, cx: &mut gpui::App) {
    for character in value.chars() {
        window.dispatch_keystroke(
            Keystroke {
                key: character.to_string(),
                key_char: Some(character.to_string()),
                modifiers: Default::default(),
            },
            cx,
        );
        draw(window, cx);
    }
}

fn assert_query(
    app: &Entity<App>,
    query: &str,
    window: &Window,
    cx: &gpui::App,
) -> anyhow::Result<()> {
    let app = app.read(cx);
    let menu = app
        .ctx_menu
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("menu closed"))?;
    let input = menu.input.read(cx);
    ensure!(
        input.value() == query,
        "expected query {query:?}, got {:?}",
        input.value()
    );
    ensure!(
        input.focus_handle(cx).is_focused(window),
        "menu search lost focus"
    );
    ensure!(
        !app.state
            .active_tab_state()
            .is_some_and(|tab| tab.search.active),
        "menu typing activated the pane filter"
    );
    Ok(())
}

fn check_menu(
    app: &Entity<App>,
    directory: &std::path::Path,
    label: &str,
    window: &mut Window,
    cx: &mut gpui::App,
) -> anyhow::Result<()> {
    assert_query(app, "", window, cx)?;
    let state = app.read(cx).ctx_menu.as_ref().unwrap();
    ensure!(!state.loading, "native shell menu did not finish loading");
    #[cfg(windows)]
    ensure!(
        !state.native.is_empty(),
        "expected real native shell commands"
    );
    ensure!(
        !state
            .native
            .iter()
            .any(|item| item.title.eq_ignore_ascii_case("properties")
                || item.title.eq_ignore_ascii_case("propiedades")),
        "native Properties duplicates Atlas Properties"
    );
    window
        .render_to_image()?
        .save(directory.join(format!("{label}-open.png")))?;
    type_text("prop", window, cx);
    assert_query(app, "prop", window, cx)?;
    let shown = app.read(cx).ctx_menu.as_ref().context("menu closed")?;
    ensure!(
        shown.levels[0]
            .items
            .iter()
            .any(|item| matches!(item.act, CtxAct::Atlas(AtlasCmd::Properties))),
        "Properties not searchable"
    );
    window
        .render_to_image()?
        .save(directory.join(format!("{label}-search.png")))?;
    key("ctrl-a", window, cx)?;
    type_text("café🚀", window, cx);
    assert_query(app, "café🚀", window, cx)?;
    key("backspace", window, cx)?;
    assert_query(app, "café", window, cx)?;
    key("ctrl-z", window, cx)?;
    assert_query(app, "café🚀", window, cx)?;
    key("ctrl-a", window, cx)?;
    key("backspace", window, cx)?;
    assert_query(app, "", window, cx)?;
    key("escape", window, cx)?;
    ensure!(
        app.read(cx).ctx_menu.is_none(),
        "Escape did not close the menu"
    );
    Ok(())
}

pub fn run(directory: PathBuf) -> anyhow::Result<()> {
    std::fs::create_dir_all(&directory)?;
    // Shell namespace parsing expects a normal drive path, not std's verbatim
    // filesystem prefix (the fixtures themselves are still canonical paths).
    let directory = directory.canonicalize()?;
    let directory = PathBuf::from(directory.to_string_lossy().trim_start_matches(r"\\?\"));
    let fixtures = directory.join("fixtures");
    std::fs::create_dir_all(&fixtures)?;
    let file = fixtures.join("menu-fixture.txt");
    std::fs::write(&file, "Context menu regression fixture\n")?;
    let config = directory.join("config");
    std::fs::create_dir_all(&config)?;
    std::env::set_var("ATLAS_CONFIG_DIR", &config);
    let mut profiles = atlas_model::profiles::ProfileManager::default();
    profiles.profiles[0].theme = "Atlas Dracula".into();
    std::fs::write(
        config.join("profiles.json"),
        serde_json::to_vec_pretty(&profiles)?,
    )?;
    rust_i18n::set_locale("es");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let rt = runtime.handle().clone();
    let failure = directory.join("failed.txt");
    let result = std::rc::Rc::new(std::cell::RefCell::new(Ok(())));
    let final_result = result.clone();
    gpui_platform::application()
        .with_assets(crate::assets::AtlasAssets)
        .run(move |cx| {
            gpui_component::init(cx);
            cx.text_system()
                .add_fonts(crate::assets::bundled_fonts())
                .unwrap();
            ThemeRegistry::global_mut(cx)
                .load_themes_from_str(include_str!("../../../assets/themes/atlas-themes.json"))
                .unwrap();
            let mut app = None;
            let window = cx
                .open_window(
                    WindowOptions {
                        show: false,
                        focus: false,
                        titlebar: Some(TitleBar::title_bar_options()),
                        window_bounds: Some(WindowBounds::centered(size(px(1280.), px(800.)), cx)),
                        ..Default::default()
                    },
                    |window, cx| {
                        let view = cx.new(|cx| {
                            App::new(
                                rt,
                                atlas_model::settings::Settings {
                                    disable_animations: true,
                                    autosave_session: false,
                                    getting_started_seen: true,
                                    show_inspector: false,
                                    ..Default::default()
                                },
                                Instant::now(),
                                vec![fixtures],
                                window,
                                cx,
                            )
                        });
                        app = Some(view.clone());
                        cx.new(|cx| Root::new(view, window, cx))
                    },
                )
                .unwrap();
            let app = app.unwrap();
            let window: gpui::AnyWindowHandle = window.into();
            cx.spawn(async move |cx| {
                window
                    .update(cx, |_, window, _| window.resize(size(px(1280.), px(800.))))
                    .unwrap();
                for _ in 0..30 {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(50))
                        .await;
                    window.update(cx, |_, window, cx| draw(window, cx)).unwrap();
                }
                let checked: anyhow::Result<()> = async {
                    let mut checks = Vec::new();
                    for (label, theme, zoom) in [
                        ("dark", "Atlas Dracula", 1.0),
                        ("light", "Atlas Light", 1.0),
                        ("zoom", "Atlas Dracula", 1.5),
                    ] {
                        window.update(cx, |_, window, cx| {
                            app.update(cx, |app, cx| {
                                app.set_theme(theme.into());
                                app.state.settings.global_zoom = zoom;
                                app.apply_active_theme(window, cx);
                                app.open_ctx_menu(
                                    vec![file.clone()],
                                    point(px(420.), px(120.)),
                                    window,
                                    cx,
                                );
                                cx.notify();
                            });
                            draw(window, cx);
                        })?;
                        for _ in 0..30 {
                            cx.background_executor()
                                .timer(std::time::Duration::from_millis(50))
                                .await;
                            window.update(cx, |_, window, cx| draw(window, cx))?;
                        }
                        window.update(cx, |_, window, cx| {
                            check_menu(&app, &directory, label, window, cx)
                        })??;
                        checks.push(format!(
                            "{label}: immediate typing, search, Unicode, editing, undo and Escape"
                        ));
                    }
                    std::fs::write(
                        directory.join("verification.json"),
                        serde_json::to_vec_pretty(&checks)?,
                    )?;
                    Ok(())
                }
                .await;
                if let Err(error) = &checked {
                    let _ = std::fs::write(&failure, format!("{error:#}"));
                }
                *result.borrow_mut() = checked;
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        });
    let outcome = std::mem::replace(&mut *final_result.borrow_mut(), Ok(()));
    outcome
}
