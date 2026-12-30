//! Pure evidence gate for v4 interaction delivery recovery. No route changes,
//! network operations, credentials, or application payloads are handled here.
use std::time::{Duration, Instant};

const STALL: Duration = Duration::from_secs(3);
// The actor publishes each bounded tick (~20ms), even without an ACK.
// A delayed or absent actor is not evidence of an unhealthy physical path.
const MAX_SAMPLE_AGE: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug)]
pub(in crate::zzlink) struct InputAckSample {
    pub epoch: u64,
    pub sampled_at: Instant,
    // Authenticated peer *application acceptance* ACK (not incoming count,
    // socket/QUIC ACK, egress queue admission, or generic heartbeat).
    pub acked: u64,
    // Exclusive sequence upper bound of fully admitted Input records.
    pub fully_enqueued: u64,
    // Conservative gate for any outstanding Control fences/deferred fence
    // ahead of input. A causally blocked input is not a path failure.
    pub control_pending: bool,
}

#[derive(Default, Debug)]
pub(in crate::zzlink) struct InputAckHealth {
    epoch: Option<u64>,
    acked: Option<u64>,
    last_sample: Option<Instant>,
    fully_enqueued: Option<u64>,
    stalled_since: Option<Instant>,
    requested: bool,
}
impl InputAckHealth {
    pub(in crate::zzlink) fn observe(
        &mut self,
        now: Instant,
        confirmed_quic_epoch: Option<u64>,
        authorized: bool,
        sample: Option<InputAckSample>,
        verified_healthy_relay: bool,
    ) -> bool {
        // The caller derives the epoch from the local confirmed QUIC route
        // and enforces existing owner/policy and exact carrier-session scope.
        // Transient loss of eligibility clears evidence, not a request latch.
        let Some(epoch) = confirmed_quic_epoch.filter(|_| authorized) else {
            self.stalled_since = None;
            return false;
        };
        if self.epoch != Some(epoch) {
            *self = Self { epoch: Some(epoch), ..Self::default() };
        }
        let Some(s) = sample.filter(|s| {
            s.epoch == epoch
                && s.sampled_at <= now
                && now.duration_since(s.sampled_at) <= MAX_SAMPLE_AGE
        }) else {
            self.stalled_since = None;
            return false;
        };
        // An older sample or backwards ACK cannot advance or preserve an
        // evidence timer. In particular, never infer missing ACKs from
        // a partial record or counters from a previous physical route.
        if self.last_sample.is_some_and(|t| s.sampled_at < t)
            || self.acked.is_some_and(|a| s.acked < a)
            || self.fully_enqueued.is_some_and(|n| s.fully_enqueued < n)
        {
            self.stalled_since = None;
            return false;
        }
        if self.last_sample.is_some_and(|t| s.sampled_at.duration_since(t) > MAX_SAMPLE_AGE) {
            self.stalled_since = None;
        }
        let progress = self.acked.map_or(true, |a| s.acked > a);
        self.acked = Some(s.acked);
        self.fully_enqueued = Some(s.fully_enqueued);
        self.last_sample = Some(s.sampled_at);
        if progress || s.control_pending || s.fully_enqueued <= s.acked {
            self.stalled_since = None;
        }
        if s.control_pending || s.fully_enqueued <= s.acked || self.requested {
            return false;
        }
        let since = *self.stalled_since.get_or_insert(now);
        if verified_healthy_relay && now.saturating_duration_since(since) >= STALL {
            self.requested = true;
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(now: Instant, epoch: u64, acked: u64, full: u64, fence: bool) -> InputAckSample {
        InputAckSample { epoch, sampled_at: now, acked, fully_enqueued: full, control_pending: fence }
    }
    #[test]
    fn only_fully_admitted_input_can_start_a_stall_and_request_once() {
        let mut h = InputAckHealth::default();
        let t = Instant::now();
        let q = Some(1);
        assert!(!h.observe(t, q, true, Some(sample(t, 1, 5, 5, false)), true));
        // A long file/audio/video-only backlog cannot enter this Input API.
        let t = t + Duration::from_secs(8);
        assert!(!h.observe(t, q, true, Some(sample(t, 1, 5, 5, false)), true));
        assert!(!h.observe(t, q, true, Some(sample(t, 1, 5, 6, false)), true));
        for offset in 1..=2 {
            let now = t + Duration::from_secs(offset);
            // New writes and duplicate ACKs do not reset stalled evidence.
            assert!(!h.observe(now, q, true, Some(sample(now, 1, 5, 6 + offset, false)), true));
        }
        let now = t + STALL;
        // Valid stall without healthy relay does not request fallback.
        assert!(!h.observe(now, q, true, Some(sample(now, 1, 5, 9, false)), false));
        assert!(h.observe(now, q, true, Some(sample(now, 1, 5, 9, false)), true));
        let now = now + Duration::from_secs(5);
        assert!(!h.observe(now, q, true, Some(sample(now, 1, 5, 9, false)), true));
    }
    #[test]
    fn ack_progress_idle_and_epoch_changes_reset_the_clock() {
        let mut h = InputAckHealth::default();
        let start = Instant::now();
        for i in 0..=3 {
            let now = start + Duration::from_secs(i);
            assert!(!h.observe(now, Some(1), true, Some(sample(now, 1, i, i + 1, false)), true));
        }
        let now = start + Duration::from_secs(6);
        assert!(!h.observe(now, Some(1), true, Some(sample(now, 1, 4, 4, false)), true));
        let now = now + Duration::from_secs(3);
        assert!(!h.observe(now, Some(1), true, Some(sample(now, 1, 4, 5, false)), true));
        for offset in 1..=2 {
            let t = now + Duration::from_secs(offset);
            assert!(!h.observe(t, Some(1), true, Some(sample(t, 1, 4, 5, false)), true));
        }
        let now = now + STALL;
        assert!(h.observe(now, Some(1), true, Some(sample(now, 1, 4, 5, false)), true));
        assert!(!h.observe(now, None, true, Some(sample(now, 1, 4, 5, false)), true));
        let now = now + Duration::from_secs(1);
        assert!(!h.observe(now, Some(1), true, Some(sample(now, 1, 4, 5, false)), true));
        assert!(!h.observe(now, Some(2), true, Some(sample(now, 1, 4, 5, false)), true));
        assert!(!h.observe(now, Some(2), true, Some(sample(now, 2, 4, 5, false)), true));
        for offset in 1..=2 {
            let t = now + Duration::from_secs(offset);
            assert!(!h.observe(t, Some(2), true, Some(sample(t, 2, 4, 5, false)), true));
        }
        let now = now + STALL;
        assert!(h.observe(now, Some(2), true, Some(sample(now, 2, 4, 5, false)), true));
    }
    #[test]
    fn stale_fenced_unauthorized_and_backward_samples_are_not_stall_evidence() {
        let mut h = InputAckHealth::default();
        let start = Instant::now();
        let q = Some(9);
        assert!(!h.observe(start, q, true, Some(sample(start, 9, 7, 8, false)), true));
        let t = start + STALL;
        assert!(!h.observe(t, q, true, Some(sample(start, 9, 7, 8, false)), true));
        assert!(!h.observe(t, q, true, Some(sample(t, 9, 7, 8, true)), true));
        let t = t + STALL;
        assert!(!h.observe(t, q, false, Some(sample(t, 9, 7, 8, false)), true));
        assert!(!h.observe(t, q, true, Some(sample(t, 9, 7, 8, false)), true));
        let t = t + STALL;
        assert!(!h.observe(t, q, true, Some(sample(t, 9, 6, 8, false)), true));
        assert!(!h.observe(t, q, true, Some(sample(t, 9, 7, 8, false)), true));
        let t = t + Duration::from_millis(500);
        assert!(!h.observe(t, q, true, Some(sample(t-Duration::from_secs(1), 9, 7, 8, false)), true));
        let t = t + STALL;
        assert!(!h.observe(t, q, true, Some(sample(t, 9, 7, 8, false)), true));
        for offset in 1..=2 {
            let now = t + Duration::from_secs(offset);
            assert!(!h.observe(now, q, true, Some(sample(now, 9, 7, 8, false)), true));
        }
        let t = t + STALL;
        assert!(h.observe(t, q, true, Some(sample(t, 9, 7, 8, false)), true));
    }
}
