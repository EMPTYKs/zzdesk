//! Bounded checkpoints for the mobile file-transfer task center.
//! Reuses TransferSerde; does not create a queue, modify resume offsets,
//! or permit a cold restart to automatically replay an unfinished job.
use base::fs::TransferJobMeta;
use hbb_common::{config::TransferSerde, tokio::time::{Duration, Instant}};

const CHECK_INTERVAL: Duration = Duration::from_secs(5);

pub(super) struct MobileTransferCheckpoint {
    // None means no login snapshot, or an unreadable snapshot. Never
    // overwrite that metadata, and wait for ALL saved jobs to be restored.
    pending: Option<Vec<TransferJobMeta>>,
    snapshot: TransferSerde,
    checked_at: Instant,
}

impl Default for MobileTransferCheckpoint {
    fn default() -> Self {
        Self {
            pending: None,
            snapshot: TransferSerde::default(),
            checked_at: Instant::now(),
        }
    }
}

impl MobileTransferCheckpoint {
    pub(super) fn begin(&mut self, snapshot: TransferSerde) {
        self.pending = snapshot
            .read_jobs
            .iter()
            .chain(snapshot.write_jobs.iter())
            .filter(|job| !job.is_empty())
            .map(|job| serde_json::from_str(job))
            .collect::<Result<Vec<TransferJobMeta>, _>>()
            .ok();
        self.snapshot = snapshot;
        self.checked_at = Instant::now();
    }

    // A cold restoration can assign new job IDs. Match the exact existing
    // metadata fields instead, and consume only one matching pending job.
    pub(super) fn restored(
        &mut self,
        source: &str,
        destination: &str,
        file_num: i32,
        show_hidden: bool,
        is_remote: bool,
    ) {
        let Some(pending) = &mut self.pending else { return };
        let (remote, to) = if is_remote {
            (source, destination)
        } else {
            (destination, source)
        };
        if let Some(index) = pending.iter().position(|p| {
            p.remote == remote
                && p.to == to
                && p.file_num == file_num
                && p.show_hidden == show_hidden
                && p.is_remote == is_remote
        }) {
            pending.remove(index);
        }
    }

    pub(super) fn ready(&self) -> bool {
        self.pending.as_ref().is_some_and(Vec::is_empty)
    }

    pub(super) fn measure(&mut self, now: Instant, force: bool) -> bool {
        if !self.ready() || (!force && now.duration_since(self.checked_at) < CHECK_INTERVAL) {
            return false;
        }
        self.checked_at = now;
        true
    }

    pub(super) fn changed(&self, transfer: &TransferSerde) -> bool {
        &self.snapshot != transfer
    }

    pub(super) fn matches_stored(&self, transfer: &TransferSerde) -> bool {
        &self.snapshot == transfer
    }

    pub(super) fn mark_saved(&mut self, transfer: TransferSerde) {
        self.snapshot = transfer;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pending(remote: &str, local: &str, download: bool) -> String {
        serde_json::json!({
            "remote": remote, "to": local, "file_num": 3,
            "id": 7, "show_hidden": false, "is_remote": download
        }).to_string()
    }

    #[test]
    fn all_saved_jobs_must_be_restored_before_checkpoint() {
        let mut gate = MobileTransferCheckpoint::default();
        let saved = TransferSerde {
            read_jobs: vec![pending("/remote/upload", "/local/upload", false)],
            write_jobs: vec![pending("/remote/download", "/local/download", true)],
        };
        gate.begin(saved.clone());
        gate.restored("/remote/download", "/local/download", 3, false, true);
        assert!(!gate.measure(Instant::now(), true));
        // Mismatched direction or offset cannot consume the pending job.
        gate.restored("/local/upload", "/remote/upload", 0, false, false);
        assert!(!gate.ready());
        gate.restored("/local/upload", "/remote/upload", 3, false, false);
        assert!(gate.measure(Instant::now(), true));
        assert!(gate.matches_stored(&saved));
    }

    #[test]
    fn interval_and_change_detection_allow_safe_empty_checkpoint() {
        let mut gate = MobileTransferCheckpoint::default();
        gate.begin(TransferSerde::default());
        let now = Instant::now();
        assert!(gate.measure(now, true));
        assert!(!gate.measure(now + Duration::from_secs(1), false));
        assert!(gate.measure(now + CHECK_INTERVAL, false));
        let saved = TransferSerde {
            read_jobs: vec![],
            write_jobs: vec![pending("/r", "/l", true)],
        };
        assert!(gate.changed(&saved));
        gate.mark_saved(saved.clone());
        assert!(!gate.changed(&saved));
        assert!(gate.changed(&TransferSerde::default()));
        // A concurrent session wrote something else; do not overwrite it.
        assert!(!gate.matches_stored(&TransferSerde::default()));
    }

    #[test]
    fn corrupt_snapshot_and_duplicate_entries_are_not_silently_discarded() {
        let mut gate = MobileTransferCheckpoint::default();
        gate.begin(TransferSerde {
            read_jobs: vec!["invalid-json".into()],
            write_jobs: vec![],
        });
        assert!(!gate.measure(Instant::now(), true));
        let job = pending("/r", "/l", true);
        gate.begin(TransferSerde {
            read_jobs: vec![],
            write_jobs: vec![job.clone(), job],
        });
        gate.restored("/r", "/l", 3, false, true);
        assert!(!gate.ready());
        gate.restored("/r", "/l", 3, false, true);
        assert!(gate.ready());
    }
}
