//! The pages of the installer for [`super::shots`], which gives them its options.

use crate::setup::engine::{Facts, Installed, Stage};
use crate::setup::{Page, Setup, EVERY_PAGE, SIZE};
use atlas_model::profiles::ProfileManager;
use atlas_model::settings::{Appearance, Settings};
use gpui::{
    point, px, size, AppContext as _, AsyncApp, Context, Window, WindowBounds, WindowOptions,
};
use gpui_component::{Root, TitleBar};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

type Show = fn(&mut Setup, &mut Window, &mut Context<Setup>);

fn page(setup: &mut Setup, page: Page, window: &mut Window, cx: &mut Context<Setup>) {
    setup.track = EVERY_PAGE;
    setup.go(page, window, cx);
}

pub(super) const SCENES: &[(&str, Show)] = &[
    ("setup-welcome", |_, _, _| {}),
    ("setup-update", |setup, _, _| {
        setup.facts.version = Some("0.0.9".into());
        setup.facts.open = true;
    }),
    ("setup-look", |setup, window, cx| {
        page(setup, Page::Look, window, cx)
    }),
    ("setup-theme", |setup, window, cx| {
        page(setup, Page::Theme, window, cx)
    }),
    ("setup-violet", |setup, window, cx| {
        page(setup, Page::Theme, window, cx);
        setup.choices.settings.accent_override = Some("#AF52DE".into());
        setup.dress(window, cx);
    }),
    ("setup-icon", |setup, window, cx| {
        page(setup, Page::Icon, window, cx);
        // One that takes a colour shows them.
        setup.choices.settings.app_icon = "compass".into();
    }),
    ("setup-profile", |setup, window, cx| {
        page(setup, Page::Profile, window, cx)
    }),
    ("setup-picture", |setup, window, cx| {
        page(setup, Page::Profile, window, cx)
    }),
    ("setup-windows", |setup, window, cx| {
        page(setup, Page::Windows, window, cx)
    }),
    ("setup-installing", |setup, window, cx| {
        setup.facts.open = true;
        page(setup, Page::Working, window, cx);
        setup.stage = Some(Stage::Copying(0.62));
    }),
    ("setup-ready", |setup, window, cx| {
        setup.track = EVERY_PAGE;
        setup.finish(Ok(Installed::default()), window, cx);
    }),
    ("setup-error", |setup, window, cx| {
        setup.track = EVERY_PAGE;
        // The longest one.
        let reason = rust_i18n::t!("setup_error_occupied").to_string();
        setup.finish(Err(reason.into()), window, cx);
    }),
    ("setup-uninstall", |_, _, _| {}),
    ("setup-uninstalled", |setup, window, cx| {
        setup.finish(Ok(Installed::default()), window, cx);
    }),
];

fn draw(window: &mut Window, cx: &mut gpui::App) {
    window.simulate_next_frame(cx);
    window.refresh();
    window.draw(cx).clear(cx);
}

/// Draws one scene, or films the way to it.
pub(super) async fn shoot(
    (name, show): (&str, Show),
    theme: &str,
    room: Option<(f32, f32)>,
    film: bool,
    directory: &Path,
    cx: &mut AsyncApp,
) -> anyhow::Result<()> {
    let room = room.unwrap_or(SIZE);
    let dark = theme.contains("Night");
    let mut profiles = ProfileManager::default();
    profiles.active_mut().theme = theme.to_string();
    let settings = Settings {
        appearance: if dark {
            Appearance::Dark
        } else {
            Appearance::Light
        },
        disable_animations: !film,
        ..Settings::default()
    };
    let facts = Facts {
        folder: PathBuf::from(r"C:\Users\Camille\AppData\Local\Programs\Atlas"),
        desktop_shortcut: true,
        folder_menu: true,
        ..Facts::default()
    };
    let options = WindowOptions {
        show: false,
        focus: false,
        titlebar: Some(TitleBar::title_bar_options()),
        // Out of reach of the real pointer, as the other scenes.
        window_bounds: Some(WindowBounds::Windowed(gpui::Bounds::new(
            point(px(2. - room.0), px(2. - room.1)),
            size(px(room.0), px(room.1)),
        ))),
        ..Default::default()
    };
    let mut setup = None;
    let window: gpui::AnyWindowHandle = cx
        .update(|cx| {
            cx.open_window(options, |window, cx| {
                window.set_a11y_forced(true);
                let uninstall = name.starts_with("setup-uninstall");
                let view =
                    cx.new(|cx| Setup::new(uninstall, facts, settings, profiles, window, cx));
                setup = Some(view.clone());
                cx.new(|cx| Root::new(view, window, cx))
            })
        })?
        .into();
    let setup = setup.ok_or_else(|| anyhow::anyhow!("window without installer"))?;
    let slug = theme.to_lowercase().replace(' ', "-");
    let wait = |ms| cx.background_executor().timer(Duration::from_millis(ms));
    let settle = 14;
    let mut cx = cx.clone();
    for _ in 0..settle {
        wait(40).await;
        window.update(&mut cx, |_, window, cx| draw(window, cx))?;
    }
    // Those of the account; the longest name stands beside the picture.
    let who = match name {
        "setup-picture" | "setup-violet" => "Marie-Antoinette de La Rochefoucauld-Montbel",
        _ => "Camille Martin",
    };
    let picture = directory.join("Espace de travail/Photos/Dune au crépuscule.png");
    let picture = (name == "setup-picture").then_some(picture);
    window.update(&mut cx, |_, window, cx| {
        setup.update(cx, |setup, cx| {
            setup.meet(Some(who.into()), picture, window, cx);
            show(setup, window, cx);
            cx.notify();
        });
    })?;
    let start = Instant::now();
    while film && start.elapsed().as_millis() < 700 {
        let image = window.update(&mut cx, |_, window, cx| {
            window.simulate_next_frame(cx);
            window.draw(cx).clear(cx);
            window.render_to_image()
        })??;
        let at = start.elapsed().as_millis();
        image.save(directory.join(format!("{name}-{slug}-{at:04}.png")))?;
        wait(10).await;
    }
    for _ in 0..settle {
        wait(40).await;
        window.update(&mut cx, |_, window, cx| draw(window, cx))?;
    }
    window.update(&mut cx, |_, window, _| {
        let image = window.render_to_image();
        window.remove_window();
        anyhow::Ok(image?.save(directory.join(format!("{name}-{slug}.png")))?)
    })??;
    Ok(())
}
