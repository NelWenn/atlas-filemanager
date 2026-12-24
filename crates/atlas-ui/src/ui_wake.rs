//! Coalesced worker/OS notifications for the foreground maintenance task.
//! Receivers park without a timer while their window has no pending work.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

static LISTENERS: Mutex<Vec<flume::Sender<()>>> = Mutex::new(Vec::new());

pub(crate) fn subscribe() -> flume::Receiver<()> {
    let (tx, rx) = flume::bounded(1);
    LISTENERS.lock().unwrap_or_else(|e| e.into_inner()).push(tx);
    rx
}

static REDRAW: AtomicBool = AtomicBool::new(false);

/// What every view reads from a shared cache (volume names, type icons) has just arrived,
/// maybe after the first frame.
pub(crate) fn redraw() {
    REDRAW.store(true, Ordering::Release);
    wake();
}

pub(crate) fn take_redraw() -> bool {
    REDRAW.swap(false, Ordering::AcqRel)
}

pub(crate) fn wake() {
    LISTENERS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|tx| !matches!(tx.try_send(()), Err(flume::TrySendError::Disconnected(()))));
}
