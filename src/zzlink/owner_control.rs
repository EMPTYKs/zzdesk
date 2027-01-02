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
#[cfg(feature="zzlink-ice-quic-experimental")]
use std::sync::atomic::{AtomicBool as IceDispatchFlag, Ordering as IceOrdering};
use hbb_common::log;
use crate::{rtc_signaling::RtcGuard,zzlink::virtual_stream::BridgeHandle};
type Hint=[u8;32];
#[cfg(feature="zzlink-quic-experimental")]
#[path="adaptive_strategy.rs"]
mod adaptive_strategy;
#[cfg(all(feature="zzlink-quic-experimental",any(target_os="android",target_os="windows",target_os="macos",test)))]
#[path="epoch_wake.rs"]
mod epoch_wake;

#[cfg(feature="zzlink-quic-experimental")]
async fn capture_adaptive_epoch()->Option<super::quic_network::NetworkEpoch>{
    // Snapshot is platform-local, not network probes. An unavailable epoch
    // deliberately means unknown, never a cached route or invented network
    // identity. Cap the time spent capturing it on the scheduling path.
    timeout(Duration::from_millis(500),super::quic_network::NetworkPin::capture(false))
        .await.ok()?.ok()?.scheduler_epoch()
}

#[cfg(all(feature="zzlink-quic-experimental",any(target_os="android",target_os="windows",target_os="macos")))]
async fn capture_rollover_epoch()->Option<super::quic_network::NetworkEpoch>{
    #[cfg(target_os="android")]
    return capture_adaptive_epoch().await;
    #[cfg(any(target_os="windows",target_os="macos"))]
    timeout(Duration::from_millis(500),super::quic_network::desktop_scheduler_epoch()).await.ok()?
}

#[cfg(feature="zzlink-quic-experimental")]
async fn next_adaptive_attempt(
    scheduler:&mut adaptive_strategy::Strategy<super::quic_network::NetworkEpoch>,
    owner:Hint, enabled:&impl Fn()->bool,
)->Option<adaptive_strategy::Attempt>{
    next_adaptive_attempt_with_epoch(scheduler,owner,enabled,capture_adaptive_epoch).await
}

#[cfg(feature="zzlink-quic-experimental")]
async fn next_adaptive_attempt_with_epoch<E:Clone+Eq, F:FnMut()->Fut, Fut:Future<Output=Option<E>>>(
    scheduler:&mut adaptive_strategy::Strategy<E>, owner:Hint, enabled:&impl Fn()->bool,
    mut capture:F,
)->Option<adaptive_strategy::Attempt>{
    // A rapidly flapping network may defer a permit, but must not end a
    // still-authorized session. Revalidate after each bounded wait.
    loop {
        if !enabled()||scheduler.pending_delay(owner).is_none(){return None;}
        if !scheduler.observe_network(owner,capture().await){return None;}
        let generation=scheduler.generation();
        let delay=scheduler.pending_delay(owner)?;
        if !delay.is_zero(){
            tokio::select!{biased;
                _=wait_until_revoked(enabled)=>return None,
                _=tokio::time::sleep(delay)=>{},
            }
        }
        if !enabled(){return None;}
        if !delay.is_zero()&&!scheduler.observe_network(owner,capture().await){return None;}
        if scheduler.generation()==generation&&enabled(){return scheduler.begin(owner);}
        // A changed generation has already installed its five-second delay.
        // Waiting an extra five seconds here and then the full pending delay
        // again unnecessarily doubled the host retirement guard. The next
        // iteration re-observes the network and waits the guarded delay.
        // Flapping still cannot refill the attempt budget or skip the guard.
    }
}

#[cfg(feature="zzlink-quic-experimental")]
async fn wait_retry_cycle(
    scheduler:&adaptive_strategy::Strategy<super::quic_network::NetworkEpoch>,
    delay:Duration,missing:u8,enabled:&impl Fn()->bool,
)->bool{
    #[cfg(any(target_os="android",target_os="windows",target_os="macos"))]
    if missing==0&&scheduler.clean_rollover(){
        let start=tokio::time::Instant::now();
        let deadline=start+delay;
        #[cfg(target_os="android")]
        let baseline=scheduler.rollover_epoch();
        // Desktop observations are only advisory during a clean rollover.
        // Do not feed interface-set noise into strict Android network pins
        // or the normal per-attempt retirement/cooldown decisions.
        #[cfg(any(target_os="windows",target_os="macos"))]
        let baseline=tokio::select!{biased;
            _=wait_until_revoked(enabled)=>return false,
            _=tokio::time::sleep_until(deadline)=>return true,
            e=capture_rollover_epoch()=>e,
        };
        if let Some(baseline)=baseline{
            let mut tick=tokio::time::interval_at(start+Duration::from_secs(1),Duration::from_secs(1));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut gate=epoch_wake::EpochWake::new(baseline);
            loop {
                tokio::select!{biased;
                    _=wait_until_revoked(enabled)=>return false,
                    _=tokio::time::sleep_until(deadline)=>return true,
                    _=tick.tick()=>{
                        let epoch=tokio::select!{biased;
                            _=wait_until_revoked(enabled)=>return false,
                            _=tokio::time::sleep_until(deadline)=>return true,
                            e=capture_rollover_epoch()=>e,
                        };
                        if gate.observe(epoch,start.elapsed(),scheduler.cycle_age())&&enabled(){
                            log::info!("ZZLink QUIC: stable changed local network scope; waking existing retry cycle");
                            return true;
                        }
                    }
                }
            }
        }
        // Snapshot collection is part of the original delay, never an
        // extra wait. Unknown scope preserves the planned deadline.
        return tokio::select!{biased;
            _=wait_until_revoked(enabled)=>false,
            _=tokio::time::sleep_until(deadline)=>true,
        };
    }
    let _=(scheduler,missing);
    tokio::select!{biased;
        _=wait_until_revoked(enabled)=>false,
        _=tokio::time::sleep(delay)=>true,
    }
}

#[cfg(feature="zzlink-quic-experimental")]
async fn renew_retry_cycle(
    scheduler:&mut adaptive_strategy::Strategy<super::quic_network::NetworkEpoch>,
    cycle:&mut u64,creds:&Credentials,identity:&sign::SecretKey,
    outgoing:&mpsc::UnboundedSender<crate::client::Data>,rx:&mut mpsc::Receiver<Vec<u8>>,
    bridge:&BridgeHandle,enabled:&impl Fn()->bool,race:adaptive_strategy::Race,
)->bool{
    use super::quic_candidate as q;
    if !scheduler.exhausted(){return false;}
    let Some(next)=cycle.checked_add(1)else{return false;};
    let mut missing=0u8;
    while enabled(){
        let delay=scheduler.rollover_delay(*cycle,creds.session,missing);
        log::info!("ZZLink QUIC: retry cycle {} scheduled in {}ms",next,delay.as_millis());
        if !wait_retry_cycle(scheduler,delay,missing,enabled).await{return false;}
        if !enabled()||!matches!(bridge.quic_route_state().await,Some((crate::zzlink::virtual_stream::Route::Relay,_,_,true))){return false;}
        let answer=tokio::select!{biased;
            _=wait_until_revoked(enabled)=>return false,
            r=q::request_cycle(creds,identity,next,
                |wire|outgoing.send(crate::client::Data::Message(quic_control(wire))).map_err(|_|anyhow!("QUIC owner closed")),rx)=>r,
        };
        if answer.is_ok(){
            *cycle=next;
            *scheduler=adaptive_strategy::Strategy::new(creds.session,None,q::controller_round_limit(),race);
            log::info!("ZZLink QUIC: retry cycle {} authorized; continuing on retained relay",next);
            return true;
        }
        missing=missing.saturating_add(1);
        // A legacy peer has no rollover ACK. Do not keep probing a peer
        // whose capability was never acknowledged. Once negotiated, retry
        // a lost ACK on the same generation with bounded rate indefinitely.
        if *cycle==0&&missing>=3{
            log::info!("ZZLink QUIC: peer retry-cycle capability not acknowledged; legacy budget retained");
            return false;
        }
    }
    false
}

#[cfg(feature="zzlink-quic-experimental")]
fn adaptive_failure(error:Option<&hbb_common::anyhow::Error>)->adaptive_strategy::Outcome{
    use adaptive_strategy::{CancellationMeasurement,Outcome};
    #[allow(unused_mut)]
    let mut receipt=CancellationMeasurement::default();
    #[cfg(feature="zzlink-ice-quic-experimental")]
    if let Some(c)=error.and_then(|e|e.downcast_ref::<super::quic_candidate::IceCancelMeasurement>()){
        receipt=CancellationMeasurement{waited:c.waited,verified:c.verified};
    }
    if error.is_some_and(|e|e.is::<super::quic_network::NetworkChanged>()){
        Outcome::NetworkChanged(receipt)
    }else{Outcome::PreAdmissionFailed(receipt)}
}

#[cfg(feature="zzlink-ice-quic-experimental")]
async fn retire_ice_worker(task:tokio::task::JoinHandle<()>,dispatched:Arc<IceDispatchFlag>)->bool{
    task.abort();
    // A cancelled JoinHandle is a successful *retirement*, not a candidate
    // success. If the worker already dispatched, an owner reservation may
    // still be live and we MUST NOT issue a low-delay retry receipt.
    let retired=match timeout(Duration::from_millis(500),task).await{
        Ok(Ok(()))=>true,
        Ok(Err(error))=>error.is_cancelled(),
        Err(_)=>false,
    };
    retired&&!dispatched.load(IceOrdering::Acquire)
}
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

async fn retry_pre_admission<T,F,Fut,A>(allowed:A,mut connect:F,jitter_ms:u64,base_ms:u64,diag:Option<&BridgeHandle>)->Option<T>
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
        if let Some(b)=diag{use crate::zzlink::session_diagnostics::{Protocol,Stage};b.trace_event(Protocol::WebRtc,Stage::Attempt,index.min(u32::MAX as usize)as u32,Some(duration.min(120_000)as u32));}
        log::info!("ZZLink migration: background RTC candidate {}; budget={}ms",index,duration);
        let outcome=tokio::select!{
            biased;
            _=wait_until_revoked(&allowed)=>return None,
            outcome=connect(duration)=>outcome,
        };
        match outcome{
            Ok(value) if allowed()=>{if let Some(b)=diag{use crate::zzlink::session_diagnostics::{Protocol,Stage};b.trace_event(Protocol::WebRtc,Stage::Transport,index.min(u32::MAX as usize)as u32,None);}return Some(value)},
            Ok(_)=>return None,
            Err(err) if err.is::<crate::rtc_signaling::HandoverUnavailable>()=>{
                if let Some(b)=diag{use crate::zzlink::session_diagnostics::{Protocol,Stage};b.trace_event(Protocol::WebRtc,Stage::Unavailable,index.min(u32::MAX as usize)as u32,None);}
                log::info!("ZZLink migration: handover unavailable for this owner; relay retained");
                return None;
            }
            Err(err)=>{
                let stage=err.downcast_ref::<crate::rtc_signaling::HandoverFailureStage>().map(|e|e.0).unwrap_or("unknown");
                if let Some(b)=diag{use crate::zzlink::session_diagnostics::{Protocol,Stage};let kind=match stage{"signaling_auth"|"open_policy"|"open_send"|"invitation_rejected"|"invitation_unavailable"=>Stage::SignalingFailed,"signaling_auth_timeout"|"invitation_timeout"|"ice_deadline"|"verified_exchange_deadline"|"attempt_deadline"=>Stage::Timeout,"peer_identity"|"transcript"=>Stage::IdentityFailed,"ice_or_dtls"=>Stage::TransportFailed,"session_retired"=>Stage::Revoked,_=>Stage::Failed};b.trace_event(Protocol::WebRtc,kind,index.min(u32::MAX as usize)as u32,None);}
                policy.failure(duration,stage);
                log::info!("ZZLink migration: candidate {} failed before admission; stage={}; relay retained",index,stage);
            }
        }
    }
}
#[cfg(feature="zzlink-quic-experimental")]
async fn wait_quic_return_to_relay(bridge:&BridgeHandle,prior_epoch:u64,allowed:&impl Fn()->bool)->Option<Duration>{
    use crate::zzlink::virtual_stream::Route;
    let initial=tokio::time::Instant::now();
    let mut direct_since=None;
    let mut last_verified=None;
    while allowed(){
        if let Ok(Some((route,epoch,quic,can_attach)))=timeout(Duration::from_secs(1),bridge.quic_route_state()).await{
            if route==Route::Direct&&quic&&epoch>prior_epoch{
                let now=tokio::time::Instant::now();
                direct_since.get_or_insert(now);last_verified=Some(now);
            }
            // Epoch advance catches a very fast direct-to-relay switch which
            // happened entirely between two polls. A failed, uncommitted
            // candidate at the original epoch does not satisfy this.
            else if route==Route::Relay&&can_attach&&epoch>=prior_epoch.saturating_add(2){
                // Lower bound: use last actually observed confirmed direct
                // time, not the later relay observation.
                return Some(direct_since.zip(last_verified).map_or(Duration::ZERO,|(a,b)|b.saturating_duration_since(a)));
            }
        }
        if direct_since.is_none()&&initial.elapsed()>Duration::from_secs(12){return None;}
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    None
}
struct Candidate{stream:Stream,transcript:Hint,guard:RtcGuard,quic:bool}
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
    slot.try_send(Candidate{stream,transcript,guard,quic:false}).map_err(|_|anyhow!("owner request busy"))?;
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
    let Candidate{mut stream,transcript,guard,quic}=candidate;
    let (offer,owner_rx)=lease.reserve(epoch,transcript,Duration::from_secs(12))?;
    stream.send_raw(candidate_frame(1,&[&offer.session,&epoch.to_be_bytes(),&offer.challenge])).await?;
    let proof=candidate_read(&mut stream).await?;
    OWNERS.submit(stream,transcript,&proof).await?;
    let mut owned=timeout(Duration::from_secs(3),owner_rx).await??;
    owned.send_raw(candidate_frame(2,&[&offer.session,&epoch.to_be_bytes(),&offer.challenge])).await?;
    bridge.attach_transport(owned,quic).await?;
    guard.release();
    Ok(())
}
// Read-only reservation phase. A host has exactly one dispatcher and only
// reserves one candidate at a time. Parallel transport discovery may wait for
// that reservation, but only the selected one is allowed to submit a proof.
struct PreparedAdmission {
    candidate:Stream,
    guard:RtcGuard,
    reservation:Reservation,
    body:Vec<u8>,
    quic:bool,
}
async fn prepare_controller(mut candidate:Stream,transcript:Hint,guard:RtcGuard,credentials:&Credentials,quic:bool)->ResultType<PreparedAdmission>{
    let wire=candidate_read(&mut candidate).await?;
    let body=candidate_parse(&wire,1,72)?;
    if body[..32]!=credentials.session {bail!("candidate owner mismatch");}
    let epoch=u64::from_be_bytes(body[32..40].try_into()?);
    let challenge:Hint=body[40..72].try_into()?;
    if epoch==0||challenge==[0;32] {bail!("invalid candidate reservation");}
    let reservation=Reservation{session:credentials.session,epoch,candidate_transcript:transcript,challenge};
    Ok(PreparedAdmission{candidate,guard,reservation,body:body.to_vec(),quic})
}
async fn commit_controller(prepared:PreparedAdmission,credentials:Credentials,identity:sign::SecretKey,bridge:BridgeHandle)->ResultType<()>{
    let PreparedAdmission{mut candidate,guard,reservation,body,quic}=prepared;
    candidate.send_raw(reservation.proof(&credentials,&identity)?).await?;
    let ack=candidate_read(&mut candidate).await?;
    if candidate_parse(&ack,2,72)?!=body {bail!("candidate admission ACK mismatch");}
    bridge.attach_transport(candidate,quic).await?;
    guard.release();
    Ok(())
}
async fn admit_controller(candidate:Stream,transcript:Hint,guard:RtcGuard,credentials:Credentials,identity:sign::SecretKey,bridge:BridgeHandle,quic:bool)->ResultType<()>{
    let prepared=prepare_controller(candidate,transcript,guard,&credentials,quic).await?;
    commit_controller(prepared,credentials,identity,bridge).await
}
#[cfg(feature="zzlink-quic-experimental")]
async fn first_reserved<T>(a:impl Future<Output=Option<T>>,b:impl Future<Output=Option<T>>)->Option<T>{
    tokio::pin!(a,b);
    // Do not select by local transport readiness or race two proof writes.
    // Returning the valid host reservation drops the losing future before
    // the caller is able to start commit_controller.
    tokio::select!{
        v=&mut a=>match v{Some(value)=>Some(value),None=>b.await},
        v=&mut b=>match v{Some(value)=>Some(value),None=>a.await},
    }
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
    #[cfg(feature="zzlink-quic-experimental")]
    controller_key:sign::PublicKey,
    #[cfg(feature="zzlink-quic-experimental")]
    quic_task:Option<tokio::task::JoinHandle<()>>,
    #[cfg(feature="zzlink-quic-experimental")]
    quic_sync:Option<mpsc::Sender<Vec<u8>>>,
    #[cfg(feature="zzlink-quic-experimental")]
    quic_seen:Vec<Hint>,
    #[cfg(feature="zzlink-quic-experimental")]
    quic_cycle:u64,
    #[cfg(feature="zzlink-quic-experimental")]
    quic_cycle_started:tokio::time::Instant,
    #[cfg(feature="zzlink-quic-experimental")]
    quic_matrix_prepare:Option<super::quic_candidate::MatrixPreparation>,
    #[cfg(feature="zzlink-quic-experimental")]
    quic_prepared:Vec<Hint>,
    #[cfg(feature="zzlink-ice-quic-experimental")]
    quic_ice_prepared:Vec<(Hint,bool)>,
    #[cfg(feature="zzlink-ice-quic-experimental")]
    quic_ice_active:Option<Hint>,
    #[cfg(feature="zzlink-ice-quic-experimental")]
    quic_ice_dispatched:Option<(Hint,Arc<IceDispatchFlag>)>,
    dispatcher:Option<tokio::task::JoinHandle<()>>,
    bridge:Option<BridgeHandle>,
}
impl HostOwner {
    #[cfg(feature="zzlink-quic-experimental")]
    pub(crate) fn appflow_context(&self)->Option<super::OwnerContext>{
        if !self.bridge.as_ref()?.owner_active(){return None;}
        super::OwnerContext::new(self.credentials.session,&self.credentials.secret).ok()
    }
    /// Caller must take every policy fact directly from the real, authorized
    /// Connection and not from the controller's hello.
    pub(crate) fn accept(hello:&[u8],opted_in:bool,authorized:bool,negotiated:bool,secured:bool,ordinary:bool,prohibited:bool)
        ->ResultType<(Self,Message)>{
        let key=sign::PublicKey::from_slice(parse(hello,HELLO,32)?).ok_or_else(||anyhow!("invalid owner public key"))?;
        if key.0==[0;32] {bail!("invalid owner public key");}
        let (lease,credentials)=OWNERS.register(AdmissionPolicy{
            opted_in,negotiated,authorized,secured,ordinary_remote:ordinary,relay:negotiated,prohibited,
        },key.clone())?;
        let welcome=frame(WELCOME,&[&credentials.session,&credentials.secret.0]);
        Ok((Self{lease:Arc::new(lease),credentials,#[cfg(feature="zzlink-quic-experimental")] controller_key:key,#[cfg(feature="zzlink-quic-experimental")] quic_task:None,#[cfg(feature="zzlink-quic-experimental")] quic_sync:None,#[cfg(feature="zzlink-quic-experimental")] quic_seen:Vec::new(),#[cfg(feature="zzlink-quic-experimental")] quic_cycle:0,#[cfg(feature="zzlink-quic-experimental")] quic_cycle_started:tokio::time::Instant::now(),#[cfg(feature="zzlink-quic-experimental")] quic_matrix_prepare:None,#[cfg(feature="zzlink-quic-experimental")] quic_prepared:Vec::new(),#[cfg(feature="zzlink-ice-quic-experimental")] quic_ice_prepared:Vec::new(),#[cfg(feature="zzlink-ice-quic-experimental")] quic_ice_active:None,#[cfg(feature="zzlink-ice-quic-experimental")] quic_ice_dispatched:None,dispatcher:None,bridge:None},welcome))
    }
    #[cfg(feature="zzlink-quic-experimental")]
    fn accept_retry_cycle(&mut self,data:&[u8])->ResultType<Message>{
        use super::quic_candidate as q;
            let bridge=self.bridge.as_ref().ok_or_else(||anyhow!("QUIC owner inactive"))?;
            if !bridge.owner_active(){bail!("QUIC owner inactive");}
            let creds=Credentials{session:self.credentials.session,secret:self.credentials.secret.clone()};
            let cycle=q::verify_cycle_request(&creds,&self.controller_key,data)?;
            // Duplicate ACK is idempotent; never reset the same generation twice.
            if cycle==self.quic_cycle{return Ok(quic_control(q::cycle_ack(&creds,cycle)?));}
            if self.quic_cycle.checked_add(1)!=Some(cycle)
                ||self.quic_cycle_started.elapsed()<Duration::from_secs(20)
                ||self.quic_task.as_ref().is_some_and(|t|!t.is_finished()){
                bail!("QUIC retry cycle not eligible");
            }
            // Do not reset credentials, registry, admission state or the live
            // relay. Retire only finished candidate bookkeeping. New offers
            // must be generation-bound, so clearing the bounded ledger cannot
            // permit replay of any old signed request/offer.
            self.quic_cycle=cycle;
            self.quic_cycle_started=tokio::time::Instant::now();
            self.quic_task=None;self.quic_sync=None;self.quic_seen.clear();
            self.quic_matrix_prepare=None;self.quic_prepared.clear();
            #[cfg(feature="zzlink-ice-quic-experimental")]
            {self.quic_ice_prepared.clear();self.quic_ice_active=None;self.quic_ice_dispatched=None;}
            log::info!("ZZLink QUIC: host retry cycle {} acknowledged",cycle);
            Ok(quic_control(q::cycle_ack(&creds,cycle)?))
    }
    #[cfg(feature="zzlink-quic-experimental")]
    pub(crate) fn try_quic_offer(&mut self,data:&[u8],allowed:bool,mut send:impl FnMut(Message)+Send+'static)->ResultType<()>{
        use super::quic_candidate as q;
        if !allowed||!q::host_enabled(){bail!("QUIC host disabled");}
        if q::is_cycle_request(data){
            send(self.accept_retry_cycle(data)?);
            return Ok(());
        }
        #[cfg(feature="zzlink-ice-quic-experimental")]
        if let Some((kind,attempt))=q::ice_control_kind(data){
            if !q::ice_scope(){return Ok(());}
            if kind==9{
                let creds=Credentials{session:self.credentials.session,secret:self.credentials.secret.clone()};
                q::ice_cancel_verify(&creds,attempt,data)?;
                if self.quic_ice_active==Some(attempt){
                    let worker=self.quic_task.take();
                    let dispatched=self.quic_ice_dispatched.take().filter(|(id,_)|*id==attempt).map(|(_,flag)|flag);
                    self.quic_sync=None;self.quic_ice_active=None;
                    if let Some(task)=worker{
                        if let (Some(dispatched),Some(bridge))=(dispatched,self.bridge.clone()){
                            // Optional v1 cancellation receipt. The old
                            // controller ignores the unknown response. Never
                            // ACK a guessed/stale cancellation or an
                            // uncertain candidate admission.
                            self.quic_task=Some(tokio::spawn(async move {
                                if retire_ice_worker(task,dispatched).await&&bridge.owner_active(){
                                    if let Ok(ack)=q::ice_cancel_ack(&creds,attempt){send(quic_control(ack));}
                                }
                            }));
                        } else {task.abort();}
                    }
                }
                return Ok(());
            }
            if matches!(kind,3|7){
                if self.quic_ice_active==Some(attempt){
                    if let Some(tx)=self.quic_sync.as_ref(){let _=tx.try_send(data.to_vec());}
                }
                return Ok(());
            }
            if !matches!(kind,1|5|10){return Ok(());}
            if !q::attempt_in_cycle(&self.credentials,self.quic_cycle,attempt){
                bail!("ICE QUIC stale retry generation");
            }
            let extended=kind==10 || (kind==5&&self.quic_ice_prepared.iter().any(|(id,e)|*id==attempt&&*e));
            if self.quic_task.as_ref().is_some_and(|t|!t.is_finished())||self.quic_seen.len()>=if extended{3}else{2}{
                bail!("ICE QUIC owner attempt limit or busy");
            }
            let bridge=self.bridge.clone().ok_or_else(||anyhow!("ICE QUIC owner inactive"))?;
            if !bridge.owner_active(){bail!("ICE QUIC owner inactive");}
            let creds=Credentials{session:self.credentials.session,secret:self.credentials.secret.clone()};
            if matches!(kind,1|10){
                let id=q::ice_request_attempt(&creds,&self.controller_key,data)?;
                if self.quic_seen.contains(&id)||self.quic_ice_prepared.iter().any(|(p,_)|*p==id){return Ok(());}
                if self.quic_ice_prepared.len()>=2{bail!("ICE QUIC capability budget");}
                self.quic_ice_prepared.push((id,extended));
                send(quic_control(q::ice_ack(&creds,id,extended)?));
                return Ok(());
            }
            let mut offer=q::ice_authorize_offer(&creds,&self.controller_key,data)?;
            if !self.quic_ice_prepared.iter().any(|(id,e)|*id==offer.attempt()&&*e==extended)||self.quic_seen.contains(&offer.attempt()){
                bail!("ICE QUIC offer without fresh capability");
            }
            offer.set_extended(extended);
            self.quic_seen.push(offer.attempt());
            let diag_round=self.quic_cycle.saturating_mul(16).saturating_add(self.quic_seen.len()as u64).min(1_000_000)as u32;
            {use crate::zzlink::session_diagnostics::{Protocol,Stage};bridge.trace_event(Protocol::Quic,Stage::Attempt,diag_round,None);}
            self.quic_ice_active=Some(offer.attempt());
            let dispatched=Arc::new(IceDispatchFlag::new(false));
            self.quic_ice_dispatched=Some((offer.attempt(),dispatched.clone()));
            let (tx,rx)=mpsc::channel(20);self.quic_sync=Some(tx);
            self.quic_task=Some(tokio::spawn(async move{
                let enabled=||bridge.owner_active()&&q::host_enabled();
                if timeout(Duration::from_secs(1),async{
                    while enabled(){if bridge.can_attach_candidate().await{return true;}tokio::time::sleep(Duration::from_millis(40)).await;}
                    false
                }).await.ok()!=Some(true){return;}
                let outcome=tokio::select!{
                    biased;
                    _=wait_until_revoked(&enabled)=>return,
                    _=async{
                        while bridge.owner_active(){
                            if matches!(bridge.quic_route_state().await,Some((crate::zzlink::virtual_stream::Route::Direct,_,_,_))){return;}
                            tokio::time::sleep(Duration::from_millis(200)).await;
                        }
                    }=>return,
                    result=timeout(Duration::from_secs(if offer.extended(){31}else{14}),q::ice_host_path(&creds,offer,|wire|{send(quic_control(wire));Ok(())},rx))=>result,
                };
                if let Ok(Ok(lane))=outcome{
                    if enabled(){
                        // Publish before the synchronous dispatch call: even
                        // if cancellation races this point, the retirement
                        // receipt is withheld for an uncertain reservation.
                        dispatched.store(true,IceOrdering::Release);
                        if dispatch_quic(creds.session,lane).is_ok(){
                            {use crate::zzlink::session_diagnostics::{Protocol,Stage};bridge.trace_event(Protocol::Quic,Stage::OwnerAdmission,diag_round,None);}
                            log::info!("ZZLink ICE-QUIC: candidate awaiting original owner admission");
                        }
                    }
                }else{{use crate::zzlink::session_diagnostics::{Protocol,Stage};bridge.trace_event(Protocol::Quic,if outcome.is_err(){Stage::Timeout}else{Stage::TransportFailed},diag_round,None);}log::info!("ZZLink ICE-QUIC: no verified direct route; relay retained");}
            }));
            return Ok(());
        }
        if q::is_host_control(data){
            if let Some(tx)=self.quic_sync.as_ref(){let _=tx.try_send(data.to_vec());}
            return Ok(());
        }
        if self.quic_task.as_ref().is_some_and(|t|!t.is_finished())||self.quic_seen.len()>=2{
            bail!("QUIC owner attempt limit or busy");
        }
        let bridge=self.bridge.clone().ok_or_else(||anyhow!("QUIC owner inactive"))?;
        if !bridge.owner_active(){bail!("QUIC owner inactive");}
        let creds=Credentials{session:self.credentials.session,secret:self.credentials.secret.clone()};
        if q::is_matrix_request(data){
            let attempt=q::matrix_request_attempt(&creds,&self.controller_key,data)?;
            if !q::attempt_in_cycle(&creds,self.quic_cycle,attempt){bail!("QUIC stale retry generation");}
            if self.quic_seen.contains(&attempt)||self.quic_prepared.contains(&attempt){return Ok(());}
            // Match the existing two-per-owner offer budget even if a peer
            // sends PREPARE but never follows with a signed offer.
            if self.quic_prepared.len()>=2{bail!("QUIC matrix prepare limit");}
            self.quic_prepared.push(attempt);
            self.quic_matrix_prepare=Some(q::MatrixPreparation::start(attempt));
            return Ok(());
        }
        let offer=q::authorize_offer(&creds,&self.controller_key,data)?;
        if !q::attempt_in_cycle(&creds,self.quic_cycle,offer.attempt()){bail!("QUIC stale retry generation");}
        let prepared=self.quic_matrix_prepare.take().filter(|p|p.matches(offer.attempt()));
        let matrix=prepared.is_some();
        if self.quic_seen.contains(&offer.attempt()){bail!("replayed QUIC owner attempt");}
        self.quic_seen.push(offer.attempt());
            let diag_round=self.quic_cycle.saturating_mul(16).saturating_add(self.quic_seen.len()as u64).min(1_000_000)as u32;
            {use crate::zzlink::session_diagnostics::{Protocol,Stage};bridge.trace_event(Protocol::Quic,Stage::Attempt,diag_round,None);}
        #[cfg(feature="zzlink-ice-quic-experimental")]
        {self.quic_ice_active=None;self.quic_ice_dispatched=None;}
        let (sync_tx,sync_rx)=mpsc::channel(2);self.quic_sync=Some(sync_tx);
        self.quic_task=Some(tokio::spawn(async move{
            let enabled=||bridge.owner_active()&&q::host_enabled();
            if timeout(Duration::from_secs(1),async{
                while enabled(){if bridge.can_attach_candidate().await{return true;}tokio::time::sleep(Duration::from_millis(40)).await;}
                false
            }).await.ok()!=Some(true){return;}
            let outcome=tokio::select!{
                biased;
                _=wait_until_revoked(&enabled)=>return,
                result=timeout(Duration::from_secs(14),q::host_path(&creds,offer,|wire|{send(quic_control(wire));Ok(())},sync_rx,matrix,prepared))=>result,
            };
            if let Ok(Ok(lane))=outcome {
                if enabled(){
                    if dispatch_quic(creds.session,lane).is_ok(){
                            {use crate::zzlink::session_diagnostics::{Protocol,Stage};bridge.trace_event(Protocol::Quic,Stage::OwnerAdmission,diag_round,None);}
                        log::info!("ZZLink QUIC: host verified transport; awaiting owner admission");
                    }
                }
            }else{{use crate::zzlink::session_diagnostics::{Protocol,Stage};bridge.trace_event(Protocol::Quic,if outcome.is_err(){Stage::Timeout}else{Stage::TransportFailed},diag_round,None);}log::info!("ZZLink QUIC: host candidate did not establish; relay retained");}
        }));
        Ok(())
    }
    pub(crate) fn start_dispatch(&mut self,bridge:BridgeHandle)->ResultType<()>{
        self.start_dispatch_checked(bridge,|quic|{
            #[cfg(feature="zzlink-quic-experimental")]
            if quic{return super::quic_candidate::host_enabled();}
            let _=quic;
            crate::zzlink::bootstrap::host_requested()
        })
    }
    fn start_dispatch_checked(&mut self,bridge:BridgeHandle,allowed:impl Fn(bool)->bool+Send+'static)->ResultType<()>{
        if self.dispatcher.is_some(){bail!("owner already serving candidate");}
        let (tx,mut rx)=mpsc::channel(1);
        REQUESTS.lock().map_err(|_|anyhow!("owner request unavailable"))?.insert(self.credentials.session,tx);
        let lease=self.lease.clone();
        bridge.authorize(self.credentials.session)?;self.bridge=Some(bridge.clone());
        self.dispatcher=Some(tokio::spawn(async move {
            let mut epoch=0u64;
            while let Some(candidate)=rx.recv().await {
                if !allowed(candidate.quic){log::info!("ZZLink migration: host policy revoked");continue;}
                if !bridge.can_attach_candidate().await{continue;}
                let quic=candidate.quic;
                log::info!("ZZLink migration: host received authenticated candidate");
                let Some(next)=epoch.checked_add(1)else{break;};
                epoch=next;
                {use crate::zzlink::session_diagnostics::{Protocol,Stage};bridge.trace_event(if quic{Protocol::Quic}else{Protocol::WebRtc},Stage::OwnerAdmission,epoch.min(u32::MAX as u64)as u32,None);}
                let outcome=timeout(Duration::from_secs(12),admit_host(candidate,&lease,&bridge,epoch)).await;
                lease.cancel(epoch);
                if matches!(outcome,Ok(Ok(()))){
                    {use crate::zzlink::session_diagnostics::{Protocol,Stage};bridge.trace_event(if quic{Protocol::Quic}else{Protocol::WebRtc},Stage::CandidateAttached,epoch.min(u32::MAX as u64)as u32,None);}
                    log::info!("ZZLink migration: host candidate attached");
                    if quic{continue;}else{break;}
                }
                {use crate::zzlink::session_diagnostics::{Protocol,Stage};bridge.trace_event(if quic{Protocol::Quic}else{Protocol::WebRtc},if outcome.is_err(){Stage::Timeout}else{Stage::OwnerAdmissionFailed},epoch.min(u32::MAX as u64)as u32,None);}
                log::info!("ZZLink migration: host admission timed out or failed");
            }
        }));
        Ok(())
    }
}
impl Drop for HostOwner{
    fn drop(&mut self){
        #[cfg(feature="zzlink-quic-experimental")]
        if let Some(task)=self.quic_task.take(){task.abort();}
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
    #[cfg(feature="zzlink-quic-experimental")]
    quic_answer:Option<mpsc::Sender<Vec<u8>>>,
    bridge:Option<BridgeHandle>,
}
impl ControllerOwner{
    #[cfg(feature="zzlink-quic-experimental")]
    pub(crate) fn appflow_context(&self)->Option<super::OwnerContext>{
        if !self.bridge.as_ref()?.owner_active(){return None;}
        let creds=self.credentials.as_ref()?;
        super::OwnerContext::new(creds.session,&creds.secret).ok()
    }
    pub(crate) fn begin()->(Self,Message){
        let (pk,identity)=sign::gen_keypair();
        (Self{identity,credentials:None,candidate:None,#[cfg(feature="zzlink-quic-experimental")] quic_answer:None,bridge:None},frame(HELLO,&[&pk.0]))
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
    #[cfg(feature="zzlink-quic-experimental")]
    pub(crate) fn receive_quic_answer(&mut self,data:&[u8])->bool{
        if !super::quic_candidate::is_control(data){return false;}
        if super::quic_candidate::is_controller_control(data) {
            // Exactly one outstanding response per owner; a legacy endpoint
            // ignores this domain and simply times out to RTC.
            if let Some(tx)=self.quic_answer.as_ref(){let _=tx.try_send(data.to_vec());}
        }
        true
    }
    pub(crate) fn start_candidate(&mut self,host:String,key:String,target:String,bridge:BridgeHandle,requested_ms:u64,
        #[allow(unused_variables)] outgoing:mpsc::UnboundedSender<crate::client::Data>)->ResultType<()>{
        if self.candidate.is_some(){bail!("candidate already started");}
        let creds=self.credentials.as_ref().ok_or_else(||anyhow!("owner credentials missing"))?;
        let creds=Credentials{session:creds.session,secret:creds.secret.clone()};
        let identity=self.identity.clone();
        #[cfg(feature="zzlink-ice-quic-experimental")]
        let direct_first=bridge.owner_active();
        bridge.authorize(creds.session)?;self.bridge=Some(bridge.clone());
        #[cfg(feature="zzlink-quic-experimental")]
        let quic_rx=if super::quic_candidate::controller_enabled(){
            let (tx,rx)=mpsc::channel(if cfg!(feature="zzlink-ice-quic-experimental"){20}else{2});self.quic_answer=Some(tx);Some(rx)
        }else{None};
        self.candidate=Some(tokio::spawn(async move {
            let hint=creds.session;
            // Experimental QUIC is attempted once after the existing
            // authenticated relay is already carrying data. Only pre-admission
            // failure allows existing RTC retries to run; do not race two
            // independent owner admissions.
            #[cfg(feature="zzlink-quic-experimental")]
            if let Some(mut rx)=quic_rx{
                use super::quic_candidate as q;
                let enabled=||bridge.owner_active()&&q::controller_enabled();
                #[cfg(feature="zzlink-ice-quic-experimental")]
                if direct_first && wait_quic_return_to_relay(&bridge,0,&enabled).await.is_none(){return;}
                let mut history=adaptive_strategy::CandidateHistory::default();
                // With both independent transports opted in, start the
                // existing RTC retry immediately, not after a QUIC timeout.
                // Host reservation is the shared arbitration barrier; one
                // winner submits a proof, the rest are cancelled pre-admission.
                if crate::zzlink::bootstrap::controller_available(){
                    let mut scheduler=adaptive_strategy::Strategy::new(hint,None,q::controller_round_limit(),adaptive_strategy::Race::ParallelRtc);
                    let mut retry_cycle=0u64;
                    loop {
                        let Some((_,prior_epoch,_,true))=bridge.quic_route_state().await else{return;};
                        let q_probe=async{
                          loop {
                            while let Some(permit)=next_adaptive_attempt(&mut scheduler,hint,&enabled).await{
                                if !matches!(bridge.quic_route_state().await,Some((_,_,_,true))){return None;}
                                let round=permit.round();
                                let attempt_epoch=scheduler.observed_epoch();
                                let preferred=history.first(retry_cycle,round,attempt_epoch.clone(),tokio::time::Instant::now());
                                {use crate::zzlink::session_diagnostics::{Protocol,Stage};bridge.trace_event(Protocol::Quic,Stage::Attempt,retry_cycle.saturating_mul(16).saturating_add(round as u64).min(1_000_000)as u32,None);}
                                log::info!("ZZLink QUIC: opted-in owner candidate cycle={} round={} (parallel)",retry_cycle,round);
                                let outcome=tokio::select!{
                                    biased;
                                    _=wait_until_revoked(&enabled)=>None,
                                    result=timeout(q::controller_round_timeout(round),q::controller_path_mode(&creds,&identity,
                                        |wire|outgoing.send(crate::client::Data::Message(quic_control(wire))).map_err(|_|anyhow!("QUIC owner closed")),&mut rx,round,retry_cycle,preferred))=>Some(result),
                                };
                                match outcome {
                                    Some(Ok(Ok((lane,mode,ipv6))))=>{
                                        {use crate::zzlink::session_diagnostics::{Protocol,Stage};bridge.trace_event(Protocol::Quic,Stage::Transport,retry_cycle.saturating_mul(16).saturating_add(round as u64).min(1_000_000)as u32,None);}
                                        if !enabled(){scheduler.complete(permit,adaptive_strategy::Outcome::Stop);return None;}
                                        let (candidate,transcript)=lane.parts();
                                        let guard=RtcGuard::for_stream(&candidate);
                                        // A candidate existed: do not retry an uncertain reservation.
                                        let prepared=prepare_controller(candidate,transcript,guard,&creds,true).await.ok();
                                        if prepared.is_none(){
                                            {use crate::zzlink::session_diagnostics::{Protocol,Stage};bridge.trace_event(Protocol::Quic,Stage::OwnerAdmissionFailed,retry_cycle.saturating_mul(16).saturating_add(round as u64).min(1_000_000)as u32,None);}
                                            scheduler.complete(permit,adaptive_strategy::Outcome::Stop);
                                        }
                                        return prepared.map(|p|(p,Some((permit,attempt_epoch,mode,ipv6))));
                                    }
                                    None=>{scheduler.complete(permit,adaptive_strategy::Outcome::Stop);return None;}
                                    failed=>{
                                        let error=match &failed{Some(Ok(Err(e)))=>Some(e),_=>None};
                                        {use crate::zzlink::session_diagnostics::{Protocol,Stage};let stage=if error.is_some_and(|e|e.is::<super::quic_network::NetworkChanged>()){Stage::NetworkChanged}else if error.is_none(){Stage::Timeout}else{Stage::Failed};bridge.trace_event(Protocol::Quic,stage,retry_cycle.saturating_mul(16).saturating_add(round as u64).min(1_000_000)as u32,None);}
                                        if !scheduler.complete(permit,adaptive_failure(error)){return None;}
                                        log::info!("ZZLink QUIC: pre-admission failed; parallel RTC retained");
                                    }
                                }
                            }
                            if !renew_retry_cycle(&mut scheduler,&mut retry_cycle,&creds,&identity,&outgoing,&mut rx,&bridge,&enabled,adaptive_strategy::Race::ParallelRtc).await{return None;}
                          }
                        };
                        let rtc_probe=async{
                            let (candidate,transcript,guard)=retry_pre_admission(
                                ||bridge.owner_active()&&crate::zzlink::bootstrap::controller_available(),
                                |duration|crate::rtc_signaling::connect_handover_controller(&host,&key,&target,hint,duration),
                                u16::from_be_bytes([hint[0],hint[1]]) as u64 % 5_001,requested_ms,Some(&bridge),
                            ).await?;
                            prepare_controller(candidate,transcript,guard,&creds,false).await.ok().map(|p|(p,None))
                        };
                        let Some((prepared,permit))=first_reserved(q_probe,rtc_probe).await else{return;};
                        let quic=prepared.quic;
                        if !bridge.owner_active()||if quic{!q::controller_enabled()}else{!crate::zzlink::bootstrap::controller_available()}{return;}
                        log::info!("ZZLink migration: coordinated transport race host reservation={}",if quic{"QUIC"}else{"WebRTC"});
                        let current=Credentials{session:creds.session,secret:creds.secret.clone()};
                        if !matches!(timeout(Duration::from_secs(12),commit_controller(prepared,current,identity.clone(),bridge.clone())).await,Ok(Ok(()))){
                            log::info!("ZZLink migration: chosen transport admission failed; relay retained");return;
                        }
                        let Some((permit,attempt_epoch,mode,ipv6))=permit else{return;};
                        let Some(dwell)=wait_quic_return_to_relay(&bridge,prior_epoch,&enabled).await else{return;};
                        history.note_confirmed(attempt_epoch,capture_adaptive_epoch().await,mode,ipv6,dwell,tokio::time::Instant::now());
                        if !scheduler.complete(permit,adaptive_strategy::Outcome::CoordinatedRelayRecovery){return;}
                        if enabled(){
                            let delay=Duration::from_secs(3);
                            tokio::select!{biased;
                                _=wait_until_revoked(&enabled)=>return,
                                _=tokio::time::sleep(delay)=>{}
                            }
                            scheduler.elapsed(delay);
                            continue;
                        }
                        break;
                    }
                }else{
                    let mut scheduler=adaptive_strategy::Strategy::new(hint,None,q::controller_round_limit(),adaptive_strategy::Race::Independent);
                    let mut retry_cycle=0u64;
                    loop {
                    while let Some(permit)=next_adaptive_attempt(&mut scheduler,hint,&enabled).await {
                        let round=permit.round();
                        let attempt_epoch=scheduler.observed_epoch();
                        let preferred=history.first(retry_cycle,round,attempt_epoch.clone(),tokio::time::Instant::now());
                        {use crate::zzlink::session_diagnostics::{Protocol,Stage};bridge.trace_event(Protocol::Quic,Stage::Attempt,retry_cycle.saturating_mul(16).saturating_add(round as u64).min(1_000_000)as u32,None);}
                        let Some((_,prior_epoch,_,true))=bridge.quic_route_state().await else{break;};
                        log::info!("ZZLink QUIC: opted-in owner candidate cycle={} round={}",retry_cycle,round);
                        let outcome=tokio::select!{
                            biased;
                            _=wait_until_revoked(&enabled)=>None,
                            result=timeout(q::controller_round_timeout(round),q::controller_path_mode(&creds,&identity,
                                |wire|outgoing.send(crate::client::Data::Message(quic_control(wire))).map_err(|_|anyhow!("QUIC owner closed")),&mut rx,round,retry_cycle,preferred))=>Some(result),
                        };
                        match outcome {
                            Some(Ok(Ok((lane,mode,ipv6))))=>{
                                        {use crate::zzlink::session_diagnostics::{Protocol,Stage};bridge.trace_event(Protocol::Quic,Stage::Transport,retry_cycle.saturating_mul(16).saturating_add(round as u64).min(1_000_000)as u32,None);}
                                if !enabled(){break;}
                                let (candidate,transcript)=lane.parts();
                                let guard=RtcGuard::for_stream(&candidate);
                                let current=Credentials{session:creds.session,secret:creds.secret.clone()};
                                log::info!("ZZLink QUIC: authenticated transport; beginning owner admission");
                                let diag_round=retry_cycle.saturating_mul(16).saturating_add(round as u64).min(1_000_000)as u32;
                                {use crate::zzlink::session_diagnostics::{Protocol,Stage};bridge.trace_event(Protocol::Quic,Stage::OwnerAdmission,diag_round,None);}
                                match timeout(Duration::from_secs(12),admit_controller(candidate,transcript,guard,current,identity.clone(),bridge.clone(),true)).await{
                                    Ok(Ok(()))=>{{use crate::zzlink::session_diagnostics::{Protocol,Stage};bridge.trace_event(Protocol::Quic,Stage::CandidateAttached,diag_round,None);}log::info!("ZZLink QUIC: candidate attached; awaiting coordinated cutover");}
                                    failed=>{{use crate::zzlink::session_diagnostics::{Protocol,Stage};bridge.trace_event(Protocol::Quic,if failed.is_err(){Stage::Timeout}else{Stage::OwnerAdmissionFailed},diag_round,None);}log::info!("ZZLink QUIC: owner admission failed; relay retained");return;}
                                }
                                // Never create two candidates while a direct route is active or transitioning.
                                let Some(dwell)=wait_quic_return_to_relay(&bridge,prior_epoch,&enabled).await else{return;};
                                history.note_confirmed(attempt_epoch,capture_adaptive_epoch().await,mode,ipv6,dwell,tokio::time::Instant::now());
                                if !scheduler.complete_recovery(permit,dwell){return;}
                                log::info!("ZZLink QUIC: confirmed relay recovery; fresh socket reprobe scheduled");
                            }
                            None=>{scheduler.complete(permit,adaptive_strategy::Outcome::Stop);break;},
                            failed=>{
                                let error=match &failed{Some(Ok(Err(e)))=>Some(e),_=>None};
                                        {use crate::zzlink::session_diagnostics::{Protocol,Stage};let stage=if error.is_some_and(|e|e.is::<super::quic_network::NetworkChanged>()){Stage::NetworkChanged}else if error.is_none(){Stage::Timeout}else{Stage::Failed};bridge.trace_event(Protocol::Quic,stage,retry_cycle.saturating_mul(16).saturating_add(round as u64).min(1_000_000)as u32,None);}
                                let failure=if q::controller_round_limit()==3 && error.is_some_and(|e|e.is::<q::EmptyMatrix>()){
                                    adaptive_strategy::Outcome::EmptyMatrix
                                }else{adaptive_failure(error)};
                                let network_changed=matches!(&failure,adaptive_strategy::Outcome::NetworkChanged(_));
                                if !scheduler.complete(permit,failure){return;}
                                if network_changed&&round==1&&enabled(){
                                    log::info!("ZZLink QUIC: network epoch changed before admission; scheduling fresh candidate");
                                    continue;
                                }
                                log::info!("ZZLink QUIC: pre-admission failed; relay retained");
                                if enabled(){continue;}
                                break;
                            }
                        }
                    }
                    if !renew_retry_cycle(&mut scheduler,&mut retry_cycle,&creds,&identity,&outgoing,&mut rx,&bridge,&enabled,adaptive_strategy::Race::Independent).await{break;}
                    }
                }
            }
            let result=retry_pre_admission(
                ||bridge.owner_active() && crate::zzlink::bootstrap::controller_available(),
                |duration|crate::rtc_signaling::connect_handover_controller(&host,&key,&target,hint,duration),
                u16::from_be_bytes([hint[0],hint[1]]) as u64 % 5_001,requested_ms,Some(&bridge),
            ).await;
            if let Some((candidate,transcript,guard))=result{
                log::info!("ZZLink migration: direct candidate authenticated; beginning owner admission");
                {use crate::zzlink::session_diagnostics::{Protocol,Stage};bridge.trace_event(Protocol::WebRtc,Stage::OwnerAdmission,0,None);}
                match timeout(Duration::from_secs(12),admit_controller(candidate,transcript,guard,creds,identity,bridge.clone(),false)).await{
                    Ok(Ok(()))=>{{use crate::zzlink::session_diagnostics::{Protocol,Stage};bridge.trace_event(Protocol::WebRtc,Stage::CandidateAttached,0,None);}log::info!("ZZLink migration: candidate attached; awaiting coordinated cutover");}
                    failed=>{{use crate::zzlink::session_diagnostics::{Protocol,Stage};bridge.trace_event(Protocol::WebRtc,if failed.is_err(){Stage::Timeout}else{Stage::OwnerAdmissionFailed},0,None);}log::info!("ZZLink migration: owner admission or attach failed; no unsafe retry");}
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

    #[cfg(feature="zzlink-quic-experimental")]
    #[tokio::test(start_paused=true)]
    async fn stable_direct_return_accelerates_only_the_next_verified_independent_cycle(){
        use adaptive_strategy::{CancellationMeasurement,Outcome,Race,Strategy};
        let owner=[1;32];
        for (race,dwell,verified,fast) in [
            (Race::Independent,120,true,true), (Race::Independent,9,true,false),
            (Race::Independent,120,false,false), (Race::ParallelRtc,120,true,false),
        ]{
            let mut scheduler=Strategy::<u8>::new(owner,None,3,race);
            let first=scheduler.begin(owner).unwrap();
            tokio::time::advance(Duration::from_secs(120)).await;
            assert!(scheduler.complete_recovery(first,Duration::from_secs(dwell)));
            let second=scheduler.begin(owner).unwrap();
            if race==Race::Independent {
                assert!(scheduler.complete(second,Outcome::EmptyMatrix));
                assert_eq!(scheduler.pending_delay(owner),Some(Duration::from_secs(1)));
            }else{
                assert!(scheduler.complete(second,Outcome::PreAdmissionFailed(Default::default())));
            }
            let last=scheduler.begin(owner).unwrap();
            assert!(scheduler.complete(last,Outcome::PreAdmissionFailed(
                CancellationMeasurement{waited:Duration::from_millis(35),verified})));
            let delay=scheduler.rollover_delay(2,owner,0);
            if fast {
                assert!((Duration::from_secs(7)..=Duration::from_secs(9)).contains(&delay));
            } else {
                assert!(delay>=Duration::from_secs(60));
            }
            assert!(scheduler.rollover_delay(2,owner,1)>=Duration::from_secs(60));
        }
    }

    #[cfg(feature="zzlink-quic-experimental")]
    #[tokio::test(start_paused=true)]
    async fn changed_epoch_pays_one_guard_not_two_and_does_not_refill_budget(){
        let owner=[1;32];
        let mut scheduler=adaptive_strategy::Strategy::new(owner,Some(1u8),2,adaptive_strategy::Race::Independent);
        let first=scheduler.begin(owner).unwrap();
        assert!(scheduler.complete(first,adaptive_strategy::Outcome::PreAdmissionFailed(
            adaptive_strategy::CancellationMeasurement::default())));
        let mut snapshots=[Some(1),Some(2),Some(2),Some(2)].into_iter();
        let start=Instant::now();
        let next=next_adaptive_attempt_with_epoch(&mut scheduler,owner,&||true,
            ||std::future::ready(snapshots.next().unwrap())).await.unwrap();
        // Original retry wait (3s) + one new epoch guard (5s), not 13s.
        assert_eq!(start.elapsed(),Duration::from_secs(8));
        assert_eq!(next.round(),2);
        assert!(scheduler.complete(next,adaptive_strategy::Outcome::PreAdmissionFailed(
            adaptive_strategy::CancellationMeasurement::default())));
        assert!(scheduler.exhausted());
    }

    #[cfg(feature="zzlink-ice-quic-experimental")]
    #[tokio::test]
    async fn cancellation_receipt_waits_for_worker_retirement_and_rejects_dispatch(){
        struct Dropped(Arc<IceDispatchFlag>);
        impl Drop for Dropped{fn drop(&mut self){self.0.store(true,IceOrdering::Release);}}
        let dropped=Arc::new(IceDispatchFlag::new(false));
        let mark=dropped.clone();
        let (tx,rx)=tokio::sync::oneshot::channel();
        let task=tokio::spawn(async move{
            let _guard=Dropped(mark);
            let _=tx.send(());
            std::future::pending::<()>().await;
        });
        rx.await.unwrap();
        assert!(retire_ice_worker(task,Arc::new(IceDispatchFlag::new(false))).await);
        assert!(dropped.load(IceOrdering::Acquire));
        let task=tokio::spawn(async{});
        assert!(!retire_ice_worker(task,Arc::new(IceDispatchFlag::new(true))).await);
    }

    #[cfg(feature="zzlink-quic-experimental")]
    #[tokio::test(start_paused=true)]
    async fn host_reservation_race_does_not_wait_for_slow_failed_quic(){
        let started=Instant::now();
        let chosen=first_reserved(async{tokio::time::sleep(Duration::from_secs(16)).await;None},
            async{tokio::time::sleep(Duration::from_millis(210)).await;Some("RTC")}).await;
        assert_eq!(chosen,Some("RTC"));
        assert_eq!(started.elapsed(),Duration::from_millis(210));
        let chosen=first_reserved(async{tokio::time::sleep(Duration::from_millis(20)).await;None},
            async{tokio::time::sleep(Duration::from_millis(90)).await;Some("second valid")}).await;
        assert_eq!(chosen,Some("second valid"));
    }
    #[cfg(feature="zzlink-quic-experimental")]
    #[tokio::test(start_paused=true)]
    async fn persistent_quic_controller_and_host_rollover_after_three_failed_probes(){
        use super::super::quic_candidate as q;
        hbb_common::sodiumoxide::init().unwrap();
        let (mut controller,hello)=ControllerOwner::begin();
        let (mut host,welcome)=HostOwner::accept(hello.misc().zzlink_owner_control(),true,true,true,true,true,false).unwrap();
        controller.welcome(welcome.misc().zzlink_owner_control()).unwrap();
        let creds=controller.credentials.as_ref().unwrap();
        let bridge=super::super::virtual_stream::fixture_retry_bridge(creds.session);
        host.bridge=Some(bridge.clone());
        let mut sched=adaptive_strategy::Strategy::new(creds.session,None,3,adaptive_strategy::Race::ParallelRtc);
        let (out,mut incoming)=mpsc::unbounded_channel();
        let (answers,mut rx)=mpsc::channel(20);
        let mut cycle=0u64;
        let initial=tokio::time::Instant::now();
        let host_task=tokio::spawn(async move{
            let mut prev=0;
            while let Some(crate::client::Data::Message(m))=incoming.recv().await{
                let data=m.misc().zzlink_owner_control();
                let before=host.quic_cycle;
                let ack=host.accept_retry_cycle(data).unwrap();
                assert_eq!(host.quic_cycle,before+1);
                assert_eq!(host.quic_cycle,prev+1);
                // Duplicated signed request cannot grant a second budget.
                let marker=q::cycle_attempt(&host.credentials,host.quic_cycle);
                host.quic_seen.push(marker);
                let dup=host.accept_retry_cycle(data).unwrap();
                assert_eq!(host.quic_seen,vec![marker]);
                assert_eq!(ack.misc().zzlink_owner_control(),dup.misc().zzlink_owner_control());
                assert_eq!(host.quic_prepared.len(),0);
                prev=host.quic_cycle;
                answers.send(ack.misc().zzlink_owner_control().to_vec()).await.unwrap();
                if prev==4{return host;}
            }
            panic!("persistent cycle stopped early")
        });
        for n in 1..=4{
            for round in 1..=3{
                let p=sched.begin(creds.session).unwrap();
                assert_eq!(p.round(),round);
                assert!(sched.complete(p,adaptive_strategy::Outcome::PreAdmissionFailed(Default::default())));
            }
            assert!(renew_retry_cycle(&mut sched,&mut cycle,creds,&controller.identity,&out,&mut rx,&bridge,&||bridge.owner_active(),adaptive_strategy::Race::ParallelRtc).await);
            assert_eq!(cycle,n);
        }
        let host=host_task.await.unwrap();
        assert_eq!(host.quic_cycle,4);
        assert!(initial.elapsed()>=Duration::from_secs(180));
        bridge.revoke();
        assert!(!bridge.owner_active());
    }
    #[cfg(feature="zzlink-quic-experimental")]
    #[tokio::test(start_paused=true)]
    async fn accelerated_first_cycle_requires_auth_retirement_and_real_host_ack(){
        hbb_common::sodiumoxide::init().unwrap();
        let (mut controller,hello)=ControllerOwner::begin();
        let (mut host,welcome)=HostOwner::accept(hello.misc().zzlink_owner_control(),true,true,true,true,true,false).unwrap();
        controller.welcome(welcome.misc().zzlink_owner_control()).unwrap();
        let creds=controller.credentials.as_ref().unwrap();
        let bridge=super::super::virtual_stream::fixture_retry_bridge(creds.session);
        host.bridge=Some(bridge.clone());
        let mut sched=adaptive_strategy::Strategy::<super::super::quic_network::NetworkEpoch>::new(
            creds.session,None,3,adaptive_strategy::Race::Independent);
        let (out,mut incoming)=mpsc::unbounded_channel();
        let (answers,mut rx)=mpsc::channel(20);
        let mut cycle=0u64;
        let task=tokio::spawn(async move{
            for expected in 1..=2 {
                let Some(crate::client::Data::Message(m))=incoming.recv().await else{panic!("cycle request missing");};
                let ack=host.accept_retry_cycle(m.misc().zzlink_owner_control()).unwrap();
                assert_eq!(host.quic_cycle,expected);
                answers.send(ack.misc().zzlink_owner_control().to_vec()).await.unwrap();
            }
        });
        for _ in 0..3{
            let permit=sched.begin(creds.session).unwrap();
            assert!(sched.complete(permit,adaptive_strategy::Outcome::PreAdmissionFailed(
                adaptive_strategy::CancellationMeasurement{waited:Duration::from_millis(34),verified:true})));
        }
        tokio::time::advance(Duration::from_secs(42)).await;
        let start=tokio::time::Instant::now();
        assert!(renew_retry_cycle(&mut sched,&mut cycle,creds,&controller.identity,&out,&mut rx,&bridge,&||bridge.owner_active(),adaptive_strategy::Race::Independent).await);
        assert_eq!(cycle,1);
        assert!(start.elapsed()>=Duration::from_secs(7)&&start.elapsed()<=Duration::from_secs(9));
        for _ in 0..3{
            let permit=sched.begin(creds.session).unwrap();
            assert!(sched.complete(permit,adaptive_strategy::Outcome::PreAdmissionFailed(
                adaptive_strategy::CancellationMeasurement{waited:Duration::from_millis(34),verified:true})));
        }
        let start=tokio::time::Instant::now();
        assert!(renew_retry_cycle(&mut sched,&mut cycle,creds,&controller.identity,&out,&mut rx,&bridge,&||bridge.owner_active(),adaptive_strategy::Race::Independent).await);
        assert_eq!(cycle,2);assert!(start.elapsed()>=Duration::from_secs(40));
        task.await.unwrap();
        bridge.revoke();
    }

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
        },0,10_000,None).await;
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
        },0,10_000,None).await;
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
        },5_000,10_000,None).await;
        assert_eq!(result,Some(11));
        assert_eq!(start.elapsed(),Duration::from_secs(407));
    }

    #[tokio::test(start_paused=true)]
    async fn owner_revocation_stops_retry_and_discards_unadmitted_candidate(){
        let attempts=AtomicUsize::new(0);
        let result=retry_pre_admission(||attempts.load(Ordering::SeqCst)==0,|_|{
            attempts.fetch_add(1,Ordering::SeqCst);
            async{Ok(42)}
        },0,10_000,None).await;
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
                },0,10_000,None).await;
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
        },0,10_000,None).await;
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
    host.start_dispatch_checked(b_bridge,|_|true)?;
    b.send(&welcome).await?;
    let welcome=Message::parse_from_bytes(&candidate_read(a).await?)?;
    controller.welcome(welcome.misc().zzlink_owner_control())?;
    let hint=controller.credentials.as_ref().ok_or_else(||anyhow!("missing fixture credentials"))?.session;
    a_bridge.authorize(hint)?;controller.bridge=Some(a_bridge);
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
    admit_controller(left,left_transcript,left_guard,creds,identity,a_bridge,false).await?;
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

#[cfg(all(test,feature="zzlink-quic-experimental"))]
pub(in crate::zzlink) async fn fixture_appflow_attach(
    controller:&ControllerOwner,left:Stream,right:Stream,left_transcript:Hint,right_transcript:Hint,
)->ResultType<()>{
    if !left.is_secured()||!right.is_secured()||left_transcript!=right_transcript||left_transcript==[0;32]{
        bail!("v4 fixture channel binding mismatch");
    }
    let creds=controller.credentials.as_ref().ok_or_else(||anyhow!("missing v4 owner"))?;
    let hint=creds.session;
    let slot=REQUESTS.lock().map_err(|_|anyhow!("owner request unavailable"))?
        .get(&hint).cloned().ok_or_else(||anyhow!("no live v4 candidate owner"))?;
    let right_guard=RtcGuard::for_stream(&right);
    slot.try_send(Candidate{stream:right,transcript:right_transcript,guard:right_guard,quic:true})
        .map_err(|_|anyhow!("owner request busy"))?;
    let left_guard=RtcGuard::for_stream(&left);
    let bridge=controller.bridge.clone().ok_or_else(||anyhow!("missing v4 owner bridge"))?;
    admit_controller(left,left_transcript,left_guard,Credentials{session:hint,secret:creds.secret.clone()},
        controller.identity.clone(),bridge,true).await
}
// Only the independently verified QUIC type may enter this experimental
// test entry. The legacy RTC dispatcher keeps its existing strict check.
#[cfg(all(test,feature="zzlink-quic-experimental"))]
pub(crate) async fn fixture_quic_attach(
    controller:&ControllerOwner,host:&HostOwner,a:&mut Stream,b:&mut Stream,corrupt:bool,
)->ResultType<()>{
    fixture_quic_attach_mode(controller,host,a,b,corrupt,false,false).await
}
#[cfg(all(test,feature="zzlink-quic-experimental"))]
pub(crate) async fn fixture_quic_attach_mode(
    controller:&ControllerOwner,host:&HostOwner,a:&mut Stream,b:&mut Stream,corrupt:bool,
    controller_matrix:bool,host_matrix:bool,
)->ResultType<()>{
    let creds=controller.credentials.as_ref().ok_or_else(||anyhow!("missing QUIC owner"))?;
    let (left,right)=if !controller_matrix&&!host_matrix{
        super::quic_candidate::fixture_exchange(a,b,creds,&host.credentials,&controller.identity,&host.controller_key,corrupt).await?
    }else{
        super::quic_candidate::fixture_exchange_mode(a,b,creds,&host.credentials,&controller.identity,&host.controller_key,corrupt,controller_matrix,host_matrix).await?
    };
    let (left,left_transcript)=left.parts();
    let (right,right_transcript)=right.parts();
    if !left.is_secured()||!right.is_secured()||left_transcript!=right_transcript||left_transcript==[0;32]{
        bail!("QUIC channel binding mismatch");
    }
    let hint=creds.session;
    let slot=REQUESTS.lock().map_err(|_|anyhow!("owner request unavailable"))?
        .get(&hint).cloned().ok_or_else(||anyhow!("no live QUIC candidate owner"))?;
    let right_guard=RtcGuard::for_stream(&right);
    slot.try_send(Candidate{stream:right,transcript:right_transcript,guard:right_guard,quic:true})
        .map_err(|_|anyhow!("owner request busy"))?;
    let left_guard=RtcGuard::for_stream(&left);
    let bridge=controller.bridge.clone().ok_or_else(||anyhow!("missing QUIC owner bridge"))?;
    admit_controller(left,left_transcript,left_guard,Credentials{session:hint,secret:creds.secret.clone()},
        controller.identity.clone(),bridge,true).await
}

#[cfg(all(test,feature="zzlink-quic-experimental"))]
pub(crate) async fn fixture_ice_quic_attach(
    controller:&ControllerOwner,host:&HostOwner,a:&mut Stream,b:&mut Stream,corrupt:bool,
    v6:bool,
)->ResultType<()>{
    let creds=controller.credentials.as_ref().ok_or_else(||anyhow!("missing QUIC owner"))?;
    let (left,right)=super::quic_candidate::fixture_owner_ice_exchange(a,b,creds,&host.credentials,&controller.identity,&host.controller_key,v6,corrupt).await?;
    let (left,left_transcript)=left.parts();
    let (right,right_transcript)=right.parts();
    if !left.is_secured()||!right.is_secured()||left_transcript!=right_transcript||left_transcript==[0;32]{
        bail!("QUIC channel binding mismatch");
    }
    let hint=creds.session;
    let slot=REQUESTS.lock().map_err(|_|anyhow!("owner request unavailable"))?
        .get(&hint).cloned().ok_or_else(||anyhow!("no live QUIC candidate owner"))?;
    let right_guard=RtcGuard::for_stream(&right);
    slot.try_send(Candidate{stream:right,transcript:right_transcript,guard:right_guard,quic:true})
        .map_err(|_|anyhow!("owner request busy"))?;
    let left_guard=RtcGuard::for_stream(&left);
    let bridge=controller.bridge.clone().ok_or_else(||anyhow!("missing QUIC owner bridge"))?;
    admit_controller(left,left_transcript,left_guard,Credentials{session:hint,secret:creds.secret.clone()},
        controller.identity.clone(),bridge,true).await
}

#[cfg(all(test,feature="zzlink-quic-experimental"))]
pub(crate) async fn fixture_race_attach(controller:&ControllerOwner,host:&HostOwner,a:&mut Stream,b:&mut Stream)->ResultType<()>{
    let creds=controller.credentials.as_ref().ok_or_else(||anyhow!("missing race owner"))?;
    let (left0,right0)=super::quic_candidate::fixture_exchange_mode(a,b,creds,&host.credentials,&controller.identity,&host.controller_key,false,true,true).await.map_err(|e|anyhow!("race fixture lane0 exchange failed: {e}"))?;
    let (left1,right1)=super::quic_candidate::fixture_exchange_mode(a,b,creds,&host.credentials,&controller.identity,&host.controller_key,false,true,true).await.map_err(|e|anyhow!("race fixture lane1 exchange failed: {e}"))?;
    let (l0,t0)=left0.parts();let (r0,q0)=right0.parts();let (l1,t1)=left1.parts();let (r1,q1)=right1.parts();
    assert_eq!(t0,q0);assert_eq!(t1,q1);assert_ne!(t0,t1);
    let slot=REQUESTS.lock().map_err(|_|anyhow!("owner requests unavailable"))?.get(&creds.session).cloned().ok_or_else(||anyhow!("no race owner"))?;
    let g0=RtcGuard::for_stream(&r0);let g1=RtcGuard::for_stream(&r1);
    // Host is explicitly presented transport 0 first. On the controller
    // transport 1 becomes locally ready first; it is NOT the admission winner.
    slot.send(Candidate{stream:r0,transcript:q0,guard:g0,quic:true}).await?;
    slot.send(Candidate{stream:r1,transcript:q1,guard:g1,quic:true}).await?;
    let a0=async{tokio::time::sleep(Duration::from_millis(70)).await;let guard=RtcGuard::for_stream(&l0);prepare_controller(l0,t0,guard,creds,true).await.ok()};
    let a1=async{let guard=RtcGuard::for_stream(&l1);prepare_controller(l1,t1,guard,creds,true).await.ok()};
    let winner=first_reserved(a0,a1).await.ok_or_else(||anyhow!("no valid host reservation"))?;
    assert_eq!(winner.reservation.candidate_transcript,t0);
    let bridge=controller.bridge.clone().ok_or_else(||anyhow!("missing race bridge"))?;
    commit_controller(winner,Credentials{session:creds.session,secret:creds.secret.clone()},controller.identity.clone(),bridge).await.map_err(|e|anyhow!("race selected owner admission failed: {e}"))
}

#[cfg(all(test,feature="zzlink-quic-experimental"))]
async fn local_authenticated_rtc_pair(creds:&Credentials)->ResultType<(Stream,Stream,Hint)>{
    use hbb_common::{protobuf::Message as _,sodiumoxide::base64::{encode,Variant},webrtc::WebRTCStream};
    // Host-only mode: no external STUN/TURN or rendezvous. Real local ICE,
    // DTLS data channel and identity handshake with ephemeral test keys.
    let namespace:Hint=hbb_common::sodiumoxide::randombytes::randombytes(32).try_into().unwrap();
    let mut a=WebRTCStream::new_authenticated("",&namespace,10_000,true).await?;
    let mut b=WebRTCStream::new_authenticated(a.local_endpoint(),&namespace,10_000,true).await?;
    a.set_remote_endpoint(b.local_endpoint()).await?;
    let (mut ar,mut br)=(a.take_local_ice_rx().ok_or_else(||anyhow!("missing local ICE"))?,b.take_local_ice_rx().ok_or_else(||anyhow!("missing peer ICE"))?);
    let (aa,bb)=(a.clone(),b.clone());
    let forward_a=tokio::spawn(async move{while let Some(c)=ar.recv().await{let _=bb.add_remote_ice_candidate(&c).await;}});
    let forward_b=tokio::spawn(async move{while let Some(c)=br.recv().await{let _=aa.add_remote_ice_candidate(&c).await;}});
    let result=tokio::try_join!(a.wait_connected(10_000),b.wait_connected(10_000));
    forward_a.abort();forward_b.abort();result?;
    if a.is_relayed().await!=Some(false)||b.is_relayed().await!=Some(false){bail!("local RTC pair not direct");}
    let (mut a,mut b)=(Stream::WebRTC(a),Stream::WebRTC(b));
    let (root_pk,root_sk)=sign::gen_keypair();let(peer_pk,peer_sk)=sign::gen_keypair();
    let id="fixture-control".to_owned();
    let signed=hbb_common::rendezvous_proto::IdPk{id:id.clone(),pk:peer_pk.0.to_vec().into(),..Default::default()}.write_to_bytes()?;
    let pin=encode(&root_pk.0,Variant::Original);
    let (client,server)=tokio::join!(
        crate::client::Client::secure_connection(&id,sign::sign(&signed,&root_sk),&pin,&mut a),
        crate::server::identity_handshake_with_identity(&mut b,true,id.clone(),peer_sk.0.to_vec(),peer_pk.0.to_vec()));
    client?;server?;
    if !a.is_secured()||!b.is_secured(){bail!("local RTC peer identity unverified");}
    // Synthetic fixture transcript only (the production signed signaling
    // transcript is tested separately, not substituted by this value).
    let mut fixture_transcript=namespace.to_vec();fixture_transcript.extend(creds.session);
    Ok((a,b,mac::authenticate(&fixture_transcript,&creds.secret).0))
}
#[cfg(all(test,feature="zzlink-quic-experimental"))]
pub(crate) async fn fixture_mixed_real_race(controller:&ControllerOwner,host:&HostOwner,a:&mut Stream,b:&mut Stream,expect_quic:bool)->ResultType<()>{
    let creds=controller.credentials.as_ref().ok_or_else(||anyhow!("missing mixed race owner"))?;
    let ((left,right),(rtc_l,rtc_r,rtc_t))=tokio::try_join!(
        super::quic_candidate::fixture_exchange_mode(a,b,creds,&host.credentials,&controller.identity,&host.controller_key,false,true,true),
        local_authenticated_rtc_pair(creds))?;
    let (ql,qt)=left.parts();let(qr,qrt)=right.parts();assert_eq!(qt,qrt);
    let slot=REQUESTS.lock().map_err(|_|anyhow!("owner requests unavailable"))?.get(&creds.session).cloned().ok_or_else(||anyhow!("no mixed race owner"))?;
    let q_guard=RtcGuard::for_stream(&qr);let rtc_guard=RtcGuard::for_stream(&rtc_r);
    let q=Candidate{stream:qr,transcript:qt,guard:q_guard,quic:true};
    let rtc=Candidate{stream:rtc_r,transcript:rtc_t,guard:rtc_guard,quic:false};
    let (first,second)=if expect_quic{(q,rtc)}else{(rtc,q)};
    slot.send(first).await?;slot.send(second).await?;
    let q_prepare=async{if expect_quic{tokio::time::sleep(Duration::from_millis(70)).await;}let g=RtcGuard::for_stream(&ql);prepare_controller(ql,qt,g,creds,true).await.ok()};
    let rtc_prepare=async{if !expect_quic{tokio::time::sleep(Duration::from_millis(70)).await;}let g=RtcGuard::for_stream(&rtc_l);prepare_controller(rtc_l,rtc_t,g,creds,false).await.ok()};
    let winner=first_reserved(q_prepare,rtc_prepare).await.ok_or_else(||anyhow!("mixed reservation missing"))?;
    assert_eq!(winner.quic,expect_quic);
    assert_eq!(winner.reservation.candidate_transcript,if expect_quic{qt}else{rtc_t});
    let bridge=controller.bridge.clone().ok_or_else(||anyhow!("missing mixed bridge"))?;
    commit_controller(winner,Credentials{session:creds.session,secret:creds.secret.clone()},controller.identity.clone(),bridge).await
}
#[cfg(feature="zzlink-quic-experimental")]
fn quic_control(wire:Vec<u8>)->Message{
    let mut misc=Misc::new();misc.set_zzlink_owner_control(wire.into());
    let mut message=Message::new();message.set_misc(misc);message
}
#[cfg(feature="zzlink-quic-experimental")]
fn dispatch_quic(hint:Hint,lane:super::quic_candidate::VerifiedLane)->ResultType<()>{
    let (stream,transcript)=lane.parts();
    if !stream.is_secured()||transcript==[0;32]{bail!("unverified QUIC route");}
    let slot=REQUESTS.lock().map_err(|_|anyhow!("owner request unavailable"))?.get(&hint).cloned()
        .ok_or_else(||anyhow!("no live QUIC owner"))?;
    let guard=RtcGuard::for_stream(&stream);
    slot.try_send(Candidate{stream,transcript,guard,quic:true}).map_err(|_|anyhow!("owner request busy"))?;
    Ok(())
}
