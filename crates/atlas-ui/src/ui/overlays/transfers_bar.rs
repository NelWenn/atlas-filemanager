//! The transfers card: one line per operation under way, bottom right. It leaves by itself
//! once they are over, and shrinks to a round button for whoever wants the room.

use super::activity::Activity;
#[cfg(feature = "provider-host")]
use crate::app::cloud::CloudAction;
use crate::app::App;
use crate::ui::humanize::{count_items, format_size};
use crate::ui::icons::{icon, AtlasIcon};
use crate::ui::{kit, rem_px, surface};
#[cfg(feature = "provider-host")]
use atlas_model::cloud_model::{Transfer, TransferId, TransferKind, TransferState};
use atlas_model::ops::{EndedOp, OpKind, OpOutcome, OpState};
use gpui::prelude::*;
use gpui::ColorExt as _;
use gpui::{
    canvas, div, fill, font, outline, point, px, size, AnyElement, Bounds, Context, Entity, Font,
    FontFeatures, FontWeight, Hsla, PathBuilder, SharedString, Window,
};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::tooltip::Tooltip;
use gpui_component::{h_flex, v_flex, ActiveTheme as _};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// What is over sooner than this never had a line.
pub(crate) const ROW_DELAY: Duration = Duration::from_millis(400);

const WIDTH: f32 = 344.0;
const PADDING: f32 = 14.0;
const ROW: f32 = 54.0;
/// A failure told in one line has no bar.
const SHORT_ROW: f32 = 42.0;
const ROW_GAP: f32 = 14.0;
const TILE: f32 = 30.0;
/// Between a line's picture and its words.
const GAP: f32 = 10.0;
const PRESS_GAP: f32 = 8.0;
const PRESS: f32 = 22.0;
/// More lines than this scroll; half of one tells that there are more.
const ROWS_SHOWN: f32 = 4.5;
/// The round button, once reduced.
const BUTTON: f32 = 44.0;
/// To the window's edges.
const MARGIN: f32 = 24.0;

/// One line of the card.
struct Row {
    subject: Subject,
    glyph: AtlasIcon,
    title: String,
    stage: Stage,
    /// Unknown while there is nothing to measure.
    fraction: Option<f32>,
    detail: String,
    presses: Vec<Press>,
}

#[derive(Clone)]
enum Subject {
    Op(u64),
    /// Several files wait, or have failed, together.
    #[cfg(feature = "provider-host")]
    Cloud(Vec<TransferId>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Running,
    Waiting,
    Done,
    Cancelled,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Press {
    #[cfg(feature = "provider-host")]
    Pause,
    #[cfg(feature = "provider-host")]
    Resume,
    #[cfg(feature = "provider-host")]
    Retry,
    Cancel,
    Dismiss,
}

impl Press {
    fn face(self) -> (AtlasIcon, String) {
        let (glyph, label) = match self {
            #[cfg(feature = "provider-host")]
            Self::Pause => (AtlasIcon::Pause, rust_i18n::t!("cleanup_pause")),
            #[cfg(feature = "provider-host")]
            Self::Resume => (AtlasIcon::Play, rust_i18n::t!("cleanup_resume")),
            #[cfg(feature = "provider-host")]
            Self::Retry => (AtlasIcon::ArrowClockwise, rust_i18n::t!("transfers_retry")),
            Self::Cancel => (AtlasIcon::X, rust_i18n::t!("overlay_cancel")),
            Self::Dismiss => (AtlasIcon::X, rust_i18n::t!("properties_close")),
        };
        (glyph, label.into_owned())
    }
}

impl Row {
    fn key(&self) -> SharedString {
        match &self.subject {
            Subject::Op(id) => format!("op-{id}"),
            #[cfg(feature = "provider-host")]
            Subject::Cloud(ids) => match ids.as_slice() {
                [id] => format!("cloud-{id}"),
                _ if self.stage == Stage::Failed => "cloud-failed".into(),
                _ => "cloud-waiting".into(),
            },
        }
        .into()
    }

    fn height(&self, font: &Font, window: &Window) -> f32 {
        if self.stage != Stage::Failed || self.detail.contains('\n') {
            return ROW;
        }
        let presses = PRESS_GAP + PRESS * self.presses.len() as f32;
        let room = WIDTH - 2.0 * PADDING - TILE - GAP - presses;
        let reason = self.detail.clone();
        let line = surface::shape_text(reason, font, px(12.0), Hsla::default(), window);
        if surface::line_width(&line) <= room {
            SHORT_ROW
        } else {
            ROW
        }
    }
}

fn rows(app: &App, now: Instant) -> Vec<Row> {
    let ops = &app.state.ops;
    let running = ops
        .active_ops
        .iter()
        .filter(|(_, op)| now.duration_since(op.started_at) >= ROW_DELAY)
        .map(|(id, op)| (*id, running_row(*id, op, now)));
    let ended = ops.ended.iter().map(|op| (op.id, ended_row(op)));
    let mut rows: Vec<(u64, Row)> = running.chain(ended).collect();
    rows.sort_unstable_by_key(|(id, _)| *id);
    let rows = rows.into_iter().map(|(_, row)| row);
    #[cfg(feature = "provider-host")]
    let rows = rows.chain(cloud_rows(&app.state.cloud, now));
    rows.collect()
}

const fn op_glyph(kind: OpKind) -> AtlasIcon {
    match kind {
        OpKind::Copy => AtlasIcon::Copy,
        OpKind::Move => AtlasIcon::ArrowRight,
        OpKind::Trash | OpKind::Delete | OpKind::EmptyBin => AtlasIcon::Trash,
        OpKind::Restore => AtlasIcon::ArrowCounterClockwise,
        OpKind::Compress | OpKind::Extract => AtlasIcon::FileZip,
        OpKind::Symlink | OpKind::Shortcut => AtlasIcon::ArrowUpRight,
    }
}

fn running_row(id: u64, op: &OpState, now: Instant) -> Row {
    let stopping = op.cancel.load(Ordering::Relaxed);
    let (fraction, detail) = if op.bytes_total > 0 {
        let since = now.duration_since(op.started_at);
        figures(op.bytes_done, op.bytes_total, Some(since))
    } else if op.total > 1 && op.done > 0 {
        let text = rust_i18n::t!(
            "op_done_items",
            done = op.done,
            total = count_items(usize::try_from(op.total).unwrap_or(usize::MAX))
        );
        (Some(op.done as f32 / op.total as f32), text.into_owned())
    } else {
        (None, rust_i18n::t!("op_busy").into_owned())
    };
    Row {
        subject: Subject::Op(id),
        glyph: op_glyph(op.kind),
        title: op.label.clone(),
        stage: if stopping {
            Stage::Waiting
        } else {
            Stage::Running
        },
        fraction,
        detail: if stopping {
            rust_i18n::t!("cloud_transfer_cancelling").into_owned()
        } else {
            detail
        },
        // Alone with its flag: nobody would hear a request to stop.
        presses: if stopping || Arc::strong_count(&op.cancel) == 1 {
            Vec::new()
        } else {
            vec![Press::Cancel]
        },
    }
}

fn ended_row(op: &EndedOp) -> Row {
    let (stage, glyph, detail) = match &op.outcome {
        OpOutcome::Done => (
            Stage::Done,
            AtlasIcon::Check,
            rust_i18n::t!("cloud_transfer_done").into_owned(),
        ),
        OpOutcome::Cancelled(0) => (
            Stage::Cancelled,
            op_glyph(op.kind),
            rust_i18n::t!("cloud_transfer_cancelled").into_owned(),
        ),
        OpOutcome::Cancelled(done) => {
            let done = count_items(usize::try_from(*done).unwrap_or(usize::MAX));
            (
                Stage::Cancelled,
                op_glyph(op.kind),
                rust_i18n::t!("op_cancelled_partial", done = done).into_owned(),
            )
        }
        OpOutcome::Failed(reasons) => (
            Stage::Failed,
            AtlasIcon::Warning,
            crate::app::ops::op_failure_text(reasons),
        ),
    };
    Row {
        subject: Subject::Op(op.id),
        glyph,
        title: op.label.clone(),
        stage,
        fraction: Some(if stage == Stage::Cancelled { 0.0 } else { 1.0 }),
        detail,
        presses: if stage == Stage::Failed {
            vec![Press::Dismiss]
        } else {
            Vec::new()
        },
    }
}

#[cfg(feature = "provider-host")]
fn cloud_rows(cloud: &atlas_model::cloud_state::CloudState, now: Instant) -> Vec<Row> {
    let followed = |wanted: fn(&TransferState) -> bool| -> Vec<&Transfer> {
        cloud
            .transfers
            .iter()
            .filter(|transfer| cloud.followed.contains_key(&transfer.id))
            .filter(|transfer| wanted(&transfer.state))
            .collect()
    };
    let title = |transfer: &Transfer| {
        let what = crate::app::ops::quoted(&transfer.label);
        let id = &transfer.remote_id;
        let place = cloud.remote(id).map_or(id, |remote| &remote.name);
        match transfer.kind {
            TransferKind::Download => rust_i18n::t!("op_downloading", what = what),
            TransferKind::Upload => rust_i18n::t!("op_uploading", what = what, place = place),
            TransferKind::RemoteCopy => rust_i18n::t!("op_copying", what = what, place = place),
        }
        .into_owned()
    };
    let glyph = |transfer: &Transfer| match transfer.kind {
        TransferKind::Download => AtlasIcon::ArrowDown,
        TransferKind::Upload => AtlasIcon::ArrowUp,
        TransferKind::RemoteCopy => AtlasIcon::Copy,
    };
    let row = |transfer: &Transfer| {
        let (fraction, detail) = figures(transfer.bytes_done, transfer.bytes_total, None);
        let (stage, fraction, detail, presses) = match &transfer.state {
            TransferState::Running => {
                let since = cloud.followed.get(&transfer.id).and_then(|f| f.running);
                let since = since.map(|at| now.duration_since(at));
                let (fraction, detail) = figures(transfer.bytes_done, transfer.bytes_total, since);
                (
                    Stage::Running,
                    fraction,
                    detail,
                    vec![Press::Pause, Press::Cancel],
                )
            }
            TransferState::Queued => (
                Stage::Waiting,
                Some(0.0),
                rust_i18n::t!("cloud_transfer_queued").into_owned(),
                vec![Press::Pause, Press::Cancel],
            ),
            TransferState::Paused => {
                let paused = rust_i18n::t!("cloud_transfer_paused");
                let detail = if transfer.bytes_total > 0 {
                    format!("{paused} · {detail}")
                } else {
                    paused.into_owned()
                };
                (
                    Stage::Waiting,
                    fraction.or(Some(0.0)),
                    detail,
                    vec![Press::Resume, Press::Cancel],
                )
            }
            TransferState::Pausing => (
                Stage::Waiting,
                fraction,
                rust_i18n::t!("cloud_transfer_pausing").into_owned(),
                vec![Press::Cancel],
            ),
            TransferState::Cancelling => (
                Stage::Waiting,
                fraction,
                rust_i18n::t!("cloud_transfer_cancelling").into_owned(),
                Vec::new(),
            ),
            TransferState::Cancelled => (
                Stage::Cancelled,
                Some(0.0),
                rust_i18n::t!("cloud_transfer_cancelled").into_owned(),
                Vec::new(),
            ),
            TransferState::Done => (
                Stage::Done,
                Some(1.0),
                rust_i18n::t!("cloud_transfer_done").into_owned(),
                Vec::new(),
            ),
            // It may have gone through after all: no blind second try.
            TransferState::Interrupted(reason) => (
                Stage::Failed,
                Some(1.0),
                reason.clone(),
                vec![Press::Dismiss],
            ),
            TransferState::Failed(reason) => (
                Stage::Failed,
                Some(1.0),
                reason.clone(),
                vec![Press::Retry, Press::Dismiss],
            ),
        };
        Row {
            subject: Subject::Cloud(vec![transfer.id]),
            glyph: match stage {
                Stage::Done => AtlasIcon::Check,
                Stage::Failed => AtlasIcon::Warning,
                _ => glyph(transfer),
            },
            title: title(transfer),
            stage,
            fraction,
            detail,
            presses,
        }
    };
    // Files wait or fail by the hundred: one line speaks for them all.
    let together = |transfers: Vec<&Transfer>, title: &str| {
        let mut line = row(transfers.first()?);
        if transfers.len() > 1 {
            line.title = rust_i18n::t!(title, count = transfers.len()).into_owned();
            if line.stage == Stage::Waiting {
                let size = transfers.iter().map(|transfer| transfer.bytes_total).sum();
                line.detail = if size == 0 {
                    String::new()
                } else {
                    format_size(size)
                };
            }
            line.subject = Subject::Cloud(transfers.iter().map(|t| t.id).collect());
        }
        Some(line)
    };
    let waiting = followed(|state| *state == TransferState::Queued);
    let mut rows: Vec<Row> =
        followed(|state| !state.is_terminal() && *state != TransferState::Queued)
            .into_iter()
            .map(row)
            .collect();
    if rows.is_empty() && waiting.is_empty() {
        // Each of a hundred files would show its end for a moment: the last one is enough.
        let ended =
            followed(|state| matches!(state, TransferState::Done | TransferState::Cancelled));
        let last = ended
            .into_iter()
            .max_by_key(|transfer| cloud.followed.get(&transfer.id).and_then(|f| f.ended));
        rows.extend(last.map(row));
    }
    rows.extend(together(waiting, "transfers_waiting"));
    let failed = followed(|state| {
        matches!(
            state,
            TransferState::Failed(_) | TransferState::Interrupted(_)
        )
    });
    rows.extend(together(failed, "transfers_failed"));
    rows
}

/// How far `done` is from `total` bytes, and the words for it.
fn figures(done: u64, total: u64, since: Option<Duration>) -> (Option<f32>, String) {
    if total == 0 {
        let busy = rust_i18n::t!("op_busy").into_owned();
        return (None, busy);
    }
    let done = done.min(total);
    let text = rust_i18n::t!(
        "op_done_bytes",
        done = format_size(done),
        total = format_size(total)
    );
    let elapsed = since.map_or(0.0, |since| since.as_secs_f64());
    // The first second says little about the next ones.
    let text = if elapsed < 1.0 || done == 0 || done == total {
        text.into_owned()
    } else {
        let left = elapsed * (total - done) as f64 / done as f64;
        format!("{text} · {}", time_left(left))
    };
    (Some((done as f64 / total as f64) as f32), text)
}

/// Minutes, or seconds within the last one, in steps that count down calmly.
fn calm(seconds: f64) -> (u64, u64) {
    let seconds = seconds.ceil() as u64;
    let seconds = if seconds > 15 {
        seconds.div_ceil(5) * 5
    } else {
        seconds
    };
    if seconds < 60 {
        (0, seconds)
    } else {
        (seconds.div_ceil(60), 0)
    }
}

/// "40 s restantes".
fn time_left(seconds: f64) -> String {
    match calm(seconds) {
        (0, ..5) => rust_i18n::t!("time_left_moment"),
        (0, seconds) => rust_i18n::t!("time_left_seconds", count = seconds),
        (1, _) => rust_i18n::t!("time_left_minute"),
        (minutes @ ..60, _) => rust_i18n::t!("time_left_minutes", count = minutes),
        (minutes, _) => rust_i18n::t!(
            "time_left_hours",
            hours = minutes / 60,
            minutes = format!("{:02}", minutes % 60)
        ),
    }
    .into_owned()
}

impl App {
    fn press_transfer(&mut self, subject: &Subject, press: Press) {
        match subject {
            Subject::Op(id) if press == Press::Cancel => {
                if let Some(op) = self.state.ops.active_ops.get(id) {
                    op.cancel.store(true, Ordering::Relaxed);
                }
            }
            Subject::Op(id) => self.state.ops.ended.retain(|op| op.id != *id),
            #[cfg(feature = "provider-host")]
            Subject::Cloud(ids) => {
                for id in ids {
                    let action = match press {
                        Press::Pause => CloudAction::PauseTransfer(*id),
                        Press::Resume => CloudAction::ResumeTransfer(*id),
                        Press::Retry => CloudAction::RetryTransfer(*id),
                        Press::Cancel => CloudAction::CancelTransfer(*id),
                        Press::Dismiss => {
                            self.state.cloud.followed.remove(id);
                            continue;
                        }
                    };
                    self.handle_cloud_action(action);
                }
            }
        }
    }
}

impl Activity {
    pub(super) fn render_transfers(
        &mut self,
        app: &Entity<App>,
        instant: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let rows = rows(app.read(cx), Instant::now());
        if rows.is_empty() {
            self.reduced = false;
            return None;
        }
        let entered = kit::appear("transfers-in", kit::SHEET, instant, window, cx);
        let open = if self.reduced { 0.0 } else { 1.0 };
        let open = kit::glide("transfers-open", open, kit::SHEET, instant, window, cx);
        let font = font(app.read(cx).state.settings.font_family.clone());
        let heights: Vec<f32> = rows.iter().map(|row| row.height(&font, window)).collect();
        let content = heights.iter().map(|height| height + ROW_GAP).sum::<f32>() - ROW_GAP;
        let shown = content.min(ROWS_SHOWN * (ROW + ROW_GAP)) + 2.0 * PADDING;
        let height = kit::glide("transfers-height", shown, kit::GLIDE, instant, window, cx);
        // The converter shrinks to a pill in the same corner.
        let pill = app
            .read(cx)
            .converter
            .as_ref()
            .is_some_and(|c| !c.visible());
        let bottom = kit::glide(
            "transfers-bottom",
            if pill { MARGIN + 60.0 } else { MARGIN },
            kit::GLIDE,
            instant,
            window,
            cx,
        );
        let between = |button: f32, card: f32| button + (card - button) * open;

        let button = (open < 0.99).then(|| {
            self.transfers_button(&rows, instant, window, cx)
                .opacity((1.0 - 2.5 * open).clamp(0.0, 1.0))
        });
        let card = (open > 0.01).then(|| {
            let mut top = 0.0;
            let rows: Vec<AnyElement> = rows
                .into_iter()
                .zip(heights)
                .map(|(row, height)| {
                    let place = (top, height);
                    top += height + ROW_GAP;
                    transfer_row(row, place, app, instant, window, cx)
                })
                .collect();
            div()
                .absolute()
                .right_0()
                .bottom_0()
                // Its border is on the inside.
                .w(rem_px(WIDTH - 2.0))
                .h(rem_px(height - 2.0))
                .opacity(((open - 0.3) / 0.7).clamp(0.0, 1.0))
                .child(
                    div()
                        .id("transfer-rows")
                        .size_full()
                        .overflow_y_scroll()
                        .overflow_fade(kit::soft_ends(&self.scroll))
                        .track_scroll(&self.scroll)
                        .px(rem_px(PADDING - 1.0))
                        .py(rem_px(PADDING - 1.0))
                        .child(
                            div()
                                .relative()
                                .w_full()
                                .h(rem_px(content))
                                .children(rows)
                                .child(self.reduce_button(cx)),
                        ),
                )
                .vertical_scrollbar(&self.scroll)
        });
        let radius = between(BUTTON / 2.0, kit::CARD_RADIUS);
        let panel = kit::floating(div().id("transfers"), radius, cx)
            .absolute()
            .right(rem_px(MARGIN))
            .bottom(rem_px(bottom))
            .w(rem_px(between(BUTTON, WIDTH)))
            .h(rem_px(between(BUTTON, height)))
            .occlude()
            .fade_out(kit::SHEET_EXIT)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .overflow_hidden()
                    .children(card)
                    .children(button),
            );
        Some(kit::sheet_motion(panel, entered).into_any_element())
    }

    fn reduce_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        kit::tool_button("transfers-reduce", AtlasIcon::CaretDown, false, true, cx)
            .absolute()
            .top(rem_px(-2.0))
            .right_0()
            .size(rem_px(PRESS))
            .aria_label(rust_i18n::t!("window_minimize").into_owned())
            .tooltip(|window, cx| {
                Tooltip::new(rust_i18n::t!("window_minimize").into_owned()).build(window, cx)
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.reduced = true;
                cx.notify();
            }))
    }

    /// How far everything is, around what is being done.
    fn transfers_button(
        &self,
        rows: &[Row],
        instant: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let ink = kit::ink(cx);
        let failed = rows.iter().find(|row| row.stage == Stage::Failed);
        let face = failed.or_else(|| rows.first());
        let glyph = face.map_or(AtlasIcon::Copy, |row| row.glyph);
        let tint = if failed.is_some() {
            cx.theme().danger
        } else {
            ink.accent
        };
        let far: f32 = rows.iter().map(|row| row.fraction.unwrap_or(0.0)).sum();
        let far = far / rows.len().max(1) as f32;
        let far = kit::glide("transfers-ring", far, kit::PANEL, instant, window, cx);
        div()
            .id("transfers-open")
            .absolute()
            .right_0()
            .bottom_0()
            .size(rem_px(BUTTON - 2.0))
            .flex()
            .items_center()
            .justify_center()
            .tooltip(|window, cx| {
                Tooltip::new(rust_i18n::t!("transfers_show").into_owned()).build(window, cx)
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.reduced = false;
                cx.notify();
            }))
            .child(
                ring(far.clamp(0.0, 1.0), tint, ink.pressed)
                    .absolute()
                    .inset(rem_px(5.0)),
            )
            .child(icon(glyph, 15.0, ink.fg.opacity(0.82)))
    }
}

fn transfer_row(
    row: Row,
    (top, height): (f32, f32),
    app: &Entity<App>,
    instant: bool,
    window: &mut Window,
    cx: &mut Context<Activity>,
) -> AnyElement {
    let ink = kit::ink(cx);
    let key = row.key();
    let y = kit::glide(
        SharedString::from(format!("{key}-y")),
        top,
        kit::GLIDE,
        instant,
        window,
        cx,
    );
    let failed = row.stage == Stage::Failed;
    let tint = match row.stage {
        Stage::Done => ink.accent,
        Stage::Failed => cx.theme().danger,
        _ => ink.fg.opacity(0.82),
    };
    let tile = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(rem_px(TILE))
        .when(!failed, |tile| tile.mt(rem_px(2.0)))
        .rounded(rem_px(8.0))
        .rounded_smoothing_ios()
        .bg(ink.fill)
        .child(icon(row.glyph, 16.0, tint));
    // The first line leaves its end to the button that reduces the card.
    let title = div()
        .when(top == 0.0, |title| title.mr(rem_px(28.0)))
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis_middle()
        .line_height(rem_px(18.0))
        .font_weight(FontWeight::MEDIUM)
        .child(row.title);
    let buttons = h_flex()
        .flex_none()
        .children(row.presses.into_iter().map(|press| {
            let (glyph, label) = press.face();
            let (app, subject) = (app.clone(), row.subject.clone());
            kit::tool_button(
                SharedString::from(format!("{key}-{press:?}")),
                glyph,
                false,
                true,
                cx,
            )
            .size(rem_px(PRESS))
            .aria_label(label.clone())
            .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
            .on_click(move |_, _, cx| {
                app.update(cx, |app, cx| {
                    app.press_transfer(&subject, press);
                    cx.notify();
                });
            })
        }));
    let detail = div()
        .text_size(rem_px(12.0))
        .line_height(rem_px(16.0))
        .text_color(ink.muted);
    let below = if failed {
        let reason = row.detail.clone();
        h_flex()
            .id(SharedString::from(format!("{key}-reason")))
            .gap(rem_px(PRESS_GAP))
            .pt(rem_px(1.0))
            .tooltip(move |window, cx| Tooltip::new(reason.clone()).build(window, cx))
            .child(
                detail
                    .flex_1()
                    .min_w(px(0.0))
                    .line_clamp(2)
                    .text_ellipsis()
                    .child(row.detail),
            )
            .child(buttons)
            .into_any_element()
    } else {
        let bar = kit::progress(format!("{key}-bar"), row.fraction, instant, window, cx);
        v_flex()
            .child(
                h_flex()
                    .h(rem_px(20.0))
                    .gap(rem_px(PRESS_GAP))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .when(
                                matches!(row.stage, Stage::Waiting | Stage::Cancelled),
                                |bar| bar.opacity(0.4),
                            )
                            .child(bar),
                    )
                    .child(buttons),
            )
            .child(
                detail
                    .truncate()
                    .font_features(FontFeatures(Arc::new(vec![("tnum".into(), 1)])))
                    .child(row.detail),
            )
            .into_any_element()
    };
    h_flex()
        .id(key)
        .absolute()
        .top(rem_px(y))
        .left_0()
        .right_0()
        .h(rem_px(height))
        .when(!failed, |row| row.items_start())
        .gap(rem_px(GAP))
        .text_size(rem_px(13.0))
        .fade_out(kit::SHEET_EXIT)
        .child(tile)
        .child(v_flex().flex_1().min_w(px(0.0)).child(title).child(below))
        .into_any_element()
}

/// A track and its arc, clockwise from noon, with round ends.
fn ring(far: f32, color: Hsla, track: Hsla) -> gpui::Canvas<()> {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let width = bounds.size.width * 0.09;
            let radius = (bounds.size.width - width) / 2.0;
            window.paint_quad(
                outline(bounds, track, Default::default())
                    .corner_radii(bounds.size.width / 2.0)
                    .border_widths(width),
            );
            if far <= 0.0 {
                return;
            }
            let at = |far: f32| {
                let (sin, cos) = ((far - 0.25) * std::f32::consts::TAU).sin_cos();
                bounds.center() + point(radius * cos, radius * sin)
            };
            let mut arc = PathBuilder::stroke(width);
            arc.move_to(at(0.0));
            for step in 1..=64 {
                arc.line_to(at(far * step as f32 / 64.0));
            }
            if let Ok(path) = arc.build() {
                window.paint_path(path, color);
            }
            for end in [0.0, far] {
                let cap = Bounds::centered_at(at(end), size(width, width));
                window.paint_quad(fill(cap, color).corner_radii(width / 2.0));
            }
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_left_counts_down_calmly() {
        assert_eq!(calm(12.2), (0, 13));
        assert_eq!(calm(37.0), (0, 40));
        assert_eq!(calm(58.0), (1, 0));
        assert_eq!(calm(100.0), (2, 0));
        assert_eq!(calm(3_900.0), (65, 0));
    }

    #[test]
    fn an_estimate_needs_a_second_and_a_byte() {
        let words = |done, since| figures(done, 1_000, since).1;
        let bare = words(250, None);
        assert_eq!(words(250, Some(Duration::from_millis(500))), bare);
        assert!(words(250, Some(Duration::from_secs(20))).starts_with(&bare));
        assert_ne!(words(250, Some(Duration::from_secs(20))), bare);
        assert_eq!(words(0, Some(Duration::from_secs(20))), words(0, None));
        assert_eq!(figures(250, 1_000, None).0, Some(0.25));
        assert_eq!(figures(0, 0, None).0, None);
    }
}
