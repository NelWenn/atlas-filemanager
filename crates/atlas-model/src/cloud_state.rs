#![allow(dead_code)] // reason: retained API surface not exercised by every GPUI flow yet
//! UI-facing state for the cloud extension (feature `cloud`).
//!
//! Mirrors what the cloud worker reports via `BgResult`; the worker owns the
//! authoritative rclone state, this is just what the sidebar/dialogs render.

use crate::cloud_model::{
    AccessKind, CloudRemote, RemoteId, Transfer, TransferId, TransferSnapshot, TransferState,
};
use std::collections::HashMap;
use std::time::Instant;

/// Which backend the add-remote dialog is configuring.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddRemoteKind {
    Sftp,
    Ftp,
    WebDav,
    Smb,
    GoogleDrive,
    OneDrive,
    Dropbox,
}

impl AddRemoteKind {
    /// OAuth kinds need no host/credentials — the dialog hides those fields.
    pub const fn is_oauth(&self) -> bool {
        matches!(self, Self::GoogleDrive | Self::OneDrive | Self::Dropbox)
    }
}

/// Part of the add-remote dialog an error is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddRemoteField {
    Host,
    SignIn,
}

/// Scratch fields for the add-remote dialog.
#[derive(Debug, Clone)]
pub struct AddRemoteForm {
    /// `None` while the dialog still asks which service.
    pub kind: Option<AddRemoteKind>,
    pub name: String,
    pub host: String,
    pub port: String,
    pub user: String,
    pub password: String,
    pub oauth_client_id: String,
    pub oauth_client_secret: String,
    pub show_oauth_advanced: bool,
    pub access: AccessKind,
}

impl Default for AddRemoteForm {
    fn default() -> Self {
        Self {
            kind: None,
            name: String::new(),
            host: String::new(),
            port: String::new(),
            user: String::new(),
            password: String::new(),
            oauth_client_id: String::new(),
            oauth_client_secret: String::new(),
            show_oauth_advanced: false,
            access: AccessKind::Mount,
        }
    }
}

/// Since when a transfer runs, and when it ended.
#[derive(Debug, Clone, Copy, Default)]
pub struct Followed {
    pub running: Option<Instant>,
    pub ended: Option<Instant>,
}

#[derive(Default)]
pub struct CloudState {
    pub remotes: Vec<CloudRemote>,
    /// Remotes whose mount was user-initiated, so the focused pane navigates into
    /// them once mounted (auto-mounted remotes are absent → no navigation hijack).
    pub navigate_on_mount: std::collections::HashSet<RemoteId>,
    pub transfers: TransferSnapshot,
    /// rclone binary download progress `(done, total)` while fetching.
    pub rclone_progress: Option<(u64, u64)>,
    pub ready: bool,
    pub last_error: Option<String>,
    /// Why the add dialog could not go on, and the field that says so.
    pub add_error: Option<(AddRemoteField, String)>,
    pub show_add_dialog: bool,
    pub add_form: AddRemoteForm,
    /// Transfers seen at work since launch. What the snapshot holds besides them is
    /// history.
    pub followed: HashMap<TransferId, Followed>,
    /// The first snapshot, with that history, has come.
    history_read: bool,
    /// ID of the remote currently being renamed (`None` = overlay closed).
    pub renaming_remote_id: Option<RemoteId>,
    /// SMB shares opened through the OS (Windows), listed under Network.
    pub network_shares: Vec<crate::network_share::NetworkShare>,
    /// A share connection is in flight; the add dialog stays open until it ends.
    pub share_connecting: bool,
}

impl CloudState {
    #[allow(dead_code)] // symmetric accessor; used by later-phase read paths
    pub fn remote(&self, id: &str) -> Option<&CloudRemote> {
        self.remotes.iter().find(|r| r.id == id)
    }
    pub fn remote_mut(&mut self, id: &str) -> Option<&mut CloudRemote> {
        self.remotes.iter_mut().find(|r| r.id == id)
    }

    /// Take the manager's new snapshot, noting which transfers start and end with it.
    /// `false` when only byte counts moved.
    pub fn follow(&mut self, snapshot: TransferSnapshot, now: Instant) -> bool {
        let mut followed = std::mem::take(&mut self.followed);
        let history = !std::mem::replace(&mut self.history_read, true);
        let listed = std::mem::take(&mut self.transfers);
        self.followed = snapshot
            .iter()
            .filter_map(|transfer| {
                let ended = transfer.state.is_terminal();
                let mut times = match followed.remove(&transfer.id) {
                    Some(times) => times,
                    // One that is refused at once is born ended.
                    None if ended && (history || listed.iter().any(|t| t.id == transfer.id)) => {
                        return None
                    }
                    None => Followed::default(),
                };
                if ended {
                    times.ended.get_or_insert(now);
                } else {
                    times.ended = None;
                }
                // A transfer that waited starts over.
                if transfer.state == TransferState::Running {
                    times.running.get_or_insert(now);
                } else {
                    times.running = None;
                }
                Some((transfer.id, times))
            })
            .collect();
        let states = |list: &TransferSnapshot| -> Vec<(TransferId, TransferState)> {
            list.iter().map(|t| (t.id, t.state.clone())).collect()
        };
        let news = states(&snapshot) != states(&listed);
        self.transfers = snapshot;
        news
    }

    /// When a transfer that went well leaves the screen. A failure waits to be dismissed.
    pub fn leaves_at(&self, transfer: &Transfer) -> Option<Instant> {
        let failed = matches!(
            transfer.state,
            TransferState::Failed(_) | TransferState::Interrupted(_)
        );
        let ended = self.followed.get(&transfer.id)?.ended?;
        (!failed).then(|| ended + crate::ops::ENDED_LINGER)
    }

    /// Stop following what has been on screen long enough; `true` if anything left.
    pub fn forget_ended(&mut self, now: Instant) -> bool {
        let gone: Vec<TransferId> = self
            .transfers
            .iter()
            .filter(|transfer| self.leaves_at(transfer).is_some_and(|at| at <= now))
            .map(|transfer| transfer.id)
            .collect();
        for id in &gone {
            self.followed.remove(id);
        }
        !gone.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cloud_model::TransferKind;

    fn transfer(id: TransferId, state: TransferState) -> Transfer {
        Transfer {
            id,
            kind: TransferKind::Upload,
            label: String::new(),
            remote_id: "drive".into(),
            remote_path: String::new(),
            local_path: Default::default(),
            state,
            bytes_done: 0,
            bytes_total: 0,
            retries: 0,
            open_on_done: false,
            delete_source: false,
            source: None,
        }
    }

    #[test]
    fn a_transfer_refused_at_once_is_shown_and_history_is_not() {
        let now = Instant::now();
        let mut cloud = CloudState::default();
        let old = transfer(1, TransferState::Failed("yesterday".into()));
        let refused = transfer(2, TransferState::Failed("offline".into()));
        cloud.follow(vec![old.clone()], now);
        assert!(cloud.followed.is_empty());
        assert!(cloud.follow(vec![old.clone(), refused.clone()], now));
        assert!(cloud.followed.keys().eq([&2]));
        // Dismissed, it stays away.
        cloud.followed.clear();
        cloud.follow(vec![old, refused], now);
        assert!(cloud.followed.is_empty());
    }
}
