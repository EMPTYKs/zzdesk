//! Bounded same-socket STUN sampling. A separate diagnostic socket only
//! describes its sampled NAT behavior; an ICE candidate must still prove
//! bidirectional connectivity on its own socket. No address is persisted.
use std::{convert::TryInto,net::{Ipv4Addr, SocketAddr, SocketAddrV4}, time::Duration};
use tokio::{net::UdpSocket, time::{timeout, timeout_at, Instant}};

const COOKIE:u32=0x2112_a442;
const LIMIT_SERVERS:usize=4;
const DNS_BUDGET:Duration=Duration::from_millis(400);
const PROBE_BUDGET:Duration=Duration::from_millis(400);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NatMappingSample {
    #[default]
    Unknown,
    StableAcrossDestinations,
    VariesByDestination,
    UnstableAtSameDestination,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AdaptiveIceMode {
    #[default]
    Baseline,
    DenseWindow,
    WideSweep,
    /// Only selected for a signed, extended background handover.
    SustainedHandover,
}

pub const SUSTAINED_HANDOVER_MS:u64=25_000;

/// Add at most two independent, real UDP sockets on existing STUN destinations.
/// The pinned ICE gatherer creates one socket per URL, even repeated URLs.
/// No inferred public addresses/ports, TURN, or new external destination.
pub(super) fn extra_stun_urls<'a>(urls: impl Iterator<Item=&'a str>) -> Vec<String> {
    let mut all=Vec::new();
    for u in urls {
        if all.len()>=4 { return Vec::new(); }
        all.push(u);
    }
    let mut out=Vec::new();
    for u in all {
        if u.starts_with("stun:") && !out.iter().any(|v:&String|v==u) {
            out.push(u.to_owned());
            if out.len()>=2 {break;}
        }
    }
    out
}

pub(super) fn probe_plan(mode:AdaptiveIceMode,window:u64,session:&[u8],offerer:bool)
    ->Option<(Duration,u16)>{
    if mode==AdaptiveIceMode::SustainedHandover {
        if window!=SUSTAINED_HANDOVER_MS || session.len()<2{return None;}
        // 96 checks span >25s even for the faster role, versus ~15s
        // for 74 checks at 200ms. Lower packet rate; unchanged deadline.
        return Some((Duration::from_millis(if offerer{275}else{290}),96));
    }
    if window>10_000 || session.len()<2 || mode==AdaptiveIceMode::Baseline{return None;}
    let skew=5+u64::from(session[0]%5);
    let fast=offerer^(session[1]&1!=0);
    let center=match mode{AdaptiveIceMode::DenseWindow=>117,AdaptiveIceMode::WideSweep=>183,_=>return None};
    let interval=if fast{center-skew}else{center+skew};
    // A bounded additional check budget only after an authenticated,
    // candidate-exchange failure: at most 96 per pair (baseline cap 74).
    let n=((window.clamp(1_000,10_000)+interval-1)/interval+2).clamp(7,96) as u16;
    Some((Duration::from_millis(interval),n))
}

fn request(tx:[u8;12])->[u8;20]{
    let mut out=[0;20];out[..2].copy_from_slice(&1u16.to_be_bytes());
    out[4..8].copy_from_slice(&COOKIE.to_be_bytes());
    out[8..].copy_from_slice(&tx);out
}
fn mapped_address(data:&[u8],tx:[u8;12])->Option<SocketAddrV4>{
    if data.len()<20 || data[..2]!=[1,1] || data[4..8]!=COOKIE.to_be_bytes() || data[8..20]!=tx{return None;}
    let length=usize::from(u16::from_be_bytes([data[2],data[3]]));
    if length%4!=0 || length+20!=data.len(){return None;}
    let mut i=20;
    let mut mapped=None;
    while i+4<=data.len(){
        let kind=u16::from_be_bytes([data[i],data[i+1]]);
        let n=usize::from(u16::from_be_bytes([data[i+2],data[i+3]]));
        let at=i+4;let end=at.checked_add(n)?;
        if end>data.len(){return None;}
        if kind==0x20 {
            if n!=8||data[at]!=0||data[at+1]!=1||mapped.is_some(){return None;}
            let port=u16::from_be_bytes([data[at+2],data[at+3]]) ^ (COOKIE>>16) as u16;
            let bits=u32::from_be_bytes(data[at+4..end].try_into().ok()?) ^ COOKIE;
            let ip=Ipv4Addr::from(bits);
            if port==0||ip.is_unspecified()||ip.is_multicast()||ip.is_broadcast(){return None;}
            mapped=Some(SocketAddrV4::new(ip,port));
        }
        i=at+((n+3)&!3);
    }
    if i!=data.len(){return None;}
    mapped
}

async fn binding(socket:&UdpSocket,server:SocketAddr)->Option<SocketAddrV4>{
    let tx=rand::random::<[u8;12]>();
    let out=request(tx);
    socket.send_to(&out,server).await.ok()?;
    let until=Instant::now()+PROBE_BUDGET;
    let mut buf=[0u8;512];
    for _ in 0..16{
        let (n,src)=timeout_at(until,socket.recv_from(&mut buf)).await.ok()?.ok()?;
        if src==server{
            if let Some(addr)=mapped_address(&buf[..n],tx){return Some(addr);}
        }
    }
    None
}

fn classify(first:Option<SocketAddrV4>,other:Option<SocketAddrV4>,again:Option<SocketAddrV4>)->NatMappingSample{
    match (first,other,again){
        (Some(a),_,Some(c)) if a!=c=>NatMappingSample::UnstableAtSameDestination,
        (Some(a),Some(b),Some(c)) if a==c && a==b=>NatMappingSample::StableAcrossDestinations,
        (Some(a),Some(b),Some(c)) if a==c && a!=b=>NatMappingSample::VariesByDestination,
        _=>NatMappingSample::Unknown,
    }
}

async fn sample_pair(a:SocketAddr,b:SocketAddr)->NatMappingSample{
    if !a.is_ipv4() || !b.is_ipv4() || a.ip()==b.ip(){return NatMappingSample::Unknown;}
    let Ok(socket)=UdpSocket::bind("0.0.0.0:0").await else{return NatMappingSample::Unknown;};
    let first=binding(&socket,a).await;
    let other=binding(&socket,b).await;
    let again=binding(&socket,a).await;
    classify(first,other,again)
}

pub(super) async fn sample(servers:Vec<String>)->NatMappingSample{
    // Only the application's existing configured STUN destinations. Resolve
    // at most four concurrently, then use one sample socket and three probes.
    let resolves=servers.into_iter().take(LIMIT_SERVERS).map(|host|async move{
        timeout(DNS_BUDGET,tokio::net::lookup_host(host)).await.ok()?.ok()?
            .find(|addr|addr.is_ipv4() && addr.port()!=0 && !addr.ip().is_unspecified())
    });
    let mut addrs=Vec::new();
    for addr in futures::future::join_all(resolves).await.into_iter().flatten(){
        if !addrs.iter().any(|a:&SocketAddr|a.ip()==addr.ip()){addrs.push(addr);}
    }
    if addrs.len()<2{return NatMappingSample::Unknown;}
    sample_pair(addrs[0],addrs[1]).await
}

#[cfg(test)]
mod tests{
    use super::*;
    fn endpoint(port:u16)->SocketAddrV4{SocketAddrV4::new(Ipv4Addr::new(198,51,100,7),port)}
    fn response(tx:[u8;12],mapped:SocketAddrV4)->Vec<u8>{
        let mut out=request(tx).to_vec();out[..2].copy_from_slice(&0x0101u16.to_be_bytes());
        out[2..4].copy_from_slice(&12u16.to_be_bytes());out.extend_from_slice(&[0,0x20,0,8,0,1]);
        out.extend_from_slice(&(mapped.port()^(COOKIE>>16) as u16).to_be_bytes());
        out.extend_from_slice(&(u32::from(*mapped.ip())^COOKIE).to_be_bytes());out
    }
    #[test]
    fn observation_requires_repeated_same_destination(){
        let a=Some(endpoint(14000));let b=Some(endpoint(14001));
        assert_eq!(classify(a,a,a),NatMappingSample::StableAcrossDestinations);
        assert_eq!(classify(a,b,a),NatMappingSample::VariesByDestination);
        assert_eq!(classify(a,b,b),NatMappingSample::UnstableAtSameDestination);
        assert_eq!(classify(a,b,None),NatMappingSample::Unknown);
    }
    #[test]
    fn rejects_wrong_transaction_malformed_and_nonbinding(){
        let tx=[5;12];let mut bytes=response(tx,endpoint(19001));
        assert_eq!(mapped_address(&bytes,tx),Some(endpoint(19001)));
        assert_eq!(mapped_address(&bytes,[7;12]),None);
        bytes[3]=8;assert_eq!(mapped_address(&bytes,tx),None);
        assert_eq!(mapped_address(&request(tx),tx),None);
    }
    #[tokio::test]
    async fn actual_udp_sample_uses_identical_source_socket(){
        let a=UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let b=UdpSocket::bind("127.0.0.2:0").await.unwrap();
        let aa=a.local_addr().unwrap();let bb=b.local_addr().unwrap();
        let server=tokio::spawn(async move{
            let mut buf=[0u8;512];
            let (n,s1)=a.recv_from(&mut buf).await.unwrap();
            let tx=buf[8..20].try_into().unwrap();assert_eq!(n,20);
            a.send_to(&response(tx,endpoint(21001)),s1).await.unwrap();
            let (n,s2)=b.recv_from(&mut buf).await.unwrap();assert_eq!(n,20);
            assert_eq!(s1,s2);
            let tx=buf[8..20].try_into().unwrap();
            b.send_to(&response(tx,endpoint(21002)),s2).await.unwrap();
            let (n,s3)=a.recv_from(&mut buf).await.unwrap();assert_eq!(n,20);assert_eq!(s1,s3);
            let tx=buf[8..20].try_into().unwrap();
            a.send_to(&response(tx,endpoint(21001)),s3).await.unwrap();
        });
        assert_eq!(sample_pair(aa,bb).await,NatMappingSample::VariesByDestination);
        server.await.unwrap();
    }
    #[test]
    fn sustained_mode_is_bounded_and_explicit(){
        for role in [true,false]{
            let (interval,n)=probe_plan(AdaptiveIceMode::SustainedHandover,SUSTAINED_HANDOVER_MS,&[0,1],role).unwrap();
            assert!(interval.as_millis()*u128::from(n)>=25_000);
            assert!(interval.as_millis()>=275 && n<=96);
            for window in [10_000,20_000,30_000,60_000]{
                assert!(probe_plan(AdaptiveIceMode::SustainedHandover,window,&[0,1],role).is_none());
            }
        }
    }
    #[test]
    fn adaptive_modes_vary_pacing_keep_window_and_budget(){
        for seed in 0..=255u8{
            for mode in [AdaptiveIceMode::DenseWindow,AdaptiveIceMode::WideSweep]{
                for role in [true,false]{
                    let (interval,n)=probe_plan(mode,10_000,&[seed,seed],role).unwrap();
                    assert!(interval.as_millis()*u128::from(n)>=10_000);
                    assert!((7..=96).contains(&n));
                }
                assert_ne!(probe_plan(mode,10_000,&[seed,seed],true).unwrap().0,probe_plan(mode,10_000,&[seed,seed],false).unwrap().0);
            }
        }
        assert!(probe_plan(AdaptiveIceMode::DenseWindow,30_000,&[0,1],true).is_none());
        assert!(probe_plan(AdaptiveIceMode::Baseline,10_000,&[0,1],true).is_none());
    }
}
