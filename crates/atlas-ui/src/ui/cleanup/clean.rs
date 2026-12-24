//! The clean-up half of the panel: old files that apps write again when they need them,
//! by category. Nothing is deleted before a confirmation that names it.
use super::{counted, file_name, files_of, tr, user_error, CleanupPanel, Tab};
use crate::ui::{
    file_icons::FileIcon,
    humanize::format_size,
    icons::{icon, AtlasIcon},
    kit, rem_px,
};
use atlas_core::cleanup::{ScanJob, ScanMode};
use atlas_model::cleanup::{CleanupReport, CleanupResult, DiskEntry};
use gpui::{prelude::*, *};
use gpui_component::{
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    h_flex,
    scroll::ScrollableElement as _,
    v_flex, ActiveTheme, Disableable,
};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

/// Width of the clean-up pages: longer lines would be hard to follow.
const COLUMN: f32 = 560.0;
const FILE_ROW: f32 = 46.0;

/// What the arrows and Tab are on; nothing is marked until one of them is pressed.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Focus {
    #[default]
    Nothing,
    Row(usize),
    Button,
}

pub(super) struct Found {
    /// Folder of the category it was found in.
    root: usize,
    pub(super) path: PathBuf,
    pub(super) bytes: u64,
    ticked: bool,
}

/// Old files of one category.
pub(super) struct CatState {
    key: &'static str,
    roots: Vec<PathBuf>,
    /// Folders still being read.
    pending: usize,
    /// Largest first.
    pub(super) found: Vec<Found>,
    bytes: u64,
    /// Size and number of the ticked files.
    pub(super) chosen: (u64, usize),
}

impl CatState {
    pub(super) fn new(key: &'static str, roots: Vec<PathBuf>) -> Self {
        Self {
            key,
            pending: roots.len(),
            roots,
            found: Vec::new(),
            bytes: 0,
            chosen: (0, 0),
        }
    }

    pub(super) fn add(&mut self, root: usize, files: &[DiskEntry]) {
        self.pending = self.pending.saturating_sub(1);
        self.found.extend(files.iter().map(|file| Found {
            root,
            path: file.path.clone(),
            bytes: file.bytes,
            ticked: true,
        }));
        self.found
            .sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.path.cmp(&b.path)));
        self.bytes = self.found.iter().map(|file| file.bytes).sum();
        self.tally();
    }

    fn tally(&mut self) {
        let ticked = self.found.iter().filter(|file| file.ticked);
        self.chosen = ticked.fold((0, 0), |(bytes, files), file| {
            (bytes + file.bytes, files + 1)
        });
    }

    /// Ticks one file, or all of them.
    pub(super) fn tick(&mut self, file: Option<usize>, on: bool) {
        for (index, found) in self.found.iter_mut().enumerate() {
            if file.is_none_or(|file| file == index) {
                found.ticked = on;
            }
        }
        self.tally();
    }

    /// Ticked files, folder by folder: each folder is checked and cleaned on its own.
    pub(super) fn jobs(&self) -> impl Iterator<Item = (PathBuf, Vec<PathBuf>)> + '_ {
        self.roots.iter().enumerate().filter_map(|(index, root)| {
            let files: Vec<_> = self
                .found
                .iter()
                .filter(|file| file.ticked && file.root == index)
                .map(|file| file.path.clone())
                .collect();
            (!files.is_empty()).then(|| (root.clone(), files))
        })
    }

    fn look(&self) -> (AtlasIcon, u32) {
        match self.key {
            "cleanup_cat_temp" => (AtlasIcon::ClockCounterClockwise, kit::hue::ORANGE),
            "cleanup_cat_browser" => (AtlasIcon::GlobeSimple, kit::hue::BLUE),
            "cleanup_cat_dev" => (AtlasIcon::TerminalWindow, kit::hue::PURPLE),
            _ => (AtlasIcon::TextFile, kit::hue::GRAY),
        }
    }
}

impl CleanupPanel {
    /// Looks for old files in every category folder of this drive.
    pub(super) fn discover(&mut self, cx: &mut Context<Self>) {
        self.cat_generation += 1;
        let generation = self.cat_generation;
        self.plans.clear();
        self.report = None;
        self.error = None;
        self.open_cat = None;
        self.at = Focus::Nothing;
        self.cat_jobs.clear();
        self.cats = atlas_core::cleanup::categories()
            .into_iter()
            .filter_map(|category| {
                let roots: Vec<_> = category
                    .roots
                    .into_iter()
                    .filter(|root| atlas_core::cleanup::on_volume(root, &self.volume))
                    .collect();
                (!roots.is_empty()).then(|| CatState::new(category.key, roots))
            })
            .collect();
        self.cat_pending = self.cats.iter().map(|cat| cat.roots.len()).sum();
        for (index, cat) in self.cats.iter().enumerate() {
            for (root, path) in cat.roots.iter().enumerate() {
                let job = ScanJob::start(path.clone(), generation, ScanMode::Category);
                let receiver = job.receiver.clone();
                self.cat_jobs.push(job);
                cx.spawn(async move |this, cx| {
                    while let Ok(snapshot) = receiver.recv_async().await {
                        if !snapshot.status.terminal() {
                            continue;
                        }
                        let _ = this.update(cx, |panel, cx| {
                            if generation != panel.cat_generation {
                                return;
                            }
                            if let Some(cat) = panel.cats.get_mut(index) {
                                cat.add(root, &snapshot.reclaimable);
                            }
                            panel.cat_pending = panel.cat_pending.saturating_sub(1);
                            cx.notify();
                        });
                        break;
                    }
                })
                .detach();
            }
        }
        cx.notify();
    }

    /// Ticks one file of a category, or all of them. What is being checked for the
    /// confirmation stays as it was when it was asked.
    fn tick(&mut self, cat: usize, file: Option<usize>, on: bool, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        if let Some(cat) = self.cats.get_mut(cat) {
            cat.tick(file, on);
            cx.notify();
        }
    }

    /// Prepare one reviewed plan per selected category root, then ask for one confirmation.
    pub(super) fn clean(&mut self, cx: &mut Context<Self>) {
        if self.busy() || self.cat_pending > 0 {
            return;
        }
        let jobs: Vec<_> = self.cats.iter().flat_map(CatState::jobs).collect();
        if jobs.is_empty() {
            return;
        }
        let volume = self.volume.clone();
        self.preparing = true;
        self.error = None;
        cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    // One plan per PLAN_LIMIT files, so a large developer cache is
                    // cleaned in parts; a root that fails does not stop the others.
                    let mut plans = Vec::new();
                    let mut error = None;
                    for (root, paths) in jobs {
                        let candidates = atlas_core::cleanup::inspect_candidates(&paths);
                        for part in candidates.chunks(atlas_core::cleanup::PLAN_LIMIT) {
                            match atlas_core::cleanup::prepare_plan_in(
                                volume.clone(),
                                root.clone(),
                                part.to_vec(),
                            ) {
                                Ok(plan) => plans.push(plan),
                                Err(e) => error = error.or_else(|| Some(e.to_string())),
                            }
                        }
                    }
                    (plans, error)
                })
                .await;
            let _ = this.update(cx, |panel, cx| {
                let (plans, error) = outcome;
                panel.preparing = false;
                panel.at = Focus::Nothing;
                panel.error = if plans.is_empty() {
                    Some(error.unwrap_or_else(|| "cleanup_unavailable".into()))
                } else {
                    error
                };
                panel.plans = plans;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn execute(&mut self, cx: &mut Context<Self>) {
        if !cfg!(feature = "windows-cleanup") {
            self.plans.clear();
            self.error = Some("cleanup_execution_pending".into());
            cx.notify();
            return;
        }
        if self.plans.is_empty() || self.execution.is_some() {
            return;
        }
        let plans = std::mem::take(&mut self.plans);
        let total: usize = plans.iter().map(|p| p.candidates.len()).sum();
        let cancel = Arc::new(AtomicBool::new(false));
        self.execution = Some(cancel.clone());
        self.error = None;
        self.report = None;
        self.progress = (0, total);
        // A single latest-value progress channel, plus the non-coalesced task result.
        let (sender, receiver) = flume::bounded(1);
        let work = cx.background_executor().spawn(async move {
            let mut merged: Option<CleanupReport> = None;
            let mut base = 0usize;
            for plan in &plans {
                if let Some(all) = merged.as_mut().filter(|_| cancel.load(Ordering::Acquire)) {
                    // Plans that never ran count as cancelled, not as a complete cleanup.
                    all.cancelled = true;
                    break;
                }
                let sender = sender.clone();
                let report = match atlas_core::cleanup::execute(plan, &cancel, |done, _| {
                    let _ = sender.try_send((base + done, total));
                }) {
                    Ok(report) => report,
                    // A later plan that cannot start keeps the results of the earlier ones.
                    Err(e) => match merged.as_mut() {
                        Some(all) => {
                            all.error = all.error.take().or_else(|| Some(e.to_string()));
                            break;
                        }
                        None => return Err(e),
                    },
                };
                base += plan.candidates.len();
                merged = Some(match merged {
                    None => report,
                    Some(mut all) => {
                        all.results.extend(report.results);
                        all.cancelled |= report.cancelled;
                        all.free_after = report.free_after;
                        all.error = all.error.or(report.error);
                        all
                    }
                });
            }
            merged.ok_or_else(|| std::io::Error::other("cleanup_scope_changed"))
        });
        cx.spawn(async move |this, cx| {
            while let Ok(progress) = receiver.recv_async().await {
                if this
                    .update(cx, |panel, cx| {
                        panel.progress = progress;
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |panel, cx| {
                panel.execution = None;
                match result {
                    Ok(report) => {
                        if let (Some(free), Some(room)) = (report.free_after, &mut panel.capacity) {
                            room.1 = free;
                        }
                        panel.report = Some(report);
                    }
                    Err(e) => panel.error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Arrows, Tab, Space and Enter in the clean-up pages.
    pub(super) fn clean_key(
        &mut self,
        key: &str,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy() {
            return;
        }
        let press = matches!(key, "enter" | "space");
        if !self.plans.is_empty() {
            // Enter confirms nothing by itself: Tab has to reach the button first.
            match (key, self.at) {
                ("tab", Focus::Button) => self.at = Focus::Nothing,
                ("tab", _) => self.at = Focus::Button,
                (_, Focus::Button) if press => self.execute(cx),
                _ => {}
            }
        } else if self.report.is_some() {
            if key == "enter" {
                self.close(window, cx);
            }
        } else if let Some(open) = self.open_cat {
            let Some(cat) = self.cats.get_mut(open) else {
                return;
            };
            let at = match self.at {
                Focus::Row(row) => Some(row),
                _ => None,
            };
            let step = |by: usize, forward: bool| match at {
                None => 0,
                Some(row) if forward => row + by,
                Some(row) => row.saturating_sub(by),
            };
            let row = match key {
                "up" => step(1, false),
                "down" => step(1, true),
                "tab" => step(1, !shift),
                "pageup" => step(8, false),
                "pagedown" => step(8, true),
                "home" => 0,
                "end" => usize::MAX,
                "left" | "backspace" => {
                    self.open_cat = None;
                    self.at = Focus::Row(open);
                    return;
                }
                _ => {
                    if let Some(row) = at.filter(|_| press) {
                        let on = cat.found.get(row).is_some_and(|file| file.ticked);
                        cat.tick(Some(row), !on);
                    }
                    return;
                }
            };
            let row = row.min(cat.found.len().saturating_sub(1));
            self.at = Focus::Row(row);
            self.cat_scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        } else {
            // The categories, then the button under them.
            let last = self.cats.len();
            let at = match self.at {
                Focus::Nothing => None,
                Focus::Row(row) => Some(row),
                Focus::Button => Some(last),
            };
            let row = match key {
                "up" => at.map_or(0, |at| at.saturating_sub(1)),
                "tab" if shift => match at {
                    Some(at) if at > 0 => at - 1,
                    // The map comes before the clean-up, in the header as for Tab.
                    _ => {
                        self.at = Focus::Nothing;
                        self.switch(Tab::Map, cx);
                        return;
                    }
                },
                "down" | "tab" => at.map_or(0, |at| (at + 1).min(last)),
                "home" => 0,
                "end" => last,
                "right" | "enter" => {
                    match self.at {
                        Focus::Row(row) => self.open_category(row),
                        Focus::Button if press => self.clean(cx),
                        _ => {}
                    }
                    return;
                }
                "space" => {
                    if let Some(cat) = at.and_then(|at| self.cats.get_mut(at)) {
                        cat.tick(None, cat.chosen.1 == 0);
                    } else if self.at == Focus::Button {
                        self.clean(cx);
                    }
                    return;
                }
                _ => return,
            };
            self.at = if row == last {
                Focus::Button
            } else {
                Focus::Row(row)
            };
        }
    }

    fn open_category(&mut self, index: usize) {
        if self
            .cats
            .get(index)
            .is_some_and(|cat| !cat.found.is_empty())
        {
            self.open_cat = Some(index);
            self.at = Focus::Nothing;
            self.cat_scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
    }

    /// Title and summary of the open category, for the header.
    pub(super) fn category_heading(&self) -> Option<(String, String)> {
        let cat = self.cats.get(self.open_cat?)?;
        let files = counted("cleanup_files", cat.found.len() as u64);
        Some((tr(cat.key), format!("{files} · {}", format_size(cat.bytes))))
    }

    pub(super) fn clean_page(
        &self,
        instant: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(cancel) = &self.execution {
            return self.running(cancel.load(Ordering::Acquire), instant, window, cx);
        }
        if let Some(report) = &self.report {
            return self.finished(report, window, cx);
        }
        if let Some((index, cat)) = self.open_cat.and_then(|i| Some((i, self.cats.get(i)?))) {
            return self.category_files(index, cat, cx);
        }
        if self.cat_pending == 0 && self.cats.iter().all(|cat| cat.found.is_empty()) {
            // A drive that holds none of the folders to clean says where they are.
            let why = if self.cats.is_empty() {
                "cleanup_no_temp_volume"
            } else {
                "cleanup_nothing_hint"
            };
            return column(
                440.0,
                vec![
                    badge(AtlasIcon::Check, kit::hue::GREEN).into_any_element(),
                    headline(tr("cleanup_nothing"))
                        .child(kit::dialog_text(tr(why), cx))
                        .into_any_element(),
                ],
                window,
                cx,
            )
            .into_any_element();
        }
        self.categories(instant, window, cx)
    }

    fn categories(&self, instant: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let ink = kit::ink(cx);
        let looking = self.cat_pending > 0;
        let found: u64 = self.cats.iter().map(|cat| cat.bytes).sum();
        let chosen: u64 = self.cats.iter().map(|cat| cat.chosen.0).sum();
        let summary = if looking {
            tr("cleanup_looking")
        } else {
            rust_i18n::t!("cleanup_reclaimable", size = format_size(found)).into_owned()
        };
        // Each category keeps its place in the bar; what is unticked turns grey.
        let bar = if looking {
            // As thin as any progress, in the room the bar will take.
            h_flex()
                .flex_none()
                .w_full()
                .h(rem_px(10.0))
                .child(kit::progress("cleanup-looking", None, instant, window, cx))
        } else {
            let shares: Vec<_> = self.cats.iter().filter(|cat| cat.bytes > 0).collect();
            let last = shares.len().saturating_sub(1);
            h_flex()
                .flex_none()
                .w_full()
                .h(rem_px(10.0))
                .gap(px(2.0))
                .children(shares.into_iter().enumerate().map(|(i, cat)| {
                    let ticked = cat.chosen.0 as f32 / cat.bytes.max(1) as f32;
                    let ticked = kit::glide(
                        SharedString::from(format!("cleanup-share-{}", cat.key)),
                        ticked,
                        kit::PANEL,
                        instant,
                        window,
                        cx,
                    );
                    div()
                        .h_full()
                        .min_w(rem_px(6.0))
                        .w(relative(cat.bytes as f32 / found.max(1) as f32))
                        .rounded(rem_px(2.0))
                        .when(i == 0, |part| part.rounded_l(rem_px(5.0)))
                        .when(i == last, |part| part.rounded_r(rem_px(5.0)))
                        .bg(ink.pressed)
                        .child(
                            div()
                                .size_full()
                                .rounded(rem_px(2.0))
                                .when(i == 0, |part| part.rounded_l(rem_px(5.0)))
                                .when(i == last, |part| part.rounded_r(rem_px(5.0)))
                                .bg(rgb(cat.look().1))
                                .opacity(ticked.clamp(0.0, 1.0)),
                        )
                }))
        };
        let rows: Vec<_> = self
            .cats
            .iter()
            .enumerate()
            .map(|(index, cat)| self.category(index, cat, cx))
            .collect();
        let action = Button::new("cleanup-clean")
            .primary()
            .label(rust_i18n::t!("cleanup_clean_action", size = format_size(chosen)).into_owned())
            .loading(self.preparing)
            .disabled(self.preparing || looking || chosen == 0)
            .tab_stop(false)
            .on_click(cx.listener(|panel, _, _, cx| panel.clean(cx)));
        column(
            COLUMN,
            vec![
                v_flex()
                    .flex_none()
                    .w_full()
                    .gap(rem_px(4.0))
                    .child(title(summary))
                    .child(kit::dialog_text(tr("cleanup_cat_hint"), cx))
                    .into_any_element(),
                bar.into_any_element(),
                kit::group(rows, cx).w_full().into_any_element(),
                h_flex()
                    .flex_none()
                    .w_full()
                    .gap(rem_px(12.0))
                    .child(self.problem(cx))
                    // Under the confirmation, the keyboard is on the button of that one.
                    .child(kit::ringed(
                        action,
                        self.at == Focus::Button && self.plans.is_empty(),
                        cx,
                    ))
                    .into_any_element(),
            ],
            window,
            cx,
        )
        .into_any_element()
    }

    /// What went wrong, in the room left of the button.
    fn problem(&self, cx: &gpui::App) -> Div {
        div()
            .flex_1()
            .min_w(px(0.0))
            .text_size(rem_px(12.0))
            .text_color(cx.theme().danger)
            .children(self.error.as_deref().map(user_error))
    }

    fn category(&self, index: usize, cat: &CatState, cx: &mut Context<Self>) -> AnyElement {
        let ink = kit::ink(cx);
        let ready = cat.pending == 0;
        let some = !cat.found.is_empty();
        let (glyph, hue) = cat.look();
        let state = toggled(cat.chosen.1, cat.found.len());
        let files = files_of(cat.chosen.1, cat.found.len());
        let tick = div()
            .id(("cleanup-cat-tick", index))
            .role(Role::CheckBox)
            .aria_label(tr(cat.key))
            .aria_toggled(state)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(rem_px(28.0))
            .mx(rem_px(-4.0))
            .on_click(cx.listener(move |panel, _, _, cx| {
                cx.stop_propagation();
                panel.tick(index, None, state == Toggled::False, cx);
            }))
            .child(tick_box(
                ("cleanup-cat-check", index),
                state,
                self.busy() || !some,
                cx,
            ));
        h_flex()
            .id(("cleanup-cat", index))
            .role(Role::Button)
            .aria_label(tr(cat.key))
            .m(rem_px(4.0))
            .px(rem_px(10.0))
            .h(rem_px(50.0))
            .gap(rem_px(12.0))
            .rounded(rem_px(kit::ROW_RADIUS))
            .when(self.at == Focus::Row(index), |row| row.bg(ink.hover))
            .when(some, |row| {
                row.hover(|row| row.bg(ink.hover))
                    .on_click(cx.listener(move |panel, _, _, cx| {
                        panel.open_category(index);
                        cx.notify();
                    }))
            })
            .child(tick)
            .child(kit::glyph_tile(glyph, hue, 30.0))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.0))
                    .child(
                        div()
                            .text_size(rem_px(13.0))
                            .line_height(rem_px(18.0))
                            .truncate()
                            .child(tr(cat.key)),
                    )
                    .child(note(tr(&format!("{}_note", cat.key)), ink.muted)),
            )
            .child(if ready {
                v_flex()
                    .flex_none()
                    .items_end()
                    .font_features(kit::figures())
                    .child(
                        div()
                            .text_size(rem_px(13.0))
                            .line_height(rem_px(18.0))
                            .child(if some {
                                format_size(cat.bytes)
                            } else {
                                tr("cleanup_cat_empty")
                            }),
                    )
                    .when(some, |side| side.child(note(files, ink.muted)))
                    .into_any_element()
            } else {
                crate::ui::loading_spinner::loading_spinner(ink.muted, !self.instant(cx))
            })
            .child(
                div()
                    .flex_none()
                    .opacity(if some { 0.7 } else { 0.0 })
                    .child(icon(AtlasIcon::CaretRight, 12.0, ink.muted)),
            )
            .into_any_element()
    }

    /// Every file of a category, to leave some of them out.
    fn category_files(&self, index: usize, cat: &CatState, cx: &mut Context<Self>) -> AnyElement {
        let ink = kit::ink(cx);
        let panel = cx.entity().downgrade();
        let state = toggled(cat.chosen.1, cat.found.len());
        // The list runs to the edge of the sheet: its last file stops a little before.
        let scroll = self.cat_scroll.0.borrow().base_handle.clone();
        scroll.set_bottom_scroll_margin(0.02);
        let list = uniform_list("cleanup-files", cat.found.len(), move |range, _, cx| {
            let Some(entity) = panel.upgrade() else {
                return Vec::new();
            };
            entity.update(cx, |panel, cx| {
                range
                    .filter_map(|file| panel.file_row(index, file, cx))
                    .collect()
            })
        })
        .track_scroll(&self.cat_scroll)
        .overflow_fade(kit::soft_ends(&scroll))
        .size_full();
        v_flex()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .max_w(rem_px(760.0))
            .mx_auto()
            .px(rem_px(20.0))
            .gap(rem_px(4.0))
            .child(
                h_flex()
                    .id("cleanup-all")
                    .role(Role::CheckBox)
                    .aria_label(tr("cleanup_select_all"))
                    .aria_toggled(state)
                    .flex_none()
                    .h(rem_px(32.0))
                    .px(rem_px(8.0))
                    .gap(rem_px(10.0))
                    .text_size(rem_px(12.0))
                    .font_features(kit::figures())
                    .text_color(ink.muted)
                    .on_click(cx.listener(move |panel, _, _, cx| {
                        panel.tick(index, None, state != Toggled::True, cx);
                    }))
                    .child(tick_box("cleanup-all-check", state, false, cx))
                    .child(div().flex_1().child(tr("cleanup_select_all")))
                    .child(format!(
                        "{} · {}",
                        files_of(cat.chosen.1, cat.found.len()),
                        format_size(cat.chosen.0)
                    )),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h(px(0.0))
                    .child(list)
                    .vertical_scrollbar(&self.cat_scroll),
            )
            .into_any_element()
    }

    fn file_row(&self, cat: usize, index: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let file = self.cats.get(cat)?.found.get(index)?;
        let ink = kit::ink(cx);
        let ticked = file.ticked;
        let name = file_name(&file.path);
        let row = h_flex()
            .id(("cleanup-file", index))
            .h(rem_px(FILE_ROW))
            .w_full()
            .px(rem_px(8.0))
            .gap(rem_px(10.0))
            .rounded(rem_px(kit::ROW_RADIUS))
            .when(self.at == Focus::Row(index), |row| row.bg(ink.hover))
            .hover(|row| row.bg(ink.hover))
            .on_click(cx.listener(move |panel, _, _, cx| {
                panel.tick(cat, Some(index), !ticked, cx);
            }))
            .child(
                Checkbox::new(("cleanup-file-check", index))
                    .checked(ticked)
                    .tab_stop(false),
            )
            .child(self.file_glyph(&file.path, false, cx).element(26.0, ink.fg))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.0))
                    .child(
                        div()
                            .text_size(rem_px(13.0))
                            .line_height(rem_px(18.0))
                            .truncate()
                            .child(name.clone()),
                    )
                    .children(
                        file.path
                            .parent()
                            .map(|folder| note(folder.display().to_string(), ink.muted)),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(rem_px(12.0))
                    .font_features(kit::figures())
                    .text_color(ink.muted)
                    .child(format_size(file.bytes)),
            )
            .role(Role::CheckBox)
            .aria_label(name)
            .aria_toggled(toggled(usize::from(ticked), 1));
        Some(row.into_any_element())
    }

    /// Names what goes and says it cannot come back, before anything is deleted.
    pub(super) fn confirmation(
        &self,
        instant: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.plans.is_empty() {
            return None;
        }
        let ink = kit::ink(cx);
        let of = |cat: &CatState| {
            let candidates = self
                .plans
                .iter()
                .filter(|plan| cat.roots.contains(&plan.temp_root))
                .flat_map(|plan| &plan.candidates);
            candidates.fold((0u64, 0u64), |(bytes, files), file| {
                (bytes + file.identity.bytes, files + 1)
            })
        };
        let going: Vec<_> = self
            .cats
            .iter()
            .map(|cat| (cat, of(cat)))
            .filter(|(_, (_, files))| *files > 0)
            .collect();
        let bytes: u64 = going.iter().map(|(_, (bytes, _))| bytes).sum();
        let files: u64 = going.iter().map(|(_, (_, files))| files).sum();
        let rows: Vec<_> = going
            .iter()
            .map(|(cat, (bytes, files))| {
                let (glyph, hue) = cat.look();
                h_flex()
                    .flex_none()
                    .h(rem_px(40.0))
                    .px(rem_px(12.0))
                    .gap(rem_px(10.0))
                    .child(kit::glyph_tile(glyph, hue, 22.0))
                    .child(div().flex_1().min_w(px(0.0)).truncate().child(tr(cat.key)))
                    .child(note(counted("cleanup_files", *files), ink.muted))
                    .child(
                        div()
                            .flex_none()
                            .w(rem_px(62.0))
                            .text_right()
                            .font_features(kit::figures())
                            .child(format_size(*bytes)),
                    )
                    .into_any_element()
            })
            .collect();
        // The picture lab shows what the shipped build shows; `execute` refuses either way.
        let ready = cfg!(any(feature = "windows-cleanup", feature = "ui-lab"));
        let delete = Button::new("cleanup-delete")
            .danger()
            .label(tr("cleanup_delete"))
            .tab_stop(false)
            .disabled(!ready)
            .on_click(cx.listener(|panel, _, _, cx| panel.execute(cx)));
        let dialog = kit::dialog("cleanup-confirm", 440.0, instant, window, cx)
            .role(Role::Dialog)
            .aria_label(tr("cleanup_delete"))
            .child(kit::dialog_title(
                rust_i18n::t!("cleanup_confirm_title", size = format_size(bytes)).into_owned(),
            ))
            .child(kit::dialog_text(counted("cleanup_confirm_text", files), cx))
            .child(kit::group(rows, cx))
            .when(!ready, |dialog| {
                dialog.child(kit::dialog_text(tr("cleanup_execution_pending"), cx))
            })
            .child(
                kit::dialog_buttons()
                    .child(kit::ringed(delete, self.at == Focus::Button, cx))
                    .child(
                        Button::new("cleanup-confirm-cancel")
                            .label(tr("overlay_cancel"))
                            .tab_stop(false)
                            .on_click(cx.listener(|panel, _, _, cx| {
                                panel.plans.clear();
                                cx.notify();
                            })),
                    ),
            );
        Some(
            div()
                .id("cleanup-confirm-layer")
                .absolute()
                // Over the outline of the sheet too, which would shine around the veil.
                .inset(px(-1.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(rem_px(kit::CARD_RADIUS))
                .rounded_smoothing_ios()
                .bg(cx.theme().overlay)
                .fade_out(kit::SHEET_EXIT)
                .occlude()
                .child(dialog)
                .into_any_element(),
        )
    }

    fn running(
        &self,
        stopping: bool,
        instant: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (done, total) = self.progress;
        let fraction = done as f32 / total.max(1) as f32;
        column(
            320.0,
            vec![
                kit::dialog_title(tr("cleanup_working"))
                    .text_center()
                    .into_any_element(),
                kit::progress("cleanup-progress", Some(fraction), instant, window, cx)
                    .into_any_element(),
                kit::dialog_text(files_of(done, total), cx)
                    .text_center()
                    .font_features(kit::figures())
                    .into_any_element(),
                Button::new("cleanup-stop-cleaning")
                    .label(tr(if stopping {
                        "cleanup_cancelling"
                    } else {
                        "cleanup_stop"
                    }))
                    .disabled(stopping)
                    .tab_stop(false)
                    .on_click(cx.listener(|panel, _, _, cx| {
                        panel.escape(cx);
                    }))
                    .into_any_element(),
            ],
            window,
            cx,
        )
        .into_any_element()
    }

    fn finished(
        &self,
        report: &CleanupReport,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ink = kit::ink(cx);
        let bytes: u64 = report.results.iter().map(|r| r.deleted_bytes).sum();
        let kept: Arc<Vec<_>> = Arc::new(
            report
                .results
                .iter()
                .filter(|r| r.error.is_some())
                .cloned()
                .collect(),
        );
        let deleted = report.results.len() - kept.len();
        let mut detail = vec![counted("cleanup_deleted", deleted as u64)];
        if !kept.is_empty() {
            detail.push(counted("cleanup_kept", kept.len() as u64));
        }
        let head = if deleted > 0 {
            badge(AtlasIcon::Check, kit::hue::GREEN)
        } else {
            badge(AtlasIcon::Info, kit::hue::GRAY)
        };
        let shown = kept.len().min(4) as f32;
        let panel = cx.entity().downgrade();
        let list = uniform_list("cleanup-kept", kept.len(), {
            let kept = kept.clone();
            move |range, _, cx| {
                let Some(entity) = panel.upgrade() else {
                    return Vec::new();
                };
                let ink = kit::ink(cx);
                let row = |index: usize, file: &CleanupResult, art: FileIcon| {
                    let why = file.error.as_deref().map(user_error).unwrap_or_default();
                    h_flex()
                        .relative()
                        .h(rem_px(FILE_ROW))
                        .w_full()
                        .px(rem_px(12.0))
                        .gap(rem_px(10.0))
                        .when(index > 0, |row| {
                            row.child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .left(rem_px(12.0))
                                    .right(rem_px(12.0))
                                    .h(px(1.0))
                                    .bg(ink.hairline),
                            )
                        })
                        .child(art.element(26.0, ink.fg))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w(px(0.0))
                                .child(
                                    div()
                                        .text_size(rem_px(13.0))
                                        .line_height(rem_px(18.0))
                                        .truncate()
                                        .child(file_name(&file.path)),
                                )
                                .child(note(why, ink.muted)),
                        )
                        .into_any_element()
                };
                entity.update(cx, |panel, cx| {
                    range
                        .filter_map(|index| Some((index, kept.get(index)?)))
                        .map(|(index, file)| {
                            row(index, file, panel.file_glyph(&file.path, false, cx))
                        })
                        .collect()
                })
            }
        })
        .size_full();
        column(
            440.0,
            vec![
                head.into_any_element(),
                headline(if deleted > 0 {
                    rust_i18n::t!("cleanup_freed", size = format_size(bytes)).into_owned()
                } else {
                    tr("cleanup_nothing_deleted")
                })
                .child(kit::dialog_text(detail.join(" · "), cx))
                .when(report.cancelled, |text| {
                    text.child(kit::dialog_text(tr("cleanup_cancelled"), cx))
                })
                .children(report.error.as_deref().map(|error| {
                    kit::dialog_text(user_error(error), cx).text_color(cx.theme().danger)
                }))
                .into_any_element(),
                if kept.is_empty() {
                    div().into_any_element()
                } else {
                    div()
                        .w_full()
                        .h(rem_px(FILE_ROW * shown))
                        .flex_none()
                        .rounded(rem_px(10.0))
                        .rounded_smoothing_ios()
                        .bg(ink.fill)
                        .child(list)
                        .into_any_element()
                },
                Button::new("cleanup-finish")
                    .primary()
                    .label(tr("convert_done"))
                    .tab_stop(false)
                    .on_click(cx.listener(|panel, _, window, cx| panel.close(window, cx)))
                    .into_any_element(),
            ],
            window,
            cx,
        )
        .into_any_element()
    }
}

/// What a screen reader says of a box when `some` files of `all` are ticked.
fn toggled(some: usize, all: usize) -> Toggled {
    match some {
        0 => Toggled::False,
        some if some == all => Toggled::True,
        _ => Toggled::Mixed,
    }
}

/// A check box that also says "some of them", which the toolkit's cannot.
fn tick_box(id: impl Into<ElementId>, state: Toggled, disabled: bool, cx: &App) -> AnyElement {
    if state != Toggled::Mixed {
        return Checkbox::new(id)
            .checked(state == Toggled::True)
            .tab_stop(false)
            .disabled(disabled)
            .into_any_element();
    }
    let theme = cx.theme();
    h_flex()
        .flex_none()
        .justify_center()
        .size_4()
        .rounded(theme.radius.min(px(5.0)))
        .bg(theme.primary)
        .when(disabled, |tick| tick.opacity(0.5))
        .child(
            div()
                .w(rem_px(8.0))
                .h(rem_px(1.5))
                .rounded(rem_px(1.0))
                .bg(theme.primary_foreground),
        )
        .into_any_element()
}

/// Lines of a page, in a column that stays in the middle and scrolls when it must.
fn column(
    width: f32,
    lines: Vec<AnyElement>,
    window: &mut Window,
    cx: &mut gpui::App,
) -> Stateful<Div> {
    kit::scroll_area("cleanup-page", window, cx)
        .flex()
        .flex_col()
        .flex_1()
        .w_full()
        .child(
            v_flex()
                .flex_none()
                .items_center()
                .m_auto()
                .w_full()
                .max_w(rem_px(width + 40.0))
                .px(rem_px(20.0))
                .pb(rem_px(28.0))
                .gap(rem_px(16.0))
                .children(lines),
        )
}

fn title(text: impl Into<SharedString>) -> Div {
    div()
        .flex_none()
        .text_size(rem_px(22.0))
        .line_height(rem_px(28.0))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text.into())
}

/// The title of a page that has nothing left to do, with what follows it in the middle.
fn headline(text: impl Into<SharedString>) -> Div {
    v_flex()
        .flex_none()
        .w_full()
        .gap(rem_px(4.0))
        .text_center()
        .child(title(text))
}

fn note(text: impl Into<SharedString>, color: Hsla) -> Div {
    div()
        .text_size(rem_px(12.0))
        .line_height(rem_px(16.0))
        .font_features(kit::figures())
        .text_color(color)
        .truncate()
        .child(text.into())
}

fn badge(glyph: AtlasIcon, hue: u32) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(rem_px(52.0))
        .rounded_full()
        .bg(rgb(hue))
        .child(icon(glyph, 26.0, white()))
}

#[cfg(test)]
mod tests {
    // Not a glob: GPUI has a `test` attribute of its own.
    use super::{CatState, DiskEntry, PathBuf};

    #[test]
    fn only_ticked_files_are_handed_over_with_their_own_folder() {
        let file = |path: &str, bytes| DiskEntry {
            path: path.into(),
            bytes,
            directory: false,
        };
        let mut cat = CatState::new("cleanup_cat_dev", vec!["/npm".into(), "/pip".into()]);
        cat.add(0, &[file("/npm/a", 10), file("/npm/b", 30)]);
        cat.add(1, &[file("/pip/c", 20)]);
        assert_eq!((cat.pending, cat.bytes, cat.chosen), (0, 60, (60, 3)));
        // Largest first: /npm/b, /pip/c, /npm/a.
        cat.tick(Some(1), false);
        assert_eq!(cat.chosen, (40, 2));
        let jobs: Vec<_> = cat.jobs().collect();
        assert_eq!(
            jobs,
            [("/npm".into(), vec!["/npm/b".into(), "/npm/a".into()])]
                as [(PathBuf, Vec<PathBuf>); 1]
        );
        cat.tick(None, false);
        assert_eq!((cat.chosen, cat.jobs().count()), ((0, 0), 0));
    }
}
