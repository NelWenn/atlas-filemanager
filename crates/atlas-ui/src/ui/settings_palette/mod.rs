//! Settings: every preference is declared once in [`SETTINGS`] (page, group, i18n title,
//! search keywords and a typed [`Control`]) and `render.rs` lays the table out as a
//! System Settings sheet. Every change funnels through [`App::commit_settings`], so
//! persistence and the per-profile workspace snapshot never drift per row.

mod render;

pub(crate) use render::{
    accent_if, centred, footer, line, push_button, ring, scroll_page, section, window_art,
};

use crate::app::theme::has_two_looks;
use crate::app::App;
use crate::app_icon;
use crate::input::action::Action;
use crate::ui::icons::AtlasIcon;
use crate::ui::kit::hue;
use crate::ui::palette::ShortcutCommand;
use crate::ui::personalize::{HUES, LOOKS};
use crate::ui::theme_editor::{ColorField, ColorTarget};
use atlas_model::file_entry::{SortColumn, SortDir};
use atlas_model::profiles::{ProfileColorFeature, ProfilePictureFeature, DEFAULT_THEME};
use atlas_model::settings::{CharacterKeyAction, IconStyle, Settings, ViewMode};
use gpui::{Entity, ScrollHandle, SharedString, Subscription, Task};
use gpui_component::input::InputState;
use std::sync::LazyLock;

/// The pages, as listed on the left of the sheet.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum Category {
    Profile,
    #[default]
    General,
    Appearance,
    Files,
    Layout,
    Performance,
    About,
}

impl Category {
    pub(crate) const ALL: [Self; 7] = [
        Self::Profile,
        Self::General,
        Self::Appearance,
        Self::Files,
        Self::Layout,
        Self::Performance,
        Self::About,
    ];

    pub(crate) fn title(self) -> SharedString {
        t(match self {
            Self::Profile => "sp_cat_profile",
            Self::General => "sp_cat_general",
            Self::Appearance => "sp_cat_appearance",
            Self::Files => "sp_cat_files",
            Self::Layout => "sp_cat_layout",
            Self::Performance => "sp_cat_performance",
            Self::About => "sp_cat_about",
        })
    }

    const fn tile(self) -> (AtlasIcon, u32) {
        match self {
            Self::Profile => (AtlasIcon::UserSwitch, hue::BLUE),
            Self::General => (AtlasIcon::Gear, hue::GRAY),
            Self::Appearance => (AtlasIcon::Palette, hue::INDIGO),
            Self::Files => (AtlasIcon::Folder, hue::BLUE),
            Self::Layout => (AtlasIcon::SidebarSimple, hue::ORANGE),
            Self::Performance => (AtlasIcon::Gauge, hue::GREEN),
            Self::About => (AtlasIcon::Info, hue::GRAY),
        }
    }
}

/// One entry of a pop-up list or of the theme page.
pub(crate) struct ChoiceOption {
    id: SharedString,
    label: SharedString,
    /// Muted text at the far end ("Download").
    detail: Option<SharedString>,
    /// Spell the label in this font family (font list).
    font: Option<SharedString>,
    /// What a window looks like in this theme.
    window: Option<render::WindowColors>,
}

impl ChoiceOption {
    fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            detail: None,
            font: None,
            window: None,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Unit {
    Px,
    /// Stored as a 0..=1 fraction, shown ×100.
    Percent,
    Mb,
}

impl Unit {
    fn text(self, value: f32) -> String {
        match self {
            Self::Px => format!("{value:.0} px"),
            Self::Percent => {
                rust_i18n::t!("sp_unit_percent", value = format!("{:.0}", value * 100.0))
                    .into_owned()
            }
            Self::Mb => rust_i18n::t!("sp_unit_mb", value = format!("{value:.0}")).into_owned(),
        }
    }
}

pub(crate) struct Slider {
    pub min: f32,
    pub max: f32,
    pub step: f32,
    pub unit: Unit,
    pub get: fn(&App) -> f32,
    pub set: fn(&mut App, f32),
    pub default: Option<fn(&Settings) -> f32>,
    /// `false`: dragging shows the pending value and applies it on release
    /// (UI zoom would otherwise rescale the track under the cursor).
    pub live: bool,
}

impl Slider {
    pub(crate) fn snap(&self, value: f32) -> f32 {
        let steps = ((value - self.min) / self.step).round();
        (self.min + steps * self.step).clamp(self.min, self.max)
    }

    pub(crate) fn fraction(&self, value: f32) -> f32 {
        ((value - self.min) / (self.max - self.min)).clamp(0.0, 1.0)
    }
}

/// How a [`Control::Segmented`] is drawn.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Look {
    Bar,
    /// Light, dark or both, as small windows.
    Windows,
    /// Colours, as dots.
    Colors,
    /// The icons Atlas can wear.
    Icons,
}

pub(crate) enum Control {
    Toggle {
        get: fn(&App) -> bool,
        set: fn(&mut App, bool),
        default: Option<fn(&Settings) -> bool>,
    },
    Slider(Slider),
    /// A few short options, all in sight.
    Segmented {
        look: Look,
        labels: fn() -> Vec<SharedString>,
        icons: &'static [AtlasIcon],
        get: fn(&App) -> usize,
        set: fn(&mut App, usize),
        default: Option<fn(&Settings) -> usize>,
    },
    /// Pop-up list. `options` runs once, when it opens; `label` is the current one.
    /// `preview(Some(id))` shows an option live, `preview(None)` reverts; `pick`
    /// commits (and clears its preview state).
    Choice {
        options: fn(&mut App, &gpui::App) -> Vec<ChoiceOption>,
        label: fn(&App) -> SharedString,
        current: fn(&App) -> SharedString,
        pick: fn(&mut App, &str),
        preview: Option<fn(&mut App, Option<&str>)>,
        default: Option<fn(&Settings) -> SharedString>,
    },
    Action {
        run: fn(&mut App),
        external: bool,
    },
    Info {
        value: fn(&App) -> SharedString,
    },
    /// A page of its own (theme editor, shortcuts).
    Page,
    /// The name of the profile, in a field.
    Name,
    /// Where the picture of the profile comes from, as buttons.
    Picture,
}

pub(crate) struct SettingDef {
    pub id: &'static str,
    pub category: Category,
    /// Neighbours with the same group share a tile. An `sp_group_…` key is also the
    /// heading over it; anything else only parts tiles.
    pub group: &'static str,
    pub icon: AtlasIcon,
    /// i18n key.
    pub title: &'static str,
    /// i18n key.
    pub desc: Option<&'static str>,
    /// Extra multilingual search terms, space separated.
    pub keywords: &'static str,
    pub control: Control,
}

impl SettingDef {
    pub(crate) fn title(&self) -> SharedString {
        t(self.title)
    }

    pub(crate) fn desc(&self) -> Option<SharedString> {
        self.desc.map(t)
    }

    fn heading(&self) -> Option<SharedString> {
        self.group.starts_with("sp_group_").then(|| t(self.group))
    }

    /// Themes are chosen on a page of cards, every other list in a pop-up.
    fn opens_page(&self) -> bool {
        matches!(self.control, Control::Page) || self.id == "theme"
    }

    /// Literal match for the secondary fields: every query word must occur in
    /// the title, keywords, description, heading or page. Fuzzy matching is kept to
    /// titles only — scattered subsequences over long keyword strings matched
    /// nearly everything.
    pub(crate) fn words_match(&self, query: &str) -> bool {
        let haystack = as_typed(&format!(
            "{} {} {} {} {}",
            self.title(),
            self.keywords,
            self.desc().unwrap_or_default(),
            self.heading().unwrap_or_default(),
            self.category.title()
        ));
        let query = as_typed(query);
        let mut words = query.split_whitespace().peekable();
        words.peek().is_some() && words.all(|word| haystack.contains(word))
    }

    /// Whether the live value differs from a fresh install (offers the reset).
    /// Settings without a meaningful default never report.
    pub(crate) fn is_modified(&self, app: &App, defaults: &Settings) -> bool {
        match &self.control {
            Control::Toggle {
                get,
                default: Some(d),
                ..
            } => get(app) != d(defaults),
            Control::Slider(s) => s
                .default
                .is_some_and(|d| ((s.get)(app) - d(defaults)).abs() > s.step * 0.5),
            Control::Segmented {
                get,
                default: Some(d),
                ..
            } => get(app) != d(defaults),
            Control::Choice {
                current,
                default: Some(d),
                ..
            } => current(app) != d(defaults),
            _ => false,
        }
    }

    /// Restore the fresh-install value; `false` when there is none.
    pub(crate) fn reset(&self, app: &mut App) -> bool {
        let defaults = Settings::default();
        match &self.control {
            Control::Toggle {
                set,
                default: Some(d),
                ..
            } => set(app, d(&defaults)),
            Control::Slider(s) => match s.default {
                Some(d) => (s.set)(app, d(&defaults)),
                None => return false,
            },
            Control::Segmented {
                set,
                default: Some(d),
                ..
            } => set(app, d(&defaults)),
            Control::Choice {
                pick,
                default: Some(d),
                ..
            } => pick(app, &d(&defaults)),
            _ => return false,
        }
        true
    }
}

/// Short current-value text ("On", "45%", "Atlas Ember") for list badges.
pub(crate) fn value_label(
    def: &SettingDef,
    app: &mut App,
    _cx: &gpui::App,
) -> Option<SharedString> {
    match &def.control {
        Control::Toggle { get, .. } => Some(t(if get(app) { "sp_on" } else { "sp_off" })),
        Control::Slider(slider) => Some(slider.unit.text((slider.get)(app)).into()),
        Control::Segmented { labels, get, .. } => labels().get(get(app)).cloned(),
        Control::Choice { label, .. } => Some(label(app)),
        Control::Info { value } => Some(value(app)),
        Control::Action { .. } | Control::Page | Control::Name | Control::Picture => None,
    }
}

pub(crate) fn find(id: &str) -> Option<&'static SettingDef> {
    SETTINGS.iter().find(|def| def.id == id)
}

/// State of the open sheet, dropped with it.
#[derive(Default)]
pub(crate) struct SettingsUi {
    host: Option<Entity<render::SettingsHost>>,
    /// The search field. It keeps the keyboard, so typing always searches.
    search: Option<(Entity<InputState>, Subscription)>,
    query: String,
    pub category: Category,
    /// Row the arrows reached; `None` while they still walk the list of pages.
    pub selected: Option<&'static str>,
    /// Ids of the rows drawn last, top to bottom.
    pub rows: Vec<&'static str>,
    /// Scroll what the keyboard is on into view, once.
    reveal: bool,
    /// Go to this setting on the next render.
    pub focus_id: Option<&'static str>,
    pub drill: Option<Drill>,
    /// Counts the sub-pages entered and left, so each comes with its own slide.
    visit: usize,
    back: bool,
    /// Slider being dragged and, for non-live sliders, its pending value.
    drag: Option<(&'static str, Option<f32>)>,
    /// Value to restore for previews without their own slot (language, font family).
    preview_before: Option<String>,
    /// The colour being mixed by hand, even if it equals one of the presets.
    pub mixing: Option<ColorTarget>,
    pub color: Option<ColorField>,
    /// The field with the name of the profile, and what was typed there but not kept yet.
    name: Option<(Entity<InputState>, Subscription)>,
    typed_name: Option<String>,
    /// Which button the arrows reached on a line of several.
    button: usize,
    scroll: ScrollHandle,
    pub page_scroll: ScrollHandle,
    list_scroll: gpui::UniformListScrollHandle,
}

impl SettingsUi {
    pub(crate) fn name_input(&self) -> Option<&Entity<InputState>> {
        self.name.as_ref().map(|(input, _)| input)
    }
}

/// An open pop-up list, or the sub-page that slid in.
pub(crate) struct Drill {
    pub setting: &'static str,
    /// Its own search field, when it is long enough to need one.
    pub input: Option<Entity<InputState>>,
    _typed: Option<Subscription>,
    /// What it offers, gathered once when it opens.
    options: Vec<ChoiceOption>,
    commands: Vec<ShortcutCommand>,
    /// Indices of the options or commands that match the search, in order.
    shown: Vec<usize>,
    /// Index into `shown`.
    selected: usize,
    /// Option shown live right now, so previews only run on change.
    previewed: Option<SharedString>,
    /// Waits for the highlight to settle before previewing.
    preview: Option<Task<()>>,
}

impl Drill {
    fn is_page(&self) -> bool {
        find(self.setting).is_some_and(SettingDef::opens_page)
    }

    fn option(&self, index: usize) -> Option<&ChoiceOption> {
        self.options.get(*self.shown.get(index)?)
    }
}

/// UI languages with a locale file, shown in their own name.
pub(crate) const LANGUAGES: &[(&str, &str)] = &[
    ("en", "English"),
    ("es", "Español"),
    ("de", "Deutsch"),
    ("fr", "Français"),
    ("it", "Italiano"),
    ("pt-BR", "Português (Brasil)"),
    ("nl", "Nederlands"),
    ("pl", "Polski"),
    ("sv", "Svenska"),
    ("tr", "Türkçe"),
    ("ru", "Русский"),
    ("uk", "Українська"),
    ("vi", "Tiếng Việt"),
    ("ja", "日本語"),
    ("ko", "한국어"),
    ("zh-CN", "简体中文"),
    ("zh-TW", "繁體中文"),
];

/// Where a colour is among the `first` ones, the hues and, last, one's own.
fn color_index(code: Option<&str>, first: &[Option<&str>]) -> usize {
    let own = first.iter().position(|value| *value == code);
    let hue = || {
        let code = code?;
        let mut hues = HUES.iter();
        hues.position(|(hue, _)| code.eq_ignore_ascii_case(&format!("#{hue:06X}")))
    };
    own.or_else(|| Some(first.len() + hue()?))
        .unwrap_or(first.len() + HUES.len())
}

/// The other way: the code of the colour at `index`. `None` for the mixer.
fn color_at(index: usize, first: &[Option<&str>]) -> Option<Option<String>> {
    if let Some(own) = first.get(index) {
        return Some(own.map(str::to_owned));
    }
    let (hue, _) = HUES.get(index - first.len())?;
    Some(Some(format!("#{hue:06X}")))
}

/// The names of the colours, in the same order.
fn color_labels(first: &[&'static str]) -> Vec<SharedString> {
    let hues = HUES.iter().map(|(_, key)| *key);
    let all = first.iter().copied().chain(hues);
    all.chain(["sp_accent_custom"]).map(t).collect()
}

const ACCENTS: [Option<&str>; 1] = [None];
const ICON_COLORS: [Option<&str>; 2] = [None, Some(app_icon::ACCENT)];

fn accent_index(app: &App) -> usize {
    match app.settings_ui.mixing {
        Some(ColorTarget::Accent) => ACCENTS.len() + HUES.len(),
        _ => color_index(app.state.settings.accent_override.as_deref(), &ACCENTS),
    }
}

fn icon_color_index(app: &App) -> usize {
    match app.settings_ui.mixing {
        Some(ColorTarget::Icon) => ICON_COLORS.len() + HUES.len(),
        _ => color_index(app.state.settings.app_icon_color.as_deref(), &ICON_COLORS),
    }
}

/// In the order of the switcher over the files.
const VIEW_MODES: [(ViewMode, &str); 5] = [
    (ViewMode::Grid, "settings_view_grid_btn"),
    (ViewMode::Details, "settings_view_details_btn"),
    (ViewMode::Miller, "settings_view_miller_btn"),
    (ViewMode::List, "settings_view_list_btn"),
    (ViewMode::Tree, "settings_view_tree_btn"),
];

const VIEW_ICONS: [AtlasIcon; 5] = [
    AtlasIcon::Grid,
    AtlasIcon::Details,
    AtlasIcon::Columns,
    AtlasIcon::List,
    AtlasIcon::TreeStructure,
];

/// Index of `value` in a table of choices; the first one when it is not there.
fn position<T: PartialEq>(table: &[(T, &str)], value: &T) -> usize {
    table.iter().position(|(v, _)| v == value).unwrap_or(0)
}

const ICON_STYLES: [(IconStyle, &str, &str); 3] = [
    (IconStyle::Auto, "auto", "settings_icon_style_auto"),
    (IconStyle::Windows, "windows", "settings_icon_style_windows"),
    (IconStyle::Theme, "theme", "settings_icon_style_theme"),
];

fn icon_style_id(style: IconStyle) -> &'static str {
    ICON_STYLES
        .iter()
        .find(|(s, ..)| *s == style)
        .map_or("auto", |(_, id, _)| id)
}

fn icon_style_from_id(id: &str) -> Option<IconStyle> {
    ICON_STYLES
        .iter()
        .find(|(_, sid, _)| *sid == id)
        .map(|(s, ..)| *s)
}

/// Downloadable icon themes: (`icon-manager` command, label, install-dir slug).
const ICON_THEME_SOURCES: [(&str, &str, &str); 3] = [
    (
        "icon-manager.download-material",
        "Material",
        "PKief_material-icon-theme",
    ),
    (
        "icon-manager.download-catppuccin",
        "Catppuccin",
        "catppuccin_catppuccin-vsc-icons",
    ),
    ("icon-manager.download-flow", "Flow", "thang-nm_flow-icons"),
];

const VARIANT_PREFIX: &str = "variant:";

fn icon_data_dir() -> std::path::PathBuf {
    atlas_core::util::config::data_dir()
        .join("extensions")
        .join("icon-manager")
}

/// Installed icon-theme variants + the active one, scanned from disk when Settings
/// opens or a download finishes.
#[derive(Default, Clone)]
struct IconInventory {
    variants: Vec<atlas_core::ext::runner::InstalledIconVariant>,
    active: Option<(String, String)>,
}

static ICON_INVENTORY: LazyLock<std::sync::Mutex<IconInventory>> = LazyLock::new(Default::default);

pub(crate) fn refresh_icon_inventory() {
    let dir = icon_data_dir();
    let inventory = IconInventory {
        variants: atlas_core::ext::runner::installed_icon_variants(&dir),
        active: atlas_core::ext::runner::active_icon_variant(&dir),
    };
    *ICON_INVENTORY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = inventory;
}

fn icon_inventory() -> IconInventory {
    ICON_INVENTORY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

fn variant_id(variant: &atlas_core::ext::runner::InstalledIconVariant) -> String {
    format!(
        "{VARIANT_PREFIX}{}|{}",
        variant.slug, variant.theme_rel_path
    )
}

/// "Catppuccin · Mocha", or just the theme name when it has one variant.
fn variant_label(variant: &atlas_core::ext::runner::InstalledIconVariant) -> String {
    let name = ICON_THEME_SOURCES
        .iter()
        .find(|(_, _, slug)| *slug == variant.slug)
        .map_or(variant.pkg_name.as_str(), |(_, label, _)| label);
    if variant.siblings > 1 {
        // "Flow Dim" → "Flow · Dim", not "Flow · Flow Dim".
        let label = variant.label.as_str();
        let short = label
            .get(..name.len())
            .filter(|head| head.eq_ignore_ascii_case(name))
            .map_or(label, |_| {
                label[name.len()..].trim_start_matches([' ', '-', ':'])
            })
            .trim();
        format!("{name} · {}", if short.is_empty() { label } else { short })
    } else {
        name.to_string()
    }
}

/// Picker id of the variant the live icon index uses, if any.
fn active_variant_id(app: &App, inventory: &IconInventory) -> Option<String> {
    let index = app.icon_theme.as_ref()?;
    let path = index
        .default_file
        .as_ref()
        .or(index.default_folder.as_ref())?
        .to_string_lossy();
    let (slug, rel) = inventory.active.as_ref()?;
    path.contains(slug.as_str())
        .then(|| format!("{VARIANT_PREFIX}{slug}|{rel}"))
}

const CHAR_ACTIONS: [(CharacterKeyAction, &str); 3] = [
    (CharacterKeyAction::TypeInFilter, "sp_type_filter"),
    (CharacterKeyAction::SelectTypedItem, "sp_type_select"),
    (CharacterKeyAction::TriggerHotkey, "sp_type_hotkey"),
];

/// Fonts offered first in the family picker.
const RECOMMENDED_FONTS: [&str; 3] = ["Geist", "Segoe UI Variable", ".SystemUIFont"];

/// Default sort choices (#88): keep the previous folder's order, or a fixed one.
/// Dates and sizes start newest/largest first, as `SortBy` does.
const DEFAULT_SORTS: [(&str, Option<(SortColumn, SortDir)>); 5] = [
    ("sp_sort_keep", None),
    ("column_name", Some((SortColumn::Name, SortDir::Asc))),
    (
        "sp_sort_modified",
        Some((SortColumn::Modified, SortDir::Desc)),
    ),
    ("column_size", Some((SortColumn::Size, SortDir::Desc))),
    ("column_type", Some((SortColumn::Extension, SortDir::Asc))),
];

fn sort_id(settings: &Settings) -> &'static str {
    DEFAULT_SORTS
        .iter()
        .find(|(_, sort)| *sort == settings.default_sort)
        .map_or(DEFAULT_SORTS[0].0, |(key, _)| key)
}

/// Resize presets offered for the Actions ring (px, longest edge).
const RING_EDGES: [u32; 5] = [800, 1280, 1920, 2560, 3840];
/// JPEG quality presets for the Compress action.
const RING_QUALITIES: [(u8, &str); 3] = [
    (90, "sp_ring_quality_high"),
    (80, "sp_ring_quality_medium"),
    (60, "sp_ring_quality_low"),
];

fn t(key: &str) -> SharedString {
    rust_i18n::t!(key).to_string().into()
}

/// Printed text as a keyboard types it: a straight apostrophe, neither capitals nor accents.
fn as_typed(text: &str) -> String {
    atlas_model::file_entry::plain(&text.replace('’', "'"))
}

fn open_url(url: &'static str) {
    if url == crate::ui::overlays::legal::NOTICES_URL {
        crate::ui::overlays::legal::open_notices();
    } else {
        let _ = open::that(url);
    }
}

/// The name of a theme as it is shown: "Atlas" goes without saying.
pub(crate) fn theme_label(name: &str) -> SharedString {
    let name = name.strip_prefix("Atlas ").unwrap_or(name);
    let words = name.split(' ').enumerate().map(|word| match word {
        (0, "Day") => t("theme_day"),
        (0, "Night") => t("theme_night"),
        (0, "Light") => t("sp_appearance_light"),
        (0, "Dark") => t("sp_appearance_dark"),
        (_, "Light") => t("theme_light"),
        (_, "Dark") => t("theme_dark"),
        (_, word) => word.to_owned().into(),
    });
    words.collect::<Vec<_>>().join(" ").into()
}

/// What the interface speaks once no list is being browsed.
fn current_language(app: &App) -> String {
    app.previewing("language")
        .or_else(|| app.state.settings.language.clone())
        .unwrap_or_else(|| rust_i18n::locale().to_string())
}

fn current_font(app: &App) -> String {
    app.previewing("font-family")
        .unwrap_or_else(|| app.state.settings.font_family.clone())
}

fn font_label(name: &str) -> SharedString {
    match name {
        ".SystemUIFont" => t("sp_font_system"),
        name => name.to_owned().into(),
    }
}

/// The theme in use, or the one to go back to while another is being previewed.
fn committed_theme(app: &App) -> &str {
    app.theme_preview_before
        .as_deref()
        .unwrap_or(&app.state.profiles.active().theme)
}

macro_rules! link {
    ($group:literal, $id:literal, $icon:expr, $title:literal, $desc:expr, $kw:literal, $url:expr) => {
        SettingDef {
            id: $id,
            category: Category::About,
            group: $group,
            icon: $icon,
            title: $title,
            desc: $desc,
            keywords: $kw,
            control: Control::Action {
                run: |_| open_url($url),
                external: true,
            },
        }
    };
}

macro_rules! ring_action {
    ($action:literal, $id:literal, $icon:expr, $title:literal) => {
        SettingDef {
            id: $id,
            category: Category::Files,
            group: "sp_group_ring_actions",
            icon: $icon,
            title: $title,
            desc: None,
            keywords: "ring anillo actions acciones show mostrar hide ocultar afficher masquer",
            control: Control::Toggle {
                get: |app| app.state.settings.ring.shows($action),
                set: |app, on| app.state.settings.ring.set_shown($action, on),
                default: Some(|s| s.ring.shows($action)),
            },
        }
    };
}

pub(crate) static SETTINGS: LazyLock<Vec<SettingDef>> = LazyLock::new(|| {
    let list = vec![
        // ── Profile ───────────────────────────────────────────────────────────────
        SettingDef {
            id: "profile-name",
            category: Category::Profile,
            group: "",
            icon: AtlasIcon::UserSwitch,
            title: "sp_profile_name",
            desc: None,
            keywords: "profile perfil profil name nombre nom rename renombrar renommer account cuenta compte",
            control: Control::Name,
        },
        SettingDef {
            id: "profile-picture",
            category: Category::Profile,
            group: "",
            icon: AtlasIcon::Image,
            title: "sp_profile_picture",
            desc: None,
            keywords: "profile perfil profil picture photo foto image imagen avatar portrait retrato face account cuenta compte",
            control: Control::Picture,
        },
        SettingDef {
            id: "profile-color",
            category: Category::Profile,
            group: "",
            icon: AtlasIcon::Palette,
            title: "sp_profile_color",
            desc: None,
            keywords: "profile perfil profil color colour couleur avatar",
            control: Control::Segmented {
                look: Look::Colors,
                labels: || HUES.iter().map(|(_, key)| t(key)).collect(),
                icons: &[],
                get: |app| {
                    let color = app.state.profiles.active().scoped::<ProfileColorFeature>();
                    let mut hues = HUES.iter();
                    // None until one is chosen: the avatar has the accent.
                    hues.position(|(hue, _)| Some(*hue) == color).unwrap_or(HUES.len())
                },
                set: |app, idx| {
                    if let Some((hue, _)) = HUES.get(idx) {
                        app.set_profile_color(*hue);
                    }
                },
                default: None,
            },
        },
        // ── General ───────────────────────────────────────────────────────────────
        SettingDef {
            id: "language",
            category: Category::General,
            group: "",
            icon: AtlasIcon::Translate,
            title: "settings_language",
            desc: None,
            keywords: "idioma language langue sprache locale english español anglais francais traduction",
            control: Control::Choice {
                options: |_, _| {
                    LANGUAGES
                        .iter()
                        .map(|(code, name)| ChoiceOption::new(*code, *name))
                        .collect()
                },
                label: |app| {
                    let code = current_language(app);
                    LANGUAGES
                        .iter()
                        .find(|(id, _)| *id == code)
                        .map_or(code.into(), |(_, name)| (*name).into())
                },
                current: |app| current_language(app).into(),
                pick: |app, code| {
                    app.settings_ui.preview_before = None;
                    app.state.settings.language = Some(code.to_string());
                    crate::set_language(code);
                },
                preview: Some(|app, code| match code {
                    Some(code) => {
                        if app.settings_ui.preview_before.is_none() {
                            app.settings_ui.preview_before = Some(rust_i18n::locale().to_string());
                        }
                        crate::set_language(code);
                    }
                    None => {
                        if let Some(before) = app.settings_ui.preview_before.take() {
                            crate::set_language(&before);
                        }
                    }
                }),
                default: None,
            },
        },
        #[cfg(target_os = "linux")]
        SettingDef {
            id: "default-file-manager",
            category: Category::General,
            group: "",
            icon: AtlasIcon::Folder,
            title: "settings_default_fm",
            desc: Some("sp_default_fm_desc"),
            keywords: "default file manager folders open predeterminado nautilus dolphin xdg mime defaut gestionnaire fichiers ouvrir dossiers",
            control: Control::Toggle {
                get: |app| app.win_e_enabled,
                set: |app, on| {
                    if app.win_e_enabled == on {
                        return;
                    }
                    match atlas_core::fs::default_file_manager::set_default(on) {
                        Ok(()) => app.win_e_enabled = on,
                        Err(error) => app.toast_error(
                            rust_i18n::t!("settings_default_fm_error", error = error.to_string())
                                .into_owned(),
                        ),
                    }
                },
                default: None,
            },
        },
        SettingDef {
            id: "autosave-session",
            category: Category::General,
            group: "",
            icon: AtlasIcon::ClockCounterClockwise,
            title: "settings_autosave_session",
            desc: Some("sp_autosave_desc"),
            keywords: "autosave session sesion restaurar restore tabs pestañas demarrage lancement rouvrir onglets",
            control: Control::Toggle {
                get: |app| app.state.settings.autosave_session,
                set: |app, on| app.state.settings.autosave_session = on,
                default: Some(|s| s.autosave_session),
            },
        },
        #[cfg(windows)]
        SettingDef {
            id: "default-folder-handler",
            category: Category::General,
            group: "sp_group_windows",
            icon: AtlasIcon::Folder,
            title: "settings_default_folder_handler",
            desc: Some("sp_default_folder_handler_desc"),
            keywords: "default file manager folders open predeterminado carpetas explorer explorador windows defaut gestionnaire fichiers explorateur ouvrir dossiers",
            control: Control::Toggle {
                get: |app| app.default_folder_enabled,
                set: |app, on| {
                    if app.default_folder_enabled == on {
                        return;
                    }
                    match atlas_win_space::integration::set_default_folder_handler_enabled(
                        on,
                    ) {
                        Ok(()) => app.default_folder_enabled = on,
                        Err(error) => app.toast_error(
                            rust_i18n::t!(
                                "settings_default_folder_handler_error",
                                error = error.to_string()
                            )
                            .into_owned(),
                        ),
                    }
                },
                default: None,
            },
        },
        #[cfg(windows)]
        SettingDef {
            id: "folder-menu",
            category: Category::General,
            group: "sp_group_windows",
            icon: AtlasIcon::CursorClick,
            title: "setup_folder_menu",
            desc: Some("setup_folder_menu_text"),
            keywords: "right click context menu folder open with clic derecho menu contextual carpeta abrir con clic droit dossier ouvrir avec",
            control: Control::Toggle {
                get: |app| app.folder_menu_enabled,
                set: |app, on| {
                    if app.folder_menu_enabled == on {
                        return;
                    }
                    let text = t("setup_folder_menu_entry");
                    let icon = app_icon::last_worn();
                    let entry = on.then_some((text.as_ref(), icon.as_deref()));
                    match atlas_win_space::install::set_folder_menu(entry) {
                        Ok(()) => app.folder_menu_enabled = on,
                        Err(error) => app.toast_error(
                            rust_i18n::t!("settings_folder_menu_error", error = error.to_string())
                                .into_owned(),
                        ),
                    }
                },
                default: None,
            },
        },
        #[cfg(windows)]
        SettingDef {
            id: "win-e",
            category: Category::General,
            group: "sp_group_windows",
            icon: AtlasIcon::Keyboard,
            title: "settings_win_e",
            desc: Some("sp_win_e_desc"),
            keywords: "win+e explorer explorador default predeterminado windows file manager explorateur defaut raccourci",
            control: Control::Toggle {
                get: |app| app.win_e_enabled,
                set: |app, on| {
                    if app.win_e_enabled == on {
                        return;
                    }
                    match atlas_win_space::integration::set_win_e_enabled(on) {
                        Ok(()) => app.win_e_enabled = on,
                        Err(error) => app.toast_error(
                            rust_i18n::t!("settings_win_e_error", error = error.to_string())
                                .into_owned(),
                        ),
                    }
                },
                default: None,
            },
        },
        #[cfg(windows)]
        SettingDef {
            id: "system-tray",
            category: Category::General,
            group: "sp_group_windows",
            icon: AtlasIcon::AppWindow,
            title: "settings_system_tray",
            desc: Some("sp_system_tray_desc"),
            keywords: "tray notification area background close taskbar bandeja sistema segundo plano barra tareas cerrar zone notification arriere-plan fermer barre taches",
            control: Control::Toggle {
                get: |app| app.state.settings.run_in_system_tray,
                set: |app, on| {
                    app.state.settings.run_in_system_tray = on;
                    atlas_win_space::tray::set_enabled(on);
                },
                default: Some(|s| s.run_in_system_tray),
            },
        },
        SettingDef {
            id: "shortcuts",
            category: Category::General,
            group: "sp_group_keyboard",
            icon: AtlasIcon::Command,
            title: "sp_shortcuts",
            desc: None,
            keywords: "shortcuts atajos keybindings teclas hotkeys remap reasignar combinacion raccourcis clavier touches",
            control: Control::Page,
        },
        SettingDef {
            id: "character-keys",
            category: Category::General,
            group: "sp_group_keyboard",
            icon: AtlasIcon::Keyboard,
            title: "settings_character_keys",
            desc: None,
            keywords: "typing teclear type escribir filter filtro select seleccionar hotkey saisie frappe taper filtrer selectionner",
            control: Control::Segmented {
                look: Look::Bar,
                labels: || CHAR_ACTIONS.iter().map(|(_, key)| t(key)).collect(),
                icons: &[],
                get: |app| position(&CHAR_ACTIONS, &app.state.settings.character_key_action),
                set: |app, idx| {
                    if let Some((action, _)) = CHAR_ACTIONS.get(idx) {
                        app.state.settings.character_key_action = *action;
                        app.typed_selection = None;
                    }
                },
                default: Some(|s| position(&CHAR_ACTIONS, &s.character_key_action)),
            },
        },
        SettingDef {
            id: "vim-mode",
            category: Category::General,
            group: "sp_group_keyboard",
            icon: AtlasIcon::TerminalWindow,
            title: "sp_vim",
            desc: Some("sp_vim_desc"),
            keywords: "vim hjkl keys teclas navigation navegacion touches clavier",
            control: Control::Toggle {
                get: |app| app.state.settings.vim_mode,
                set: |app, on| {
                    if app.state.settings.vim_mode != on {
                        app.process_actions([Action::ToggleVimMode]);
                    }
                },
                default: Some(|s| s.vim_mode),
            },
        },
        // ── Appearance ────────────────────────────────────────────────────────────
        SettingDef {
            id: "appearance",
            category: Category::Appearance,
            group: "",
            icon: AtlasIcon::Palette,
            title: "sp_cat_appearance",
            desc: None,
            keywords: "appearance apariencia dark light oscuro claro sombre clair auto system mode apparence fonce nuit jour",
            control: Control::Segmented {
                look: Look::Windows,
                labels: || LOOKS.iter().map(|(_, key)| t(key)).collect(),
                icons: &[],
                // A theme without a counterpart has one look: none of the three applies.
                get: |app| match app.theme_has_one_look() {
                    true => LOOKS.len(),
                    false => position(&LOOKS, &app.state.settings.appearance),
                },
                set: |app, idx| {
                    if let Some((appearance, _)) = LOOKS.get(idx) {
                        app.set_appearance(*appearance);
                    }
                },
                default: None,
            },
        },
        SettingDef {
            id: "accent",
            category: Category::Appearance,
            group: "",
            icon: AtlasIcon::Drop,
            title: "sp_accent",
            desc: None,
            keywords: "accent color colour couleur color acento highlight tint teinte surbrillance",
            control: Control::Segmented {
                look: Look::Colors,
                labels: || color_labels(&["sp_accent_theme"]),
                icons: &[],
                get: accent_index,
                set: |app, idx| {
                    app.mix_or_paint(ColorTarget::Accent, color_at(idx, &ACCENTS));
                },
                default: None,
            },
        },
        SettingDef {
            id: "theme",
            category: Category::Appearance,
            group: "themes",
            icon: AtlasIcon::Palette,
            title: "settings_theme_preset",
            desc: None,
            keywords: "theme tema color colores dark light oscuro claro glass couleurs fonce sombre clair verre",
            control: Control::Choice {
                options: |_, cx| {
                    let mut options: Vec<ChoiceOption> = gpui_component::ThemeRegistry::global(cx)
                        .themes()
                        .iter()
                        .filter(|(name, _)| crate::app::theme::theme_is_available(name))
                        .map(|(name, config)| ChoiceOption {
                            window: Some(render::WindowColors::of(config)),
                            ..ChoiceOption::new(name.clone(), theme_label(name))
                        })
                        .collect();
                    // Light ones first, and the default pair ahead of the others.
                    options.sort_by_cached_key(|o| {
                        let dark = o.window.is_some_and(|colors| colors.dark);
                        (dark, !crate::app::theme::is_default_pair(&o.id), o.label.clone())
                    });
                    options
                },
                label: |app| theme_label(committed_theme(app)),
                current: |app| committed_theme(app).to_owned().into(),
                pick: |app, name| app.set_theme(name.to_string()),
                preview: Some(|app, name| match name {
                    Some(name) => app.preview_theme(name.to_string()),
                    None => app.restore_theme_preview(),
                }),
                default: Some(|_| DEFAULT_THEME.into()),
            },
        },
        SettingDef {
            id: "theme-editor",
            category: Category::Appearance,
            group: "themes",
            icon: AtlasIcon::PencilSimple,
            title: "sp_theme_edit",
            desc: None,
            keywords: "theme editor fork duplicate duplicar personalizar custom colores modifier personnaliser dupliquer couleurs",
            control: Control::Page,
        },
        SettingDef {
            id: "themes-folder",
            category: Category::Appearance,
            group: "themes",
            icon: AtlasIcon::FolderOpen,
            title: "sp_themes_folder",
            desc: Some("sp_themes_folder_desc"),
            keywords: "themes folder carpeta temas import importar json dossier importer",
            control: Control::Action {
                // Opens behind the panel; Settings stays where the user is.
                run: |app| {
                    let path = atlas_core::util::config::themes_dir();
                    let pane = app.state.focused_tile;
                    app.process_actions([Action::NewTabWithPath { pane, path }]);
                    app.toast_info(t("sp_themes_folder_opened").to_string());
                },
                external: false,
            },
        },
        SettingDef {
            id: "app-icon",
            category: Category::Appearance,
            group: "app-icon",
            icon: AtlasIcon::AppWindow,
            title: "sp_app_icon",
            desc: None,
            keywords: "icon logo icono icone taskbar barra tareas barre taches desktop escritorio bureau folder carpeta dossier",
            control: Control::Segmented {
                look: Look::Icons,
                labels: || app_icon::ICONS.iter().map(|icon| t(icon.label)).collect(),
                icons: &[],
                get: |app| app_icon::position(&app.state.settings.app_icon),
                set: |app, idx| {
                    if let Some(icon) = app_icon::ICONS.get(idx) {
                        app.state.settings.app_icon = icon.id.into();
                        // The icon is put on with the theme, whose accent it may follow.
                        app.theme_dirty = true;
                    }
                },
                default: Some(|s| app_icon::position(&s.app_icon)),
            },
        },
        SettingDef {
            id: "app-icon-color",
            category: Category::Appearance,
            group: "app-icon",
            icon: AtlasIcon::Drop,
            title: "sp_app_icon_color",
            desc: None,
            keywords: "icon logo icono icone color colour couleur yellow amarillo jaune folder carpeta dossier teinte",
            control: Control::Segmented {
                look: Look::Colors,
                labels: || color_labels(&["app_icon_natural", "app_icon_accent"]),
                icons: &[],
                get: icon_color_index,
                set: |app, idx| {
                    app.mix_or_paint(ColorTarget::Icon, color_at(idx, &ICON_COLORS));
                },
                default: Some(|_| 0),
            },
        },
        SettingDef {
            id: "font-family",
            category: Category::Appearance,
            group: "sp_group_text",
            icon: AtlasIcon::TextAa,
            title: "sp_font_family",
            desc: None,
            keywords: "font fuente tipografia typeface family familia letra police typographie caracteres ecriture",
            control: Control::Choice {
                options: |app, cx| {
                    let fonts = app
                        .settings_font_families
                        .get_or_insert_with(|| {
                            let mut names = cx.text_system().all_font_names();
                            names.sort_by_key(|name| name.to_lowercase());
                            names.dedup();
                            std::sync::Arc::new(names.into_iter().map(SharedString::from).collect())
                        })
                        .clone();
                    RECOMMENDED_FONTS
                        .iter()
                        .copied()
                        .map(SharedString::from)
                        .chain(
                            fonts
                                .iter()
                                .filter(|name| !RECOMMENDED_FONTS.contains(&name.as_ref()) && !name.starts_with('.'))
                                .cloned(),
                        )
                        .map(|name| ChoiceOption {
                            font: Some(name.clone()),
                            ..ChoiceOption::new(name.clone(), font_label(&name))
                        })
                        .collect()
                },
                label: |app| font_label(&current_font(app)),
                current: |app| current_font(app).into(),
                pick: |app, name| {
                    app.settings_ui.preview_before = None;
                    app.state.settings.font_family = name.to_string();
                },
                preview: Some(|app, name| match name {
                    Some(name) => {
                        if app.settings_ui.preview_before.is_none() {
                            app.settings_ui.preview_before = Some(app.state.settings.font_family.clone());
                        }
                        app.state.settings.font_family = name.to_string();
                    }
                    None => {
                        if let Some(before) = app.settings_ui.preview_before.take() {
                            app.state.settings.font_family = before;
                        }
                    }
                }),
                default: Some(|s| s.font_family.clone().into()),
            },
        },
        SettingDef {
            id: "zoom",
            category: Category::Appearance,
            group: "sp_group_text",
            icon: AtlasIcon::MagnifyingGlassPlus,
            title: "settings_zoom",
            desc: None,
            keywords: "zoom scale escala tamaño interfaz ui echelle agrandir reduire taille texte",
            control: Control::Slider(Slider {
                min: 0.5,
                max: 3.0,
                step: 0.1,
                unit: Unit::Percent,
                get: |app| app.state.settings.global_zoom,
                set: |app, value| {
                    app.state.settings.global_zoom = value;
                    app.theme_dirty = true;
                },
                default: Some(|s| s.global_zoom),
                live: false,
            }),
        },
        SettingDef {
            id: "glass-opacity",
            category: Category::Appearance,
            group: "sp_group_window",
            icon: AtlasIcon::Drop,
            title: "settings_glass_opacity",
            desc: Some("settings_glass_opacity_desc"),
            keywords: "glass cristal transparency transparencia opacity opacidad blur desenfoque transparence transparent opacite flou verre",
            control: Control::Slider(Slider {
                min: 0.2,
                max: 1.0,
                step: 0.05,
                unit: Unit::Percent,
                get: |app| app.state.settings.glass_opacity,
                set: |app, value| {
                    app.state.settings.glass_opacity = value;
                    app.theme_dirty = true;
                },
                default: Some(|s| s.glass_opacity),
                live: true,
            }),
        },
        SettingDef {
            id: "animations",
            category: Category::Appearance,
            group: "sp_group_window",
            icon: AtlasIcon::Sparkle,
            title: "sp_animations",
            desc: None,
            keywords: "animations animaciones motion movimiento disable desactivar reduce mouvement desactiver reduire",
            control: Control::Toggle {
                get: |app| !app.state.settings.disable_animations,
                set: |app, on| app.state.settings.disable_animations = !on,
                default: Some(|s| !s.disable_animations),
            },
        },
        SettingDef {
            id: "icon-style",
            category: Category::Appearance,
            group: "sp_group_icons",
            icon: AtlasIcon::File,
            title: "settings_icon_style",
            desc: None,
            keywords: "icons iconos file archivo windows theme tema estilo download descargar material catppuccin flow icones fichiers telecharger",
            // One picker for every icon source: the built-in styles plus the
            // downloadable themes (picking a missing one downloads + activates it).
            control: Control::Choice {
                options: |app, _| {
                    let inventory = icon_inventory();
                    let active = active_variant_id(app, &inventory);
                    let style = app.icon_style_preview_before.unwrap_or(app.state.settings.icon_style);
                    let mut options: Vec<ChoiceOption> = ICON_STYLES
                        .iter()
                        .filter(|(s, ..)| *s != IconStyle::Theme || (style == IconStyle::Theme && active.is_none()))
                        .map(|(_, id, key)| ChoiceOption::new(*id, t(key)))
                        .collect();
                    // Installed themes, one entry per variant (Catppuccin Mocha, Latte…).
                    options.extend(inventory.variants.iter().map(|variant| {
                        ChoiceOption::new(variant_id(variant), variant_label(variant))
                    }));
                    // Known themes not downloaded yet.
                    options.extend(
                        ICON_THEME_SOURCES
                            .iter()
                            .filter(|(_, _, slug)| !inventory.variants.iter().any(|v| v.slug == *slug))
                            .map(|(cmd, label, _)| {
                                let mut option = ChoiceOption::new(*cmd, *label);
                                option.detail = Some(t("sp_download"));
                                option
                            }),
                    );
                    options
                },
                label: |app| {
                    let inventory = icon_inventory();
                    let style = app.icon_style_preview_before.unwrap_or(app.state.settings.icon_style);
                    let active = active_variant_id(app, &inventory).filter(|_| style == IconStyle::Theme);
                    inventory
                        .variants
                        .iter()
                        .find(|variant| Some(variant_id(variant)) == active)
                        .map_or_else(
                            || t(ICON_STYLES.iter().find(|(s, ..)| *s == style).map_or("", |(.., key)| *key)),
                            |variant| variant_label(variant).into(),
                        )
                },
                current: |app| {
                    let style = app.icon_style_preview_before.unwrap_or(app.state.settings.icon_style);
                    match (style, active_variant_id(app, &icon_inventory())) {
                        (IconStyle::Theme, Some(id)) => id.into(),
                        (style, _) => icon_style_id(style).into(),
                    }
                },
                pick: |app, id| {
                    let active = active_variant_id(app, &icon_inventory());
                    let style = match icon_style_from_id(id) {
                        Some(style) => style,
                        None if active.as_deref() == Some(id) => IconStyle::Theme,
                        None => {
                            app.restore_icon_style_preview();
                            if let Some((slug, rel)) = id.strip_prefix(VARIANT_PREFIX).and_then(|v| v.split_once('|')) {
                                // Installed: switch variants in the background; the
                                // usual completion path persists + applies it.
                                ICON_INVENTORY.lock().unwrap_or_else(std::sync::PoisonError::into_inner).active =
                                    Some((slug.to_string(), rel.to_string()));
                                atlas_core::ext::runner::activate_icon_variant(
                                    &app.rt,
                                    app.tx.clone(),
                                    icon_data_dir(),
                                    slug.to_string(),
                                    rel.to_string(),
                                );
                            } else {
                                // Not installed: the download activates it on completion.
                                app.process_actions([Action::DownloadIconTheme(id.to_string())]);
                            }
                            return;
                        }
                    };
                    app.icon_style_preview_before = None;
                    if app.state.settings.icon_style != style {
                        app.state.settings.icon_style = style;
                        app.apply_profile_icons();
                        app.relist_panes(|_| true);
                    }
                },
                preview: Some(|app, id| {
                    let active = active_variant_id(app, &icon_inventory());
                    let style = id.and_then(|id| {
                        icon_style_from_id(id).or_else(|| (active.as_deref() == Some(id)).then_some(IconStyle::Theme))
                    });
                    match style {
                        Some(style) => app.preview_icon_style(style),
                        None => app.restore_icon_style_preview(),
                    }
                }),
                default: Some(|s| icon_style_id(s.icon_style).into()),
            },
        },
        #[cfg(windows)]
        SettingDef {
            id: "native-executable-icons",
            category: Category::Appearance,
            group: "sp_group_icons",
            icon: AtlasIcon::Sparkle,
            title: "settings_native_exec_icons",
            desc: None,
            keywords: "icons iconos exe lnk ico url msi native nativo windows mixed mixto theme tema icones natives programmes",
            control: Control::Toggle {
                get: |app| app.state.settings.native_executable_icons,
                set: |app, on| {
                    if app.state.settings.native_executable_icons != on {
                        app.state.settings.native_executable_icons = on;
                        app.relist_panes(|_| true);
                    }
                },
                default: Some(|s| s.native_executable_icons),
            },
        },
        // ── Files ─────────────────────────────────────────────────────────────────
        SettingDef {
            id: "default-view",
            category: Category::Files,
            group: "sp_group_display",
            icon: AtlasIcon::Details,
            title: "sp_default_view",
            desc: Some("sp_default_view_desc"),
            keywords: "view vista details detalles grid iconos list lista miller columnas tree arbol vue affichage presentation colonnes icones grille arborescence",
            control: Control::Segmented {
                look: Look::Bar,
                labels: || VIEW_MODES.iter().map(|(_, key)| t(key)).collect(),
                icons: &VIEW_ICONS,
                get: |app| position(&VIEW_MODES, &app.state.settings.view_mode),
                set: |app, idx| {
                    if let Some((mode, _)) = VIEW_MODES.get(idx) {
                        app.state.settings.view_mode = mode.clone();
                    }
                },
                default: Some(|s| position(&VIEW_MODES, &s.view_mode)),
            },
        },
        SettingDef {
            id: "default-sort",
            category: Category::Files,
            group: "sp_group_display",
            icon: AtlasIcon::SortAscending,
            title: "sp_default_sort",
            desc: None,
            keywords: "sort orden ordenar default defecto name nombre date fecha size tamaño type tipo tri trier ordre nom taille",
            control: Control::Choice {
                options: |_, _| {
                    DEFAULT_SORTS
                        .iter()
                        .map(|(key, _)| ChoiceOption::new(*key, t(key)))
                        .collect()
                },
                label: |app| t(sort_id(&app.state.settings)),
                current: |app| sort_id(&app.state.settings).into(),
                pick: |app, id| {
                    if let Some((_, sort)) = DEFAULT_SORTS.iter().find(|(key, _)| *key == id) {
                        app.state.settings.default_sort = sort.clone();
                    }
                },
                preview: None,
                default: Some(|s| sort_id(s).into()),
            },
        },
        SettingDef {
            id: "show-hidden",
            category: Category::Files,
            group: "sp_group_display",
            icon: AtlasIcon::Eye,
            title: "sp_show_hidden",
            desc: None,
            keywords: "hidden ocultos show mostrar dotfiles system sistema fichiers caches invisibles masques afficher",
            control: Control::Toggle {
                get: |app| app.state.settings.show_hidden,
                set: |app, on| {
                    if app.state.settings.show_hidden != on {
                        app.process_actions([Action::ToggleHidden]);
                    }
                },
                default: Some(|s| s.show_hidden),
            },
        },
        SettingDef {
            id: "show-folder-sizes",
            category: Category::Files,
            group: "sp_group_display",
            icon: AtlasIcon::Folder,
            title: "settings_show_folder_sizes",
            desc: Some("sp_show_folder_sizes_desc"),
            keywords: "folder size tamaño carpetas directories mft usn disk espacio bytes taille dossiers espace disque",
            control: Control::Toggle {
                get: |app| app.state.settings.show_folder_sizes,
                set: |app, on| {
                    if app.state.settings.show_folder_sizes != on {
                        app.state.settings.show_folder_sizes = on;
                        app.refresh_all_folder_sizes();
                    }
                },
                default: Some(|s| s.show_folder_sizes),
            },
        },
        SettingDef {
            id: "single-click-folders",
            category: Category::Files,
            group: "sp_group_navigation",
            icon: AtlasIcon::CursorClick,
            title: "sp_single_click",
            desc: Some("sp_single_click_desc"),
            keywords: "single click clic carpetas folders abrir open navigation simple clic ouvrir dossiers",
            control: Control::Toggle {
                get: |app| app.state.settings.single_click_folders_only,
                set: |app, on| {
                    app.state.settings.single_click_folders_only = on;
                    app.pending_folder_click = None;
                },
                default: Some(|s| s.single_click_folders_only),
            },
        },
        SettingDef {
            id: "filter-sticky",
            category: Category::Files,
            group: "sp_group_navigation",
            icon: AtlasIcon::Funnel,
            title: "settings_filter_sticky",
            desc: None,
            keywords: "filter filtro sticky persistente keep mantener filtre garder conserver",
            control: Control::Toggle {
                get: |app| app.state.settings.filter_sticky,
                set: |app, on| app.state.settings.filter_sticky = on,
                default: Some(|s| s.filter_sticky),
            },
        },
        SettingDef {
            id: "scroll-smoothness",
            category: Category::Files,
            group: "sp_group_scroll",
            icon: AtlasIcon::SlidersHorizontal,
            title: "settings_scroll_smoothness",
            desc: None,
            keywords: "smooth suave scroll desplazamiento suavidad inercia defilement fluide doux inertie",
            control: Control::Slider(Slider {
                min: 0.0,
                max: 1.0,
                step: 0.1,
                unit: Unit::Percent,
                get: |app| app.state.settings.scroll_smoothness,
                set: |app, value| app.state.settings.scroll_smoothness = value,
                default: Some(|s| s.scroll_smoothness),
                live: true,
            }),
        },
        SettingDef {
            id: "scroll-overscroll",
            category: Category::Files,
            group: "sp_group_scroll",
            icon: AtlasIcon::ArrowsVertical,
            title: "settings_scroll_beyond_last",
            desc: None,
            keywords: "overscroll beyond scroll margen ultimo last espacio defilement marge fin",
            control: Control::Slider(Slider {
                min: 0.0,
                max: 0.9,
                step: 0.1,
                unit: Unit::Percent,
                get: |app| app.state.settings.scroll_overscroll_fraction(),
                set: |app, value| app.state.settings.scroll_overscroll = value,
                default: Some(Settings::scroll_overscroll_fraction),
                live: true,
            }),
        },
        SettingDef {
            id: "ring-open",
            category: Category::Files,
            group: "sp_group_convert",
            icon: AtlasIcon::ArrowsLeftRight,
            title: "sp_ring_open",
            desc: None,
            keywords: "ring anillo convert convertir actions acciones radial menu wheel rueda convertir actions roue",
            control: Control::Segmented {
                look: Look::Bar,
                labels: || vec![t("sp_ring_convert"), t("sp_ring_actions")],
                icons: &[],
                get: |app| usize::from(app.state.settings.ring.open_actions),
                set: |app, idx| app.state.settings.ring.open_actions = idx == 1,
                default: Some(|s| usize::from(s.ring.open_actions)),
            },
        },
        SettingDef {
            id: "ring-resize-edge",
            category: Category::Files,
            group: "sp_group_convert",
            icon: AtlasIcon::Image,
            title: "sp_ring_resize_edge",
            desc: Some("sp_ring_resize_edge_desc"),
            keywords: "resize redimensionar tamaño size pixels px imagen image ring anillo redimensionner taille image",
            control: Control::Choice {
                options: |_, _| {
                    RING_EDGES
                        .iter()
                        .map(|edge| ChoiceOption::new(edge.to_string(), Unit::Px.text(*edge as f32)))
                        .collect()
                },
                label: |app| Unit::Px.text(app.state.settings.ring.resize_edge as f32).into(),
                current: |app| app.state.settings.ring.resize_edge.to_string().into(),
                pick: |app, edge| {
                    if let Ok(edge) = edge.parse() {
                        app.state.settings.ring.resize_edge = edge;
                    }
                },
                preview: None,
                default: Some(|s| s.ring.resize_edge.to_string().into()),
            },
        },
        SettingDef {
            id: "ring-quality",
            category: Category::Files,
            group: "sp_group_convert",
            icon: AtlasIcon::SlidersHorizontal,
            title: "sp_ring_quality",
            desc: None,
            keywords: "compress comprimir quality calidad jpeg jpg ring anillo compresser qualite",
            control: Control::Segmented {
                look: Look::Bar,
                labels: || RING_QUALITIES.iter().map(|(_, key)| t(key)).collect(),
                icons: &[],
                get: |app| position(&RING_QUALITIES, &app.state.settings.ring.compress_quality),
                set: |app, idx| {
                    if let Some((quality, _)) = RING_QUALITIES.get(idx) {
                        app.state.settings.ring.compress_quality = *quality;
                    }
                },
                default: Some(|s| position(&RING_QUALITIES, &s.ring.compress_quality)),
            },
        },
        ring_action!("resize", "ring-show-resize", AtlasIcon::Image, "sp_ring_show_resize"),
        ring_action!("rotate-right", "ring-show-rotate-right", AtlasIcon::ArrowClockwise, "sp_ring_show_rotate_right"),
        ring_action!("rotate-left", "ring-show-rotate-left", AtlasIcon::ArrowCounterClockwise, "sp_ring_show_rotate_left"),
        ring_action!("strip-metadata", "ring-show-strip-metadata", AtlasIcon::Tag, "sp_ring_show_strip"),
        ring_action!("compress", "ring-show-compress", AtlasIcon::TrayArrowDown, "sp_ring_show_compress"),
        ring_action!("compress-pdf", "ring-show-compress-pdf", AtlasIcon::File, "sp_ring_show_compress_pdf"),
        // ── Layout ────────────────────────────────────────────────────────────────
        SettingDef {
            id: "show-sidebar",
            category: Category::Layout,
            group: "sp_group_sidebar",
            icon: AtlasIcon::SidebarSimple,
            title: "sp_show_sidebar",
            desc: None,
            keywords: "sidebar barra lateral panel show mostrar barre laterale afficher masquer",
            control: Control::Toggle {
                // Not `sidebar_open()`: a narrow window sets the sidebar aside by itself.
                get: |app| {
                    app.state.settings.show_sidebar && !app.state.settings.sidebar_collapsed
                },
                set: |app, on| {
                    app.state.settings.show_sidebar = on;
                    app.state.settings.sidebar_collapsed = false;
                },
                default: Some(|s| s.show_sidebar),
            },
        },
        SettingDef {
            id: "sidebar-width",
            category: Category::Layout,
            group: "sp_group_sidebar",
            icon: AtlasIcon::ArrowsLeftRight,
            title: "sp_sidebar_width",
            desc: None,
            keywords: "sidebar width ancho barra lateral barre laterale largeur",
            control: Control::Slider(Slider {
                min: 180.0,
                max: 420.0,
                step: 10.0,
                unit: Unit::Px,
                get: |app| app.state.settings.sidebar_width,
                set: |app, value| app.state.settings.sidebar_width = value,
                default: Some(|s| s.sidebar_width),
                live: true,
            }),
        },
        SettingDef {
            id: "show-inspector",
            category: Category::Layout,
            group: "sp_group_preview",
            icon: AtlasIcon::SidebarSimpleRight,
            title: "settings_show_inspector",
            desc: None,
            keywords: "inspector preview vista previa panel show mostrar apercu volet afficher masquer",
            control: Control::Toggle {
                get: |app| app.state.settings.show_inspector,
                set: |app, on| app.state.settings.show_inspector = on,
                default: Some(|s| s.show_inspector),
            },
        },
        SettingDef {
            id: "inspector-width",
            category: Category::Layout,
            group: "sp_group_preview",
            icon: AtlasIcon::SplitVertical,
            title: "sp_inspector_width",
            desc: None,
            keywords: "inspector width ancho preview panel apercu volet largeur",
            control: Control::Slider(Slider {
                min: 180.0,
                max: 2000.0,
                step: 20.0,
                unit: Unit::Px,
                get: |app| app.state.settings.inspector_width,
                set: |app, value| app.state.settings.inspector_width = value,
                default: Some(|s| s.inspector_width),
                live: true,
            }),
        },
        SettingDef {
            id: "thumbnail-size",
            category: Category::Layout,
            group: "sp_group_icon_view",
            icon: AtlasIcon::Image,
            title: "sp_thumbnail_size",
            desc: Some("sp_thumbnail_size_desc"),
            keywords: "thumbnail thumb miniatura size tamaño grid iconos vignettes miniatures taille icones",
            control: Control::Slider(Slider {
                min: 64.0,
                max: 256.0,
                step: 16.0,
                unit: Unit::Px,
                get: |app| app.state.settings.thumbnail_size,
                set: |app, value| app.state.settings.thumbnail_size = value,
                default: Some(|s| s.thumbnail_size),
                live: true,
            }),
        },
        SettingDef {
            id: "grid-spacing",
            category: Category::Layout,
            group: "sp_group_icon_view",
            icon: AtlasIcon::Grid,
            title: "settings_grid_spacing",
            desc: None,
            keywords: "grid spacing espaciado gap cuadricula separacion espacement grille ecart icones",
            control: Control::Slider(Slider {
                min: 4.0,
                max: 48.0,
                step: 2.0,
                unit: Unit::Px,
                get: |app| app.state.settings.grid_spacing,
                set: |app, value| app.state.settings.grid_spacing = value,
                default: Some(|s| s.grid_spacing),
                live: true,
            }),
        },
        SettingDef {
            id: "titlebar",
            category: Category::Layout,
            group: "sp_group_window",
            icon: AtlasIcon::AppWindow,
            title: "settings_show_titlebar",
            desc: None,
            keywords: "titlebar title bar window barra ventana chrome barre titre fenetre",
            control: Control::Toggle {
                get: |app| app.state.settings.show_titlebar,
                set: |app, on| app.state.settings.show_titlebar = on,
                default: Some(|s| s.show_titlebar),
            },
        },
        SettingDef {
            id: "dim-inactive-panes",
            category: Category::Layout,
            group: "sp_group_window",
            icon: AtlasIcon::SplitHorizontal,
            title: "settings_dim_inactive_panes",
            desc: None,
            keywords: "dim inactive pane atenuar panel inactivo focus foco attenuer volet inactif",
            control: Control::Toggle {
                get: |app| app.state.settings.dim_inactive_panes,
                set: |app, on| app.state.settings.dim_inactive_panes = on,
                default: Some(|s| s.dim_inactive_panes),
            },
        },
        // ── Performance ───────────────────────────────────────────────────────────
        SettingDef {
            id: "eco-mode",
            category: Category::Performance,
            group: "sp_group_memory",
            icon: AtlasIcon::Leaf,
            title: "sp_eco",
            desc: Some("sp_eco_desc"),
            keywords: "eco ram memory memoria ahorro inactive inactivo memoire economie",
            control: Control::Toggle {
                get: |app| app.state.settings.eco_mode,
                set: |app, on| app.state.settings.eco_mode = on,
                default: Some(|s| s.eco_mode),
            },
        },
        SettingDef {
            id: "thumbnail-cache",
            category: Category::Performance,
            group: "sp_group_memory",
            icon: AtlasIcon::HardDrive,
            title: "sp_thumb_cache",
            desc: Some("sp_thumb_cache_desc"),
            keywords: "thumbnail cache cache miniaturas memoria memory gpu vignettes miniatures memoire",
            control: Control::Slider(Slider {
                min: 32.0,
                max: 1024.0,
                step: 32.0,
                unit: Unit::Mb,
                get: |app| app.state.settings.thumbnail_cache_mb as f32,
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // reason: snapped 32..=1024
                set: |app, value| app.state.settings.thumbnail_cache_mb = value.round() as usize,
                #[allow(clippy::cast_precision_loss)] // reason: small MB budget
                default: Some(|s| s.thumbnail_cache_mb as f32),
                live: true,
            }),
        },
        SettingDef {
            id: "goto-extended-index",
            category: Category::Performance,
            group: "sp_group_search",
            icon: AtlasIcon::Search,
            title: "sp_goto_index",
            desc: Some("sp_goto_index_desc"),
            keywords: "index indexar goto ir wsl drives discos search buscar indexer rechercher disques",
            control: Control::Toggle {
                get: App::goto_extended_index,
                set: |app, on| {
                    if app.goto_extended_index() != on {
                        app.set_goto_extended_index(on);
                    }
                },
                default: None,
            },
        },
        // ── About ───────────────────────────────────────────────────────────
        link!("sp_group_credits", "author", AtlasIcon::Sparkle, "sp_author", Some("sp_author_desc"), "nelwenn author autor auteur design credits creditos", "https://github.com/NelWenn"),
        link!("sp_group_credits", "origin", AtlasIcon::GitBranch, "sp_origin", Some("sp_origin_desc"), "neondeex original project proyecto projet origine github", "https://github.com/neondeex/atlas-filemanager"),
        SettingDef {
            id: "version",
            category: Category::About,
            group: "",
            icon: AtlasIcon::Info,
            title: "sp_version",
            desc: None,
            keywords: "about acerca version versión atlas a propos numero",
            control: Control::Info {
                value: |_| atlas_core::update::APP_VERSION.into(),
            },
        },
        SettingDef {
            id: "guide",
            category: Category::About,
            group: "",
            icon: AtlasIcon::Lifebuoy,
            title: "cmd_sys_guide_title",
            desc: None,
            keywords: "guide guia help ayuda tutorial aide tutoriel",
            control: Control::Action {
                run: |app| {
                    app.close_settings_state();
                    app.process_actions([Action::OpenGuide(0)]);
                },
                external: false,
            },
        },
        link!("", "changelog", AtlasIcon::Sparkle, "settings_changelog", None, "changelog novedades release notas", atlas_core::update::RELEASES_URL),
        link!("", "source", AtlasIcon::GitBranch, "sp_source", None, "source code codigo fuente github", atlas_core::update::SOURCE_URL),
        link!("", "report", AtlasIcon::Warning, "sp_report", Some("sp_report_desc"), "report problem bug crash support signaler probleme plantage reportar problema soporte", atlas_core::update::ISSUES_URL),
        link!("sp_group_origin", "website", AtlasIcon::GlobeSimple, "sp_website", None, "website web sitio", "https://atlasfm.modhyt.org/"),
        link!("sp_group_origin", "community", AtlasIcon::DiscordLogo, "sp_community", Some("sp_community_desc"), "discord community comunidad support soporte", "https://discord.gg/aeAvQ27bgG"),
        link!("sp_group_origin", "privacy", AtlasIcon::Lock, "sp_privacy", None, "privacy privacidad policy politica", "https://atlasfm.modhyt.org/privacy-policy"),
        link!("sp_group_origin", "terms", AtlasIcon::TextFile, "sp_terms", None, "terms terminos service servicio", "https://atlasfm.modhyt.org/terms-of-service"),
        link!("sp_group_components", "licenses", AtlasIcon::TextFile, "sp_licenses", None, "licenses licencias third party terceros notices", crate::ui::overlays::legal::NOTICES_URL),
        link!("sp_group_components", "winfsp", AtlasIcon::HardDrives, "sp_winfsp", Some("sp_winfsp_desc"), "winfsp file system proxy", "https://github.com/winfsp/winfsp"),
        link!("sp_group_components", "icons8", AtlasIcon::Image, "sp_icons8", Some("settings_icons_by"), "icons iconos icons8 credits creditos", "https://icons8.com"),
    ];
    // A packaged install is registered by its package, not by a switch.
    #[cfg(windows)]
    let list = list
        .into_iter()
        .filter(|def| {
            def.id != "default-folder-handler" || !atlas_win_space::integration::is_packaged()
        })
        .collect();
    list
});

impl App {
    /// Persist settings and snapshot the per-profile workspace knobs. The single
    /// write path for every settings mutation; the disk is reached off this thread.
    pub(crate) fn commit_settings(&mut self) {
        self.state.profiles.active_mut().workspace = self.state.settings.workspace();
        atlas_core::util::config::save_profiles(&self.state.profiles);
        atlas_core::util::config::save_settings(&self.state.settings);
    }

    /// Open the sheet on a page, on one of its settings if `focus_id` names it.
    pub(crate) fn open_settings(&mut self, category: Category, focus_id: Option<&'static str>) {
        self.settings_cancel_drill();
        self.settings_ui = SettingsUi {
            category,
            focus_id,
            ..SettingsUi::default()
        };
        self.state.overlay.show_settings = true;
    }

    /// Close the settings overlay without needing a window (actions, links).
    /// Cancels any open picker so its live preview is reverted.
    pub(crate) fn close_settings_state(&mut self) {
        self.settings_cancel_drill();
        self.cancel_command_shortcut_capture();
        self.keep_profile_name();
        self.commit_settings();
        self.state.overlay.show_settings = false;
        self.settings_ui = SettingsUi::default();
    }

    /// Revert the open picker's live preview and leave it.
    pub(crate) fn settings_cancel_drill(&mut self) {
        let Some(drill) = &self.settings_ui.drill else {
            return;
        };
        if let Some(Control::Choice {
            preview: Some(preview),
            ..
        }) = find(drill.setting).map(|d| &d.control)
        {
            preview(self, None);
        }
        self.settings_ui.drill = None;
    }

    /// What `setting` was before the open list began to preview other values.
    fn previewing(&self, setting: &str) -> Option<String> {
        let ui = &self.settings_ui;
        ui.preview_before
            .clone()
            .filter(|_| ui.drill.as_ref().is_some_and(|d| d.setting == setting))
    }

    /// The colour the mixer is for: the one asked for, else one that no dot shows.
    pub(crate) fn color_to_mix(&self) -> Option<ColorTarget> {
        let mixed = |target: &ColorTarget| match target {
            ColorTarget::Accent => accent_index(self) == ACCENTS.len() + HUES.len(),
            ColorTarget::Icon => {
                app_icon::takes_color(&self.state.settings.app_icon)
                    && icon_color_index(self) == ICON_COLORS.len() + HUES.len()
            }
            ColorTarget::Theme(_) => false,
        };
        let asked = self.settings_ui.mixing.into_iter();
        let mut targets = asked.chain([ColorTarget::Accent, ColorTarget::Icon]);
        targets.find(mixed)
    }

    /// Give that colour the value of a dot, or open the mixer on it for the last one.
    fn mix_or_paint(&mut self, target: ColorTarget, color: Option<Option<String>>) {
        let Some(color) = color else {
            self.settings_ui.mixing = Some(target);
            self.settings_ui.selected = target.setting();
            self.settings_ui.reveal = true;
            return;
        };
        if self.settings_ui.mixing == Some(target) {
            self.settings_ui.mixing = None;
        }
        match target {
            ColorTarget::Icon => self.state.settings.app_icon_color = color,
            _ => self.state.settings.accent_override = color,
        }
        self.theme_dirty = true;
    }

    /// Whether a setting has something to act on now.
    fn setting_applies(&self, def: &SettingDef) -> bool {
        match def.id {
            "app-icon-color" => app_icon::takes_color(&self.state.settings.app_icon),
            // A picture leaves nothing of the colour to be seen.
            "profile-color" => {
                let profile = self.state.profiles.active();
                profile.scoped::<ProfilePictureFeature>().is_none()
            }
            _ => true,
        }
    }

    /// Keep the name typed on the page of the profile.
    fn keep_profile_name(&mut self) {
        let typed = self.settings_ui.typed_name.take();
        let name = &self.state.profiles.active().name;
        if let Some(typed) = typed.filter(|typed| typed.trim() != name) {
            self.rename_active_profile(typed);
        }
    }

    /// The theme in use has no light or dark counterpart.
    fn theme_has_one_look(&self) -> bool {
        !has_two_looks(committed_theme(self))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_keys_resolve() {
        // rust-i18n's debug-build initialiser needs more than the 2 MB test stack.
        std::thread::Builder::new()
            .stack_size(64 * 1024 * 1024)
            .spawn(check_registry)
            .unwrap()
            .join()
            .unwrap();
    }

    fn check_registry() {
        let mut ids: Vec<_> = SETTINGS.iter().map(|d| d.id).collect();
        ids.sort_unstable();
        let before = ids.len();
        ids.dedup();
        assert_eq!(before, ids.len(), "duplicate setting id");
        // Looked up through `_rust_i18n_try_translate`, a missing key would fall back
        // to English and hide the hole.
        for locale in ["en", "fr"] {
            let known = |key: &str| {
                assert!(
                    crate::_rust_i18n_try_translate(locale, key).is_some(),
                    "{locale} lacks {key}"
                );
            };
            for def in SETTINGS.iter() {
                known(def.title);
                def.desc.map(known);
                if def.group.starts_with("sp_group_") {
                    known(def.group);
                }
            }
            let icons = app_icon::ICONS.iter().map(|icon| icon.label);
            for key in HUES.iter().map(|(_, key)| *key).chain(icons) {
                known(key);
            }
            for (key, _) in DEFAULT_SORTS {
                known(key);
            }
        }
        for category in Category::ALL {
            assert!(!category.title().starts_with("sp_"));
        }
        // What a French speaker types finds the setting, accents or not.
        for (query, id) in [
            ("transparence", "glass-opacity"),
            ("fichiers cachés", "show-hidden"),
            ("démarrage", "autosave-session"),
            ("vignettes", "thumbnail-size"),
            ("agrandir", "zoom"),
            ("foncé", "appearance"),
            ("icône", "app-icon"),
            ("app icon", "app-icon"),
            ("barre des tâches", "app-icon"),
            ("couleur icône", "app-icon-color"),
            ("photo", "profile-picture"),
            ("avatar", "profile-picture"),
            ("profile picture", "profile-picture"),
            ("renommer profil", "profile-name"),
        ] {
            assert!(find(id).unwrap().words_match(query), "{query}");
        }
        rust_i18n::set_locale("en");
        assert_eq!(Unit::Percent.text(0.45), "45%");
    }

    #[test]
    fn every_dot_gives_back_its_colour() {
        for first in [&ACCENTS[..], &ICON_COLORS[..]] {
            for index in 0..first.len() + HUES.len() {
                let color = color_at(index, first).unwrap();
                assert_eq!(color_index(color.as_deref(), first), index);
            }
            let own = first.len() + HUES.len();
            assert_eq!(color_index(Some("#123456"), first), own);
            assert_eq!(color_at(own, first), None, "the mixer");
        }
    }

    #[test]
    fn slider_snaps_and_clamps() {
        let slider = Slider {
            min: 0.2,
            max: 1.0,
            step: 0.05,
            unit: Unit::Percent,
            get: |_| 0.0,
            set: |_, _| {},
            default: None,
            live: true,
        };
        assert!((slider.snap(0.47) - 0.45).abs() < 1e-4);
        assert!((slider.snap(3.0) - 1.0).abs() < 1e-4);
        assert!((slider.snap(-1.0) - 0.2).abs() < 1e-4);
        assert!((slider.fraction(0.6) - 0.5).abs() < 1e-4);
    }

    #[test]
    fn the_last_of_many_changes_reaches_the_disk() {
        use atlas_core::util::config;
        let dir = std::env::temp_dir().join(format!("atlas-settings-{}", std::process::id()));
        std::env::set_var("ATLAS_CONFIG_DIR", &dir);
        let mut settings = Settings::default();
        for width in 200..260 {
            settings.sidebar_width = width as f32;
            config::save_settings(&settings);
        }
        config::flush();
        let json = std::fs::read(dir.join("settings.json")).unwrap();
        let saved: Settings = serde_json::from_slice(&json).unwrap();
        assert!((saved.sidebar_width - 259.0).abs() < 1e-4);
        std::env::remove_var("ATLAS_CONFIG_DIR");
        let _ = std::fs::remove_dir_all(dir);
    }
}
