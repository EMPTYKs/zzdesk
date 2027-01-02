//! Owner Bridge v4 side-carrier helper. Registered only with the optional
//! native appflow feature; primary byte-level transport and existing
//! migration control protocol remain independent. This module contains
//! the bounded class stream drivers and explicit route-carrier queue.
use super::*;
use super::super::quic_candidate::{appflow_lane::AppFlowLanes,appflow_v4::{Class,CLASSES,N,
    adapter::{RoutePermit,carrier_identity},runtime::{CarrierBridge,CarrierEvent}}};
use hbb_common::futures::{SinkExt,StreamExt,stream::FuturesUnordered};

const CLASS_QUEUE:usize=16;
const DEFERRED_INBOUND:usize=80;
const BATCH_PER_CLASS:usize=8;
// Only verified owner/4 QUIC bulk streams are paced. Input, control and
// audio stay unrestricted. Near-full upstream queues drain at full speed.
const SAMPLE_INTERVAL:Duration=Duration::from_millis(250);
const FILE_INTERVAL:Duration=Duration::from_millis(20);
const UPSTREAM_RELIEF:usize=12;
#[derive(Clone,Copy)]
struct WireSample{sent:u64,lost:u64,congestion:u64,rtt_ms:u64,cwnd:u64}
impl WireSample{
    fn read(conn:&quinn::Connection)->Self{
        let s=conn.stats().path;
        Self{sent:s.sent_packets,lost:s.lost_packets,congestion:s.congestion_events,
            rtt_ms:s.rtt.as_millis().max(1) as u64,cwnd:s.cwnd}
    }
}
#[derive(Default)]
struct FilePacer{
    previous:Option<(Instant,WireSample)>,
    floor_rtt:u64,bad:u8,good:u8,weak:bool,
    cap:usize,window:Option<Instant>,spent:usize,report_at:Option<Instant>,
}
impl FilePacer{
    fn observe(&mut self,now:Instant,s:WireSample,bulk_pending:bool,interactive_pending:bool){
        let Some((at,p))=self.previous else{self.previous=Some((now,s));self.floor_rtt=s.rtt_ms;return;};
        if now.saturating_duration_since(at)<SAMPLE_INTERVAL{return;}
        self.previous=Some((now,s));
        // A long pause, counters reset, or idle observation is not proof
        // of loss. Do not retain a degraded decision from a stale sample.
        if now.saturating_duration_since(at)>Duration::from_secs(2)
            ||s.sent<p.sent||s.lost<p.lost||s.congestion<p.congestion{
            *self=Self{previous:Some((now,s)),floor_rtt:s.rtt_ms,..Self::default()};return;
        }
        self.floor_rtt=self.floor_rtt.min(s.rtt_ms).max(1);
        let sent=s.sent-p.sent;
        let signal=s.congestion>p.congestion||s.lost-p.lost>=2;
        let elevated=s.rtt_ms>=100&&s.rtt_ms>=self.floor_rtt.saturating_add(40);
        // Loss declarations may lag their send window: do not compute a
        // misleading loss ratio or react to an isolated packet. Observe
        // active traffic. Queuing delay can precede loss when interactive
        // traffic is already waiting behind a bulk transfer.
        let queued=interactive_pending&&elevated&&s.rtt_ms>=self.floor_rtt.saturating_mul(2);
        let poor=bulk_pending&&sent>0&&(queued||signal&&(elevated||interactive_pending));
        if poor{
            self.bad=self.bad.saturating_add(1);self.good=0;
            if self.bad>=2{self.weak=true;}
        }else{
            self.bad=0;self.good=self.good.saturating_add(1);
            if self.good>=3||!bulk_pending{self.weak=false;}
        }
        if self.weak{
            // An approximate fraction of the measured congestion window
            // per interval, not a bandwidth estimate. Keep at least one
            // reliable 16KiB fragment and at most four, no arbitrary drops.
            self.cap=(s.cwnd.saturating_mul(20)/s.rtt_ms.max(1)/4/(16*1024)).clamp(1,4) as usize;
        }else{self.window=None;self.spent=0;}
    }
    fn allowance(&mut self,now:Instant,upstream:usize)->usize{
        if !self.weak||upstream>=UPSTREAM_RELIEF{return BATCH_PER_CLASS;}
        if self.window.is_none_or(|at|now.saturating_duration_since(at)>=FILE_INTERVAL){
            self.window=Some(now);self.spent=0;
        }
        self.cap.saturating_sub(self.spent)
    }
    fn sent(&mut self,upstream:usize){
        if self.weak&&upstream<UPSTREAM_RELIEF{self.spent=self.spent.saturating_add(1);}
    }
}

#[derive(Debug)] pub(super) struct PhysicalEnded;
impl std::fmt::Display for PhysicalEnded{fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{write!(f,"v4 physical carrier ended")}}
impl std::error::Error for PhysicalEnded{}

pub(super) struct ClassLane{
    tx:[mpsc::Sender<Vec<u8>>;N],
    rx:[mpsc::Receiver<Result<BytesMut,io::Error>>;N],
    priority_burst:usize,
    measurement:Option<quinn::Connection>,
    file_pacer:FilePacer,
    video_pacer:FilePacer,
    #[cfg(test)] hold_file:bool,
    task:tokio::task::JoinHandle<()>,
}
impl Drop for ClassLane{fn drop(&mut self){self.task.abort();}}
impl ClassLane{
    pub(super) fn start(lanes:AppFlowLanes,measurement:Option<quinn::Connection>)->Self{
        let mut tx=Vec::with_capacity(N);let mut rx=Vec::with_capacity(N);
        let mut drivers=FuturesUnordered::new();
        for stream in lanes{
            let (t,r)=mpsc::channel(CLASS_QUEUE);tx.push(t);
            let (inbound,received)=mpsc::channel(CLASS_QUEUE);rx.push(received);
            drivers.push(Self::drive(stream,r,inbound));
        }
        // If ANY authenticated class stream fails, drop the class carrier
        // as one lane. Bridge must fall back to an authorized route rather
        // than continue reusing uncertain physical encryption.
        let task=tokio::spawn(async move{let _=drivers.next().await;});
        Self{tx:tx.try_into().ok().unwrap(),rx:rx.try_into().ok().unwrap(),task,priority_burst:0,measurement,file_pacer:FilePacer::default(),
            video_pacer:FilePacer::default(),
            #[cfg(test)] hold_file:false}
    }
    async fn drive(mut stream:FramedStream,mut outbound:mpsc::Receiver<Vec<u8>>,
        inbound:mpsc::Sender<Result<BytesMut,io::Error>>){
        let FramedStream(framed,_,Some(key),_)=&mut stream else{return;};
        let mut send_key=key.clone();let mut receive_key=key.clone();
        let (mut sink,mut source)=framed.split();
        let send=async{
            while let Some(wire)=outbound.recv().await{
                // Outer class/session/epoch is also validated by Bridge and
                // actor; physical encryption counters are local to this stream.
                let encrypted=Bytes::from(send_key.enc(&wire));
                // Unlike the old single-stream bridge, genuine isolated
                // flow-control pressure is not a route failure. Bounded
                // queues apply backpressure while other class drivers run;
                // owner/route closure aborts this task.
                if sink.send(encrypted).await.is_err(){break;}
            }
        };
        let receive=async{
            while let Some(wire)=source.next().await{
                let wire=wire.and_then(|mut b|{receive_key.dec(&mut b)?;Ok(b)});
                let failed=wire.is_err();
                if inbound.send(wire).await.is_err()||failed{break;}
            }
        };
        tokio::select!{_=send=>{},_=receive=>{}}
    }
    #[cfg(test)]
    pub(super) fn hold_file(&mut self,hold:bool){self.hold_file=hold;}
    #[cfg(test)]
    pub(super) fn file_queue_used(&self)->usize{CLASS_QUEUE.saturating_sub(self.tx[Class::File.index()].capacity())}
    pub(super) async fn next(&mut self)->Option<(Class,Result<BytesMut,io::Error>)>{
        // Per-stream inbound queues are as important as per-stream sends:
        // a stopped file consumer cannot fill the input/ACK receive queue.
        #[cfg(test)] let file_enabled=!self.hold_file;
        #[cfg(not(test))] let file_enabled=true;
        if self.priority_burst<8{
            for c in [Class::Control,Class::Input]{
                match self.rx[c.index()].try_recv(){
                    Ok(v)=>{self.priority_burst+=1;return Some((c,v));}
                    Err(mpsc::error::TryRecvError::Disconnected)=>return None,
                    Err(mpsc::error::TryRecvError::Empty)=>{}
                }
            }
        }
        let [control,input,video,audio,file]=&mut self.rx;
        let (c,v)=tokio::select!{
            v=control.recv()=>(Class::Control,v),
            v=input.recv()=>(Class::Input,v),
            v=video.recv()=>(Class::Video,v),
            v=audio.recv()=>(Class::Audio,v),
            v=file.recv(),if file_enabled=>(Class::File,v),
        };
        if matches!(c,Class::Control|Class::Input){self.priority_burst=self.priority_burst.saturating_add(1);}
        else{self.priority_burst=0;}
        v.map(|v|(c,v))
    }
}

/// Bridge owns the carrier channels and validates the existing signed
/// owner/epoch authority before attaching. There is no direct path created
/// by this helper. Relay uses the existing authenticated physical stream,
/// without pretending that one shared relay stream offers five QUIC lanes.
pub(super) struct CarrierState{
    channels:CarrierBridge,permit:RoutePermit,
    queued_in:VecDeque<CarrierEvent>,future_in:VecDeque<(Class,BytesMut)>,health:InputAckHealth,
}
use std::collections::VecDeque;
use crate::zzlink::quic_appflow_health::InputAckHealth;
impl CarrierState{
    pub(super) fn new(channels:CarrierBridge,permit:RoutePermit)->Self{Self{channels,permit,queued_in:VecDeque::new(),future_in:VecDeque::new(),health:InputAckHealth::default()}}
    pub(super) fn permit(&self)->RoutePermit{self.permit}
    pub(super) fn input_stalled(&mut self,now:std::time::Instant,epoch:u64,authorized:bool,verified_relay:bool)->bool{
        let confirmed=(self.permit.epoch()==epoch&&self.permit.path()==super::FlowPath::Quic).then_some(epoch);
        let sample=*self.channels.health.borrow();
        self.health.observe(now,confirmed,authorized,sample,verified_relay)
    }
    fn enqueue(&mut self,event:CarrierEvent)->ResultType<()>{
        // Keep ordering across route notification and subsequently accepted
        // frames. Never drop a current-epoch fragment because actor is busy.
        if self.queued_in.is_empty(){
            match self.channels.inbound.try_send(event){
                Ok(())=>return Ok(()),
                Err(mpsc::error::TrySendError::Closed(_))=>bail!("v4 carrier owner closed"),
                Err(mpsc::error::TrySendError::Full(e))=>{
                    self.queued_in.push_back(e);return Ok(());
                }
            }
        }
        if self.queued_in.len()>=DEFERRED_INBOUND{bail!("v4 inbound carrier backpressure");}
        self.queued_in.push_back(event);Ok(())
    }
    pub(super) fn flush_incoming(&mut self)->ResultType<()>{
        while let Some(event)=self.queued_in.pop_front(){
            match self.channels.inbound.try_send(event){
                Ok(())=>{},
                Err(mpsc::error::TrySendError::Full(e))=>{self.queued_in.push_front(e);break;}
                Err(mpsc::error::TrySendError::Closed(_))=>bail!("v4 carrier owner closed"),
            }
        }Ok(())
    }
    pub(super) fn route_changed(&mut self,permit:RoutePermit)->ResultType<()>{
        if permit.session()!=self.permit.session()||permit.epoch()<=self.permit.epoch(){bail!("v4 bridge invalid epoch");}
        self.permit=permit;self.enqueue(CarrierEvent::Route(permit))?;
        let future=std::mem::take(&mut self.future_in);
        for (class,bytes) in future{self.inbound(class,bytes,false)?;}
        hbb_common::log::info!("ZZLink appflow: carrier route={:?} epoch={}",permit.path(),permit.epoch());
        Ok(())
    }
    pub(super) fn inbound(&mut self,physical:Class,bytes:BytesMut,prepared_future:bool)->ResultType<()>{
        let (session,epoch)=carrier_identity(&bytes)?;
        if session!=self.permit.session(){bail!("v4 bridge wrong owner");}
        if epoch<self.permit.epoch(){return Ok(());} // original ciphertext will replay
        if epoch!=self.permit.epoch(){
            if prepared_future&&self.permit.epoch().checked_add(1)==Some(epoch)&&self.future_in.len()<DEFERRED_INBOUND{
                self.future_in.push_back((physical,bytes));return Ok(());
            }
            bail!("v4 bridge unconfirmed future carrier");
        }
        self.enqueue(CarrierEvent::Frame{permit:self.permit,physical,wire:bytes.to_vec()})
    }
    /// A prepared-but-unconfirmed epoch must not send application frames.
    /// Root bridge calls this only when mode and route are confirmed.
    pub(super) fn pump(&mut self,lane:&mut Lane)->ResultType<()>{
        self.flush_incoming()?;
        // Same priority as the negotiated physical streams. No pacing
        // applies to the legacy shared relay or control/interactive classes.
        let now=Instant::now();
        let file_pending=self.channels.outbound[Class::File.index()].len();
        let video_pending=self.channels.outbound[Class::Video.index()].len();
        let interactive_pending=self.channels.outbound[Class::Input.index()].len()>0||
            self.channels.outbound[Class::Audio.index()].len()>0;
        if let Some(side)=lane.appflow.as_mut(){
            if let Some(measurement)=side.measurement.as_ref(){
                let file_busy=file_pending>0||side.tx[Class::File.index()].capacity()<CLASS_QUEUE;
                let interactive_busy=interactive_pending||side.tx[Class::Input.index()].capacity()<CLASS_QUEUE||
                    side.tx[Class::Audio.index()].capacity()<CLASS_QUEUE;
                // Stats access is bounded to one sample interval, not per
                // packet or app frame.
                if side.file_pacer.previous.is_none_or(|(at,_)|now.saturating_duration_since(at)>=SAMPLE_INTERVAL){
                    let sample=WireSample::read(measurement);
                    side.file_pacer.observe(now,sample,file_busy,interactive_busy);
                    let video_busy=video_pending>0||side.tx[Class::Video.index()].capacity()<CLASS_QUEUE;
                    side.video_pacer.observe(now,sample,video_busy&&interactive_busy,interactive_busy);
                    if side.file_pacer.weak&&side.file_pacer.report_at.is_none_or(|at|
                        now.saturating_duration_since(at)>=Duration::from_secs(5)){
                        hbb_common::log::info!("ZZLink appflow: weak file pacing cap_20ms={} rtt_ms={} cwnd_bytes={} file_queued={} interactive_pending={}",
                            side.file_pacer.cap,sample.rtt_ms,sample.cwnd,file_pending,interactive_busy);
                        side.file_pacer.report_at=Some(now);
                    }
                }
            }
        }
        for class in [Class::Control,Class::Input,Class::Audio,Class::Video,Class::File]{
            let budget=if class==Class::File{
                lane.appflow.as_mut().map_or(BATCH_PER_CLASS,|side|side.file_pacer.allowance(now,file_pending))
            }else if class==Class::Video{
                lane.appflow.as_mut().map_or(BATCH_PER_CLASS,|side|side.video_pacer.allowance(now,video_pending))
            }else{BATCH_PER_CLASS};
            // Use individual authenticated QUIC class streams if present;
            // otherwise the retained single encrypted physical lane.
            let target=if let Some(side)=lane.appflow.as_ref(){&side.tx[class.index()]}else{&lane.tx};
            let mut sent=0;
            for _ in 0..budget{
                if target.capacity()==0{break;}
                let frame=match self.channels.outbound[class.index()].try_recv(){
                    Ok(f)=>f,
                    Err(mpsc::error::TryRecvError::Empty)=>break,
                    Err(mpsc::error::TryRecvError::Disconnected)=>bail!("v4 carrier owner closed"),
                };
                if frame.permit.session()!=self.permit.session()||frame.permit.epoch()>self.permit.epoch(){bail!("v4 invalid outbound permit");}
                if frame.permit!=self.permit{continue;} // stale queued fragment; actor replays on new route
                if frame.class!=class{bail!("v4 outbound class mismatch");}
                // Bridge is the sole sender on each queue. A checked
                // capacity followed by try_send cannot race another sender;
                // closure triggers the existing authorized fallback.
                target.try_send(frame.wire).map_err(|_|PhysicalEnded)?;
                sent+=1;
            }
            if class==Class::File{
                if let Some(side)=lane.appflow.as_mut(){
                    for _ in 0..sent{side.file_pacer.sent(file_pending);}
                }
            }else if class==Class::Video{
                if let Some(side)=lane.appflow.as_mut(){
                    for _ in 0..sent{side.video_pacer.sent(video_pending);}
                }
            }
        }Ok(())
    }
}

pub(super) async fn read_class_lane(lane:&mut Option<Lane>)->Option<(Class,Result<BytesMut,io::Error>)>{
    if let Some(l)=lane{
        if let Some(v4)=l.appflow.as_mut(){return v4.next().await;}
    }
    std::future::pending().await
}

#[cfg(test)]
mod file_pacing_tests{
    use super::*;
    #[test]
    fn measured_weak_link_limits_only_file_and_recovers(){
        let t=Instant::now();
        let mut p=FilePacer::default();
        let sample=|sent,lost,congestion,rtt_ms|WireSample{sent,lost,congestion,rtt_ms,cwnd:64*1024};
        p.observe(t,sample(0,0,0,30),true,false);
        assert_eq!(p.allowance(t,1),8);
        p.observe(t+SAMPLE_INTERVAL,sample(50,2,1,160),true,true);
        assert_eq!(p.allowance(t+SAMPLE_INTERVAL,1),8);
        let weak=t+2*SAMPLE_INTERVAL;
        p.observe(weak,sample(100,4,2,160),true,true);
        assert_eq!(p.allowance(weak,1),1);
        p.sent(1);
        assert_eq!(p.allowance(weak,1),0);
        assert_eq!(p.allowance(weak+FILE_INTERVAL,1),1);
        // Original path drains if upstream reliable queue is near full.
        assert_eq!(p.allowance(weak+FILE_INTERVAL,UPSTREAM_RELIEF),8);
        for i in 1..=3{p.observe(weak+i*SAMPLE_INTERVAL,sample(100+50*i as u64,4,2,35),true,false);}
        assert_eq!(p.allowance(weak+3*SAMPLE_INTERVAL,1),8);
    }
    #[tokio::test(start_paused=true)]
    async fn actual_carrier_pump_weak_window_preserves_all_interactive_and_file_fifo(){
        use super::super::super::quic_candidate::appflow_v4::runtime::CarrierOut;
        let permit=RoutePermit::new([1;32],1,super::super::FlowPath::Quic);
        let (inbound,_in_rx)=mpsc::channel(16);
        let (_,health)=tokio::sync::watch::channel(None);
        let (to_actor,from_actor):(Vec<_>,Vec<_>)=(0..N).map(|_|mpsc::channel::<CarrierOut>(CLASS_QUEUE)).unzip();
        let channels=CarrierBridge{outbound:from_actor.try_into().ok().unwrap(),inbound,health};
        for class in CLASSES {
            for i in 0..4u8{
                assert!(to_actor[class.index()].try_send(CarrierOut{permit,class,wire:vec![i]}).is_ok());
            }
        }
        let (tx,mut received):(Vec<_>,Vec<_>)=(0..N).map(|_|mpsc::channel::<Vec<u8>>(CLASS_QUEUE)).unzip();
        let (_side_in,side_rx):(Vec<_>,Vec<_>)=(0..N).map(|_|mpsc::channel::<Result<BytesMut,io::Error>>(CLASS_QUEUE)).unzip();
        let side=ClassLane{
            tx:tx.try_into().ok().unwrap(),rx:side_rx.try_into().ok().unwrap(),
            priority_burst:0,measurement:None,
            file_pacer:FilePacer{weak:true,cap:1,..FilePacer::default()},
            video_pacer:FilePacer::default(),
            hold_file:false,task:tokio::spawn(std::future::pending::<()>())
        };
        let (primary_tx,_primary_out)=mpsc::channel(16);
        let (_primary_in,primary_rx)=mpsc::channel(16);
        let mut lane=Lane{tx:primary_tx,rx:primary_rx,control_tx:None,control_rx:None,
            control_burst:0,appflow:Some(side),task:tokio::spawn(std::future::pending::<()>())};
        let mut carrier=CarrierState::new(channels,permit);
        carrier.pump(&mut lane).unwrap();
        carrier.pump(&mut lane).unwrap(); // repeated busy actor loops, same 20ms
        for class in [Class::Control,Class::Input,Class::Audio,Class::Video]{
            let r=&mut received[class.index()];
            for i in 0..4u8{assert_eq!(r.try_recv().unwrap(),vec![i]);}
            assert!(r.try_recv().is_err());
        }
        let r=&mut received[Class::File.index()];
        assert_eq!(r.try_recv().unwrap(),vec![0]);
        assert!(r.try_recv().is_err());
        for i in 1..4u8{
            tokio::time::advance(FILE_INTERVAL).await;
            carrier.pump(&mut lane).unwrap();
            assert_eq!(r.try_recv().unwrap(),vec![i]);
        }
        assert!(r.try_recv().is_err());
    }

    #[test]
    fn interactive_backlog_with_sustained_delay_limits_bulk_before_loss(){
        let t=Instant::now();
        let mut p=FilePacer::default();
        let s=WireSample{sent:0,lost:0,congestion:0,rtt_ms:40,cwnd:64*1024};
        p.observe(t,s,true,false);
        for i in 1..=4{
            let at=t+i*SAMPLE_INTERVAL;
            p.observe(at,WireSample{sent:u64::from(i)*50,rtt_ms:150,..s},true,i>=3);
            assert_eq!(p.allowance(at,1),if i==4{1}else{8});
        }
    }

    #[test]
    fn idle_counter_reset_and_single_loss_do_not_restrict_bulk(){
        let t=Instant::now();
        let mut p=FilePacer::default();
        let s=WireSample{sent:10,lost:0,congestion:0,rtt_ms:30,cwnd:64*1024};
        p.observe(t,s,true,false);
        p.observe(t+SAMPLE_INTERVAL,WireSample{lost:1,congestion:1,rtt_ms:200,..s},true,true);
        assert_eq!(p.allowance(t+SAMPLE_INTERVAL,1),8);
        p.observe(t+Duration::from_secs(5),s,true,true);
        assert_eq!(p.allowance(t+Duration::from_secs(5),1),8);
    }
}
