//! Installs, updates and removes Atlas for the current user, without administrator rights.
//!
//! What a caller needs, all of it blocking (a worker thread, never the UI thread):
//! - [`folder`], [`installed`], [`open_copies`]: what to say before anything is written;
//! - [`install`], then [`make_default`] with the person's choice, then [`launch`];
//! - [`uninstall`]. `src/main.rs` calls [`uninstall_from_copy`] and [`remove_copy`] around it.
mod files;
pub(crate) mod folder_menu;
mod running;

pub(crate) use files::patiently;

use crate::integration::{self, same_path, win_e_helper::HELPER_ARG, Key, Value};
use crate::{app_icon, shortcut, Handle};
use std::{
    io,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    ptr::null,
};
use windows::Win32::UI::Shell::{FOLDERID_LocalAppData, FOLDERID_RoamingAppData};
use windows_sys::Win32::{
    Foundation::{GetLastError, SetHandleInformation, ERROR_ALREADY_EXISTS, HANDLE_FLAG_INHERIT},
    System::{
        Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE},
        Threading::{CreateMutexW, CREATE_NO_WINDOW},
    },
};

/// Our Atlas on this computer, and what the person chose for it: an update starts from there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    pub folder: PathBuf,
    pub version: String,
    pub desktop_shortcut: bool,
    pub folder_menu: bool,
}

#[derive(Clone, Debug)]
pub struct Choices {
    pub version: String,
    pub desktop_shortcut: bool,
    /// The text of the entry in the right-click menu of folders; `None` for no entry.
    pub folder_menu: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// Atlas and its helpers are asked to quit.
    Closing,
    /// Bytes copied beside the version in use, which is replaced at the end.
    Copying { done: u64, total: u64 },
    /// Shortcuts, menus and the entry in Windows' installed apps: written, or put back.
    Registering,
    /// Uninstall only: the files go.
    Removing,
}

/// The name of our entry in Windows' installed apps. The original Atlas has another one.
const ENTRY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\NelWenn.Atlas";
const PROGRAM: &str = "atlas.exe";
/// Start of the name of the temporary folder the uninstaller runs from.
const TEMPORARY: &str = "Atlas-Uninstall-";

/// Where Atlas goes: `%LOCALAPPDATA%\Programs\Atlas`. Creates nothing.
pub fn folder() -> io::Result<PathBuf> {
    Ok(shortcut::known_folder(&FOLDERID_LocalAppData)?.join(r"Programs\Atlas"))
}

/// Our own copy, `None` when there is none (another Atlas does not count).
pub fn installed() -> Option<Installed> {
    let entry = Key::open(ENTRY, false).ok()??;
    let text = |name| Some(entry.get(name).ok()??.as_text());
    let folder = PathBuf::from(text("InstallLocation")?);
    let exe = folder.join(PROGRAM);
    exe.is_file().then(|| Installed {
        version: text("DisplayVersion").unwrap_or_default(),
        desktop_shortcut: shortcut::desktop()
            .is_ok_and(|desktop| !shortcut::plain_to(&exe, &desktop).is_empty()),
        folder_menu: folder_menu::is_on(&exe),
        folder,
    })
}

/// Running Atlas programs of this person that [`install`] will close, whatever their folder:
/// they share the settings, and would write theirs over the new ones when they quit.
pub fn open_copies() -> usize {
    running::hosts().len()
}

/// One installation at a time for this person; the name goes with the handle.
fn turn() -> io::Result<Handle> {
    let name = crate::wide(r"Local\AtlasSetup".as_ref());
    // SAFETY: the name ends with a zero and outlives the call; `Handle` closes the mutex.
    let (mutex, error) = unsafe { (CreateMutexW(null(), 0, name.as_ptr()), GetLastError()) };
    if mutex == 0 {
        return Err(io::Error::from_raw_os_error(error as i32));
    }
    let mutex = Handle(mutex);
    if error == ERROR_ALREADY_EXISTS {
        return Err(io::Error::new(
            io::ErrorKind::ResourceBusy,
            "Atlas is being installed or removed in another window",
        ));
    }
    Ok(mutex)
}

/// `exe` on its own: it outlives this process, so it gets neither the pipes nor the temporary
/// folder this one was given.
fn detached(exe: &Path) -> Command {
    for stream in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: no pointer; a stream that does not exist only fails the call.
        unsafe { SetHandleInformation(GetStdHandle(stream), HANDLE_FLAG_INHERIT, 0) };
    }
    let mut command = Command::new(exe);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(folder) = exe.parent() {
        command.current_dir(folder);
    }
    command
}

/// Win+E again, if it was on and ours: the helper stops by itself otherwise.
fn resume_win_e(exe: &Path) {
    if exe.is_file() {
        if let Err(error) = detached(exe).arg(HELPER_ARG).spawn() {
            tracing::warn!("Win+E helper: {error}");
        }
    }
}

/// Copies every file of `source` and registers the program; returns the installed `atlas.exe`.
///
/// `before_register` runs once, when Atlas has quit and the files are in place: the caller
/// writes the settings and the icon there, and returns the `.ico` (`None` = the one in the exe).
/// On an error before that point the previous version is back as it was; after it, calling
/// again finishes the work.
///
/// Errors worth words of their own: `PermissionDenied` (an Atlas runs as administrator),
/// `ResourceBusy` (another installation is at work), `StorageFull`, `AlreadyExists` (the folder
/// holds a file of the same name that is not ours: the message names it).
pub fn install(
    source: &Path,
    choices: &Choices,
    before_register: &mut dyn FnMut() -> Option<PathBuf>,
    progress: &mut dyn FnMut(Stage),
) -> io::Result<PathBuf> {
    let _turn = turn()?;
    let folder = folder()?;
    if running::is_in(source, &folder) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "this Atlas is the installed one",
        ));
    }
    let exe = folder.join(PROGRAM);
    progress(Stage::Closing);
    let result = running::quit(&running::hosts()).and_then(|()| {
        running::clear(&folder);
        let size = files::replace(source, &folder, &mut |done, total| {
            progress(Stage::Copying { done, total });
        })?;
        let icon = before_register();
        progress(Stage::Registering);
        register(&exe, choices, size, icon.as_deref().unwrap_or(&exe))?;
        app_icon::point(&exe, icon.as_deref());
        integration::notify_shell_assoc_changed();
        Ok(exe.clone())
    });
    // After a failure too: the previous version is there and had been stopped.
    resume_win_e(&exe);
    result
}

/// Everything but the icons of what was there before. Shortcuts and menu never fail an installation: the desktop can be
/// on another computer, or protected by Windows, and Atlas works without them.
fn register(exe: &Path, choices: &Choices, size: u64, icon: &Path) -> io::Result<()> {
    let start = shortcut::start_menu().and_then(|folder| shortcut::ensure(exe, &folder, icon));
    let desktop = shortcut::desktop().and_then(|desktop| {
        if choices.desktop_shortcut {
            shortcut::ensure(exe, &desktop, icon)?;
        } else {
            shortcut::remove(exe, &desktop);
        }
        Ok(())
    });
    let menu = folder_menu::set(exe, choices.folder_menu.as_deref());
    for (what, result) in [
        ("Start menu", start),
        ("desktop shortcut", desktop),
        ("folder menu", menu),
    ] {
        if let Err(error) = result {
            tracing::warn!("{what}: {error}");
        }
    }
    write_entry(exe, &choices.version, size)
}

fn write_entry(exe: &Path, version: &str, size: u64) -> io::Result<()> {
    let folder = exe.parent().and_then(Path::to_str);
    let folder = folder.ok_or(io::ErrorKind::InvalidFilename)?;
    let key = Key::open(ENTRY, true)?.ok_or(io::ErrorKind::NotFound)?;
    for (name, value) in [
        ("DisplayName", Value::text("Atlas")),
        ("DisplayVersion", Value::text(version)),
        (
            "Publisher",
            Value::text("NelWenn (fork of neondeex/atlas-filemanager)"),
        ),
        ("InstallLocation", Value::text(folder)),
        ("EstimatedSize", Value::number((size / 1024) as u32)),
        (
            "UninstallString",
            integration::command_with_args(exe, Some("--uninstall"))?,
        ),
        (
            "QuietUninstallString",
            integration::command_with_args(exe, Some("--uninstall --quiet"))?,
        ),
        ("NoModify", Value::number(1)),
        ("NoRepair", Value::number(1)),
        (
            "URLInfoAbout",
            Value::text("https://github.com/NelWenn/atlas-filemanager"),
        ),
    ] {
        key.set(name, Some(&value))?;
    }
    Ok(())
}

/// The icon Windows shows beside our name in the installed apps, if `exe` is our copy.
pub(crate) fn set_entry_icon(exe: &Path, icon: &Value) -> io::Result<()> {
    if exe.parent().is_some_and(entry_is_for) {
        if let Some(key) = Key::open(ENTRY, true)? {
            key.set("DisplayIcon", Some(icon))?;
        }
    }
    Ok(())
}

/// Folders and Win+E open the Atlas at `exe`, or what they opened before. Does nothing when
/// that is already so, and then leaves Win+E as the person set it: call it with their choice,
/// changed or not. An error says that nothing changed: `PermissionDenied` when Atlas runs as
/// administrator or its helper is turned off in the startup apps of Windows.
///
/// To know the present state: `integration::default_folder_handler_enabled` (it only reads).
pub fn make_default(exe: &Path, on: bool) -> io::Result<()> {
    let done = if on {
        integration::opens_folders(exe)
    } else {
        !integration::default_folder_handler_enabled()?
    };
    if done {
        return Ok(());
    }
    // The integration registers the program that asks for it, so the installed one has to.
    let state = if on { "on" } else { "off" };
    let status = detached(exe)
        .args([integration::DEFAULT_ARG, state])
        .status()?;
    if status.success() {
        return Ok(());
    }
    let kind = status
        .code()
        .and_then(|code| usize::try_from(code).ok()?.checked_sub(2))
        .and_then(|at| integration::DEFAULT_ERRORS.get(at).copied());
    Err(io::Error::new(
        kind.unwrap_or(io::ErrorKind::Other),
        format!("{} {state}: {status}", integration::DEFAULT_ARG),
    ))
}

/// Whether the right-click menu of folders has the entry of this Atlas.
pub fn folder_menu_enabled() -> bool {
    std::env::current_exe().is_ok_and(|exe| folder_menu::is_on(&exe))
}

/// The same entry, for the settings: its text and the icon Atlas wears, or `None` for no entry.
pub fn set_folder_menu(entry: Option<(&str, Option<&Path>)>) -> io::Result<()> {
    if integration::is_packaged() {
        return Err(io::ErrorKind::Unsupported.into());
    }
    let exe = std::env::current_exe()?;
    folder_menu::set(&exe, entry.map(|(text, _)| text))?;
    if let Some((_, icon)) = entry {
        folder_menu::set_icon(&exe, &app_icon::value(icon.unwrap_or(&exe)))?;
    }
    integration::notify_shell_assoc_changed();
    Ok(())
}

/// Starts the installed Atlas, on its own: it holds nothing of this process, not even the
/// administrator rights somebody gave the installer.
pub fn launch(exe: &Path) -> io::Result<()> {
    let windows = std::env::var_os("SystemRoot")
        .filter(|_| integration::win_e_helper::running_elevated_split_token().unwrap_or(false));
    match windows {
        Some(windows) => detached(&Path::new(&windows).join("explorer.exe"))
            .arg(exe)
            .spawn(),
        None => detached(exe).spawn(),
    }
    .map(drop)
}

/// For `atlas.exe --uninstall`: a running program cannot be deleted, so the installed one starts
/// a copy of itself from a temporary folder, with the same arguments, and `true` says to leave
/// the rest to it. `false` when this process can do the work.
#[allow(clippy::disallowed_methods)] // reason: before any window
pub fn uninstall_from_copy() -> io::Result<bool> {
    let exe = std::env::current_exe()?;
    if !exe.with_file_name(files::LIST).is_file() {
        return Ok(false);
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_nanos());
    let folder = std::env::temp_dir().join(format!("{TEMPORARY}{now:x}"));
    // `create_dir` refuses a folder that somebody prepared.
    std::fs::create_dir(&folder)?;
    let copy = folder.join(PROGRAM);
    let started = std::fs::copy(&exe, &copy).and_then(|_| {
        Command::new(&copy)
            .args(std::env::args_os().skip(1))
            .current_dir(&folder)
            .spawn()
    });
    if started.is_err() {
        let _ = std::fs::remove_dir_all(&folder);
    }
    started.map(|_| true)
}

/// The last thing such a copy does: has its temporary folder removed once it has ended.
pub fn remove_copy() {
    let folder = std::env::current_exe().ok().and_then(|exe| {
        let folder = exe.parent()?;
        let ours = folder.file_name()?.to_str()?.starts_with(TEMPORARY);
        ours.then(|| folder.to_path_buf())
    });
    let (Some(folder), Some(windows)) = (folder, std::env::var_os("SystemRoot")) else {
        return;
    };
    // `!FOLDER!` is replaced after the line is read: no name can change what it does.
    let line = "/d /v:on /c for /l %i in (1,1,60) do @(ping -n 2 127.0.0.1 >nul \
                & del /q \"!FOLDER!\\atlas.exe\" 2>nul & rd \"!FOLDER!\" 2>nul \
                & if not exist \"!FOLDER!\" exit)";
    let result = detached(&Path::new(&windows).join(r"System32\cmd.exe"))
        .env("FOLDER", folder)
        .raw_arg(line)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
    if let Err(error) = result {
        tracing::warn!("the temporary copy stays: {error}");
    }
}

/// Removes what [`install`] put there and gives Windows its settings back; with `data`, the
/// person's settings, profiles and caches too. On an error the entry in the installed apps
/// stays, and calling again goes on.
pub fn uninstall(folder: &Path, data: bool, progress: &mut dyn FnMut(Stage)) -> io::Result<()> {
    let _turn = turn()?;
    let exe = folder.join(PROGRAM);
    if running::is_in(&std::env::current_exe()?, folder) {
        return Err(io::Error::new(
            io::ErrorKind::ExecutableFileBusy,
            "Atlas cannot remove the program it runs from",
        ));
    }
    progress(Stage::Closing);
    let mut hosts = running::hosts();
    // Another copy may go on, unless its settings go: it would write them again.
    hosts.retain(|host| data || host.may_be_in(folder));
    running::quit(&hosts)?;
    running::clear(folder);

    progress(Stage::Registering);
    // First, and nothing else without it: folders must never open a program that is gone.
    integration::restore_all(&exe).inspect_err(|_| resume_win_e(&exe))?;
    folder_menu::remove(&exe)?;
    for place in shortcut::places() {
        shortcut::remove(&exe, &place);
    }

    progress(Stage::Removing);
    files::remove(folder)?;
    if entry_is_for(folder) {
        integration::remove_key(ENTRY)?;
    }
    integration::remove_empty_keys(r"Software\Atlas\Integration");
    integration::notify_shell_assoc_changed();
    if data {
        remove_data()?;
    }
    Ok(())
}

fn entry_is_for(folder: &Path) -> bool {
    let entry = Key::open(ENTRY, false).ok().flatten();
    let place = entry.and_then(|entry| entry.get("InstallLocation").ok()?);
    place.is_some_and(|place| same_path(Path::new(&place.as_text()), folder))
}

/// Settings, profiles, themes, extensions and icons, then the caches. `%LOCALAPPDATA%\Atlas` is
/// a name others may use: only what Atlas makes there goes.
#[allow(clippy::disallowed_methods)] // reason: on the worker thread of the uninstaller
fn remove_data() -> io::Result<()> {
    let settings = shortcut::known_folder(&FOLDERID_RoamingAppData)?.join("atlas");
    let caches = shortcut::known_folder(&FOLDERID_LocalAppData)?.join("Atlas");
    for name in ["Crashes", "Search", "cleanup", "dnd_staging"] {
        // Another Atlas may be using its index.
        let _ = std::fs::remove_dir_all(caches.join(name));
    }
    let _ = std::fs::remove_dir(caches);
    // Every Atlas writes it when it starts; another program may have the name of the folder.
    if settings.join("profiles.json").is_file() {
        // An extension or a cloud service that outlived Atlas runs from there.
        running::clear(&settings);
        std::fs::remove_dir_all(settings)?;
    }
    Ok(())
}
