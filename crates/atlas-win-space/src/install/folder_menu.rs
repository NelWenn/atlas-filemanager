//! "Open with Atlas" in the right-click menu of folders and of their background.
use crate::integration::{self, remove_empty_keys, remove_key, Key, Value};
use std::{io, path::Path};
use windows_sys::Win32::System::Registry::RegCopyTreeW;

/// The entry, what it hands over, and where the entry of another program with the same name
/// waits: the original Atlas uses these keys too.
const ENTRIES: [(&str, &str, &str); 2] = [
    (
        r"Software\Classes\Directory\shell\Atlas",
        "\"%1\"",
        r"Software\Atlas\Integration\FolderMenu",
    ),
    (
        r"Software\Classes\Directory\Background\shell\Atlas",
        "\"%V\"",
        r"Software\Atlas\Integration\FolderMenuBackground",
    ),
];

fn command(entry: &str) -> io::Result<Option<Value>> {
    match Key::open(&format!(r"{entry}\command"), false)? {
        Some(key) => key.get(""),
        None => Ok(None),
    }
}

fn is_ours(entry: &str, exe: &Path) -> bool {
    integration::starts(command(entry).unwrap_or(None).as_ref(), exe)
}

fn write(path: &str, name: &str, value: &Value) -> io::Result<()> {
    let key = Key::open(path, true)?.ok_or(io::ErrorKind::NotFound)?;
    key.set(name, Some(value))
}

fn copy(from: &str, to: &str) -> io::Result<()> {
    remove_key(to)?;
    let source = Key::open(from, false)?.ok_or(io::ErrorKind::NotFound)?;
    let target = Key::open(to, true)?.ok_or(io::ErrorKind::NotFound)?;
    // SAFETY: both keys are open; a null name copies all there is under the first.
    let code = unsafe { RegCopyTreeW(source.raw(), std::ptr::null(), target.raw()) };
    integration::check(code)
}

pub(super) fn is_on(exe: &Path) -> bool {
    ENTRIES.iter().all(|(entry, ..)| is_ours(entry, exe))
}

/// `None` is for no entry.
pub(super) fn set(exe: &Path, text: Option<&str>) -> io::Result<()> {
    match text {
        Some(text) => add(exe, text),
        None => remove(exe),
    }
}

fn add(exe: &Path, text: &str) -> io::Result<()> {
    for (entry, folder, before) in ENTRIES {
        if !is_ours(entry, exe) && Key::open(entry, false)?.is_some() {
            copy(entry, before)?;
            remove_key(entry)?;
        }
        // The command first: it is what tells our entry from another program's.
        let command = integration::command_with_args(exe, Some(folder))?;
        write(&format!(r"{entry}\command"), "", &command)?;
        write(entry, "", &Value::text(text))?;
    }
    Ok(())
}

/// Removes our entries, and gives back the ones they replaced.
pub(super) fn remove(exe: &Path) -> io::Result<()> {
    for (entry, _, before) in ENTRIES {
        if is_ours(entry, exe) {
            remove_key(entry)?;
            if Key::open(before, false)?.is_some() {
                copy(before, entry)?;
            } else {
                remove_empty_keys(entry.trim_end_matches(r"\Atlas"));
            }
        }
        remove_key(before)?;
    }
    Ok(())
}

pub(crate) fn set_icon(exe: &Path, icon: &Value) -> io::Result<()> {
    ENTRIES
        .iter()
        .filter(|(entry, ..)| is_ours(entry, exe))
        .try_for_each(|(entry, ..)| write(entry, "Icon", icon))
}
