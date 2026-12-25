//! Windows shortcuts (`.lnk`).
use crate::{install::patiently, integration::same_path};
use std::{
    io,
    path::{Path, PathBuf},
};
use windows::{
    core::{Interface, GUID, HSTRING},
    Win32::{
        Foundation::PROPERTYKEY,
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IPersistFile,
            StructuredStorage::PROPVARIANT, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
            COINIT_DISABLE_OLE1DDE, STGM_READ, STGM_READWRITE,
        },
        UI::Shell::{
            FOLDERID_Desktop, FOLDERID_Programs, FOLDERID_RoamingAppData, IShellItem, IShellLinkW,
            IStartMenuPinnedList, PropertiesSystem::IPropertyStore, SHCreateItemFromParsingName,
            SHGetKnownFolderPath, ShellLink, StartMenuPin, KF_FLAG_DONT_VERIFY,
        },
    },
};
use windows_sys::Win32::UI::Shell::{SHChangeNotify, SHCNE_UPDATEITEM, SHCNF_PATHW};

/// Initializes COM on the current thread for the calls below and balances it on drop. A thread
/// already in another apartment keeps it.
struct ComScope(bool);
impl ComScope {
    fn new() -> Self {
        // SAFETY: no pointer; a success is balanced by `drop` on this same thread.
        let result =
            unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        Self(result.is_ok())
    }
}
impl Drop for ComScope {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balances the successful call of `new`.
            unsafe { CoUninitialize() };
        }
    }
}

fn plain(error: windows::core::Error) -> io::Error {
    match error.code().0 as u32 {
        // HRESULT_FROM_WIN32: the code says whether to try again.
        code if code >> 16 == 0x8007 => io::Error::from_raw_os_error((code & 0xFFFF) as i32),
        _ => io::Error::other(error.to_string()),
    }
}

/// Where Windows keeps one of the person's folders, whether it exists yet or not.
pub(crate) fn known_folder(id: &GUID) -> io::Result<PathBuf> {
    // SAFETY: the string is read, then given back as the call asks.
    unsafe {
        let folder = SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY, None).map_err(plain)?;
        let text = folder.to_string();
        CoTaskMemFree(Some(folder.0 as _));
        text.map(PathBuf::from)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
    }
}

/// The program a shortcut starts and its arguments; `None` when it cannot be read.
pub(crate) fn read(shortcut: &Path) -> Option<(PathBuf, String)> {
    let _com = ComScope::new();
    let text = |buffer: &[u16]| {
        let end = buffer.iter().position(|&unit| unit == 0);
        String::from_utf16_lossy(&buffer[..end.unwrap_or(buffer.len())])
    };
    // SAFETY: the buffers carry their own length, and the objects die before `_com`.
    let read = || unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.cast::<IPersistFile>()?
            .Load(&HSTRING::from(shortcut.as_os_str()), STGM_READ)?;
        let mut path = vec![0; 32_768];
        link.GetPath(&mut path, std::ptr::null_mut(), 0)?;
        let mut arguments = vec![0; 32_768];
        link.GetArguments(&mut arguments)?;
        windows::core::Result::Ok((PathBuf::from(text(&path)), text(&arguments)))
    };
    read().ok()
}

/// Writes a shortcut to `exe` with the first icon of `icon`, over any that is there.
pub(crate) fn write(
    shortcut: &Path,
    exe: &Path,
    arguments: &str,
    note: &str,
    icon: &Path,
) -> io::Result<()> {
    let _com = ComScope::new();
    // SAFETY: every string outlives its call, and the objects die before `_com`.
    let write = || unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(exe.as_os_str()))?;
        link.SetArguments(&HSTRING::from(arguments))?;
        if let Some(folder) = exe.parent() {
            link.SetWorkingDirectory(&HSTRING::from(folder.as_os_str()))?;
        }
        link.SetDescription(&HSTRING::from(note))?;
        link.SetIconLocation(&HSTRING::from(icon.as_os_str()), 0)?;
        link.cast::<IPersistFile>()?
            .Save(&HSTRING::from(shortcut.as_os_str()), true)
    };
    write().map_err(plain)
}

const APP_ID_KEY: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
    pid: 5,
};

/// Gives a shortcut the first icon of `file`, and [`crate::APP_ID`] so that the windows of Atlas
/// show it too. Tells Explorer, which may be reading it.
pub(crate) fn dress(shortcut: &Path, file: &Path) -> io::Result<()> {
    let _com = ComScope::new();
    let name = HSTRING::from(shortcut.as_os_str());
    // SAFETY: every string outlives its call, and the objects die before `_com`.
    let write = || unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let stored: IPersistFile = link.cast()?;
        stored.Load(&name, STGM_READWRITE)?;
        link.SetIconLocation(&HSTRING::from(file.as_os_str()), 0)?;
        let properties: IPropertyStore = link.cast()?;
        properties.SetValue(&APP_ID_KEY, &PROPVARIANT::from(crate::APP_ID))?;
        properties.Commit()?;
        stored.Save(&name, true)
    };
    patiently(|| write().map_err(plain))?;
    // SAFETY: the path ends with a zero, as SHCNF_PATHW asks, and outlives the call.
    unsafe {
        SHChangeNotify(
            SHCNE_UPDATEITEM as i32,
            SHCNF_PATHW,
            name.as_ptr().cast(),
            std::ptr::null(),
        );
    }
    Ok(())
}

fn same_name(a: &Path, b: &Path) -> bool {
    matches!((a.file_name(), b.file_name()), (Some(a), Some(b)) if a.eq_ignore_ascii_case(b))
}

pub(crate) fn desktop() -> io::Result<PathBuf> {
    known_folder(&FOLDERID_Desktop)
}

pub(crate) fn start_menu() -> io::Result<PathBuf> {
    known_folder(&FOLDERID_Programs)
}

fn pinned() -> io::Result<PathBuf> {
    Ok(known_folder(&FOLDERID_RoamingAppData)?
        .join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar"))
}

/// Every place of the person that can show Atlas.
pub(crate) fn places() -> Vec<PathBuf> {
    [start_menu(), desktop(), pinned()]
        .into_iter()
        .flatten()
        .collect()
}

/// The shortcuts of `folder` that only start `exe`; one with arguments is the person's own.
#[allow(clippy::disallowed_methods)] // reason: a few small files, on a worker thread
pub(crate) fn plain_to(exe: &Path, folder: &Path) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    entries
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|end| end.eq_ignore_ascii_case("lnk"))
        })
        .filter(|path| {
            read(path).is_some_and(|(target, arguments)| {
                // The name first: comparing paths asks the disk, or a server that sleeps.
                arguments.is_empty() && same_name(&target, exe) && same_path(&target, exe)
            })
        })
        .collect()
}

/// Makes sure that `folder` has a shortcut to `exe`, new ones with this icon. Whatever has the name already keeps it:
/// another copy of Atlas, or another program (Atlas OS puts an `Atlas.lnk` on the desktop).
#[allow(clippy::disallowed_methods)] // reason: as above
pub(crate) fn ensure(exe: &Path, folder: &Path, icon: &Path) -> io::Result<()> {
    if !plain_to(exe, folder).is_empty() {
        return Ok(());
    }
    let path = ["Atlas.lnk".to_owned(), "Atlas Files.lnk".to_owned()]
        .into_iter()
        .chain((2..10).map(|number| format!("Atlas Files {number}.lnk")))
        .map(|name| folder.join(name))
        // A folder of the network that does not answer has no free name.
        .find(|path| path.try_exists().is_ok_and(|taken| !taken))
        .ok_or(io::ErrorKind::AlreadyExists)?;
    write(&path, exe, "", "", icon)
}

/// Removes from `folder` the shortcuts that only start `exe`, and their pins.
#[allow(clippy::disallowed_methods)] // reason: as above
pub(crate) fn remove(exe: &Path, folder: &Path) {
    let _com = ComScope::new();
    for path in plain_to(exe, folder) {
        // SAFETY: the string outlives the call, and the objects die before `_com`.
        let unpin = || unsafe {
            let item: IShellItem =
                SHCreateItemFromParsingName(&HSTRING::from(path.as_os_str()), None)?;
            let pins: IStartMenuPinnedList =
                CoCreateInstance(&StartMenuPin, None, CLSCTX_INPROC_SERVER)?;
            pins.RemoveFromList(&item)
        };
        if let Err(error) = unpin() {
            tracing::warn!("{} is still pinned: {error}", path.display());
        }
        match std::fs::remove_file(&path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                tracing::warn!("{} stays: {error}", path.display());
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[allow(clippy::disallowed_methods)] // reason: a test with its own files
    fn a_dressed_shortcut_keeps_its_target_and_says_which_app_it_starts() {
        let folder = std::env::temp_dir().join(format!("atlas-dress-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let exe = std::env::current_exe().unwrap();
        let link = folder.join("Atlas.lnk");
        write(&link, &exe, "", "", &exe).unwrap();
        dress(&link, &folder.join("other.ico")).unwrap();
        assert_eq!(plain_to(&exe, &folder), [link.clone()]);
        let _com = ComScope::new();
        // SAFETY: every string outlives its call, and the objects die before `_com`.
        let app = unsafe {
            let stored: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            let file: IPersistFile = stored.cast().unwrap();
            file.Load(&HSTRING::from(link.as_os_str()), STGM_READ)
                .unwrap();
            let properties: IPropertyStore = stored.cast().unwrap();
            properties.GetValue(&APP_ID_KEY).unwrap().to_string()
        };
        assert_eq!(app, crate::APP_ID);
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
