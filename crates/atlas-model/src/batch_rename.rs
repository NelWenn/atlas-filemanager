//! Renaming many files at once: what each name becomes, and which ones cannot be used.

use crate::file_entry::FileKind;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenameRule {
    Replace {
        find: String,
        with: String,
    },
    Prefix(String),
    /// Before the extension.
    Suffix(String),
    /// `001<separator>name`.
    Number {
        separator: String,
    },
    /// The first number of every name becomes a running one.
    Renumber {
        start: usize,
    },
    /// Dates become `2026-03-05`.
    IsoDates,
}

/// Why a new name cannot be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenameIssue {
    Invalid,
    /// Two files would share it, or another file of the folder already has it.
    Taken,
}

/// A name being made, with the bytes that differ from the old one.
#[derive(Debug, Default)]
pub struct NewName {
    pub text: String,
    pub changed: Vec<Range<usize>>,
}

impl NewName {
    fn keep(&mut self, part: &str) {
        self.text.push_str(part);
    }

    fn swap(&mut self, old: &str, new: &str) {
        let start = self.text.len();
        self.text.push_str(new);
        if old != new && !new.is_empty() {
            self.changed.push(start..self.text.len());
        }
    }
}

pub struct BatchRenameState {
    pub files: Vec<(PathBuf, FileKind)>,
    /// New names, one per file.
    pub names: Vec<NewName>,
    pub issues: Vec<Option<RenameIssue>>,
    /// Files in the order of the preview: names that cannot be used, new ones, the rest.
    pub order: Vec<usize>,
    /// What else the folder holds: names that are not free.
    others: HashSet<PathBuf>,
}

impl BatchRenameState {
    /// `siblings` is everything the folder lists, the files themselves included.
    pub fn new(
        files: Vec<(PathBuf, FileKind)>,
        siblings: impl IntoIterator<Item = PathBuf>,
    ) -> Self {
        let own: HashSet<PathBuf> = files.iter().map(|(path, _)| on_disk(path)).collect();
        let unchanged = |(path, _): &(PathBuf, FileKind)| NewName {
            text: file_name(path),
            changed: Vec::new(),
        };
        Self {
            names: files.iter().map(unchanged).collect(),
            issues: vec![None; files.len()],
            order: (0..files.len()).collect(),
            others: siblings
                .into_iter()
                .map(|path| on_disk(&path))
                .filter(|path| !own.contains(path))
                .collect(),
            files,
        }
    }

    pub fn old_name(&self, index: usize) -> String {
        self.files
            .get(index)
            .map(|(path, _)| file_name(path))
            .unwrap_or_default()
    }

    pub fn apply(&mut self, rule: &RenameRule, is_valid: impl Fn(&str) -> bool) {
        let old: Vec<(String, bool)> = self
            .files
            .iter()
            .map(|(path, kind)| (file_name(path), *kind == FileKind::Dir))
            .collect();
        self.names = new_names(&old, rule);
        let targets: Vec<PathBuf> = self.targets().map(|target| on_disk(&target)).collect();
        let mut wanted: HashMap<&PathBuf, usize> = HashMap::new();
        for target in &targets {
            *wanted.entry(target).or_default() += 1;
        }
        self.issues = self
            .names
            .iter()
            .zip(&old)
            .zip(&targets)
            .map(|((name, (old, _)), target)| {
                if name.text == *old {
                    None
                } else if !is_valid(&name.text) {
                    Some(RenameIssue::Invalid)
                } else if wanted[&target] > 1 || self.others.contains(target) {
                    Some(RenameIssue::Taken)
                } else {
                    None
                }
            })
            .collect();
        self.order = (0..self.files.len()).collect();
        self.order.sort_by_key(|&index| {
            let kept = self.names[index].text == old[index].0;
            (self.issues[index].is_none(), kept)
        });
    }

    /// Where every file ends up, moved or not.
    pub fn targets(&self) -> impl Iterator<Item = PathBuf> + '_ {
        self.files
            .iter()
            .zip(&self.names)
            .map(|((path, _), name)| path.with_file_name(&name.text))
    }

    /// The renames to carry out.
    pub fn pairs(&self) -> Vec<(PathBuf, PathBuf)> {
        self.files
            .iter()
            .map(|(path, _)| path.clone())
            .zip(self.targets())
            .filter(|(from, to)| from != to)
            .collect()
    }

    /// Whether any name holds a number, and any a date.
    pub fn holds(&self) -> (bool, bool) {
        self.files
            .iter()
            .flat_map(|(path, kind)| {
                tokens(split_extension(&file_name(path), *kind == FileKind::Dir).0)
            })
            .fold((false, false), |(number, date), token| {
                (number || token.date.is_none(), date || token.date.is_some())
            })
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Paths the file system takes for one and the same are equal once through here.
fn on_disk(path: &Path) -> PathBuf {
    if cfg!(any(windows, target_os = "macos")) {
        PathBuf::from(path.to_string_lossy().to_lowercase())
    } else {
        path.to_path_buf()
    }
}

/// Name and extension; a folder has none.
fn split_extension(name: &str, folder: bool) -> (&str, &str) {
    match name.rfind('.') {
        Some(dot) if dot > 0 && !folder => name.split_at(dot),
        _ => (name, ""),
    }
}

/// Digits inside a name.
struct Token {
    bytes: Range<usize>,
    /// Year, month and day, when they make a date.
    date: Option<(u32, u32, u32)>,
}

/// Numbers and dates of a name without its extension, in order.
fn tokens(stem: &str) -> Vec<Token> {
    let text = stem.as_bytes();
    let mut tokens = Vec::new();
    let mut at = 0;
    while at < text.len() {
        if !text[at].is_ascii_digit() {
            at += 1;
            continue;
        }
        let date = date_at(text, at);
        let len = date.map_or_else(
            || text[at..].iter().take_while(|b| b.is_ascii_digit()).count(),
            |(len, _)| len,
        );
        tokens.push(Token {
            bytes: at..at + len,
            date: date.map(|(_, date)| date),
        });
        at += len;
    }
    tokens
}

/// Length and value of a date starting at `at`: `2026-03-05`, `05-03-2026` (parted by
/// `-`, `_` or `.`) or `20260305`.
fn date_at(text: &[u8], at: usize) -> Option<(usize, (u32, u32, u32))> {
    let number = |from: usize, len: usize| -> Option<u32> {
        let digits = text.get(at + from..at + from + len)?;
        digits.iter().all(u8::is_ascii_digit).then(|| {
            digits
                .iter()
                .fold(0, |number, digit| number * 10 + u32::from(digit - b'0'))
        })
    };
    let parted = |a: usize, b: usize| {
        [a, b]
            .iter()
            .all(|i| matches!(text.get(at + i), Some(b'-' | b'_' | b'.')))
    };
    let (len, year, month, day) = if parted(4, 7) {
        (10, number(0, 4)?, number(5, 2)?, number(8, 2)?)
    } else if parted(2, 5) {
        (10, number(6, 4)?, number(3, 2)?, number(0, 2)?)
    } else {
        (8, number(0, 4)?, number(4, 2)?, number(6, 2)?)
    };
    let real = (1900..=2100).contains(&year)
        && (1..=12).contains(&month)
        && (1..=31).contains(&day)
        && !text.get(at + len).is_some_and(u8::is_ascii_digit);
    real.then_some((len, (year, month, day)))
}

/// What `rule` makes of names given with whether they belong to a folder.
fn new_names(old: &[(String, bool)], rule: &RenameRule) -> Vec<NewName> {
    let tokens_of = |(name, folder): &(String, bool)| tokens(split_extension(name, *folder).0);
    let first_number = |file: &(String, bool)| {
        tokens_of(file)
            .into_iter()
            .find(|token| token.date.is_none())
            .map(|token| token.bytes)
    };
    // Renumbered names stay aligned: as wide as the longest number, old or new.
    let width = match rule {
        RenameRule::Renumber { start } => old
            .iter()
            .filter_map(first_number)
            .map(|bytes| bytes.len())
            .chain([start
                .saturating_add(old.len().saturating_sub(1))
                .to_string()
                .len()])
            .max()
            .unwrap_or(1),
        _ => 3,
    };
    old.iter()
        .enumerate()
        .map(|(index, file)| {
            let old = file.0.as_str();
            let mut name = NewName::default();
            let mut kept = 0;
            match rule {
                RenameRule::Replace { find, with } if !find.is_empty() => {
                    for (at, part) in old.match_indices(find.as_str()) {
                        name.keep(&old[kept..at]);
                        name.swap(part, with);
                        kept = at + part.len();
                    }
                }
                RenameRule::Replace { .. } => {}
                RenameRule::Prefix(text) => name.swap("", text),
                RenameRule::Suffix(text) => {
                    kept = split_extension(old, file.1).0.len();
                    name.keep(&old[..kept]);
                    name.swap("", text);
                }
                RenameRule::Number { separator } => {
                    name.swap("", &format!("{:0width$}{separator}", index + 1));
                }
                RenameRule::Renumber { start } => {
                    if let Some(bytes) = first_number(file) {
                        name.keep(&old[..bytes.start]);
                        name.swap(
                            &old[bytes.clone()],
                            &format!("{:0width$}", start.saturating_add(index)),
                        );
                        kept = bytes.end;
                    }
                }
                RenameRule::IsoDates => {
                    for token in tokens_of(file) {
                        let Some((year, month, day)) = token.date else {
                            continue;
                        };
                        name.keep(&old[kept..token.bytes.start]);
                        name.swap(
                            &old[token.bytes.clone()],
                            &format!("{year:04}-{month:02}-{day:02}"),
                        );
                        kept = token.bytes.end;
                    }
                }
            }
            name.keep(&old[kept..]);
            name
        })
        .collect()
}
