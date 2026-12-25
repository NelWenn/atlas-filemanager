//! The pictures of README.md: a small design studio, on a Windows computer that does not exist.
//!
//! `ATLAS_SHOTS_LANGUAGE=en ui_shots <outdir> readme-home readme-photos …`

#[path = "readme_art.rs"]
mod readme_art;

use super::*;
use crate::ui::personalize::Picture;
use atlas_core::fs::mounts::{pin_drives, DriveInfo};
use atlas_core::vault::live;
use atlas_model::file_entry::{SortColumn, SortDir};
use atlas_model::profiles::{Bookmark, HiddenPlacesFeature, SectionKind};
use chrono::{Local, NaiveTime, TimeDelta};
use std::time::SystemTime;

/// The text for the language of the pictures.
fn say<T>(english: T, french: T) -> T {
    if rust_i18n::locale().starts_with("fr") {
        french
    } else {
        english
    }
}

/// A file of the studio: its place in English and in French, the picture it holds or "", its
/// kilobytes, how many days ago it changed, and at what time.
type Made = (
    &'static str,
    &'static str,
    &'static str,
    u64,
    i64,
    &'static str,
);

#[rustfmt::skip]
const FILES: &[Made] = &[
    ("Brand Guidelines.pdf", "Charte graphique.pdf", "", 12_698, 8, "11:24"),
    ("Budget 2027.xlsx", "Budget 2027.xlsx", "", 48, 3, "09:12"),
    ("Client Interview.mp3", "Interview client.mp3", "", 18_944, 16, "16:47"),
    ("Contract.docx", "Contrat.docx", "", 86, 22, "10:05"),
    ("Export Icons.py", "Exporter les icônes.py", "", 7, 14, "17:52"),
    ("Fonts.zip", "Polices.zip", "", 34_612, 41, "14:31"),
    ("Meeting Notes.md", "Notes de réunion.md", "", 6, 1, "17:38"),
    ("Moodboard.jpg", "Planche d’ambiance.jpg", "glow", 6_246, 12, "15:20"),
    ("Pitch Deck.pptx", "Présentation client.pptx", "", 27_034, 5, "18:02"),
    ("Showreel.mp4", "Bande démo.mp4", "", 486_300, 19, "12:16"),

    ("Brand/Business Cards.png", "Identité/Cartes de visite.png", "cards", 5_120, 9, "10:41"),
    ("Brand/Color Palette.png", "Identité/Palette.png", "swatches", 3_482, 9, "10:12"),
    ("Brand/Guidelines.pdf", "Identité/Règles d’usage.pdf", "", 8_410, 8, "11:24"),
    ("Brand/Packaging.png", "Identité/Emballage.png", "swatches", 4_216, 10, "15:03"),
    ("Brand/Pattern.png", "Identité/Motif.png", "silk", 5_860, 12, "17:41"),
    ("Brand/Photo Style.pdf", "Identité/Style photo.pdf", "", 9_318, 13, "10:36"),
    ("Brand/Signage.pdf", "Identité/Signalétique.pdf", "", 6_204, 9, "14:22"),
    ("Brand/Tone of Voice.docx", "Identité/Ton éditorial.docx", "", 58, 16, "09:14"),
    ("Brand/Trade Show.pptx", "Identité/Salon.pptx", "", 18_432, 11, "18:27"),
    ("Brand/Typography.pdf", "Identité/Typographie.pdf", "", 3_104, 14, "09:50"),
    ("Brand/Icons/Icon Set.zip", "Identité/Icônes/Icônes.zip", "", 2_048, 15, "11:11"),
    ("Brand/Symbol/Logo Coral.png", "Identité/Symbole/Logo corail.png", "mark", 3_310, 11, "16:08"),
    ("Brand/Symbol/Vector Files.zip", "Identité/Symbole/Fichiers vectoriels.zip", "", 9_870, 10, "18:15"),
    ("Brand/Symbol/Construction Grid.pdf", "Identité/Symbole/Grille de construction.pdf", "", 1_126, 12, "15:36"),
    ("Brand/Symbol/Opening Motion.mp4", "Identité/Symbole/Animation.mp4", "", 21_504, 9, "19:04"),
    ("Brand/Symbol/Logo Night.png", "Identité/Symbole/Logo nuit.png", "mark-night", 3_204, 11, "16:09"),
    ("Brand/Symbol/Clear Space.pdf", "Identité/Symbole/Zone de protection.pdf", "", 918, 12, "15:52"),
    ("Brand/Symbol/Embossed.png", "Identité/Symbole/Gaufrage.png", "mark", 3_640, 10, "10:55"),
    ("Brand/Symbol/History.docx", "Identité/Symbole/Historique.docx", "", 47, 20, "16:18"),
    ("Brand/Symbol/Small Sizes.pdf", "Identité/Symbole/Petites tailles.pdf", "", 764, 9, "11:33"),
    ("Brand/Symbol/Stamp.png", "Identité/Symbole/Tampon.png", "mark-night", 2_918, 10, "11:20"),
    ("Brand/Symbol/Storefront.png", "Identité/Symbole/Enseigne.png", "mark-night", 4_020, 8, "17:09"),
    ("Brand/Symbol/Logo Usage.pdf", "Identité/Symbole/Logo, mode d’emploi.pdf", "", 1_920, 8, "11:02"),
    ("Brand/Stationery/Letterhead.docx", "Identité/Papeterie/En-tête.docx", "", 64, 13, "14:00"),

    ("Clients/Café Lumen/Menu.pdf", "Clients/Café Lumen/Carte.pdf", "", 4_940, 6, "15:15"),
    ("Clients/Café Lumen/Logo/Café Lumen Logo.pdf", "Clients/Café Lumen/Logo/Logo Café Lumen.pdf", "", 842, 20, "14:10"),
    ("Clients/Harbor Hotel/Brief.docx", "Clients/Hôtel du Port/Brief.docx", "", 71, 17, "09:30"),
    ("Invoices/Invoice 0147.pdf", "Factures/Facture 0147.pdf", "", 118, 4, "10:00"),
    ("Invoices/Invoice 0148.pdf", "Factures/Facture 0148.pdf", "", 121, 2, "11:45"),
    ("Website/index.html", "Site web/index.html", "", 14, 2, "16:20"),
    ("Website/images/cover.jpg", "Site web/images/accueil.jpg", "tide", 2_410, 7, "13:05"),

    ("Photos/Arches.jpg", "Photos/Arcades.jpg", "arches", 4_710, 5, "15:32"),
    ("Photos/Balconies.jpg", "Photos/Balcons.jpg", "facade", 6_830, 21, "13:18"),
    ("Photos/Blue Dome.jpg", "Photos/Dôme bleu.jpg", "terrace", 4_096, 5, "11:58"),
    ("Photos/Coral Steps.jpg", "Photos/Escalier corail.jpg", "stairs", 4_402, 5, "11:36"),
    ("Photos/Dunes.jpg", "Photos/Dunes.jpg", "dunes", 5_836, 4, "14:26"),
    ("Photos/Evening Tide.jpg", "Photos/Marée du soir.jpg", "tide", 5_427, 7, "19:44"),
    ("Photos/Full Moon.jpg", "Photos/Pleine lune.jpg", "moon", 3_686, 11, "22:09"),
    ("Photos/Misty Ridges.jpg", "Photos/Crêtes et brume.jpg", "ridges", 6_042, 13, "08:21"),
    ("Photos/Northern Lights.jpg", "Photos/Aurore boréale.jpg", "aurora", 7_065, 26, "23:35"),
    ("Photos/Palm Shade.jpg", "Photos/Palmes.jpg", "palm", 6_144, 4, "14:52"),
    ("Photos/Pine Forest.jpg", "Photos/Forêt de pins.jpg", "pines", 5_222, 13, "08:47"),
    ("Photos/Red Canyon.jpg", "Photos/Canyon rouge.jpg", "canyon", 7_782, 24, "17:03"),
    ("Photos/Shoreline.jpg", "Photos/Rivage.jpg", "shore", 7_373, 4, "15:07"),
    ("Photos/Snowy Lake.jpg", "Photos/Lac enneigé.jpg", "lake", 6_554, 28, "09:16"),
    ("Photos/Still Life.jpg", "Photos/Nature morte.jpg", "spheres", 3_379, 9, "16:30"),

    ("Posters/Arcs.png", "Affiches/Arcs.png", "arcs", 3_482, 10, "12:10"),
    ("Posters/Layers.png", "Affiches/Strates.png", "paper", 6_963, 6, "17:26"),
    ("Posters/Shapes.png", "Affiches/Formes.png", "shapes", 2_970, 10, "12:34"),
    ("Posters/Silk.png", "Affiches/Soie.png", "silk", 5_530, 15, "18:41"),
    ("Posters/Sunrise.png", "Affiches/Soleil levant.png", "sunrise", 3_994, 3, "16:55"),

    ("Summer Campaign/Exports/Banner.png", "Campagne d’été/Exports/Bannière.png", "paper", 3_210, 3, "17:10"),
    ("Summer Campaign/Social/Story.png", "Campagne d’été/Réseaux/Story.png", "arcs", 1_870, 4, "12:40"),
    ("Summer Campaign/Video/Teaser.mp4", "Campagne d’été/Vidéo/Teaser.mp4", "", 92_160, 6, "18:30"),
    ("Summer Campaign/Arches.jpg", "Campagne d’été/Arcades.jpg", "arches", 4_710, 5, "15:32"),
    ("Summer Campaign/Balconies.jpg", "Campagne d’été/Balcons.jpg", "facade", 6_830, 21, "13:18"),
    ("Summer Campaign/Blue Dome.jpg", "Campagne d’été/Dôme bleu.jpg", "terrace", 4_096, 5, "11:58"),
    ("Summer Campaign/Brief.docx", "Campagne d’été/Brief.docx", "", 92, 18, "09:41"),
    ("Summer Campaign/Coral Steps.jpg", "Campagne d’été/Escalier corail.jpg", "stairs", 4_402, 5, "11:36"),
    ("Summer Campaign/Dunes.jpg", "Campagne d’été/Dunes.jpg", "dunes", 5_836, 4, "14:26"),
    ("Summer Campaign/Evening Tide.jpg", "Campagne d’été/Marée du soir.jpg", "tide", 5_427, 7, "19:44"),
    ("Summer Campaign/Presentation.pptx", "Campagne d’été/Présentation.pptx", "", 31_744, 2, "10:18"),
    ("Summer Campaign/Palm Shade.jpg", "Campagne d’été/Palmes.jpg", "palm", 6_144, 4, "14:52"),
    ("Summer Campaign/Shoreline.jpg", "Campagne d’été/Rivage.jpg", "shore", 7_373, 4, "15:07"),
    ("Summer Campaign/Still Life.jpg", "Campagne d’été/Nature morte.jpg", "spheres", 3_379, 9, "16:30"),
];

/// The files that wear the second tag.
const APPROVED: [&str; 12] = [
    "Budget 2027.xlsx",
    "Fonts.zip",
    "Pitch Deck.pptx",
    "Showreel.mp4",
    "Brand/Guidelines.pdf",
    "Brand/Symbol/Logo Night.png",
    "Clients/Café Lumen/Menu.pdf",
    "Clients/Harbor Hotel/Brief.docx",
    "Invoices/Invoice 0148.pdf",
    "Posters/Layers.png",
    "Summer Campaign/Dunes.jpg",
    "Website/index.html",
];

fn at(days: i64, time: &str) -> anyhow::Result<SystemTime> {
    let day = (Local::now() - TimeDelta::days(days)).date_naive();
    let time = day.and_time(NaiveTime::parse_from_str(time, "%H:%M")?);
    let time = time.and_local_timezone(Local).earliest();
    Ok(time.context("no such hour that day")?.into())
}

/// The folder a scene opens on: the studio for those of this page, `usual` for the others.
pub(super) fn home(scene: &str, usual: &Path) -> anyhow::Result<PathBuf> {
    if !scene.starts_with("readme-") {
        return Ok(usual.to_path_buf());
    }
    let computer = usual.with_file_name("computer");
    let studio = computer.join("D").join("Studio");
    if !studio.exists() {
        make(&studio)?;
    }
    let drives = [
        ("C", say("Local Disk (C:)", "Disque local (C:)"), 511, 148),
        ("D", say("Data (D:)", "Données (D:)"), 1_000, 436),
        ("E", say("Backup (E:)", "Sauvegarde (E:)"), 2_000, 1_270),
    ];
    pin_drives(
        drives
            .map(|(letter, name, total, free)| {
                let mount_point = computer.join(letter);
                live::register(mount_point.clone(), name.into());
                DriveInfo {
                    label: name.into(),
                    mount_point,
                    total_bytes: total * 1_000_000_000,
                    available_bytes: free * 1_000_000_000,
                    is_removable: letter == "E",
                    is_system: letter == "C",
                }
            })
            .into(),
    );
    Ok(studio)
}

/// Writes the studio, with files as heavy and as old as they say.
#[allow(clippy::disallowed_methods)] // reason: the lab waits for its files
fn make(studio: &Path) -> anyhow::Result<()> {
    let mut folders = std::collections::BTreeMap::new();
    for &(english, french, holds, size, days, time) in FILES {
        let path = studio.join(say(english, french));
        let folder = path.parent().context("a file at the root")?;
        std::fs::create_dir_all(folder)?;
        let picture = readme_art::PICTURES.iter().find(|(name, _)| *name == holds);
        match picture {
            Some((_, picture)) => readme_art::draw(picture).save(&path)?,
            None => std::fs::write(&path, "")?,
        }
        let file = std::fs::File::options().write(true).open(&path)?;
        file.set_len(file.metadata()?.len().max(size * 1024))?;
        // Set twice: a file is born no later than it last changed.
        file.set_modified(at(days + 2 + size as i64 % 9, "10:27")?)?;
        file.set_modified(at(days, time)?)?;
        for folder in folder.ancestors().take_while(|folder| *folder != studio) {
            let newest = folders.entry(folder.to_path_buf()).or_insert((days, time));
            if (days, std::cmp::Reverse(time)) < (newest.0, std::cmp::Reverse(newest.1)) {
                *newest = (days, time);
            }
        }
    }
    for (folder, (days, time)) in folders {
        std::fs::File::open(folder)?.set_modified(at(days, time)?)?;
    }
    Ok(())
}

/// The path as Windows writes it, for what lies on one of the drives above.
pub fn windows_path(path: &Path) -> Option<String> {
    let drive = live::mount_root(path)?;
    let inside = path.strip_prefix(&drive).ok()?.to_string_lossy();
    let letter = drive.file_name()?.to_string_lossy();
    Some(format!(r"{letter}:\{}", inside.replace('/', r"\")))
}

/// The profile of the studio: its owner, favorites and tags.
fn dress(view: &Entity<App>, root: &Path, cx: &mut gpui::App) {
    let studio = root.to_path_buf();
    view.update(cx, |app, cx| {
        let profile = app.state.profiles.active_mut();
        profile.name = "Camille Martin".into();
        profile.bookmarks = [
            say("Summer Campaign", "Campagne d’été"),
            say("Brand", "Identité"),
            "Photos",
            say("Posters", "Affiches"),
        ]
        .map(|name| Bookmark::new(name.into(), studio.join(name)))
        .into();
        for section in &mut profile.sidebar_sections {
            section.hidden = matches!(section.kind, SectionKind::Cloud | SectionKind::Recent);
        }
        // One place less, for the drives to fit in the lowest window.
        profile.set_scoped::<HiddenPlacesFeature>(&vec!["music".into()]);
        let picture = studio.join(say("Posters/Layers.png", "Affiches/Strates.png"));
        app.change_profile_picture(Picture::File(picture), cx);

        let tags = [
            (say("To review", "À relire"), [255, 159, 10], 14),
            (say("Approved", "Validé"), [48, 209, 88], 12),
            (say("Printed", "Imprimé"), [191, 90, 242], 9),
        ];
        let tags = tags.into_iter().zip(1..);
        app.state.tag_cache.defs = tags
            .map(|((name, color, files), id)| TagDef {
                id: TagId(-id),
                name: name.into(),
                color,
                profile: None,
                files,
            })
            .collect();
        app.notify_all_panes(cx);
        cx.notify();
    });
}

/// The studio dressed, with one of its folders open.
fn open(
    view: &Entity<App>,
    root: &Path,
    folder: &str,
    view_mode: ViewMode,
    cx: &mut gpui::App,
) -> anyhow::Result<()> {
    let path = root.join(folder);
    anyhow::ensure!(path.is_dir(), "no folder {folder}");
    dress(view, root, cx);
    go(view, cx, path);
    mode(view, cx, view_mode);
    // The last scene left its own in the folder.
    let (col, dir) = (SortColumn::Name, SortDir::Asc);
    act(view, cx, vec![Action::SetSort { col, dir }]);
    Ok(())
}

fn campaign() -> &'static str {
    say("Summer Campaign", "Campagne d’été")
}

fn campaign_open(
    view: &Entity<App>,
    root: &Path,
    _: &mut Window,
    cx: &mut gpui::App,
) -> anyhow::Result<()> {
    open(view, root, campaign(), ViewMode::Grid, cx)
}

/// The pictures without the sidebar, of a size at which the panel over them cuts no name.
fn photos_alone<const SIZE: u16>(
    view: &Entity<App>,
    root: &Path,
    window: &mut Window,
    cx: &mut gpui::App,
) -> anyhow::Result<()> {
    act(view, cx, vec![Action::ToggleSidebar]);
    photos_open(view, root, window, cx)?;
    view.update(cx, |app, _| {
        app.set_pane_grid_thumbnail_size(app.state.focused_tile, SIZE.into());
    });
    Ok(())
}

fn photos_open(
    view: &Entity<App>,
    root: &Path,
    _: &mut Window,
    cx: &mut gpui::App,
) -> anyhow::Result<()> {
    open(view, root, "Photos", ViewMode::Grid, cx)?;
    view.update(cx, |app, cx| {
        app.set_pane_grid_thumbnail_size(app.state.focused_tile, 176.);
        cx.notify();
    });
    Ok(())
}

/// Gives the approved files their tag. Returns their paths.
fn approve(view: &Entity<App>, root: &Path, cx: &mut gpui::App) -> Vec<PathBuf> {
    let made = |name| FILES.iter().find(|file| file.0 == name);
    let files = APPROVED.into_iter().filter_map(made);
    let files: Vec<_> = files.map(|file| root.join(say(file.0, file.1))).collect();
    view.update(cx, |app, _| {
        app.state.tag_cache.assign_local(TagId(-2), &files);
    });
    files
}

/// Name, megabytes, folder or not: what weighs the most on the drive.
fn weights() -> [(&'static str, u64, bool); 11] {
    [
        (say("Projects", "Projets"), 214_000, true),
        (say("Raw Footage", "Rushes"), 96_400, true),
        (say("Photo Library", "Photothèque"), 71_200, true),
        (say("Showreel 4K.mov", "Bande démo 4K.mov"), 38_600, false),
        ("Textures", 31_800, true),
        (say("Archive.zip", "Archives.zip"), 22_900, false),
        (say("3D Renders", "Rendus 3D"), 18_300, true),
        (say("Music", "Musique"), 12_700, true),
        (say("Fonts", "Polices"), 6_900, true),
        ("Interview.wav", 5_200, false),
        (say("Templates", "Modèles"), 3_100, true),
    ]
}

pub(super) const SCENES: &[Scene] = &[
    Scene {
        name: "readme-home",
        size: (1280., 800.),
        setup: campaign_open,
        then: Some(|view, root, _, cx| {
            let folder = root.join(campaign());
            select(view, cx, "Dunes.jpg")?;
            approve(view, root, cx);
            preview(view, cx, folder.join("Dunes.jpg"));
            Ok(())
        }),
    },
    Scene {
        name: "readme-photos",
        size: (1280., 760.),
        setup: photos_open,
        then: Some(|view, _, _, cx| {
            select_rows(view, cx, &[5]);
            Ok(())
        }),
    },
    Scene {
        name: "readme-details",
        size: (1280., 760.),
        setup: |view, root, _, cx| {
            open(view, root, "", ViewMode::Details, cx)?;
            let (pane, tag) = (view.read(cx).state.focused_tile, TagId(-2));
            let (col, dir) = (SortColumn::Modified, SortDir::Desc);
            act(view, cx, vec![Action::OpenTagResults { pane, tag }]);
            act(view, cx, vec![Action::SetSort { col, dir }]);
            Ok(())
        },
        // Once the database has said that it knows no such tag.
        then: Some(|view, root, _, cx| {
            let files = approve(view, root, cx);
            view.update(cx, |app, _| {
                app.pending_select = Some((app.state.focused_tile, files[2].clone()));
                app.populate_tag_tabs(TagId(-2), files);
            });
            Ok(())
        }),
    },
    Scene {
        name: "readme-columns",
        size: (1312., 760.),
        setup: |view, root, _, cx| {
            view.update(cx, |app, _| app.state.settings.show_inspector = true);
            open(view, root, "", ViewMode::Miller, cx)
        },
        then: Some(|view, root, _, cx| {
            const ENGLISH: &[&str] = &["Brand", "Symbol", "Logo Night.png"];
            const FRENCH: &[&str] = &["Identité", "Symbole", "Logo nuit.png"];
            walk(view, cx, say(ENGLISH, FRENCH));
            approve(view, root, cx);
            Ok(())
        }),
    },
    Scene {
        name: "readme-split",
        size: (1440., 820.),
        setup: |view, root, _, cx| {
            open(view, root, "Photos", ViewMode::Grid, cx)?;
            let pane = view.read(cx).state.focused_tile;
            let path = root.join(say("Brand", "Identité"));
            act(view, cx, vec![Action::OpenDirInRightSplit { pane, path }]);
            let pane = view.read(cx).state.focused_tile;
            let path = root.join(campaign());
            act(view, cx, vec![Action::NewTabWithPath { pane, path }]);
            mode(view, cx, ViewMode::Details);
            Ok(())
        },
        then: Some(|view, _, _, cx| {
            select(view, cx, say("Presentation.pptx", "Présentation.pptx"))
        }),
    },
    Scene {
        name: "readme-quick-look",
        size: (1280., 800.),
        setup: photos_alone::<100>,
        then: Some(|view, _, window, cx| {
            focus_root(view, window, cx);
            select(view, cx, say("Misty Ridges.jpg", "Crêtes et brume.jpg"))?;
            key("space", window, cx)?;
            draw(window, cx);
            if let Some(look) = view.read(cx).quick_look.clone() {
                let app = Some("Photos".into());
                look.update(cx, |look, _| look.opens_with.insert("jpg".into(), app));
            }
            Ok(())
        }),
    },
    Scene {
        name: "readme-search",
        size: (1280., 800.),
        setup: |view, root, window, cx| {
            photos_alone::<176>(view, root, window, cx)?;
            search(view, root, window, cx);
            Ok(())
        },
        then: Some(|_, _, window, cx| type_text("logo", window, cx)),
    },
    Scene {
        name: "readme-convert",
        size: (1280., 800.),
        setup: photos_alone::<100>,
        then: Some(|view, root, _, cx| {
            // Five that follow each other.
            select_rows(view, cx, &[5, 6, 7, 8, 9]);
            let app = view.read(cx);
            let pictures = app.selected_paths();
            let names: Vec<_> = pictures.iter().filter_map(|path| path.to_str()).collect();
            convert(view, root, cx, &names)
        }),
    },
    Scene {
        name: "readme-space",
        size: (1280., 800.),
        setup: photos_open,
        then: Some(|view, root, _, cx| {
            let drive = root.parent().context("no drive")?.to_path_buf();
            crate::ui::cleanup::diagnostic::stage_drive(view, drive, &weights(), cx);
            Ok(())
        }),
    },
    Scene {
        name: "readme-icon",
        size: (1280., 800.),
        setup: photos_open,
        then: Some(|view, _, window, cx| {
            wear(view, "folder", Some(crate::app_icon::ACCENT), cx);
            settings(view, Category::Appearance, window, cx)
        }),
    },
    Scene {
        name: "readme-profile",
        size: (1280., 800.),
        setup: photos_open,
        then: Some(|view, _, window, cx| settings(view, Category::Profile, window, cx)),
    },
];
