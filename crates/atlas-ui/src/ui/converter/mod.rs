//! One session per conversion, its own view, immutable worker commands.
#[cfg(feature = "ui-lab")]
pub(crate) mod crash_lab;
mod render;
#[cfg(feature = "ui-lab")]
pub(crate) mod stage;

use crate::app::App;
use atlas_core::convert::actions::{self, Action, ActionSettings};
use atlas_core::convert::{self, Outcome, Plan, Report, Settings, Tool, Tools};
use atlas_core::ext::{registry::ToolInstallRequest, tool_package};
use atlas_model::app_state::BgResult;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

pub(crate) enum Phase {
    Discovering,
    Choosing,
    Running {
        cancel: Arc<AtomicBool>,
        done: usize,
        total: usize,
        /// Files a worker is on right now, then those it has dealt with.
        active: Vec<PathBuf>,
        finished: Vec<PathBuf>,
    },
    Finished(Report),
}

/// Which side of the sheet is showing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Convert,
    Actions,
}

/// A line under the formats or the actions, for the pointer as for the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    Quality,
    Edge,
    /// The same two for an action, which has settings of its own.
    ActionQuality,
    ActionEdge,
    /// Where the result goes: a folder to pick rather than values.
    Folder,
}

impl Choice {
    /// Its values and which one is in use. A saved one may be none of the usual ones; no
    /// longest side at all is written 0.
    fn values(self, settings: &Settings, action: &ActionSettings) -> (Vec<u32>, usize) {
        let (mut values, used) = match self {
            Self::Quality => (vec![75, 90, 100], settings.quality.into()),
            Self::Edge => (vec![0, 1280, 1920], settings.max_edge.unwrap_or(0)),
            Self::ActionQuality => (vec![60, 80, 90], action.quality.into()),
            Self::ActionEdge => (vec![800, 1280, 1920, 2560, 3840], action.edge),
            Self::Folder => return (Vec::new(), 0),
        };
        values.push(used);
        values.sort_unstable();
        values.dedup();
        let at = values.iter().position(|value| *value == used);
        (values, at.unwrap_or(0))
    }

    fn set(self, value: u32, settings: &mut Settings, action: &mut ActionSettings) {
        let percent = value.min(100) as u8;
        match self {
            Self::Quality => settings.quality = percent,
            Self::Edge => settings.max_edge = (value > 0).then_some(value),
            Self::ActionQuality => action.quality = percent,
            Self::ActionEdge => action.edge = value,
            Self::Folder => {}
        }
    }
}

/// A built-in action, or an extension command that opted in with `ring = true`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum RingAction {
    Native(Action),
    Extension {
        ext_id: String,
        cmd_id: String,
        title: String,
        extension: String,
    },
}

pub(crate) struct Session {
    sources: Vec<PathBuf>,
    /// Whether each source is a folder, and its size. Read off the UI lane.
    stats: Vec<(bool, u64)>,
    tools: Tools,
    catalog: Vec<convert::ConversionOption>,
    mode: Mode,
    /// The user switched sides; rescans keep their choice.
    mode_chosen: bool,
    actions: Vec<RingAction>,
    /// Every discovered engine (`tools` are policy-filtered).
    action_tools: Tools,
    action_settings: ActionSettings,
    /// Provider-installed engines admitted among the formats.
    extra: Vec<Tool>,
    /// Installable engines that would add formats for this selection.
    locked: Vec<Tool>,
    /// Extension commands, resolved on the UI lane at discovery time.
    ring_extensions: Vec<RingAction>,
    phase: Phase,
    selected: usize,
    /// What Tab is on: 0 for the formats or the actions, then the lines under them.
    stop: usize,
    settings: Settings,
    minimized: bool,
    /// The sheet lives in its own view so its motion never re-renders the panes.
    host: Option<gpui::Entity<render::ConverterHost>>,
    scroll: gpui::ScrollHandle,
    discovery: u64,
    installers: BTreeMap<Tool, ToolInstallRequest>,
    disabled_providers: BTreeMap<Tool, String>,
    package: Option<PackageJob>,
    package_error: Option<String>,
    tx: flume::Sender<Event>,
    rx: flume::Receiver<Event>,
}

enum Event {
    Discovered {
        revision: u64,
        tools: Tools,
        catalog: Vec<convert::ConversionOption>,
        action_tools: Tools,
        actions: Vec<Action>,
        extra: Vec<Tool>,
        locked: Vec<Tool>,
        stats: Vec<(bool, u64)>,
    },
    PackageProgress(tool_package::Progress),
    PackageFinished(Result<PathBuf, String>),
    Destination(PathBuf),
    Started(PathBuf),
    Progress {
        done: usize,
        total: usize,
        current: PathBuf,
    },
    Finished(Report),
}

struct PackageJob {
    tool: Tool,
    cancel: Arc<AtomicBool>,
    progress: tool_package::Progress,
}

impl Session {
    pub(crate) fn visible(&self) -> bool {
        !self.minimized
    }
    fn running(&self) -> bool {
        matches!(self.phase, Phase::Running { .. })
    }
    fn options(&self) -> &[convert::ConversionOption] {
        &self.catalog
    }
    /// File of a line of the list: what came out of it, once there is something.
    fn file(&self, index: usize) -> Option<&PathBuf> {
        match &self.phase {
            Phase::Finished(report) => Some(match report.outcomes.get(index)? {
                Outcome::Created { output, .. } => output,
                Outcome::Failed { source, .. } | Outcome::Cancelled { source } => source,
            }),
            _ => self.sources.get(index),
        }
    }
    /// Choices on the side that is showing.
    fn len(&self) -> usize {
        match self.mode {
            Mode::Convert => self.catalog.len(),
            Mode::Actions => self.actions.len(),
        }
    }
    fn set_mode(&mut self, mode: Mode) {
        let empty = match mode {
            Mode::Convert => self.catalog.is_empty(),
            Mode::Actions => self.actions.is_empty(),
        };
        if self.mode != mode && !empty {
            self.mode = mode;
            self.choose(0);
        }
        self.mode_chosen = true;
    }
    fn choose(&mut self, index: usize) {
        self.selected = index;
        self.stop = 0;
    }
    /// The lines that matter to what is selected, in order.
    fn choices(&self) -> Vec<Choice> {
        let jpeg = |path: &PathBuf| {
            path.extension().is_some_and(|extension| {
                extension.eq_ignore_ascii_case("jpg") || extension.eq_ignore_ascii_case("jpeg")
            })
        };
        let mut choices = Vec::new();
        match self.mode {
            Mode::Convert => {
                let Some(option) = self.catalog.get(self.selected) else {
                    return choices;
                };
                let info = render::route_info(&self.sources[0], option, &self.tools);
                choices.extend(info.quality.then_some(Choice::Quality));
                choices.extend(info.edge.then_some(Choice::Edge));
            }
            Mode::Actions => match self.actions.get(self.selected) {
                Some(RingAction::Native(Action::Resize)) => choices.push(Choice::ActionEdge),
                // Quality only matters for JPEG; PNG compression is lossless.
                Some(RingAction::Native(Action::Compress)) if self.sources.iter().any(jpeg) => {
                    choices.push(Choice::ActionQuality);
                }
                Some(RingAction::Native(_)) => {}
                // An extension asks for what it needs itself.
                _ => return choices,
            },
        }
        choices.push(Choice::Folder);
        choices
    }
    /// Gives a line the value at `index` among those it offers.
    fn change(&mut self, choice: Choice, index: usize) {
        let (values, _) = choice.values(&self.settings, &self.action_settings);
        if let Some(value) = values.get(index) {
            choice.set(*value, &mut self.settings, &mut self.action_settings);
        }
    }
    fn finish(&mut self, mut report: Report) {
        // What went wrong is what the user has to read.
        report
            .outcomes
            .sort_by_key(|outcome| !matches!(outcome, Outcome::Failed { .. }));
        self.phase = Phase::Finished(report);
    }
}

/// Formats that belong together, whatever engine makes them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Family {
    Images,
    Documents,
    Data,
    Audio,
    Video,
    Subtitles,
    Archives,
}

fn family(extension: &str) -> Family {
    match extension {
        "png" | "jpg" | "webp" | "bmp" | "tiff" | "gif" | "ico" | "avif" | "heic" | "jxl"
        | "svg" | "svgz" => Family::Images,
        "xlsx" | "ods" | "csv" | "tsv" | "json" | "jsonl" | "toml" | "vcf" => Family::Data,
        "mp3" | "wav" | "flac" | "m4a" | "ogg" | "opus" | "aac" | "aiff" | "au" => Family::Audio,
        "mp4" | "webm" | "mkv" | "mov" | "avi" => Family::Video,
        "srt" | "vtt" | "ass" | "lrc" | "smi" | "ttml" => Family::Subtitles,
        "zip" | "7z" | "tar" | "tar.gz" => Family::Archives,
        _ => Family::Documents,
    }
}

/// Keeps the engine's order, best format first, with each family gathered around its
/// first member: the order of the list is then the order on screen.
fn by_family(mut options: Vec<convert::ConversionOption>) -> Vec<convert::ConversionOption> {
    let mut order = Vec::new();
    for option in &options {
        let family = family(option.target.extension);
        if !order.contains(&family) {
            order.push(family);
        }
    }
    options.sort_by_key(|option| {
        let family = family(option.target.extension);
        order.iter().position(|known| *known == family)
    });
    options
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(package) = &self.package {
            package.cancel.store(true, Ordering::Relaxed);
        }
        if let Phase::Running { cancel, .. } = &self.phase {
            cancel.store(true, Ordering::Relaxed);
        }
    }
}

impl App {
    pub(crate) fn open_converter(&mut self) {
        if let Some(session) = self.converter.as_mut().filter(|s| s.running()) {
            session.minimized = false;
            return;
        }
        if self
            .state
            .active_tab_data()
            .is_none_or(|tab| tab.location.fs_dir().is_none())
        {
            self.toast_error(rust_i18n::t!("convert_local_only").into_owned());
            return;
        }
        let sources = self.selected_paths();
        self.open_converter_for(sources);
    }

    pub(crate) fn open_converter_for(&mut self, sources: Vec<PathBuf>) {
        if sources
            .iter()
            .any(|path| atlas_core::vault::live::is_private(path))
        {
            self.toast_error(rust_i18n::t!("vault_conversion_unavailable").to_string());
            return;
        }
        if let Some(session) = self.converter.as_mut().filter(|s| s.running()) {
            session.minimized = false;
            return;
        }
        if sources.is_empty() {
            self.toast_error(rust_i18n::t!("convert_select").into_owned());
            return;
        }
        if !self.allow_conversion_action(sources.len()) {
            return;
        }
        // Workers name files by their absolute path.
        let sources = sources
            .into_iter()
            .map(|path| std::path::absolute(&path).unwrap_or(path))
            .collect();
        let (tx, rx) = flume::unbounded();
        let ring = &self.state.settings.ring;
        let action_settings = ActionSettings {
            edge: ring.resize_edge.clamp(16, 16384),
            quality: ring.compress_quality.clamp(10, 100),
            output_dir: None,
        };
        let mode = if ring.open_actions {
            Mode::Actions
        } else {
            Mode::Convert
        };
        self.converter = Some(Session {
            sources,
            stats: Vec::new(),
            tools: Tools::default(),
            catalog: Vec::new(),
            mode,
            mode_chosen: false,
            actions: Vec::new(),
            action_tools: Tools::default(),
            action_settings,
            extra: Vec::new(),
            locked: Vec::new(),
            ring_extensions: Vec::new(),
            phase: Phase::Discovering,
            selected: 0,
            stop: 0,
            settings: Settings::default(),
            host: None,
            scroll: gpui::ScrollHandle::default(),
            minimized: false,
            discovery: 0,
            installers: BTreeMap::new(),
            disabled_providers: BTreeMap::new(),
            package: None,
            package_error: None,
            tx: tx.clone(),
            rx,
        });
        self.refresh_conversion_tools();
    }

    /// Snapshot registry state on the UI lane; filesystem/codecs stay on workers.
    pub(crate) fn refresh_conversion_tools(&mut self) {
        let ring_extensions = self.ring_extension_actions();
        let Some(session) = self.converter.as_mut().filter(|s| !s.running()) else {
            return;
        };
        session.ring_extensions = ring_extensions;
        session.installers = Tool::ALL
            .into_iter()
            .filter_map(|tool| {
                self.ext_registry
                    .install_request_for_tool(tool.executable())
                    .filter(|request| {
                        !request.tool.archive_root.is_empty()
                            && matches!(request.tool.archive_format.as_str(), "zip" | "tgz")
                    })
                    .map(|request| (tool, request))
            })
            .collect();
        session.disabled_providers.clear();
        for provider in self
            .ext_registry
            .extensions
            .iter()
            .filter(|extension| !extension.enabled)
        {
            for spec in &provider.manifest.tools {
                if (spec.os.is_empty() || spec.os == std::env::consts::OS)
                    && (spec.arch.is_empty() || spec.arch == std::env::consts::ARCH)
                {
                    if let Some(tool) = Tool::ALL
                        .into_iter()
                        .find(|tool| tool.executable() == spec.name)
                    {
                        session
                            .disabled_providers
                            .insert(tool, provider.manifest.id.clone());
                    }
                }
            }
        }
        session.discovery += 1;
        let revision = session.discovery;
        let scan_sources = session.sources.clone();
        let tx = session.tx.clone();
        if matches!(session.phase, Phase::Choosing) {
            session.phase = Phase::Discovering;
        }
        let managed = self.ext_registry.managed_tools();
        let installable: Vec<Tool> = session.installers.keys().copied().collect();
        let enabled: Vec<Action> = self
            .state
            .settings
            .ring
            .actions
            .iter()
            .filter_map(|id| Action::from_id(id))
            .collect();
        let wake = self.tx.clone();
        self.rt.spawn_blocking(move || {
            let all = Tools::discover_with(managed.clone());
            let extra: Vec<Tool> = all
                .managed_by(&managed)
                .into_iter()
                .filter(|tool| *tool != Tool::Ghostscript)
                .collect();
            let catalog = by_family(convert::wheel_options(&scan_sources, &all, &extra));
            let locked = convert::locked_engines(&scan_sources, &all, &extra, &installable);
            let actions = actions::available(&scan_sources, &all, &enabled);
            let stats = scan_sources
                .iter()
                .map(|path| {
                    std::fs::metadata(path).map_or((false, 0), |meta| (meta.is_dir(), meta.len()))
                })
                .collect();
            let _ = tx.send(Event::Discovered {
                revision,
                tools: all.clone().native_and(&extra),
                catalog,
                action_tools: all,
                actions,
                extra,
                locked,
                stats,
            });
            let _ = wake.send(BgResult::ConversionWake);
        });
    }

    pub(crate) fn drain_converter(&mut self) {
        let mut reload = false;
        let mut toast = None;
        if let Some(session) = self.converter.as_mut() {
            while let Ok(event) = session.rx.try_recv() {
                match event {
                    Event::Discovered {
                        revision,
                        tools,
                        catalog,
                        action_tools,
                        actions,
                        extra,
                        locked,
                        stats,
                    } if revision == session.discovery && !session.running() => {
                        let selected = session
                            .catalog
                            .get(session.selected)
                            .map(|option| option.target.extension);
                        let selected_action = session.actions.get(session.selected).cloned();
                        session.tools = tools;
                        session.catalog = catalog;
                        session.action_tools = action_tools;
                        session.extra = extra;
                        session.locked = locked;
                        session.stats = stats;
                        session.actions = actions.into_iter().map(RingAction::Native).collect();
                        session
                            .actions
                            .extend(session.ring_extensions.iter().cloned());
                        if !session.mode_chosen {
                            // The preferred side, unless it has nothing to offer.
                            session.mode = match session.mode {
                                Mode::Actions if session.actions.is_empty() => Mode::Convert,
                                Mode::Convert
                                    if session.catalog.is_empty()
                                        && !session.actions.is_empty() =>
                                {
                                    Mode::Actions
                                }
                                mode => mode,
                            };
                        }
                        session.selected = match session.mode {
                            Mode::Convert => selected.and_then(|extension| {
                                session
                                    .catalog
                                    .iter()
                                    .position(|option| option.target.extension == extension)
                            }),
                            Mode::Actions => selected_action.and_then(|action| {
                                session.actions.iter().position(|a| *a == action)
                            }),
                        }
                        .unwrap_or(0);
                        if matches!(session.phase, Phase::Discovering) {
                            session.phase = Phase::Choosing;
                        }
                    }
                    Event::Discovered { .. } => {}
                    Event::PackageProgress(progress) => {
                        if let Some(package) = &mut session.package {
                            package.progress = progress;
                        }
                    }
                    Event::PackageFinished(result) => {
                        let cancelled = session
                            .package
                            .take()
                            .is_some_and(|package| package.cancel.load(Ordering::Relaxed));
                        match result {
                            Ok(_) => {
                                session.package_error = None;
                                reload = true;
                            }
                            Err(error) if !cancelled => session.package_error = Some(error),
                            Err(_) => {}
                        }
                    }
                    Event::Destination(path) => session.settings.output_dir = Some(path),
                    Event::Started(path) => {
                        if let Phase::Running { active, .. } = &mut session.phase {
                            active.push(path);
                        }
                    }
                    Event::Progress {
                        done,
                        total,
                        current,
                    } => {
                        if let Phase::Running {
                            done: completed,
                            total: count,
                            active,
                            finished,
                            ..
                        } = &mut session.phase
                        {
                            *completed = done.max(*completed);
                            *count = total;
                            active.retain(|path| *path != current);
                            finished.push(current);
                        }
                    }
                    Event::Finished(report) => {
                        let failed = !report.errors().is_empty();
                        let stopped = report.cancelled() > 0 && !failed;
                        // The sheet tells its own ending. Reduced, a toast does, and a
                        // failure stays in the pill until it is looked at.
                        if !stopped && (failed || !session.minimized) {
                            session.finish(report);
                            continue;
                        }
                        toast = Some(if stopped {
                            render::text("convert_cancelled")
                        } else {
                            render::ready_text(&report)
                        });
                        break;
                    }
                }
            }
        }
        if let Some(message) = toast {
            self.converter = None;
            self.toast_info(message);
        }
        if reload {
            self.reload_ext_registry();
        }
    }

    fn install_conversion_engine(&mut self, tool: Tool) {
        let Some(session) = self
            .converter
            .as_mut()
            .filter(|s| !s.running() && s.package.is_none())
        else {
            return;
        };
        let Some(request) = session.installers.get(&tool).cloned() else {
            return;
        };
        let cancel = Arc::new(AtomicBool::new(false));
        session.package = Some(PackageJob {
            tool,
            cancel: cancel.clone(),
            progress: tool_package::Progress::Download {
                bytes: 0,
                total: (request.tool.download_bytes != 0).then_some(request.tool.download_bytes),
            },
        });
        session.package_error = None;
        let tx = session.tx.clone();
        let wake = self.tx.clone();
        self.rt.spawn(async move {
            let events = tx.clone();
            let progress_wake = wake.clone();
            let result = tool_package::install(
                request.provider_dir,
                request.tool,
                cancel,
                move |progress| {
                    let _ = events.send(Event::PackageProgress(progress));
                    let _ = progress_wake.send(BgResult::ConversionWake);
                },
            )
            .await
            .map_err(|error| {
                tracing::warn!("{} not installed: {error:#}", tool.name());
                rust_i18n::t!("convert_engine_failed", engine = tool.name()).into_owned()
            });
            let _ = tx.send(Event::PackageFinished(result));
            let _ = wake.send(BgResult::ConversionWake);
        });
    }

    fn activate_selected_conversion_engine(&mut self) {
        let Some(session) = self.converter.as_ref() else {
            return;
        };
        let Some(tool) = session
            .catalog
            .get(session.selected)
            .and_then(|option| option.missing.first())
            .copied()
        else {
            return;
        };
        if let Some(id) = session.disabled_providers.get(&tool).cloned() {
            self.handle_ext_action(crate::app::ext::ExtAction::SetEnabled { id, enabled: true });
        } else {
            self.install_conversion_engine(tool);
        }
    }

    fn cancel_conversion_package(&mut self) {
        if let Some(package) = self.converter.as_ref().and_then(|s| s.package.as_ref()) {
            package.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// Extension commands for the current sources, resolved on the UI lane.
    fn ring_extension_actions(&self) -> Vec<RingAction> {
        let Some(session) = self.converter.as_ref() else {
            return Vec::new();
        };
        self.ext_registry
            .ring_commands(&session.sources)
            .into_iter()
            .map(|(ext_id, command)| {
                let extension = self
                    .ext_registry
                    .get(&ext_id)
                    .map(|e| e.manifest.name.clone())
                    .unwrap_or_else(|| ext_id.clone());
                RingAction::Extension {
                    ext_id,
                    cmd_id: command.id,
                    title: command.title,
                    extension,
                }
            })
            .collect()
    }

    fn set_converter_mode(&mut self, mode: Mode) {
        if let Some(session) = self
            .converter
            .as_mut()
            .filter(|s| matches!(s.phase, Phase::Choosing))
        {
            session.set_mode(mode);
        }
    }

    /// Shows the first result in the focused pane, selected, and closes the sheet.
    fn reveal_conversion(&mut self) {
        let Some(Phase::Finished(report)) = self.converter.as_ref().map(|s| &s.phase) else {
            return;
        };
        let Some(output) = report.outputs().into_iter().next() else {
            return;
        };
        self.converter = None;
        if let Some(folder) = output.parent().map(std::path::Path::to_path_buf) {
            let pane = self.state.focused_tile;
            self.pending_select = Some((pane, output));
            self.navigate(pane, folder);
        }
    }

    fn start_action(&mut self) {
        let Some(session) = self.converter.as_mut() else {
            return;
        };
        if !matches!(session.phase, Phase::Choosing) {
            return;
        }
        let Some(action) = session.actions.get(session.selected).cloned() else {
            return;
        };
        let sources = session.sources.clone();
        let action = match action {
            RingAction::Extension { ext_id, cmd_id, .. } => {
                self.converter = None;
                self.start_ext_command_for(&ext_id, &cmd_id, sources);
                return;
            }
            RingAction::Native(action) => action,
        };
        let mut settings = session.action_settings.clone();
        settings.output_dir = session.settings.output_dir.clone();
        let tools = session.action_tools.clone();
        let tx = session.tx.clone();
        let wake = self.tx.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        session.phase = Phase::Running {
            cancel: cancel.clone(),
            done: 0,
            total: sources.len(),
            // One file at a time, in order.
            active: sources.iter().take(1).cloned().collect(),
            finished: Vec::new(),
        };
        self.rt.spawn_blocking(move || {
            let progress_tx = tx.clone();
            let progress_wake = wake.clone();
            let report = actions::execute(
                action,
                &sources,
                &settings,
                &tools,
                &cancel,
                |done, total, current| {
                    let _ = progress_tx.send(Event::Progress {
                        done,
                        total,
                        current: current.to_path_buf(),
                    });
                    if let Some(next) = sources.get(done) {
                        let _ = progress_tx.send(Event::Started(next.clone()));
                    }
                    let _ = progress_wake.send(BgResult::ConversionWake);
                },
            );
            let _ = tx.send(Event::Finished(report));
            let _ = wake.send(BgResult::ConversionWake);
        });
    }

    fn start_conversion(&mut self) {
        if self
            .converter
            .as_ref()
            .is_some_and(|s| s.mode == Mode::Actions)
        {
            self.start_action();
            return;
        }
        let count = self
            .converter
            .as_ref()
            .map_or(0, |session| session.sources.len());
        if !self.allow_conversion_action(count) {
            return;
        }
        let Some(session) = self.converter.as_mut() else {
            return;
        };
        if !matches!(session.phase, Phase::Choosing) {
            return;
        }
        let options = session.options();
        let Some(option) = options.get(session.selected).filter(|o| o.available()) else {
            return;
        };
        let extension = option.target.extension;
        let sources = session.sources.clone();
        let settings = session.settings.clone();
        let tools = session.tools.clone();
        let extra = session.extra.clone();
        let tx = session.tx.clone();
        let wake = self.tx.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        session.phase = Phase::Running {
            cancel: cancel.clone(),
            done: 0,
            total: sources.len(),
            active: Vec::new(),
            finished: Vec::new(),
        };
        self.rt.spawn_blocking(move || {
            let send = |event| {
                let _ = tx.send(event);
                let _ = wake.send(BgResult::ConversionWake);
            };
            let report = match Plan::build_wheel(&sources, extension, settings, tools, &extra) {
                Ok(plan) => convert::execute_with(
                    &plan,
                    &cancel,
                    |source| send(Event::Started(source.to_path_buf())),
                    |done, total, current| {
                        send(Event::Progress {
                            done,
                            total,
                            current: current.to_path_buf(),
                        });
                    },
                ),
                Err(error) => {
                    let failed = |source: &PathBuf| Outcome::Failed {
                        source: source.clone(),
                        error: format!("{error:#}"),
                    };
                    Report {
                        outcomes: sources.iter().map(failed).collect(),
                    }
                }
            };
            send(Event::Finished(report));
        });
    }

    /// Nothing can be made of these files, but they still go in an archive.
    fn zip_instead(&mut self) {
        let Some(session) = self.converter.take() else {
            return;
        };
        let sources = session.sources.clone();
        self.process_actions(vec![crate::input::action::Action::CompressToZip(sources)]);
    }

    fn dismiss_converter(&mut self) {
        if let Some(session) = self.converter.as_mut().filter(|s| s.running()) {
            session.minimized = true;
        } else {
            self.converter = None;
        }
    }

    fn cancel_conversion(&mut self) {
        if let Some(Session {
            phase: Phase::Running { cancel, .. },
            ..
        }) = &self.converter
        {
            cancel.store(true, Ordering::Relaxed);
        }
    }

    fn choose_conversion_directory(&mut self) {
        let Some(session) = &self.converter else {
            return;
        };
        let tx = session.tx.clone();
        let wake = self.tx.clone();
        self.rt.spawn(async move {
            if let Some(folder) = rfd::AsyncFileDialog::new().pick_folder().await {
                let _ = tx.send(Event::Destination(folder.path().to_path_buf()));
                let _ = wake.send(BgResult::ConversionWake);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{ActionSettings, Choice, Settings};

    #[test]
    fn a_saved_value_joins_the_usual_ones() {
        let (mut settings, mut action) = (Settings::default(), ActionSettings::default());
        assert_eq!(
            Choice::Edge.values(&settings, &action),
            (vec![0, 1280, 1920], 0)
        );
        action.edge = 2000;
        assert_eq!(
            Choice::ActionEdge.values(&settings, &action),
            (vec![800, 1280, 1920, 2000, 2560, 3840], 3)
        );
        Choice::Edge.set(1920, &mut settings, &mut action);
        assert_eq!(settings.max_edge, Some(1920));
        Choice::Edge.set(0, &mut settings, &mut action);
        assert_eq!(settings.max_edge, None);
    }
}
