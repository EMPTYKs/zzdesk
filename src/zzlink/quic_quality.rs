//! Runtime quality/idle pacing for a mutually admitted QUIC lane only.
//! Uses authenticated numbered roundtrips, not control toggles or NAT guesses.
use hbb_common::tokio::time::{Duration, Instant};
use std::collections::VecDeque;

const PROBE_EXPIRY: Duration = Duration::from_secs(3);
const RECENT_AGE: Duration = Duration::from_secs(20);
const RECENT_COUNT: usize = 8;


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
    recent: VecDeque<(Instant, Option<u64>)>,
}
impl Track {
    fn new(now: Instant) -> Self {
        Self {
            pending: None,
            next: now,
            sample: None,
            ewma: 0,
            jitter: 0,
            recent: VecDeque::with_capacity(RECENT_COUNT),
        }
    }
    fn record(&mut self, now: Instant, ms: Option<u64>) {
        if self.recent.len() == RECENT_COUNT { self.recent.pop_front(); }
        self.recent.push_back((now, ms));
    }
    fn summary(&self, now: Instant) -> ProbeSummary {
        let mut times = [0u64; RECENT_COUNT];
        let mut n=0usize;
        let mut timeouts=0u8;
        for (at,value) in &self.recent {
            if now.saturating_duration_since(*at)>RECENT_AGE { continue; }
            if let Some(ms)=value { times[n]=*ms;n+=1; }
            else { timeouts+=1; }
        }
        times[..n].sort_unstable();
        ProbeSummary {
            acknowledged:n as u8, timed_out:timeouts,
            p95_ms:if n==0 { None } else { Some(times[(95*n+99)/100-1]) },
        }
    }
}
/// Application-probe completion, not a QUIC network packet-loss statistic.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) struct ProbeSummary {
    pub(super) acknowledged:u8,
    pub(super) timed_out:u8,
    pub(super) p95_ms:Option<u64>,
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
        let missed = self
            .track(lane)
            .pending
            .is_some_and(|(_, at)| now.saturating_duration_since(at) >= PROBE_EXPIRY);
        if missed {
            let t=self.track(lane);
            t.pending = None;
            t.record(now,None);
            // A timed-out alternate cannot remain "healthy" just because a
            // previous sample still falls within the five-second freshness
            // window. A newly authenticated response will qualify it again.
            if lane==Lane::Relay { t.sample=None; }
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
        if seq != expected || now.saturating_duration_since(sent) > PROBE_EXPIRY {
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
        t.record(now,Some(ms));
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
    /// The carrier did not accept this local probe. Do not count it as an
    /// unanswered peer request; the existing lane failure handling remains.
    pub(super) fn not_sent(&mut self,lane:Lane,seq:u64) {
        let t=self.track(lane);
        if t.pending.is_some_and(|(pending,_)|pending==seq) {
            t.pending=None;
            if lane==Lane::Relay { t.sample=None; }
        }
    }
    pub(super) fn summaries(&self,now:Instant)->(ProbeSummary,ProbeSummary) {
        (self.direct.summary(now),self.relay.summary(now))
    }
    /// An authenticated, recently measured alternate path is needed before
    /// a stalled direct path may trigger early coordinated fallback.
    pub(super) fn fresh_healthy_relay(&self, now:Instant)->bool {
        self.relay.sample.is_some_and(|s|
            now.saturating_duration_since(s.at)<=Duration::from_secs(5)
                && s.ms<=250 && self.relay.ewma<=250)
            && !self.relay.pending.is_some_and(|(_,at)|now.saturating_duration_since(at)>=PROBE_EXPIRY)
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

#[cfg(test)]
mod outcome_window_tests {
    use super::*;
    #[test]
    fn recent_summary_counts_only_matching_responses_and_expired_sent_probes(){
        let t=Instant::now();
        let mut q=Quality::new(t);
        let first=q.probe(Lane::Direct,t).unwrap();
        assert!(!q.pong(Lane::Direct,first+1,t+Duration::from_millis(10)));
        assert!(q.pong(Lane::Direct,first,t+Duration::from_millis(40)));
        let t2=t+Duration::from_secs(2);
        let second=q.probe(Lane::Direct,t2).unwrap();
        q.not_sent(Lane::Direct,second);
        let t3=t+Duration::from_secs(5);
        let third=q.probe(Lane::Direct,t3).unwrap();
        let t4=t+Duration::from_secs(8);
        let fourth=q.probe(Lane::Direct,t4).unwrap();
        assert!(!q.pong(Lane::Direct,third,t4));
        assert!(q.pong(Lane::Direct,fourth,t4+Duration::from_millis(240)));
        let (d,r)=q.summaries(t4+Duration::from_millis(240));
        assert_eq!(d,ProbeSummary{acknowledged:2,timed_out:1,p95_ms:Some(240)});
        assert_eq!(r,ProbeSummary{acknowledged:0,timed_out:0,p95_ms:None});
        assert!(!q.degraded(t4));
        assert_eq!(q.summaries(t+Duration::from_secs(30)).0.acknowledged,0);
    }
    #[test]
    fn unavailable_relay_does_not_qualify_and_new_authenticated_pong_recovers(){
        let t=Instant::now();
        let mut q=Quality::new(t);
        let first=q.probe(Lane::Relay,t).unwrap();
        assert!(q.pong(Lane::Relay,first,t+Duration::from_millis(40)));
        let retry=q.probe(Lane::Relay,t+Duration::from_secs(4)).unwrap();
        q.not_sent(Lane::Relay,retry);
        assert!(!q.fresh_healthy_relay(t+Duration::from_secs(4)));
        let t2=t+Duration::from_secs(8);
        let third=q.probe(Lane::Relay,t2).unwrap();
        assert!(q.pong(Lane::Relay,third,t2+Duration::from_millis(35)));
        assert!(q.fresh_healthy_relay(t2+Duration::from_millis(35)));
    }
    #[test]
    fn outcome_history_is_fixed_capacity(){
        let t=Instant::now();
        let mut q=Quality::new(t);
        for i in 0..20{
            let now=t+Duration::from_secs(4*i);
            let seq=q.probe(Lane::Direct,now).unwrap();
            assert!(q.pong(Lane::Direct,seq,now+Duration::from_millis(10)));
        }
        assert_eq!(q.direct.recent.len(),RECENT_COUNT);
        assert!(q.summaries(t+Duration::from_secs(76)).0.acknowledged<=6);
    }
}
