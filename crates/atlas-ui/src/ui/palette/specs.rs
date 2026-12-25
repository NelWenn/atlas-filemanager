//! What each palette lists for its query.

use super::{
    ItemButton, PaletteItem, PaletteKind, PaletteSection, PaletteSpec, ShortcutHint,
    INITIAL_SELECTION,
};
use crate::app::App;
use crate::input::action::Action;
use crate::input::shortcuts::CommandShortcutPrefs;
use crate::ui::humanize::folder_name;
use crate::ui::icons::AtlasIcon;
use atlas_core::search::fuzzy::{FuzzyScorer, Pattern};
use atlas_core::search::navigation::{
    filename_match_quality, match_path_tokens, normalized_name, path_noise,
};
use atlas_core::search::nucleo_pool::IndexEntry;
use atlas_core::util::display::display_name;
use atlas_model::file_entry::FileKind;
use atlas_model::location::Location;
use atlas_model::pane::PaneId;
use atlas_model::settings::ViewMode;
use gpui::{Context, Keystroke, SharedString};
use std::cmp::Reverse;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How many local matches to include in each query's snapshot.
const GOTO_LIMIT: usize = 100;
/// Most folders, and most files, listed for one query.
const GOTO_SECTION_LIMIT: usize = 25;
/// Recent folders offered before anything is typed.
const GOTO_RECENT_LIMIT: usize = 5;
/// A search that takes longer than this shows what it has found so far, and again each time
/// it has passed.
const GOTO_PATIENCE: Duration = Duration::from_millis(120);

/// Ranked entries, and whether the files come before the folders.
type GotoPage = (Vec<IndexEntry>, bool);

/// How well the page of a [`GotoSnapshot`] answers its query.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
enum Answer {
    /// Not yet: it is still the page of the previous query.
    #[default]
    Awaited,
    /// With what the search has found so far.
    Partial,
    /// For good.
    Final,
}

/// What already has the name, or the path, that the query spells out.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
enum Typed {
    /// The disk has not said yet.
    #[default]
    Unknown,
    /// Nothing, and nothing can be created there.
    Nowhere,
    /// Nothing yet: the name is free in its folder.
    Free,
    File,
    Folder,
}

impl Typed {
    /// Asks the disk: never call it while rendering.
    fn probe(path: &Path) -> Self {
        match std::fs::metadata(path) {
            Ok(found) if found.is_dir() => Self::Folder,
            Ok(_) => Self::File,
            Err(_) if path.parent().is_some_and(Path::is_dir) => Self::Free,
            Err(_) => Self::Nowhere,
        }
    }
}

/// The file search for one query.
///
/// Its sources answer together, and the ranked page is then frozen: neither the order of the
/// categories nor the rows under the selection move until the next keystroke. That keystroke
/// leaves the page in place until its own answer is there, so typing never flashes an empty
/// panel. A scope or hidden-files change drops it: those rows would be from a different index
/// entirely.
#[derive(Default)]
pub(crate) struct GotoSnapshot {
    key: Option<(String, PathBuf, bool, bool)>,
    page: Option<GotoPage>,
    answer: Answer,
    /// When the query, or its page, last changed.
    since: Option<Instant>,
    typed: Typed,
}

impl GotoSnapshot {
    /// Returns whether the query is a new one.
    fn prepare(&mut self, query: &str, root: &Path, scoped: bool, show_hidden: bool) -> bool {
        let key = (query.to_owned(), root.to_path_buf(), scoped, show_hidden);
        if self.key.as_ref() == Some(&key) {
            return false;
        }
        let same_index = self
            .key
            .as_ref()
            .is_some_and(|old| old.1 == key.1 && old.2 == key.2 && old.3 == key.3);
        *self = Self {
            // Fast typing: keep the last page that was actually published.
            page: self.page.take().filter(|_| same_index),
            key: Some(key),
            since: Some(Instant::now()),
            ..Self::default()
        };
        true
    }

    pub(crate) fn is_pending(&self) -> bool {
        self.answer != Answer::Final
    }

    /// Whether the search has gone on long enough to show what it has found so far.
    pub(crate) fn is_overdue(&self) -> bool {
        self.is_pending()
            && self
                .since
                .is_some_and(|since| since.elapsed() >= GOTO_PATIENCE)
    }

    /// `choosing`: the selection has left the first row, so the rows must not move under it.
    fn publish(&mut self, page: GotoPage, complete: bool, choosing: bool) {
        if !self.is_pending() {
            return;
        }
        if self.answer == Answer::Awaited || !choosing {
            self.page = Some(page);
        }
        self.answer = if complete {
            Answer::Final
        } else {
            Answer::Partial
        };
        self.since = Some(Instant::now());
    }
}

/// One command-palette entry: a stable id (for pinning), display strings, and
/// both the runtime `Action` to run and the gpui action whose live keybinding
/// is shown at the end of the row.
struct CommandDef {
    id: String,
    title: String,
    description: std::borrow::Cow<'static, str>,
    icon: AtlasIcon,
    action: Action,
    aliases: Vec<String>,
}

/// Commands under a stable section id and its title.
type CommandGroup = (&'static str, SharedString, Vec<CommandDef>);

/// A query as loose letters, for names, and as words, for sentences: the letters of almost
/// any query are scattered somewhere in a sentence.
struct CommandQuery {
    letters: Pattern,
    words: Pattern,
}

impl CommandQuery {
    fn parse(query: &str) -> Option<Self> {
        let words: Vec<_> = query.split_whitespace().map(|w| format!("'{w}")).collect();
        Some(Self {
            letters: FuzzyScorer::parse_pattern(query)?,
            words: FuzzyScorer::parse_pattern(&words.join(" "))?,
        })
    }

    /// A name counts for more than another name, an id or the sentence that explains it.
    fn score(&self, def: &CommandDef, scorer: &mut FuzzyScorer) -> Option<u32> {
        let mut score = |pattern, text: &str, handicap| {
            let score = scorer.score_pattern(pattern, text)?;
            Some(score.saturating_sub(handicap).max(1))
        };
        score(&self.letters, &elided(&def.title), 0)
            .or_else(|| {
                let mut aliases = def.aliases.iter();
                aliases.find_map(|alias| score(&self.letters, alias, 5))
            })
            .or_else(|| score(&self.letters, &def.id, 10))
            .or_else(|| score(&self.words, &def.description, 15))
    }
}

/// "l’onglet" begins with "onglet" just as "onglet" does.
fn elided(title: &str) -> String {
    title.replace(['\'', '’'], " ")
}

impl CommandDef {
    fn new(
        id: &str,
        title: impl Into<String>,
        description: impl Into<std::borrow::Cow<'static, str>>,
        icon: AtlasIcon,
        action: Action,
    ) -> Self {
        let raw_title = title.into();
        let (title, keywords) = raw_title.split_once('^').unwrap_or((&raw_title, ""));
        Self {
            id: id.to_string(),
            title: title.trim().to_owned(),
            description: description.into(),
            icon,
            action,
            aliases: keywords
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect(),
        }
    }

    fn with_aliases(mut self, aliases: &[&'static str]) -> Self {
        self.aliases
            .extend(aliases.iter().map(|alias| (*alias).to_owned()));
        self
    }

    /// Convert into a palette row: the star pins/unpins, the shortcut is the
    /// live keybinding for the associated gpui action.
    fn item(&self, pinned: bool, keys: Option<Keystroke>, recording: bool) -> PaletteItem {
        let mut item = PaletteItem::new(self.title.clone(), self.action.clone());
        item.icon = Some(self.icon);
        if !self.description.is_empty() {
            item.description = Some(self.description.clone().into());
        }
        if crate::input::commands::command_remappable(&self.id) {
            item.shortcut = Some(ShortcutHint::Command {
                id: self.id.clone(),
                keys,
                recording,
            });
        }
        item.buttons.push(ItemButton {
            id: "pin",
            icon: if pinned {
                AtlasIcon::StarFill
            } else {
                AtlasIcon::Star
            },
            tooltip: if pinned {
                rust_i18n::t!("palette_unpin_quick").into()
            } else {
                rust_i18n::t!("palette_pin_quick").into()
            },
            keys: None,
            action: Action::ToggleCommandPin(self.id.clone()),
            closes_palette: false,
        });
        item
    }
}

impl App {
    pub(crate) fn pinned_header_commands(
        &self,
        cx: &gpui::App,
    ) -> Vec<(String, String, AtlasIcon)> {
        if self.state.profiles.active().pinned_commands.is_empty() {
            return Vec::new();
        }
        // Asked at each frame. Two selected items are enough to name and sort the commands.
        let tab = self
            .state
            .active_tab_state()
            .zip(self.state.active_tab_data());
        let selected = tab.map(|(state, tab)| state.selected_entries(&tab.view_mode));
        let selected = selected.unwrap_or_default().into_iter().take(2);
        let groups = self.command_groups(selected.map(|entry| entry.path()).collect(), cx);
        self.state
            .profiles
            .active()
            .pinned_commands
            .iter()
            .filter_map(|id| {
                groups
                    .iter()
                    .flat_map(|(_, _, defs)| defs)
                    .find(|def| &def.id == id)
                    .map(|def| (def.id.clone(), def.title.clone(), def.icon))
            })
            .collect()
    }

    pub(crate) fn run_pinned_header_command(
        &mut self,
        pane: atlas_model::pane::TabId,
        id: &str,
        cx: &gpui::App,
    ) {
        self.activate_tab(pane);
        // Resolve after focus changes so pane IDs, selections and paths belong
        // to the clicked panel, including context-sensitive shell operations.
        let action = self
            .command_groups(self.state.selected_paths(), cx)
            .into_iter()
            .flat_map(|(_, _, defs)| defs)
            .find(|def| def.id == id)
            .map(|def| def.action);
        if let Some(action) = action {
            self.process_actions(vec![action]);
        }
    }
}

#[cfg(test)]
mod command_tests {
    use super::*;

    #[test]
    fn letters_find_names_but_only_words_find_sentences() {
        let def = |title: &str, sentence: &'static str| {
            CommandDef::new(
                "x.y",
                title,
                sentence,
                AtlasIcon::Plus,
                Action::NewTabFocused,
            )
        };
        let mut scorer = FuzzyScorer::new();
        let mut score = |query: &str, def: &CommandDef| {
            CommandQuery::parse(query).and_then(|query| query.score(def, &mut scorer))
        };
        let extensions = def("Extensions", "Parcourez, installez, activez ou désactivez.");
        assert_eq!(score("zzz", &extensions), None);
        assert!(score("etn", &extensions).is_some());
        assert!(score("installez", &extensions).is_some());
        // An elided article does not hide the word behind it.
        let close = score("onglet", &def("Fermer l’onglet", ""));
        assert_eq!(close, score("onglet", &def("Fermer un onglet", "")));
    }

    #[test]
    fn inline_keywords_are_searchable_but_never_displayed() {
        let command = CommandDef::new(
            "create",
            "Crear Carpeta^nueva, directorio,,mkdir",
            "",
            AtlasIcon::Plus,
            Action::CreateFolderFocused,
        )
        .with_aliases(&["folder"]);
        assert_eq!(command.title, "Crear Carpeta");
        assert_eq!(command.aliases, ["nueva", "directorio", "mkdir", "folder"]);
        assert_eq!(
            command.item(false, None, false).title.as_ref(),
            "Crear Carpeta"
        );
    }
}

/// Entries listed under one title, or on their own without it.
fn section(
    id: &'static str,
    title: Option<std::borrow::Cow<'static, str>>,
    items: Vec<PaletteItem>,
) -> PaletteSection {
    PaletteSection {
        id,
        title: title.map(Into::into),
        items,
    }
}

/// Folders, files, and what only its path matches: its name would not say why it is there.
/// Once a name answers the query, letters scattered over a path are no answer at all.
fn by_kind(items: Vec<(bool, PaletteItem)>) -> [Vec<PaletteItem>; 3] {
    let named = items.iter().any(|(_, item)| !item.highlight.is_empty());
    let mut kinds = [Vec::new(), Vec::new(), Vec::new()];
    for (is_dir, item) in items {
        let kind = match (
            item.highlight.is_empty(),
            item.description_highlight.is_empty(),
        ) {
            (true, true) if named => continue,
            (true, false) if named => 2,
            _ => usize::from(!is_dir),
        };
        if kinds[kind].len() < GOTO_SECTION_LIMIT {
            kinds[kind].push(item);
        }
    }
    kinds
}

/// The same place, whatever the case it was typed in.
fn same_path(a: &Path, b: &Path) -> bool {
    a == b || a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
}

/// If the query starts with an absolute path, split it at the last separator
/// into (base dir, needle): "C:\dev\atl" → ("C:\dev", "atl"). The fuzzy
/// index is then scoped to the base dir.
fn split_query_base(query: &str) -> Option<(PathBuf, String)> {
    let q = query.trim_start();
    let expanded = dirs::home_dir().and_then(|home| expand_home_query(q, &home));
    let q = expanded.as_deref().unwrap_or(q);
    let bytes = q.as_bytes();
    let absolute = q.starts_with('/')
        || q.starts_with("\\\\")
        || (bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && (bytes[2] == b'\\' || bytes[2] == b'/'));
    if !absolute {
        return None;
    }
    let pos = q.rfind(['/', '\\'])?;
    let (base, rest) = q.split_at(pos + 1);
    let folder = base.trim_end_matches(['/', '\\']);
    // A root is nothing without its separator: "/", "C:\".
    let rooted = folder.is_empty() || folder.ends_with(':');
    let base = if rooted { base } else { folder };
    Some((PathBuf::from(base), rest.to_string()))
}

fn expand_home_query(query: &str, home: &Path) -> Option<String> {
    let rest = if query == "~" {
        ""
    } else {
        query
            .strip_prefix("~/")
            .or_else(|| query.strip_prefix("~\\"))?
    };
    let rest = if !cfg!(windows) && rest.contains('\\') {
        rest.replace('\\', "/")
    } else {
        rest.to_string()
    };
    Some(format!(
        "{}{}{}",
        home.display(),
        std::path::MAIN_SEPARATOR,
        rest
    ))
}

/// What a query means as a path: a name inside `root`, or `root` itself.
fn spelled_path(root: &Path, needle: &str) -> PathBuf {
    match needle.trim() {
        "" => root.to_path_buf(),
        name => root.join(name),
    }
}

fn merge_goto_entries(mut local: Vec<IndexEntry>, service: Vec<IndexEntry>) -> Vec<IndexEntry> {
    let mut paths = std::collections::HashSet::new();
    local.extend(service);
    local.retain(|entry| paths.insert(entry.path.clone()));
    local
}

/// The folder an entry lies in, from the name of the home folder on when it is inside.
fn goto_location_label(path: &Path, home: Option<&Path>) -> String {
    let folder = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(path);
    #[cfg(feature = "ui-lab")]
    if let Some(folder) = crate::ui::preview_lab::shots::windows_path(folder) {
        return folder;
    }
    let home = home.filter(|home| folder.starts_with(home));
    home.and_then(Path::parent)
        .and_then(|users| folder.strip_prefix(users).ok())
        .unwrap_or(folder)
        .to_string_lossy()
        .into_owned()
}

/// How well a name answers, the best first: it holds what was typed, it is not buried among
/// the files of an app, then it is or starts with it.
fn name_rank(name: &str, needle: &str, noise: u8) -> (Reverse<u8>, u8, Reverse<u8>) {
    let quality = filename_match_quality(name, needle);
    (Reverse(quality.min(2)), noise, Reverse(quality))
}

/// Familiar locations break ties between equally relevant user folders. Exact
/// names still win over a recently visited but only approximate match.
fn goto_familiarity(
    path: &Path,
    current: &Path,
    bookmarks: &[PathBuf],
    recent: &[PathBuf],
) -> usize {
    if path == current {
        0
    } else if bookmarks.iter().any(|bookmark| bookmark == path) {
        1
    } else if let Some(index) = recent.iter().rev().position(|folder| folder == path) {
        2 + index
    } else if path.starts_with(current) {
        2 + recent.len()
    } else {
        3 + recent.len()
    }
}

#[cfg(test)]
mod goto_query_tests {
    use super::*;

    #[test]
    fn a_location_starts_at_the_home_folder_and_omits_the_name() {
        let users = Path::new("disk").join("Users");
        let home = users.join("finder-test");
        let label = |path: PathBuf| goto_location_label(&path, Some(&home));
        let git = Path::new("finder-test").join("developer").join("git");
        assert_eq!(Path::new(&label(users.join(&git).join("OS Vida"))), git);
        assert_eq!(label(home.join("pexer")), "finder-test");
        let elsewhere = Path::new("other").join("Projects");
        assert_eq!(Path::new(&label(elsewhere.join("egui-app"))), elsewhere);
        assert_eq!(Path::new(&label(home.clone())), users);
    }

    #[test]
    fn what_only_its_path_matches_comes_last_unless_it_is_all_there_is() {
        let item = |name: &str, named: bool| {
            let mut item = PaletteItem::new(name.to_owned(), Action::ClosePalette);
            item.highlight.extend(named.then_some(0..1));
            item.description_highlight.extend((!named).then_some(0..1));
            item
        };
        let scattered = || PaletteItem::new("Application Shortcuts", Action::ClosePalette);
        let names = |kinds: [Vec<PaletteItem>; 3]| {
            kinds.map(|items| {
                items
                    .iter()
                    .map(|item| item.title.clone())
                    .collect::<Vec<_>>()
            })
        };
        let found = vec![
            (true, item("Projects", true)),
            (true, item("Photos", false)),
            (true, scattered()),
            (false, item("prototype.py", true)),
        ];
        assert_eq!(
            names(by_kind(found)),
            [vec!["Projects"], vec!["prototype.py"], vec!["Photos"]]
        );
        let found = vec![(true, scattered()), (false, item("notes.md", false))];
        assert_eq!(
            names(by_kind(found)),
            [vec!["Application Shortcuts"], vec!["notes.md"], vec![]]
        );
    }

    #[test]
    fn home_paths_scope_partial_folder_names() {
        let home = Path::new("C:\\Users\\finder-test");
        for query in ["~\\developer\\git\\pexer", "~/developer/git/pexer"] {
            let expanded = expand_home_query(query, home).unwrap();
            let (base, needle) = split_query_base(&expanded).unwrap();
            assert_eq!(base, home.join("developer").join("git"));
            assert_eq!(needle, "pexer");
        }
    }

    #[test]
    fn home_root_and_trailing_separator_have_empty_needles() {
        let home = Path::new("C:\\Users\\finder-test");
        for query in ["~", "~/", "~\\"] {
            let expanded = expand_home_query(query, home).unwrap();
            let (base, needle) = split_query_base(&expanded).unwrap();
            assert_eq!(base, home);
            assert!(needle.is_empty());
        }
    }

    #[test]
    fn a_typed_path_keeps_the_separator_of_its_root() {
        for (query, base, needle) in [
            ("C:\\Users", "C:\\", "Users"),
            ("C:\\dev\\atl", "C:\\dev", "atl"),
            ("/", "/", ""),
            ("/usr/lo", "/usr", "lo"),
        ] {
            assert_eq!(
                split_query_base(query),
                Some((base.into(), needle.into())),
                "{query}"
            );
        }
    }

    #[test]
    fn filename_queries_and_named_users_are_not_home_paths() {
        let home = Path::new("C:\\Users\\finder-test");
        for query in ["egui", "~someone/developer", "file~name"] {
            assert!(expand_home_query(query, home).is_none());
            assert!(split_query_base(query).is_none());
        }
    }

    fn folder(path: &str) -> IndexEntry {
        IndexEntry {
            path: path.into(),
            is_dir: true,
        }
    }

    /// First path of the page, and how many it lists.
    fn page(snapshot: &GotoSnapshot) -> Option<(&Path, usize)> {
        let (entries, _) = snapshot.page.as_ref()?;
        Some((&entries.first()?.path, entries.len()))
    }

    #[test]
    fn published_results_and_category_order_stay_frozen_until_the_query_changes() {
        let root = Path::new("home");
        let mut snapshot = GotoSnapshot::default();
        assert!(snapshot.prepare("downloads", root, false, false));
        let entries = vec![folder("home/Downloads"), folder("other/Downloads")];
        snapshot.publish((entries, false), true, false);
        for _ in 0..10 {
            assert!(!snapshot.prepare("downloads", root, false, false));
            // Simulate a late source with different counts and a better score.
            snapshot.publish((vec![folder("new/Downloads")], true), true, false);
            assert_eq!(page(&snapshot), Some((Path::new("home/Downloads"), 2)));
            assert!(snapshot.page.as_ref().is_some_and(|page| !page.1));
            assert!(!snapshot.is_pending());
        }
        assert!(snapshot.prepare("download", root, false, false));
        assert!(snapshot.is_pending());
        snapshot.publish((vec![folder("new/Downloads")], true), true, false);
        assert_eq!(page(&snapshot), Some((Path::new("new/Downloads"), 1)));
        assert!(snapshot.page.as_ref().is_some_and(|page| page.1));
    }

    #[test]
    fn previous_page_stays_visible_while_the_next_query_is_pending() {
        let root = Path::new("home");
        let mut snapshot = GotoSnapshot::default();
        snapshot.prepare("dow", root, false, false);
        assert!(snapshot.page.is_none());
        snapshot.publish((vec![folder("home/Downloads")], false), true, false);
        snapshot.prepare("down", root, false, false);
        assert!(snapshot.is_pending());
        assert_eq!(page(&snapshot), Some((Path::new("home/Downloads"), 1)));
        // Typing again before an answer keeps the last published page.
        snapshot.prepare("downl", root, false, false);
        assert_eq!(page(&snapshot), Some((Path::new("home/Downloads"), 1)));
        snapshot.publish((vec![folder("home/Downloads/new")], false), true, false);
        assert_eq!(page(&snapshot), Some((Path::new("home/Downloads/new"), 1)));
        // A different scope never shows rows from another index.
        snapshot.prepare("downl", Path::new("other"), false, false);
        assert!(snapshot.page.is_none());
    }

    #[test]
    fn a_long_search_fills_in_but_never_under_the_selection() {
        let root = Path::new("home");
        let mut snapshot = GotoSnapshot::default();
        snapshot.prepare("pro", root, false, false);
        snapshot.publish((vec![folder("home/a")], false), false, false);
        snapshot.publish((vec![folder("home/b")], false), false, false);
        assert!(snapshot.is_pending());
        assert_eq!(page(&snapshot), Some((Path::new("home/b"), 1)));
        // The user is among the rows: neither a longer nor the last page replaces them.
        snapshot.publish((vec![folder("home/c")], false), false, true);
        snapshot.publish((vec![folder("home/d")], false), true, true);
        assert!(!snapshot.is_pending());
        assert_eq!(page(&snapshot), Some((Path::new("home/b"), 1)));
    }

    #[test]
    fn empty_results_are_final_and_scope_or_filter_changes_start_a_new_snapshot() {
        let root = Path::new("home");
        let other = Path::new("other");
        let mut snapshot = GotoSnapshot::default();
        snapshot.prepare("missing", root, false, false);
        snapshot.publish(Default::default(), true, false);
        snapshot.prepare("missing", root, false, false);
        assert!(!snapshot.is_pending());
        for (scoped, show_hidden) in [(false, false), (true, false), (true, true)] {
            snapshot.prepare("missing", other, scoped, show_hidden);
            assert!(snapshot.is_pending());
            snapshot.publish(Default::default(), true, false);
        }
    }

    #[test]
    fn a_name_is_free_only_where_nothing_has_it_and_its_folder_exists() {
        let here = Path::new(env!("CARGO_MANIFEST_DIR"));
        for (name, typed) in [
            ("src", Typed::Folder),
            ("Cargo.toml", Typed::File),
            ("not there", Typed::Free),
            ("not there/either", Typed::Nowhere),
        ] {
            assert_eq!(Typed::probe(&spelled_path(here, name)), typed, "{name}");
        }
        assert_eq!(spelled_path(here, " "), here);
        assert!(same_path(Path::new("home/Été"), Path::new("home/été")));
    }

    #[test]
    fn service_matches_never_hide_a_fresh_local_folder() {
        let entries = merge_goto_entries(
            vec![folder("developer/git/pexer"), folder("developer/git/pexer")],
            vec![
                folder("node_modules/duplexer"),
                folder("developer/git/pexer"),
            ],
        );
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].path, Path::new("developer/git/pexer"));
    }

    #[test]
    fn literal_names_lead_weak_fuzzy_matches() {
        assert!(
            filename_match_quality("pexer", "pexer") > filename_match_quality("duplexer", "pexer")
        );
        assert!(
            filename_match_quality("egui-app", "egui")
                > filename_match_quality("bevy_egui", "egui")
        );
        assert!(
            filename_match_quality("bevy_egui", "egui")
                > filename_match_quality("registry_utils", "egui")
        );
        assert_eq!(filename_match_quality("Egui", "egui"), 4);
        // The report of the open folder, not a folder of some installer.
        let report = name_rank("Rapport annuel.pdf", "rapp", 0);
        assert!(report < name_rank("vs_bootstrapper_d15", "rapp", 1));
        assert!(report < name_rank("Mes rapports", "rapp", 0));
        assert_eq!(report, name_rank("Rapports", "rapp", 0));
        assert_eq!(filename_match_quality("Présentation.pptx", "present"), 3);
        assert_eq!(filename_match_quality("egui", "Egui"), 1);
    }

    #[test]
    fn familiar_projects_precede_other_copies_of_the_same_folder_name() {
        let current = Path::new("home/developer");
        let bookmarks = vec!["home/projects/OS Vida".into()];
        let recent = vec!["home/old/OS Vida".into(), "home/work/OS Vida".into()];
        let mut paths = vec![
            Path::new("other/OS Vida"),
            Path::new("home/old/OS Vida"),
            Path::new("home/work/OS Vida"),
            Path::new("home/projects/OS Vida"),
            current,
        ];
        paths.sort_by_key(|path| goto_familiarity(path, current, &bookmarks, &recent));
        assert_eq!(
            paths,
            vec![
                current,
                Path::new("home/projects/OS Vida"),
                Path::new("home/work/OS Vida"),
                Path::new("home/old/OS Vida"),
                Path::new("other/OS Vida")
            ]
        );
    }
}

/// One remappable command as listed by the settings shortcut editor.
pub(crate) struct ShortcutCommand {
    pub id: &'static str,
    pub title: SharedString,
    pub group: SharedString,
    pub keywords: String,
}

impl App {
    /// Every remappable command, titled like the palette shows it. Commands
    /// the palette doesn't list (cursor movement…) get a title from their id.
    pub(crate) fn shortcut_commands(&self, cx: &gpui::App) -> Vec<ShortcutCommand> {
        let mut titled = std::collections::HashMap::new();
        for (_, group, commands) in self.command_groups(self.state.selected_paths(), cx) {
            for command in commands {
                titled.entry(command.id.clone()).or_insert_with(|| {
                    (
                        SharedString::from(command.title.clone()),
                        group.clone(),
                        command.aliases.join(" "),
                    )
                });
            }
        }
        crate::input::commands::COMMANDS
            .iter()
            .filter(|meta| meta.remappable)
            .map(|meta| match titled.remove(meta.id) {
                Some((title, group, keywords)) => ShortcutCommand {
                    id: meta.id,
                    title,
                    group,
                    keywords,
                },
                None => {
                    let (group, name) = meta.id.split_once('.').unwrap_or(("", meta.id));
                    let mut name = name.replace('-', " ");
                    if let Some(first) = name.get(..1) {
                        name = first.to_uppercase() + &name[1..];
                    }
                    let mut group = group.to_string();
                    if let Some(first) = group.get(..1) {
                        group = first.to_uppercase() + &group[1..];
                    }
                    ShortcutCommand {
                        id: meta.id,
                        title: name.into(),
                        group: group.into(),
                        keywords: meta.id.to_string(),
                    }
                }
            })
            .collect()
    }

    pub(crate) fn shortcut_conflict_message(&self, cx: &gpui::App) -> Option<String> {
        let id = self.command_shortcut_conflict.as_ref()?;
        let title = self
            .command_groups(self.state.selected_paths(), cx)
            .into_iter()
            .flat_map(|(_, _, commands)| commands)
            .find(|command| command.id == *id)
            .map_or_else(|| id.clone(), |command| command.title);
        Some(rust_i18n::t!("shortcut_conflict", command = title).to_string())
    }

    /// The tabs a palette opens things among.
    pub(super) fn focused_tabs(&self) -> PaneId {
        let focused = self.state.focused_tile;
        self.state
            .find_tabs_container(focused)
            .or_else(|| self.state.find_any_tabs_container())
            .unwrap_or(focused)
    }

    /// File search. Before anything is typed: the folders visited last. Then the files and
    /// folders with a matching name or, in contents mode, the files that contain the query.
    pub(crate) fn goto_spec(&mut self, cx: &mut Context<Self>) -> PaletteSpec {
        let contents = self.state.profiles.active().search_in_content;
        let query = self.state.overlay.goto_state.query.trim().to_owned();
        if self
            .goto_service_inflight
            .as_deref()
            .is_some_and(|inflight| inflight != query || contents)
        {
            self.goto_service_generation
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            self.goto_service_inflight = None;
        }

        let mut spec = PaletteSpec::new("goto-bar", PaletteKind::Goto, Vec::new());
        spec.contents = Some(contents);
        if contents || query.is_empty() {
            self.goto_snapshot = Default::default();
        }
        if query.is_empty() {
            let current = self.goto_default_root();
            let items = self
                .recent_folders()
                .into_iter()
                .rev()
                .filter(|folder| *folder != current)
                .take(GOTO_RECENT_LIMIT)
                .map(|folder| self.goto_item(folder_name(&folder), folder, true, ""))
                .collect();
            let title = rust_i18n::t!("palette_sec_recent");
            spec.sections.push(section("recent", Some(title), items));
            spec.empty_text = None;
        } else if contents {
            let found: Vec<_> = self
                .content_results
                .iter()
                .take(GOTO_LIMIT)
                .cloned()
                .collect();
            let items = found
                .into_iter()
                .map(|path| self.goto_item(display_name(&path), path, false, ""))
                .collect();
            spec.sections.push(section("contents", None, items));
            if self.content_results_gen != self.content_gen {
                spec.empty_text = Some(rust_i18n::t!("palette_searching").into());
            }
        } else {
            self.goto_names(&query, &mut spec, cx);
        }
        spec.sections.retain(|section| !section.items.is_empty());
        spec
    }

    /// Files and folders by name: around the folder in front, or inside the one an absolute
    /// path leads to ("C:\dev\" + needle).
    fn goto_names(&mut self, query: &str, spec: &mut PaletteSpec, cx: &mut Context<Self>) {
        let (root, needle, scoped) = self.goto_scope(query);
        let spelled = spelled_path(&root, &needle);
        if self
            .goto_snapshot
            .prepare(query, &root, scoped, self.state.settings.show_hidden)
        {
            self.probe_spelled_path(spelled.clone(), cx);
            // Only this view has seen the keystroke; the matcher is driven by the app's loop.
            crate::ui_wake::wake();
        }

        let service = self
            .goto_service_cache
            .as_ref()
            .filter(|(cached, ..)| !scoped && cached == query)
            .map(|(_, entries, _)| entries.clone());
        if self.state.overlay.show_goto_bar
            && !scoped
            && self.goto_snapshot.is_pending()
            && service.is_none()
            && self.goto_service_inflight.as_deref() != Some(query)
            && self.goto_service_failed.as_deref() != Some(query)
        {
            self.request_goto_service(query);
        }

        // A persisted service index can miss newer folders that the live
        // local walk already found. Keep both sources, with one row per path.
        self.ensure_goto_index(root.clone(), scoped);
        if self.goto_snapshot.is_pending() {
            self.nucleo.set_pattern(&normalized_name(&needle, true));
            self.nucleo.tick();
            // A new scoped index, a failed service query, or an empty service
            // reply cannot answer the query on its own: wait for the local walk
            // and matcher to finish so newly created or unindexed folders still
            // appear, including the empty-directory case.
            let local_ready = if service.as_ref().is_some_and(|entries| !entries.is_empty()) {
                !self.nucleo.is_pending()
            } else {
                self.nucleo.is_complete()
            };
            let complete = local_ready && self.goto_service_inflight.is_none();
            if complete || (self.goto_snapshot.is_overdue() && !self.nucleo.is_pending()) {
                let entries = merge_goto_entries(
                    self.nucleo.results(GOTO_LIMIT),
                    service.map_or_else(Vec::new, |entries| entries.to_vec()),
                );
                let page = self.rank_goto(entries, &needle, scoped.then_some(root.as_path()));
                let choosing = !matches!(
                    self.state.overlay.goto_state.selected_idx,
                    0 | INITIAL_SELECTION
                );
                self.goto_snapshot.publish(page, complete, choosing);
            }
        }

        let page = self.goto_snapshot.page.clone();
        if self.goto_snapshot.answer == Answer::Awaited {
            spec.waiting = true;
            spec.live = page.is_some_and(|(entries, _)| !entries.is_empty());
            return;
        }
        let (mut entries, mut files_first) = page.unwrap_or_default();

        // What the query spells out comes first, and once.
        let typed = self.goto_snapshot.typed;
        let exists = matches!(typed, Typed::File | Typed::Folder);
        if exists {
            let listed = entries
                .iter()
                .position(|entry| same_path(&entry.path, &spelled));
            let entry = listed.map_or_else(
                || IndexEntry {
                    path: spelled.clone(),
                    is_dir: typed == Typed::Folder,
                },
                |at| entries.remove(at),
            );
            files_first = !entry.is_dir;
            entries.insert(0, entry);
        }
        let (places, named) = if scoped {
            (Vec::new(), false)
        } else {
            self.goto_places(&needle)
        };
        entries.retain(|entry| !places.iter().any(|(path, _)| same_path(path, &entry.path)));

        let items = entries.into_iter().map(|entry| {
            let name = display_name(&entry.path);
            let item = self.goto_item(name, entry.path, entry.is_dir, &needle);
            (entry.is_dir, item)
        });
        let [folders, files, others] = by_kind(items.collect());
        let title = rust_i18n::t!("palette_sec_folders");
        spec.sections.push(section("dirs", Some(title), folders));
        let title = rust_i18n::t!("palette_sec_files");
        let at = usize::from(!files_first);
        spec.sections
            .insert(at, section("files", Some(title), files));
        let title = rust_i18n::t!("palette_sec_others");
        spec.sections.push(section("others", Some(title), others));
        let at = match (named, exists) {
            (true, false) => 0,
            (true, true) => 1,
            // Only a related word leads there.
            (false, _) => spec.sections.len(),
        };
        let title = rust_i18n::t!("palette_sec_places");
        let places = places.into_iter().map(|(_, item)| item).collect();
        spec.sections
            .insert(at, section("places", Some(title), places));

        // Offered only once results settle; before that it would sit alone
        // at the top and get pushed down when the matches arrive.
        let name = needle.trim();
        if typed == Typed::Free && !self.goto_snapshot.is_pending() && !name.is_empty() {
            let place = goto_location_label(&spelled, dirs::home_dir().as_deref());
            let create = |title: std::borrow::Cow<'static, str>, action, is_dir| {
                let mut item = PaletteItem::new(title, action);
                item.file_icon = Some(Self::file_icon_ref_for_path(spelled.clone(), is_dir));
                item.description = Some(place.clone().into());
                item
            };
            let (parent, name) = (root, name.to_owned());
            let items = vec![
                create(
                    rust_i18n::t!("palette_create_folder", name = name),
                    Action::CreateFolder {
                        parent: parent.clone(),
                        name: name.clone(),
                    },
                    true,
                ),
                create(
                    rust_i18n::t!("palette_create_file", name = name),
                    Action::CreateFile { parent, name },
                    false,
                ),
            ];
            let title = rust_i18n::t!("palette_sec_create");
            spec.sections.push(section("create", Some(title), items));
        }

        if self.goto_snapshot.is_pending() {
            spec.empty_text = Some(rust_i18n::t!("palette_searching").into());
        }
        // Whether the name is free decides what there is to list.
        spec.waiting =
            typed == Typed::Unknown && spec.sections.iter().all(|section| section.items.is_empty());
        spec.live = !spec.waiting;
    }

    /// Asks the Windows search service for its best folders and files, on a worker.
    fn request_goto_service(&mut self, query: &str) {
        let gen = self
            .goto_service_generation
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            + 1;
        self.goto_service_inflight = Some(query.to_string());
        let query_str = query.to_string();
        let tx = self.tx.clone();
        let gen_arc = self.goto_service_generation.clone();
        self.rt.spawn(async move {
            let mut req = atlas_core::search::SearchQuery::text(&query_str);
            req.generation = gen;
            req.limit = GOTO_SECTION_LIMIT;
            req.interactive = true;
            let request_generation = gen_arc.clone();
            let response = tokio::task::spawn_blocking(move || {
                // Check again when the blocking worker starts so
                // superseded keystrokes never queue service I/O.
                if request_generation.load(std::sync::atomic::Ordering::SeqCst) != gen {
                    return Err(std::io::Error::other("superseded goto query"));
                }
                let backend = atlas_core::search::WindowsServiceBackend::new();
                let mut request = req;
                request.filters.categories = vec![atlas_core::search::SearchCategory::Folder];
                let folders = backend
                    .request(&atlas_core::search::ServiceRequest::Search(request.clone()))?;
                if request_generation.load(std::sync::atomic::Ordering::SeqCst) != gen {
                    return Err(std::io::Error::other("superseded goto query"));
                }
                request.filters.categories = vec![atlas_core::search::SearchCategory::File];
                let files =
                    backend.request(&atlas_core::search::ServiceRequest::Search(request))?;
                let response = match (folders, files) {
                    (
                        atlas_core::search::ServiceResponse::Search(mut folders),
                        atlas_core::search::ServiceResponse::Search(files),
                    ) => {
                        folders.complete &= files.complete;
                        folders.results.extend(files.results);
                        atlas_core::search::ServiceResponse::Search(folders)
                    }
                    (atlas_core::search::ServiceResponse::Error(error), _)
                    | (_, atlas_core::search::ServiceResponse::Error(error)) => {
                        atlas_core::search::ServiceResponse::Error(error)
                    }
                    _ => return Err(std::io::Error::other("unexpected search response")),
                };
                match response {
                    atlas_core::search::ServiceResponse::Search(batch) => {
                        // Validate the small persisted page on the
                        // blocking worker, alongside the pipe I/O.
                        let results = batch
                            .results
                            .into_iter()
                            .filter_map(|r| {
                                let metadata = std::fs::metadata(&r.path).ok()?;
                                Some((r.path, metadata.is_dir()))
                            })
                            .collect();
                        Ok((results, batch.complete))
                    }
                    _ => Err(std::io::Error::other("goto search failed")),
                }
            })
            .await;
            if gen_arc.load(std::sync::atomic::Ordering::SeqCst) != gen {
                return;
            }
            match response {
                Ok(Ok((results, complete))) => {
                    let _ = tx.send(atlas_model::app_state::BgResult::GotoServiceResults {
                        gen,
                        query: query_str.clone(),
                        results,
                        complete,
                    });
                }
                _ => {
                    let _ = tx.send(atlas_model::app_state::BgResult::GotoServiceFailed {
                        gen,
                        query: query_str,
                    });
                }
            }
        });
    }

    /// Best entry first, and whether that puts the files before the folders. `base` is the
    /// folder an absolute query looks in.
    fn rank_goto(
        &mut self,
        mut entries: Vec<IndexEntry>,
        needle: &str,
        base: Option<&Path>,
    ) -> GotoPage {
        let current_root = self.goto_default_root();
        let recent = self.recent_folders();
        let bookmarks: Vec<_> = self
            .state
            .profiles
            .active()
            .bookmarks
            .iter()
            .map(|bookmark| bookmark.path.clone())
            .collect();
        let relative_path = |path: &PathBuf| {
            base.and_then(|base| path.strip_prefix(base).ok())
                .unwrap_or(path.as_path())
                .to_path_buf()
        };
        entries.retain(|entry| {
            let noise = path_noise(&relative_path(&entry.path), needle);
            (base.is_some() || noise < 3) && (self.state.settings.show_hidden || noise < 2)
        });
        let noise: Vec<_> = entries
            .iter()
            .map(|entry| path_noise(&relative_path(&entry.path), needle))
            .collect();
        let familiarity: Vec<_> = entries
            .iter()
            .map(|entry| goto_familiarity(&entry.path, &current_root, &bookmarks, &recent))
            .collect();

        // Name-first re-rank: nucleo scored the whole (relative) path, so
        // a strong match buried in a parent segment can outrank a weak one
        // in the file name. Entries whose *name* matches the needle come
        // first (best name score wins); pure path matches keep their
        // nucleo order after them.
        let names: Vec<String> = entries
            .iter()
            .map(|entry| display_name(&entry.path))
            .collect();
        let name_scores = self
            .fuzzy_scorer
            .scores(needle, names.iter().map(String::as_str));
        // Multi-word queries ("emi pers") match successive path
        // segments; a complete in-order match outranks scattered ones.
        let segment_scores: Vec<Option<u32>> = if needle.split_whitespace().nth(1).is_some() {
            entries
                .iter()
                .map(|e| {
                    let m = match_path_tokens(needle, &relative_path(&e.path).to_string_lossy());
                    m.complete.then_some(m.score)
                })
                .collect()
        } else {
            vec![None; entries.len()]
        };
        let answers: Vec<_> = (0..entries.len())
            .map(|i| {
                (
                    Reverse(segment_scores[i]),
                    name_rank(&names[i], needle, noise[i]),
                )
            })
            .collect();
        let mut order: Vec<usize> = (0..entries.len()).collect();
        order.sort_by(|&a, &b| {
            answers[a]
                .cmp(&answers[b])
                .then_with(|| familiarity[a].cmp(&familiarity[b]))
                .then_with(|| match (name_scores[a], name_scores[b]) {
                    (Some(x), Some(y)) => y.cmp(&x),
                    (Some(_), None) => std::cmp::Ordering::Less,
                    (None, Some(_)) => std::cmp::Ordering::Greater,
                    (None, None) => std::cmp::Ordering::Equal,
                })
                .then_with(|| {
                    entries[a]
                        .path
                        .components()
                        .count()
                        .cmp(&entries[b].path.components().count())
                })
                .then_with(|| entries[a].path.cmp(&entries[b].path))
        });

        // Files go above the folders only when one of them answers better than any folder.
        // This order is frozen with the entries.
        let best = |is_dir| order.iter().find(|&&i| entries[i].is_dir == is_dir);
        let files_first = match (best(false), best(true)) {
            (Some(&file), Some(&folder)) => answers[file] < answers[folder],
            (file, _) => file.is_some(),
        };
        let ranked = order.into_iter().map(|idx| entries[idx].clone()).collect();
        (ranked, files_first)
    }

    /// A file or a folder: Enter opens it, Tab looks inside a folder.
    fn goto_item(
        &mut self,
        name: String,
        path: PathBuf,
        is_dir: bool,
        needle: &str,
    ) -> PaletteItem {
        let (tab, pane) = (self.state.focused_tile, self.focused_tabs());
        let action = if is_dir {
            Action::Navigate {
                tab,
                path: path.clone(),
            }
        } else {
            Action::Open(vec![path.clone()])
        };
        let mut item = PaletteItem::new(name.clone(), action);
        item.file_icon = Some(Self::file_icon_ref_for_path(path.clone(), is_dir));
        let place = goto_location_label(&path, dirs::home_dir().as_deref());
        match self.fuzzy_scorer.match_ranges(needle, &name) {
            Some(ranges) => item.highlight = ranges,
            // The words of the query are spread over the path.
            None => {
                item.highlight = match_path_tokens(needle, &name).ranges;
                item.description_highlight = match_path_tokens(needle, &place).ranges;
            }
        }
        item.description = Some(place.into());

        let mut button = |id, icon, tooltip: std::borrow::Cow<'static, str>, keys, action| {
            item.buttons.push(ItemButton {
                id,
                icon,
                tooltip: tooltip.into(),
                keys,
                action,
                closes_palette: id != "bookmark",
            });
        };
        let mut bookmarks = self.state.profiles.active().bookmarks.iter();
        match bookmarks.position(|bookmark| bookmark.path == path) {
            Some(index) => button(
                "bookmark",
                AtlasIcon::StarFill,
                rust_i18n::t!("sidebar_remove_bookmark"),
                None,
                Action::RemoveBookmark(index),
            ),
            None => button(
                "bookmark",
                AtlasIcon::Star,
                rust_i18n::t!("palette_add_bookmark"),
                None,
                Action::AddBookmark {
                    name,
                    path: path.clone(),
                },
            ),
        }
        if is_dir {
            button(
                "new-tab",
                AtlasIcon::Plus,
                rust_i18n::t!("palette_open_new_tab"),
                None,
                Action::NewTabWithPath {
                    pane,
                    path: path.clone(),
                },
            );
            button(
                "split-right",
                AtlasIcon::SplitHorizontal,
                rust_i18n::t!("palette_open_right_split"),
                Some("secondary-enter"),
                Action::OpenDirInRightSplit {
                    pane,
                    path: path.clone(),
                },
            );
            button(
                "split-bottom",
                AtlasIcon::SplitVertical,
                rust_i18n::t!("palette_open_bottom_split"),
                Some("alt-enter"),
                Action::OpenDirInBottomSplit {
                    pane,
                    path: path.clone(),
                },
            );
        }
        button(
            "new-window",
            AtlasIcon::AppWindow,
            rust_i18n::t!("palette_open_new_window"),
            Some("shift-enter"),
            Action::OpenPathInNewWindow(path.clone()),
        );
        if is_dir {
            item.expand = Some(format!("{}{}", path.display(), std::path::MAIN_SEPARATOR).into());
        }
        item
    }

    /// The usual folders, the bookmarks, the drives and the Recycle Bin that `needle` leads
    /// to. True when one of them goes by that name; the others are only related to it.
    fn goto_places(&mut self, needle: &str) -> (Vec<(PathBuf, PaletteItem)>, bool) {
        const DRIVES: &str = "root pc disks discos disques volumes equipo ordinateur";
        let mut places: Vec<(String, PathBuf, &str, Option<AtlasIcon>)> = Vec::new();
        for (key, _, name, path) in crate::ui::sidebar_rows::place_folders() {
            let related = match key {
                "documents" => "pdf paper docs informe text",
                "pictures" => "photos pics capturas wallpaper img",
                "music" => "sound audio mp3 flac wav",
                "downloads" => "installer setup torrent pkg",
                _ => "",
            };
            places.extend(path.map(|path| (name, path, related, None)));
        }
        let bookmarks = &self.state.profiles.active().bookmarks;
        places.extend(
            bookmarks
                .iter()
                .map(|bookmark| (bookmark.name.clone(), bookmark.path.clone(), "", None)),
        );
        // From memory: the list is refreshed in the background.
        for drive in atlas_core::fs::mounts::list_drives() {
            let glyph = crate::ui::sidebar_rows::drive_icon(&drive);
            let name = crate::ui::humanize::drive_name(&drive);
            places.push((name, drive.mount_point, DRIVES, Some(glyph)));
        }

        let pattern = format!("^{}", needle.replace(' ', "\\ "));
        let begins = |scorer: &mut FuzzyScorer, words: &str| {
            let words = std::iter::once(words).chain(words.split_whitespace());
            scorer.scores(&pattern, words).iter().any(Option::is_some)
        };
        let mut found: Vec<(bool, PathBuf, PaletteItem)> = Vec::new();
        for (name, path, related, glyph) in places {
            // A drive also answers to its letter.
            let named = begins(&mut self.fuzzy_scorer, &name)
                || glyph.is_some()
                    && path
                        .to_string_lossy()
                        .trim_end_matches(['/', '\\'])
                        .eq_ignore_ascii_case(needle);
            // One letter is related to everything.
            if !named && (needle.chars().count() < 2 || !begins(&mut self.fuzzy_scorer, related))
                || found.iter().any(|(_, known, _)| *known == path)
            {
                continue;
            }
            let mut item = self.goto_item(name, path.clone(), true, needle);
            if let Some(glyph) = glyph {
                item.icon = Some(glyph);
                item.file_icon = None;
            }
            found.push((named, path, item));
        }
        if cfg!(any(target_os = "windows", target_os = "linux")) {
            let name = rust_i18n::t!("sidebar_recycle_bin");
            if begins(&mut self.fuzzy_scorer, &name) {
                let mut item = PaletteItem::new(
                    name.clone(),
                    Action::NavigateLocation {
                        tab: self.state.focused_tile,
                        location: Location::RecycleBin,
                    },
                );
                item.icon = Some(AtlasIcon::Trash);
                item.highlight = self
                    .fuzzy_scorer
                    .match_ranges(needle, &name)
                    .unwrap_or_default();
                found.push((true, PathBuf::new(), item));
            }
        }
        found.sort_by_key(|(named, ..)| !named);
        let named = found.first().is_some_and(|(named, ..)| *named);
        let places = found.into_iter().map(|(_, path, item)| (path, item));
        (places.collect(), named)
    }

    /// The folder a query looks in, what it looks for, and whether it says where itself.
    fn goto_scope(&self, query: &str) -> (PathBuf, String, bool) {
        match split_query_base(query) {
            Some((base, needle)) => (base, needle, true),
            None => (self.goto_default_root(), query.to_owned(), false),
        }
    }

    /// Finds out away from the window what already has the name in the query.
    fn probe_spelled_path(&self, path: PathBuf, cx: &mut Context<Self>) {
        let key = self.goto_snapshot.key.clone();
        let answer = cx
            .background_executor()
            .spawn(async move { Typed::probe(&path) });
        cx.spawn(async move |this, cx| {
            let typed = answer.await;
            let _ = this.update(cx, |app, cx| {
                if app.goto_snapshot.key == key {
                    app.goto_snapshot.typed = typed;
                    app.notify_palette(cx);
                }
            });
        })
        .detach();
    }

    /// What Enter opens when no row answers the query: the path it spells out, if there is
    /// one. Asks the disk, so only on a key press.
    pub(super) fn open_typed_path(&self, query: &str) -> Option<Action> {
        if query.is_empty() {
            return None;
        }
        let (root, needle, _) = self.goto_scope(query);
        let path = spelled_path(&root, &needle);
        match Typed::probe(&path) {
            Typed::Folder => Some(Action::Navigate {
                tab: self.state.focused_tile,
                path,
            }),
            Typed::File => Some(Action::Open(vec![path])),
            _ => None,
        }
    }

    /// The default fuzzy scope: the focused tab's directory (home as fallback).
    pub(crate) fn goto_default_root(&self) -> PathBuf {
        self.state
            .active_tab_data()
            .and_then(|td| td.location.fs_dir().map(std::path::Path::to_path_buf))
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("/"))
    }

    /// Re-point the streaming nucleo index at `root` if it isn't there already
    /// (drill-in/out re-indexes; same-root keystrokes don't). A scoped index
    /// walks only that folder (files included, relative haystacks); the
    /// unscoped one is the global folder index.
    fn ensure_goto_index(&mut self, root: PathBuf, scoped: bool) {
        if self.goto_index_root.as_ref() == Some(&(root.clone(), scoped)) {
            return;
        }
        self.nucleo.reset();
        let injector = self.nucleo.injector();
        // These folders are already known to the profile. Make them searchable
        // immediately, even if a disk snapshot is stale or the walk is ongoing.
        let known_paths: Vec<_> = self
            .recent_folders()
            .into_iter()
            .chain(
                self.state
                    .profiles
                    .active()
                    .bookmarks
                    .iter()
                    .map(|bookmark| bookmark.path.clone()),
            )
            .collect();
        let known_root = root.clone();
        let known_injector = injector.clone();
        self.rt.spawn_blocking(move || {
            for path in known_paths {
                if (scoped && !path.starts_with(&known_root)) || !path.is_dir() {
                    continue;
                }
                let display = if scoped {
                    path.strip_prefix(&known_root).unwrap_or(&path)
                } else {
                    &path
                }
                .to_string_lossy()
                .into_owned();
                known_injector.push(
                    atlas_core::search::nucleo_pool::IndexEntry { path, is_dir: true },
                    move |_, cols| {
                        cols[0] = display.as_str().into();
                    },
                );
            }
        });
        if scoped {
            atlas_core::fs::index::build_index_scoped(root.clone(), injector);
        } else {
            let extended = self.goto_extended_index();
            atlas_core::fs::index::build_goto_index(root.clone(), injector, extended);
        }
        self.goto_index_root = Some((root, scoped));
    }

    /// Opt-in (per profile): index every drive and WSL distro for goto.
    pub(crate) fn goto_extended_index(&self) -> bool {
        self.state
            .profiles
            .active()
            .prefs
            .get::<bool>("goto_extended_index")
            .unwrap_or(false)
    }

    /// Flip the per-profile extended goto index (Settings) and rebuild it.
    pub(crate) fn set_goto_extended_index(&mut self, on: bool) {
        self.state
            .profiles
            .active_mut()
            .prefs
            .set("goto_extended_index", &on);
        atlas_core::util::config::save_profiles(&self.state.profiles);
        self.goto_index_root = None;
        self.goto_snapshot = Default::default();
    }

    /// Looks inside the files instead of at their names, or back. The profile remembers it.
    pub(super) fn set_search_in_content(&mut self, on: bool, cx: &mut Context<Self>) {
        self.state.profiles.active_mut().search_in_content = on;
        atlas_core::util::config::save_profiles(&self.state.profiles);
        self.relaunch_content_search(cx);
        self.state.overlay.goto_state.selected_idx = INITIAL_SELECTION;
        cx.notify();
    }

    /// Extension palette: a flat pick-list of strings provided by a WASM
    /// extension; the chosen label is sent back over the reply channel.
    pub(crate) fn ext_palette_spec(&mut self) -> PaletteSpec {
        let query = self.state.overlay.ext_palette_state.query.clone();
        let labels = self.state.overlay.ext_palette_items.clone();
        let items = self
            .fuzzy_scorer
            .rank(&query, labels.iter().map(String::as_str))
            .into_iter()
            .map(|i| {
                let label = labels[i].clone();
                let mut item =
                    PaletteItem::new(label.clone(), Action::SubmitExtPalette(label.clone()));
                item.highlight = self
                    .fuzzy_scorer
                    .match_ranges(&query, &label)
                    .unwrap_or_default();
                item
            })
            .collect();
        let sections = vec![section("ext-options", None, items)];
        PaletteSpec::new("ext-palette", PaletteKind::Ext, sections)
    }

    /// Command palette: every app command grouped into sections, with icons,
    /// descriptions, live shortcuts, and a pinned "Quick" section on top.
    /// A non-empty query fuzzy-ranks within each section, drops empty ones and
    /// re-orders the sections themselves by their best-matching item, so the
    /// most relevant category surfaces first.
    pub(crate) fn command_palette_spec(&mut self, cx: &gpui::App) -> PaletteSpec {
        let groups = self.command_groups(self.state.selected_paths(), cx);
        let pinned = self.state.profiles.active().pinned_commands.clone();
        let shortcuts = self.command_shortcut_prefs();
        let typed = self.state.overlay.palette_state.query.clone();
        let query = CommandQuery::parse(&typed);

        // "Quick": the pinned commands, in the order they were pinned.
        let quick: Vec<&CommandDef> = pinned
            .iter()
            .filter_map(|id| {
                groups
                    .iter()
                    .flat_map(|(_, _, defs)| defs)
                    .find(|def| def.id == *id)
            })
            .collect();
        let quick = ("quick", rust_i18n::t!("palette_sec_quick").into(), quick);
        let groups = groups
            .iter()
            .map(|(id, title, defs)| (*id, title.clone(), defs.iter().collect()));

        // (best item score, declaration order, section) — declaration order is
        // the tie-breaker and the whole order when not searching.
        let mut scored: Vec<(u32, usize, PaletteSection)> = Vec::new();
        for (order, (id, title, defs)) in std::iter::once(quick).chain(groups).enumerate() {
            if let Some((best, items)) =
                self.scored_command_items(&defs, &pinned, &shortcuts, query.as_ref())
            {
                let title = Some(title);
                scored.push((best, order, PaletteSection { id, title, items }));
            }
        }
        if let Some(query) = query.as_ref() {
            scored.extend(self.settings_command_section(&typed, &query.letters, cx));
            scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        }

        let sections = scored.into_iter().map(|(_, _, section)| section).collect();
        PaletteSpec::new("command-palette", PaletteKind::Commands, sections)
    }

    /// Settings matching the query, shown with their live value. Switches
    /// flip in place; everything else opens Settings on that row.
    fn settings_command_section(
        &mut self,
        query: &str,
        pattern: &Pattern,
        cx: &gpui::App,
    ) -> Option<(u32, usize, PaletteSection)> {
        use crate::ui::settings_palette::{value_label, Control, SETTINGS};
        let mut scored: Vec<(u32, PaletteItem)> = SETTINGS
            .iter()
            .filter_map(|def| {
                let title = def.title();
                let score = self
                    .fuzzy_scorer
                    .score_pattern(pattern, &elided(&title))
                    .or_else(|| def.words_match(query).then_some(1))?
                    // Commands named after the same words stay ahead of settings.
                    .saturating_sub(8)
                    .max(1);
                let action = if matches!(def.control, Control::Toggle { .. }) {
                    Action::ToggleSetting(def.id)
                } else {
                    Action::OpenSettingAt(def.id)
                };
                let mut item = PaletteItem::new(title.clone(), action);
                item.icon = Some(def.icon);
                item.highlight = self
                    .fuzzy_scorer
                    .match_ranges_pattern(pattern, &title)
                    .unwrap_or_default();
                item.description = Some(def.category.title());
                item.shortcut = value_label(def, self, cx).map(ShortcutHint::Label);
                Some((score, item))
            })
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0));
        let best = scored.first()?.0;
        Some((
            best,
            usize::MAX,
            PaletteSection {
                id: "settings",
                title: Some(rust_i18n::t!("settings_title").into()),
                items: scored.into_iter().map(|(_, item)| item).take(8).collect(),
            },
        ))
    }

    /// Score `defs` against `query`: matching items as palette rows (best
    /// first, highlights applied) plus the section's best score for category
    /// re-ordering. `None` when nothing matches. An empty query keeps the
    /// declared order with score 0.
    fn scored_command_items(
        &mut self,
        defs: &[&CommandDef],
        pinned: &[String],
        shortcuts: &CommandShortcutPrefs,
        query: Option<&CommandQuery>,
    ) -> Option<(u32, Vec<PaletteItem>)> {
        let scores: Vec<Option<u32>> = defs
            .iter()
            .map(|def| query?.score(def, &mut self.fuzzy_scorer))
            .collect();
        let order: Vec<usize> = if query.is_some() {
            let mut v: Vec<usize> = (0..defs.len()).filter(|&i| scores[i].is_some()).collect();
            v.sort_by(|&a, &b| scores[b].cmp(&scores[a]).then(a.cmp(&b)));
            v
        } else {
            (0..defs.len()).collect()
        };
        if order.is_empty() {
            return None;
        }
        let best = order.first().and_then(|&i| scores[i]).unwrap_or(0);
        let items: Vec<PaletteItem> = order
            .into_iter()
            .map(|i| {
                let def = defs[i];
                let keys = shortcuts
                    .shortcut_string(&def.id)
                    .and_then(|keys| Keystroke::parse(&keys).ok());
                let recording = self.command_shortcut_capture.as_ref() == Some(&def.id);
                let mut item = def.item(pinned.contains(&def.id), keys, recording);
                if let Some(query) = query {
                    item.highlight = self
                        .fuzzy_scorer
                        .match_ranges_pattern(&query.letters, &item.title)
                        .unwrap_or_default();
                }
                item
            })
            .collect();
        Some((best, items))
    }

    /// The command table, for these selected items.
    fn command_groups(&self, selected_paths: Vec<PathBuf>, cx: &gpui::App) -> Vec<CommandGroup> {
        let focused = self.state.focused_tile;

        let tabs = vec![
            CommandDef::new(
                "tab.new",
                rust_i18n::t!("cmd_tab_new_title"),
                rust_i18n::t!("cmd_tab_new_desc"),
                AtlasIcon::Plus,
                Action::NewTabFocused,
            ),
            CommandDef::new(
                "tab.close",
                rust_i18n::t!("cmd_tab_close_title"),
                rust_i18n::t!("cmd_tab_close_desc"),
                AtlasIcon::X,
                Action::CloseFocusedTab,
            ),
            CommandDef::new(
                "tab.reopen",
                rust_i18n::t!("cmd_tab_reopen_title"),
                "",
                AtlasIcon::ClockCounterClockwise,
                Action::ReopenClosedTab,
            ),
            CommandDef::new(
                "tab.previous",
                rust_i18n::t!("cmd_tab_previous_title"),
                "",
                AtlasIcon::ArrowLeft,
                Action::FocusPreviousTab,
            ),
            CommandDef::new(
                "tab.next",
                rust_i18n::t!("cmd_tab_next_title"),
                "",
                AtlasIcon::ArrowRight,
                Action::FocusNextTab,
            ),
            CommandDef::new(
                "tab.move-left",
                rust_i18n::t!("cmd_tab_move_left_title"),
                "",
                AtlasIcon::ArrowLeft,
                Action::MoveFocusedTabLeft,
            ),
            CommandDef::new(
                "tab.move-right",
                rust_i18n::t!("cmd_tab_move_right_title"),
                "",
                AtlasIcon::ArrowRight,
                Action::MoveFocusedTabRight,
            ),
            CommandDef::new(
                "tab.detach",
                rust_i18n::t!("cmd_tab_detach_title"),
                "",
                AtlasIcon::ArrowUpRight,
                Action::DetachFocusedTab,
            ),
            CommandDef::new(
                "tab.1",
                rust_i18n::t!("cmd_tab_1_title"),
                "",
                AtlasIcon::AppWindow,
                Action::FocusTabIndex(0),
            ),
            CommandDef::new(
                "tab.2",
                rust_i18n::t!("cmd_tab_2_title"),
                "",
                AtlasIcon::AppWindow,
                Action::FocusTabIndex(1),
            ),
            CommandDef::new(
                "tab.3",
                rust_i18n::t!("cmd_tab_3_title"),
                "",
                AtlasIcon::AppWindow,
                Action::FocusTabIndex(2),
            ),
            CommandDef::new(
                "tab.4",
                rust_i18n::t!("cmd_tab_4_title"),
                "",
                AtlasIcon::AppWindow,
                Action::FocusTabIndex(3),
            ),
            CommandDef::new(
                "tab.5",
                rust_i18n::t!("cmd_tab_5_title"),
                "",
                AtlasIcon::AppWindow,
                Action::FocusTabIndex(4),
            ),
            CommandDef::new(
                "tab.6",
                rust_i18n::t!("cmd_tab_6_title"),
                "",
                AtlasIcon::AppWindow,
                Action::FocusTabIndex(5),
            ),
            CommandDef::new(
                "tab.7",
                rust_i18n::t!("cmd_tab_7_title"),
                "",
                AtlasIcon::AppWindow,
                Action::FocusTabIndex(6),
            ),
            CommandDef::new(
                "tab.8",
                rust_i18n::t!("cmd_tab_8_title"),
                "",
                AtlasIcon::AppWindow,
                Action::FocusTabIndex(7),
            ),
            CommandDef::new(
                "tab.9",
                rust_i18n::t!("cmd_tab_9_title"),
                "",
                AtlasIcon::AppWindow,
                Action::FocusTabIndex(8),
            ),
            CommandDef::new(
                "pane.split-h",
                rust_i18n::t!("cmd_pane_split_h_title"),
                rust_i18n::t!("cmd_pane_split_h_desc"),
                AtlasIcon::SplitHorizontal,
                Action::SplitHorizontalFocused,
            ),
            CommandDef::new(
                "pane.split-v",
                rust_i18n::t!("cmd_pane_split_v_title"),
                rust_i18n::t!("cmd_pane_split_v_desc"),
                AtlasIcon::SplitVertical,
                Action::SplitVerticalFocused,
            ),
            CommandDef::new(
                "pane.close",
                rust_i18n::t!("cmd_pane_close_title"),
                "",
                AtlasIcon::X,
                Action::CloseFocusedPane,
            ),
            CommandDef::new(
                "pane.focus-next",
                rust_i18n::t!("cmd_pane_focus_next_title"),
                "",
                AtlasIcon::ArrowRight,
                Action::FocusNextPane,
            ),
            CommandDef::new(
                "pane.focus-left",
                rust_i18n::t!("cmd_pane_left_title"),
                rust_i18n::t!("cmd_pane_spatial_desc"),
                AtlasIcon::ArrowLeft,
                Action::SelectLeftPanel,
            ),
            CommandDef::new(
                "pane.focus-right",
                rust_i18n::t!("cmd_pane_right_title"),
                rust_i18n::t!("cmd_pane_spatial_desc"),
                AtlasIcon::ArrowRight,
                Action::SelectRightPanel,
            ),
            CommandDef::new(
                "pane.focus-above",
                rust_i18n::t!("cmd_pane_above_title"),
                rust_i18n::t!("cmd_pane_spatial_desc"),
                AtlasIcon::ArrowUp,
                Action::SelectPanelAbove,
            ),
            CommandDef::new(
                "pane.focus-below",
                rust_i18n::t!("cmd_pane_below_title"),
                rust_i18n::t!("cmd_pane_spatial_desc"),
                AtlasIcon::ArrowDown,
                Action::SelectPanelBelow,
            ),
            CommandDef::new(
                "pane.even-siblings",
                rust_i18n::t!("cmd_pane_even_siblings_title"),
                rust_i18n::t!("cmd_pane_even_siblings_desc"),
                AtlasIcon::SplitHorizontal,
                Action::EvenPanelSiblings,
            ),
            CommandDef::new(
                "pane.even-all",
                rust_i18n::t!("cmd_pane_even_all_title"),
                rust_i18n::t!("cmd_pane_even_all_desc"),
                AtlasIcon::SplitVertical,
                Action::EvenAllPanes,
            ),
            CommandDef::new(
                "pane.move-left",
                rust_i18n::t!("cmd_pane_move_left_title"),
                rust_i18n::t!("cmd_pane_move_desc"),
                AtlasIcon::ArrowLeft,
                Action::MoveTabToPanel(crate::ui::tab_reorder::PanelDirection::Left),
            ),
            CommandDef::new(
                "pane.move-right",
                rust_i18n::t!("cmd_pane_move_right_title"),
                rust_i18n::t!("cmd_pane_move_desc"),
                AtlasIcon::ArrowRight,
                Action::MoveTabToPanel(crate::ui::tab_reorder::PanelDirection::Right),
            ),
            CommandDef::new(
                "pane.move-above",
                rust_i18n::t!("cmd_pane_move_above_title"),
                rust_i18n::t!("cmd_pane_move_desc"),
                AtlasIcon::ArrowUp,
                Action::MoveTabToPanel(crate::ui::tab_reorder::PanelDirection::Above),
            ),
            CommandDef::new(
                "pane.move-below",
                rust_i18n::t!("cmd_pane_move_below_title"),
                rust_i18n::t!("cmd_pane_move_desc"),
                AtlasIcon::ArrowDown,
                Action::MoveTabToPanel(crate::ui::tab_reorder::PanelDirection::Below),
            ),
        ];

        let nav = vec![
            CommandDef::new(
                "nav.back",
                rust_i18n::t!("cmd_nav_back_title"),
                rust_i18n::t!("cmd_nav_back_desc"),
                AtlasIcon::ArrowLeft,
                Action::NavigateBack(focused),
            ),
            CommandDef::new(
                "nav.forward",
                rust_i18n::t!("cmd_nav_forward_title"),
                rust_i18n::t!("cmd_nav_forward_desc"),
                AtlasIcon::ArrowRight,
                Action::NavigateForward(focused),
            ),
            CommandDef::new(
                "nav.parent",
                rust_i18n::t!("cmd_nav_parent_title"),
                "",
                AtlasIcon::ArrowUp,
                Action::NavigateUp(focused),
            ),
            CommandDef::new(
                "nav.goto",
                rust_i18n::t!("cmd_nav_goto_title"),
                rust_i18n::t!("cmd_nav_goto_desc"),
                AtlasIcon::Search,
                Action::OpenGotoBar,
            ),
            CommandDef::new(
                "nav.refresh",
                rust_i18n::t!("cmd_nav_refresh_title"),
                rust_i18n::t!("cmd_nav_refresh_desc"),
                AtlasIcon::ArrowClockwise,
                Action::Refresh(focused),
            ),
            #[cfg(any(target_os = "windows", target_os = "linux"))]
            CommandDef::new(
                "nav.recycle-bin",
                rust_i18n::t!("cmd_nav_recycle_bin_title"),
                rust_i18n::t!("cmd_nav_recycle_bin_desc"),
                AtlasIcon::Trash,
                Action::NavigateLocation {
                    tab: focused,
                    location: atlas_model::location::Location::RecycleBin,
                },
            ),
        ];

        let selection = vec![
            CommandDef::new(
                "selection.previous",
                rust_i18n::t!("cmd_selection_previous_title"),
                "",
                AtlasIcon::ArrowUp,
                Action::MoveSelection {
                    target: crate::input::action::SelectionMove::Previous,
                    extend: false,
                },
            ),
            CommandDef::new(
                "selection.next",
                rust_i18n::t!("cmd_selection_next_title"),
                "",
                AtlasIcon::ArrowDown,
                Action::MoveSelection {
                    target: crate::input::action::SelectionMove::Next,
                    extend: false,
                },
            ),
            CommandDef::new(
                "selection.left",
                rust_i18n::t!("cmd_selection_left_title"),
                rust_i18n::t!("cmd_selection_left_desc"),
                AtlasIcon::ArrowLeft,
                Action::MoveSelection {
                    target: crate::input::action::SelectionMove::Left,
                    extend: false,
                },
            ),
            CommandDef::new(
                "selection.right",
                rust_i18n::t!("cmd_selection_right_title"),
                rust_i18n::t!("cmd_selection_right_desc"),
                AtlasIcon::ArrowRight,
                Action::MoveSelection {
                    target: crate::input::action::SelectionMove::Right,
                    extend: false,
                },
            ),
            CommandDef::new(
                "selection.first",
                rust_i18n::t!("cmd_selection_first_title"),
                "",
                AtlasIcon::ArrowUp,
                Action::MoveSelection {
                    target: crate::input::action::SelectionMove::First,
                    extend: false,
                },
            ),
            CommandDef::new(
                "selection.last",
                rust_i18n::t!("cmd_selection_last_title"),
                "",
                AtlasIcon::ArrowDown,
                Action::MoveSelection {
                    target: crate::input::action::SelectionMove::Last,
                    extend: false,
                },
            ),
            CommandDef::new(
                "selection.page-up",
                rust_i18n::t!("cmd_selection_page_up_title"),
                rust_i18n::t!("cmd_selection_page_up_desc"),
                AtlasIcon::ArrowUp,
                Action::MoveSelection {
                    target: crate::input::action::SelectionMove::PageUp,
                    extend: false,
                },
            ),
            CommandDef::new(
                "selection.page-down",
                rust_i18n::t!("cmd_selection_page_down_title"),
                rust_i18n::t!("cmd_selection_page_down_desc"),
                AtlasIcon::ArrowDown,
                Action::MoveSelection {
                    target: crate::input::action::SelectionMove::PageDown,
                    extend: false,
                },
            ),
            CommandDef::new(
                "selection.extend-previous",
                rust_i18n::t!("cmd_selection_extend_previous_title"),
                "",
                AtlasIcon::SelectionAll,
                Action::MoveSelection {
                    target: crate::input::action::SelectionMove::Previous,
                    extend: true,
                },
            ),
            CommandDef::new(
                "selection.extend-next",
                rust_i18n::t!("cmd_selection_extend_next_title"),
                "",
                AtlasIcon::SelectionAll,
                Action::MoveSelection {
                    target: crate::input::action::SelectionMove::Next,
                    extend: true,
                },
            ),
            CommandDef::new(
                "selection.extend-left",
                rust_i18n::t!("cmd_selection_extend_left_title"),
                "",
                AtlasIcon::SelectionAll,
                Action::MoveSelection {
                    target: crate::input::action::SelectionMove::Left,
                    extend: true,
                },
            ),
            CommandDef::new(
                "selection.extend-right",
                rust_i18n::t!("cmd_selection_extend_right_title"),
                "",
                AtlasIcon::SelectionAll,
                Action::MoveSelection {
                    target: crate::input::action::SelectionMove::Right,
                    extend: true,
                },
            ),
            CommandDef::new(
                "selection.extend-first",
                rust_i18n::t!("cmd_selection_extend_first_title"),
                "",
                AtlasIcon::SelectionAll,
                Action::MoveSelection {
                    target: crate::input::action::SelectionMove::First,
                    extend: true,
                },
            ),
            CommandDef::new(
                "selection.extend-last",
                rust_i18n::t!("cmd_selection_extend_last_title"),
                "",
                AtlasIcon::SelectionAll,
                Action::MoveSelection {
                    target: crate::input::action::SelectionMove::Last,
                    extend: true,
                },
            ),
            CommandDef::new(
                "selection.extend-page-up",
                rust_i18n::t!("cmd_selection_extend_page_up_title"),
                "",
                AtlasIcon::SelectionAll,
                Action::MoveSelection {
                    target: crate::input::action::SelectionMove::PageUp,
                    extend: true,
                },
            ),
            CommandDef::new(
                "selection.extend-page-down",
                rust_i18n::t!("cmd_selection_extend_page_down_title"),
                "",
                AtlasIcon::SelectionAll,
                Action::MoveSelection {
                    target: crate::input::action::SelectionMove::PageDown,
                    extend: true,
                },
            ),
            CommandDef::new(
                "selection.cursor-previous",
                rust_i18n::t!("cmd_selection_cursor_previous_title"),
                rust_i18n::t!("cmd_selection_cursor_previous_desc"),
                AtlasIcon::ArrowUp,
                Action::MoveCursor(crate::input::action::SelectionMove::Previous),
            ),
            CommandDef::new(
                "selection.cursor-next",
                rust_i18n::t!("cmd_selection_cursor_next_title"),
                rust_i18n::t!("cmd_selection_cursor_next_desc"),
                AtlasIcon::ArrowDown,
                Action::MoveCursor(crate::input::action::SelectionMove::Next),
            ),
            CommandDef::new(
                "selection.cursor-left",
                rust_i18n::t!("cmd_selection_cursor_left_title"),
                rust_i18n::t!("cmd_selection_cursor_left_desc"),
                AtlasIcon::ArrowLeft,
                Action::MoveCursor(crate::input::action::SelectionMove::Left),
            ),
            CommandDef::new(
                "selection.cursor-right",
                rust_i18n::t!("cmd_selection_cursor_right_title"),
                rust_i18n::t!("cmd_selection_cursor_right_desc"),
                AtlasIcon::ArrowRight,
                Action::MoveCursor(crate::input::action::SelectionMove::Right),
            ),
            CommandDef::new(
                "selection.toggle",
                rust_i18n::t!("cmd_selection_toggle_title"),
                rust_i18n::t!("cmd_selection_toggle_desc"),
                AtlasIcon::Square,
                Action::ToggleSelectionCursor,
            ),
            CommandDef::new(
                "selection.open",
                rust_i18n::t!("cmd_selection_open_title"),
                "",
                AtlasIcon::Folder,
                Action::OpenCursor,
            ),
        ];

        let view = vec![
            CommandDef::new(
                "view.hidden",
                rust_i18n::t!("cmd_view_hidden_title"),
                rust_i18n::t!("cmd_view_hidden_desc"),
                AtlasIcon::Eye,
                Action::ToggleHidden,
            ),
            CommandDef::new(
                "view.vim-mode",
                rust_i18n::t!("cmd_view_vim_mode_title"),
                rust_i18n::t!("cmd_view_vim_mode_desc"),
                AtlasIcon::Keyboard,
                Action::ToggleVimMode,
            ),
            CommandDef::new(
                "view.inspector",
                rust_i18n::t!("cmd_view_inspector_title"),
                rust_i18n::t!("cmd_view_inspector_desc"),
                AtlasIcon::SidebarSimpleRight,
                Action::ToggleInspector,
            ),
            CommandDef::new(
                "view.quick-look",
                rust_i18n::t!("cmd_quick_look_title"),
                rust_i18n::t!("cmd_quick_look_desc"),
                AtlasIcon::Eye,
                Action::ToggleQuickLook,
            ),
            CommandDef::new(
                "view.branch-view",
                rust_i18n::t!("cmd_view_branch_view_title"),
                rust_i18n::t!("cmd_view_branch_view_desc"),
                AtlasIcon::TreeStructure,
                Action::ToggleBranchViewFocused,
            ),
            CommandDef::new(
                "view.sidebar",
                rust_i18n::t!("cmd_view_sidebar_title"),
                rust_i18n::t!("cmd_view_sidebar_desc"),
                AtlasIcon::SidebarSimple,
                Action::ToggleSidebar,
            ),
            CommandDef::new(
                "view.details",
                rust_i18n::t!("cmd_view_details_title"),
                rust_i18n::t!("cmd_view_details_desc"),
                AtlasIcon::Details,
                Action::SetViewMode(ViewMode::Details),
            ),
            CommandDef::new(
                "view.grid",
                rust_i18n::t!("cmd_view_grid_title"),
                rust_i18n::t!("cmd_view_grid_desc"),
                AtlasIcon::Grid,
                Action::SetViewMode(ViewMode::Grid),
            ),
            CommandDef::new(
                "view.list",
                rust_i18n::t!("cmd_view_list_title"),
                rust_i18n::t!("cmd_view_list_desc"),
                AtlasIcon::List,
                Action::SetViewMode(ViewMode::List),
            ),
            CommandDef::new(
                "view.miller",
                rust_i18n::t!("cmd_view_miller_title"),
                rust_i18n::t!("cmd_view_miller_desc"),
                AtlasIcon::Columns,
                Action::SetViewMode(ViewMode::Miller),
            ),
            CommandDef::new(
                "view.tree",
                rust_i18n::t!("cmd_view_tree_title"),
                rust_i18n::t!("cmd_view_tree_desc"),
                AtlasIcon::TreeStructure,
                Action::SetViewMode(ViewMode::Tree),
            ),
            CommandDef::new(
                "view.sort-name",
                rust_i18n::t!("cmd_sort_name"),
                "",
                AtlasIcon::SortAscending,
                Action::SortBy(atlas_model::file_entry::SortColumn::Name),
            ),
            CommandDef::new(
                "view.sort-modified",
                rust_i18n::t!("cmd_sort_modified"),
                "",
                AtlasIcon::SortAscending,
                Action::SortBy(atlas_model::file_entry::SortColumn::Modified),
            ),
            CommandDef::new(
                "view.sort-size",
                rust_i18n::t!("cmd_sort_size"),
                "",
                AtlasIcon::SortAscending,
                Action::SortBy(atlas_model::file_entry::SortColumn::Size),
            ),
            CommandDef::new(
                "view.sort-type",
                rust_i18n::t!("cmd_sort_type"),
                "",
                AtlasIcon::SortAscending,
                Action::SortBy(atlas_model::file_entry::SortColumn::Extension),
            ),
            CommandDef::new(
                "view.sort-reverse",
                rust_i18n::t!("cmd_sort_reverse"),
                "",
                AtlasIcon::SortAscending,
                Action::ReverseSort,
            ),
            CommandDef::new(
                "view.group-none",
                rust_i18n::t!("cmd_group_none"),
                "",
                AtlasIcon::List,
                Action::SetGroupBy(atlas_model::tab::GroupBy::None),
            ),
            CommandDef::new(
                "view.group-date",
                rust_i18n::t!("cmd_group_date"),
                "",
                AtlasIcon::List,
                Action::SetGroupBy(atlas_model::tab::GroupBy::Date),
            ),
            CommandDef::new(
                "view.group-size",
                rust_i18n::t!("cmd_group_size"),
                "",
                AtlasIcon::List,
                Action::SetGroupBy(atlas_model::tab::GroupBy::Size),
            ),
            CommandDef::new(
                "view.group-type",
                rust_i18n::t!("cmd_group_type"),
                "",
                AtlasIcon::List,
                Action::SetGroupBy(atlas_model::tab::GroupBy::Type),
            ),
            CommandDef::new(
                "view.group-name",
                rust_i18n::t!("cmd_group_name"),
                "",
                AtlasIcon::List,
                Action::SetGroupBy(atlas_model::tab::GroupBy::Name),
            ),
            CommandDef::new(
                "view.group-created",
                rust_i18n::t!("cmd_group_created"),
                "",
                AtlasIcon::List,
                Action::SetGroupBy(atlas_model::tab::GroupBy::Created),
            ),
            CommandDef::new(
                "view.group-accessed",
                rust_i18n::t!("cmd_group_accessed"),
                "",
                AtlasIcon::List,
                Action::SetGroupBy(atlas_model::tab::GroupBy::Accessed),
            ),
            CommandDef::new(
                "view.group-deleted",
                rust_i18n::t!("cmd_group_deleted"),
                "",
                AtlasIcon::List,
                Action::SetGroupBy(atlas_model::tab::GroupBy::Deleted),
            ),
            CommandDef::new(
                "view.group-origin",
                rust_i18n::t!("cmd_group_origin"),
                "",
                AtlasIcon::List,
                Action::SetGroupBy(atlas_model::tab::GroupBy::Origin),
            ),
            CommandDef::new(
                "view.group-expand",
                rust_i18n::t!("cmd_group_expand"),
                "",
                AtlasIcon::List,
                Action::SetAllGroupsCollapsed(false),
            ),
            CommandDef::new(
                "view.group-collapse",
                rust_i18n::t!("cmd_group_collapse"),
                "",
                AtlasIcon::List,
                Action::SetAllGroupsCollapsed(true),
            ),
            CommandDef::new(
                "view.zoom-in",
                rust_i18n::t!("cmd_zoom_in_title"),
                rust_i18n::t!("cmd_zoom_in_desc"),
                AtlasIcon::MagnifyingGlassPlus,
                Action::ZoomIn,
            ),
            CommandDef::new(
                "view.zoom-out",
                rust_i18n::t!("cmd_zoom_out_title"),
                rust_i18n::t!("cmd_zoom_out_desc"),
                AtlasIcon::Minus,
                Action::ZoomOut,
            ),
            CommandDef::new(
                "view.zoom-reset",
                rust_i18n::t!("cmd_zoom_reset_title"),
                rust_i18n::t!("cmd_zoom_reset_desc"),
                AtlasIcon::ArrowCounterClockwise,
                Action::ZoomReset,
            ),
            CommandDef::new(
                "view.content-zoom-in",
                rust_i18n::t!("cmd_content_zoom_in_title"),
                rust_i18n::t!("cmd_content_zoom_in_desc"),
                AtlasIcon::Plus,
                Action::PaneContentZoomIn,
            ),
            CommandDef::new(
                "view.content-zoom-out",
                rust_i18n::t!("cmd_content_zoom_out_title"),
                rust_i18n::t!("cmd_content_zoom_out_desc"),
                AtlasIcon::Minus,
                Action::PaneContentZoomOut,
            ),
            CommandDef::new(
                "folder.inherit-view",
                rust_i18n::t!("cmd_folder_inherit_title"),
                rust_i18n::t!("cmd_folder_inherit_desc"),
                AtlasIcon::Folder,
                Action::ToggleFolderViewRecursive,
            ),
            CommandDef::new(
                "folder.toggle-folders-first",
                rust_i18n::t!("cmd_folder_toggle_folders_first_title"),
                rust_i18n::t!("cmd_folder_toggle_folders_first_desc"),
                AtlasIcon::Folder,
                Action::ToggleFoldersFirstFocused,
            ),
            CommandDef::new(
                "folder.toggle-files",
                rust_i18n::t!("cmd_folder_toggle_files_title"),
                rust_i18n::t!("cmd_folder_toggle_files_desc"),
                AtlasIcon::File,
                Action::ToggleShowFilesFocused,
            ),
            CommandDef::new(
                "folder.toggle-folders",
                rust_i18n::t!("cmd_folder_toggle_folders_title"),
                rust_i18n::t!("cmd_folder_toggle_folders_desc"),
                AtlasIcon::Folder,
                Action::ToggleShowFoldersFocused,
            ),
            CommandDef::new(
                "folder.search",
                rust_i18n::t!("cmd_folder_search_title"),
                rust_i18n::t!("cmd_folder_search_desc"),
                AtlasIcon::Search,
                Action::OpenSearchInPlace,
            ),
            CommandDef::new(
                "folder.search-subfolders",
                rust_i18n::t!("cmd_folder_search_subfolders_title"),
                rust_i18n::t!("cmd_folder_search_subfolders_desc"),
                AtlasIcon::Search,
                Action::ToggleSearchInSubfolders,
            ),
        ];

        let edit = vec![
            CommandDef::new(
                "edit.select-all",
                rust_i18n::t!("cmd_edit_select_all_title"),
                rust_i18n::t!("cmd_edit_select_all_desc"),
                AtlasIcon::SelectionAll,
                Action::SelectAll,
            ),
            CommandDef::new(
                "edit.invert",
                rust_i18n::t!("cmd_edit_invert_title"),
                "",
                AtlasIcon::SelectionInverse,
                Action::InvertSelection,
            ),
            CommandDef::new(
                "edit.undo",
                rust_i18n::t!("cmd_edit_undo_title"),
                rust_i18n::t!("cmd_edit_undo_desc"),
                AtlasIcon::ArrowCounterClockwise,
                Action::Undo,
            ),
            CommandDef::new(
                "edit.redo",
                rust_i18n::t!("cmd_edit_redo_title"),
                rust_i18n::t!("cmd_edit_redo_desc"),
                AtlasIcon::ArrowClockwise,
                Action::Redo,
            ),
            CommandDef::new(
                "edit.batch-rename",
                rust_i18n::t!("cmd_edit_batch_rename_title"),
                rust_i18n::t!("cmd_edit_batch_rename_desc"),
                AtlasIcon::PencilSimple,
                Action::OpenBatchRename,
            ),
        ];

        let selection_is_archives = self
            .state
            .active_tab_state()
            .zip(self.state.active_tab_data())
            .is_some_and(|(state, tab)| {
                state.selected_entries(&tab.view_mode).iter().all(|entry| {
                    entry.kind() != FileKind::Dir
                        && atlas_core::fs::archive::is_archive_path(&entry.path())
                })
            });
        let focused_dir = self
            .tab_data_for(focused)
            .and_then(|t| t.location.fs_dir().map(std::path::Path::to_path_buf));
        let archive_focused = self
            .tab_data_for(focused)
            .is_some_and(|t| t.location.is_archive());
        let recycle_focused = self
            .tab_data_for(focused)
            .is_some_and(|t| t.location == atlas_model::location::Location::RecycleBin);
        // In the recycle bin, trash/delete don't apply to the $R payloads —
        // restore/purge below take their place.
        let mut files = Vec::new();

        if !archive_focused && !recycle_focused {
            if !selected_paths.is_empty() {
                files.push(CommandDef::new(
                    "files.copy",
                    rust_i18n::t!("root_copy"),
                    rust_i18n::t!("cmd_files_copy_desc"),
                    AtlasIcon::Copy,
                    Action::Copy(selected_paths.clone()),
                ));
                files.push(CommandDef::new(
                    "files.cut",
                    rust_i18n::t!("root_cut"),
                    rust_i18n::t!("cmd_files_cut_desc"),
                    AtlasIcon::Scissors,
                    Action::Cut(selected_paths.clone()),
                ));
            }
            let paste_dir = self
                .effective_pane_location(focused)
                .and_then(|loc| loc.fs_dir().map(std::path::Path::to_path_buf));
            if let Some(dir) = &paste_dir {
                files.push(CommandDef::new(
                    "files.paste",
                    rust_i18n::t!("root_paste"),
                    rust_i18n::t!("cmd_files_paste_desc"),
                    AtlasIcon::Clipboard,
                    Action::Paste { dest: dir.clone() },
                ));
            }
        }
        if let Some(dir) = &focused_dir {
            files.push(CommandDef::new(
                "files.open-terminal",
                rust_i18n::t!("cmd_files_open_terminal_title"),
                rust_i18n::t!("cmd_files_open_terminal_desc"),
                AtlasIcon::TerminalWindow,
                Action::OpenTerminal { dir: dir.clone() },
            ));
        }

        if !recycle_focused {
            files.push(
                CommandDef::new(
                    "files.create-folder",
                    rust_i18n::t!("cmd_files_create_folder_title"),
                    rust_i18n::t!("cmd_files_create_folder_desc"),
                    AtlasIcon::Folder,
                    Action::CreateFolderFocused,
                )
                .with_aliases(&[
                    "new folder",
                    "create folder",
                    "nueva carpeta",
                    "crear carpeta",
                    "folder",
                    "carpeta",
                    "mkdir",
                    "new dir",
                ]),
            );
            files.push(
                CommandDef::new(
                    "files.create-file",
                    rust_i18n::t!("cmd_files_create_file_title"),
                    rust_i18n::t!("cmd_files_create_file_desc"),
                    AtlasIcon::File,
                    Action::CreateFileFocused,
                )
                .with_aliases(&[
                    "new file",
                    "create file",
                    "nuevo archivo",
                    "crear archivo",
                    "file",
                    "archivo",
                    "touch",
                ]),
            );
        }

        files.push(
            CommandDef::new(
                "files.open-in-window",
                rust_i18n::t!("cmd_files_open_window_title"),
                rust_i18n::t!("cmd_files_open_window_desc"),
                AtlasIcon::AppWindow,
                Action::OpenSelectedInNewWindow,
            )
            .with_aliases(&[
                "new window",
                "open in new window",
                "open window",
                "nueva ventana",
                "abrir en nueva ventana",
                "abrir ventana",
                "window",
                "ventana",
            ]),
        );

        files.push(
            CommandDef::new(
                "files.open-dir-right-split",
                rust_i18n::t!("cmd_files_open_right_split_title"),
                rust_i18n::t!("cmd_files_open_right_split_desc"),
                AtlasIcon::SplitHorizontal,
                Action::OpenSelectedDirInRightSplit,
            )
            .with_aliases(&[
                "split right",
                "open in right split",
                "right split",
                "split horizontal",
                "dividir derecha",
                "abrir en division derecha",
                "division derecha",
                "panel derecho",
                "split",
            ]),
        );

        files.push(
            CommandDef::new(
                "files.open-dir-bottom-split",
                rust_i18n::t!("cmd_files_open_bottom_split_title"),
                rust_i18n::t!("cmd_files_open_bottom_split_desc"),
                AtlasIcon::SplitVertical,
                Action::OpenSelectedDirInBottomSplit,
            )
            .with_aliases(&[
                "split bottom",
                "open in bottom split",
                "bottom split",
                "split vertical",
                "dividir abajo",
                "abrir en division inferior",
                "division inferior",
                "panel inferior",
                "split down",
            ]),
        );

        if !selected_paths.is_empty() && !recycle_focused {
            files.push(CommandDef::new(
                "files.convert",
                rust_i18n::t!("convert_title"),
                rust_i18n::t!("convert_description"),
                AtlasIcon::ArrowClockwise,
                Action::OpenConverter,
            ));
            files.push(CommandDef::new(
                "files.rename",
                rust_i18n::t!("cmd_files_rename_title"),
                "",
                AtlasIcon::PencilSimple,
                Action::RenameFocused,
            ));
            files.push(CommandDef::new(
                "files.trash",
                rust_i18n::t!("cmd_files_trash_title"),
                rust_i18n::t!("cmd_files_trash_desc"),
                AtlasIcon::Trash,
                Action::Delete {
                    paths: selected_paths.clone(),
                    to_trash: true,
                },
            ));
            files.push(CommandDef::new(
                "files.delete",
                rust_i18n::t!("cmd_files_delete_title"),
                rust_i18n::t!("cmd_files_delete_desc"),
                AtlasIcon::Trash,
                Action::Delete {
                    paths: selected_paths.clone(),
                    to_trash: false,
                },
            ));
            files.push(CommandDef::new(
                "files.compress",
                rust_i18n::t!("cmd_files_compress_title"),
                rust_i18n::t!("cmd_files_compress_desc"),
                AtlasIcon::FileZip,
                Action::CompressToZip(selected_paths.clone()),
            ));
            if selection_is_archives {
                files.push(CommandDef::new(
                    "files.extract-here",
                    rust_i18n::t!("ctx_extract_here"),
                    rust_i18n::t!("cmd_files_extract_here_desc"),
                    AtlasIcon::TrayArrowDown,
                    Action::ExtractArchiveHere(selected_paths.clone()),
                ));
                let to_folder_title = if selected_paths.len() == 1 {
                    rust_i18n::t!(
                        "ctx_extract_to_named",
                        name = atlas_core::fs::archive::archive_stem(&selected_paths[0])
                    )
                } else {
                    rust_i18n::t!("ctx_extract_to_folders")
                };
                files.push(CommandDef::new(
                    "files.extract-to-folder",
                    to_folder_title,
                    rust_i18n::t!("cmd_files_extract_to_folder_desc"),
                    AtlasIcon::FolderOpen,
                    Action::ExtractArchiveToSubfolder(selected_paths.clone()),
                ));
                files.push(CommandDef::new(
                    "files.extract-to",
                    rust_i18n::t!("ctx_extract_to"),
                    rust_i18n::t!("cmd_files_extract_to_desc"),
                    AtlasIcon::FolderOpen,
                    Action::ExtractArchiveToDialog(selected_paths.clone()),
                ));
            }
            files.push(CommandDef::new(
                "files.open-dirs-in-tabs",
                rust_i18n::t!("cmd_files_open_dirs_tabs_title"),
                rust_i18n::t!("cmd_files_open_dirs_tabs_desc"),
                AtlasIcon::Plus,
                Action::OpenSelectedDirsInNewTabs,
            ));
            files.push(CommandDef::new(
                "files.copy-path",
                rust_i18n::t!("cmd_files_copy_path_title"),
                rust_i18n::t!("cmd_files_copy_path_desc"),
                AtlasIcon::Copy,
                Action::CopyPathsToClipboard(selected_paths.clone()),
            ));
            files.push(CommandDef::new(
                "files.properties",
                rust_i18n::t!("cmd_files_properties_title"),
                rust_i18n::t!("cmd_files_properties_desc"),
                AtlasIcon::Info,
                Action::OpenPropertiesFocused,
            ));
        }
        #[cfg(any(windows, target_os = "linux"))]
        if self
            .effective_pane_location(focused)
            .is_some_and(|loc| loc.fs_dir().is_some())
        {
            files.push(CommandDef::new(
                "files.paste-shortcut",
                rust_i18n::t!("cmd_paste_shortcut_title"),
                rust_i18n::t!("cmd_paste_shortcut_desc"),
                AtlasIcon::Copy,
                Action::PasteShortcutFocused,
            ));
        }
        if self
            .effective_pane_location(focused)
            .is_some_and(|loc| loc.fs_dir().is_some())
        {
            files.push(CommandDef::new(
                "files.paste-symlink",
                rust_i18n::t!("cmd_paste_symlink_title"),
                rust_i18n::t!("cmd_paste_symlink_desc"),
                AtlasIcon::Copy,
                Action::PasteSymlinkFocused,
            ));
        }
        if recycle_focused {
            files.push(CommandDef::new(
                "recycle.restore",
                rust_i18n::t!("cmd_recycle_restore_title"),
                rust_i18n::t!("cmd_recycle_restore_desc"),
                AtlasIcon::ArrowCounterClockwise,
                Action::RestoreSelectedFromRecycleBin,
            ));
            files.push(CommandDef::new(
                "recycle.purge",
                rust_i18n::t!("cmd_recycle_purge_title"),
                rust_i18n::t!("cmd_recycle_purge_desc"),
                AtlasIcon::Trash,
                Action::PurgeSelectedFromRecycleBin,
            ));
        }
        files.push(CommandDef::new(
            "recycle.empty",
            rust_i18n::t!("cmd_recycle_empty_title"),
            rust_i18n::t!("cmd_recycle_empty_desc"),
            AtlasIcon::Trash,
            Action::EmptyRecycleBin,
        ));

        let mut profiles: Vec<CommandDef> = self
            .state
            .profiles
            .profiles
            .iter()
            .enumerate()
            .map(|(idx, profile)| {
                CommandDef::new(
                    &format!("profile:{}", profile.name),
                    rust_i18n::t!("cmd_profile_switch_title", name = profile.name.clone()),
                    rust_i18n::t!("cmd_profile_switch_desc"),
                    AtlasIcon::UserSwitch,
                    Action::SwitchProfile(idx),
                )
            })
            .collect();
        // Management commands: create a fresh profile (auto-named, inherits the
        // current view) and delete the active one.
        profiles.push(CommandDef::new(
            "profile.new",
            rust_i18n::t!("cmd_profile_new_title"),
            rust_i18n::t!("cmd_profile_new_desc"),
            AtlasIcon::UserSwitch,
            Action::CreateProfile(String::new()),
        ));
        profiles.push(CommandDef::new(
            "profile.rename",
            rust_i18n::t!(
                "cmd_profile_rename_title",
                name = self.state.profiles.active().name.clone()
            ),
            rust_i18n::t!("cmd_profile_rename_desc"),
            AtlasIcon::PencilSimple,
            Action::OpenRenameProfile,
        ));
        if self.state.profiles.profiles.len() > 1 {
            profiles.push(CommandDef::new(
                "profile.delete",
                rust_i18n::t!(
                    "cmd_profile_delete_title",
                    name = self.state.profiles.active().name.clone()
                ),
                rust_i18n::t!("cmd_profile_delete_desc"),
                AtlasIcon::Trash,
                Action::DeleteActiveProfile,
            ));
        }

        let themes: Vec<CommandDef> = gpui_component::ThemeRegistry::global(cx)
            .sorted_themes()
            .iter()
            .filter(|cfg| crate::app::theme::theme_is_available(cfg.name.as_ref()))
            .map(|cfg| {
                let name = cfg.name.to_string();
                let shown = crate::ui::settings_palette::theme_label(&name);
                let title = rust_i18n::t!("cmd_theme_switch_title", name = shown);
                CommandDef::new(
                    &format!("theme:{name}"),
                    format!("{title}^{name}"),
                    rust_i18n::t!("cmd_theme_switch_desc"),
                    AtlasIcon::Palette,
                    Action::SetTheme(name),
                )
            })
            .collect();

        let mut ext = vec![CommandDef::new(
            "ext.manager",
            rust_i18n::t!("ext_manager_title"),
            rust_i18n::t!("ext_manager_desc"),
            AtlasIcon::PuzzlePiece,
            Action::OpenExtManager,
        )];
        // Dynamically register every enabled non-builtin, non-thumbnailer command
        // with prefix `ext.<ext_id>.<cmd_id>` so they appear in the palette.
        for extension in self.ext_registry.extensions.iter().filter(|e| e.enabled) {
            if extension.manifest.hidden
                || matches!(
                    extension.manifest.kind,
                    atlas_model::ext_model::ExtKind::Builtin
                        | atlas_model::ext_model::ExtKind::ToolProvider
                )
            {
                continue;
            }
            for cmd in extension
                .manifest
                .commands
                .iter()
                .filter(|c| !c.thumbnail && !c.preview)
            {
                ext.push(CommandDef::new(
                    &format!("ext.{}.{}", extension.manifest.id, cmd.id),
                    cmd.title.clone(),
                    extension.manifest.name.clone(),
                    AtlasIcon::PuzzlePiece,
                    Action::Ext(crate::app::ext::ExtAction::Run {
                        ext_id: extension.manifest.id.clone(),
                        cmd_id: cmd.id.clone(),
                    }),
                ));
            }
        }

        let system = vec![
            CommandDef::new(
                "sys.palette",
                rust_i18n::t!("atlas_menu_command_palette"),
                "",
                AtlasIcon::Command,
                Action::OpenPalette,
            ),
            CommandDef::new(
                "sys.getting-started",
                rust_i18n::t!("cmd_sys_getting_started_title"),
                rust_i18n::t!("cmd_sys_getting_started_desc"),
                AtlasIcon::Sparkle,
                Action::OpenGettingStarted,
            ),
            CommandDef::new(
                "sys.guide",
                rust_i18n::t!("cmd_sys_guide_title"),
                rust_i18n::t!("cmd_sys_guide_desc"),
                AtlasIcon::Lifebuoy,
                Action::OpenGuide(0),
            ),
            CommandDef::new(
                "sys.settings",
                rust_i18n::t!("cmd_sys_settings_title"),
                "",
                AtlasIcon::Gear,
                Action::OpenSettings,
            ),
            CommandDef::new(
                "sys.get-premium",
                rust_i18n::t!("cmd_sys_get_premium_title"),
                rust_i18n::t!("cmd_sys_get_premium_desc"),
                AtlasIcon::Star,
                Action::GetPremium,
            ),
            CommandDef::new(
                "sys.activate-license",
                rust_i18n::t!("cmd_sys_activate_license_title"),
                rust_i18n::t!("cmd_sys_activate_license_desc"),
                AtlasIcon::Lock,
                Action::ActivateLicense,
            ),
            CommandDef::new(
                "sys.deactivate-license",
                rust_i18n::t!("cmd_sys_deactivate_license_title"),
                rust_i18n::t!("cmd_sys_deactivate_license_desc"),
                AtlasIcon::Lock,
                Action::DeactivateLicense,
            ),
            // Crash reports are collected only on Windows (atlas-win-space).
            #[cfg(windows)]
            CommandDef::new(
                "sys.crash-reports",
                rust_i18n::t!("cmd_sys_crash_reports_title"),
                rust_i18n::t!("cmd_sys_crash_reports_desc"),
                AtlasIcon::Lifebuoy,
                Action::OpenCrashReports,
            ),
            #[cfg(windows)]
            CommandDef::new(
                "sys.send-crash-report",
                rust_i18n::t!("cmd_sys_send_crash_report_title"),
                rust_i18n::t!("cmd_sys_send_crash_report_desc"),
                AtlasIcon::Lifebuoy,
                Action::SendCrashReport,
            ),
            CommandDef::new(
                "sys.save-session",
                rust_i18n::t!("cmd_sys_save_session_title"),
                rust_i18n::t!("cmd_sys_save_session_desc"),
                AtlasIcon::Download,
                Action::SaveSession,
            ),
        ];

        // As in a menu bar: files, editing, selection, view.
        vec![
            ("tabs", rust_i18n::t!("palette_cat_tabs").into(), tabs),
            ("nav", rust_i18n::t!("palette_cat_nav").into(), nav),
            ("files", rust_i18n::t!("palette_cat_files").into(), files),
            ("edit", rust_i18n::t!("palette_cat_edit").into(), edit),
            (
                "selection",
                rust_i18n::t!("palette_cat_selection").into(),
                selection,
            ),
            ("view", rust_i18n::t!("palette_cat_view").into(), view),
            (
                "profiles",
                rust_i18n::t!("palette_cat_profiles").into(),
                profiles,
            ),
            ("themes", rust_i18n::t!("palette_cat_themes").into(), themes),
            ("ext", rust_i18n::t!("palette_cat_ext").into(), ext),
            ("system", rust_i18n::t!("palette_cat_system").into(), system),
        ]
    }
}
