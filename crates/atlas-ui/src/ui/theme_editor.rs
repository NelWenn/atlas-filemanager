//! Colours of one's own: the page that edits a copy of a theme, and the mixer it shares
//! with the accent colour. Copies are files of their own; the bundled themes never change.
use crate::app::App;
use crate::app_icon;
use crate::ui::settings_palette::{
    accent_if, centred, footer, line, push_button, ring, scroll_page, section, window_art,
};
use crate::ui::{kit, rem_px, text_input};
use gpui::prelude::*;
use gpui::ColorExt as _;
use gpui::{
    div, px, AnyElement, Context, Entity, FontWeight, Hsla, Role as A11y, SharedString,
    Subscription, Task, Window,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::{
    ActiveTheme, Colorize, Disableable as _, Sizable as _, ThemeConfig, ThemeRegistry, ThemeSet,
};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// Files written by [`App::fork_active_theme`] start with this, so they can be edited again.
const OWN_FILE: &str = "custom-";

/// How long the colours of a copy stay still before its file is written.
const SAVE_DELAY: Duration = Duration::from_millis(300);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    Accent,
    Background,
    Foreground,
}

/// The colours of a theme one can change: line on the page, name.
const ROLES: [(Role, &str, &str); 3] = [
    (Role::Accent, "theme-accent", "theme_color_accent"),
    (
        Role::Background,
        "theme-background",
        "theme_color_background",
    ),
    (
        Role::Foreground,
        "theme-foreground",
        "theme_color_foreground",
    ),
];

/// The lines that mix a colour: its code, then one slider each.
pub(crate) const MIXER: [&str; 4] = ["hex", "hue", "saturation", "lightness"];

impl Role {
    fn get(self, config: &ThemeConfig) -> Option<Hsla> {
        let colors = &config.colors;
        let hex = match self {
            Self::Accent => colors.accent.as_ref().or(colors.primary.as_ref()),
            Self::Background => colors.background.as_ref(),
            Self::Foreground => colors.foreground.as_ref(),
        };
        Hsla::parse_hex(hex?).ok()
    }

    fn set(self, config: &mut ThemeConfig, color: Hsla) {
        let colors = &mut config.colors;
        let hex = color.to_hex();
        let solid: Option<SharedString> = Some(hex.clone().into());
        match self {
            Self::Background => colors.background = solid,
            Self::Foreground => colors.foreground = solid,
            // Buttons, links and selections follow, as with the accent chosen in Settings.
            Self::Accent => {
                let opaque = hex.get(..7).unwrap_or(&hex);
                let tint = |alpha: &str| Some(SharedString::from(format!("{opaque}{alpha}")));
                let on_accent = if color.lightness > 0.6 {
                    "#0D0D0D"
                } else {
                    "#FFFFFF"
                };
                colors.accent_foreground = Some(on_accent.into());
                colors.primary_foreground = Some(on_accent.into());
                for slot in [
                    &mut colors.accent,
                    &mut colors.primary,
                    &mut colors.ring,
                    &mut colors.link,
                    &mut colors.list_active_border,
                    &mut colors.table_active_border,
                    &mut colors.drag_border,
                ] {
                    slot.clone_from(&solid);
                }
                // These three are derived from the ones above when they are not given.
                colors.primary_hover = None;
                colors.primary_active = None;
                colors.link_hover = None;
                colors.selection = tint("33");
                colors.list_active = tint("1F");
                colors.table_active = tint("1F");
                colors.drop_target = tint("1F");
            }
        }
    }
}

/// The copy being edited. Every change is on screen at once and in its file soon after.
pub(crate) struct ThemeEditor {
    config: ThemeConfig,
    /// As it was when it was opened, for "Undo changes".
    original: ThemeConfig,
    /// The accent laid over every theme, put aside to see the one being chosen.
    accent: Option<String>,
    file_name: String,
    role: Role,
    changed: bool,
    /// The write to come, while the file is behind the screen.
    saving: Option<Task<()>>,
    error: Option<String>,
}

impl ThemeEditor {
    fn new(file_name: String, config: ThemeConfig) -> Self {
        Self {
            original: config.clone(),
            accent: None,
            config,
            file_name,
            role: Role::Accent,
            changed: false,
            saving: None,
            error: None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ColorTarget {
    /// The accent laid over every theme.
    Accent,
    /// The icon Atlas wears.
    Icon,
    Theme(Role),
}

impl ColorTarget {
    /// The setting under which the mixer opens. The theme has a page for it.
    pub(crate) fn setting(self) -> Option<&'static str> {
        match self {
            Self::Accent => Some("accent"),
            Self::Icon => Some("app-icon-color"),
            Self::Theme(_) => None,
        }
    }
}

/// The colour being mixed.
pub(crate) struct ColorField {
    target: ColorTarget,
    /// Hue, saturation and lightness as set: going through a grey or a black, a hex code
    /// would lose the hue.
    color: Hsla,
    pub input: Entity<InputState>,
    _typed: Subscription,
}

impl ColorField {
    pub(crate) fn is_under(&self, setting: &str) -> bool {
        self.target.setting() == Some(setting)
    }
}

/// Hue, saturation and lightness, each from 0 to 1.
fn channels(color: Hsla) -> [f32; 3] {
    [
        color.hue.into_positive_degrees() / 360.0,
        color.saturation,
        color.lightness,
    ]
}

/// A colour as its code, "#RRGGBB". How translucent it is, is left out.
fn code(color: Hsla) -> String {
    let mut code = color.to_hex();
    code.truncate(7);
    code
}

/// The colour a typed code stands for, in 3, 6 or 8 digits. Short of 8 it does not say how
/// translucent the colour is: that stays `alpha`.
fn read_code(text: &str, alpha: f32) -> Option<Hsla> {
    let digits = text.trim().trim_start_matches('#');
    if !digits.bytes().all(|digit| digit.is_ascii_hexdigit()) {
        return None;
    }
    let digits: String = match digits.len() {
        3 => digits.chars().flat_map(|digit| [digit; 2]).collect(),
        6 | 8 => digits.to_owned(),
        _ => return None,
    };
    let mut color = Hsla::parse_hex(&digits).ok()?;
    if digits.len() < 8 {
        color.alpha = alpha;
    }
    Some(color)
}

fn fork_config(base: &ThemeConfig, copy: &str, existing: impl Fn(&str) -> bool) -> ThemeConfig {
    let (stem, suffix) = base
        .name
        .strip_suffix(" Glass")
        .map_or((base.name.as_ref(), ""), |stem| (stem, " Glass"));
    let mut number = 1u64;
    let name = loop {
        let candidate = if number == 1 {
            format!("{stem} {copy}{suffix}")
        } else {
            format!("{stem} {copy} {number}{suffix}")
        };
        if !existing(&candidate) {
            break candidate;
        }
        number += 1;
    };
    let mut config = base.clone();
    config.name = name.into();
    config.is_default = false;
    config
}

fn theme_set(config: &ThemeConfig) -> ThemeSet {
    ThemeSet {
        name: config.name.clone(),
        themes: vec![config.clone()],
        ..ThemeSet::default()
    }
}

/// The copy called `name`, and the file it was saved in.
pub(crate) fn own_theme(name: &str) -> Option<(String, ThemeConfig)> {
    let files = std::fs::read_dir(atlas_core::util::config::themes_dir()).ok()?;
    files.flatten().find_map(|file| {
        let file_name = file.file_name().into_string().ok()?;
        if !file_name.starts_with(OWN_FILE) {
            return None;
        }
        let set: ThemeSet = serde_json::from_slice(&std::fs::read(file.path()).ok()?).ok()?;
        match <[ThemeConfig; 1]>::try_from(set.themes) {
            Ok([theme]) if theme.name == name => Some((file_name, theme)),
            _ => None,
        }
    })
}

impl App {
    pub(crate) fn fork_active_theme(&mut self, cx: &mut Context<Self>) {
        self.save_theme_now();
        cx.notify();
        let registry = ThemeRegistry::global(cx);
        let Some(base) = registry
            .themes()
            .get(self.state.profiles.active().theme.as_str())
        else {
            self.theme_fork_error = Some(rust_i18n::t!("theme_fork_unavailable").to_string());
            return;
        };
        let copy = rust_i18n::t!("theme_copy_name");
        let config = fork_config(base, &copy, |name| registry.themes().contains_key(name));
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let timestamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let file_name = format!(
            "{OWN_FILE}{timestamp:x}-{}-{}.json",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        );
        if let Err(error) =
            atlas_core::util::config::save_custom_theme(&file_name, &theme_set(&config))
        {
            self.theme_fork_error =
                Some(rust_i18n::t!("theme_save_error", error = error.to_string()).to_string());
            return;
        }
        ThemeRegistry::global_mut(cx).register_custom_theme(config.clone());
        self.set_theme(config.name.to_string());
        self.theme_editor = Some(ThemeEditor::new(file_name, config));
        self.theme_fork_error = None;
    }

    /// Opening the page on a copy made earlier edits that copy again.
    pub(crate) fn adopt_active_theme(&mut self, cx: &mut Context<Self>) {
        self.theme_fork_error = None;
        let name = self.state.profiles.active().theme.clone();
        if self
            .theme_editor
            .as_ref()
            .is_some_and(|editor| editor.config.name == name)
        {
            return;
        }
        self.save_theme_now();
        self.theme_editor = None;
        let wanted = name.clone();
        let found = cx.background_spawn(async move { own_theme(&wanted) });
        cx.spawn(async move |app, cx| {
            let Some((file_name, config)) = found.await else {
                return;
            };
            let _ = app.update(cx, |app, cx| {
                if app.theme_editor.is_none() && app.state.profiles.active().theme == name {
                    app.theme_editor = Some(ThemeEditor::new(file_name, config));
                    app.settings_refresh(cx);
                }
            });
        })
        .detach();
    }

    /// Write the copy once its colours have been still for a moment. The folder of themes is
    /// watched: every write makes the app read them all again.
    pub(crate) fn save_theme_soon(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.theme_editor.as_mut().filter(|editor| editor.changed) else {
            return;
        };
        editor.saving = Some(cx.spawn(async move |app, cx| {
            cx.background_executor().timer(SAVE_DELAY).await;
            let _ = app.update(cx, |app, cx| {
                app.save_theme_now();
                app.settings_refresh(cx);
            });
        }));
    }

    /// The write [`App::save_theme_soon`] holds back, if there is one: its time has come,
    /// another theme takes the place of the copy, or Atlas quits.
    pub(crate) fn save_theme_now(&mut self) {
        let Some(editor) = &mut self.theme_editor else {
            return;
        };
        if editor.saving.take().is_none() {
            return;
        }
        editor.error = atlas_core::util::config::save_custom_theme(
            &editor.file_name,
            &theme_set(&editor.config),
        )
        .err()
        .map(|error| rust_i18n::t!("theme_save_error", error = error.to_string()).to_string());
    }

    fn revert_theme_editor(&mut self, cx: &mut Context<Self>) {
        self.save_theme_soon(cx);
        if let Some(editor) = &mut self.theme_editor {
            editor.config = editor.original.clone();
            editor.changed = false;
            let accent = &mut self.state.settings.accent_override;
            *accent = accent.take().or(editor.accent.take());
            ThemeRegistry::global_mut(cx).register_custom_theme(editor.config.clone());
            self.theme_dirty = true;
        }
        self.settings_ui.color = None;
        self.notify_all_panes(cx);
        cx.notify();
    }

    // ── mixer ───────────────────────────────────────────────────────────────

    /// Keep the mixer on the colour the sheet shows, and drop it when there is none.
    pub(crate) fn settings_sync_color(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let editing = self
            .settings_ui
            .drill
            .as_ref()
            .is_some_and(|drill| drill.setting == "theme-editor");
        let target = if editing {
            let selected = self.settings_ui.selected;
            self.theme_editor.as_mut().map(|editor| {
                let reached = ROLES.iter().find(|(_, id, _)| selected == Some(*id));
                editor.role = reached.map_or(editor.role, |(role, ..)| *role);
                ColorTarget::Theme(editor.role)
            })
        } else {
            self.color_to_mix()
        };
        if self.settings_ui.color.as_ref().map(|field| field.target) == target {
            return;
        }
        self.settings_ui.color = target.map(|target| {
            let color = match target {
                ColorTarget::Theme(role) => {
                    let config = self.theme_editor.as_ref().map(|editor| &editor.config);
                    config.and_then(|config| role.get(config))
                }
                // Stays the mixer's, even once it lands on one of the presets.
                ColorTarget::Accent => {
                    self.settings_ui.mixing = Some(target);
                    crate::ui::personalize::accent(&self.state.settings)
                }
                ColorTarget::Icon => {
                    self.settings_ui.mixing = Some(target);
                    let color = app_icon::color(&self.state.settings, cx.theme().accent);
                    color.or(Some(kit::rgb(app_icon::NATURAL)))
                }
            }
            .unwrap_or(cx.theme().accent);
            let input = text_input::single_line(window, cx, "", code(color));
            let typed = cx.subscribe_in(
                &input,
                window,
                |app, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => app.settings_read_code(false, window, cx),
                    InputEvent::Blur => app.settings_read_code(true, window, cx),
                    _ => {}
                },
            );
            ColorField {
                target,
                color,
                input,
                _typed: typed,
            }
        });
    }

    fn settings_paint(&mut self, color: Hsla, cx: &mut Context<Self>) {
        let Some(field) = &mut self.settings_ui.color else {
            return;
        };
        field.color = color;
        match field.target {
            ColorTarget::Accent => {
                self.state.settings.accent_override = Some(color.to_hex());
            }
            ColorTarget::Icon => self.state.settings.app_icon_color = Some(code(color)),
            ColorTarget::Theme(role) => {
                if let Some(editor) = &mut self.theme_editor {
                    if role == Role::Accent {
                        // It would hide the very colour being chosen.
                        let accent = self.state.settings.accent_override.take();
                        editor.accent = accent.or(editor.accent.take());
                        self.settings_ui.mixing = None;
                    }
                    role.set(&mut editor.config, color);
                    editor.changed = true;
                    ThemeRegistry::global_mut(cx).register_custom_theme(editor.config.clone());
                }
            }
        }
        self.theme_dirty = true;
        self.notify_all_panes(cx);
        cx.notify();
    }

    /// Take the colour from the code in the field. Once the keyboard is `leaving` it, the
    /// field goes back to the code of the colour in use, whatever was left there.
    pub(crate) fn settings_read_code(
        &mut self,
        leaving: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(field) = &self.settings_ui.color else {
            return;
        };
        let (input, shown) = (field.input.clone(), field.color);
        let typed = input.read(cx).value();
        // Until then, three digits may be the start of six.
        let whole = leaving || typed.trim().trim_start_matches('#').len() != 3;
        let color = read_code(&typed, shown.alpha)
            .filter(|color| whole && color.to_hex() != shown.to_hex());
        if let Some(color) = color {
            self.settings_paint(color, cx);
            self.save_theme_soon(cx);
            self.settings_after_change(cx);
        }
        if leaving {
            let code = code(color.unwrap_or(shown));
            input.update(cx, |input, cx| input.set_value(code, window, cx));
        }
    }

    /// Put one channel of the colour at `fraction` of its track.
    pub(crate) fn settings_mix(
        &mut self,
        id: &str,
        fraction: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(field) = &self.settings_ui.color else {
            return;
        };
        let [mut hue, mut saturation, mut lightness] = channels(field.color);
        match id {
            // The end of the circle is its start: stop short of it, or the knob jumps back.
            "hue" => hue = fraction.min(359.0 / 360.0),
            "saturation" => saturation = fraction,
            "lightness" => lightness = fraction,
            _ => return,
        }
        let color = gpui::hsla(hue, saturation, lightness, field.color.alpha);
        let input = field.input.clone();
        self.settings_paint(color, cx);
        input.update(cx, |input, cx| input.set_value(code(color), window, cx));
    }

    /// ← and → on a line of the mixer; `false` when the line has nothing to adjust.
    pub(crate) fn settings_nudge_color(
        &mut self,
        id: &str,
        dir: i32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if id == "hex" && dir > 0 {
            self.settings_type_hex(window, cx);
            return true;
        }
        let Some(field) = &self.settings_ui.color else {
            return false;
        };
        let channel = MIXER.iter().skip(1).position(|channel| *channel == id);
        let Some(value) = channel.and_then(|at| channels(field.color).get(at).copied()) else {
            return false;
        };
        let step = if id == "hue" { 1.0 / 72.0 } else { 0.02 };
        self.settings_mix(id, (value + step * dir as f32).clamp(0.0, 1.0), window, cx);
        self.save_theme_soon(cx);
        self.settings_after_change(cx);
        true
    }

    /// Give the keyboard to the hex field.
    pub(crate) fn settings_type_hex(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(field) = &self.settings_ui.color {
            field.input.clone().update(cx, |input, cx| {
                input.focus(window, cx);
                input.select_leading(7, cx);
            });
            self.settings_refresh(cx);
        }
    }

    /// The lines that mix the colour, for a tile of the page that shows it.
    pub(crate) fn settings_mixer(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(field) = &self.settings_ui.color else {
            return Vec::new();
        };
        let ink = kit::ink(cx);
        let page = matches!(field.target, ColorTarget::Theme(_));
        let [hue, saturation, lightness] = channels(field.color);
        let at =
            |hue: f32, saturation: f32, lightness: f32| gpui::hsla(hue, saturation, lightness, 1.0);
        let percent = |value: f32| {
            rust_i18n::t!("sp_unit_percent", value = format!("{:.0}", value * 100.0)).to_string()
        };
        let sliders = [
            (
                "sp_color_hue",
                hue,
                format!("{:.0}°", hue * 360.0),
                (0..=6).map(|i| at(i as f32 / 6.0, 0.9, 0.58)).collect(),
            ),
            (
                "sp_color_saturation",
                saturation,
                percent(saturation),
                vec![at(hue, 0.0, lightness), at(hue, 1.0, lightness)],
            ),
            (
                "sp_color_lightness",
                lightness,
                percent(lightness),
                vec![gpui::black(), at(hue, saturation, 0.5), gpui::white()],
            ),
        ];
        let here = |id: &str| self.settings_current() == Some(id);
        let fill = |id: &str| here(id).then_some(ink.hover);
        let label = |key: &str| SharedString::from(rust_i18n::t!(key).to_string());
        let hex = line("hex", label("sp_color_code"), None, fill("hex"), false, cx)
            .children(self.settings_reveal(here("hex"), page))
            .child(
                div()
                    .relative()
                    .flex_none()
                    .w(rem_px(112.0))
                    .child(text_input::bordered(&field.input).small()),
            )
            .into_any_element();
        let sliders = MIXER
            .into_iter()
            .skip(1)
            .zip(sliders)
            .map(|(id, (key, value, text, stops))| {
                // The whole mixer comes into view with the setting it opens under.
                let opened = id == "lightness" && field.target.setting().is_some_and(here);
                line(id, label(key), None, fill(id), false, cx)
                    .children(self.settings_reveal(here(id) || opened, page))
                    .child(div().relative().flex_none().child(self.settings_slider(
                        id,
                        label(key),
                        value,
                        text,
                        Some(stops),
                        cx,
                    )))
                    .into_any_element()
            })
            .collect::<Vec<_>>();
        std::iter::once(hex).chain(sliders).collect()
    }

    // ── page ────────────────────────────────────────────────────────────────

    pub(crate) fn settings_theme_editor_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let ink = kit::ink(cx);
        let danger = cx.theme().danger;
        let theme = &self.state.profiles.active().theme;
        let name = crate::ui::settings_palette::theme_label(theme);
        let editor = self
            .theme_editor
            .as_ref()
            .filter(|editor| editor.config.name == *theme);
        let look = Self::window_colors(theme, cx).map(|look| {
            if self.state.settings.accent_override.is_some() {
                look.with_accent_in_use(cx)
            } else {
                look
            }
        });
        let error = editor
            .and_then(|editor| editor.error.clone())
            .or_else(|| self.theme_fork_error.clone())
            .map(|error| {
                div()
                    .text_size(rem_px(12.0))
                    .line_height(rem_px(16.0))
                    .text_color(danger)
                    .child(error)
            });
        let title = div()
            .text_size(rem_px(15.0))
            .line_height(rem_px(20.0))
            .font_weight(FontWeight::SEMIBOLD)
            .child(name);
        let text = |key: &str| {
            div()
                .line_height(rem_px(18.0))
                .text_color(ink.muted)
                .child(rust_i18n::t!(key).to_string())
        };
        let Some(editor) = editor else {
            self.settings_ui.rows.clear();
            return centred()
                .children(look.map(|look| {
                    window_art(look, None, 11.0)
                        .w(rem_px(232.0))
                        .h(rem_px(146.0))
                }))
                .child(title.mt(rem_px(20.0)))
                .child(text("theme_fork_description").mt(rem_px(4.0)))
                .children(error.map(|error| error.mt(rem_px(8.0))))
                .child(
                    push_button(
                        "sp-theme-copy",
                        rust_i18n::t!("theme_fork").to_string(),
                        Button::new("copy")
                            .primary()
                            .label(rust_i18n::t!("theme_fork").to_string())
                            .on_click(cx.listener(|app, _, _, cx| app.fork_active_theme(cx))),
                    )
                    .mt(rem_px(18.0)),
                )
                .into_any_element();
        };
        let (changed, picked) = (editor.changed, editor.role);
        let colors = ROLES.map(|(role, _, _)| role.get(&editor.config));
        self.settings_ui.rows = ROLES.iter().map(|(_, id, _)| *id).chain(MIXER).collect();
        let roles = ROLES
            .into_iter()
            .zip(colors)
            .map(|((role, id, key), color)| {
                let color = color.unwrap_or(ink.fg);
                let on = role == picked;
                let current = self.settings_current() == Some(id);
                line(
                    id,
                    rust_i18n::t!(key).to_string().into(),
                    None,
                    current.then_some(ink.hover),
                    true,
                    cx,
                )
                .children(self.settings_reveal(current, true))
                .accessibility_id(SharedString::from(format!("sp-row-{id}")))
                .role(A11y::RadioButton)
                .aria_label(rust_i18n::t!(key).to_string())
                .aria_selected(on)
                .child(
                    div()
                        .relative()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(rem_px(6.0))
                        // The swatch, not its ring, ends where the other controls do.
                        .mr(rem_px(-4.0))
                        .text_size(rem_px(12.0))
                        .text_color(ink.muted)
                        .child(code(color))
                        .child(
                            ring("ring", accent_if(on, ink), 5.0).child(
                                div()
                                    .w(rem_px(34.0))
                                    .h(rem_px(18.0))
                                    .rounded(rem_px(5.0))
                                    .border_1()
                                    .border_color(ink.fg.opacity(0.16))
                                    .bg(color),
                            ),
                        ),
                )
                .on_click(cx.listener(move |app, _, window, cx| {
                    app.settings_leave_field(window, cx);
                    app.settings_ui.selected = Some(id);
                    app.settings_refresh(cx);
                }))
                .into_any_element()
            })
            .collect::<Vec<_>>();
        let mixer = self.settings_mixer(cx);
        let mixed = ROLES
            .iter()
            .find(|(role, ..)| *role == picked)
            .map(|(_, _, key)| SharedString::from(rust_i18n::t!(*key).to_string()));
        let content = div()
            .flex()
            .flex_col()
            .gap(rem_px(20.0))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(rem_px(16.0))
                    .children(look.map(|look| {
                        window_art(look, None, 9.0)
                            .flex_none()
                            .w(rem_px(142.0))
                            .h(rem_px(90.0))
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w(px(0.0))
                            .gap(rem_px(3.0))
                            .child(title)
                            .child(text("theme_editor_description"))
                            .children(error),
                    ),
            )
            .child(kit::group(roles, cx))
            .child(section(mixed, kit::group(mixer, cx), cx));
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .child(scroll_page(
                "settings-theme-editor",
                &self.settings_ui.page_scroll,
                content,
                cx,
            ))
            .child(footer(push_button(
                "sp-theme-revert",
                rust_i18n::t!("theme_discard").to_string(),
                Button::new("revert")
                    .small()
                    .label(rust_i18n::t!("theme_discard").to_string())
                    .disabled(!changed)
                    .on_click(cx.listener(|app, _, _, cx| app.revert_theme_editor(cx))),
            )))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bundled() -> ThemeSet {
        serde_json::from_str(include_str!("../../assets/themes/atlas-themes.json")).unwrap()
    }

    #[test]
    fn theme_fork_preserves_material_fonts_and_colors_with_a_unique_name() {
        let set = bundled();
        let source = set
            .themes
            .iter()
            .find(|theme| theme.name.ends_with(" Glass"))
            .unwrap();
        let first = fork_config(source, "Copy", |_| false);
        let second = fork_config(source, "Copy", |name| name == first.name.as_ref());
        assert_ne!(first.name, second.name);
        assert!(first.name.ends_with(" Glass"));
        assert!(second.name.ends_with(" Glass"));
        assert!(!first.is_default);
        assert_eq!(
            serde_json::to_value(&first.colors).unwrap(),
            serde_json::to_value(&source.colors).unwrap()
        );
        assert_eq!(first.font_family, source.font_family);
        assert_eq!(first.mode, source.mode);
        let serialized = serde_json::to_string(&theme_set(&first)).unwrap();
        let restored: ThemeSet = serde_json::from_str(&serialized).unwrap();
        assert_eq!(restored.themes[0].name, first.name);
    }

    #[test]
    fn a_code_is_read_the_way_people_type_it() {
        let read = |text| read_code(text, 0.5).map(|color| color.to_hex());
        assert_eq!(read(" #0e8f6e "), Some("#0E8F6E80".into()));
        assert_eq!(read("fc0"), Some("#FFCC0080".into()));
        assert_eq!(read("0E8F6E40"), Some("#0E8F6E40".into()));
        assert_eq!(read("0E8F"), None);
        assert_eq!(read(""), None);
        // Six bytes long, like a code.
        assert_eq!(read("aéaéa"), None);
    }

    #[test]
    fn buttons_and_selections_follow_the_accent_of_a_copy() {
        let mut copy = fork_config(&bundled().themes[0], "Copy", |_| false);
        let color = gpui::hsla(0.1, 0.8, 0.5, 1.0);
        Role::Accent.set(&mut copy, color);
        let hex = color.to_hex();
        assert_eq!(copy.colors.accent.as_deref(), Some(hex.as_str()));
        assert_eq!(copy.colors.primary, copy.colors.accent);
        assert_eq!(copy.colors.selection, Some(format!("{hex}33").into()));
        let read = Role::Accent.get(&copy).unwrap();
        for (read, set) in channels(read).into_iter().zip(channels(color)) {
            assert!((read - set).abs() < 0.01, "{read} {set}");
        }
    }
}
