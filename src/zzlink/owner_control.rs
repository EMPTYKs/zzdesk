//! A second physical lane can only attach to an already authorized, encrypted
//! ordinary application owner. Exchange a fresh per-connection signing key
//! and opaque handle on that existing logical channel, never via rendezvous.
use super::attachment_registry::{AdmissionPolicy,Credentials,Lease,Registry,Reservation};
use base::message_proto::{Message,Misc};
use hbb_common::{
    anyhow::{anyhow,bail},
    sodiumoxide::crypto::{auth::hmacsha256 as mac,sign},
    ResultType,Stream,tokio::{self,sync::mpsc,time::{Duration,timeout}},
};
use std::{collections::HashMap,future::Future,sync::{Arc,Mutex}};
use hbb_common::log;
use crate::{rtc_signaling::RtcGuard,zzlink::virtual_stream::BridgeHandle};
type Hint=[u8;32];
// Only retry failure before owner admission. Once a peer has accepted a
// candidate, a failed/partial attach must use the existing authenticated
// rollback protocol, never silently recycle the consumed owner reservation.
const PRE_ADMISSION_RETRY_DELAY_MS:[u64;7]=[0,2_000,5_000,10_000,20_000,30_000,60_000];

async fn wait_until_revoked(allowed:&impl Fn()->bool){
    while allowed(){tokio::time::sleep(Duration::from_secs(1)).await;}
}

// Earn one extended attempt only after two consecutive verified exchange
// deadlines. After it, return to the normal path; no long-attempt loop.
#[derive(Default)]
struct BackgroundProbePolicy{verified_deadlines:u8}
impl BackgroundProbePolicy{
    fn duration(&mut self,base:u64)->u64{
        if base==10_000 && self.verified_deadlines>=2{
            self.verified_deadlines=0;
            crate::rtc_signaling::SUSTAINED_HANDOVER_MS
        }else{base}
    }
    fn failure(&mut self,duration:u64,stage:&str){
        if duration==10_000 && stage=="verified_exchange_deadline"{
            self.verified_deadlines=self.verified_deadlines.saturating_add(1);
        }else{self.verified_deadlines=0;}
    }
}

async fn retry_pre_admission<T,F,Fut,A>(allowed:A,mut connect:F,jitter_ms:u64,base_ms:u64)->Option<T>
where F:FnMut(u64)->Fut,Fut:Future<Output=ResultType<T>>,A:Fn()->bool{
    let mut index=0usize;
    let mut policy=BackgroundProbePolicy::default();
    loop {
        if !allowed(){return None;}
        let delay=PRE_ADMISSION_RETRY_DELAY_MS[index.min(PRE_ADMISSION_RETRY_DELAY_MS.len()-1)]
            + if index>=3{jitter_ms.min(5_000)}else{0};
        if delay>0{
            tokio::select!{
                biased;
                _=wait_until_revoked(&allowed)=>return None,
                _=tokio::time::sleep(Duration::from_millis(delay))=>{}
            }
        }
        if !allowed(){return None;}
        index=index.saturating_add(1);
        let duration=policy.duration(base_ms);
        log::info!("ZZLink migration: background RTC candidate {}; budget={}ms",index,duration);
        let outcome=tokio::select!{
            biased;
            _=wait_until_revoked(&allowed)=>return None,
            outcome=connect(duration)=>outcome,
        };
        match outcome{
            Ok(value) if allowed()=>return Some(value),
            Ok(_)=>return None,
            Err(err) if err.is::<crate::rtc_signaling::HandoverUnavailable>()=>{
                log::info!("ZZLink migration: handover unavailable for this owner; relay retained");
                return None;
            }
            Err(err)=>{
                let stage=err.downcast_ref::<crate::rtc_signaling::HandoverFailureStage>().map(|e|e.0).unwrap_or("unknown");
                policy.failure(duration,stage);
                log::info!("ZZLink migration: candidate {} failed before admission; stage={}; relay retained",index,stage);
            }
        }
    }
}
struct Candidate{stream:Stream,transcript:Hint,guard:RtcGuard}
lazy_static::lazy_static!{
    static ref OWNERS:Registry=Registry::default();
    static ref REQUESTS:Mutex<HashMap<Hint,mpsc::Sender<Candidate>>>=Mutex::new(HashMap::new());
}
pub(crate) fn has_live_hint(hint:&Hint)->bool{
    REQUESTS.lock().ok().map(|requests|requests.get(hint).map(|s|!s.is_closed()).unwrap_or(false)).unwrap_or(false)
}
pub(crate) fn dispatch_candidate(hint:Hint,stream:Stream,transcript:Hint,guard:RtcGuard)->ResultType<()>{
    if !stream.is_secured()||!stream.is_webrtc()||transcript==[0;32]{bail!("unverified candidate route");}
    let slot=REQUESTS.lock().map_err(|_|anyhow!("owner request unavailable"))?.get(&hint).cloned().ok_or_else(||anyhow!("no live candidate owner"))?;
    slot.try_send(Candidate{stream,transcript,guard}).map_err(|_|anyhow!("owner request busy"))?;
    Ok(())
}
const CANDIDATE_DOMAIN:&[u8]=b"ZZLink/Candidate-Authorization/v1\0";
fn candidate_frame(kind:u8,fields:&[&[u8]])->Vec<u8>{
    let mut out=CANDIDATE_DOMAIN.to_vec();out.push(kind);for field in fields {out.extend_from_slice(field);}out
}
fn candidate_parse(wire:&[u8],kind:u8,len:usize)->ResultType<&[u8]>{
    if wire.len()!=CANDIDATE_DOMAIN.len()+1+len||!wire.starts_with(CANDIDATE_DOMAIN)||wire[CANDIDATE_DOMAIN.len()]!=kind{
        bail!("invalid candidate authorization frame");
    }
    Ok(&wire[CANDIDATE_DOMAIN.len()+1..])
}
async fn candidate_read(stream:&mut Stream)->ResultType<Vec<u8>>{
    Ok(timeout(Duration::from_secs(3),stream.next()).await?.ok_or_else(||anyhow!("candidate closed"))??.to_vec())
}
async fn admit_host(candidate:Candidate,lease:&Lease,bridge:&BridgeHandle,epoch:u64)->ResultType<()>{
    let Candidate{mut stream,transcript,guard}=candidate;
    let (offer,owner_rx)=lease.reserve(epoch,transcript,Duration::from_secs(12))?;
    stream.send_raw(candidate_frame(1,&[&offer.session,&epoch.to_be_bytes(),&offer.challenge])).await?;
    let proof=candidate_read(&mut stream).await?;
    OWNERS.submit(stream,transcript,&proof).await?;
    let mut owned=timeout(Duration::from_secs(3),owner_rx).await??;
    owned.send_raw(candidate_frame(2,&[&offer.session,&epoch.to_be_bytes(),&offer.challenge])).await?;
    bridge.attach(owned).await?;
    guard.release();
    Ok(())
}
async fn admit_controller(mut candidate:Stream,transcript:Hint,guard:RtcGuard,credentials:Credentials,identity:sign::SecretKey,bridge:BridgeHandle)->ResultType<()>{
    let wire=candidate_read(&mut candidate).await?;
    let body=candidate_parse(&wire,1,72)?;
    if body[..32]!=credentials.session {bail!("candidate owner mismatch");}
    let epoch=u64::from_be_bytes(body[32..40].try_into()?);
    let challenge:Hint=body[40..72].try_into()?;
    if epoch==0||challenge==[0;32] {bail!("invalid candidate reservation");}
    let reservation=Reservation{session:credentials.session,epoch,candidate_transcript:transcript,challenge};
    candidate.send_raw(reservation.proof(&credentials,&identity)?).await?;
    let ack=candidate_read(&mut candidate).await?;
    if candidate_parse(&ack,2,72)?!=body {bail!("candidate admission ACK mismatch");}
    bridge.attach(candidate).await?;
    guard.release();
    Ok(())
}
const DOMAIN:&[u8]=b"ZZLink/Owner/v1\0";
const HELLO:u8=1;
const WELCOME:u8=2;
fn frame(kind:u8,parts:&[&[u8]])->Message {
    let mut data=DOMAIN.to_vec();data.push(kind);
    for part in parts {data.extend_from_slice(part);}
    let mut misc=Misc::new();misc.set_zzlink_owner_control(data.into());
    let mut message=Message::new();message.set_misc(misc);message
}
fn parse(data:&[u8],kind:u8,len:usize)->ResultType<&[u8]> {
    if data.len()!=DOMAIN.len()+1+len||!data.starts_with(DOMAIN)||data[DOMAIN.len()]!=kind {
        bail!("invalid ZZLink owner control");
    }
    Ok(&data[DOMAIN.len()+1..])
}
#[allow(dead_code)]
pub(crate) struct HostOwner {
    lease:Arc<Lease>,
    credentials:Credentials,
    dispatcher:Option<tokio::task::JoinHandle<()>>,
    bridge:Option<BridgeHandle>,
}
impl HostOwner {
    /// Caller must take every policy fact directly from the real, authorized
    /// Connection and not from the controller's hello.
    pub(crate) fn accept(hello:&[u8],opted_in:bool,authorized:bool,negotiated:bool,secured:bool,ordinary:bool,prohibited:bool)
        ->ResultType<(Self,Message)>{
        let key=sign::PublicKey::from_slice(parse(hello,HELLO,32)?).ok_or_else(||anyhow!("invalid owner public key"))?;
        if key.0==[0;32] {bail!("invalid owner public key");}
        let (lease,credentials)=OWNERS.register(AdmissionPolicy{
            opted_in,negotiated,authorized,secured,ordinary_remote:ordinary,relay:negotiated,prohibited,
        },key)?;
        let welcome=frame(WELCOME,&[&credentials.session,&credentials.secret.0]);
        Ok((Self{lease:Arc::new(lease),credentials,dispatcher:None,bridge:None},welcome))
    }
    pub(crate) fn start_dispatch(&mut self,bridge:BridgeHandle)->ResultType<()>{
        self.start_dispatch_checked(bridge,crate::zzlink::bootstrap::host_requested)
    }
    fn start_dispatch_checked(&mut self,bridge:BridgeHandle,allowed:impl Fn()->bool+Send+'static)->ResultType<()>{
        if self.dispatcher.is_some(){bail!("owner already serving candidate");}
        let (tx,mut rx)=mpsc::channel(1);
        REQUESTS.lock().map_err(|_|anyhow!("owner request unavailable"))?.insert(self.credentials.session,tx);
        let lease=self.lease.clone();
        bridge.authorize();self.bridge=Some(bridge.clone());
        self.dispatcher=Some(tokio::spawn(async move {
            let mut epoch=0u64;
            while let Some(candidate)=rx.recv().await {
                if !allowed(){log::info!("ZZLink migration: host policy revoked");continue;}
                log::info!("ZZLink migration: host received authenticated candidate");
                let Some(next)=epoch.checked_add(1)else{break;};
                epoch=next;
                let outcome=timeout(Duration::from_secs(12),admit_host(candidate,&lease,&bridge,epoch)).await;
                lease.cancel(epoch);
                if matches!(outcome,Ok(Ok(()))){log::info!("ZZLink migration: host candidate attached");break;}
                log::info!("ZZLink migration: host admission timed out or failed");
            }
        }));
        Ok(())
    }
}
impl Drop for HostOwner{
    fn drop(&mut self){
        self.lease.revoke();
        if let Some(bridge)=self.bridge.take(){bridge.revoke();}
        if let Ok(mut requests)=REQUESTS.lock(){requests.remove(&self.credentials.session);}
        if let Some(task)=self.dispatcher.take(){task.abort();}
    }
}
#[allow(dead_code)]
pub(crate) struct ControllerOwner{
    identity:sign::SecretKey,
    credentials:Option<Credentials>,
    candidate:Option<tokio::task::JoinHandle<()>>,
    bridge:Option<BridgeHandle>,
}
impl ControllerOwner{
    pub(crate) fn begin()->(Self,Message){
        let (pk,identity)=sign::gen_keypair();
        (Self{identity,credentials:None,candidate:None,bridge:None},frame(HELLO,&[&pk.0]))
    }
    pub(crate) fn welcome(&mut self,data:&[u8])->ResultType<()> {
        if self.credentials.is_some(){bail!("duplicate owner welcome");}
        let payload=parse(data,WELCOME,64)?;
        let session=payload[..32].try_into()?;
        if session==[0;32]||payload[32..64]==[0;32]{bail!("invalid owner credentials");}
        let secret=mac::Key::from_slice(&payload[32..64]).ok_or_else(||anyhow!("invalid owner secret"))?;
        self.credentials=Some(Credentials{session,secret});
        Ok(())
    }
    pub(crate) fn start_candidate(&mut self,host:String,key:String,target:String,bridge:BridgeHandle,requested_ms:u64)->ResultType<()>{
        if self.candidate.is_some(){bail!("candidate already started");}
        let creds=self.credentials.as_ref().ok_or_else(||anyhow!("owner credentials missing"))?;
        let creds=Credentials{session:creds.session,secret:creds.secret.clone()};
        let identity=self.identity.clone();
        bridge.authorize();self.bridge=Some(bridge.clone());
        self.candidate=Some(tokio::spawn(async move {
            let hint=creds.session;
            let result=retry_pre_admission(
                ||bridge.owner_active() && crate::zzlink::bootstrap::controller_available(),
                |duration|crate::rtc_signaling::connect_handover_controller(&host,&key,&target,hint,duration),
                u16::from_be_bytes([hint[0],hint[1]]) as u64 % 5_001,requested_ms,
            ).await;
            if let Some((candidate,transcript,guard))=result{
                log::info!("ZZLink migration: direct candidate authenticated; beginning owner admission");
                match timeout(Duration::from_secs(12),admit_controller(candidate,transcript,guard,creds,identity,bridge)).await{
                    Ok(Ok(()))=>log::info!("ZZLink migration: candidate attached; awaiting coordinated cutover"),
                    _=>log::info!("ZZLink migration: owner admission or attach failed; no unsafe retry"),
                }
            }
        }));
        Ok(())
    }
}
impl Drop for ControllerOwner{
    fn drop(&mut self){if let Some(bridge)=self.bridge.take(){bridge.revoke();}if let Some(task)=self.candidate.take(){task.abort();}}
}
#[cfg(test)]
mod retry_tests{
    use super::*;
    use std::sync::atomic::{AtomicUsize,Ordering};
    use hbb_common::tokio::time::Instant;

    #[test]
    fn sustained_policy_requires_consecutive_verified_deadlines_and_returns_to_normal(){
        let mut p=BackgroundProbePolicy::default();
        assert_eq!(p.duration(10_000),10_000);
        p.failure(10_000,"verified_exchange_deadline");
        p.failure(10_000,"invitation_timeout");
        p.failure(10_000,"verified_exchange_deadline");
        assert_eq!(p.duration(10_000),10_000);
        p.failure(10_000,"verified_exchange_deadline");
        assert_eq!(p.duration(10_000),25_000);
        p.failure(25_000,"verified_exchange_deadline");
        assert_eq!(p.duration(10_000),10_000);
        assert_eq!(p.duration(20_000),20_000);
    }
    #[tokio::test(start_paused=true)]
    async fn actual_retry_uses_extended_budget_only_after_two_verified_failures(){
        let budgets=Mutex::new(Vec::new());
        let result=retry_pre_admission(||true,|budget|{
            let n={let mut b=budgets.lock().unwrap();b.push(budget);b.len()};
            async move{
                if n<4{Err(crate::rtc_signaling::HandoverFailureStage("verified_exchange_deadline").into())}
                else{Ok(n)}
            }
        },0,10_000).await;
        assert_eq!(result,Some(4));
        assert_eq!(*budgets.lock().unwrap(),vec![10_000,10_000,25_000,10_000]);
    }

    #[tokio::test(start_paused=true)]
    async fn third_candidate_can_win_after_two_bounded_failures(){
        let attempts=AtomicUsize::new(0);
        let start=Instant::now();
        let actual=retry_pre_admission(||true,|_|{
            let n=attempts.fetch_add(1,Ordering::SeqCst)+1;
            async move{if n<3{Err(anyhow!("fixture ICE failure"))}else{Ok(n)}}
        },0,10_000).await;
        assert_eq!(actual,Some(3));
        assert_eq!(start.elapsed(),Duration::from_secs(7));
    }

    #[tokio::test(start_paused=true)]
    async fn persistent_retry_can_win_long_after_original_budget(){
        let attempts=AtomicUsize::new(0);
        let start=Instant::now();
        let result=retry_pre_admission(||true,|_|{
            let n=attempts.fetch_add(1,Ordering::SeqCst)+1;
            async move{if n<11{Err(anyhow!("fixture ICE failure"))}else{Ok(n)}}
        },5_000,10_000).await;
        assert_eq!(result,Some(11));
        assert_eq!(start.elapsed(),Duration::from_secs(407));
    }

    #[tokio::test(start_paused=true)]
    async fn owner_revocation_stops_retry_and_discards_unadmitted_candidate(){
        let attempts=AtomicUsize::new(0);
        let result=retry_pre_admission(||attempts.load(Ordering::SeqCst)==0,|_|{
            attempts.fetch_add(1,Ordering::SeqCst);
            async{Ok(42)}
        },0,10_000).await;
        assert_eq!(result,None);
        assert_eq!(attempts.load(Ordering::SeqCst),1);
    }

    #[tokio::test(start_paused=true)]
    async fn revocation_interrupts_waiting_and_in_flight_attempt(){
        for in_flight in [false,true]{
            let attempts=AtomicUsize::new(0);
            let start=Instant::now();
            let result:Option<()> = retry_pre_admission(
                ||start.elapsed()<Duration::from_secs(1),
                |_|{
                    attempts.fetch_add(1,Ordering::SeqCst);
                    async move{
                        if in_flight{tokio::time::sleep(Duration::from_secs(10)).await;}
                        Err(anyhow!("fixture ICE failure"))
                    }
                },0,10_000).await;
            assert_eq!(result,None);
            assert_eq!(attempts.load(Ordering::SeqCst),1);
            assert_eq!(start.elapsed(),Duration::from_secs(1));
        }
    }

    #[tokio::test(start_paused=true)]
    async fn authenticated_unsupported_capability_ends_retry(){
        let attempts=AtomicUsize::new(0);
        let result:Option<()>=retry_pre_admission(||true,|_|{
            attempts.fetch_add(1,Ordering::SeqCst);
            async{Err(crate::rtc_signaling::HandoverUnavailable("fixture unsupported").into())}
        },0,10_000).await;
        assert_eq!(result,None);
        assert_eq!(attempts.load(Ordering::SeqCst),1);
    }
}
/// Local real RTC fixture uses the exact production dispatcher, credential
/// exchange and candidate proof, but injects fixture authorization facts and
/// never changes global user configuration.
#[cfg(test)]
pub(crate) async fn fixture_begin(
    a:&mut Stream,b:&mut Stream,
    a_bridge:BridgeHandle,b_bridge:BridgeHandle,
)->ResultType<(ControllerOwner,HostOwner,Hint)>{
    use hbb_common::protobuf::Message as _;
    let (mut controller,hello)=ControllerOwner::begin();
    a.send(&hello).await?;
    let hello=Message::parse_from_bytes(&candidate_read(b).await?)?;
    let (mut host,welcome)=HostOwner::accept(hello.misc().zzlink_owner_control(),true,true,true,true,true,false)?;
    host.start_dispatch_checked(b_bridge,||true)?;
    b.send(&welcome).await?;
    let welcome=Message::parse_from_bytes(&candidate_read(a).await?)?;
    controller.welcome(welcome.misc().zzlink_owner_control())?;
    let hint=controller.credentials.as_ref().ok_or_else(||anyhow!("missing fixture credentials"))?.session;
    a_bridge.authorize();controller.bridge=Some(a_bridge);
    Ok((controller,host,hint))
}
#[cfg(test)]
pub(crate) async fn fixture_attach(
    controller:&ControllerOwner,left:Stream,right:Stream,left_transcript:Hint,right_transcript:Hint,
)->ResultType<()>{
    let creds=controller.credentials.as_ref().ok_or_else(||anyhow!("missing fixture credentials"))?;
    let creds=Credentials{session:creds.session,secret:creds.secret.clone()};
    let hint=creds.session;
    let identity=controller.identity.clone();
    let a_bridge=controller.bridge.clone().ok_or_else(||anyhow!("missing fixture bridge"))?;
    let left_guard=RtcGuard::for_stream(&left);
    let right_guard=RtcGuard::for_stream(&right);
    dispatch_candidate(hint,right,right_transcript,right_guard)?;
    admit_controller(left,left_transcript,left_guard,creds,identity,a_bridge).await?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn permission_or_negotiation_failure_never_registers_owner(){
        let (mut controller,hello)=ControllerOwner::begin();
        let h=hello.misc().zzlink_owner_control();
        for facts in [
            (false,true,true,true,true,false), // explicit opt-out
            (true,false,true,true,true,false), // not authenticated
            (true,true,false,true,true,false), // no negotiated bridge
            (true,true,true,false,true,false), // not encrypted
            (true,true,true,true,false,false), // not ordinary remote
            (true,true,true,true,true,true), // prohibited route
        ]{
            assert!(HostOwner::accept(h,facts.0,facts.1,facts.2,facts.3,facts.4,facts.5).is_err());
        }
        // The existing encrypted connection keeps its owner even if the
        // signaling listener is temporarily unavailable: acceptance depends
        // on explicit policy and negotiated bridge, not listener readiness.
        let (_host,welcome)=HostOwner::accept(h,true,true,true,true,true,false).unwrap();
        assert!(controller.welcome(&welcome.misc().zzlink_owner_control()[..10]).is_err());
        controller.welcome(welcome.misc().zzlink_owner_control()).unwrap();
        assert!(controller.welcome(welcome.misc().zzlink_owner_control()).is_err());
    }
}
