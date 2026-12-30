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
#[derive(Debug)] pub(super) struct PhysicalEnded;
impl std::fmt::Display for PhysicalEnded{fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{write!(f,"v4 physical carrier ended")}}
impl std::error::Error for PhysicalEnded{}

pub(super) struct ClassLane{
    tx:[mpsc::Sender<Vec<u8>>;N],
    rx:[mpsc::Receiver<Result<BytesMut,io::Error>>;N],
    priority_burst:usize,
    #[cfg(test)] hold_file:bool,
    task:tokio::task::JoinHandle<()>,
}
impl Drop for ClassLane{fn drop(&mut self){self.task.abort();}}
impl ClassLane{
    pub(super) fn start(lanes:AppFlowLanes)->Self{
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
        Self{tx:tx.try_into().ok().unwrap(),rx:rx.try_into().ok().unwrap(),task,priority_burst:0,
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
        for class in CLASSES{
            // Use individual authenticated QUIC class streams if present;
            // otherwise the retained single encrypted physical lane.
            let target=if let Some(side)=lane.appflow.as_ref(){&side.tx[class.index()]}else{&lane.tx};
            for _ in 0..BATCH_PER_CLASS{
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
