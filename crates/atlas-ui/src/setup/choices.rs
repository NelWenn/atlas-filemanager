//! What the person chose, kept apart from the disk until Atlas is closed.

use crate::app_icon;
use crate::ui::{kit, personalize};
use atlas_core::fs::tag_db;
use atlas_core::util::config;
use atlas_model::profiles::{Profile, ProfileColorFeature, ProfileManager, ProfilePictureFeature};
use atlas_model::settings::Settings;
use std::path::PathBuf;

/// What the first profile is called until someone names it.
const FACTORY_PROFILE: &str = "Default";

#[derive(Clone)]
pub(crate) struct Choices {
    pub settings: Settings,
    profiles: ProfileManager,
    /// What is typed; empty leaves the profile its name.
    pub name: String,
    /// A picture picked here. Only [`Self::write`] copies it into the configuration.
    pub photo: Option<PathBuf>,
    /// The accent on screen, for an icon that follows it.
    pub accent: u32,
}

/// The saved profiles. Reading them must not create the file: the computer stays untouched.
pub(super) fn saved_profiles() -> ProfileManager {
    if config::config_dir().join("profiles.json").is_file() {
        config::load_profiles()
    } else {
        ProfileManager::default()
    }
}

impl Choices {
    pub(crate) fn new(settings: Settings, profiles: ProfileManager) -> Self {
        let name = match profiles.active().name.as_str() {
            FACTORY_PROFILE => String::new(),
            name => name.to_string(),
        };
        Self {
            settings,
            profiles,
            name,
            photo: None,
            accent: kit::hue::BLUE,
        }
    }

    /// A profile nobody named takes the name and the picture of the person's account. Returns
    /// whether it did.
    pub(super) fn introduce(&mut self, name: Option<String>, picture: Option<PathBuf>) -> bool {
        let unknown = self.name.is_empty();
        if unknown {
            self.name = name.unwrap_or_default();
            if self.color().is_none() {
                self.set_color(personalize::HUES[0].0);
            }
            if self.picture().is_none() {
                self.photo = picture;
            }
        }
        unknown
    }

    /// What the profile will be called.
    pub(super) fn shown_name(&self) -> String {
        match (self.name.as_str(), self.profile().name.as_str()) {
            ("", FACTORY_PROFILE) => {
                rust_i18n::t!("getting_started_profile_placeholder").to_string()
            }
            ("", kept) => kept.to_string(),
            (typed, _) => typed.to_string(),
        }
    }

    pub(super) fn profile(&self) -> &Profile {
        self.profiles.active()
    }

    pub(super) fn theme(&self) -> &str {
        &self.profile().theme
    }

    pub(super) fn set_theme(&mut self, name: &str) {
        self.profiles.active_mut().theme = name.to_string();
    }

    pub(super) fn color(&self) -> Option<u32> {
        self.profile().scoped::<ProfileColorFeature>()
    }

    pub(super) fn set_color(&mut self, color: u32) {
        let profile = self.profiles.active_mut();
        profile.set_scoped::<ProfileColorFeature>(&Some(color));
    }

    /// Where the picture of the profile is: the one picked here, else the saved one.
    pub(super) fn picture(&self) -> Option<PathBuf> {
        let saved = || self.profile().scoped::<ProfilePictureFeature>();
        let saved = || personalize::picture_path(&saved()?);
        self.photo.clone().or_else(saved)
    }

    pub(super) fn forget_picture(&mut self) {
        self.photo = None;
        self.profiles
            .active_mut()
            .set_scoped::<ProfilePictureFeature>(&None);
    }

    /// Puts these choices over what is saved, and nothing else. Returns the former name of the
    /// profile if it changes.
    fn carry(&self, settings: &mut Settings, profiles: &mut ProfileManager) -> Option<String> {
        let chosen = &self.settings;
        settings.appearance = chosen.appearance;
        settings.accent_override.clone_from(&chosen.accent_override);
        settings.app_icon.clone_from(&chosen.app_icon);
        settings.app_icon_color.clone_from(&chosen.app_icon_color);
        settings.getting_started_seen = true;

        let from = self.profile();
        let same = profiles
            .profiles
            .iter()
            .position(|profile| profile.id == from.id);
        let at = same.unwrap_or(profiles.active_idx);
        let profile = match profiles.profiles.get_mut(at) {
            Some(profile) => profile,
            None => profiles.active_mut(),
        };
        profile.theme.clone_from(&from.theme);
        profile.set_scoped::<ProfileColorFeature>(&from.scoped::<ProfileColorFeature>());
        profile.set_scoped::<ProfilePictureFeature>(&from.scoped::<ProfilePictureFeature>());
        if self.name.is_empty() || self.name == profile.name {
            return None;
        }
        let old = std::mem::replace(&mut profile.name, self.name.clone());
        // Another profile of that name keeps the tags.
        let shared = profiles.profiles.iter().any(|profile| profile.name == old);
        (!shared).then_some(old)
    }

    /// Saves everything, once Atlas is closed: it writes these files too on its way out.
    /// Returns the picture of the icon, for the shortcuts.
    #[allow(clippy::disallowed_methods)] // reason: runs on the thread of the installer
    pub(super) fn write(&self) -> Option<PathBuf> {
        let (mut settings, mut profiles) = (crate::load_settings(), config::load_profiles());
        let mut choices = self.clone();
        let picture = self.photo.as_deref().and_then(personalize::import_picture);
        if picture.is_some() {
            let profile = choices.profiles.active_mut();
            profile.set_scoped::<ProfilePictureFeature>(&picture);
        }
        let pictures = |profiles: &ProfileManager| -> Vec<String> {
            let profiles = profiles.profiles.iter();
            profiles
                .filter_map(Profile::scoped::<ProfilePictureFeature>)
                .collect()
        };
        let before = pictures(&profiles);
        let old = choices.carry(&mut settings, &mut profiles);
        config::save_settings(&settings);
        config::save_profiles(&profiles);
        let after = pictures(&profiles);
        for gone in before.iter().filter(|picture| !after.contains(picture)) {
            if let Some(path) = personalize::picture_path(gone) {
                let _ = std::fs::remove_file(path);
            }
        }
        if let Some(old) = old {
            let tags = config::data_dir().join("tags.db");
            if let Err(error) = tag_db::rename_profile(&tags, &old, &self.name) {
                tracing::warn!(%error, "tags left to the former name of the profile");
            }
        }
        let icon = app_icon::save(&settings, self.accent);
        config::flush();
        icon
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices_change_only_what_was_asked() {
        let saved = || {
            let mut profiles = ProfileManager::default();
            profiles.profiles[0].id = "one".into();
            profiles.profiles.push(Profile::new("Bureau"));
            profiles
        };
        let mut choices = Choices::new(Settings::default(), saved());
        assert_eq!(choices.name, "", "nobody named the first profile");
        choices.introduce(Some("Camille".into()), None);
        choices.set_theme("Atlas Nord");
        choices.settings.app_icon = "compass".into();

        // Atlas saved this on its way out, while the choices were being made.
        let mut settings = Settings {
            sidebar_width: 321.0,
            ..Settings::default()
        };
        let mut profiles = saved();
        profiles.active_idx = 1;
        let old = choices.carry(&mut settings, &mut profiles);
        assert_eq!(old.as_deref(), Some("Default"));
        assert_eq!(settings.sidebar_width, 321.0);
        assert_eq!(settings.app_icon, "compass");
        assert!(settings.getting_started_seen);
        assert_eq!(profiles.profiles[0].name, "Camille");
        assert_eq!(profiles.profiles[0].theme, "Atlas Nord");
        assert_eq!(profiles.profiles[1].name, "Bureau");
        assert_eq!(profiles.active_idx, 1);
        assert_eq!(
            choices.carry(&mut settings, &mut profiles),
            None,
            "once is enough"
        );

        choices.introduce(Some("Autre".into()), None);
        assert_eq!(choices.name, "Camille", "a name is kept");
    }
}
