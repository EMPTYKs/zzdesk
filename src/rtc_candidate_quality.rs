//! Rank only the fresh signed candidates already available in this wake.
//! Remember a coarse verified route class, never an address, port or credential.
use hbb_common::webrtc::{DirectIceClass,DirectIceKind};
use std::{collections::VecDeque,net::IpAddr,sync::Mutex,time::{Duration,Instant}};

type PeerKey=([u8;32],[u8;32]); // pinned rendezvous root, signed peer public key
const MAX_PEERS:usize=64;
const HISTORY_TTL:Duration=Duration::from_secs(600);
#[derive(Default)]
struct History(VecDeque<(PeerKey,DirectIceClass,Instant)>);
impl History{
    fn prune(&mut self,now:Instant){self.0.retain(|(_,_,at)|now.saturating_duration_since(*at)<HISTORY_TTL);}
    fn get(&mut self,key:&PeerKey,now:Instant)->Option<DirectIceClass>{
        self.prune(now);
        self.0.iter().find(|(k,_,_)|k==key).map(|(_,class,_)|*class)
    }
    fn remember(&mut self,key:PeerKey,class:DirectIceClass,now:Instant){
        self.prune(now);
        self.0.retain(|(k,_,_)|*k!=key);
        if self.0.len()>=MAX_PEERS{self.0.pop_front();}
        self.0.push_back((key,class,now));
    }
}
lazy_static::lazy_static!{static ref HISTORY:Mutex<History>=Mutex::new(History::default());}
pub(super) fn preference(key:&PeerKey)->Option<DirectIceClass>{
    HISTORY.lock().ok()?.get(key,Instant::now())
}
pub(super) fn remember(key:PeerKey,class:DirectIceClass){
    if let Ok(mut history)=HISTORY.lock(){history.remember(key,class,Instant::now());}
}
fn class(json:&str)->Option<DirectIceClass>{
    let v:serde_json::Value=serde_json::from_str(json).ok()?;
    let mut fields=v.get("candidate")?.as_str()?.split_ascii_whitespace();
    let ipv6=fields.nth(4)?.parse::<IpAddr>().ok()?.is_ipv6();
    let kind=match fields.nth(2)?{
        "host"=>DirectIceKind::Host,
        "srflx"=>DirectIceKind::ServerReflexive,
        "prflx"=>DirectIceKind::PeerReflexive,
        _=>return None,
    };
    Some(DirectIceClass{ipv6,kind})
}
fn score(candidate:Option<DirectIceClass>,preferred:DirectIceClass)->u8{
    candidate.map(|c|2*u8::from(c.ipv6==preferred.ipv6)+u8::from(c.kind==preferred.kind)).unwrap_or(0)
}
pub(super) fn rank_ready(candidates:&mut [String],preferred:Option<DirectIceClass>){
    if let Some(preferred)=preferred{
        // Stable tie order; no valid candidate removed, no priority rewritten,
        // no waiting for additional candidates or reuse of historical endpoints.
        candidates.sort_by_cached_key(|c|std::cmp::Reverse(score(class(c),preferred)));
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    fn key(n:u8)->PeerKey{([1;32],[n;32])}
    fn candidate(ip:&str,kind:&str,port:u16)->String{
        serde_json::json!({"candidate":format!("candidate:1 1 udp 2122260223 {ip} {port} typ {kind}")}).to_string()
    }
    #[test]
    fn learned_family_and_kind_reorder_only_current_candidates(){
        let v6=candidate("2001:db8::1","host",12000);
        let v4_host=candidate("192.168.1.2","host",12001);
        let v4_srflx=candidate("198.51.100.5","srflx",14000);
        let v4_srflx2=candidate("198.51.100.6","srflx",14001);
        let input=vec![v6.clone(),v4_host.clone(),v4_srflx.clone(),v4_srflx2.clone()];
        let mut unchanged=input.clone();
        rank_ready(&mut unchanged,None);
        assert_eq!(unchanged,input);
        rank_ready(&mut unchanged,Some(DirectIceClass{ipv6:false,kind:DirectIceKind::ServerReflexive}));
        assert_eq!(unchanged,vec![v4_srflx,v4_srflx2,v4_host,v6]);
    }
    #[test]
    fn history_is_identity_scoped_bounded_and_expires(){
        let now=Instant::now();
        let class=DirectIceClass{ipv6:true,kind:DirectIceKind::Host};
        let mut h=History::default();
        h.remember(key(0),class,now);
        assert_eq!(h.get(&key(0),now),Some(class));
        assert_eq!(h.get(&([2;32],[0;32]),now),None);
        for n in 1..=64{h.remember(key(n),class,now);}
        assert_eq!(h.get(&key(0),now),None);
        assert_eq!(h.get(&key(64),now),Some(class));
        assert_eq!(h.get(&key(64),now+HISTORY_TTL),None);
    }
}
