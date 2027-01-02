//! Owner-scoped adaptive QUIC retry scheduling.
//!
//! Never persist peer endpoint or NAT guesses. The authenticated owner nonce
//! and (where available) opaque network epoch belong only to this live
//! scheduler; an epoch change invalidates observations but never grants more
//! attempts. The legacy path order and host-side 2+1 offer cap remain intact.
use std::time::Duration;
use hbb_common::tokio::time::Instant;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Race {
    Independent,
    ParallelRtc,
}

/// Receipt of an authenticated cancellation acknowledgement from the exact
/// current ICE attempt, after its host worker has joined without dispatching
/// an admission candidate. A missing receipt does *not* imply old peer,
/// network failure, or clean retirement. `waited` is time already spent after
/// sending cancellation, so waiting for a legacy peer does not add delay.
#[derive(Clone, Copy, Default)]
pub(super) struct CancellationMeasurement {
    pub(super) waited: Duration,
    pub(super) verified: bool,
}

/// A generation-bound reservation for one scheduler decision. The attempt
/// number is also the pre-existing path mode selector (1=short ICE, 2=raw,
/// 3=extended ICE on capable platforms). No endpoints are carried here.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Attempt {
    owner: [u8;32],
    generation: u64,
    round: u8,
}
impl Attempt {
    pub(super) fn round(self) -> u8 { self.round }
}

pub(super) enum Outcome {
    EmptyMatrix,
    PreAdmissionFailed(CancellationMeasurement),
    NetworkChanged(CancellationMeasurement),
    /// The actual application bridge confirmed direct then returned to relay.
    /// No new attempt is permitted until that coordinated return is proved.
    CoordinatedRelayRecovery,
    /// Revocation, a losing race, or uncertain/failed owner admission.
    Stop,
}

/// `E` is an opaque per-network epoch, not a persisted NAT fingerprint.
/// Desktop backends may return None; absence never proves equality across
/// attempts. Even then a fresh authenticated retirement receipt is valid for
/// its own attempt only, and there are no historical RTT/cache decisions.
pub(super) struct Strategy<E> {
    owner: [u8;32],
    epoch: Option<E>,
    generation: u64,
    used: u8,
    budget: u8,
    active: Option<Attempt>,
    stopped: bool,
    delay: Duration,
    race: Race,
    cycle_started: Instant,
    clean_final_retirement: bool,
    stable_recovery: bool,
}
impl<E: Clone + Eq> Strategy<E> {
    pub(super) fn new(owner: [u8;32], epoch: Option<E>, budget: u8, race: Race) -> Self {
        Self {
            owner, epoch, generation:0, used:0, budget:budget.min(3), active:None,
            stopped:owner==[0;32]||budget==0, delay:Duration::ZERO, race,
            cycle_started:Instant::now(), clean_final_retirement:false, stable_recovery:false,
        }
    }

    /// Refresh from the *same* live platform snapshot immediately before a
    /// new attempt and after a failed attempt. A disappearance/change of a
    /// known network invalidates all observations and pending permits; a
    /// never-observed desktop epoch remains conservative.
    pub(super) fn observe_network(&mut self, owner:[u8;32], epoch:Option<E>) -> bool {
        if owner!=self.owner || self.stopped { return false; }
        // Initial capture is not a network change; preserve the first race.
        if self.used==0 && self.active.is_none() && self.epoch.is_none() {
            self.epoch=epoch;
            return true;
        }
        if self.epoch!=epoch && (self.epoch.is_some()||epoch.is_some()) {
            self.epoch=epoch;
            self.invalidate_network();
        }
        true
    }

    fn invalidate_network(&mut self) {
        self.generation=self.generation.wrapping_add(1);
        self.active=None;
        self.clean_final_retirement=false;
        self.stable_recovery=false;
        // A new network can have different latency and mapping behaviour.
        // Keep the existing long reconnect cooldown and total offer budget.
        self.delay=Duration::from_secs(5);
    }

    pub(super) fn pending_delay(&self, owner:[u8;32]) -> Option<Duration> {
        (owner==self.owner&&!self.stopped&&self.used<self.budget&&self.active.is_none())
            .then_some(self.delay)
    }
    pub(super) fn generation(&self)->u64 { self.generation }
    pub(super) fn observed_epoch(&self)->Option<E>{self.epoch.clone()}
    pub(super) fn exhausted(&self)->bool {
        !self.stopped && self.active.is_none() && self.used>=self.budget
    }

    /// A confirmed return from a stable direct route earns the first-cycle
    /// quiet interval once. The signed generation and retry budget never reset.
    pub(super) fn rollover_delay(&self, cycle:u64, hint:[u8;32], missing:u8) -> Duration {
        let eligible=self.exhausted() && self.clean_final_retirement &&
            self.generation==0 && self.race==Race::Independent;
        rollover_delay_for(cycle,hint,missing,self.cycle_started.elapsed(),eligible,self.stable_recovery)
    }

    // Only a clean retired independent owner with an old *known* epoch can
    // advance a scheduled retry. Missing receipts and unknown epochs never
    // permit acceleration. The signed host admission and cycle cap remain.
    #[cfg(any(target_os="android",target_os="windows",target_os="macos",test))]
    pub(super) fn clean_rollover(&self)->bool{
        self.exhausted()&&self.clean_final_retirement&&self.race==Race::Independent
    }
    #[cfg(any(target_os="android",test))]
    pub(super) fn rollover_epoch(&self)->Option<E>{
        if self.clean_rollover(){self.epoch.clone()}else{None}
    }
    #[cfg(any(target_os="android",target_os="windows",target_os="macos"))]
    pub(super) fn cycle_age(&self)->Duration{self.cycle_started.elapsed()}

    /// A shared recovery delay also gates the legacy WebRTC race.
    pub(super) fn elapsed(&mut self, duration:Duration) {
        self.delay=self.delay.saturating_sub(duration);
    }

    pub(super) fn begin(&mut self, owner:[u8;32]) -> Option<Attempt> {
        self.pending_delay(owner)?;
        self.clean_final_retirement=false;
        self.used+=1;
        let permit=Attempt{owner,generation:self.generation,round:self.used};
        self.active=Some(permit);
        self.delay=Duration::ZERO;
        Some(permit)
    }

    pub(super) fn complete_recovery(&mut self, permit:Attempt, dwell:Duration) -> bool {
        if !self.complete(permit,Outcome::CoordinatedRelayRecovery) { return false; }
        self.stable_recovery=dwell>=Duration::from_secs(10);
        true
    }

    /// Never use a historical result to alter a new network generation or a
    /// different owner. An unknown epoch does not allow any cross-attempt RTT
    /// reuse: every reduced cooldown comes from the receipt of this permit.
    pub(super) fn complete(&mut self, permit:Attempt, result:Outcome) -> bool {
        if self.stopped||self.active!=Some(permit)||permit.owner!=self.owner||permit.generation!=self.generation {
            return false;
        }
        self.active=None;
        self.clean_final_retirement=false;
        match result {
            Outcome::Stop => { self.stopped=true; self.delay=Duration::ZERO; }
            Outcome::EmptyMatrix => {
                self.delay=Duration::from_secs(1);
            }
            Outcome::NetworkChanged(receipt) => {
                self.epoch=None; self.invalidate_network();
                // The receipt wait has already elapsed; do not accelerate a
                // changed network based on latency observed on an old path.
                self.delay=self.delay.saturating_sub(receipt.waited.min(Duration::from_millis(700)));
            }
            Outcome::CoordinatedRelayRecovery => {
                // Keep the previous conservative host re-admission gap.
                self.delay=Duration::from_secs(3);
            }
            Outcome::PreAdmissionFailed(receipt) => {
                self.clean_final_retirement=receipt.verified && self.used==3 && self.budget==3;
                let base=match self.race {Race::Independent=>Duration::from_secs(3),Race::ParallelRtc=>Duration::from_secs(5)};
                let waited=receipt.waited.min(Duration::from_millis(700));
                // The measured signed response includes relay RTT + host task
                // retirement. Retire only the exact attempt, then allow an
                // additional 2× elapsed+100ms with a conservative floor and
                // ceiling. No lower-delay action without an authenticated
                // receipt. For a legacy peer preserve the full original gap
                // including the optional receipt wait time.
                self.delay=if receipt.verified {
                    (waited.saturating_mul(2)+Duration::from_millis(100))
                        .clamp(Duration::from_millis(250),Duration::from_millis(1500))
                        .min(base.saturating_sub(waited))
                } else { base.saturating_sub(waited) };
            }
        }
        true
    }
}

/// One-use positive history scoped to this live authenticated owner.
/// Never stores an address, peer identifier, NAT prediction or credential.
/// A known identical Android network epoch and a confirmed direct dwell
/// are required; uncertain admission, negative checks and old networks
/// are never evidence. Desktop/iOS unknown epochs leave the baseline.
pub(super) struct CandidateHistory<E>{
    positive:Option<(E,u8,Instant)>,
    frozen:Option<(u64,Option<u8>)>,
}
impl<E:Clone+Eq> Default for CandidateHistory<E>{
    fn default()->Self{Self{positive:None,frozen:None}}
}
impl<E:Clone+Eq> CandidateHistory<E>{
    pub(super) fn note_confirmed(
        &mut self,before:Option<E>,after:Option<E>,mode:u8,ipv6:bool,dwell:Duration,now:Instant
    ){
        // A prior IPv6 pair can only favor ICE (Matrix is IPv4). Extended
        // ICE is kept third because its longer deadline has a distinct
        // host budget. Do not infer short ICE success from extended ICE.
        self.positive=match (before,after){
            (Some(a),Some(b)) if a==b&&dwell>=Duration::from_secs(10)
                &&matches!(mode,1|2)&&(!ipv6||mode==1)=>Some((a,mode,now)),
            _=>None,
        };
    }
    pub(super) fn first(&mut self,cycle:u64,round:u8,epoch:Option<E>,now:Instant)->Option<u8>{
        if self.frozen.is_some_and(|(current,_)|current==cycle){
            // Never change the order inside a cycle, even on epoch loss;
            // this preserves all three distinct techniques and host caps.
            if self.positive.as_ref().is_some_and(|(known,_,_)|epoch.as_ref()!=Some(known)){
                self.positive=None;
            }
            return self.frozen.and_then(|(_,mode)|mode);
        }
        let selected=if cycle>0&&round==1{
            self.positive.take().and_then(|(known,mode,at)|
                (epoch.as_ref()==Some(&known)&&now.saturating_duration_since(at)<=Duration::from_secs(120)).then_some(mode))
        }else{None};
        self.frozen=Some((cycle,selected));selected
    }
}

fn rollover_delay_for(cycle:u64,hint:[u8;32],missing:u8,elapsed:Duration,eligible:bool,recovered:bool)->Duration {
    let jitter=u16::from_be_bytes([hint[0],hint[1]]) as u64;
    if (cycle==0 || recovered) && missing==0 && eligible && elapsed>=Duration::from_secs(35) {
        Duration::from_secs(7)+Duration::from_millis(jitter%2_001)
    } else {
        let seconds=20_u64.saturating_mul(cycle.saturating_add(1)).min(60);
        Duration::from_secs(seconds)+Duration::from_millis(jitter%5_001)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const OWNER:[u8;32]=[1;32];
    fn ms(x:u64)->Duration {Duration::from_millis(x)}
    fn failure(wait:u64,verified:bool)->Outcome {
        Outcome::PreAdmissionFailed(CancellationMeasurement{waited:ms(wait),verified})
    }

    #[test]
    fn adaptive_authenticated_retirement_and_legacy_latency() {
        for race in [Race::Independent,Race::ParallelRtc] {
            let base=if race==Race::ParallelRtc{5000}else{3000};
            let mut s=Strategy::new(OWNER,Some(1u8),3,race);
            assert_eq!(s.pending_delay(OWNER),Some(ms(0)));
            let a=s.begin(OWNER).unwrap();
            assert!(s.complete(a,failure(50,true)));
            assert_eq!(s.pending_delay(OWNER),Some(ms(250)));
            let b=s.begin(OWNER).unwrap();assert_eq!(b.round(),2);
            assert!(s.complete(b,failure(600,false)));
            assert_eq!(s.pending_delay(OWNER),Some(ms(base-600)));
            let c=s.begin(OWNER).unwrap();assert_eq!(c.round(),3);
            assert!(s.complete(c,failure(600,true)));
            assert_eq!(s.pending_delay(OWNER),None);
        }
    }

    #[test]
    fn epoch_wake_requires_known_epoch_and_clean_independent_retirement(){
        for race in [Race::Independent,Race::ParallelRtc]{
            for epoch in [None,Some(7u8)]{
                for signed in [false,true]{
                    let mut s=Strategy::new(OWNER,epoch,3,race);
                    for _ in 0..3{
                        let a=s.begin(OWNER).unwrap();
                        assert!(s.complete(a,failure(100,signed)));
                    }
                    assert_eq!(s.rollover_epoch(),
                        if race==Race::Independent&&signed{epoch}else{None});
                }
            }
        }
    }

    #[test]
    fn changed_network_invalidates_receipt_without_refilling_owner_budget() {
        let mut s=Strategy::new(OWNER,Some(1u8),3,Race::Independent);
        let a=s.begin(OWNER).unwrap();
        assert!(s.observe_network(OWNER,Some(2)));
        assert!(!s.complete(a,failure(1,true)));
        assert_eq!(s.pending_delay(OWNER),Some(ms(5000)));
        let b=s.begin(OWNER).unwrap();assert_eq!(b.round(),2);
        assert!(s.complete(b,Outcome::NetworkChanged(CancellationMeasurement{waited:ms(50),verified:true})));
        assert_eq!(s.pending_delay(OWNER),Some(ms(4950)));
        let c=s.begin(OWNER).unwrap();assert_eq!(c.round(),3);
        assert!(s.complete(c,Outcome::CoordinatedRelayRecovery));
        assert!(s.begin(OWNER).is_none());
    }

    #[test]
    fn unknown_epoch_and_other_owners_never_reuse_old_results() {
        let mut s=Strategy::<u8>::new(OWNER,None,2,Race::Independent);
        assert!(s.begin([2;32]).is_none());assert!(!s.observe_network([2;32],Some(1)));
        let a=s.begin(OWNER).unwrap();assert!(s.begin(OWNER).is_none());
        assert!(s.complete(a,failure(400,true)));
        assert_eq!(s.pending_delay(OWNER),Some(ms(900)));
        let b=s.begin(OWNER).unwrap();
        assert!(!s.complete(a,failure(1,true)));
        assert!(s.complete(b,failure(0,false)));
        assert_eq!(s.pending_delay(OWNER),None);
    }

    #[test]
    fn first_successful_or_uncertain_admission_stops_all_retries() {
        let mut s=Strategy::<u8>::new(OWNER,None,3,Race::ParallelRtc);
        let a=s.begin(OWNER).unwrap();assert!(s.complete(a,Outcome::Stop));
        assert!(s.begin(OWNER).is_none());assert!(!s.observe_network(OWNER,Some(1)));
        let invalid=Strategy::<u8>::new([0;32],None,3,Race::Independent);
        assert!(invalid.pending_delay([0;32]).is_none());
    }

    #[test]
    fn initial_epoch_does_not_delay_first_race_and_recovery_is_not_double_counted() {
        let mut s=Strategy::new(OWNER,None,3,Race::ParallelRtc);
        assert!(s.observe_network(OWNER,Some(1u8)));
        assert_eq!(s.pending_delay(OWNER),Some(ms(0)));
        let a=s.begin(OWNER).unwrap();
        assert!(s.complete(a,Outcome::CoordinatedRelayRecovery));
        assert_eq!(s.pending_delay(OWNER),Some(ms(3000)));
        s.elapsed(ms(3000));
        assert_eq!(s.pending_delay(OWNER),Some(ms(0)));
        assert!(s.observe_network(OWNER,Some(2u8)));
        assert_eq!(s.pending_delay(OWNER),Some(ms(5000)));
    }
}

#[cfg(test)]
mod persistent_retry_tests {
    use super::*;
    #[test]
    fn exhaustion_is_not_uncertain_admission_or_revocation() {
        let owner=[7;32];
        let mut s=Strategy::<u8>::new(owner,None,3,Race::Independent);
        for _ in 0..3{
            let p=s.begin(owner).unwrap();
            assert!(!s.exhausted());
            assert!(s.complete(p,Outcome::PreAdmissionFailed(CancellationMeasurement::default())));
        }
        assert!(s.exhausted());
        let mut stopped=Strategy::<u8>::new(owner,None,3,Race::ParallelRtc);
        let p=stopped.begin(owner).unwrap();
        assert!(stopped.complete(p,Outcome::Stop));
        assert!(!stopped.exhausted());
    }
}

#[cfg(test)]
mod fast_rollover_tests {
    use super::*;
    const OWNER:[u8;32]=[17;32];
    #[test]
    fn bounded_acceleration_requires_long_clean_independent_first_cycle() {
        for n in [0u16, 1, 2000, 5000, 65535] {
            let mut hint=OWNER;
            hint[..2].copy_from_slice(&n.to_be_bytes());
            let early=rollover_delay_for(0,hint,0,Duration::from_secs(35),true,false);
            assert!(early>=Duration::from_secs(7) && early<=Duration::from_secs(9));
            let normal=rollover_delay_for(0,hint,0,Duration::from_secs(34),true,false);
            assert!(normal>=Duration::from_secs(20));
            assert_eq!(normal,rollover_delay_for(0,hint,0,Duration::from_secs(42),false,false));
            assert_eq!(normal,rollover_delay_for(0,hint,1,Duration::from_secs(42),true,false));
            assert!(rollover_delay_for(1,hint,0,Duration::from_secs(42),true,false)>=Duration::from_secs(40));
            assert!(rollover_delay_for(2,hint,0,Duration::from_secs(42),true,false)>=Duration::from_secs(60));
        }
    }
    #[test]
    fn only_exact_final_verified_retirement_earns_eligibility() {
        let mut s=Strategy::<u8>::new(OWNER,None,3,Race::Independent);
        let f=||Outcome::PreAdmissionFailed(CancellationMeasurement{waited:Duration::from_millis(34),verified:true});
        for _ in 0..2 { let p=s.begin(OWNER).unwrap();assert!(s.complete(p,f()));assert!(!s.clean_final_retirement); }
        let p=s.begin(OWNER).unwrap();assert!(s.complete(p,f()));assert!(s.clean_final_retirement && s.exhausted());
        assert!(s.observe_network(OWNER,Some(2)));assert!(!s.clean_final_retirement);
        let mut uncertain=Strategy::<u8>::new(OWNER,None,3,Race::Independent);
        for _ in 0..2 {let p=uncertain.begin(OWNER).unwrap();assert!(uncertain.complete(p,f()));}
        let p=uncertain.begin(OWNER).unwrap();assert!(uncertain.complete(p,Outcome::PreAdmissionFailed(Default::default())));
        assert!(!uncertain.clean_final_retirement);
    }
}

#[cfg(test)]
mod candidate_history_tests{
    use super::*;
    #[test]
    fn positive_same_epoch_consumes_one_cycle_and_preserves_frozen_plan(){
        let t=Instant::now();
        let mut h=CandidateHistory::default();
        assert_eq!(h.first(0,1,Some(2u8),t),None);
        h.note_confirmed(Some(2),Some(2),1,true,Duration::from_secs(15),t);
        // Baseline odd cycle would run Matrix first (up to 16s); a prior
        // verified IPv6 short ICE result gets one chance first.
        assert_eq!(h.first(1,1,Some(2),t+Duration::from_secs(9)),Some(1));
        assert_eq!(h.first(1,2,Some(3),t+Duration::from_secs(10)),Some(1));
        assert_eq!(h.first(2,1,Some(3),t+Duration::from_secs(20)),None);
    }
    #[test]
    fn unknown_changed_expired_short_lived_or_extended_never_promote(){
        let t=Instant::now();
        for (before,after,mode,v6,dwell,age) in [
            (None,Some(1),1,true,15,5),(Some(1),Some(2),1,true,15,5),
            (Some(1),Some(1),1,true,9,5),(Some(1),Some(1),1,true,15,121),
            (Some(1),Some(1),3,true,15,5),(Some(1),Some(1),2,true,15,5),
        ]{
            let mut h=CandidateHistory::default();
            h.note_confirmed(before,after,mode,v6,Duration::from_secs(dwell),t);
            assert_eq!(h.first(1,1,Some(1),t+Duration::from_secs(age)),None);
        }
    }
}
