//! The part of the installer that moves files. The crate itself is empty outside Windows, so its
//! module is taken from the source: these tests run on every system.
#![allow(clippy::unwrap_used, clippy::disallowed_methods)] // reason: tests on a temporary folder

#[path = "../src/command_line.rs"]
mod command_line;
#[path = "../src/install/files.rs"]
mod files;

use files::{recover, remove, replace, LIST, STEPS};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// A folder of the test with spaces and accents, removed at the end.
struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Self {
        let place = std::env::temp_dir().join(format!("Atlas été {name} {}", std::process::id()));
        let _ = fs::remove_dir_all(&place);
        fs::create_dir_all(&place).unwrap();
        Self(place)
    }

    /// A version to install: `(name, content)`.
    fn version(&self, name: &str, files: &[(&str, &str)]) -> PathBuf {
        let folder = self.0.join(name);
        for (name, content) in files {
            let path = folder.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
        }
        folder
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Every file and folder under `folder`, without the list.
fn content(folder: &Path) -> BTreeMap<String, String> {
    fn walk(folder: &Path, prefix: &str, found: &mut BTreeMap<String, String>) {
        for entry in fs::read_dir(folder).unwrap() {
            let entry = entry.unwrap();
            let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
            if entry.path().is_dir() {
                found.insert(format!("{name}/"), String::new());
                walk(&entry.path(), &format!("{name}/"), found);
            } else {
                found.insert(name, fs::read_to_string(entry.path()).unwrap());
            }
        }
    }
    let mut found = BTreeMap::new();
    walk(folder, "", &mut found);
    found.remove(LIST);
    found
}

fn is(folder: &Path, files: &[(&str, &str)]) -> bool {
    let files = files
        .iter()
        .map(|(name, text)| ((*name).into(), (*text).into()));
    content(folder) == files.collect()
}

const FIRST: &[(&str, &str)] = &[
    ("atlas.exe", "one"),
    ("gone/old.txt", "one"),
    ("legal/NOTICE.txt", "one"),
];
const SECOND: &[(&str, &str)] = &[
    ("atlas.exe", "two, longer"),
    ("legal/NOTICE.txt", "two"),
    ("tools/rclone.exe", "two"),
];

#[test]
fn installs_updates_and_removes_only_its_own_files() {
    let place = Place::new("cycle");
    let (first, second) = (place.version("1", FIRST), place.version("2", SECOND));
    let folder = place.0.join("Programs").join("Atlas");
    replace(&first, &folder, &mut |_, _| ()).unwrap();
    fs::write(folder.join("legal/mine.txt"), "mine").unwrap();

    let mut seen = Vec::new();
    let size = replace(&second, &folder, &mut |done, total| {
        seen.push((done, total))
    })
    .unwrap();
    assert_eq!(
        (size, seen[0], *seen.last().unwrap()),
        (17, (0, 17), (17, 17))
    );
    let updated: &[_] = &[
        ("atlas.exe", "two, longer"),
        ("legal/", ""),
        ("legal/NOTICE.txt", "two"),
        ("legal/mine.txt", "mine"),
        ("tools/", ""),
        ("tools/rclone.exe", "two"),
    ];
    assert!(is(&folder, updated), "{:?}", content(&folder));
    // The same version again changes nothing.
    replace(&second, &folder, &mut |_, _| ()).unwrap();
    assert!(is(&folder, updated), "{:?}", content(&folder));

    remove(&folder).unwrap();
    assert!(is(&folder, &[("legal/", ""), ("legal/mine.txt", "mine")]));
    fs::remove_file(folder.join("legal/mine.txt")).unwrap();
    replace(&second, &folder, &mut |_, _| ()).unwrap();
    remove(&folder).unwrap();
    assert!(!folder.exists());
    remove(&folder).unwrap();
}

#[test]
fn a_failure_or_a_stop_at_any_step_brings_the_previous_version_back() {
    let place = Place::new("stop");
    let (first, second) = (place.version("1", FIRST), place.version("2", SECOND));
    let folder = place.0.join("Atlas");
    replace(&first, &folder, &mut |_, _| ()).unwrap();
    let before = content(&folder);

    let mut stops = 0;
    loop {
        STEPS.set(stops);
        let done = replace(&second, &folder, &mut |_, _| ()).is_ok();
        // Stops again while the previous files go back, at each step too.
        for more in 0..stops {
            STEPS.set(more);
            let _ = recover(&folder);
        }
        STEPS.set(usize::MAX);
        recover(&folder).unwrap();
        if done {
            break;
        }
        assert_eq!(content(&folder), before, "stopped after {stops} steps");
        stops += 1;
    }
    assert!(stops > 6, "{stops}");
    assert_eq!(
        fs::read_to_string(folder.join("atlas.exe")).unwrap(),
        "two, longer"
    );
    assert!(!folder.join("gone").exists());
}

#[test]
fn a_folder_in_the_way_stops_the_update_and_is_kept() {
    let place = Place::new("way");
    let (first, second) = (place.version("1", FIRST), place.version("2", SECOND));
    let folder = place.0.join("Atlas");
    replace(&first, &folder, &mut |_, _| ()).unwrap();
    fs::create_dir_all(folder.join("tools/rclone.exe/mine")).unwrap();
    let before = content(&folder);
    assert!(replace(&second, &folder, &mut |_, _| ()).is_err());
    assert_eq!(content(&folder), before);

    // Nor does an installation take the place of a program that is not ours.
    let foreign = place.version("Foreign", &[("atlas.exe", "another")]);
    assert!(replace(&first, &foreign, &mut |_, _| ()).is_err());
    assert!(is(&foreign, &[("atlas.exe", "another")]));

    // Nothing is left of a first installation that fails.
    let empty = place.version("empty", &[("NOTICE.txt", "no program")]);
    let other = place.0.join("Other");
    assert!(replace(&empty, &other, &mut |_, _| ()).is_err());
    assert!(!other.exists());
}

#[test]
fn a_list_never_reaches_outside_the_folder() {
    let place = Place::new("list");
    let folder = place.version("Atlas", &[("atlas.exe", "one"), ("mine.txt", "mine")]);
    let outside = place
        .version("", &[("outside.txt", "outside")])
        .join("outside.txt");
    let list = format!("../outside.txt\n{}\n\natlas.exe\n", outside.display());
    fs::write(folder.join(LIST), list).unwrap();
    // The one of an update cut short by a power cut while it was written.
    let work = folder.join(".atlas-setup-1");
    fs::create_dir_all(work.join("new")).unwrap();
    fs::write(work.join("new").join(LIST), [0; 40]).unwrap();
    recover(&folder).unwrap();
    assert!(!work.exists());
    remove(&folder).unwrap();
    assert!(outside.exists());
    assert!(is(&folder, &[("mine.txt", "mine")]));
}

#[test]
fn commands_keep_paths_with_spaces_and_accents_whole() {
    let exe = r"C:\Users\Zoé Élan\AppData\Local\Programs\Atlas\atlas.exe";
    let command = command_line::write(exe, "\"%1\"").unwrap();
    assert_eq!(command, format!("\"{exe}\" \"%1\""));
    assert_eq!(command_line::program(&command), Some(exe));
    assert_eq!(
        command_line::program(&command_line::write(exe, "").unwrap()),
        Some(exe)
    );
    assert_eq!(command_line::program(exe), Some(exe));
    for broken in ["", "\"", "\"C:\\atlas.exe"] {
        assert_eq!(command_line::program(broken), None);
        assert_eq!(command_line::write(broken, ""), None);
    }
}
