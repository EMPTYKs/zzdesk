//! Runtime quality/idle pacing for a mutually admitted QUIC lane only.
//! Uses authenticated numbered roundtrips, not control toggles or NAT guesses.
use hbb_common::tokio::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Lane {
    Direct,
    Relay,
}
#[derive(Clone, Copy)]
struct Sample {
    ms: u64,
    at: Instant,
}
struct Track {
    pending: Option<(u64, Instant)>,
    next: Instant,
    sample: Option<Sample>,
    ewma: u64,
    jitter: u64,
}
impl Track {
    fn new(now: Instant) -> Self {
        Self {
            pending: None,
            next: now,
            sample: None,
            ewma: 0,
            jitter: 0,
        }
    }
}
pub(super) struct Quality {
    direct: Track,
    relay: Track,
    seq: u64,
    stable: u8,
    bad: u8,
    cadence: Duration,
    degraded: bool,
}
impl Quality {
    pub(super) fn new(now: Instant) -> Self {
        Self {
            direct: Track::new(now),
            relay: Track::new(now),
            seq: 0,
            stable: 0,
            bad: 0,
            cadence: Duration::from_secs(2),
            degraded: false,
        }
    }
    fn track(&mut self, lane: Lane) -> &mut Track {
        match lane {
            Lane::Direct => &mut self.direct,
            Lane::Relay => &mut self.relay,
        }
    }
    pub(super) fn probe(&mut self, lane: Lane, now: Instant) -> Option<u64> {
        let expiry = Duration::from_secs(3);
        let missed = self
            .track(lane)
            .pending
            .is_some_and(|(_, at)| now.saturating_duration_since(at) >= expiry);
        if missed {
            self.track(lane).pending = None;
            if lane == Lane::Direct {
                self.stable = 0;
                self.cadence = Duration::from_secs(1);
                self.bad = 0;
                self.degraded = false;
            }
        }
        let t = self.track(lane);
        if t.pending.is_some() || now < t.next {
            return None;
        }
        let seq = self.seq.checked_add(1)?;
        self.seq = seq;
        let interval = if lane == Lane::Direct {
            self.cadence
        } else {
            Duration::from_secs(4)
        };
        let t = self.track(lane);
        t.pending = Some((seq, now));
        t.next = now + interval;
        Some(seq)
    }
    pub(super) fn pong(&mut self, lane: Lane, seq: u64, now: Instant) -> bool {
        let t = self.track(lane);
        let Some((expected, sent)) = t.pending else {
            return false;
        };
        if seq != expected || now.saturating_duration_since(sent) > Duration::from_secs(3) {
            return false;
        }
        let ms = now
            .saturating_duration_since(sent)
            .as_millis()
            .clamp(1, 3000) as u64;
        t.pending = None;
        t.jitter = t.sample.map_or(0, |s| s.ms.abs_diff(ms));
        t.ewma = if t.ewma == 0 {
            ms
        } else {
            (t.ewma * 3 + ms) / 4
        };
        t.sample = Some(Sample { ms, at: now });
        if lane == Lane::Direct {
            // Conservative adaptive idle maintenance. We do not claim to
            // know a carrier NAT TTL; at most four seconds between probes,
            // and the original eight-second dead path cutoff is unchanged.
            if self.direct.jitter < 25 && ms < 150 {
                self.stable = self.stable.saturating_add(1);
                self.cadence = Duration::from_secs(if self.stable >= 3 { 4 } else { 2 });
            } else {
                self.stable = 0;
                self.cadence = Duration::from_secs(1);
            }
            self.direct.next=sent+self.cadence;
            if let Some(relay) = self
                .relay
                .sample
                .filter(|s| now.saturating_duration_since(s.at) < Duration::from_secs(8))
            {
                let relay = self.relay.ewma.max(relay.ms);
                // Compare measured application path RTT, with a material
                // margin and multiple fresh confirmations. Avoid flapping.
                let poor = ms >= 150
                    && ms > relay.saturating_mul(3) / 2 + 50
                    && self.direct.ewma > relay + 50;
                self.bad = if poor { self.bad.saturating_add(1) } else { 0 };
                // The old latch could survive a recovered direct route.
                // A new good sample or missing comparable relay evidence
                // invalidates the old degradation decision.
                self.degraded = self.bad >= 3;
            } else {
                self.bad = 0;
                self.degraded = false;
            }
        }
        true
    }
    /// An authenticated, recently measured alternate path is needed before
    /// a stalled direct path may trigger early coordinated fallback.
    pub(super) fn fresh_healthy_relay(&self, now:Instant)->bool {
        self.relay.sample.is_some_and(|s|
            now.saturating_duration_since(s.at)<=Duration::from_secs(5)
                && s.ms<=250 && self.relay.ewma<=250)
    }
    pub(super) fn degraded(&self, now:Instant) -> bool {
        self.degraded && self.direct.sample.is_some_and(|s|
            now.saturating_duration_since(s.at)<=Duration::from_secs(5))
    }
    pub(super) fn metrics(&self) -> (u64, u64) {
        (self.direct.ewma, self.relay.ewma)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn numbered_quality_proofs_and_adaptive_idle_pacing() {
        let mut now = Instant::now();
        let mut q = Quality::new(now);
        for i in 0..3 {
            let id = q.probe(Lane::Direct, now).unwrap();
            assert!(!q.pong(Lane::Direct, id + 1, now + Duration::from_millis(20)));
            assert!(q.pong(Lane::Direct, id, now + Duration::from_millis(40)));
            assert!(!q.pong(Lane::Direct, id, now + Duration::from_millis(45)));
            now += Duration::from_secs(2);
            assert_eq!(q.cadence, Duration::from_secs(if i == 2 { 4 } else { 2 }));
        }
        now+=Duration::from_secs(2);
        let id = q.probe(Lane::Direct, now).unwrap();
        assert!(q.pong(Lane::Direct, id, now + Duration::from_millis(200)));
        assert_eq!(q.cadence, Duration::from_secs(1));
    }
    #[test]
    fn stable_relay_wins_only_after_repeated_measured_bad_direct_samples() {
        let start = Instant::now();
        let mut q = Quality::new(start);
        let mut now = start;
        for n in 0..3 {
            let r = q.probe(Lane::Relay, now).unwrap();
            assert!(q.pong(Lane::Relay, r, now + Duration::from_millis(40)));
            let d = q.probe(Lane::Direct, now).unwrap();
            assert!(q.pong(Lane::Direct, d, now + Duration::from_millis(260)));
            assert_eq!(q.degraded(now+Duration::from_millis(260)), n == 2);
            now += Duration::from_secs(4);
        }
    }
    #[test]
    fn recovered_or_stale_direct_measurement_cannot_trigger_old_fallback(){
        let start=Instant::now();
        let mut q=Quality::new(start);
        for n in 0..3{
            let now=start+Duration::from_secs(4*n);
            let r=q.probe(Lane::Relay,now).unwrap();
            assert!(q.pong(Lane::Relay,r,now+Duration::from_millis(40)));
            let d=q.probe(Lane::Direct,now).unwrap();
            assert!(q.pong(Lane::Direct,d,now+Duration::from_millis(300)));
        }
        assert!(q.degraded(start+Duration::from_secs(9)));
        assert!(!q.degraded(start+Duration::from_secs(14)));
        let now=start+Duration::from_secs(12);
        let r=q.probe(Lane::Relay,now).unwrap();
        assert!(q.pong(Lane::Relay,r,now+Duration::from_millis(40)));
        let d=q.probe(Lane::Direct,now).unwrap();
        assert!(q.pong(Lane::Direct,d,now+Duration::from_millis(35)));
        assert!(!q.degraded(now+Duration::from_millis(40)));
    }
    #[test]
    fn absence_of_relay_measurement_is_not_proof_of_degradation() {
        let mut now = Instant::now();
        let mut q = Quality::new(now);
        for _ in 0..4 {
            let d = q.probe(Lane::Direct, now).unwrap();
            assert!(q.pong(Lane::Direct, d, now + Duration::from_millis(500)));
            now += Duration::from_secs(2);
        }
        assert!(!q.degraded(now));
    }
}

#[cfg(test)]
mod fallback_tests{
    use super::*;
    #[test]
    fn only_fresh_authenticated_relay_qualifies_for_early_fallback(){
        let start=Instant::now();
        let mut q=Quality::new(start);
        assert!(!q.fresh_healthy_relay(start));
        let id=q.probe(Lane::Relay,start).unwrap();
        assert!(!q.pong(Lane::Relay,id+1,start+Duration::from_millis(5)));
        assert!(!q.fresh_healthy_relay(start+Duration::from_millis(5)));
        assert!(q.pong(Lane::Relay,id,start+Duration::from_millis(30)));
        assert!(q.fresh_healthy_relay(start+Duration::from_secs(4)));
        assert!(!q.fresh_healthy_relay(start+Duration::from_secs(6)));
    }
}
