//! What the installer asks of Windows. Everywhere else it only pretends, so that the window can
//! be tried and drawn on any computer.

use std::path::{Path, PathBuf};

/// What is known of the computer before anything is written.
#[derive(Clone, Debug, Default)]
pub(crate) struct Facts {
    /// Version of the Atlas already there.
    pub version: Option<String>,
    pub folder: PathBuf,
    /// An Atlas is running: it will have to close.
    pub open: bool,
    /// Folders already open in Atlas.
    pub default_manager: bool,
    pub desktop_shortcut: bool,
    pub folder_menu: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Stage {
    Closing,
    /// How much of it is done.
    Copying(f32),
    Registering,
    Removing,
}

impl Stage {
    /// The same part of the work, however far it is.
    pub(super) fn same(self, other: Self) -> bool {
        std::mem::discriminant(&self) == std::mem::discriminant(&other)
    }
}

/// What to put in Windows.
#[derive(Clone, Copy)]
pub(crate) struct Order {
    pub default_manager: bool,
    pub desktop_shortcut: bool,
    pub folder_menu: bool,
}

impl From<&Facts> for Order {
    /// What is there already, or what a new Atlas comes with.
    fn from(facts: &Facts) -> Self {
        Self {
            default_manager: facts.default_manager,
            desktop_shortcut: facts.desktop_shortcut,
            folder_menu: facts.folder_menu,
        }
    }
}

#[derive(Default)]
pub(crate) struct Installed {
    pub exe: PathBuf,
    /// Atlas is there, but Windows did not let it open the folders.
    pub refused: bool,
}

#[cfg(windows)]
mod real {
    use super::{Facts, Installed, Order, Path, PathBuf, Stage};
    use atlas_win_space::{account, install, integration};
    use std::io;

    pub(crate) fn facts() -> Facts {
        let installed = install::installed();
        Facts {
            version: installed.as_ref().map(|atlas| atlas.version.clone()),
            desktop_shortcut: installed
                .as_ref()
                .is_none_or(|atlas| atlas.desktop_shortcut),
            folder_menu: installed.as_ref().is_none_or(|atlas| atlas.folder_menu),
            folder: installed.map_or_else(
                || install::folder().unwrap_or_default(),
                |atlas| atlas.folder,
            ),
            open: install::open_copies() > 0,
            default_manager: integration::default_folder_handler_enabled().unwrap_or(false),
        }
    }

    /// Name and picture of the person's account. May ask a company's network.
    pub(crate) fn account() -> (Option<String>, Option<PathBuf>) {
        (account::name(), account::picture())
    }

    fn stage(stage: install::Stage) -> Stage {
        match stage {
            install::Stage::Closing => Stage::Closing,
            install::Stage::Copying { done, total } => {
                Stage::Copying(done as f32 / total.max(1) as f32)
            }
            install::Stage::Registering => Stage::Registering,
            install::Stage::Removing => Stage::Removing,
        }
    }

    pub(crate) fn install(
        order: &Order,
        save: &mut dyn FnMut() -> Option<PathBuf>,
        progress: &mut dyn FnMut(Stage),
    ) -> io::Result<Installed> {
        let exe = std::env::current_exe()?;
        let source = exe.parent().ok_or(io::ErrorKind::NotFound)?;
        let choices = install::Choices {
            version: atlas_core::update::APP_VERSION.to_string(),
            desktop_shortcut: order.desktop_shortcut,
            folder_menu: order
                .folder_menu
                .then(|| rust_i18n::t!("setup_folder_menu_entry").to_string()),
        };
        let exe = install::install(source, &choices, save, &mut |now| progress(stage(now)))?;
        let handler = install::make_default(&exe, order.default_manager);
        if let Err(error) = &handler {
            tracing::warn!(%error, "folders still open with the same program");
        }
        let refused = handler.is_err();
        Ok(Installed { exe, refused })
    }

    pub(crate) fn uninstall(
        folder: &Path,
        data: bool,
        progress: &mut dyn FnMut(Stage),
    ) -> io::Result<()> {
        install::uninstall(folder, data, &mut |now| progress(stage(now)))
    }

    pub(crate) fn launch(exe: &Path) {
        if let Err(error) = install::launch(exe) {
            tracing::error!(%error, "Atlas does not start");
        }
    }
}

#[cfg(not(windows))]
#[allow(clippy::unnecessary_wraps)] // reason: the shapes of the real one
mod pretend {
    use super::{Facts, Installed, Order, Path, PathBuf, Stage};
    use std::io;

    pub(crate) fn facts() -> Facts {
        Facts {
            folder: PathBuf::from(r"C:\Users\Camille\AppData\Local\Programs\Atlas"),
            desktop_shortcut: true,
            folder_menu: true,
            ..Facts::default()
        }
    }

    pub(crate) fn account() -> (Option<String>, Option<PathBuf>) {
        (Some("Camille Martin".to_string()), None)
    }

    fn wait(ms: u64) {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }

    pub(crate) fn install(
        _: &Order,
        _: &mut dyn FnMut() -> Option<PathBuf>,
        progress: &mut dyn FnMut(Stage),
    ) -> io::Result<Installed> {
        for step in 0..=100_u8 {
            progress(Stage::Copying(f32::from(step) / 100.0));
            wait(20);
        }
        progress(Stage::Registering);
        wait(500);
        Ok(Installed::default())
    }

    pub(crate) fn uninstall(_: &Path, _: bool, progress: &mut dyn FnMut(Stage)) -> io::Result<()> {
        for stage in [Stage::Closing, Stage::Registering, Stage::Removing] {
            progress(stage);
            wait(500);
        }
        Ok(())
    }

    pub(crate) fn launch(_: &Path) {}
}

#[cfg(not(windows))]
pub(super) use pretend::{account, facts, install, launch, uninstall};
#[cfg(windows)]
pub(super) use real::{account, facts, install, launch, uninstall};
