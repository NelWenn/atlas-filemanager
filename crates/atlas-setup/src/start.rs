//! Unpack, run, clean up.
#![allow(unsafe_code)] // reason: three Win32 calls the standard library has no name for

use crate::payload::{unpack, Arch};
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;
use windows_sys::Win32::System::SystemInformation::IMAGE_FILE_MACHINE_ARM64;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, IsWow64Process2};
use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};

const LANG_FRENCH: u16 = 0x0c;

/// The computer's own processor, not the one Windows imitates for this program.
fn arch() -> Arch {
    let (mut process, mut native) = (0, 0);
    // SAFETY: both pointers are valid for the call, and the pseudo handle needs no closing.
    let known = unsafe { IsWow64Process2(GetCurrentProcess(), &raw mut process, &raw mut native) };
    if known != 0 && native == IMAGE_FILE_MACHINE_ARM64 {
        Arch::Arm64
    } else {
        Arch::X64
    }
}

/// A new folder of our own: `create_dir` refuses one that somebody prepared.
fn new_folder() -> io::Result<PathBuf> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_nanos());
    let folder = std::env::temp_dir().join(format!("Atlas-Setup-{}-{now:x}", std::process::id()));
    std::fs::create_dir(&folder)?;
    Ok(folder)
}

fn install(folder: &Path, args: &[OsString]) -> io::Result<i32> {
    unpack(&std::env::current_exe()?, arch(), folder)?;
    let status = Command::new(folder.join("atlas.exe"))
        .arg("--setup")
        .args(args)
        .current_dir(folder)
        .status()?;
    Ok(status.code().unwrap_or(1))
}

fn explain(err: &io::Error) {
    // SAFETY: no arguments, no pointers.
    let french = unsafe { GetUserDefaultUILanguage() } & 0x3ff == LANG_FRENCH;
    let text = match (err.kind(), french) {
        (io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof, true) => {
            "Ce fichier est abîmé. Téléchargez-le de nouveau.".to_string()
        }
        (io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof, false) => {
            "This file is damaged. Download it again.".to_string()
        }
        (_, true) => format!("Atlas n'a pas pu préparer son installation.\n\n{err}"),
        (_, false) => format!("Atlas could not prepare its installation.\n\n{err}"),
    };
    let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain([0]).collect() };
    let (text, title) = (wide(&text), wide("Atlas"));
    // SAFETY: both strings end with a zero and outlive the call.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

pub fn run(args: &[OsString]) -> ExitCode {
    let fail = |err: &io::Error| {
        // A script has nobody to close a message.
        if !args.iter().any(|arg| arg == "--quiet") {
            explain(err);
        }
        ExitCode::FAILURE
    };
    let folder = match new_folder() {
        Ok(folder) => folder,
        Err(err) => return fail(&err),
    };
    let result = install(&folder, args);
    // Files just closed can stay busy for a moment (antivirus).
    for _ in 0..20 {
        if std::fs::remove_dir_all(&folder).is_ok() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    match result {
        Ok(code) => ExitCode::from(u8::try_from(code).unwrap_or(1)),
        Err(err) => fail(&err),
    }
}
