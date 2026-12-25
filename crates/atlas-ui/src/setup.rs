//! The installer, and the uninstaller: a window of its own with a picture of Atlas on the left,
//! which answers every choice, and one question at a time on the right. Nothing is written
//! before the person asks for it.

mod choices;
pub(crate) mod engine;
mod scene;
mod steps;

use crate::app::theme::{apply_theme, is_dark, shown_theme};
use crate::ui::dock::GUTTER;
use crate::ui::window_chrome::{self, Control};
use crate::ui::{kit, rem_px, text_input};
use atlas_core::util::config;
use atlas_model::profiles::ProfileManager;
use atlas_model::settings::{Appearance, Settings};
use choices::Choices;
use engine::{Facts, Installed, Order, Stage};
use gpui::prelude::*;
use gpui::{
    div, px, size, App, Context, Entity, FocusHandle, Focusable as _, KeyDownEvent, Pixels, Role,
    SharedString, Window, WindowOptions,
};
use gpui_component::input::InputState;
use gpui_component::{ActiveTheme as _, Root, ThemeRegistry, TitleBar};
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub(crate) const SIZE: (f32, f32) = (900.0, 620.0);
/// Left part of the window, up to the card of the questions.
const SCENE_WIDTH: f32 = 340.0;
const FOOTER: f32 = 76.0;
/// Beside the words and the choices, on their card.
const MARGIN: f32 = 40.0;

const THEMES: &str = include_str!("../assets/themes/atlas-themes.json");

/// A page that flashes by explains nothing: the work takes at least this long to show.
const LEAST_WORK: Duration = Duration::from_millis(900);

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Debug)]
pub(crate) enum Page {
    Welcome,
    Look,
    Theme,
    Icon,
    Profile,
    Windows,
    Working,
    Done,
}

/// The pages lie side by side, in the order they are met.
pub(crate) const EVERY_PAGE: &[Page] = &[
    Page::Welcome,
    Page::Look,
    Page::Theme,
    Page::Icon,
    Page::Profile,
    Page::Windows,
    Page::Working,
    Page::Done,
];
/// The same without the questions.
const NO_QUESTION: &[Page] = &[Page::Welcome, Page::Working, Page::Done];

pub(crate) struct Setup {
    uninstall: bool,
    pub(crate) facts: Facts,
    pub(crate) choices: Choices,
    pub(crate) order: Order,
    name: Entity<InputState>,
    /// Uninstall: the settings and the profiles go too.
    erase: bool,
    pub(crate) track: &'static [Page],
    at: usize,
    pub(crate) stage: Option<Stage>,
    outcome: Option<Result<Installed, SharedString>>,
    system_dark: bool,
    system_still: bool,
    focus: FocusHandle,
    /// Around the buttons at the bottom.
    buttons: FocusHandle,
}

enum Event {
    Stage(Stage),
    Over(std::io::Result<Installed>),
}

/// See [`crate::run_setup`].
pub(crate) fn run(uninstall: bool, quiet: bool) -> bool {
    if quiet {
        return work_quietly(uninstall);
    }
    // The table of translations needs more stack than the interface has.
    let start = std::thread::Builder::new().stack_size(4 << 20).spawn(|| {
        let settings = crate::load_settings();
        crate::set_language(settings.language.as_deref().unwrap_or("en"));
        let _ = rust_i18n::available_locales!();
        (engine::facts(), settings, choices::saved_profiles())
    });
    gpui_platform::application()
        .with_assets(crate::assets::AtlasAssets)
        .with_quit_mode(gpui::QuitMode::LastWindowClosed)
        .run(move |cx| {
            prepare(cx);
            let Some((facts, settings, profiles)) = start.ok().and_then(|start| start.join().ok())
            else {
                return cx.quit();
            };
            let options = WindowOptions {
                titlebar: Some(TitleBar::title_bar_options()),
                window_bounds: Some(crate::centered_bounds(size(px(SIZE.0), px(SIZE.1)), cx)),
                is_resizable: false,
                inactive_frame_interval: None,
                #[cfg(target_os = "linux")]
                window_decorations: Some(gpui::WindowDecorations::Client),
                app_id: Some("atlas".to_string()),
                ..WindowOptions::default()
            };
            let opened = cx.open_window(options, |window, cx| {
                window.set_window_title("Atlas");
                let view =
                    cx.new(|cx| Setup::new(uninstall, facts, settings, profiles, window, cx));
                view.update(cx, |setup, cx| setup.greet(window, cx));
                let setup = view.downgrade();
                window.on_window_should_close(cx, move |_, cx| {
                    setup
                        .read_with(cx, |setup, _| !setup.busy())
                        .unwrap_or(true)
                });
                cx.new(|cx| Root::new(view, window, cx))
            });
            match opened {
                Ok(_) => cx.activate(true),
                Err(error) => {
                    tracing::error!(?error, "no window for the installer");
                    cx.quit();
                }
            }
        });
    true
}

/// Fonts and themes, those of the person included.
#[allow(clippy::disallowed_methods)] // reason: a few small files, before the window exists
fn prepare(cx: &mut App) {
    gpui_component::init(cx);
    if let Err(error) = cx.text_system().add_fonts(crate::assets::bundled_fonts()) {
        tracing::warn!(?error, "fonts not loaded");
    }
    let themes = ThemeRegistry::global_mut(cx);
    let bundled = THEMES.to_string();
    let own = std::fs::read_dir(config::themes_dir())
        .into_iter()
        .flatten();
    let own = own
        .flatten()
        .filter_map(|file| std::fs::read_to_string(file.path()).ok());
    // The first of two themes with the same name stays.
    for theme in std::iter::once(bundled).chain(own) {
        if let Err(error) = themes.load_themes_from_str(&theme) {
            tracing::warn!(?error, "theme not loaded");
        }
    }
}

/// The same work without a window, with what was chosen before or by default.
fn work_quietly(uninstall: bool) -> bool {
    let settings = crate::load_settings();
    crate::set_language(settings.language.as_deref().unwrap_or("en"));
    let facts = engine::facts();
    // Nobody chose anything here: Atlas asks its questions when it opens for the first time.
    let order = Order::from(&facts);
    let result = if uninstall {
        engine::uninstall(&facts.folder, false, &mut |_| {})
    } else {
        engine::install(&order, &mut crate::app_icon::last_worn, &mut |_| {}).map(drop)
    };
    if let Err(error) = &result {
        tracing::error!(%error, uninstall, "quiet run failed");
    }
    result.is_ok()
}

/// What went wrong, for the person: Windows answers in their language, and what comes from
/// Atlas itself has words of its own.
fn reason(error: &std::io::Error) -> SharedString {
    use std::io::ErrorKind;
    if error.raw_os_error().is_some() {
        let text = error.to_string();
        // Without the number at its end.
        let text = text.split(" (os error").next().unwrap_or_default();
        return text.to_string().into();
    }
    let key = match error.kind() {
        ErrorKind::PermissionDenied => "setup_error_administrator",
        ErrorKind::ResourceBusy => "setup_error_busy",
        ErrorKind::TimedOut => "setup_error_open",
        ErrorKind::AlreadyExists | ErrorKind::IsADirectory => "setup_error_occupied",
        ErrorKind::InvalidInput => "setup_error_itself",
        _ => "setup_error_other",
    };
    rust_i18n::t!(key).to_string().into()
}

/// Width of the left part. It gives way first where the screen is small.
fn scene_width(window: &Window) -> Pixels {
    (window.viewport_size().width * 0.38).min(px(SCENE_WIDTH))
}

/// Room for the choices, from one margin to the other.
fn page_width(window: &Window) -> f32 {
    f32::from(window.viewport_size().width - scene_width(window)) - GUTTER - 2.0 * MARGIN
}

impl Setup {
    pub(crate) fn new(
        uninstall: bool,
        facts: Facts,
        settings: Settings,
        profiles: ProfileManager,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let choices = Choices::new(settings, profiles);
        let name = text_input::single_line(
            window,
            cx,
            rust_i18n::t!("getting_started_profile_placeholder"),
            choices.name.clone(),
        );
        // The picture on the left follows the name as it is typed.
        cx.observe(&name, |setup, name, cx| {
            setup.choices.name = name.read(cx).value().trim().to_string();
            cx.notify();
        })
        .detach();
        cx.observe_window_appearance(window, |setup, window, cx| {
            setup.system_dark = is_dark(window.appearance());
            setup.dress(window, cx);
        })
        .detach();
        cx.observe_window_activation(window, |setup, _, cx| {
            setup.system_still = crate::ui::motion::system_still();
            cx.notify();
        })
        .detach();
        let focus = cx.focus_handle();
        cx.on_focus_lost(window, |setup, window, cx| window.focus(&setup.focus, cx))
            .detach();
        window.focus(&focus, cx);
        let mut setup = Self {
            uninstall,
            order: Order::from(&facts),
            facts,
            choices,
            name,
            erase: false,
            track: NO_QUESTION,
            at: 0,
            stage: None,
            outcome: None,
            system_dark: is_dark(window.appearance()),
            system_still: crate::ui::motion::system_still(),
            focus,
            buttons: cx.focus_handle(),
        };
        setup.dress(window, cx);
        setup
    }

    /// The person's account may be a while in coming: it joins the window when it is there.
    fn greet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.uninstall {
            return;
        }
        let account = cx.background_executor().spawn(async { engine::account() });
        cx.spawn_in(window, async move |setup, cx| {
            let (name, picture) = account.await;
            let _ = setup.update_in(cx, |setup, window, cx| {
                setup.meet(name, picture, window, cx);
            });
        })
        .detach();
    }

    pub(crate) fn meet(
        &mut self,
        name: Option<String>,
        picture: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.choices.introduce(name, picture) {
            let name = self.choices.name.clone();
            self.name
                .update(cx, |input, cx| input.set_value(name, window, cx));
        }
        cx.notify();
    }

    fn page(&self) -> Page {
        self.track.get(self.at).copied().unwrap_or(Page::Done)
    }

    fn update(&self) -> bool {
        self.facts.version.is_some()
    }

    /// The computer is being changed: the window stays until it is over.
    fn busy(&self) -> bool {
        self.page() == Page::Working
    }

    fn still(&self) -> bool {
        self.choices.settings.disable_animations || self.system_still
    }

    fn dark(&self) -> bool {
        match self.choices.settings.appearance {
            Appearance::Auto => self.system_dark,
            Appearance::Light => false,
            Appearance::Dark => true,
        }
    }

    /// Dresses the window in what is chosen.
    pub(crate) fn dress(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let settings = Settings {
            // The window has one size, made for its content.
            global_zoom: 1.0,
            ..self.choices.settings.clone()
        };
        apply_theme(
            shown_theme(self.choices.theme(), self.dark()),
            &settings,
            window,
            cx,
        );
        self.choices.accent = kit::hex(cx.theme().accent);
        cx.notify();
    }

    /// Goes to `page`. The keyboard follows: the control that had it may leave with its page.
    pub(crate) fn go(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.track.iter().position(|other| *other == page) else {
            return;
        };
        self.at = at;
        if page == Page::Profile {
            window.focus(&self.name.focus_handle(cx), cx);
        } else {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    fn neighbour(&self, step: isize) -> Option<Page> {
        self.track.get(self.at.checked_add_signed(step)?).copied()
    }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let questions = Page::Look..=Page::Windows;
        if questions.contains(&self.page()) {
            if let Some(page) = self.neighbour(-1) {
                self.go(page, window, cx);
            }
        }
    }

    /// The main button of the page.
    fn forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.page() {
            Page::Welcome if self.uninstall => self.work(window, cx),
            Page::Welcome => {
                self.track = EVERY_PAGE;
                self.go(Page::Look, window, cx);
            }
            Page::Windows => self.work(window, cx),
            Page::Working => {}
            Page::Done => match &self.outcome {
                Some(Err(_)) => self.work(window, cx),
                Some(Ok(installed)) if !self.uninstall => {
                    engine::launch(&installed.exe);
                    window.remove_window();
                }
                _ => window.remove_window(),
            },
            _ => {
                if let Some(page) = self.neighbour(1) {
                    self.go(page, window, cx);
                }
            }
        }
    }

    /// Installs or uninstalls, on a thread of its own.
    fn work(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.page() == Page::Welcome {
            self.track = NO_QUESTION;
        }
        self.stage = None;
        self.go(Page::Working, window, cx);

        let (events, received) = flume::unbounded();
        let (uninstall, erase) = (self.uninstall, self.erase);
        let (order, choices) = (self.order, self.choices.clone());
        let folder = self.facts.folder.clone();
        let worker = std::thread::Builder::new().spawn(move || {
            let mut progress = |stage| {
                let _ = events.send(Event::Stage(stage));
            };
            let result = if uninstall {
                engine::uninstall(&folder, erase, &mut progress).map(|()| Installed::default())
            } else {
                engine::install(&order, &mut || choices.write(), &mut progress)
            };
            let _ = events.send(Event::Over(result));
        });
        let started = Instant::now();
        cx.spawn_in(window, async move |setup, cx| {
            // A thread that stopped without a word leaves this one.
            let mut result = Err(match worker {
                Ok(_) => std::io::ErrorKind::Interrupted.into(),
                Err(error) => error,
            });
            while let Ok(event) = received.recv_async().await {
                // The copy tells more than the screen can show.
                match received.try_iter().last().unwrap_or(event) {
                    Event::Stage(stage) => {
                        let _ = setup.update(cx, |setup, cx| {
                            setup.stage = Some(stage);
                            cx.notify();
                        });
                    }
                    Event::Over(over) => result = over,
                }
            }
            let rest = LEAST_WORK.saturating_sub(started.elapsed());
            cx.background_executor().timer(rest).await;
            let _ = setup.update_in(cx, |setup, window, cx| {
                let outcome = result.map_err(|error| {
                    tracing::error!(%error, "Atlas not installed or removed");
                    reason(&error)
                });
                setup.finish(outcome, window, cx);
            });
        })
        .detach();
    }

    pub(crate) fn finish(
        &mut self,
        outcome: Result<Installed, SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.outcome = Some(outcome);
        self.go(Page::Done, window, cx);
    }

    /// Keyboard of the window. Returns whether the key was used.
    fn key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (key, held) = (ev.keystroke.key.as_str(), ev.keystroke.modifiers);
        if held.alt && !held.control && !held.shift && key == "left" {
            self.back(window, cx);
            return true;
        }
        // Digits are reached with Shift on some keyboards.
        if held.control || held.alt || held.platform {
            return false;
        }
        let typing = self.name.focus_handle(cx).is_focused(window);
        let here = self.focus.is_focused(window);
        // Enter belongs to the button that has the keyboard. Elsewhere it goes on, and Space
        // chooses. The page of the profile has buttons of its own.
        let on_button = self.page() == Page::Profile || self.buttons.contains_focused(window, cx);
        let goes_on = typing || here || !on_button;
        match key {
            // Held down, it would run through the pages and install.
            "enter" if goes_on && !ev.is_held => self.forward(window, cx),
            "enter" if goes_on => {}
            "escape" if self.uninstall && !self.busy() => window.remove_window(),
            _ if typing => return false,
            // One that has the keyboard answers the arrows itself.
            "left" if here => return self.step(-1, 0, window, cx),
            "right" if here => return self.step(1, 0, window, cx),
            "up" if here => return self.step(0, -1, window, cx),
            "down" if here => return self.step(0, 1, window, cx),
            digit => match digit.parse::<usize>() {
                Ok(digit @ 1..) => return self.pick(digit - 1, window, cx),
                _ => return false,
            },
        }
        true
    }

    /// Moves the choice of the page by columns and by rows.
    fn step(&mut self, x: isize, y: isize, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((count, columns, at)) = self.grid(cx) else {
            return false;
        };
        let next = at.map_or(Some(0), |at| {
            at.checked_add_signed(x + y * columns as isize)
        });
        if let Some(next) = next.filter(|next| *next < count) {
            self.pick(next, window, cx);
        }
        true
    }
}

impl Render for Setup {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let still = self.still();
        cx.set_reduce_motion(still);
        let position = kit::glide("setup-page", self.at as f32, kit::GLIDE, still, window, cx);
        let gutter = px(GUTTER);
        let scene = scene_width(window);
        let mut pages = div()
            .absolute()
            .top(rem_px(kit::TOOLBAR_HEIGHT))
            .bottom(rem_px(FOOTER))
            .left_0()
            .right_0()
            .overflow_hidden();
        for (at, page) in self.track.iter().enumerate() {
            let away = at as f32 - position;
            // The page on its way in takes the keyboard before it shows.
            if away.abs() < 0.999 || at == self.at {
                pages = pages.child(
                    kit::scroll_area(("setup-page", at), window, cx)
                        .absolute()
                        .top_0()
                        .left(gpui::relative(away))
                        .size_full()
                        .px(rem_px(MARGIN))
                        .opacity(1.0 - away.abs().min(1.0))
                        .child(self.page_view(*page, window, cx)),
                );
            }
        }
        let theme = cx.theme();
        let (ground, card, text) = (theme.background, theme.colors.list, theme.foreground);
        let caption = gutter + rem_px(kit::TOOLBAR_HEIGHT).to_pixels(window.rem_size());
        let controls: &[Control] = if self.busy() {
            &[Control::Minimize]
        } else {
            &[Control::Minimize, Control::Close]
        };
        div()
            .id("setup")
            .role(Role::Dialog)
            .aria_label(self.title(self.page()))
            .relative()
            .size_full()
            // `Root` already painted it: twice, a translucent one would be twice as dense.
            .when(ground.alpha >= 0.999, |view| view.bg(ground))
            .text_color(text)
            .text_size(rem_px(13.0))
            .font_family(self.choices.settings.font_family.clone())
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(|setup, ev: &KeyDownEvent, window, cx| {
                if setup.key(ev, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .child(scene::backdrop(cx))
            .child(self.scene(scene, window, cx))
            .child(
                div()
                    .absolute()
                    .left(scene)
                    .top(gutter)
                    .right(gutter)
                    .bottom(gutter)
                    .rounded(rem_px(kit::CARD_RADIUS))
                    .rounded_smoothing_ios()
                    .bg(card)
                    .child(pages)
                    .child(self.footer(position, cx)),
            )
            .child(window_chrome::drag_region(caption))
            .child(window_chrome::window_controls(controls, window, cx))
    }
}

#[cfg(all(test, feature = "ui-lab"))]
mod tests {
    use super::*;

    #[gpui::test]
    fn the_keyboard_goes_through_the_pages(cx: &mut gpui::TestAppContext) {
        cx.update(prepare);
        let mut setup = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let settings = Settings {
                disable_animations: true,
                ..Settings::default()
            };
            let profiles = ProfileManager::default();
            let view =
                cx.new(|cx| Setup::new(false, Facts::default(), settings, profiles, window, cx));
            setup = Some(view.clone());
            Root::new(view, window, cx)
        });
        let setup = setup.unwrap();
        let look = |setup: &Setup| setup.choices.settings.appearance;
        for (keys, page, appearance) in [
            ("escape", Page::Welcome, Appearance::Auto),
            ("enter", Page::Look, Appearance::Auto),
            ("right right right", Page::Look, Appearance::Dark),
            ("2", Page::Look, Appearance::Light),
            ("enter escape", Page::Theme, Appearance::Light),
            ("alt-left", Page::Look, Appearance::Light),
            ("enter enter enter", Page::Profile, Appearance::Light),
            // In the name, a digit is a digit.
            ("3 escape", Page::Profile, Appearance::Light),
            ("enter", Page::Windows, Appearance::Light),
            // The keyboard on "Back".
            (
                "shift-tab shift-tab enter",
                Page::Profile,
                Appearance::Light,
            ),
        ] {
            for key in keys.split(' ') {
                cx.simulate_keystrokes(key);
                // A button waits for the key to come up.
                let keystroke = gpui::Keystroke::parse(key).unwrap();
                cx.simulate_event(gpui::KeyUpEvent { keystroke });
            }
            setup.read_with(cx, |setup, _| {
                assert_eq!((setup.page(), look(setup)), (page, appearance), "{keys}");
            });
        }
    }
}
