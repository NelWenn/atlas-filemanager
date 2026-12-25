#![windows_subsystem = "windows"]
#![allow(clippy::disallowed_methods)] // reason: no interface to block

//! The file people download: it carries Atlas for ARM64 and for x64, unpacks the one made for
//! this computer in a temporary folder and lets it install itself (`atlas.exe --setup`).
//!
//! `atlas-setup --pack <program> <installer> <x64 folder> <arm64 folder>` builds that file.

mod payload;

#[cfg(windows)]
mod start;

fn main() -> std::process::ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if let [flag, program, installer, x64, arm64] = args.as_slice() {
        if flag == "--pack" {
            let packed = payload::pack(
                program.as_ref(),
                installer.as_ref(),
                x64.as_ref(),
                arm64.as_ref(),
            );
            if let Err(err) = packed {
                eprintln!("{err}");
                return std::process::ExitCode::FAILURE;
            }
            return std::process::ExitCode::SUCCESS;
        }
    }
    #[cfg(windows)]
    return start::run(&args);
    #[cfg(not(windows))]
    std::process::ExitCode::FAILURE
}
