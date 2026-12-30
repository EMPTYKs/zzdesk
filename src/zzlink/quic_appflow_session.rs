//! Live root owner activation adapter. The legacy encrypted ordered stream
//! carries authenticated bilateral marker/control frames. The independent
//! class carrier is prepared before final confirmation and application
//! delivery only switches after both sides have drained exactly.
use super::*;
use super::activation::{self,Counts,Gate,Stage,Submit};
use super::adapter::RoutePermit;
use super::driver::AppDriver;
use super::runtime;
use crate::zzlink::virtual_stream::BridgeHandle;
use hbb_common::tcp::{AppFlowDelivery,AppFlowFuture,AppFlowOutbound,AppFlowRead,AppFlowSend,AppFlowTransport};
use std::sync::{Mutex,atomic::AtomicBool};
use hbb_common::tokio::sync::{Mutex as AsyncMutex,Semaphore,OwnedSemaphorePermit};
use std::sync::OnceLock;

const ACTIVATION_TIMEOUT:Duration=Duration::from_secs(8);
fn slots()->&'static Arc<Semaphore>{
    static SLOTS:OnceLock<Arc<Semaphore>>=OnceLock::new();
    SLOTS.get_or_init(||Arc::new(Semaphore::new(if cfg!(any(target_os="android",target_os="ios")){2}else{8})))
}
pub(in crate::zzlink) fn capacity_available()->bool{slots().available_permits()>0}
const OWNER_CONTEXT:&[u8]=b"ZZLink/AppFlow/v4/owner-root\0";
type Active=Arc<AsyncMutex<Box<dyn AppFlowTransport>>>;

pub(crate) struct OwnerContext{session:Id,root:secretbox::Key}
impl OwnerContext{
    pub(in crate::zzlink) fn new(session:Id,owner_secret:&mac::Key)->ResultType<Self>{
        if session==[0;32]{bail!("v4 invalid authenticated owner");}
        let mut h=generichash::State::new(Some(32),Some(&owner_secret.0)).map_err(|_|anyhow!("v4 owner root derivation"))?;
        h.update(OWNER_CONTEXT).map_err(|_|anyhow!("v4 owner root domain"))?;
        h.update(&session).map_err(|_|anyhow!("v4 owner root session"))?;
        Ok(Self{session,root:secretbox::Key(h.finalize().map_err(|_|anyhow!("v4 owner root finish"))?.as_ref().try_into()?)})
    }
}
pub(crate) fn is_wire(bytes:&[u8])->bool{
    bytes.len()<=512&&(bytes.starts_with(activation::OFFER_DOMAIN)||bytes.starts_with(activation::FRAME_DOMAIN))
}
pub(crate) fn wire_from_message(msg:&proto::Message)->Option<&[u8]>{
    if !clean(msg){return None;}
    let Some(message::Union::Misc(m))=msg.union.as_ref()else{return None;};
    if !clean(m){return None;}
    let Some(proto::misc::Union::ZzlinkOwnerControl(data))=m.union.as_ref()else{return None;};
    let bytes=data.as_ref();is_wire(bytes).then_some(bytes)
}fn wrap_wire(wire:Vec<u8>)->proto::Message{
    let mut misc=proto::Misc::new();misc.set_zzlink_owner_control(wire.into());
    let mut msg=proto::Message::new();msg.set_misc(misc);msg
}
fn offer_identity(wire:&[u8])->ResultType<(Id,Id,u64,u8)>{
    let mut i=activation::OFFER_DOMAIN.len();
    if !wire.starts_with(activation::OFFER_DOMAIN)||wire.len()<i+32+32+8+1||wire.len()>512{bail!("v4 offer identity frame");}
    let session=wire[i..i+32].try_into()?;i+=32;
    let attempt=wire[i..i+32].try_into()?;i+=32;
    let epoch=u64::from_be_bytes(wire[i..i+8].try_into()?);i+=8;
    Ok((session,attempt,epoch,wire[i]))
}
// Only exact clean existing owner/control messages may bypass the typed
// application counters. Cryptographic body verification remains in the
// existing owner handler / activation gate.
pub(super) fn known_owner_control(msg:&proto::Message)->bool{
    if !clean(msg){return false;}
    let Some(message::Union::Misc(m))=msg.union.as_ref()else{return false;};
    if !clean(m){return false;}
    let Some(proto::misc::Union::ZzlinkOwnerControl(data))=m.union.as_ref()else{return false;};
    let d=data.as_ref();
    let owner=b"ZZLink/Owner/v1\0";
    let hello=d.starts_with(owner)&&matches!(d.get(owner.len()),Some(1))&&d.len()==owner.len()+1+32;
    let welcome=d.starts_with(owner)&&matches!(d.get(owner.len()),Some(2))&&d.len()==owner.len()+1+64;
    hello||welcome||is_wire(d)||super::super::is_control(d)
}

struct State{
    context:OwnerContext,attempt:Id,permit:RoutePermit,role:u8,
    counts:Counts,gate:Option<Gate>,active:Option<Active>,task:Option<tokio::task::JoinHandle<()>>,
    old_send_app:bool,old_recv_app:bool,failed:bool,detached:bool,flushing:bool,completed:bool,
    before_abort:VecDeque<proto::Message>,before_abort_bytes:usize,
    overflow:Option<proto::Message>,started:Instant,aborting:bool,
}
impl State{
    fn stage(&self)->Option<Stage>{self.gate.as_ref().map(Gate::stage)}
    fn fail(&mut self){self.failed=true;if let Some(a)=self.active.as_ref(){if let Ok(mut a)=a.try_lock(){a.revoke();}}}
    fn ensure_live(&self)->ResultType<()>{if self.failed{bail!("v4 owner negotiation failed");}Ok(())}
}
impl Drop for State{fn drop(&mut self){if let Some(t)=self.task.take(){t.abort();}}}
struct Observer{state:Arc<Mutex<State>>}
impl Observer{
    fn lock(&self)->ResultType<std::sync::MutexGuard<'_,State>>{self.state.lock().map_err(|_|anyhow!("v4 owner state lock"))}
}
enum Decision{Legacy(Vec<u8>),Queued,Active(Active,Vec<u8>)}
impl AppFlowTransport for Observer{
    fn send<'a>(&'a mut self,message:AppFlowOutbound)->AppFlowFuture<'a,ResultType<AppFlowSend>>{
        Box::pin(async move{
            let bytes=match message{
                AppFlowOutbound::Typed(b)=>b,
                AppFlowOutbound::Raw(_)=>{self.revoke();bail!("v4 untyped application raw send");}
            };
            let msg=match proto::Message::parse_from_bytes(&bytes){Ok(m)=>m,Err(e)=>{self.revoke();return Err(e.into());}};
            let decision={
                let mut s=self.lock()?;s.ensure_live()?;
                if known_owner_control(&msg){s.old_send_app=false;Decision::Legacy(bytes)}
                else if s.gate.is_none()&&s.aborting&&!s.detached{
                    let n=usize::try_from(msg.compute_size())?;
                    if s.before_abort.len()>=32||s.before_abort_bytes+n>2*1024*1024{
                        s.fail();bail!("v4 pre-response abort queue exhausted");
                    }
                    s.before_abort_bytes+=n;s.before_abort.push_back(msg);Decision::Queued
                }
                else if s.detached||s.gate.is_none(){
                    // Outgoing marker already sent, incoming offer may still
                    // be in flight. Track only successful post-marker sends.
                    s.old_send_app=!s.detached;Decision::Legacy(bytes)
                }else if s.flushing{
                    match s.stage(){
                        Some(Stage::Active)=>Decision::Active(s.active.clone().ok_or_else(||anyhow!("v4 missing active actor"))?,bytes),
                        Some(Stage::Legacy)=>{s.old_send_app=false;Decision::Legacy(bytes)}
                        _=>bail!("v4 held dispatch before resolution"),
                    }
                }else{
                    let submit=s.gate.as_mut().unwrap().submit(msg)?;
                    match submit{
                        Submit::Held=>Decision::Queued,
                        Submit::Legacy(_)=>{s.old_send_app=false;Decision::Legacy(bytes)}
                        Submit::V4(_)=>Decision::Active(s.active.clone().ok_or_else(||anyhow!("v4 missing active actor"))?,bytes),
                        Submit::Backpressure(m)=>{
                            // One bounded overflow application message is
                            // retained while a precommit bilateral abort is
                            // arranged. Never bypass the old-path drain.
                            let n=usize::try_from(m.compute_size())?;
                            if s.overflow.is_none()&&n<=classify_message(&m).limit()&&!s.gate.as_ref().unwrap().committed(){
                                s.overflow=Some(m);
                                if !s.aborting{s.gate.as_mut().unwrap().timeout()?;s.aborting=true;s.started=Instant::now();}
                                Decision::Queued
                            }else{s.fail();bail!("v4 activation held queue exhausted");}
                        }
                    }
                }
            };
            match decision{
                Decision::Legacy(bytes)=>Ok(AppFlowSend::Legacy(bytes)),
                Decision::Queued=>Ok(AppFlowSend::Accepted),
                Decision::Active(active,bytes)=>active.lock().await.send(AppFlowOutbound::Typed(bytes)).await,
            }
        })
    }
    fn receive<'a>(&'a mut self)->AppFlowFuture<'a,AppFlowRead>{
        Box::pin(async move{
            let active=match self.lock(){
                Ok(s) if s.failed=>return Some(Err(io::Error::new(io::ErrorKind::ConnectionAborted,"v4 owner activation failed"))),
                Ok(s) if s.stage()==Some(Stage::Active)=>s.active.clone(),
                Ok(_)=>None,
                Err(e)=>return Some(Err(io::Error::new(io::ErrorKind::Other,e.to_string()))),
            };
            if let Some(a)=active{a.lock().await.receive().await}else{std::future::pending().await}
        })
    }
    fn legacy_sent(&mut self,success:bool)->ResultType<()>{
        let mut s=self.lock()?;if !success{s.fail();bail!("v4 old owner send failed");}
        let app=std::mem::take(&mut s.old_send_app);
        if app{
            s.counts.sent=s.counts.sent.checked_add(1).ok_or_else(||anyhow!("v4 legacy send counter"))?;
        }
        Ok(())
    }
    fn legacy_received(&mut self,bytes:&[u8])->ResultType<()>{
        let mut s=self.lock()?;s.ensure_live()?;
        let known=proto::Message::parse_from_bytes(bytes).ok().as_ref().is_some_and(known_owner_control);
        // Incoming observer baseline starts at authenticated remote OFFER
        // response (controller) or initial OFFER (host), not install time.
        if known||s.gate.is_none()||s.detached{s.old_recv_app=false;return Ok(());}
        if !s.gate.as_ref().unwrap().legacy_can_deliver(){s.fail();bail!("v4 application bytes after peer drain/activation");}
        s.old_recv_app=true;Ok(())
    }
    fn accepted<'a>(&'a mut self,origin:AppFlowDelivery)->AppFlowFuture<'a,ResultType<()>>{
        Box::pin(async move{
            let active={
                let mut s=self.lock()?;s.ensure_live()?;
                if origin==AppFlowDelivery::Legacy{
                    if std::mem::take(&mut s.old_recv_app){
                        if let Some(g)=s.gate.as_mut(){g.legacy_applied()?;}
                    }
                    return Ok(());
                }
                if s.stage()!=Some(Stage::Active){s.fail();bail!("v4 delivery before activation");}
                s.active.clone().ok_or_else(||anyhow!("v4 missing active actor"))?
            };
            let result=active.lock().await.accepted(origin).await;result
        })
    }
    fn can_detach(&self)->bool{self.lock().is_ok_and(|s|s.detached&&!s.failed&&s.active.is_none())}
    fn revoke(&mut self){if let Ok(mut s)=self.lock(){s.fail();}}
}

pub(crate) struct OwnerFlow{state:Arc<Mutex<State>>,bridge:BridgeHandle,authorized:Arc<AtomicBool>,slot:Option<OwnedSemaphorePermit>}
impl OwnerFlow{
    fn lock(&self)->ResultType<std::sync::MutexGuard<'_,State>>{self.state.lock().map_err(|_|anyhow!("v4 owner state lock"))}
    fn state(context:OwnerContext,attempt:Id,permit:RoutePermit,role:u8,gate:Option<Gate>)->Arc<Mutex<State>>{
        Arc::new(Mutex::new(State{context,attempt,permit,role,counts:Counts{sent:0,applied:0},
            gate,active:None,task:None,old_send_app:false,old_recv_app:false,failed:false,detached:false,
            flushing:false,completed:false,before_abort:VecDeque::new(),before_abort_bytes:0,overflow:None,started:Instant::now(),aborting:false}))
    }
    /// Invoked only after the normal controller login and signed owner
    /// welcome. The local outgoing OFFER is written before observer install;
    /// the app task cannot send another message between these operations.
    pub(crate) async fn controller_begin(peer:&mut Stream,bridge:BridgeHandle,context:OwnerContext)->ResultType<Option<Self>>{
        if !super::super::appflow_controller_enabled()||!peer.is_secured(){return Ok(None);}
        Self::controller_begin_mode(peer,bridge,context).await
    }
    pub(in crate::zzlink) async fn controller_begin_mode(peer:&mut Stream,bridge:BridgeHandle,context:OwnerContext)->ResultType<Option<Self>>{
        let Some((permit,authorized))=bridge.appflow_permit(context.session).await else{return Ok(None);};
        let Ok(slot)=slots().clone().try_acquire_owned()else{return Ok(None);};
        let attempt=fresh();
        let wire=activation::offer(&context.root,&context.session,&attempt,permit.epoch(),0,true,true)?.unwrap();
        peer.send(&wrap_wire(wire)).await?;
        let state=Self::state(context,attempt,permit,0,None);
        peer.install_appflow(Box::new(Observer{state:state.clone()}))?;
        Ok(Some(Self{state,bridge,authorized,slot:Some(slot)}))
    }
    /// Host called from the existing already-authorized ordinary remote
    /// owner handler, not an incoming public listener/login path.
    pub(crate) async fn host_accept(peer:&mut Stream,bridge:BridgeHandle,context:OwnerContext,wire:&[u8])->ResultType<Option<Self>>{
        Self::host_accept_inner(peer,bridge,context,wire,super::super::appflow_host_enabled()).await
    }
    pub(in crate::zzlink) async fn host_accept_mode(peer:&mut Stream,bridge:BridgeHandle,context:OwnerContext,wire:&[u8])->ResultType<Option<Self>>{
        Self::host_accept_inner(peer,bridge,context,wire,true).await
    }
    async fn host_accept_inner(peer:&mut Stream,bridge:BridgeHandle,context:OwnerContext,wire:&[u8],enabled:bool)->ResultType<Option<Self>>{
        if !peer.is_secured()||!wire.starts_with(activation::OFFER_DOMAIN){return Ok(None);}
        let (session,attempt,epoch,role)=offer_identity(wire)?;
        if role!=0||session!=context.session||activation::verify_offer(&context.root,&session,&attempt,epoch,0,wire).is_err(){return Ok(None);}
        let permit=bridge.appflow_permit(session).await.filter(|(p,_)|p.epoch()==epoch);
        let slot=if enabled{slots().clone().try_acquire_owned().ok()}else{None};
        let (Some((permit,authorized)),Some(slot))=(permit,slot)else{
            // Both local capacity/opt-in and current confirmed route may
            // change after TLS ALPN. A signed decline leaves legacy framing.
            let stop=activation::stop(&context.root,&session,&attempt,epoch,1,Counts{sent:0,applied:0})?;
            peer.send(&wrap_wire(stop)).await?;return Ok(None);
        };
        let Some(gate)=Gate::begin(context.root.clone(),session,attempt,epoch,1,true,true,Some(wire),Counts{sent:0,applied:0})? else{return Ok(None);};
        let response=activation::offer(&context.root,&session,&attempt,epoch,1,true,true)?.unwrap();
        peer.send(&wrap_wire(response)).await?;
        let state=Self::state(context,attempt,permit,1,Some(gate));
        peer.install_appflow(Box::new(Observer{state:state.clone()}))?;
        Ok(Some(Self{state,bridge,authorized,slot:Some(slot)}))
    }
    pub(crate) fn on_wire(&mut self,wire:&[u8])->ResultType<()>{
        let mut s=self.lock()?;s.ensure_live()?;
        if s.detached{return Ok(());}
        if wire.starts_with(activation::OFFER_DOMAIN){
            if s.role!=0||s.gate.is_some(){bail!("v4 unexpected duplicate offer");}
            let (session,attempt,epoch,role)=offer_identity(wire)?;
            if session!=s.context.session||attempt!=s.attempt||epoch!=s.permit.epoch()||role!=1{
                bail!("v4 mismatched response marker");
            }
            s.gate=Gate::begin(s.context.root.clone(),session,attempt,epoch,0,true,true,Some(wire),s.counts)?;
            if s.gate.is_none(){s.detached=true;}
            else if s.aborting{s.gate.as_mut().unwrap().adopt_pre_response_stop()?;}
            s.started=Instant::now();
        }else if let Some(g)=s.gate.as_mut(){g.receive(wire)?;}
        else{
            activation::verify_stop(&s.context.root,&s.context.session,&s.attempt,s.permit.epoch(),1-s.role,wire)?;
            s.detached=true;
        }
        Ok(())
    }
    #[cfg(test)]
    pub(in crate::zzlink) fn fixture_expire(&mut self){
        self.lock().unwrap().started=Instant::now()-ACTIVATION_TIMEOUT-Duration::from_millis(1);
    }
    pub(crate) fn pending(&self)->bool{self.lock().is_ok_and(|s|!s.completed)}
    /// Called after successful legacy application handler acceptance and on
    /// the ordinary session timer. Existing owner controls use old framing.
    /// Prepare both actor carriers after authenticated COMMIT but before ACK
    /// or final CONFIRM, so no new data arrives at an unbound peer.
    pub(crate) async fn drive(&mut self,peer:&mut Stream)->ResultType<()>{
        for _ in 0..8{
            enum Prepare{Detach(VecDeque<proto::Message>),Stop(Vec<u8>),Actor(AppDriver,RoutePermit),Wait}
            let prepare={
                let mut s=self.lock()?;s.ensure_live()?;
                if s.detached{
                    s.completed=true;Prepare::Detach(std::mem::take(&mut s.before_abort))
                }else{
                    if !self.authorized.load(std::sync::atomic::Ordering::Acquire){s.fail();bail!("v4 owner revoked");}
                    let timed_out=s.stage()!=Some(Stage::Active)&&s.started.elapsed()>=ACTIVATION_TIMEOUT;
                    let mut stop=None;
                    if timed_out{
                        if let Some(g)=s.gate.as_mut(){g.timeout()?;s.aborting=true;s.started=Instant::now();}
                        else if s.aborting{s.fail();bail!("v4 unanswered authenticated stop; owner uncertain");}
                        else{
                            stop=Some(activation::stop(&s.context.root,&s.context.session,&s.attempt,s.permit.epoch(),s.role,s.counts)?);
                            s.aborting=true;s.started=Instant::now();
                        }
                    }
                    if let Some(stop)=stop{Prepare::Stop(stop)}
                    else if s.detached{Prepare::Detach(std::mem::take(&mut s.before_abort))}                    else if s.active.is_none()&&s.gate.as_ref().is_some_and(Gate::committed){
                        let permit=s.permit;let driver=s.gate.as_mut().unwrap().prepare_driver()?;
                        Prepare::Actor(driver,permit)
                    }else{Prepare::Wait}
                }
            };
            match prepare{
                Prepare::Detach(held)=>{for msg in held{peer.send(&msg).await?;}peer.detach_appflow().await?;self.slot.take();return Ok(());}
                Prepare::Stop(wire)=>{peer.send(&wrap_wire(wire)).await?;return Ok(());}
                Prepare::Actor(driver,permit)=>{
                    let (active,carrier,task)=runtime::start(driver,permit,self.authorized.clone())?;
                    if let Err(e)=self.bridge.attach_appflow(permit,carrier).await{task.abort();return Err(e);}
                    let mut s=self.lock()?;s.active=Some(Arc::new(AsyncMutex::new(active)));s.task=Some(task);
                }
                Prepare::Wait=>{}
            }
            let next={let mut s=self.lock()?;match s.gate.as_mut(){Some(g)=>g.next_control()?,None=>None}};
            if let Some((code,wire))=next{
                let result=peer.send(&wrap_wire(wire)).await;
                {let mut s=self.lock()?;s.gate.as_mut().unwrap().sent(code,result.is_ok())?;}
                result?;continue;
            }
            break;
        }
        let flush={
            let mut s=self.lock()?;let stage=s.stage();
            if matches!(stage,Some(Stage::Active|Stage::Legacy))&&!s.flushing{
                let mut held=std::mem::take(&mut s.before_abort);let gate_held=s.gate.as_mut().unwrap().take_held()?;let has_held=!gate_held.is_empty();held.extend(gate_held);
                if let Some(overflow)=s.overflow.take(){held.push_back(overflow);}
                s.flushing=!held.is_empty();Some((stage.unwrap(),held,has_held))
            }else{None}
        };
        if let Some((stage,held,has_held))=flush{
            for msg in held{
                if let Err(e)=peer.send(&msg).await{self.lock()?.fail();return Err(e);}
            }
            {
                let mut s=self.lock()?;s.flushing=false;
                if has_held{s.gate.as_mut().unwrap().held_flushed(true)?;}
                if stage==Stage::Active&&!s.completed{
                    hbb_common::log::info!("ZZLink appflow: v4 confirmed active role={} initial_epoch={}",s.role,s.permit.epoch());
                }
                s.completed=true;
                if stage==Stage::Legacy{s.detached=true;}
            }
            if stage==Stage::Legacy{peer.detach_appflow().await?;self.slot.take();}
        }
        Ok(())
    }
}
