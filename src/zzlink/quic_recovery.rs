//! Recovery policy for authenticated virtual QUIC routes.
//! A live transport/heartbeat is not proof that the logical byte stream is
//! making progress. Only an advancing cumulative application delivery ACK
//! can advance the outgoing progress clock. This module never dials peers,
//! authorizes lanes/epochs, replays input, or chooses a route by itself.
use std::time::{Duration,Instant};

const STALL:Duration=Duration::from_secs(3);
const RETRANSMIT:Duration=Duration::from_secs(3);
// One original control + 3 bounded idempotent retransmissions per phase.
const MAX_CONTROL_SENDS:u8=4;

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) enum StallReason{ReceiveSilent,DeliveryAckStalled}

#[derive(Default,Debug)]
pub(super) struct AckProgress {
    epoch:Option<u64>,
    acked:u64,
    stalled_since:Option<Instant>,
}
impl AckProgress {
    pub(super) fn reset(&mut self){*self=Self::default();}
    /// Observe only accepted cumulative ACK state and the actual nonempty
    /// pending map. Heartbeats, repeated ACKs and additional writes do not
    /// reset the timer; entering a new confirmed epoch does.
    pub(super) fn observe(&mut self, now:Instant, epoch:u64, acked:u64, pending:bool) {
        if self.epoch!=Some(epoch){
            self.reset();
            self.epoch=Some(epoch);
            self.acked=acked;
        }
        if acked>self.acked{
            self.acked=acked;
            self.stalled_since=None;
        }
        if pending {
            self.stalled_since.get_or_insert(now);
        }else{
            self.stalled_since=None;
        }
    }
    pub(super) fn stalled_for(&self,now:Instant)->Duration{
        self.stalled_since.map(|t|now.saturating_duration_since(t)).unwrap_or_default()
    }
    /// A fresh authenticated, measured alternate lane is mandatory even
    /// when this direct path has stopped making delivery progress.
    pub(super) fn fallback_reason(&self,now:Instant,last_direct_rx:Instant,verified_relay:bool)->Option<StallReason>{
        if !verified_relay||self.stalled_since.is_none(){return None;}
        if now.saturating_duration_since(last_direct_rx)>=STALL{
            return Some(StallReason::ReceiveSilent);
        }
        if self.stalled_for(now)>=STALL{
            return Some(StallReason::DeliveryAckStalled);
        }
        None
    }
}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) enum Retry{Due,Waiting,Exhausted}
#[derive(Default,Debug)]
pub(super) struct ControlRetry {
    sends:u8,
    last:Option<Instant>,
}
impl ControlRetry {
    pub(super) fn begin(&mut self,now:Instant){
        *self=Self::default();
        self.record(now);
    }
    pub(super) fn record(&mut self,now:Instant){
        self.sends=self.sends.saturating_add(1).min(MAX_CONTROL_SENDS);
        self.last=Some(now);
    }
    pub(super) fn state(&self,now:Instant)->Retry{
        if self.last.is_some_and(|t|now.saturating_duration_since(t)<RETRANSMIT){
            return Retry::Waiting;
        }
        if self.sends>=MAX_CONTROL_SENDS{Retry::Exhausted}else{Retry::Due}
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn delivery_progress_not_heartbeat_is_authoritative(){
        let start=Instant::now();
        let mut progress=AckProgress::default();
        progress.observe(start,1,41,true);
        let t=start+STALL;
        // Repeated/stale ACK cannot shift the outgoing progress clock even
        // while reverse traffic and direct probes are arriving continuously.
        progress.observe(t-Duration::from_millis(1),1,41,true);
        progress.observe(t,1,40,true);
        assert_eq!(progress.fallback_reason(t,t,false),None);
        assert_eq!(progress.fallback_reason(t,t,true),Some(StallReason::DeliveryAckStalled));
        assert_eq!(progress.fallback_reason(t,start,true),Some(StallReason::ReceiveSilent));
        progress.observe(t,1,42,true);
        assert_eq!(progress.fallback_reason(t,t,true),None);
        assert_eq!(progress.fallback_reason(t+STALL,t+STALL,true),Some(StallReason::DeliveryAckStalled));
    }
    #[test]
    fn idle_and_new_epoch_and_advancing_ack_never_false_stall(){
        let start=Instant::now();
        let mut progress=AckProgress::default();
        progress.observe(start,1,5,true);
        for n in 1..8 {
            let t=start+Duration::from_secs(n);
            progress.observe(t,1,5+n,true);
            assert_eq!(progress.fallback_reason(t,t,true),None);
        }
        let t=start+Duration::from_secs(12);
        progress.observe(t,1,12,false);
        assert_eq!(progress.fallback_reason(t,t,true),None);
        progress.observe(t+STALL,1,12,true);
        assert_eq!(progress.fallback_reason(t+STALL,t+STALL,true),None);
        progress.observe(t+2*STALL,2,12,true);
        assert_eq!(progress.fallback_reason(t+2*STALL,t+2*STALL,true),None);
    }
    #[test]
    fn retries_are_bounded_and_restart_only_explicitly(){
        let start=Instant::now();
        let mut retry=ControlRetry::default();
        assert_eq!(retry.state(start),Retry::Due);
        retry.begin(start);
        for n in 1..MAX_CONTROL_SENDS{
            let now=start+RETRANSMIT*u32::from(n);
            assert_eq!(retry.state(now-Duration::from_millis(1)),Retry::Waiting);
            assert_eq!(retry.state(now),Retry::Due);
            retry.record(now);
        }
        assert_eq!(retry.state(start+RETRANSMIT*u32::from(MAX_CONTROL_SENDS)),Retry::Exhausted);
        assert_eq!(retry.state(start+Duration::from_secs(200)),Retry::Exhausted);
        retry.begin(start+Duration::from_secs(201));
        assert_eq!(retry.state(start+Duration::from_secs(204)),Retry::Due);
    }
}
