//! The files of a version: copied beside the ones in use, then exchanged with them.
//!
//! An exchange lives in a folder of its own inside the installation:
//! `.atlas-setup-…/new` receives the copy and `.atlas-setup-…/old` what it replaces, so that each
//! step is a rename on the same disk, which works on a program that is running too. The list of
//! files goes last. As long as it waits in `new`, the exchange is not done and [`recover`] undoes
//! it, whatever step it stopped at; once it is in place, the new version is.
//!
//! Plain `std`, so that the tests run on any system (`tests/install_files.rs`).
#![allow(clippy::disallowed_methods)] // reason: the installer runs on a worker thread

use std::{
    fs, io,
    io::{Read, Write},
    path::{Component, Path},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// The names of the installed files, one per line: the only ones an update or the
/// uninstaller may touch.
pub(super) const LIST: &str = "atlas-files.txt";
const WORK: &str = ".atlas-setup-";
const PROGRAM: &str = "atlas.exe";

/// Tries again for a while: an antivirus or an indexer can hold a file for a moment.
pub(crate) fn patiently<T>(mut step: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    // ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION, ERROR_LOCK_VIOLATION
    let busy =
        |error: &io::Error| cfg!(windows) && matches!(error.raw_os_error(), Some(5 | 32 | 33));
    for _ in 0..30 {
        match step() {
            Err(error) if busy(&error) => std::thread::sleep(Duration::from_millis(100)),
            done => return done,
        }
    }
    step()
}

/// Whether a file is there. A folder in its place belongs to somebody else.
fn is_there(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(found) if found.is_dir() => Err(io::Error::new(
            io::ErrorKind::IsADirectory,
            format!("{} is a folder", path.display()),
        )),
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

// How many more renames succeed before the computer "stops", for the tests.
#[cfg(test)]
thread_local!(pub(super) static STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(usize::MAX) });

fn rename(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(test)]
    if STEPS.replace(STEPS.get().saturating_sub(1)) == 0 {
        return Err(io::ErrorKind::Interrupted.into());
    }
    if let Some(folder) = to.parent() {
        fs::create_dir_all(folder)?;
    }
    patiently(|| fs::rename(from, to))
}

/// The files under `folder` with their sizes, as `legal/NOTICE.txt`.
fn files(folder: &Path) -> io::Result<Vec<(String, u64)>> {
    fn walk(folder: &Path, prefix: &str, found: &mut Vec<(String, u64)>) -> io::Result<()> {
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_str().ok_or(io::ErrorKind::InvalidFilename)?;
            let name = format!("{prefix}{name}");
            if entry.file_type()?.is_dir() {
                walk(&entry.path(), &format!("{name}/"), found)?;
            } else {
                found.push((name, fs::metadata(entry.path())?.len()));
            }
        }
        Ok(())
    }
    let mut found = Vec::new();
    walk(folder, "", &mut found)?;
    found.sort();
    Ok(found)
}

/// The names in a list; none if there is no list. One that would leave the folder is dropped.
fn listed(list: &Path) -> io::Result<Vec<String>> {
    let text = match fs::read_to_string(list) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        text => text?,
    };
    let inside = |name: &&str| {
        // Zeros are what a power cut can leave of a list.
        !name.is_empty()
            && !name.contains('\0')
            && Path::new(name)
                .components()
                .all(|part| matches!(part, Component::Normal(_)))
    };
    Ok(text.lines().filter(inside).map(str::to_owned).collect())
}

fn copy(from: &Path, to: &Path, copied: &mut dyn FnMut(u64)) -> io::Result<()> {
    if let Some(folder) = to.parent() {
        fs::create_dir_all(folder)?;
    }
    let mut input = patiently(|| fs::File::open(from))?;
    let mut output = fs::File::create(to)?;
    let mut buffer = vec![0; 1 << 20];
    loop {
        let length = input.read(&mut buffer)?;
        if length == 0 {
            break;
        }
        output.write_all(&buffer[..length])?;
        copied(length as u64);
    }
    // On the disk before the exchange: a power cut must not leave an empty program.
    output.sync_all()
}

/// Removes the folders of `name` that are empty now.
fn remove_empty_parents(folder: &Path, name: &str) {
    for parent in Path::new(name).ancestors().skip(1) {
        if parent.as_os_str().is_empty() || fs::remove_dir(folder.join(parent)).is_err() {
            break;
        }
    }
}

/// `before` and `names`: the files of the version in use, and of the one in `work`.
fn exchange(folder: &Path, work: &Path, before: &[String], names: &[String]) -> io::Result<()> {
    let (new, old) = (work.join("new"), work.join("old"));
    let put_aside = |name: &str| {
        let here = folder.join(name);
        if is_there(&here)? {
            rename(&here, &old.join(name))?;
        }
        Ok::<_, io::Error>(())
    };
    // First what this version no longer has: Windows ignores the case of names, so afterwards
    // an old `License` would be the new `LICENSE`.
    for name in before.iter().filter(|name| !names.contains(name)) {
        put_aside(name)?;
    }
    for name in names.iter().map(String::as_str).chain([LIST]) {
        put_aside(name)?;
        rename(&new.join(name), &folder.join(name))?;
    }
    Ok(())
}

/// Puts the previous files back, unless the exchange was complete. Can itself be interrupted
/// and done again.
fn undo(folder: &Path, work: &Path) -> io::Result<()> {
    let (new, old) = (work.join("new"), work.join("old"));
    let list = new.join(LIST);
    if !is_there(&list)? {
        return Ok(());
    }
    for name in listed(&list)? {
        let (here, staged) = (folder.join(&name), new.join(&name));
        if !is_there(&staged)? && is_there(&here)? {
            rename(&here, &staged)?;
            remove_empty_parents(folder, &name);
        }
    }
    if old.is_dir() {
        for (name, _) in files(&old)? {
            rename(&old.join(&name), &folder.join(&name))?;
        }
    }
    // Before the rest of `work`: a list without its copies would send the files in use there.
    patiently(|| fs::remove_file(&list))
}

/// Brings back the version in use before an installation that was cut short, and clears away
/// what earlier ones left.
pub(super) fn recover(folder: &Path) -> io::Result<()> {
    let entries = match fs::read_dir(folder) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        entries => entries?,
    };
    for entry in entries {
        let entry = entry?;
        if entry.file_name().to_string_lossy().starts_with(WORK) && entry.file_type()?.is_dir() {
            undo(folder, &entry.path())?;
            // A file still in use stays for the next time.
            let _ = patiently(|| fs::remove_dir_all(entry.path()));
        }
    }
    Ok(())
}

/// Installs every file of `source` in `folder` and returns their size. On an error, `folder` is
/// as it was. `progress` receives the bytes done, then the total.
pub(super) fn replace(
    source: &Path,
    folder: &Path,
    progress: &mut dyn FnMut(u64, u64),
) -> io::Result<u64> {
    recover(folder)?;
    let mut found = files(source)?;
    found.retain(|(name, _)| name != LIST);
    if !found.iter().any(|(name, _)| name == PROGRAM) {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("no {PROGRAM} in {}", source.display()),
        ));
    }
    let total = found.iter().map(|(_, size)| size).sum();
    let names: Vec<String> = found.into_iter().map(|(name, _)| name).collect();
    let before = listed(&folder.join(LIST))?;
    for name in &names {
        let ours = before.iter().any(|it| it.eq_ignore_ascii_case(name));
        let here = folder.join(name);
        if !ours && is_there(&here)? {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("{} was not installed by Atlas", here.display()),
            ));
        }
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_nanos());
    let work = folder.join(format!("{WORK}{now:x}"));
    let result = (|| {
        let new = work.join("new");
        fs::create_dir_all(&new)?;
        let mut done = 0;
        progress(done, total);
        for name in &names {
            copy(&source.join(name), &new.join(name), &mut |bytes| {
                done += bytes;
                progress(done, total);
            })?;
        }
        let mut list = fs::File::create(new.join(LIST))?;
        list.write_all(names.join("\n").as_bytes())?;
        list.sync_all()?;
        exchange(folder, &work, &before, &names)?;
        for name in before {
            remove_empty_parents(folder, &name);
        }
        Ok(total)
    })();
    // Keeps what it holds if the previous files cannot go back now: `recover` will try again.
    if result.is_ok() || undo(folder, &work).is_ok() {
        let _ = patiently(|| fs::remove_dir_all(&work));
    }
    if result.is_err() {
        // Only if it is empty: it was made for this version.
        let _ = fs::remove_dir(folder);
    }
    result
}

/// Removes the installed files, and the folder if nothing else is in it.
pub(super) fn remove(folder: &Path) -> io::Result<()> {
    recover(folder)?;
    let list = folder.join(LIST);
    let mut names = listed(&list)?;
    // The program last: if a file resists, Windows can still start the uninstaller.
    names.sort_by_key(|name| name == PROGRAM);
    names.push(LIST.to_owned());
    for name in names {
        let path = folder.join(&name);
        if is_there(&path).is_ok_and(|found| found) {
            patiently(|| fs::remove_file(&path))?;
        }
        remove_empty_parents(folder, &name);
    }
    let _ = fs::remove_dir(folder);
    Ok(())
}
