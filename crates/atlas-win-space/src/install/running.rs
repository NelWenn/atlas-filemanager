//! The Atlas programs that run now: found, and closed before their files are replaced.
use crate::integration::{self, win_e_helper::process_image};
use crate::Handle;
use std::{
    collections::{HashMap, HashSet},
    io,
    mem::{size_of, zeroed},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{
        GetLastError, ERROR_ACCESS_DENIED, ERROR_INSUFFICIENT_BUFFER, ERROR_INVALID_PARAMETER,
        INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
    },
    Storage::{FileSystem::SYNCHRONIZE, Packaging::Appx::GetPackageFullName},
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
            TH32CS_SNAPPROCESS,
        },
        Threading::{
            OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION,
            PROCESS_TERMINATE,
        },
    },
    UI::WindowsAndMessaging::{
        FindWindowExW, GetWindowThreadProcessId, PostThreadMessageW, HWND_MESSAGE, WM_QUIT,
    },
};

/// Temporary folders of the installer and of the uninstaller, whose own window is no Atlas.
const OURS: [&str; 2] = ["Atlas-Setup-", super::TEMPORARY];

/// An Atlas with windows, or waiting in the background or in the notification area.
pub(super) struct Host {
    pid: u32,
    thread: u32,
    image: Option<PathBuf>,
}

/// The programs of every process, by process.
fn programs() -> HashMap<u32, String> {
    let mut found = HashMap::new();
    // SAFETY: the entry carries its size, as the calls ask; the snapshot is closed by `Handle`.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return found;
        }
        let snapshot = Handle(snapshot);
        let mut entry: PROCESSENTRY32W = zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snapshot.0, &mut entry);
        while more != 0 {
            let end = entry.szExeFile.iter().position(|&unit| unit == 0);
            let name = &entry.szExeFile[..end.unwrap_or(entry.szExeFile.len())];
            found.insert(entry.th32ProcessID, String::from_utf16_lossy(name));
            more = Process32NextW(snapshot.0, &mut entry);
        }
    }
    found
}

fn open(pid: u32, rights: u32) -> io::Result<Handle> {
    // SAFETY: no pointer; a valid handle is closed by `Handle`.
    match unsafe { OpenProcess(rights, 0, pid) } {
        0 => Err(io::Error::last_os_error()),
        process => Ok(Handle(process)),
    }
}

/// The Atlas of the Microsoft Store keeps its settings, and its life, to itself.
fn from_store(pid: u32) -> bool {
    open(pid, PROCESS_QUERY_LIMITED_INFORMATION).is_ok_and(|process| {
        let mut length = 0;
        // SAFETY: a null buffer of length 0 only asks whether there is a name.
        let code = unsafe { GetPackageFullName(process.0, &mut length, null_mut()) };
        code == ERROR_INSUFFICIENT_BUFFER
    })
}

/// Every Atlas of this session but this process, whatever its folder: they share the settings.
pub(super) fn hosts() -> Vec<Host> {
    let class = crate::wide("Zed::PlatformWindow".as_ref());
    let programs = programs();
    let (mut found, mut seen) = (Vec::new(), HashSet::new());
    let mut window = 0;
    loop {
        let mut pid = 0;
        // SAFETY: the class name ends with a zero and outlives the call; `pid` as well.
        let thread = unsafe {
            window = FindWindowExW(HWND_MESSAGE, window, class.as_ptr(), null());
            GetWindowThreadProcessId(window, &mut pid)
        };
        if window == 0 || !seen.insert(window) {
            return found;
        }
        // Other programs made with gpui have the same window.
        let atlas = programs
            .get(&pid)
            .is_some_and(|name| name.eq_ignore_ascii_case("atlas.exe"));
        let image = process_image(pid);
        let installer = image
            .as_deref()
            .and_then(|image| image.parent()?.file_name()?.to_str())
            .is_some_and(|folder| OURS.iter().any(|name| folder.starts_with(name)));
        if atlas && !installer && pid != std::process::id() && !from_store(pid) {
            found.push(Host { pid, thread, image });
        }
    }
}

fn wait(process: &Handle, time: Duration) -> bool {
    // SAFETY: the handle is open and has the right to be waited for.
    unsafe { WaitForSingleObject(process.0, time.as_millis() as u32) == WAIT_OBJECT_0 }
}

fn end(process: &Handle) -> bool {
    // SAFETY: the handle is open and has the right to end the process.
    unsafe { TerminateProcess(process.0, 1) };
    wait(process, Duration::from_secs(5))
}

/// Lets the hosts quit as from their own menu: they save the session and go. `WM_CLOSE` would
/// not do, an Atlas in the notification area survives it. One that does not answer is ended.
pub(super) fn quit(hosts: &[Host]) -> io::Result<()> {
    let refused = || {
        io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Atlas runs as administrator: close it, then try again",
        )
    };
    let mut leaving = Vec::new();
    for host in hosts {
        let process = match open(host.pid, SYNCHRONIZE | PROCESS_TERMINATE) {
            Ok(process) => process,
            // Gone meanwhile.
            Err(error) if error.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) => continue,
            Err(_) => return Err(refused()),
        };
        // SAFETY: no pointer. A thread that ended meanwhile only fails the call.
        let posted = unsafe { PostThreadMessageW(host.thread, WM_QUIT, 0, 0) } != 0;
        // SAFETY: reads a number.
        if !posted && unsafe { GetLastError() } == ERROR_ACCESS_DENIED {
            return Err(refused());
        }
        leaving.push(process);
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    for process in leaving {
        let left = deadline.saturating_duration_since(Instant::now());
        if !wait(&process, left) && !end(&process) {
            return Err(io::ErrorKind::TimedOut.into());
        }
    }
    Ok(())
}

impl Host {
    /// Also when Windows does not say where it runs from.
    pub(super) fn may_be_in(&self, folder: &Path) -> bool {
        self.image
            .as_deref()
            .is_none_or(|image| is_in(image, folder))
    }
}

/// Whether a file is under `folder`, whatever the spelling of both.
#[allow(clippy::disallowed_methods)] // reason: the installer runs on a worker thread
pub(super) fn is_in(file: &Path, folder: &Path) -> bool {
    match (std::fs::canonicalize(file), std::fs::canonicalize(folder)) {
        (Ok(file), Ok(folder)) => file.starts_with(folder),
        _ => false,
    }
}

/// Ends what is left of the programs of `folder`: the search service, which nothing else can
/// stop and which would serve the old version for ever, tools, a helper that does not answer.
/// Their files can be replaced while they run, so one that resists stops nothing.
pub(super) fn clear(folder: &Path) {
    if let Err(error) = integration::stop_win_e_helper(folder) {
        tracing::warn!("Win+E helper: {error}");
    }
    for (pid, name) in programs() {
        if pid == std::process::id() || !process_image(pid).is_some_and(|it| is_in(&it, folder)) {
            continue;
        }
        let Ok(process) = open(pid, SYNCHRONIZE | PROCESS_TERMINATE) else {
            tracing::warn!("{name} is still running and cannot be stopped");
            continue;
        };
        // The uninstaller that started this copy is leaving by itself.
        let atlas = name.eq_ignore_ascii_case("atlas.exe");
        if !(atlas && wait(&process, Duration::from_secs(1))) {
            end(&process);
        }
    }
}
