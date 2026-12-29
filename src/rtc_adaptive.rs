//! Privacy-preserving connection-attempt feedback. Only a signed exchange
//! with actual local and remote candidates can teach the adaptive scheduler.
//! A subsequent attempt builds a new ICE/DTLS peer as before, but uses a
//! different bounded probe plan. No destination/port/credential is stored.
use hbb_common::webrtc::{AdaptiveIceMode,NatMappingSample,WebRTCStream};
use std::{collections::VecDeque,fmt,sync::Mutex,time::{Duration,Instant}};

type PeerKey=([u8;32],[u8;32]);
const MAX_PEERS:usize=64;
const HISTORY_TTL:Duration=Duration::from_secs(300);
const PROBE_INTERVAL:Duration=Duration::from_secs(60);
const MIN_FAILURE_TIME:Duration=Duration::from_secs(3);

#[derive(Clone, Copy, Debug, Default)]
struct Observation{failures:u8,mapping:NatMappingSample,winner:Option<AdaptiveIceMode>}
impl Observation{
    fn mode(self)->AdaptiveIceMode{
        if self.failures==0{return self.winner.unwrap_or_default();}
        // Explore the opposite phase after each completed failing attempt.
        // Destination-dependent or unstable mappings favor a denser first
        // window; stable samples favor a wider sweep for timing/filtering.
        let first_dense=match self.winner{
            Some(AdaptiveIceMode::DenseWindow)=>false,
            Some(AdaptiveIceMode::WideSweep)=>true,
            _=>self.mapping!=NatMappingSample::StableAcrossDestinations,
        };
        let dense=(self.failures%2==1)==first_dense;
        if dense{AdaptiveIceMode::DenseWindow}else{AdaptiveIceMode::WideSweep}
    }
}

#[derive(Default)]
struct History{
    peers:VecDeque<(PeerKey,Observation,Instant)>,
    last_probe:Option<Instant>,
    probing:bool,
}
impl History{
    fn prune(&mut self,now:Instant){
        self.peers.retain(|(_,_,t)|now.saturating_duration_since(*t)<HISTORY_TTL);
    }
    fn get(&mut self,key:&PeerKey,now:Instant)->Observation{
        self.prune(now);
        self.peers.iter().find(|(k,_,_)|k==key).map(|(_,o,_)|*o).unwrap_or_default()
    }
    fn put(&mut self,key:PeerKey,obs:Observation,now:Instant){
        self.prune(now);self.peers.retain(|(k,_,_)|*k!=key);
        if self.peers.len()>=MAX_PEERS{self.peers.pop_front();}
        self.peers.push_back((key,obs,now));
    }
    fn failure(&mut self,key:PeerKey,now:Instant){
        let mut obs=self.get(&key,now);
        // Keep the phase alternating forever, without saturating into a
        // single mode after days of relay use.
        obs.failures=if obs.failures==u8::MAX{2}else{obs.failures+1};
        self.put(key,obs,now);
    }
    fn success(&mut self,key:PeerKey,mode:AdaptiveIceMode,now:Instant){
        let mut obs=self.get(&key,now);obs.failures=0;obs.winner=Some(mode);
        self.put(key,obs,now);
    }
    fn sample(&mut self,key:PeerKey,mapping:NatMappingSample,now:Instant){
        let mut obs=self.get(&key,now);
        if obs.failures==0{return;}
        // Unknown is a real observation, not a hard failure or permission
        // to skip ICE. Stale samples must not persist across recent probes.
        obs.mapping=mapping;
        self.put(key,obs,now);
    }
    fn acquire_probe(&mut self,now:Instant)->bool{
        if self.probing || self.last_probe.is_some_and(|t|now.saturating_duration_since(t)<PROBE_INTERVAL){return false;}
        self.probing=true;self.last_probe=Some(now);true
    }
}

lazy_static::lazy_static!{static ref HISTORY:Mutex<History>=Mutex::new(History::default());}

pub(super) struct Attempt{key:PeerKey,start:Instant,observation:Observation,normal_window:bool}
impl fmt::Debug for Attempt{
    fn fmt(&self,f:&mut fmt::Formatter<'_>)->fmt::Result{
        // Never format the pinned root or peer key.
        f.debug_struct("AdaptiveNat").field("failure_streak",&self.observation.failures)
            .field("mapping_sample",&self.observation.mapping).field("mode",&self.mode()).finish()
    }
}
impl Attempt{
    pub(super) fn new(key:PeerKey,attempt_ms:u64)->Self{
        let start=Instant::now();
        let observation=HISTORY.lock().ok().map(|mut h|h.get(&key,start)).unwrap_or_default();
        Self{key,start,observation,normal_window:attempt_ms<=10_000}
    }
    pub(super) fn mode(&self)->AdaptiveIceMode{if self.normal_window{self.observation.mode()}else{AdaptiveIceMode::Baseline}}
    pub(super) fn record(&self,verified:bool,signed_sdp:bool,local_complete:bool,sent:u32,received:u32){
        if let Ok(mut h)=HISTORY.lock(){
            if verified{h.success(self.key,self.mode(),Instant::now());}
            else if signed_sdp && local_complete && sent>0 && received>0 && self.start.elapsed()>=MIN_FAILURE_TIME{
                h.failure(self.key,Instant::now());
            }
        }
    }
    pub(super) fn sample_lease(&self)->Option<ProbeLease>{
        if self.observation.failures==0{return None;}
        HISTORY.lock().ok()?.acquire_probe(Instant::now()).then(||ProbeLease{key:self.key})
    }
}

pub(super) struct ProbeLease{key:PeerKey}
impl ProbeLease{
    pub(super) async fn run(self)->NatMappingSample{
        let mapping=WebRTCStream::sample_nat_mapping().await;
        if let Ok(mut h)=HISTORY.lock(){h.sample(self.key,mapping,Instant::now());}
        mapping
    }
}
impl Drop for ProbeLease{
    fn drop(&mut self){if let Ok(mut h)=HISTORY.lock(){h.probing=false;}}
}

#[cfg(test)]
mod tests{
    use super::*;
    fn key(n:u8)->PeerKey{([4;32],[n;32])}
    #[test]
    fn only_failed_paths_explore_and_profile_changes_strategy(){
        let now=Instant::now();let mut h=History::default();
        assert_eq!(h.get(&key(0),now).mode(),AdaptiveIceMode::Baseline);
        h.failure(key(0),now);assert_eq!(h.get(&key(0),now).mode(),AdaptiveIceMode::DenseWindow);
        h.sample(key(0),NatMappingSample::StableAcrossDestinations,now);
        assert_eq!(h.get(&key(0),now).mode(),AdaptiveIceMode::WideSweep);
        h.failure(key(0),now);assert_eq!(h.get(&key(0),now).mode(),AdaptiveIceMode::DenseWindow);
        assert_eq!(h.get(&key(1),now).mode(),AdaptiveIceMode::Baseline);
        h.success(key(0),AdaptiveIceMode::DenseWindow,now);
        assert_eq!(h.get(&key(0),now).mode(),AdaptiveIceMode::DenseWindow);
        h.failure(key(0),now);
        assert_eq!(h.get(&key(0),now).mode(),AdaptiveIceMode::WideSweep);
        h.failure(key(0),now);assert_eq!(h.get(&key(0),now+HISTORY_TTL).mode(),AdaptiveIceMode::Baseline);
    }
    #[test]
    fn retains_bounded_history_and_single_flight_throttle(){
        let now=Instant::now();let mut h=History::default();
        for n in 0..=64u8{h.failure(key(n),now);}
        assert_eq!(h.peers.len(),MAX_PEERS);
        assert_eq!(h.get(&key(0),now).mode(),AdaptiveIceMode::Baseline);
        assert!(h.acquire_probe(now));assert!(!h.acquire_probe(now+PROBE_INTERVAL));
        h.probing=false;
        assert!(!h.acquire_probe(now+Duration::from_secs(59)));
        assert!(h.acquire_probe(now+PROBE_INTERVAL));
    }
    #[test]
    fn more_than_255_failures_still_alternate(){
        let now=Instant::now();let mut h=History::default();
        let mut previous=AdaptiveIceMode::Baseline;
        for _ in 0..600{
            h.failure(key(1),now);let mode=h.get(&key(1),now).mode();
            assert_ne!(previous,mode);previous=mode;
        }
    }
}
