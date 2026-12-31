//! Optional active application-flow actor. This is the root-side
//! implementation of hbb_common's typed adapter contract once the existing
//! authenticated owner and bilateral gate have confirmed activation.
//! Physical carrier channels must be supplied by the real owner Bridge;
//! this file alone cannot enable a connection or claim direct routing.
use super::*;
use super::adapter::{Adapter,RoutePermit,Path,Egress};
use super::driver::{AppDriver,Delivery,DeliveryToken};
use hbb_common::tcp::{AppFlowFuture,AppFlowRead,AppFlowOutbound,AppFlowSend,AppFlowDelivery,AppFlowTransport};
use hbb_common::tokio::sync::{mpsc,oneshot,watch};
use crate::zzlink::quic_appflow_health::InputAckSample;
use std::sync::atomic::{AtomicBool,Ordering};

const QUEUE:usize=16;
const COMMAND_QUEUE:usize=32;
const ADMISSION_DEADLINE:Duration=Duration::from_secs(2);
const DEFERRED_COUNT:usize=128;
const DEFERRED_BYTES:usize=8*1024*1024;
fn deferred_limits(class:Class)->(usize,usize){
    match class{
        Class::Control=>(16,2*1024*1024),
        Class::Input=>(32,256*1024),
        Class::Video=>(48,4*1024*1024),
        Class::Audio=>(32,512*1024),
        Class::File=>(32,1024*1024),
    }
}
const CARRIER_TICK:Duration=Duration::from_millis(20);

pub(in crate::zzlink) struct CarrierOut{pub(in crate::zzlink) permit:RoutePermit,pub(in crate::zzlink) class:Class,pub(in crate::zzlink) wire:Vec<u8>}
pub(in crate::zzlink) enum CarrierEvent{
    Route(RoutePermit),
    Frame{permit:RoutePermit,physical:Class,wire:Vec<u8>},
    OwnerLost,
}
/// Bridge owns these channels. Each class has an independently bounded
/// outgoing queue; a full file/video queue must not stall control/input.
pub(in crate::zzlink) struct CarrierBridge{
    pub(in crate::zzlink) outbound:[mpsc::Receiver<CarrierOut>;N],
    pub(in crate::zzlink) inbound:mpsc::Sender<CarrierEvent>,
    pub(in crate::zzlink) health:watch::Receiver<Option<InputAckSample>>,
}
struct CarrierActor{
    outbound:[mpsc::Sender<CarrierOut>;N],
    inbound:mpsc::Receiver<CarrierEvent>,
    health:watch::Sender<Option<InputAckSample>>,
}
fn channels()->(CarrierBridge,CarrierActor){
    let mut tx=Vec::with_capacity(N);let mut rx=Vec::with_capacity(N);
    for _ in 0..N{let (t,r)=mpsc::channel(QUEUE);tx.push(t);rx.push(r);}
    let (inbound,events)=mpsc::channel(QUEUE*N);
    let (health,health_rx)=watch::channel(None);
    (CarrierBridge{outbound:rx.try_into().ok().unwrap(),inbound,health:health_rx},
        CarrierActor{outbound:tx.try_into().ok().unwrap(),inbound:events,health})
}

// An ACK-delayed class may fill its retained ciphertext window without
// killing an otherwise healthy owner. Hold a separately bounded typed
// admission queue. Preserve class FIFO and global control fence ordering;
// an independent input/audio/video can bypass a blocked file only until
// an actual causal fence is queued ahead of it.
struct Deferred{
    queue:VecDeque<(Class,usize,proto::Message,Instant)>,
    bytes:usize,
    peak_wait_ms:[u64;N],
    report_at:Instant,
}
// Each class is FIFO and no entry may cross the first Control fence.
// Among the independent sendable class heads, honor the same priority
// as the physical QUIC streams (Input > Audio > Video > File).
// The caller drains this bounded existing queue, so a lower sendable
// class still advances in the same actor turn; no new queue or protocol.
fn choose_deferred(
    classes:impl Iterator<Item=Class>, mut can_send:impl FnMut(usize)->ResultType<bool>
)->ResultType<Option<usize>>{
    let mut seen=[false;N];
    let mut best:Option<(usize,i32)>=None;
    for (i,class) in classes.enumerate(){
        if class==Class::Control {
            if i==0&&can_send(i)?{return Ok(Some(i));}
            break;
        }
        let cx=class.index();
        if seen[cx]{continue;}
        seen[cx]=true;
        let priority=class.priority();
        if best.is_none_or(|(_,prior)|priority>prior)&&can_send(i)?{
            best=Some((i,priority));
        }
    }
    Ok(best.map(|(i,_)|i))
}
impl Deferred{
    fn new()->Self{Self{queue:VecDeque::new(),bytes:0,peak_wait_ms:[0;N],report_at:Instant::now()}}
    fn admit(&mut self,adapter:&mut Adapter,m:proto::Message)->ResultType<()>{
        let class=classify_message(&m);let n=usize::try_from(m.compute_size())?;
        let sendable=adapter.can_send(&m)?;
        let blocked=self.queue.iter().any(|(earlier,_,_,_)|*earlier==class||*earlier==Class::Control||class==Class::Control);
        // A full unrelated low-priority queue cannot consume the immediate
        // admission opportunity of a sendable interaction/audio/video.
        if !blocked&&sendable{adapter.send_message(&m)?;return Ok(());}
        let (max_count,max_bytes)=deferred_limits(class);
        let count=self.queue.iter().filter(|(c,_,_,_)|*c==class).count();
        let class_bytes=self.queue.iter().filter(|(c,_,_,_)|*c==class).map(|(_,n,_,_)|*n).sum::<usize>();
        if self.queue.len()>=DEFERRED_COUNT||self.bytes+n>DEFERRED_BYTES||count>=max_count||class_bytes+n>max_bytes{
            bail!("v4 bounded deferred application window exhausted");
        }
        self.bytes+=n;self.queue.push_back((class,n,m,Instant::now()));self.flush(adapter)
    }
    fn flush(&mut self,adapter:&mut Adapter)->ResultType<()>{
        loop{
            let chosen=choose_deferred(self.queue.iter().map(|(class,_,_,_)|*class),
                |i|adapter.can_send(&self.queue[i].2))?;
            let Some(i)=chosen else{break;};
            let (class,n,m,enqueued)=self.queue.remove(i).unwrap();
            self.bytes-=n;
            self.peak_wait_ms[class.index()]=self.peak_wait_ms[class.index()].max(enqueued.elapsed().as_millis() as u64);
            adapter.send_message(&m)?;
        }
        Ok(())
    }
    fn report(&mut self,now:Instant){
        if now.saturating_duration_since(self.report_at)<Duration::from_secs(5){return;}
        let mut dwell=self.peak_wait_ms;
        let mut counts=[0usize;N];
        for (class,_,_,enqueued) in &self.queue{
            let i=class.index();
            counts[i]+=1;
            dwell[i]=dwell[i].max(now.saturating_duration_since(*enqueued).as_millis() as u64);
        }
        if counts.iter().any(|&n|n!=0)||dwell.iter().any(|&n|n!=0){
            hbb_common::log::info!("ZZLink v4 deferred queues (Control/Input/Video/Audio/File) pending={:?} peak_wait_ms={:?}",counts,dwell);
        }
        self.peak_wait_ms=[0;N];self.report_at=now;
    }
}enum Command{
    Send(proto::Message,oneshot::Sender<ResultType<()>>),
    Accepted(DeliveryToken,oneshot::Sender<ResultType<()>>),
}
struct Frontend{
    commands:mpsc::Sender<Command>,
    delivered:mpsc::Receiver<Delivery>,
    pending:Option<DeliveryToken>,
    revoked:Arc<AtomicBool>,
}
impl Drop for Frontend{fn drop(&mut self){self.revoked.store(true,Ordering::Release);}}
impl Frontend{
    fn active(&self)->ResultType<()>{if self.revoked.load(Ordering::Acquire){bail!("v4 owner revoked");}Ok(())}
    async fn command(&mut self,make:impl FnOnce(oneshot::Sender<ResultType<()>>)->Command+Send)->ResultType<()>{
        self.active()?;
        let (tx,rx)=oneshot::channel();
        // Do not await the full command channel while the app loop must
        // continue consuming owner messages. A failed reliable admission is
        // terminal and wakes receive, never an ignored live-session drop.
        if self.commands.try_send(make(tx)).is_err(){self.revoke();bail!("v4 application queue full");}
        match timeout(ADMISSION_DEADLINE,rx).await{
            Ok(Ok(Ok(())))=>Ok(()),
            Ok(Ok(Err(e)))=>{self.revoke();Err(e)}
            _=>{self.revoke();bail!("v4 application admission unresolved");}
        }
    }
}
fn owner_control(msg:&proto::Message)->bool{super::session::known_owner_control(msg)}
impl AppFlowTransport for Frontend{
    fn send<'a>(&'a mut self,message:AppFlowOutbound)->AppFlowFuture<'a,ResultType<AppFlowSend>>{
        Box::pin(async move{
            self.active()?;
            let bytes=match message{
                AppFlowOutbound::Typed(b)=>b,
                // Actual raw tunnel sessions never install this adapter.
                // A CM serialized app message must be explicitly converted
                // to typed protobuf at its audited callsite, not guessed.
                AppFlowOutbound::Raw(_)=>{self.revoke();bail!("v4 raw stream unavailable");}
            };
            let parsed=match proto::Message::parse_from_bytes(&bytes){
                Ok(p)=>p,Err(e)=>{self.revoke();return Err(e.into());}
            };
            if owner_control(&parsed){return Ok(AppFlowSend::Legacy(bytes));}
            self.command(|ack|Command::Send(parsed,ack)).await?;
            Ok(AppFlowSend::Accepted)
        })
    }
    fn receive<'a>(&'a mut self)->AppFlowFuture<'a,AppFlowRead>{
        Box::pin(async move{
            if self.revoked.load(Ordering::Acquire){return Some(Err(io::Error::new(io::ErrorKind::ConnectionAborted,"v4 owner revoked")));}
            if self.pending.is_some(){self.revoke();return Some(Err(io::Error::new(io::ErrorKind::InvalidData,"v4 application acceptance missing")));}
            // mpsc::recv is cancellation-safe; there is no await after
            // consuming a message or before returning its bytes/token.
            let d=self.delivered.recv().await?;
            let bytes=match d.message().write_to_bytes(){
                Ok(b)=>b,Err(e)=>{self.revoke();return Some(Err(io::Error::new(io::ErrorKind::InvalidData,e)));}
            };
            self.pending=Some(d.token());Some(Ok(bytes::BytesMut::from(bytes.as_slice())))
        })
    }
    fn legacy_received(&mut self,bytes:&[u8])->ResultType<()>{
        self.active()?;
        if proto::Message::parse_from_bytes(bytes).ok().as_ref().is_some_and(owner_control){return Ok(());}
        self.revoke();bail!("v4 unexpected legacy application message")
    }
    fn accepted<'a>(&'a mut self,origin:AppFlowDelivery)->AppFlowFuture<'a,ResultType<()>>{
        Box::pin(async move{
            self.active()?;
            if origin==AppFlowDelivery::Legacy{return Ok(());}
            let Some(t)=self.pending.take()else{self.revoke();bail!("v4 missing application acceptance token");};
            self.command(|ack|Command::Accepted(t,ack)).await
        })
    }
    fn revoke(&mut self){self.revoked.store(true,Ordering::Release);}
}

/// Expose only after the caller has proven existing owner authorization and
/// completed activation. A permit is supplied by the authenticated Bridge,
/// not derived from a claimed route status or a peer-sent string.
pub(super) fn start(driver:AppDriver,permit:RoutePermit,owner_active:Arc<AtomicBool>)->ResultType<(Box<dyn AppFlowTransport>,CarrierBridge,tokio::task::JoinHandle<()>)>{
    if !owner_active.load(Ordering::Acquire){bail!("v4 owner not authorized");}
    let adapter=Adapter::new(driver,permit)?;
    let (bridge,carrier)=channels();
    let (commands,rx)=mpsc::channel(COMMAND_QUEUE);let (deliver,delivered)=mpsc::channel(1);
    let revoked=Arc::new(AtomicBool::new(false));
    let task=tokio::spawn(run(adapter,carrier,rx,deliver,revoked.clone(),owner_active));
    Ok((Box::new(Frontend{commands,delivered,pending:None,revoked}),bridge,task))
}
async fn run(mut adapter:Adapter,mut carrier:CarrierActor,mut commands:mpsc::Receiver<Command>,
    delivered:mpsc::Sender<Delivery>,revoked:Arc<AtomicBool>,owner_active:Arc<AtomicBool>){
    let mut deferred=Deferred::new();
    let mut ticker=tokio::time::interval(CARRIER_TICK);ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let result=async{
        loop{
            if revoked.load(Ordering::Acquire)||!owner_active.load(Ordering::Acquire){break;}
            tokio::select!{
                c=commands.recv()=>{
                    match c{
                        Some(Command::Send(m,reply))=>{
                            let result=deferred.admit(&mut adapter,m);
                            let failed=result.is_err();let _=reply.send(result);
                            if failed{break;}
                        }
                        Some(Command::Accepted(t,reply))=>{
                            let result=adapter.accepted(t);
                            let failed=result.is_err();let _=reply.send(result);
                            if failed{break;}
                        }
                        None=>break,
                    }
                }
                event=carrier.inbound.recv()=>{
                    match event{
                        Some(CarrierEvent::Route(permit))=>adapter.route_changed(permit)?,
                        Some(CarrierEvent::Frame{permit,physical,wire})=>{
                            // A previous authenticated route may still have
                            // queued bytes after cutover. Ignore only an old
                            // epoch of this exact owner; new route replay
                            // retains original application ciphertext.
                            let current=adapter.permit();
                            if permit.session()==current.session()&&permit.epoch()<current.epoch(){continue;}
                            adapter.receive_carrier(permit,physical,&wire)?;
                        }
                        Some(CarrierEvent::OwnerLost)|None=>break,
                    }
                }
                _=ticker.tick()=>{}
            }
            deferred.flush(&mut adapter)?;
            deferred.report(Instant::now());
            // Deliver at most one logical application message, including
            // causal fence ordering. No ACK until explicit app acceptance.
            if let Some(d)=adapter.receive_message()?{
                delivered.try_send(d).map_err(|_|anyhow!("v4 application receiver unavailable"))?;
            }
            // Independent queues ensure blocked file cannot impede input.
            // Bounded per-cycle work also lets ingress ACKs/route changes run.
            for class in [Class::Control,Class::Input,Class::Audio,Class::Video,Class::File]{
                for _ in 0..4{
                    let Some(Egress{class:physical,wire})=adapter.next_egress(class)? else{break;};
                    let send=carrier.outbound[class.index()].try_send(CarrierOut{permit:adapter.permit(),class:physical,wire});
                    match send{
                        Ok(())=>adapter.enqueued(class,true)?,
                        Err(mpsc::error::TrySendError::Full(_))=>{adapter.enqueued(class,false)?;break;}
                        Err(mpsc::error::TrySendError::Closed(_))=>bail!("v4 carrier closed"),
                    }
                }
            }
            let (acked,fully_enqueued,control_pending)=adapter.input_progress();
            let deferred_fence=deferred.queue.iter().any(|(class,_,_,_)|*class==Class::Control);
            carrier.health.send_replace(Some(InputAckSample{epoch:adapter.permit().epoch(),
                sampled_at:std::time::Instant::now(),acked,fully_enqueued,control_pending:control_pending||deferred_fence}));
        }
        Ok::<(),hbb_common::anyhow::Error>(())
    }.await;
    if let Err(e)=result{hbb_common::log::debug!("ZZLink v4 owner actor closed: {}",e);}
    carrier.health.send_replace(None);adapter.reject_delivery();revoked.store(true,Ordering::Release);
    // Dropping actor-owned delivery sender wakes an application read even
    // when a legacy caller masked a previous reliable send error.
}

#[cfg(test)]
mod tests{
    use super::*;
    use super::super::driver::{self,Negotiated};
    #[tokio::test]
    async fn appflow_v4_runtime_actor_nonblocking_ack_and_owner_revocation(){
        hbb_common::sodiumoxide::init().unwrap();
        let root=secretbox::gen_key();let session=fresh();
        let a=driver::offer(&root,&session,0,true,true).unwrap().unwrap();let b=driver::offer(&root,&session,1,true,true).unwrap().unwrap();
        let left=AppDriver::new(Negotiated::select(root.clone(),session,0,true,true,Some(&b)).unwrap().unwrap()).unwrap();
        let right=AppDriver::new(Negotiated::select(root,session,1,true,true,Some(&a)).unwrap().unwrap()).unwrap();
        let live=Arc::new(AtomicBool::new(true));let permit=RoutePermit::new(session,1,Path::Quic);
        let (mut l,mut lb,lt)=start(left,permit,live.clone()).unwrap();
        let (mut r,mut rb,rt)=start(right,permit,live.clone()).unwrap();
        // File queue deliberately not forwarded; independent input/ACK
        // channels have their own owner actor and bounded slots.
        let mut block=proto::FileTransferBlock::new();block.id=1;block.data=vec![1;512*1024].into();
        let mut fs=proto::FileResponse::new();fs.set_block(block);let mut file=proto::Message::new();file.set_file_response(fs);
        assert!(matches!(l.send(AppFlowOutbound::Typed(file.write_to_bytes().unwrap())).await.unwrap(),AppFlowSend::Accepted));
        let mut k=proto::KeyEvent::new();k.down=true;let mut key=proto::Message::new();key.set_key_event(k);
        assert!(matches!(l.send(AppFlowOutbound::Typed(key.write_to_bytes().unwrap())).await.unwrap(),AppFlowSend::Accepted));
        let f=timeout(Duration::from_secs(1),lb.outbound[Class::Input.index()].recv()).await.unwrap().unwrap();
        rb.inbound.send(CarrierEvent::Frame{permit:f.permit,physical:f.class,wire:f.wire}).await.unwrap();
        let got=timeout(Duration::from_secs(1),r.receive()).await.unwrap().unwrap().unwrap();
        assert_eq!(proto::Message::parse_from_bytes(&got).unwrap(),key);
        assert!(timeout(Duration::from_millis(60),rb.outbound[Class::Control.index()].recv()).await.is_err());
        r.accepted(AppFlowDelivery::Flow).await.unwrap();
        let ack=timeout(Duration::from_secs(1),rb.outbound[Class::Control.index()].recv()).await.unwrap().unwrap();
        lb.inbound.send(CarrierEvent::Frame{permit:ack.permit,physical:ack.class,wire:ack.wire}).await.unwrap();
        live.store(false,Ordering::Release);
        timeout(Duration::from_secs(1),lt).await.unwrap().unwrap();
        timeout(Duration::from_secs(1),rt).await.unwrap().unwrap();
    }

    fn forward_links(a:CarrierBridge,b:CarrierBridge)->Vec<tokio::task::JoinHandle<()>>{
        let mut tasks=Vec::new();
        for (out,other) in [(a.outbound,b.inbound.clone()),(b.outbound,a.inbound.clone())]{
            for (i,mut rx) in out.into_iter().enumerate(){
                let to=other.clone();
                tasks.push(tokio::spawn(async move{
                    let start=Instant::now();let mut n=0usize;
                    while let Some(f)=rx.recv().await{
                        // Delay cumulative ACKs beyond the 16-message
                        // ciphertext window at 30fps, then let them catch up.
                        if i==Class::Control.index()&&start.elapsed()<Duration::from_millis(750){
                            tokio::time::sleep(Duration::from_millis(750).saturating_sub(start.elapsed())).await;
                        }
                        n+=1;
                        if n%7==0&&to.send(CarrierEvent::Frame{permit:f.permit,physical:f.class,wire:f.wire.clone()}).await.is_err(){break;}
                        if to.send(CarrierEvent::Frame{permit:f.permit,physical:f.class,wire:f.wire}).await.is_err(){break;}
                    }
                }));
            }
        }
        tasks
    }
    async fn simulated_media_app(mut front:Box<dyn AppFlowTransport>,done:Arc<tokio::sync::Barrier>){
        const COUNT:u32=48;
        let mut ticker=tokio::time::interval(Duration::from_millis(33));
        let mut sent=0u32;let mut received=0u32;
        while sent<COUNT||received<COUNT{
            tokio::select!{
                _=ticker.tick(),if sent<COUNT=>{
                    let mut f=proto::EncodedVideoFrame::new();f.data=vec![0x55;32*1024].into();f.pts=i64::from(sent);
                    let mut frames=proto::EncodedVideoFrames::new();frames.frames.push(f);
                    let mut vf=proto::VideoFrame::new();vf.set_h264s(frames);
                    let mut m=proto::Message::new();m.set_video_frame(vf);
                    assert!(matches!(front.send(AppFlowOutbound::Typed(m.write_to_bytes().unwrap())).await.unwrap(),AppFlowSend::Accepted));
                    sent+=1;
                }
                got=front.receive(),if received<COUNT=>{
                    let m=proto::Message::parse_from_bytes(&got.unwrap().unwrap()).unwrap();
                    assert_eq!(m.video_frame().h264s().frames[0].pts,i64::from(received));
                    front.accepted(AppFlowDelivery::Flow).await.unwrap();received+=1;
                }
            }
        }
        done.wait().await;
    }
    #[tokio::test]
    async fn appflow_v4_runtime_bidirectional_30fps_delayed_ack_and_duplicate(){
        hbb_common::sodiumoxide::init().unwrap();
        let root=secretbox::gen_key();let session=fresh();
        let a=driver::offer(&root,&session,0,true,true).unwrap().unwrap();let b=driver::offer(&root,&session,1,true,true).unwrap().unwrap();
        let left=AppDriver::new(Negotiated::select(root.clone(),session,0,true,true,Some(&b)).unwrap().unwrap()).unwrap();
        let right=AppDriver::new(Negotiated::select(root,session,1,true,true,Some(&a)).unwrap().unwrap()).unwrap();
        let live=Arc::new(AtomicBool::new(true));let permit=RoutePermit::new(session,1,Path::Quic);
        let (l,lb,lt)=start(left,permit,live.clone()).unwrap();
        let (r,rb,rt)=start(right,permit,live.clone()).unwrap();
        let links=forward_links(lb,rb);let barrier=Arc::new(tokio::sync::Barrier::new(2));
        timeout(Duration::from_secs(12),async{
            tokio::join!(simulated_media_app(l,barrier.clone()),simulated_media_app(r,barrier));
        }).await.unwrap();
        live.store(false,Ordering::Release);
        timeout(Duration::from_secs(1),lt).await.unwrap().unwrap();
        timeout(Duration::from_secs(1),rt).await.unwrap().unwrap();
        for link in links{link.abort();}
    }

    #[test]
    fn appflow_deferred_interaction_priority_preserves_fifo_and_control_fence(){
        let classes=[Class::File,Class::Video,Class::File,Class::Audio,Class::Input,Class::Input,Class::Control,Class::Input];
        assert_eq!(choose_deferred(classes.into_iter(), |_|Ok(true)).unwrap(),Some(4));
        assert_eq!(choose_deferred(classes.into_iter(), |i|Ok(i!=4)).unwrap(),Some(3));
        // Even though input index 5 is ready, it must not pass its own head,
        // and the input after the global Control fence must never pass.
        assert_eq!(choose_deferred(classes.into_iter(), |i|Ok(i==5||i==7)).unwrap(),None);
        assert_eq!(choose_deferred([Class::Control,Class::Input].into_iter(), |_|Ok(false)).unwrap(),None);
        assert_eq!(choose_deferred([Class::Control,Class::Input].into_iter(), |_|Ok(true)).unwrap(),Some(0));
    }

    #[test]
    fn appflow_v4_deferred_full_file_does_not_block_interaction(){
        hbb_common::sodiumoxide::init().unwrap();
        let root=secretbox::gen_key();let session=fresh();
        let a=driver::offer(&root,&session,0,true,true).unwrap().unwrap();
        let b=driver::offer(&root,&session,1,true,true).unwrap().unwrap();
        let left=AppDriver::new(Negotiated::select(root.clone(),session,0,true,true,Some(&b)).unwrap().unwrap()).unwrap();
        let right=AppDriver::new(Negotiated::select(root,session,1,true,true,Some(&a)).unwrap().unwrap()).unwrap();
        let permit=RoutePermit::new(session,1,Path::Quic);
        let mut adapter=Adapter::new(left,permit).unwrap();
        let mut receiving_adapter=Adapter::new(right,permit).unwrap();
        let mut deferred=Deferred::new();
        let mut block=proto::FileTransferBlock::new();block.data=vec![0;30*1024].into();
        let mut fr=proto::FileResponse::new();fr.set_block(block);let mut file=proto::Message::new();file.set_file_response(fr);
        for _ in 0..(MAX_PENDING+32){deferred.admit(&mut adapter,file.clone()).unwrap();}
        assert_eq!(deferred.queue.len(),32);
        let mut key=proto::Message::new();key.set_key_event(proto::KeyEvent::new());
        let mut ping=proto::Message::new();ping.set_test_delay(proto::TestDelay::new());
        let mut audio=proto::Message::new();audio.set_audio_frame(proto::AudioFrame::new());
        let mut video=proto::Message::new();let mut vf=proto::VideoFrame::new();vf.set_h264s(proto::EncodedVideoFrames::new());video.set_video_frame(vf);
        // Real gamepad reset, A-button press and release must enter the exact
        // Input class without waiting behind the fully saturated File class.
        let gamepad = |seq:u8, pressed:bool, reset:bool| {
            let mut wire=vec![0;58];wire[0]=1;wire[1]=seq;
            wire[9]=if reset {0x80} else {1};if pressed{wire[11]=0x10;}
            let mut msg=proto::Message::new();msg.set_gamepad_input(wire.into());msg
        };
        let expected=[key,ping,gamepad(1,false,true),gamepad(2,true,false),gamepad(3,false,false)];
        for msg in expected.iter().cloned(){assert_eq!(classify_message(&msg),Class::Input);deferred.admit(&mut adapter,msg).unwrap();}
        for msg in [audio,video]{deferred.admit(&mut adapter,msg).unwrap();}
        assert_eq!(deferred.queue.len(),32);
        assert!(deferred.queue.iter().all(|(class,_,_,_)|*class==Class::File));
        // Drive only the real typed Input adapter lane. The receiver must see
        // all five messages in order with no file reads, including release;
        // and ACK is generated only after app acceptance.
        let mut actual=Vec::new();
        for _ in 0..128 {
            if let Some(frame)=adapter.next_egress(Class::Input).unwrap(){
                assert_eq!(frame.class,Class::Input);
                receiving_adapter.receive_carrier(permit,frame.class,&frame.wire).unwrap();
                adapter.enqueued(Class::Input,true).unwrap();
            }
            while let Some(delivery)=receiving_adapter.receive_message().unwrap(){
                actual.push(delivery.message().clone());
                receiving_adapter.accepted(delivery.token()).unwrap();
            }
        }
        assert_eq!(actual,expected);
        assert_eq!(deferred.queue.len(),32);
        assert!(deferred.admit(&mut adapter,file).is_err());
    }
}
