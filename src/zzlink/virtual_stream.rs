//! Application-transparent virtual
//! Stream. Each physical lane is independently encrypted; the logical
//! FramedStream has its own independent negotiated directional cipher and
//! never changes object/counters during cutover. The bridge is deliberately
//! below logical application framing, so fragmented messages survive route
//! changes and replay. Only the authenticated application owner can authorize
//! each new physical lane/epoch. Not advertised until real owner integration.
use bytes::{Bytes, BytesMut};
use hbb_common::{
    anyhow::{anyhow, bail},
    tcp::{FramedStream, KxTranscript},
    tokio::{
        self,
        io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, DuplexStream, ReadBuf, WriteHalf},
        sync::{mpsc, oneshot},
        time::{Duration, timeout,Instant},
    },
    ResultType, Stream,
};
use std::{collections::BTreeMap, io, pin::Pin, task::{Context, Poll},sync::{Arc,atomic::{AtomicBool,Ordering}}};

#[cfg(feature="zzlink-quic-experimental")]
#[path="quic_recovery.rs"]
mod quic_recovery;
#[cfg(feature="zzlink-ice-quic-experimental")]
#[path="initial_standby.rs"]
mod initial_standby;
#[cfg(feature="zzlink-ice-quic-experimental")]
pub(crate) use initial_standby::wrap_initial;
#[cfg(feature="zzlink-quic-experimental")]
#[path="quic_appflow_bridge.rs"]
mod appflow_bridge;
#[cfg(feature="zzlink-quic-experimental")]
use super::quic_candidate::appflow_v4::{Class as FlowClass,adapter::{Path as FlowPath,RoutePermit,carrier_identity,is_carrier},runtime::CarrierBridge};

const DOMAIN: &[u8] = b"ZZLink/VirtualStream/v1\0";
const HEAD: usize = DOMAIN.len() + 32 + 8 + 1 + 8 + 4;
const CHUNK: usize = 8 * 1024;
const WINDOW_FRAMES: usize = 16;
const WINDOW: usize = CHUNK * WINDOW_FRAMES;
const DUPLEX_CAPACITY: usize = 16 * 1024;
const MAX_EPOCHS: usize = 8;
const SEND_DEADLINE_MS: u64 = 1000;
type SessionId = [u8;32];

/// Existing DynTcpStream accepts this custom AsyncRead/Write object through
/// FramedStream::from. No public listener address, no masquerading as a
/// verified native TCP endpoint, no login or application session replacement.
struct AppPipe {
    io:DuplexStream,
    closed:Option<oneshot::Sender<()>>,
}
impl Drop for AppPipe {
    fn drop(&mut self) {
        if let Some(closed)=self.closed.take(){let _=closed.send(());}
    }
}
impl AsyncRead for AppPipe {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>)
        -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_read(cx,buf)
    }
}
impl AsyncWrite for AppPipe {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf:&[u8])
        -> Poll<io::Result<usize>> {
        Pin::new(&mut self.io).poll_write(cx,buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>,cx:&mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>,cx:&mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_shutdown(cx)
    }
}


#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Route { Relay, Direct }

#[derive(Debug, Clone, PartialEq, Eq)]
enum Payload { Data(Bytes), Ack, Control(u8) }
const READY:u8=1;
const PREPARE_DIRECT:u8=2;
const PREPARE_RELAY:u8=3;
const PREPARED:u8=4;
const COMMIT:u8=5;
const COMMITTED:u8=6;
const FALLBACK:u8=7;
const ABORT:u8=8;
const KEEPALIVE:u8=9;
const PROBE:u8=10;
const PONG:u8=11;
const REJECT:u8=12;
#[cfg(feature="zzlink-quic-experimental")]
const Q_PING:u8=13;
#[cfg(feature="zzlink-quic-experimental")]
const Q_PONG:u8=14;
fn control_shape(code:u8,seq:u64)->bool{
    #[cfg(feature="zzlink-quic-experimental")]
    if matches!(code,Q_PING|Q_PONG){return seq!=0;}
    (READY..=REJECT).contains(&code)&&seq==0
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Phase{Idle,Prepared(u64,Route),Committing(u64,Route)}
struct Coordination {
    leader:bool,enforce_options:bool,phase:Phase,phase_since:Instant,
    ready_sent_epoch:u64,peer_ready_epoch:u64,attempted:bool,fallback:bool,fallback_sent:bool,
    confirmed:Route,last_direct_rx:Instant,last_direct_ping:Instant,last_relay_ping:Instant,
    #[cfg(feature="zzlink-quic-experimental")]
    quic_quality:super::quic_quality::Quality,
    #[cfg(feature="zzlink-quic-experimental")]
    quic_report:(Instant,usize,usize),
    #[cfg(feature="zzlink-quic-experimental")]
    quic_ack_progress:quic_recovery::AckProgress,
    #[cfg(feature="zzlink-quic-experimental")]
    quic_phase_retry:quic_recovery::ControlRetry,
    #[cfg(feature="zzlink-quic-experimental")]
    quic_fallback_retry:quic_recovery::ControlRetry,
}
impl Coordination{
    fn new(leader:bool)->Self{
        let now=Instant::now();
        Self{leader,enforce_options:false,phase:Phase::Idle,phase_since:now,ready_sent_epoch:0,peer_ready_epoch:0,attempted:false,
            fallback:false,fallback_sent:false,confirmed:Route::Relay,last_direct_rx:now,last_direct_ping:now,last_relay_ping:now,
            #[cfg(feature="zzlink-quic-experimental")]
            quic_quality:super::quic_quality::Quality::new(now),
            #[cfg(feature="zzlink-quic-experimental")]
            quic_report:(now,0,0),
            #[cfg(feature="zzlink-quic-experimental")]
            quic_ack_progress:quic_recovery::AckProgress::default(),
            #[cfg(feature="zzlink-quic-experimental")]
            quic_phase_retry:quic_recovery::ControlRetry::default(),
            #[cfg(feature="zzlink-quic-experimental")]
            quic_fallback_retry:quic_recovery::ControlRetry::default()}
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Packet {
    epoch: u64,
    seq: u64,
    payload: Payload,
}

impl Packet {
    fn encode(&self, session:&SessionId) -> ResultType<Vec<u8>> {
        let (kind,data) = match &self.payload {
            Payload::Data(data) if !data.is_empty() && data.len() <= CHUNK => (1u8, data.as_ref()),
            Payload::Data(_) => bail!("invalid virtual stream chunk"),
            Payload::Ack => (2u8, b"".as_slice()),
            Payload::Control(code) if control_shape(*code,self.seq) => (3u8,std::slice::from_ref(code)),
            Payload::Control(_) => bail!("invalid virtual control"),
        };
        let mut out = Vec::with_capacity(HEAD + data.len());
        out.extend_from_slice(DOMAIN);
        out.extend_from_slice(session);
        out.extend_from_slice(&self.epoch.to_be_bytes());
        out.push(kind);
        out.extend_from_slice(&self.seq.to_be_bytes());
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(data);
        Ok(out)
    }

    fn decode(session:&SessionId, bytes:&[u8]) -> ResultType<Self> {
        if bytes.len() < HEAD || bytes.len() > HEAD+CHUNK || !bytes.starts_with(DOMAIN) {
            bail!("invalid virtual stream framing");
        }
        let mut input=&bytes[DOMAIN.len()..];
        if take::<32>(&mut input)? != *session { bail!("wrong virtual stream session"); }
        let epoch=u64::from_be_bytes(take(&mut input)?);
        let kind=take::<1>(&mut input)?[0];
        let seq=u64::from_be_bytes(take(&mut input)?);
        let n=u32::from_be_bytes(take(&mut input)?) as usize;
        if input.len()!=n { bail!("virtual stream length mismatch"); }
        let payload=match kind {
            1 if n>0 && n<=CHUNK => Payload::Data(Bytes::copy_from_slice(input)),
            2 if n==0 => Payload::Ack,
            3 if n==1 && control_shape(input[0],seq)=>Payload::Control(input[0]),
            _ => bail!("invalid virtual stream packet"),
        };
        Ok(Self{epoch,seq,payload})
    }
}
fn take<const N:usize>(input:&mut &[u8]) -> ResultType<[u8;N]> {
    if input.len()<N {bail!("short virtual stream packet");}
    let (part,tail)=input.split_at(N);
    *input=tail;
    Ok(part.try_into()?)
}

#[derive(Debug, Clone, Copy)]
struct Snapshot {
    active: Route,
    confirmed:Option<Route>,
    direct_ipv6:bool,
    direct_quic:bool,
    #[cfg(feature="zzlink-quic-experimental")]
    direct_appflow:bool,
    #[cfg(all(test,feature="zzlink-quic-experimental"))]
    appflow_file_queue:usize,
    #[cfg(feature="zzlink-quic-experimental")]
    quic_quality:(u64,u64),
    epoch: u64,
    relay_alive: bool,
    direct_alive: bool,
    can_attach:bool,
    pending_frames: usize,
    pending_bytes: usize,
    incoming_frames: usize,
    incoming_bytes: usize,
    relay_frames: u64,
    direct_frames: u64,
    replayed: u64,
    duplicate: u64,
}

enum Command {
    #[cfg(feature="zzlink-ice-quic-experimental")]
    StartStandby(mpsc::Sender<Command>),
    #[cfg(feature="zzlink-ice-quic-experimental")]
    InstallStandby(Stream,Box<Coordination>),
    // Test controller represents the verified control-plane permit. No
    // automatic fallback to another peer, unauthorized lane, or future epoch.
    Attach(Stream,bool,bool,oneshot::Sender<ResultType<()>>),
    Prepare(Route,u64,oneshot::Sender<ResultType<()>>),
    Activate(u64,oneshot::Sender<ResultType<()>>),
    DropLane(Route,oneshot::Sender<()>),
    HoldAcks(bool,oneshot::Sender<()>),
    Snapshot(oneshot::Sender<Snapshot>),
    #[cfg(feature="zzlink-quic-experimental")]
    AttachAppFlow(RoutePermit,CarrierBridge,oneshot::Sender<ResultType<()>>),
    #[cfg(all(test,feature="zzlink-quic-experimental"))]
    HoldAppFlowFile(bool,oneshot::Sender<()>),
}

#[derive(Clone)]
pub struct BridgeHandle(mpsc::Sender<Command>,Arc<AtomicBool>,Arc<std::sync::Mutex<Option<SessionId>>>,Arc<std::sync::OnceLock<super::session_diagnostics::Trace>>);
impl BridgeHandle {
    pub(crate) fn set_trace(&self,trace:super::session_diagnostics::Trace){let _=self.3.set(trace);}
    pub(super) fn trace_event(&self,protocol:super::session_diagnostics::Protocol,stage:super::session_diagnostics::Stage,round:u32,ms:Option<u32>){if let Some(t)=self.3.get(){t.emit(protocol,stage,round,ms);}}
    pub(crate) fn authorize(&self,owner:SessionId)->ResultType<()>{
        if owner==[0;32]{bail!("invalid authorized bridge owner");}
        let mut binding=self.2.lock().map_err(|_|anyhow!("bridge owner binding unavailable"))?;
        if binding.is_some_and(|bound|bound!=owner){bail!("bridge owner already bound");}
        *binding=Some(owner);self.1.store(true,Ordering::Release);Ok(())
    }
    pub(crate) fn revoke(&self){self.1.store(false,Ordering::Release);}
    pub(crate) fn owner_active(&self)->bool{self.1.load(Ordering::Acquire)&&!self.0.is_closed()}
    pub(crate) async fn confirmed_route(&self)->Option<Route>{
        let (tx,rx)=oneshot::channel();
        self.0.send(Command::Snapshot(tx)).await.ok()?;
        rx.await.ok()?.confirmed
    }
    #[cfg(feature="zzlink-quic-experimental")]
    pub(super) async fn quic_route_state(&self)->Option<(Route,u64,bool,bool)>{
        let (tx,rx)=oneshot::channel();
        self.0.send(Command::Snapshot(tx)).await.ok()?;
        let s=rx.await.ok()?;
        Some((s.confirmed?,s.epoch,s.direct_quic,s.can_attach))
    }
    #[cfg(feature="zzlink-quic-experimental")]
    pub(super) async fn appflow_permit(&self,owner:SessionId)->Option<(RoutePermit,Arc<AtomicBool>)>{
        if owner==[0;32]||!self.owner_active()||self.2.lock().ok().and_then(|b|*b)!=Some(owner){return None;}
        let (tx,rx)=oneshot::channel();
        self.0.send(Command::Snapshot(tx)).await.ok()?;
        let s=rx.await.ok()?;
        if s.confirmed!=Some(Route::Direct)||!s.direct_appflow{return None;}
        Some((RoutePermit::new(owner,s.epoch,FlowPath::Quic),self.1.clone()))
    }
    #[cfg(feature="zzlink-quic-experimental")]
    pub(super) async fn attach_appflow(&self,permit:RoutePermit,channels:CarrierBridge)->ResultType<()>{
        let (tx,rx)=oneshot::channel();self.0.send(Command::AttachAppFlow(permit,channels,tx)).await?;rx.await??;Ok(())
    }    #[cfg(all(test,feature="zzlink-quic-experimental"))]
    async fn fixture_hold_appflow_file(&self,hold:bool){
        let (tx,rx)=oneshot::channel();self.0.send(Command::HoldAppFlowFile(hold,tx)).await.unwrap();rx.await.unwrap();
    }    pub(super) async fn can_attach_candidate(&self)->bool{
        let (tx,rx)=oneshot::channel();
        if self.0.send(Command::Snapshot(tx)).await.is_err(){return false;}
        rx.await.map(|s|s.can_attach).unwrap_or(false)
    }
    pub(crate) async fn confirmed_route_details(&self)->Option<(Route,bool,bool,u64)>{
        let (tx,rx)=oneshot::channel();
        self.0.send(Command::Snapshot(tx)).await.ok()?;
        let snapshot=rx.await.ok()?;
        Some((snapshot.confirmed?,snapshot.direct_ipv6,snapshot.direct_quic,snapshot.epoch))
    }

    pub(crate) async fn attach(&self, candidate:Stream)->ResultType<()> {
        self.attach_transport(candidate,false).await
    }
    pub(super) async fn attach_transport(&self, candidate:Stream,quic:bool)->ResultType<()> {
        let (tx,rx)=oneshot::channel();
        let ipv6=candidate.webrtc_remote_ipv6().await.unwrap_or(false);
        self.0.send(Command::Attach(candidate,ipv6,quic,tx)).await?;
        rx.await??;
        Ok(())
    }
    pub(crate) async fn prepare(&self, route:Route,epoch:u64) -> ResultType<()> {
        let (tx,rx)=oneshot::channel();
        self.0.send(Command::Prepare(route,epoch,tx)).await?;
        rx.await??;
        Ok(())
    }
    pub(crate) async fn activate(&self, epoch:u64) -> ResultType<()> {
        let (tx,rx)=oneshot::channel();
        self.0.send(Command::Activate(epoch,tx)).await?;
        rx.await??;
        Ok(())
    }
    async fn drop_lane(&self, route:Route) {
        let (tx,rx)=oneshot::channel();
        self.0.send(Command::DropLane(route,tx)).await.unwrap();
        rx.await.unwrap();
    }
    async fn hold_acks(&self,hold:bool) {
        let (tx,rx)=oneshot::channel();
        self.0.send(Command::HoldAcks(hold,tx)).await.unwrap();
        rx.await.unwrap();
    }
    async fn snapshot(&self)->Snapshot {
        let (tx,rx)=oneshot::channel();
        self.0.send(Command::Snapshot(tx)).await.unwrap();
        rx.await.unwrap()
    }
}

const LANE_QUEUE:usize=64;
#[cfg(feature="zzlink-quic-experimental")]
const CONTROL_QUEUE:usize=32;
#[cfg(feature="zzlink-quic-experimental")]
const CONTROL_BURST:usize=8;
struct Lane {
    tx:mpsc::Sender<Vec<u8>>,
    rx:mpsc::Receiver<Result<BytesMut,io::Error>>,
    #[cfg(feature="zzlink-quic-experimental")]
    control_tx:Option<mpsc::Sender<Vec<u8>>>,
    #[cfg(feature="zzlink-quic-experimental")]
    control_rx:Option<mpsc::Receiver<Result<BytesMut,io::Error>>>,
    #[cfg(feature="zzlink-quic-experimental")]
    control_burst:usize,
    #[cfg(feature="zzlink-quic-experimental")]
    appflow:Option<appflow_bridge::ClassLane>,
    task:tokio::task::JoinHandle<()>,
}
impl Drop for Lane {
    fn drop(&mut self){self.task.abort();}
}
impl Lane {
    fn spawn(mut stream:Stream)->Self {
        stream.set_send_timeout(SEND_DEADLINE_MS);
        stream.set_max_packet_length((HEAD+CHUNK+64).max(24*1024));
        let (tx,mut outbound)=mpsc::channel::<Vec<u8>>(LANE_QUEUE);
        let (inbound,rx)=mpsc::channel(LANE_QUEUE);
        let task=tokio::spawn(async move {
            let _rtc_guard=crate::rtc_signaling::RtcGuard::for_stream(&stream);
            loop {
                tokio::select!{
                    data=outbound.recv()=>{
                        let Some(data)=data else {break;};
                        // A stalled or uncertain physical send may only kill its own
                        // lane, never block the other lane or the logical owner.
                        if !matches!(timeout(Duration::from_millis(SEND_DEADLINE_MS),stream.send_raw(data)).await,Ok(Ok(()))){break;}
                    }
                    packet=stream.next()=>{
                        match packet{
                            Some(Ok(bytes))=>if inbound.send(Ok(bytes)).await.is_err(){break;},
                            Some(Err(error))=>{let _=inbound.send(Err(error)).await;break;},
                            None=>break,
                        }
                    }
                }
            }
        });
        Self{tx,rx,task,
            #[cfg(feature="zzlink-quic-experimental")] control_tx:None,
            #[cfg(feature="zzlink-quic-experimental")] control_rx:None,
            #[cfg(feature="zzlink-quic-experimental")] control_burst:0,
            #[cfg(feature="zzlink-quic-experimental")] appflow:None,
        }
    }

    /// Actual negotiated QUIC v3 has an exporter-bound second stream for
    /// bridge ACK and control only. Both directions and both classes progress
    /// independently; if either physical stream fails, close the lane as a
    /// unit and let the existing authorized route replay recover.
    #[cfg(feature="zzlink-quic-experimental")]
    fn spawn_quic(mut stream:Stream)->Self {
        stream.set_max_packet_length((HEAD+CHUNK+64).max(24*1024));
        let Stream::Tcp(primary)=&mut stream else{return Self::spawn(stream);};
        if !primary.is_secured(){return Self::spawn(stream);}
        let side=super::quic_candidate::take_control_stream(primary);
        let measurement=super::quic_candidate::measured_connection(primary);
        let appflow=super::quic_candidate::take_appflow_streams(primary)
            .map(|lanes|appflow_bridge::ClassLane::start(lanes,measurement));
        let (tx,outbound)=mpsc::channel::<Vec<u8>>(LANE_QUEUE);
        let (inbound,rx)=mpsc::channel(LANE_QUEUE);
        if let Some(mut side)=side {
            // Control record is at most HEAD+one byte before encryption.
            // Independent bounded channels prevent data-plane queue HOL.
            side.codec_mut().set_max_packet_length(HEAD+64);
            let (control_tx,control_outbound)=mpsc::channel::<Vec<u8>>(CONTROL_QUEUE);
            let (control_inbound,control_rx)=mpsc::channel(CONTROL_QUEUE);
            let task=tokio::spawn(async move {
                let Stream::Tcp(primary)=&mut stream else{return;};
                tokio::select!{
                    _=Self::drive_quic(primary,outbound,inbound,Some(false))=>{},
                    _=Self::drive_quic(&mut side,control_outbound,control_inbound,Some(true))=>{},
                }
            });
            hbb_common::log::info!("ZZLink QUIC lane: independently keyed control stream admitted");
            return Self{tx,rx,task,control_tx:Some(control_tx),control_rx:Some(control_rx),control_burst:0,appflow};
        }
        // Legacy owner/2 or a fixture without concrete QUIC transport:
        // preserve the original single-stream full-duplex wire.
        let task=tokio::spawn(async move{
            let Stream::Tcp(primary)=&mut stream else{return;};
            Self::drive_quic(primary,outbound,inbound,None).await;
        });
        Self{tx,rx,task,control_tx:None,control_rx:None,control_burst:0,appflow}
    }

    #[cfg(feature="zzlink-quic-experimental")]
    async fn drive_quic(stream:&mut FramedStream,mut outbound:mpsc::Receiver<Vec<u8>>,
        inbound:mpsc::Sender<Result<BytesMut,io::Error>>,expected_control:Option<bool>){
        use hbb_common::futures::{SinkExt,StreamExt};
        let FramedStream(framed,_,Some(key),_)=stream else{return;};
        let mut outbound_key=key.clone();
        let mut inbound_key=key.clone();
        let (mut sink,mut source)=framed.split();
        let send=async {
            while let Some(data)=outbound.recv().await {
                if expected_control.is_some_and(|v|transport_control_class(&data)!=Some(v)){
                    hbb_common::log::warn!("ZZLink QUIC lane: wrong outbound stream class");
                    break;
                }
                let encrypted=Bytes::from(outbound_key.enc(&data));
                if !matches!(timeout(Duration::from_millis(SEND_DEADLINE_MS),sink.send(encrypted)).await,Ok(Ok(()))){
                    hbb_common::log::info!("ZZLink QUIC lane: framed send failed or timed out");
                    break;
                }
            }
        };
        let receive=async {
            while let Some(packet)=source.next().await {
                let decoded=packet.and_then(|mut bytes|{
                    inbound_key.dec(&mut bytes)?;
                    if expected_control.is_some_and(|v|transport_control_class(&bytes)!=Some(v)){
                        return Err(io::Error::new(io::ErrorKind::InvalidData,"QUIC wrong inbound stream class"));
                    }
                    Ok(bytes)
                });
                let failed=decoded.is_err();
                if inbound.send(decoded).await.is_err(){break;}
                if failed{
                    hbb_common::log::info!("ZZLink QUIC lane: framed receive failed");
                    break;
                }
            }
        };
        // Cancel the other direction on closure. Never retry an uncertain
        // encrypted frame on the same physical stream/key.
        tokio::select!{_=send=>{},_=receive=>{}}
    }
}
/// Classify only authenticated virtual packet envelope types. Never inspect
/// or reorder opaque application payload bytes. Full session, epoch,
/// sequence and length validation still happens in Packet::decode.
#[cfg(feature="zzlink-quic-experimental")]
fn transport_control_class(bytes:&[u8])->Option<bool>{
    if is_carrier(bytes){return Some(false);}
    if bytes.len()<HEAD||bytes.len()>HEAD+CHUNK||!bytes.starts_with(DOMAIN){return None;}
    match bytes[DOMAIN.len()+32+8]{1=>Some(false),2|3=>Some(true),_=>None}
}

struct Bridge {
    #[cfg(feature="zzlink-ice-quic-experimental")]
    initial:Option<initial_standby::Pending>,
    session:SessionId,
    authorization:Arc<AtomicBool>,
    owner_binding:Arc<std::sync::Mutex<Option<SessionId>>>,diag:Arc<std::sync::OnceLock<super::session_diagnostics::Trace>>,
    coordination:Option<Coordination>,
    relay:Option<Lane>,
    direct:Option<Lane>,
    direct_ipv6:bool,
    direct_quic:bool,
    repeat_allowed:bool,
    #[cfg(feature="zzlink-quic-experimental")]
    carrier:Option<appflow_bridge::CarrierState>,
    // Epoch mapping retained through the short lab session, bounded. Old
    // authorized receive lanes remain valid while sends use the new permit.
    // Production needs negotiated retirement after cumulative sequence ACKs.
    routes:Vec<Route>,
    active_epoch:usize,
    pending:BTreeMap<u64,Bytes>,
    incoming:BTreeMap<u64,Bytes>,
    next_send:u64,
    acked:u64,
    next_recv:u64,
    write_offset:usize,
    hold_acks:bool,
    relay_frames:u64,
    direct_frames:u64,
    replayed:u64,
    duplicate:u64,
}
impl Bridge {
    fn new(session:SessionId, relay:Stream,direct:Option<Stream>)->ResultType<Self> {
        if !relay.is_secured() || direct.as_ref().map(|s|!s.is_secured()).unwrap_or(false) {
            bail!("virtual bridge physical lanes must be encrypted");
        }
        Ok(Self{
            session,authorization:Arc::new(AtomicBool::new(false)),owner_binding:Arc::new(std::sync::Mutex::new(None)),diag:Arc::new(std::sync::OnceLock::new()),coordination:None,relay:Some(Lane::spawn(relay)),direct:direct.map(Lane::spawn),direct_ipv6:false,direct_quic:false,repeat_allowed:false,
            #[cfg(feature="zzlink-quic-experimental")] carrier:None,
            #[cfg(feature="zzlink-ice-quic-experimental")] initial:None,
            routes:vec![Route::Relay],active_epoch:0,
            pending:BTreeMap::new(),incoming:BTreeMap::new(),
            next_send:0,acked:0,next_recv:0,write_offset:0,hold_acks:false,
            relay_frames:0,direct_frames:0,replayed:0,duplicate:0,
        })
    }

    fn trace_route(&self,route:Route){use super::session_diagnostics::{Protocol,Stage};if let Some(t)=self.diag.get(){let (proto,stage)=if route==Route::Direct{(if self.direct_quic{Protocol::Quic}else{Protocol::WebRtc},Stage::ConfirmedRoute)}else{(Protocol::Unknown,Stage::RelayFallback)};t.emit(proto,stage,self.epoch().min(u32::MAX as u64)as u32,None);}}
    fn active(&self) -> Route { self.routes[self.active_epoch] }
    fn epoch(&self)->u64 { self.active_epoch as u64 }
    fn lane(&mut self,route:Route)->&mut Option<Lane>{
        match route {Route::Relay=>&mut self.relay,Route::Direct=>&mut self.direct}
    }
    fn alive(&self,route:Route)->bool {
        match route {Route::Relay=>self.relay.is_some(),Route::Direct=>self.direct.is_some()}
    }
    fn snapshot(&self)->Snapshot {
        Snapshot{
            active:self.active(),confirmed:match self.coordination.as_ref(){
                Some(c) if c.confirmed==self.active() && self.alive(self.active())=>Some(c.confirmed),
                None if self.alive(self.active())=>Some(self.active()),
                _=>None,
            },direct_ipv6:self.direct_ipv6,direct_quic:self.direct_quic,
            #[cfg(feature="zzlink-quic-experimental")]
            direct_appflow:self.direct.as_ref().is_some_and(|l|l.appflow.is_some()),
            #[cfg(all(test,feature="zzlink-quic-experimental"))]
            appflow_file_queue:self.direct.as_ref().and_then(|l|l.appflow.as_ref()).map_or(0,|a|a.file_queue_used()),
            #[cfg(feature="zzlink-quic-experimental")]
            quic_quality:self.coordination.as_ref().map(|c|c.quic_quality.metrics()).unwrap_or_default(),
            epoch:self.epoch(),relay_alive:self.relay.is_some(),
            direct_alive:self.direct.is_some(),can_attach:self.candidate_slot_available(),pending_frames:self.pending.len(),
            pending_bytes:self.pending.values().map(Bytes::len).sum(),
            incoming_frames:self.incoming.len(),incoming_bytes:self.incoming.values().map(Bytes::len).sum(),
            relay_frames:self.relay_frames,direct_frames:self.direct_frames,
            replayed:self.replayed,duplicate:self.duplicate,
        }
    }

    fn candidate_slot_available(&self)->bool{
        self.relay.is_some()&&self.direct.is_none()&&self.active()==Route::Relay
            &&self.coordination.as_ref().map_or(true,|c|c.confirmed==Route::Relay&&c.phase==Phase::Idle)
            &&(self.epoch()==0||self.repeat_allowed)
            &&self.epoch().saturating_add(2)<MAX_EPOCHS as u64
    }
    async fn send_packet(&mut self,route:Route,packet:Packet)->bool {
        #[cfg(feature="zzlink-quic-experimental")]
        let control=!matches!(&packet.payload,Payload::Data(_));
        let encoded=match packet.encode(&self.session) {Ok(data)=>data,Err(_)=>return false};
        let lane=self.lane(route);
        let Some(stream)=lane.as_mut() else {return false;};
        #[cfg(feature="zzlink-quic-experimental")]
        let target=if control{stream.control_tx.as_ref().unwrap_or(&stream.tx)}else{&stream.tx};
        #[cfg(not(feature="zzlink-quic-experimental"))]
        let target=&stream.tx;
        if target.try_send(encoded).is_err() {
            // A timed-out encrypted send has an uncertain wire outcome;
            // never reuse that lane's encryption counters. Retain the
            // logical sequence bytes for a coordinated replay on another lane.
            lane.take();
            if self.direct_quic {
                hbb_common::log::info!("ZZLink QUIC lane: outbound queue unavailable route={:?}",route);
            }
            return false;
        }
        true
    }

    async fn send_data(&mut self,seq:u64,data:Bytes,replay:bool) {
        let route=self.active();
        if self.send_packet(route,Packet{epoch:self.epoch(),seq,payload:Payload::Data(data)}).await {
            match route {Route::Relay=>self.relay_frames+=1,Route::Direct=>self.direct_frames+=1}
            if replay {self.replayed+=1;}
        }
    }

    async fn send_ack(&mut self) {
        if self.hold_acks {return;}
        // ACKs may use the last authorized epoch of a live lane (including
        // the relay during a failed candidate). This does not change the
        // active application send route.
        let candidate=self.routes[..=self.active_epoch].iter().enumerate().rev()
            .find(|(_,r)|self.alive(**r)).map(|(i,r)|(i as u64,*r));
        if let Some((epoch,route))=candidate {
            self.send_packet(route,Packet{epoch,seq:self.next_recv,payload:Payload::Ack}).await;
        }
    }

    // First make the authenticated new epoch receivable without sending.
    // Production control-plane mutual prepare/commit establishes this on
    // both endpoints before either is permitted to activate its send lane.
    fn prepare(&mut self,route:Route,epoch:u64)->ResultType<()> {
        if epoch != self.routes.len() as u64 || self.routes.len()>=MAX_EPOCHS
            || self.routes.len()!=self.active_epoch+1
            || !self.alive(route) || route==self.active() {
            bail!("invalid virtual route prepare");
        }
        self.routes.push(route);
        Ok(())
    }

    async fn activate(&mut self,epoch:u64)->ResultType<()> {
        if self.active_epoch.checked_add(1).map(|i|i as u64)!=Some(epoch) {
            bail!("invalid virtual route activation epoch");
        }
        let route=*self.routes.get(epoch as usize).ok_or_else(||anyhow!("virtual route not prepared"))?;
        if !self.alive(route) {bail!("prepared route unavailable");}
        self.activate_prepared(epoch).await
    }

    async fn activate_prepared(&mut self,epoch:u64)->ResultType<()>{
        if self.active_epoch.checked_add(1).map(|i|i as u64)!=Some(epoch) || self.routes.get(epoch as usize).is_none(){
            bail!("invalid prepared activation");
        }
        self.active_epoch=epoch as usize;
        let route=self.active();
        // Replay only cumulative-unacknowledged logical byte chunks with
        // their original sequence and contents, under the newly permitted
        // physical cipher/epoch. Receiver suppresses duplicate delivery.
        let replay:Vec<_>=self.pending.iter().map(|(seq,data)|(*seq,data.clone())).collect();
        for (seq,data) in replay {self.send_data(seq,data,true).await;}
        if !self.alive(route) && self.coordination.is_none() {bail!("candidate failed during replay");}
        if let Some(c)=self.coordination.as_mut(){
            #[cfg(feature="zzlink-quic-experimental")]
            {
                c.quic_ack_progress.reset();
                c.quic_fallback_retry=quic_recovery::ControlRetry::default();
            }
            if route==Route::Direct{c.last_direct_rx=Instant::now();}
            else if self.repeat_allowed{
                c.ready_sent_epoch=0;c.peer_ready_epoch=0;c.attempted=false;
                c.fallback=false;c.fallback_sent=false;
            }
        }
        self.send_ack().await;
        Ok(())
    }

    #[cfg(feature="zzlink-quic-experimental")]
    fn receive_appflow(&mut self,route:Route,physical:FlowClass,bytes:BytesMut)->ResultType<()>{
        let (_,epoch)=carrier_identity(&bytes)?;
        if usize::try_from(epoch).ok().and_then(|i|self.routes.get(i))!=Some(&route){
            bail!("v4 carrier route epoch not prepared");
        }
        let Some(carrier)=self.carrier.as_mut()else{bail!("v4 carrier before owner activation");};
        let future=epoch>carrier.permit().epoch();
        carrier.inbound(physical,bytes,future)?;
        if route==Route::Direct&&!future{if let Some(c)=self.coordination.as_mut(){c.last_direct_rx=Instant::now();}}
        Ok(())
    }
    #[cfg(feature="zzlink-quic-experimental")]
    fn pump_appflow(&mut self)->ResultType<()>{
        if self.carrier.is_none(){return Ok(());}
        let route=self.active();let epoch=self.epoch();
        let confirmed=self.coordination.as_ref().map_or(self.alive(route),|c|c.confirmed==route&&self.alive(route));
        if !confirmed{return Ok(());}
        let path=if route==Route::Relay{FlowPath::Relay}else if self.direct.as_ref().is_some_and(|l|l.appflow.is_some()){FlowPath::Quic}else{FlowPath::Shared};
        let carrier=self.carrier.as_mut().unwrap();
        if epoch>carrier.permit().epoch(){carrier.route_changed(RoutePermit::new(carrier.permit().session(),epoch,path))?;}
        let lane=match route{Route::Relay=>self.relay.as_mut(),Route::Direct=>self.direct.as_mut()};
        if let Some(lane)=lane{carrier.pump(lane)?;}Ok(())
    }    async fn receive(&mut self,route:Route,bytes:BytesMut)->ResultType<()> {
        #[cfg(feature="zzlink-quic-experimental")]
        if is_carrier(&bytes){
            if route==Route::Direct&&self.direct.as_ref().is_some_and(|l|l.appflow.is_some()){
                bail!("v4 class carrier arrived on primary QUIC lane");
            }
            return self.receive_appflow(route,FlowClass::Control,bytes);
        }
        let packet=Packet::decode(&self.session,&bytes)?;
        if let Payload::Control(code)=packet.payload {return self.control_receive(route,packet.epoch,code,packet.seq).await;}
        if usize::try_from(packet.epoch).ok().and_then(|epoch|self.routes.get(epoch))!=Some(&route) {
            bail!("uncommitted virtual stream epoch or lane");
        }
        if route==Route::Direct {if let Some(c)=self.coordination.as_mut(){c.last_direct_rx=Instant::now();}}
        match packet.payload {
            Payload::Control(_)=>unreachable!(),
            Payload::Ack=>{
                if packet.seq>self.next_send {bail!("impossible cumulative ACK");}
                if packet.seq>self.acked {
                    self.acked=packet.seq;
                    self.pending.retain(|seq,_|*seq>=self.acked);
                }
            }
            Payload::Data(data)=>{
                if packet.seq<self.next_recv {
                    self.duplicate+=1;
                    self.send_ack().await;
                    return Ok(());
                }
                if let Some(existing)=self.incoming.get(&packet.seq) {
                    if existing!=&data {bail!("conflicting virtual byte replay");}
                    self.duplicate+=1;
                    return Ok(());
                }
                let bytes=self.incoming.values().map(Bytes::len).sum::<usize>();
                if packet.seq-self.next_recv>=WINDOW_FRAMES as u64
                    || self.incoming.len()>=WINDOW_FRAMES || bytes>WINDOW-data.len() {
                    bail!("virtual stream receive window exceeded");
                }
                self.incoming.insert(packet.seq,data);
            }
        }
        Ok(())
    }

    fn phase(&self)->Phase{self.coordination.as_ref().map(|c|c.phase).unwrap_or(Phase::Idle)}
    fn phase_set(&mut self,phase:Phase){
        if let Some(c)=self.coordination.as_mut(){
            let now=Instant::now();
            #[cfg(feature="zzlink-quic-experimental")]
            if c.phase!=phase {
                // Retry budget belongs to the exact phase/epoch. Repeating
                // an idempotent COMMIT never renews its own budget.
                c.quic_phase_retry.begin(now.into_std());
            }
            c.phase=phase;c.phase_since=now;
        }
    }
    fn phase_retry_due(&self,now:Instant)->bool{
        let c=self.coordination.as_ref().unwrap();
        #[cfg(feature="zzlink-quic-experimental")]
        if self.direct_quic {
            return c.quic_phase_retry.state(now.into_std())==quic_recovery::Retry::Due;
        }
        now.duration_since(c.phase_since)>Duration::from_secs(3)
    }
    fn phase_retry_exhausted(&self,#[allow(unused_variables)] now:Instant)->bool{
        #[cfg(feature="zzlink-quic-experimental")]
        if self.direct_quic {
            return self.coordination.as_ref().unwrap().quic_phase_retry.state(now.into_std())==quic_recovery::Retry::Exhausted;
        }
        false
    }
    fn phase_retry_record(&mut self,phase:Phase,#[allow(unused_variables)] now:Instant){
        #[cfg(feature="zzlink-quic-experimental")]
        if self.direct_quic {self.coordination.as_mut().unwrap().quic_phase_retry.record(now.into_std());}
        self.phase_set(phase);
    }
    async fn control_send(&mut self,lane:Route,epoch:u64,code:u8)->bool{
        self.send_packet(lane,Packet{epoch,seq:0,payload:Payload::Control(code)}).await
    }
    fn abandon_direct(&mut self,epoch:u64){
        if self.routes.len()==self.active_epoch+2 && self.routes.last()==Some(&Route::Direct)
            && epoch==self.epoch()+1 {self.routes.pop();}
        self.direct.take();
        if let Some(c)=self.coordination.as_mut(){c.attempted=true;c.phase=Phase::Idle;c.phase_since=Instant::now();}
    }
    #[cfg(feature="zzlink-quic-experimental")]
    async fn quality_send(&mut self,lane:Route,epoch:u64,code:u8,seq:u64)->bool{
        self.send_packet(lane,Packet{epoch,seq,payload:Payload::Control(code)}).await
    }
    async fn control_receive(&mut self,lane:Route,epoch:u64,code:u8,#[allow(unused_variables)] seq:u64)->ResultType<()>{
        #[cfg(feature="zzlink-quic-experimental")]
        if matches!(code,Q_PING|Q_PONG){
            if !self.direct_quic || epoch!=self.epoch() || self.active()!=Route::Direct{return Ok(());}
            let Some(c)=self.coordination.as_mut()else{return Ok(());};
            let now=Instant::now();
            if lane==Route::Direct{c.last_direct_rx=now;}
            if code==Q_PONG{
                let channel=if lane==Route::Direct{super::quic_quality::Lane::Direct}else{super::quic_quality::Lane::Relay};
                c.quic_quality.pong(channel,seq,now);
            }else{self.quality_send(lane,epoch,Q_PONG,seq).await;}
            return Ok(());
        }
        let leader=self.coordination.as_ref().ok_or_else(||anyhow!("unnegotiated bridge control"))?.leader;
        if lane==Route::Direct{
            if !matches!(code,PROBE|PONG)||self.routes.get(epoch as usize)!=Some(&Route::Direct){bail!("invalid direct lane control");}
            self.coordination.as_mut().unwrap().last_direct_rx=Instant::now();
            if code==PROBE{self.control_send(Route::Direct,epoch,PONG).await;}
            return Ok(());
        }
        let phase=self.phase();
        match code{
            KEEPALIVE=>{},
            READY if epoch==self.epoch().saturating_add(1)&&(epoch==1||self.repeat_allowed)=>{
                self.coordination.as_mut().unwrap().peer_ready_epoch=epoch;
            }
            PREPARE_DIRECT|PREPARE_RELAY if !leader=>{
                let route=if code==PREPARE_DIRECT{Route::Direct}else{Route::Relay};
                if phase==Phase::Prepared(epoch,route){
                    self.control_send(Route::Relay,epoch,PREPARED).await;
                }else if phase==Phase::Idle && epoch==self.epoch()+1 && self.alive(route)
                    && (route==Route::Relay || self.authorization.load(Ordering::Acquire)) {
                    self.prepare(route,epoch)?;
                    self.phase_set(Phase::Prepared(epoch,route));
                    self.control_send(Route::Relay,epoch,PREPARED).await;
                }else if route==Route::Direct && epoch==self.epoch()+1{
                    self.control_send(Route::Relay,epoch,REJECT).await;
                }
            }
            PREPARED if leader=>{
                if let Phase::Prepared(expected,route)=phase{
                    if epoch==expected{
                        if route==Route::Direct && (!self.alive(route)||!self.authorization.load(Ordering::Acquire)){
                            self.control_send(Route::Relay,epoch,ABORT).await;
                            self.abandon_direct(epoch);
                        }else if self.control_send(Route::Relay,epoch,COMMIT).await{
                            self.activate_prepared(epoch).await?;
                            self.phase_set(Phase::Committing(epoch,route));
                        }
                    }
                }
            }
            COMMIT if !leader=>{
                if let Phase::Prepared(expected,route)=phase {
                    if epoch==expected{
                        self.activate_prepared(epoch).await?;
                        self.coordination.as_mut().unwrap().confirmed=route;self.trace_route(route);
                        self.phase_set(Phase::Idle);
                        if route==Route::Relay{self.direct.take();}
                        self.control_send(Route::Relay,epoch,COMMITTED).await;
                    }
                }else if epoch==self.epoch(){
                    // Idempotent retransmission of a commit already applied.
                    self.control_send(Route::Relay,epoch,COMMITTED).await;
                }
            }
            COMMITTED if leader=>{
                if let Phase::Committing(expected,route)=phase {
                    if epoch==expected{
                        self.coordination.as_mut().unwrap().confirmed=route;self.trace_route(route);
                        self.phase_set(Phase::Idle);
                        if route==Route::Relay{self.direct.take();}
                    }
                }
            }
            ABORT if !leader=>{
                if phase==Phase::Prepared(epoch,Route::Direct)||epoch==self.epoch()+1{self.abandon_direct(epoch);}
            }
            REJECT if leader=>{
                if phase==Phase::Prepared(epoch,Route::Direct){
                    self.control_send(Route::Relay,epoch,ABORT).await;
                    self.abandon_direct(epoch);
                }
            }
            FALLBACK if leader=>{
                if epoch==self.epoch()&&self.active()==Route::Direct{self.coordination.as_mut().unwrap().fallback=true;}
            }
            _=>{}, // stale or out-of-order control cannot grant an epoch.
        }
        Ok(())
    }
    async fn drive_control(&mut self)->ResultType<()>{
        let Some(c)=self.coordination.as_ref() else{return Ok(());};
        let now=Instant::now();let leader=c.leader;
        let old_allowed=if leader{crate::zzlink::bootstrap::host_requested()}else{crate::zzlink::bootstrap::controller_available()};
        #[cfg(feature="zzlink-quic-experimental")]
        let path_allowed=if self.direct_quic {
            if leader{super::quic_candidate::host_enabled()}else{super::quic_candidate::controller_enabled()}
        }else{old_allowed};
        #[cfg(not(feature="zzlink-quic-experimental"))]
        let path_allowed=old_allowed;
        let allowed=self.authorization.load(Ordering::Acquire)&&(!c.enforce_options||path_allowed);
        if !allowed && self.direct.is_some(){self.direct.take();}
        if self.relay.is_some() && now.duration_since(c.last_relay_ping)>=Duration::from_secs(15){
            self.coordination.as_mut().unwrap().last_relay_ping=now;
            self.control_send(Route::Relay,self.epoch(),KEEPALIVE).await;
        }
        let upcoming=self.epoch().saturating_add(1);
        if self.direct.is_some() && allowed && self.active()==Route::Relay && self.phase()==Phase::Idle
            && self.coordination.as_ref().unwrap().confirmed==Route::Relay
            && (upcoming==1||self.repeat_allowed)
            && self.coordination.as_ref().unwrap().ready_sent_epoch!=upcoming{
            if self.control_send(Route::Relay,upcoming,READY).await{
                self.coordination.as_mut().unwrap().ready_sent_epoch=upcoming;
            }
        }
        #[cfg(feature="zzlink-quic-experimental")]
        if self.direct_quic && self.active()==Route::Direct && self.direct.is_some(){
            let epoch=self.epoch();
            let pending=!self.pending.is_empty();
            let c=self.coordination.as_mut().unwrap();
            if c.confirmed==Route::Direct {
                // Pending bytes without an advancing cumulative ACK reveal
                // one-way/application delivery stalls even while reverse
                // control traffic makes the authenticated direct lane live.
                c.quic_ack_progress.observe(now.into_std(),epoch,self.acked,pending);
                let verified=self.relay.is_some()&&c.quic_quality.fresh_healthy_relay(now);
                // Active v4 uses independent logical acceptance ACKs rather
                // than old byte-stream pending counters. Only fully queued
                // Input, not file/media congestion or a preceding fence,
                // can trigger the existing coordinated early fallback.
                if !c.fallback&&self.carrier.as_mut().is_some_and(|flow|
                    flow.input_stalled(now.into_std(),epoch,allowed,verified)){
                    hbb_common::log::info!("ZZLink QUIC v4: authenticated input acceptance ACK stalled; fresh healthy relay, coordinated fallback");
                    c.fallback=true;
                }
                if !c.fallback {
                    if let Some(reason)=c.quic_ack_progress.fallback_reason(now.into_std(),c.last_direct_rx.into_std(),verified){
                        match reason {
                            quic_recovery::StallReason::ReceiveSilent=>hbb_common::log::info!("ZZLink QUIC: direct receive stalled with pending data and fresh authenticated relay; early coordinated fallback"),
                            quic_recovery::StallReason::DeliveryAckStalled=>hbb_common::log::info!("ZZLink QUIC: direct cumulative delivery ACK stalled despite live receive; fresh authenticated relay, early coordinated fallback"),
                        }
                        c.fallback=true;
                    }
                }
            }else{
                c.quic_ack_progress.reset();
            }
        }
        if self.active()==Route::Direct && self.direct.is_some(){
            let c=self.coordination.as_ref().unwrap();
            if now.duration_since(c.last_direct_rx)>Duration::from_secs(8){
                if self.direct_quic {hbb_common::log::info!("ZZLink QUIC lane: authenticated receive liveness expired");}
                self.direct.take();
            }
            else {
                #[cfg(feature="zzlink-quic-experimental")]
                let measured=self.direct_quic&&c.confirmed==Route::Direct;
                #[cfg(not(feature="zzlink-quic-experimental"))]
                let measured=false;
                if measured{
                    #[cfg(feature="zzlink-quic-experimental")]
                    {
                        use super::quic_quality::Lane;
                        let relay_alive=self.relay.is_some();
                        let (d,r,poor,metrics)={
                            let q=&mut self.coordination.as_mut().unwrap().quic_quality;
                            (q.probe(Lane::Direct,now),if relay_alive{q.probe(Lane::Relay,now)}else{None},q.degraded(now)&&q.fresh_healthy_relay(now),q.metrics())
                        };
                        if let Some(seq)=d{
                            if !self.quality_send(Route::Direct,self.epoch(),Q_PING,seq).await {
                                if let Some(c)=self.coordination.as_mut(){c.quic_quality.not_sent(Lane::Direct,seq);}
                            }
                        }
                        if let Some(seq)=r{
                            if !self.quality_send(Route::Relay,self.epoch(),Q_PING,seq).await {
                                if let Some(c)=self.coordination.as_mut(){c.quic_quality.not_sent(Lane::Relay,seq);}
                            }
                        }
                        if poor&&relay_alive&&self.coordination.as_ref().is_some_and(|c|!c.fallback&&c.quic_quality.fresh_healthy_relay(now)){
                            hbb_common::log::info!("ZZLink QUIC: sustained measured route degradation direct_rtt={}ms relay_rtt={}ms; coordinated fallback",metrics.0,metrics.1);
                            self.coordination.as_mut().unwrap().fallback=true;
                        }
                    }
                }else if now.duration_since(c.last_direct_ping)>=Duration::from_secs(2){
                    self.coordination.as_mut().unwrap().last_direct_ping=now;
                    self.control_send(Route::Direct,self.epoch(),PROBE).await;
                }
            }
        }
        let phase=self.phase();
        if leader {
            match phase{
                Phase::Idle=>{
                    let c=self.coordination.as_ref().unwrap();
                    if self.active()==Route::Relay && (self.epoch()==0||self.repeat_allowed) && allowed && self.direct.is_some()
                        && c.peer_ready_epoch==upcoming && !c.attempted && self.epoch().saturating_add(2)<MAX_EPOCHS as u64 {
                        self.prepare(Route::Direct,upcoming)?;
                        self.coordination.as_mut().unwrap().attempted=true;
                        self.phase_set(Phase::Prepared(upcoming,Route::Direct));
                        if !self.control_send(Route::Relay,upcoming,PREPARE_DIRECT).await{self.abandon_direct(upcoming);}
                    }else if self.active()==Route::Direct && (self.direct.is_none()||c.fallback||!allowed) && self.relay.is_some(){
                        let epoch=self.epoch()+1;
                        self.prepare(Route::Relay,epoch)?;
                        self.phase_set(Phase::Prepared(epoch,Route::Relay));
                        self.control_send(Route::Relay,epoch,PREPARE_RELAY).await;
                    }
                }
                Phase::Prepared(epoch,route)=>{
                    if route==Route::Direct && (self.direct.is_none()||!allowed||now.duration_since(self.coordination.as_ref().unwrap().phase_since)>Duration::from_secs(3)){
                        self.control_send(Route::Relay,epoch,ABORT).await;
                        self.abandon_direct(epoch);
                    }else if route==Route::Relay && self.phase_retry_due(now){
                        self.phase_retry_record(phase,now);
                        self.control_send(Route::Relay,epoch,PREPARE_RELAY).await;
                    }else if route==Route::Relay&&self.phase_retry_exhausted(now)&&!self.alive(self.active()){
                        // No confirmed surviving route: let the ordinary
                        // application reconnect, never guess/reuse an epoch.
                        bail!("QUIC relay prepare retry exhausted with no active lane");
                    }
                }
                Phase::Committing(epoch,_)=>{
                    if self.phase_retry_due(now) && self.relay.is_some(){
                        self.phase_retry_record(phase,now);
                        self.control_send(Route::Relay,epoch,COMMIT).await;
                    }else if self.phase_retry_exhausted(now)&&!self.alive(self.active()){
                        bail!("QUIC commit retry exhausted with no active lane");
                    }
                }
            }
        }else if self.active()==Route::Direct && (self.direct.is_none()||!allowed||self.coordination.as_ref().unwrap().fallback)
            && self.relay.is_some(){
            let should_send=!self.coordination.as_ref().unwrap().fallback_sent;
            #[cfg(feature="zzlink-quic-experimental")]
            let should_send=if self.direct_quic {
                match self.coordination.as_ref().unwrap().quic_fallback_retry.state(now.into_std()){
                    quic_recovery::Retry::Due=>true,
                    quic_recovery::Retry::Waiting=>false,
                    quic_recovery::Retry::Exhausted=>{
                        if self.direct.is_none(){bail!("QUIC fallback request retry exhausted with no active lane");}
                        false
                    }
                }
            }else{should_send};
            if should_send {
                let sent=self.control_send(Route::Relay,self.epoch(),FALLBACK).await;
                let c=self.coordination.as_mut().unwrap();
                c.fallback_sent=sent;
                #[cfg(feature="zzlink-quic-experimental")]
                if self.direct_quic{c.quic_fallback_retry.record(now.into_std());}
            }
        }
        Ok(())
    }
    async fn run(mut self,local:DuplexStream,mut command:mpsc::Receiver<Command>,mut closed:oneshot::Receiver<()>)->ResultType<()> {
        let (mut reader,mut writer)=tokio::io::split(local);
        let mut input=[0u8;CHUNK];
        let mut tick=tokio::time::interval(Duration::from_millis(250));
        let mut appflow_tick=tokio::time::interval(Duration::from_millis(5));
        appflow_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            self.drive_control().await?;
            if self.relay.is_none() && self.direct.is_none() {break;}
            #[cfg(feature="zzlink-quic-experimental")]
            if let Err(e)=self.pump_appflow(){
                if e.is::<appflow_bridge::PhysicalEnded>(){let route=self.active();self.lane(route).take();}
                else{return Err(e);}
            }            let snapshot=self.snapshot();
            #[cfg(feature="zzlink-quic-experimental")]
            if self.direct_quic && snapshot.confirmed==Some(Route::Direct) {
                if let (Some(c),Some(lane))=(&mut self.coordination,&self.direct) {
                    let now=Instant::now();
                    let (report_at,peak_pending,peak_outbound)=&mut c.quic_report;
                    *peak_pending=(*peak_pending).max(snapshot.pending_bytes);
                    *peak_outbound=(*peak_outbound).max(LANE_QUEUE.saturating_sub(lane.tx.capacity()));
                    if now.duration_since(*report_at)>=Duration::from_secs(5){
                        let (direct,relay)=c.quic_quality.metrics();
                        let (dq,rq)=c.quic_quality.summaries(now);
                        hbb_common::log::info!("ZZLink QUIC bridge: direct_app_rtt_ewma_ms={} relay_app_rtt_ewma_ms={} peak_pending_bytes={} peak_outbound_frames={} pending_frames={} direct_probe_acked={} direct_probe_timeout={} direct_probe_p95_ms={} relay_probe_acked={} relay_probe_timeout={} relay_probe_p95_ms={}",
                            direct,relay,*peak_pending,*peak_outbound,snapshot.pending_frames,dq.acknowledged,dq.timed_out,dq.p95_ms.map(|v|v as i64).unwrap_or(-1),rq.acknowledged,rq.timed_out,rq.p95_ms.map(|v|v as i64).unwrap_or(-1));
                        c.quic_report=(now,0,0);
                    }
                }
            }
            let read_enabled=self.alive(self.active())
                && snapshot.pending_frames<WINDOW_FRAMES && snapshot.pending_bytes<=WINDOW-CHUNK;
            let front=self.incoming.get(&self.next_recv).map(|b|b.slice(self.write_offset..));
            enum Event {
                OwnerClosed,
                Tick,
                Control(Option<Command>),
                Physical(Route,Option<Result<LanePacket,io::Error>>),
                Read(io::Result<usize>),
                Write(io::Result<usize>),
            }
            #[cfg(feature="zzlink-quic-experimental")]
            let appflow_enabled=self.carrier.is_some();
            #[cfg(not(feature="zzlink-quic-experimental"))]
            let appflow_enabled=false;
            let event=tokio::select!{
                _=&mut closed=>Event::OwnerClosed,
                _=tick.tick()=>Event::Tick,
                _=appflow_tick.tick(),if appflow_enabled=>Event::Tick,
                c=command.recv()=>Event::Control(c),
                f=read_lane(&mut self.relay)=>Event::Physical(Route::Relay,f),
                f=read_lane(&mut self.direct)=>Event::Physical(Route::Direct,f),
                r=reader.read(&mut input),if read_enabled=>Event::Read(r),
                r=write_front(&mut writer,front)=>Event::Write(r),
            };
            match event {
                Event::Tick=>{},
                Event::Control(Some(Command::Attach(candidate,ipv6,quic,answer)))=>{
                    let result=if self.direct.is_some() || ((quic||self.repeat_allowed)&&!self.candidate_slot_available()) || !candidate.is_secured()
                        || (self.coordination.is_some() && !self.authorization.load(Ordering::Acquire)) {
                        Err(anyhow!("invalid candidate attachment"))
                    } else {
                        #[cfg(feature="zzlink-quic-experimental")]
                        let lane=if quic{Lane::spawn_quic(candidate)}else{Lane::spawn(candidate)};
                        #[cfg(not(feature="zzlink-quic-experimental"))]
                        let lane=Lane::spawn(candidate);
                        self.direct=Some(lane);self.direct_ipv6=ipv6;self.direct_quic=quic;
                        if quic{self.repeat_allowed=true;}
                        #[cfg(feature="zzlink-quic-experimental")]
                        if quic{if let Some(c)=self.coordination.as_mut(){
                            let now=Instant::now();
                            c.quic_quality=super::quic_quality::Quality::new(now);
                            c.quic_report=(now,0,0);
                        }}
                        Ok(())
                    };
                    let _=answer.send(result);
                }
                Event::Control(Some(Command::Prepare(route,epoch,answer)))=>{
                    let result=if self.coordination.is_none(){self.prepare(route,epoch)}else{Err(anyhow!("manual prepare disabled"))};
                    let _=answer.send(result);
                }
                Event::Control(Some(Command::Activate(epoch,answer)))=>{
                    let result=if self.coordination.is_none(){self.activate(epoch).await}else{Err(anyhow!("manual activation disabled"))};
                    let _=answer.send(result);
                }
                Event::Control(Some(Command::DropLane(route,answer)))=>{
                    self.lane(route).take();
                    let _=answer.send(());
                }
                Event::Control(Some(Command::HoldAcks(hold,answer)))=>{
                    self.hold_acks=hold;
                    if !hold {self.send_ack().await;}
                    let _=answer.send(());
                }
                #[cfg(feature="zzlink-ice-quic-experimental")]
                Event::Control(Some(Command::StartStandby(tx)))=>{
                    if let Some(plan)=self.initial.take(){plan.start(tx);}
                }
                #[cfg(feature="zzlink-ice-quic-experimental")]
                Event::Control(Some(Command::InstallStandby(stream,c)))=>self.install_standby(stream,*c),
                Event::Control(Some(Command::Snapshot(answer)))=>{let _=answer.send(self.snapshot());}
                #[cfg(feature="zzlink-quic-experimental")]
                Event::Control(Some(Command::AttachAppFlow(permit,channels,answer)))=>{
                    let s=self.snapshot();
                    let result=if self.carrier.is_none()&&self.authorization.load(Ordering::Acquire)&&
                        self.owner_binding.lock().ok().and_then(|b|*b)==Some(permit.session())&&permit.epoch()==s.epoch&&s.confirmed==Some(Route::Direct)&&s.direct_appflow{
                        self.carrier=Some(appflow_bridge::CarrierState::new(channels,permit));Ok(())
                    }else{Err(anyhow!("v4 carrier owner/route unavailable"))};
                    let _=answer.send(result);
                }
                #[cfg(all(test,feature="zzlink-quic-experimental"))]
                Event::Control(Some(Command::HoldAppFlowFile(hold,answer)))=>{
                    if let Some(v4)=self.direct.as_mut().and_then(|l|l.appflow.as_mut()){v4.hold_file(hold);}
                    let _=answer.send(());
                }                Event::OwnerClosed|Event::Control(None)=>break,
                Event::Physical(route,Some(Ok(LanePacket::Bridge(bytes))))=>self.receive(route,bytes).await?,
                #[cfg(feature="zzlink-quic-experimental")]
                Event::Physical(route,Some(Ok(LanePacket::AppFlow(class,bytes))))=>self.receive_appflow(route,class,bytes)?,
                Event::Physical(route,event)=>{
                    if self.direct_quic {
                        match event {
                            Some(Err(error))=>hbb_common::log::info!("ZZLink QUIC lane: ended route={:?} kind={:?}",route,error.kind()),
                            _=>hbb_common::log::info!("ZZLink QUIC lane: ended or closed route={:?}",route),
                        }
                    }
                    self.lane(route).take();
                }
                Event::Read(Ok(0))=>break,
                Event::Read(Ok(n))=>{
                    let seq=self.next_send;
                    self.next_send=self.next_send.checked_add(1).ok_or_else(||anyhow!("sequence overflow"))?;
                    let data=Bytes::copy_from_slice(&input[..n]);
                    self.pending.insert(seq,data.clone());
                    self.send_data(seq,data,false).await;
                }
                Event::Read(Err(e))=>return Err(e.into()),
                Event::Write(Ok(0))=>bail!("virtual app writer closed"),
                Event::Write(Ok(n))=>{
                    self.write_offset+=n;
                    if self.write_offset==self.incoming[&self.next_recv].len(){
                        self.incoming.remove(&self.next_recv);
                        self.write_offset=0;
                        self.next_recv=self.next_recv.checked_add(1).ok_or_else(||anyhow!("receive sequence overflow"))?;
                        // A byte chunk is cumulatively acknowledged only once
                        // its entirety is retained by the bounded logical pipe.
                        // This is transport delivery, not application/disk ACK.
                        self.send_ack().await;
                    }
                }
                Event::Write(Err(e))=>return Err(e.into()),
            }
        }
        writer.shutdown().await?;
        Ok(())
    }
}

enum LanePacket{
    Bridge(BytesMut),
    #[cfg(feature="zzlink-quic-experimental")]
    AppFlow(FlowClass,BytesMut),
}
async fn read_lane(lane:&mut Option<Lane>)->Option<Result<LanePacket,io::Error>> {
    match lane {
        Some(stream)=>{
            #[cfg(feature="zzlink-quic-experimental")]
            if let (Some(control),Some(classes))=(stream.control_rx.as_mut(),stream.appflow.as_mut()){
                // Prioritize immediately ready bridge control, then use a
                // fair select so app class or old owner primary traffic
                // cannot permanently starve each other.
                if stream.control_burst<CONTROL_BURST{
                    match control.try_recv(){
                        Ok(v)=>{stream.control_burst+=1;return Some(v.map(LanePacket::Bridge));}
                        Err(mpsc::error::TryRecvError::Disconnected)=>return None,
                        Err(mpsc::error::TryRecvError::Empty)=>{}
                    }
                }
                let (out,is_control)=tokio::select!{
                    v=control.recv()=>(v.map(|v|v.map(LanePacket::Bridge)),true),
                    v=stream.rx.recv()=>(v.map(|v|v.map(LanePacket::Bridge)),false),
                    v=classes.next()=>(v.map(|(class,v)|v.map(|b|LanePacket::AppFlow(class,b))),false),
                };
                if is_control{stream.control_burst=stream.control_burst.saturating_add(1);}else{stream.control_burst=0;}
                return out;
            }
            #[cfg(feature="zzlink-quic-experimental")]
            if let Some(control)=stream.control_rx.as_mut(){
                // Prefer ACK/liveness/control when available, but bound the
                // priority burst to prevent a valid busy control path from
                // starving opaque data delivery. Closed either side means
                // the whole direct lane is dead.
                if stream.control_burst>=CONTROL_BURST{
                    match stream.rx.try_recv(){
                        Ok(v)=>{stream.control_burst=0;return Some(v.map(LanePacket::Bridge));}
                        Err(mpsc::error::TryRecvError::Disconnected)=>return None,
                        Err(mpsc::error::TryRecvError::Empty)=>{}
                    }
                }
                let (v,is_control)=tokio::select!{
                    biased;
                    v=control.recv()=>(v,true),
                    v=stream.rx.recv()=>(v,false),
                };
                if is_control{stream.control_burst=stream.control_burst.saturating_add(1);}else{stream.control_burst=0;}
                return v.map(|v|v.map(LanePacket::Bridge));
            }
            stream.rx.recv().await.map(|v|v.map(LanePacket::Bridge))
        },
        None=>std::future::pending().await,
    }
}
async fn write_front(writer:&mut WriteHalf<DuplexStream>,data:Option<Bytes>)->io::Result<usize>{
    match data {
        Some(bytes)=>writer.write(&bytes).await,
        None=>std::future::pending().await,
    }
}

/// Preserve the original physical Stream and its established cipher, creating
/// an independently keyed application Stream from the confirmed bootstrap.
#[allow(dead_code)]
pub(crate) fn wrap(physical:Stream, prepared:super::bootstrap::Prepared,controller:bool)
    ->ResultType<(Stream,BridgeHandle)>{
    let session=prepared.session;
    let (app,local)=tokio::io::duplex(DUPLEX_CAPACITY);
    let (close,closed)=oneshot::channel();
    let mut stream=Stream::Tcp(FramedStream::from_appflow_pipe(AppPipe{io:app,closed:Some(close)},"127.0.0.1:0".parse()?));
    stream.set_negotiated_key(prepared.key,controller,&KxTranscript{
        initiator_pk:&prepared.initiator,responder_pk:&prepared.responder,advertised:1,picked:1,
    })?;
    // Only the controlled login side has the existing 128KiB *unauthorized*
    // cap. The controller has verified the host identity; preserve the
    // original controller decoder limit for video/clipboard frames.
    if !controller{stream.set_max_packet_length(128*1024);}
    let (tx,rx)=mpsc::channel(4);
    let mut bridge=Bridge::new(session,physical,None)?;
    let mut coordination=Coordination::new(!controller);coordination.enforce_options=true;
    bridge.coordination=Some(coordination);
    let authorization=bridge.authorization.clone();
    let binding=bridge.owner_binding.clone();let diag=bridge.diag.clone();
    tokio::spawn(async move {
        if let Err(error)=bridge.run(local,rx,closed).await {hbb_common::log::debug!("ZZLink virtual stream closed: {}",error);}
    });
    Ok((stream,BridgeHandle(tx,authorization,binding,diag)))
}

#[cfg(test)]
#[path="virtual_stream_lab.rs"]
mod tests;
#[cfg(test)]
pub(crate) use tests::start_real_rtc_fixture;

/// Deterministic test-only route actor; it never opens a network socket.
#[cfg(all(test,feature="zzlink-quic-experimental"))]
pub(super) fn fixture_retry_bridge(owner:SessionId)->BridgeHandle{
    let (tx,mut rx)=mpsc::channel(4);
    let auth=Arc::new(AtomicBool::new(true));
    let binding=Arc::new(std::sync::Mutex::new(Some(owner)));
    tokio::spawn(async move{
        while let Some(cmd)=rx.recv().await{
            if let Command::Snapshot(reply)=cmd {
                let _=reply.send(Snapshot{active:Route::Relay,confirmed:Some(Route::Relay),direct_ipv6:false,
                    direct_quic:false,direct_appflow:false,appflow_file_queue:0,quic_quality:(0,0),epoch:0,
                    relay_alive:true,direct_alive:false,can_attach:true,pending_frames:0,pending_bytes:0,
                    incoming_frames:0,incoming_bytes:0,relay_frames:0,direct_frames:0,replayed:0,duplicate:0});
            }
        }
    });
    BridgeHandle(tx,auth,binding,Arc::new(std::sync::OnceLock::new()))
}
