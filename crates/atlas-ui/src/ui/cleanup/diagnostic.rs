//! Pictures and interaction checks of the panel, in an isolated profile and over invented
//! figures. With windows-cleanup enabled, execution tests touch only the files this harness
//! creates in a unique directory under the trusted user Temp.
use super::*;
use crate::app::App as AtlasApp;
use anyhow::ensure;
use atlas_model::cleanup::{
    CleanupCandidate, CleanupResult, DiskEntry, FileIdentity, ScanBackend, ScanStatus,
};
use gpui::*;
use gpui_component::{Root, ThemeRegistry, TitleBar};

/// Name, megabytes, folder or not.
pub(crate) type Invented = (&'static str, u64, bool);

const DISK: &[Invented] = &[
    ("Projets", 47_600, true),
    ("Montage vacances.zip", 11_100, false),
    ("Photos", 10_900, true),
    ("Textures 4K", 9_400, true),
    ("Enregistrements", 6_100, true),
    ("Téléchargements", 4_600, true),
    ("Interview — version longue.mov", 3_200, false),
    ("Musique", 2_200, true),
    ("Documents", 1_700, true),
    ("Archives", 900, true),
    ("Sauvegarde.zip", 520, false),
    ("Bureau", 310, true),
    ("Modèles", 120, true),
    ("Polices", 40, true),
];
const RENDERS: &[Invented] = &[
    ("Présentation finale.mp4", 5_300, false),
    ("Essais", 3_900, true),
    ("Affiche 60 × 80.psd", 2_450, false),
    ("Séquences", 1_800, true),
    ("Bande-son.wav", 740, false),
    ("Couverture.png", 210, false),
];

fn draw(window: &mut Window, cx: &mut gpui::App) {
    window.simulate_next_frame(cx);
    window.refresh();
    window.draw(cx).clear(cx);
}

/// Stops what the panel really reads, then shows `entries` as the content of `folder`.
fn invent(panel: &mut CleanupPanel, folder: &str, entries: &[Invented], status: ScanStatus) {
    panel.job = None;
    panel.generation += 1;
    panel.hovered = None;
    panel.selected = None;
    panel.current = panel.volume.join(folder);
    let mut entries: Vec<_> = entries
        .iter()
        .map(|(name, megabytes, directory)| DiskEntry {
            path: panel.current.join(name),
            bytes: megabytes * 1024 * 1024,
            directory: *directory,
        })
        .collect();
    entries.sort_by_key(|entry| std::cmp::Reverse(entry.bytes));
    panel.capacity = Some((512_000_000_000, 97_400_000_000));
    panel.snapshot = Arc::new(DiskSnapshot {
        generation: panel.generation,
        root: panel.current.clone(),
        status,
        bytes: entries.iter().map(|e| e.bytes).sum(),
        entry_count: if entries.is_empty() { 0 } else { 324_812 },
        skipped: if entries.is_empty() { 0 } else { 12 },
        entries,
        ..Default::default()
    });
    panel.rows = Arc::default();
    panel.rebuild();
}

/// Four categories of old files that exist nowhere.
fn invent_categories(panel: &mut CleanupPanel) {
    let found = |root: &str, names: &[&str], files: u64, megabytes: u64| -> Vec<DiskEntry> {
        let weights: u64 = (1..=files).sum();
        (0..files)
            .map(|i| DiskEntry {
                path: PathBuf::from(root)
                    .join(format!("{i:04}"))
                    .join(names[i as usize % names.len()]),
                bytes: megabytes * 1024 * 1024 * (files - i) / weights,
                directory: false,
            })
            .collect()
    };
    let local = "/Users/Camille/AppData/Local";
    let category = |key, folder: &str, names: &[&str], files, megabytes| {
        let root = format!("{local}/{folder}");
        let mut cat = CatState::new(key, vec![root.clone().into()]);
        cat.add(0, &found(&root, names, files, megabytes));
        cat
    };
    panel.cat_jobs.clear();
    panel.cat_generation += 1;
    panel.cat_pending = 0;
    panel.tab = Tab::Cleanup;
    panel.cats = vec![
        category(
            "cleanup_cat_temp",
            "Temp",
            &["installation.log", "aperçu.png", "archive.zip"],
            214,
            720,
        ),
        category(
            "cleanup_cat_browser",
            "Chrome/Cache",
            &["f_0012a4", "data_3", "index"],
            3_118,
            1_290,
        ),
        category(
            "cleanup_cat_crash",
            "CrashDumps",
            &["Lecteur.dmp", "Rapport.txt"],
            12,
            36,
        ),
        category(
            "cleanup_cat_dev",
            "npm-cache",
            &["paquet.tgz", "index.json"],
            942,
            2_670,
        ),
    ];
}

/// The plans a review of the ticked files would give; none of them can be executed.
fn invent_plans(panel: &mut CleanupPanel) {
    let jobs: Vec<_> = panel.cats.iter().flat_map(CatState::jobs).collect();
    let sizes: std::collections::HashMap<_, _> = panel
        .cats
        .iter()
        .flat_map(|cat| &cat.found)
        .map(|file| (file.path.clone(), file.bytes))
        .collect();
    panel.plans = jobs
        .into_iter()
        .map(|(root, files)| CleanupPlan {
            version: 1,
            id: "synthetic-not-executable".into(),
            created_unix_seconds: 0,
            volume_root: panel.volume.clone(),
            temp_root: root,
            candidates: files
                .into_iter()
                .map(|path| CleanupCandidate {
                    identity: FileIdentity {
                        volume: 0,
                        id: [0; 16],
                        bytes: sizes.get(&path).copied().unwrap_or_default(),
                        modified: 0,
                        links: 1,
                    },
                    path,
                    ancestors: Vec::new(),
                })
                .collect(),
        })
        .collect();
}

/// The panel in one of its states, over invented figures: this disk is never read.
pub(crate) fn stage(app: &Entity<AtlasApp>, state: &str, cx: &mut gpui::App) {
    let parent = app.downgrade();
    let panel = cx.new(|cx| {
        let mut panel = CleanupPanel::new(PathBuf::from("/nonexistent"), parent, cx);
        panel.volume = PathBuf::from("/");
        panel.name_drive();
        invent(&mut panel, "", DISK, ScanStatus::Partial);
        match state {
            "selected" => {
                panel.select(1);
                panel.hovered = Some(panel.volume.join("Documents"));
            }
            "list" => panel.list_only = true,
            "folder" => {
                let deep = "Projets/Site web/Version 2/Rendus";
                invent(&mut panel, deep, RENDERS, ScanStatus::Partial);
            }
            "empty" => {
                let empty = "Projets/Nouveau dossier";
                invent(&mut panel, empty, &[], ScanStatus::Complete);
            }
            "growing" => invent(&mut panel, "", DISK, ScanStatus::Scanning),
            "scanning" | "failed" => {
                invent(&mut panel, "", &[], ScanStatus::Scanning);
                let mut snapshot = (*panel.snapshot).clone();
                if state == "failed" {
                    snapshot.status = ScanStatus::Failed;
                    snapshot.message = Some("cleanup_unavailable".into());
                } else {
                    snapshot.progress = Some(0.42);
                    snapshot.backend = ScanBackend::NtfsMft;
                    snapshot.message = Some("cleanup_reading_mft".into());
                }
                panel.snapshot = Arc::new(snapshot);
            }
            "clean" | "looking" | "files" | "confirm" => {
                invent_categories(&mut panel);
                match state {
                    "looking" => {
                        panel.cat_pending = 2;
                        let roots = vec![PathBuf::from("/a")];
                        panel.cats[1] = CatState::new("cleanup_cat_browser", roots.clone());
                        panel.cats[3] = CatState::new("cleanup_cat_dev", roots);
                    }
                    "files" => {
                        panel.open_cat = Some(3);
                        panel.cats[3].tick(Some(2), false);
                    }
                    "confirm" => {
                        panel.cats[2].tick(None, false);
                        invent_plans(&mut panel);
                    }
                    _ => {
                        panel.cats[2].tick(None, false);
                        panel.cats[3].tick(Some(2), false);
                    }
                }
            }
            "nothing" => {
                panel.tab = Tab::Cleanup;
                panel.cat_generation = 1;
                panel.cats = vec![CatState::new("cleanup_cat_temp", Vec::new())];
            }
            "cleaning" => {
                panel.tab = Tab::Cleanup;
                panel.execution = Some(Arc::default());
                panel.progress = (1_204, 4_274);
            }
            "cleaned" => {
                panel.tab = Tab::Cleanup;
                panel.cat_generation = 1;
                let result = |index: usize| {
                    let locked = index < 2;
                    CleanupResult {
                        path: PathBuf::from(["/a/Lecteur.dmp", "/a/archive.zip"][index % 2]),
                        deleted_bytes: if locked { 0 } else { 1_147_000 },
                        error: locked.then(|| "cleanup_scope_changed".into()),
                    }
                };
                panel.report = Some(CleanupReport {
                    plan_id: String::new(),
                    results: (0..4_274).map(result).collect(),
                    cancelled: false,
                    free_before: Some(97_400_000_000),
                    free_after: Some(102_300_000_000),
                    error: None,
                });
                panel.capacity = Some((512_000_000_000, 102_300_000_000));
            }
            _ => {}
        }
        panel
    });
    app.update(cx, |app, cx| {
        app.cleanup_panel = Some(panel);
        cx.notify();
    });
}

/// The map of one drive of the invented computer, over `entries`.
pub(crate) fn stage_drive(
    app: &Entity<AtlasApp>,
    volume: PathBuf,
    entries: &[Invented],
    cx: &mut gpui::App,
) {
    let parent = app.downgrade();
    let panel = cx.new(|cx| {
        let mut panel = CleanupPanel::new(volume, parent, cx);
        invent(&mut panel, "", entries, ScanStatus::Complete);
        Arc::make_mut(&mut panel.snapshot).skipped = 0;
        panel.name_drive();
        panel
    });
    app.update(cx, |app, cx| {
        app.cleanup_panel = Some(panel);
        cx.notify();
    });
}

fn save(
    directory: &std::path::Path,
    name: &str,
    window: &mut Window,
    cx: &mut gpui::App,
) -> anyhow::Result<()> {
    draw(window, cx);
    window.render_to_image()?.save(directory.join(name))?;
    Ok(())
}

fn click(position: Point<Pixels>, window: &mut Window, cx: &mut gpui::App) {
    let (button, modifiers) = (MouseButton::Left, Modifiers::default());
    window.simulate_mouse_move(position, cx);
    window.dispatch_event(
        PlatformInput::MouseDown(MouseDownEvent {
            position,
            button,
            modifiers,
            click_count: 1,
            first_mouse: false,
        }),
        cx,
    );
    window.dispatch_event(
        PlatformInput::MouseUp(MouseUpEvent {
            position,
            button,
            modifiers,
            click_count: 1,
        }),
        cx,
    );
    draw(window, cx);
}

/// Where the control is that a screen reader knows by this role and name.
fn place(role: Role, name: &str, window: &Window) -> anyhow::Result<Bounds<Pixels>> {
    let nodes = window.a11y_tree().map_or(&[][..], |tree| &tree.nodes);
    let known = nodes
        .iter()
        .find(|(_, node)| node.role() == role && node.label() == Some(name));
    known
        .and_then(|(id, _)| window.a11y_node_bounds(*id))
        .ok_or_else(|| anyhow::anyhow!("{name} is not on screen"))
}

fn press(key: &str, window: &mut Window, cx: &mut gpui::App) -> anyhow::Result<()> {
    window.dispatch_keystroke(Keystroke::parse(key)?, cx);
    draw(window, cx);
    Ok(())
}

#[cfg(all(windows, feature = "windows-cleanup"))]
struct ExecutionFixture(PathBuf);

#[cfg(all(windows, feature = "windows-cleanup"))]
impl ExecutionFixture {
    fn new() -> anyhow::Result<Self> {
        let temp = atlas_core::cleanup::user_temp_root()
            .ok_or_else(|| anyhow::anyhow!("No trusted user Temp folder"))?;
        let root = temp.join(format!(
            "atlas-cleanup-ui-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        ));
        std::fs::create_dir(&root)?;
        let fixture = Self(root);
        for name in ["reviewed.tmp", "changed.tmp", "unselected.tmp"] {
            let path = fixture.0.join(name);
            std::fs::write(&path, b"laboratory temporary data")?;
            std::fs::File::options()
                .write(true)
                .open(path)?
                .set_modified(std::time::SystemTime::now() - Duration::from_secs(8 * 24 * 3600))?;
        }
        Ok(fixture)
    }
}

#[cfg(all(windows, feature = "windows-cleanup"))]
impl Drop for ExecutionFixture {
    fn drop(&mut self) {
        // Explicit leaves only; never recursively remove a Temp directory.
        for name in ["reviewed.tmp", "changed.tmp", "unselected.tmp"] {
            let _ = std::fs::remove_file(self.0.join(name));
        }
        let _ = std::fs::remove_dir(&self.0);
    }
}

/// Map, list, pointer and keyboard of one theme and window size.
fn check_map(
    app: &Entity<AtlasApp>,
    label: &str,
    directory: &std::path::Path,
    window: &mut Window,
    cx: &mut gpui::App,
) -> anyhow::Result<()> {
    let panel = app
        .read(cx)
        .cleanup_panel
        .clone()
        .ok_or_else(|| anyhow::anyhow!("The panel is closed"))?;
    save(directory, &format!("map-{label}.png"), window, cx)?;
    let (disc, bounds, rebuilds) = {
        let cache = panel.read(cx).map_cache.borrow();
        let disc = cache.disc("Montage vacances.zip");
        (disc, cache.bounds, cache.rebuilds)
    };
    let disc = disc.ok_or_else(|| anyhow::anyhow!("The map is blank: {bounds:?}"))?;
    draw(window, cx);
    ensure!(
        panel.read(cx).map_cache.borrow().rebuilds == rebuilds,
        "Idle redraw recomputed packing"
    );
    // While a disk is read, nothing moves under the pointer.
    panel.update(cx, |panel, _| {
        let done = panel.snapshot.clone();
        let mut growing = (*done).clone();
        growing.status = ScanStatus::Scanning;
        growing.entries.truncate(4);
        panel.snapshot = Arc::new(growing);
        panel.hovered = Some(panel.volume.join("Photos"));
        let revision = panel.revision;
        panel.rebuild();
        assert_eq!(panel.revision, revision, "The map moved under the pointer");
        panel.hovered = None;
        panel.snapshot = done;
        panel.rebuild();
    });
    let at = |disc: packing::Circle| bounds.origin + point(px(disc.x), px(disc.y));
    click(at(disc), window, cx);
    let clicked = panel.read(cx).selected.clone();
    ensure!(
        clicked.is_some(),
        "A click on a disc did not select its file"
    );
    let focus = panel.read(cx).focus.clone();
    window.focus(&focus, cx);
    let mut moved = false;
    for key in ["right", "left", "up", "down"] {
        press(key, window, cx)?;
        moved |= panel.read(cx).selected != clicked;
    }
    ensure!(moved, "Arrow keys did not move between discs");
    // One click on a folder goes in. Backspace comes out, with that folder still selected.
    let (folder, disc) = panel.update(cx, |panel, _| {
        let folder = panel.volume.join("Projets");
        let outside = panel.snapshot.clone();
        let mut inside = (*outside).clone();
        inside.root.clone_from(&folder);
        inside.entries.clear();
        panel.completed.push_back((panel.volume.clone(), outside));
        panel
            .completed
            .push_back((folder.clone(), Arc::new(inside)));
        (folder, panel.map_cache.borrow().disc("Projets"))
    });
    let disc = disc.ok_or_else(|| anyhow::anyhow!("The largest folder has no disc"))?;
    click(at(disc), window, cx);
    ensure!(
        panel.read(cx).current == folder,
        "A click on a folder did not go in"
    );
    press("backspace", window, cx)?;
    ensure!(
        panel.read(cx).selected.as_ref() == Some(&folder),
        "Backspace did not come out of the folder"
    );
    panel.update(cx, |panel, cx| {
        panel.list_only = true;
        cx.notify();
    });
    save(directory, &format!("list-{label}.png"), window, cx)?;
    press("escape", window, cx)?;
    draw(window, cx);
    Ok(())
}

/// Ticks, the open category and the confirmation. Nothing is executed.
fn check_categories(
    app: &Entity<AtlasApp>,
    directory: &std::path::Path,
    window: &mut Window,
    cx: &mut gpui::App,
) -> anyhow::Result<()> {
    let panel = app
        .read(cx)
        .cleanup_panel
        .clone()
        .ok_or_else(|| anyhow::anyhow!("The panel is closed"))?;
    panel.update(cx, |panel, cx| {
        invent(panel, "", DISK, ScanStatus::Partial);
        invent_categories(panel);
        cx.notify();
    });
    let focus = panel.read(cx).focus.clone();
    window.focus(&focus, cx);
    // Tab walks from the map to the clean-up, and back.
    for (key, tab) in [("shift-tab", Tab::Map), ("tab", Tab::Cleanup)] {
        press(key, window, cx)?;
        ensure!(panel.read(cx).tab == tab, "{key} did not change pages");
    }
    save(directory, "cleanup-categories.png", window, cx)?;
    // A box ticks without opening its category; the rest of the row opens it.
    let name = tr("cleanup_cat_dev");
    for ticked in [0, 942] {
        click(place(Role::CheckBox, &name, window)?.center(), window, cx);
        let panel = panel.read(cx);
        ensure!(
            panel.cats[3].chosen.1 == ticked && panel.open_cat.is_none(),
            "A click on the box of a category did not tick it"
        );
    }
    click(place(Role::Button, &name, window)?.center(), window, cx);
    ensure!(
        panel.read(cx).open_cat == Some(3),
        "A click on a category did not open it"
    );
    let first = file_name(&panel.read(cx).cats[3].found[0].path);
    let all = tr("cleanup_select_all");
    for (name, ticked) in [
        (first.as_ref(), 941),
        (all.as_str(), 942),
        (all.as_str(), 0),
    ] {
        // On the box itself: it must let the row answer, and only once.
        let row = place(Role::CheckBox, name, window)?;
        click(point(row.left() + px(16.0), row.center().y), window, cx);
        ensure!(
            panel.read(cx).cats[3].chosen.1 == ticked,
            "A click on {name} did not tick it"
        );
    }
    // Once the confirmation is asked, what it will name no longer changes.
    for preparing in [true, false] {
        panel.update(cx, |panel, _| panel.preparing = preparing);
        let row = place(Role::CheckBox, first.as_ref(), window)?;
        click(row.center(), window, cx);
        ensure!(
            (panel.read(cx).cats[3].chosen.1 == 0) == preparing,
            "A click changed the files being checked"
        );
    }
    panel.update(cx, |panel, _| panel.cats[3].tick(None, true));
    press("escape", window, cx)?;
    press("down", window, cx)?;
    press("space", window, cx)?;
    ensure!(
        panel.read(cx).cats[0].chosen.1 == 0,
        "Space did not untick the category"
    );
    press("enter", window, cx)?;
    ensure!(panel.read(cx).open_cat == Some(0), "Enter did not open it");
    save(directory, "cleanup-files.png", window, cx)?;
    press("escape", window, cx)?;
    ensure!(
        panel.read(cx).open_cat.is_none(),
        "Escape did not come back"
    );
    panel.update(cx, |panel, cx| {
        invent_plans(panel);
        cx.notify();
    });
    save(directory, "cleanup-review.png", window, cx)?;
    press("enter", window, cx)?;
    ensure!(
        !panel.read(cx).plans.is_empty(),
        "Enter alone answered the confirmation"
    );
    for at in [Focus::Button, Focus::Nothing] {
        press("tab", window, cx)?;
        ensure!(
            panel.read(cx).at == at,
            "Tab did not move in the confirmation"
        );
    }
    press("escape", window, cx)?;
    ensure!(
        panel.read(cx).plans.is_empty(),
        "Escape did not leave the confirmation"
    );
    ensure!(
        app.read(cx).cleanup_panel.is_some(),
        "Escape closed the whole panel from the confirmation"
    );
    press("escape", window, cx)?;
    draw(window, cx);
    Ok(())
}

pub fn run(directory: PathBuf) -> anyhow::Result<()> {
    std::fs::create_dir_all(&directory)?;
    let directory = directory.canonicalize()?;
    let directory = PathBuf::from(directory.to_string_lossy().trim_start_matches(r"\\?\"));
    let config = directory.join("config");
    std::fs::create_dir_all(&config)?;
    std::env::set_var("ATLAS_CONFIG_DIR", &config);
    std::env::set_var("ATLAS_DISABLE_SEARCH_SERVICE", "1");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let rt = runtime.handle().clone();
    let outcome = Rc::new(RefCell::new(Ok(())));
    let final_outcome = outcome.clone();
    gpui_platform::application().with_assets(crate::assets::AtlasAssets).run(move |cx| {
        gpui_component::init(cx);cx.text_system().add_fonts(crate::assets::bundled_fonts()).unwrap();
        ThemeRegistry::global_mut(cx).load_themes_from_str(include_str!("../../../assets/themes/atlas-themes.json")).unwrap();
        rust_i18n::set_locale("es");
        let mut app=None;
        let handle=cx.open_window(WindowOptions {show:false,focus:false,titlebar:Some(TitleBar::title_bar_options()),
            window_bounds:Some(WindowBounds::centered(size(px(1280.),px(850.)),cx)),..Default::default()},|window,cx| {
                let view=cx.new(|cx|AtlasApp::new(rt,atlas_model::settings::Settings {disable_animations:true,autosave_session:false,
                    getting_started_seen:true,show_inspector:false,..Default::default()},Instant::now(),vec![directory.clone()],window,cx));
                app=Some(view.clone());cx.new(|cx|Root::new(view,window,cx))
            }).unwrap();
        let app=app.unwrap();let window:AnyWindowHandle=handle.into();
        cx.spawn(async move |cx| {
            let checked:anyhow::Result<()>=async {
                let mut checks=Vec::new();
                for (label,theme,zoom,width,height) in [("dark","Atlas Dracula",1.,1280.,850.),("light","Atlas Light",1.,1280.,850.),
                    ("laptop","Atlas Dracula",1.,900.,600.),("zoom","Atlas Dracula",1.5,1280.,900.),
                    ("windows","Atlas Windows",1.,1280.,850.),("rose","Atlas Rosé",1.,1280.,850.)] {
                    window.update(cx,|_,window,cx| {
                        window.set_a11y_forced(true);
                        window.resize(size(px(width),px(height)));
                        app.update(cx,|app,cx| {app.set_theme(theme.into());app.state.settings.global_zoom=zoom;app.apply_active_theme(window,cx);
                            let available=app.diagnostic_cleanup_menu(PathBuf::from("C:\\"),true,window,cx);
                            assert!(available,"Drive menu did not expose the cleanup action");});
                        let panel=app.read(cx).cleanup_panel.clone().unwrap();
                        panel.update(cx,|p,cx| {invent(p,"",DISK,ScanStatus::Partial);cx.notify();});draw(window,cx);
                    })?;
                    for _ in 0..6 {cx.background_executor().timer(Duration::from_millis(35)).await;window.update(cx,|_,w,cx|draw(w,cx))?;}
                    window.update(cx,|_,window,cx|check_map(&app,label,&directory,window,cx))??;
                    // The panel closes through a deferred window effect.
                    window.update(cx,|_,window,cx|->anyhow::Result<()> {
                        draw(window,cx);
                        ensure!(app.read(cx).cleanup_panel.is_none(),"Escape did not dismiss the panel ({label}, {})", app.read(cx).cleanup_panel.is_some());
                        ensure!(app.read(cx).focus_handle.is_focused(window),"Focus not restored");
                        Ok(())
                    })??;
                    checks.push(serde_json::json!({"name":format!("{label}: map, list, keyboard, focus, stable geometry"),"status":"passed"}));
                }
                window.update(cx,|_,window,cx|->anyhow::Result<()> {
                    app.update(cx,|app,cx| {
                        assert!(!app.diagnostic_cleanup_menu(directory.join("ordinary-file.txt"),false,window,cx),"Cleanup leaked into file menus");
                        app.state.settings.global_zoom=1.;app.apply_active_theme(window,cx);app.open_disk_cleanup(PathBuf::from("C:\\"),cx);
                    });
                    window.resize(size(px(1280.),px(850.)));
                    check_categories(&app,&directory,window,cx)
                })??;
                checks.push(serde_json::json!({"name":"Drive-only menu, ticks, open category, confirmation, nested Escape; no execution","status":"passed"}));
                #[cfg(all(windows, feature = "windows-cleanup"))]
                {
                    let fixture = ExecutionFixture::new()?;
                    let files: Vec<_> = ["reviewed.tmp", "changed.tmp", "unselected.tmp"]
                        .into_iter()
                        .map(|name| DiskEntry { path: fixture.0.join(name), bytes: 25, directory: false })
                        .collect();
                    let volume = fixture.0.ancestors().last().unwrap().to_owned();
                    let temp = atlas_core::cleanup::user_temp_root().unwrap();
                    let panel = window.update(cx, |_, window, cx| {
                        app.update(cx, |app, cx| app.open_disk_cleanup(volume, cx));
                        let panel = app.read(cx).cleanup_panel.clone().unwrap();
                        panel.update(cx, |p, cx| {
                            invent(p, "", DISK, ScanStatus::Partial);
                            invent_categories(p);
                            let mut cat = CatState::new("cleanup_cat_temp", vec![temp]);
                            cat.add(0, &files);
                            let left_out = cat.found.iter().position(|f| f.path.ends_with("unselected.tmp"));
                            cat.tick(left_out, false);
                            p.cats = vec![cat];
                            p.clean(cx);
                        });
                        draw(window, cx);
                        panel
                    })?;
                    let deadline = Instant::now() + Duration::from_secs(10);
                    loop {
                        cx.background_executor().timer(Duration::from_millis(20)).await;
                        let preparing = window.update(cx, |_, window, cx| {
                            draw(window, cx);
                            panel.read(cx).preparing
                        })?;
                        if !preparing { break; }
                        ensure!(Instant::now() < deadline, "Timed out preparing reviewed plan");
                    }
                    let reviewed = window.update(cx, |_, window, cx| -> anyhow::Result<_> {
                        let plan = panel.read(cx).plans.first().cloned()
                            .ok_or_else(|| anyhow::anyhow!("Preparation failed: {:?}", panel.read(cx).error))?;
                        ensure!(plan.candidates.len() == 2, "Unselected file entered the plan");
                        ensure!(config.join("cleanup").join(format!("{}.plan.json", plan.id)).is_file());
                        save(&directory, "cleanup-native-review.png", window, cx)?;
                        // Simulate an application updating a candidate after review.
                        std::fs::write(fixture.0.join("changed.tmp"), b"modified after review")?;
                        panel.update(cx, |p, cx| p.execute(cx));
                        Ok(plan)
                    })??;
                    let deadline = Instant::now() + Duration::from_secs(10);
                    loop {
                        cx.background_executor().timer(Duration::from_millis(20)).await;
                        let executing = window.update(cx, |_, window, cx| {
                            draw(window, cx);
                            panel.read(cx).execution.is_some()
                        })?;
                        if !executing { break; }
                        ensure!(Instant::now() < deadline, "Timed out executing fixture plan");
                    }
                    window.update(cx, |_, window, cx| -> anyhow::Result<()> {
                        let state = panel.read(cx);
                        let report = state.report.as_ref()
                            .ok_or_else(|| anyhow::anyhow!("No report: {:?}", state.error))?;
                        ensure!(report.error.is_none(), "Persistence failed: {:?}", report.error);
                        ensure!(report.results.len() == 2);
                        ensure!(report.results.iter().filter(|r| r.error.is_none()).count() == 1);
                        ensure!(!fixture.0.join("reviewed.tmp").exists());
                        ensure!(std::fs::read(fixture.0.join("changed.tmp"))? == b"modified after review");
                        ensure!(std::fs::read(fixture.0.join("unselected.tmp"))? == b"laboratory temporary data");
                        let persisted: CleanupReport = serde_json::from_slice(&std::fs::read(
                            config.join("cleanup").join(format!("{}.report.json", reviewed.id)))?)?;
                        ensure!(persisted.results == report.results);
                        save(&directory, "cleanup-native-results.png", window, cx)?;
                        Ok(())
                    })??;
                    let replay = cx.background_executor().spawn(async move {
                        atlas_core::cleanup::execute(&reviewed, &AtomicBool::new(false), |_, _| {})
                    }).await;
                    ensure!(replay.is_err(), "Consumed plan could be replayed");
                    checks.push(serde_json::json!({"name":"Native UI prepare/execute/results: selected old file deleted, changed and unselected files preserved, report persisted, replay rejected","status":"passed"}));
                }
                // Drain the native checkbox's short-lived keyed-state tasks
                // before tearing down GPUI (its transition duration is 250 ms).
                cx.background_executor().timer(Duration::from_millis(300)).await;
                window.update(cx, |_, window, cx| draw(window, cx))?;
                std::fs::write(directory.join("checks.json"),serde_json::to_vec_pretty(&checks)?)?;
                Ok(())
            }.await;
            if let Err(error)=&checked {let _=std::fs::write(directory.join("failed.txt"),format!("{error:#}"));}
            *outcome.borrow_mut()=checked;let _=cx.update(|cx|cx.quit());
        }).detach();
    });
    let result = std::mem::replace(&mut *final_outcome.borrow_mut(), Ok(()));
    result
}
