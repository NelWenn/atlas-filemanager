//! The icon Windows shows for Atlas outside its windows.
use crate::{install, integration::Value, shortcut, tray};
use std::path::Path;

/// Points everything that shows this Atlas at `ico` (`None` = the icon inside the exe): Start
/// menu, desktop and pinned taskbar shortcuts whose target is this exe, tray, entry in the
/// installed apps, folder menu. Never fails (it logs), but reads files: not on the UI thread.
/// The windows themselves are gpui's: `App::set_app_icon`.
pub fn apply(ico: Option<&Path>) {
    tray::set_icon(ico);
    match std::env::current_exe() {
        Ok(exe) => point(&exe, ico),
        Err(error) => tracing::warn!("app icon: {error}"),
    }
}

/// A file whose first icon is meant, as the registry says it.
pub(crate) fn value(file: &Path) -> Value {
    Value::text(&format!("{},0", file.display()))
}

/// The same for the copy at `exe`, without the tray.
pub(crate) fn point(exe: &Path, ico: Option<&Path>) {
    let file = ico.unwrap_or(exe);
    for place in shortcut::places() {
        for path in shortcut::plain_to(exe, &place) {
            if let Err(error) = shortcut::set_icon(&path, file) {
                tracing::warn!("icon of {}: {error}", path.display());
            }
        }
    }
    let icon = value(file);
    let entry = install::set_entry_icon(exe, &icon);
    if let Err(error) = entry.and(install::folder_menu::set_icon(exe, &icon)) {
        tracing::warn!("app icon in the registry: {error}");
    }
}
