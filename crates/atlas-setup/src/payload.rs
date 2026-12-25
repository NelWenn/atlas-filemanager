//! The two builds of Atlas carried after the end of the program.
//!
//! `program | x64 archive | ARM64 archive | length | length | MAGIC`. An archive is one lzip
//! stream (it checks itself) of `name length: u16 | name | size: u64 | bytes`, one per file.

#![cfg_attr(not(windows), allow(dead_code))] // reason: only Windows unpacks

use lzma_rust2::filter::bcj::{BcjReader, BcjWriter};
use lzma_rust2::{LzipOptions, LzipReader, LzipWriter};
use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path};

const MAGIC: &[u8; 8] = b"ATLASPK1";
const TRAILER: u64 = 8 + 8 + 8;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Arch {
    X64,
    Arm64,
}

fn damaged(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.to_string())
}

/// The program at `path` without what it carries, and the length of each archive.
fn split(file: &mut File) -> io::Result<(u64, [u64; 2])> {
    let end = file.metadata()?.len();
    let mut trailer = [0; TRAILER as usize];
    file.seek(SeekFrom::Start(end.saturating_sub(TRAILER)))?;
    file.read_exact(&mut trailer)?;
    let [x64, arm64, magic] = [0, 8, 16].map(|at| {
        let mut word = [0; 8];
        word.copy_from_slice(&trailer[at..at + 8]);
        word
    });
    if &magic != MAGIC {
        return Err(damaged("nothing after the program"));
    }
    let lengths = [u64::from_le_bytes(x64), u64::from_le_bytes(arm64)];
    let program = lengths
        .iter()
        .try_fold(end - TRAILER, |left, length| left.checked_sub(*length))
        .ok_or_else(|| damaged("the file is cut short"))?;
    Ok((program, lengths))
}

/// Writes the files of one build into `folder`, which must exist.
pub fn unpack(installer: &Path, arch: Arch, folder: &Path) -> io::Result<()> {
    let mut file = File::open(installer)?;
    let (program, [x64, arm64]) = split(&mut file)?;
    let (start, length) = match arch {
        Arch::X64 => (program, x64),
        Arch::Arm64 => (program + x64, arm64),
    };
    file.seek(SeekFrom::Start(start))?;
    let packed = LzipReader::new(BufReader::with_capacity(1 << 20, file.take(length)));
    let mut files = match arch {
        Arch::X64 => BcjReader::new_x86(packed, 0),
        Arch::Arm64 => BcjReader::new_arm64(packed, 0),
    };
    let mut count = 0;
    loop {
        let mut length = [0; 2];
        files.read_exact(&mut length)?;
        let length = usize::from(u16::from_le_bytes(length));
        if length == 0 {
            break;
        }
        let mut name = vec![0; length];
        files.read_exact(&mut name)?;
        let name = String::from_utf8(name).map_err(|_| damaged("file name"))?;
        let plain = Path::new(&name)
            .components()
            .all(|part| matches!(part, Component::Normal(_)));
        if !plain {
            return Err(damaged("file name"));
        }
        let mut size = [0; 8];
        files.read_exact(&mut size)?;
        let size = u64::from_le_bytes(size);
        let target = folder.join(&name);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut out = File::create(target)?;
        if io::copy(&mut (&mut files).take(size), &mut out)? != size {
            return Err(damaged("the file is cut short"));
        }
        count += 1;
    }
    if count == 0 {
        return Err(damaged("no files"));
    }
    Ok(())
}

fn list(folder: &Path, prefix: &str, names: &mut Vec<String>) -> io::Result<()> {
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
        if entry.file_type()?.is_dir() {
            list(&entry.path(), &format!("{name}/"), names)?;
        } else {
            names.push(name);
        }
    }
    Ok(())
}

fn pack_folder(arch: Arch, folder: &Path) -> io::Result<Vec<u8>> {
    let mut names = Vec::new();
    list(folder, "", &mut names)?;
    names.sort();
    let mut options = LzipOptions::with_preset(9);
    options.lzma_options.dict_size = 128 << 20;
    let packed = LzipWriter::new(Vec::new(), options);
    let mut files = match arch {
        Arch::X64 => BcjWriter::new_x86(packed, 0),
        Arch::Arm64 => BcjWriter::new_arm64(packed, 0),
    };
    for name in &names {
        let mut file = File::open(folder.join(name))?;
        let length = u16::try_from(name.len()).map_err(|_| damaged("file name"))?;
        files.write_all(&length.to_le_bytes())?;
        files.write_all(name.as_bytes())?;
        files.write_all(&file.metadata()?.len().to_le_bytes())?;
        io::copy(&mut file, &mut files)?;
    }
    files.write_all(&0_u16.to_le_bytes())?;
    files.finish()?.finish()
}

/// `installer` = the bare `program` followed by the files of both folders.
pub fn pack(program: &Path, installer: &Path, x64: &Path, arm64: &Path) -> io::Result<()> {
    let archives = std::thread::scope(|scope| {
        let first = scope.spawn(|| pack_folder(Arch::X64, x64));
        let second = pack_folder(Arch::Arm64, arm64)?;
        let first = first.join().map_err(|_| damaged("packing stopped"))??;
        Ok::<_, io::Error>([first, second])
    })?;
    let mut out = std::fs::read(program)?;
    for archive in &archives {
        out.extend_from_slice(archive);
    }
    for archive in &archives {
        out.extend_from_slice(&(archive.len() as u64).to_le_bytes());
    }
    out.extend_from_slice(MAGIC);
    std::fs::write(installer, out)
}

#[cfg(test)]
mod tests {
    use super::{pack, unpack, Arch};
    use std::fs;

    #[test]
    fn each_build_comes_back_whole_and_a_damaged_file_is_refused() -> std::io::Result<()> {
        let root = std::env::temp_dir().join(format!("atlas-setup-test-{}", std::process::id()));
        for (folder, seed) in [("x64", 3_u32), ("arm64", 5)] {
            fs::create_dir_all(root.join(folder).join("legal"))?;
            let bytes: Vec<u8> = (0..300_000_u32)
                .map(|n| (n.wrapping_mul(seed) >> 7) as u8)
                .collect();
            fs::write(root.join(folder).join("atlas.exe"), bytes)?;
            fs::write(root.join(folder).join("legal/NOTICE.txt"), folder)?;
            fs::write(root.join(folder).join("empty"), "")?;
        }
        fs::write(root.join("program"), b"MZ program")?;
        let installer = root.join("setup.exe");
        pack(
            &root.join("program"),
            &installer,
            &root.join("x64"),
            &root.join("arm64"),
        )?;
        for (arch, folder) in [(Arch::X64, "x64"), (Arch::Arm64, "arm64")] {
            let out = root.join(format!("out-{folder}"));
            fs::create_dir_all(&out)?;
            unpack(&installer, arch, &out)?;
            for name in ["atlas.exe", "legal/NOTICE.txt", "empty"] {
                assert_eq!(
                    fs::read(out.join(name))?,
                    fs::read(root.join(folder).join(name))?,
                    "{folder}/{name}"
                );
            }
        }
        let whole = fs::read(&installer)?;
        let out = root.join("out-x64");
        let mut bad = whole.clone();
        bad[200] ^= 0x55;
        fs::write(&installer, bad)?;
        assert!(unpack(&installer, Arch::X64, &out).is_err());
        fs::write(&installer, &whole[..whole.len() - 100])?;
        assert!(unpack(&installer, Arch::Arm64, &out).is_err());
        fs::remove_dir_all(root)
    }
}
