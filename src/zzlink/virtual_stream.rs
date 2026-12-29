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
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Phase{Idle,Prepared(u64,Route),Committing(u64,Route)}
struct Coordination {
    leader:bool,enforce_options:bool,phase:Phase,phase_since:Instant,
    ready_sent:bool,peer_ready:bool,attempted:bool,fallback:bool,fallback_sent:bool,
    confirmed:Route,last_direct_rx:Instant,last_direct_ping:Instant,last_relay_ping:Instant,
}
impl Coordination{
    fn new(leader:bool)->Self{
        let now=Instant::now();
        Self{leader,enforce_options:false,phase:Phase::Idle,phase_since:now,ready_sent:false,peer_ready:false,attempted:false,
            fallback:false,fallback_sent:false,confirmed:Route::Relay,last_direct_rx:now,last_direct_ping:now,last_relay_ping:now}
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
            Payload::Control(code) if (READY..=REJECT).contains(code) && self.seq==0 => (3u8,std::slice::from_ref(code)),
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
            3 if n==1 && seq==0 && (READY..=REJECT).contains(&input[0])=>Payload::Control(input[0]),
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
    epoch: u64,
    relay_alive: bool,
    direct_alive: bool,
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
    // Test controller represents the verified control-plane permit. No
    // automatic fallback to another peer, unauthorized lane, or future epoch.
    Attach(Stream,bool,oneshot::Sender<ResultType<()>>),
    Prepare(Route,u64,oneshot::Sender<ResultType<()>>),
    Activate(u64,oneshot::Sender<ResultType<()>>),
    DropLane(Route,oneshot::Sender<()>),
    HoldAcks(bool,oneshot::Sender<()>),
    Snapshot(oneshot::Sender<Snapshot>),
}

#[derive(Clone)]
pub struct BridgeHandle(mpsc::Sender<Command>,Arc<AtomicBool>);
impl BridgeHandle {
    pub(crate) fn authorize(&self){self.1.store(true,Ordering::Release);}
    pub(crate) fn revoke(&self){self.1.store(false,Ordering::Release);}
    pub(crate) fn owner_active(&self)->bool{self.1.load(Ordering::Acquire)&&!self.0.is_closed()}
    pub(crate) async fn confirmed_route(&self)->Option<Route>{
        let (tx,rx)=oneshot::channel();
        self.0.send(Command::Snapshot(tx)).await.ok()?;
        rx.await.ok()?.confirmed
    }
    pub(crate) async fn confirmed_route_details(&self)->Option<(Route,bool)>{
        let (tx,rx)=oneshot::channel();
        self.0.send(Command::Snapshot(tx)).await.ok()?;
        let snapshot=rx.await.ok()?;
        Some((snapshot.confirmed?,snapshot.direct_ipv6))
    }

    pub(crate) async fn attach(&self, candidate:Stream)->ResultType<()> {
        let (tx,rx)=oneshot::channel();
        let ipv6=candidate.webrtc_remote_ipv6().await.unwrap_or(false);
        self.0.send(Command::Attach(candidate,ipv6,tx)).await?;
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
struct Lane {
    tx:mpsc::Sender<Vec<u8>>,
    rx:mpsc::Receiver<Result<BytesMut,io::Error>>,
    task:tokio::task::JoinHandle<()>,
}
impl Drop for Lane {
    fn drop(&mut self){self.task.abort();}
}
impl Lane {
    fn spawn(mut stream:Stream)->Self {
        stream.set_send_timeout(SEND_DEADLINE_MS);
        stream.set_max_packet_length(HEAD+CHUNK+64);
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
        Self{tx,rx,task}
    }
}

struct Bridge {
    session:SessionId,
    authorization:Arc<AtomicBool>,
    coordination:Option<Coordination>,
    relay:Option<Lane>,
    direct:Option<Lane>,
    direct_ipv6:bool,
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
            session,authorization:Arc::new(AtomicBool::new(false)),coordination:None,relay:Some(Lane::spawn(relay)),direct:direct.map(Lane::spawn),direct_ipv6:false,routes:vec![Route::Relay],active_epoch:0,
            pending:BTreeMap::new(),incoming:BTreeMap::new(),
            next_send:0,acked:0,next_recv:0,write_offset:0,hold_acks:false,
            relay_frames:0,direct_frames:0,replayed:0,duplicate:0,
        })
    }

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
            },direct_ipv6:self.direct_ipv6,epoch:self.epoch(),relay_alive:self.relay.is_some(),
            direct_alive:self.direct.is_some(),pending_frames:self.pending.len(),
            pending_bytes:self.pending.values().map(Bytes::len).sum(),
            incoming_frames:self.incoming.len(),incoming_bytes:self.incoming.values().map(Bytes::len).sum(),
            relay_frames:self.relay_frames,direct_frames:self.direct_frames,
            replayed:self.replayed,duplicate:self.duplicate,
        }
    }

    async fn send_packet(&mut self,route:Route,packet:Packet)->bool {
        let encoded=match packet.encode(&self.session) {Ok(data)=>data,Err(_)=>return false};
        let lane=self.lane(route);
        let Some(stream)=lane.as_mut() else {return false;};
        if stream.tx.try_send(encoded).is_err() {
            // A timed-out encrypted send has an uncertain wire outcome;
            // never reuse that lane's encryption counters. Retain the
            // logical sequence bytes for a coordinated replay on another lane.
            lane.take();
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
        if let Some(c)=self.coordination.as_mut(){if route==Route::Direct{c.last_direct_rx=Instant::now();}}
        self.send_ack().await;
        Ok(())
    }

    async fn receive(&mut self,route:Route,bytes:BytesMut)->ResultType<()> {
        let packet=Packet::decode(&self.session,&bytes)?;
        if let Payload::Control(code)=packet.payload {return self.control_receive(route,packet.epoch,code).await;}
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
        if let Some(c)=self.coordination.as_mut(){c.phase=phase;c.phase_since=Instant::now();}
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
    async fn control_receive(&mut self,lane:Route,epoch:u64,code:u8)->ResultType<()>{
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
            READY if epoch==1=>{
                self.coordination.as_mut().unwrap().peer_ready=true;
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
                        self.coordination.as_mut().unwrap().confirmed=route;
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
                        self.coordination.as_mut().unwrap().confirmed=route;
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
        let allowed=self.authorization.load(Ordering::Acquire) && (!c.enforce_options ||
            if leader{crate::zzlink::bootstrap::host_requested()}else{crate::zzlink::bootstrap::controller_available()});
        if !allowed && self.direct.is_some(){self.direct.take();}
        if self.relay.is_some() && now.duration_since(c.last_relay_ping)>=Duration::from_secs(15){
            self.coordination.as_mut().unwrap().last_relay_ping=now;
            self.control_send(Route::Relay,self.epoch(),KEEPALIVE).await;
        }
        if self.direct.is_some() && allowed && !self.coordination.as_ref().unwrap().ready_sent{
            let sent=self.control_send(Route::Relay,1,READY).await;
            self.coordination.as_mut().unwrap().ready_sent=sent;
        }
        if self.active()==Route::Direct && self.direct.is_some(){
            let c=self.coordination.as_ref().unwrap();
            if now.duration_since(c.last_direct_rx)>Duration::from_secs(8){self.direct.take();}
            else if now.duration_since(c.last_direct_ping)>=Duration::from_secs(2){
                self.coordination.as_mut().unwrap().last_direct_ping=now;
                self.control_send(Route::Direct,self.epoch(),PROBE).await;
            }
        }
        let phase=self.phase();
        if leader {
            match phase{
                Phase::Idle=>{
                    let c=self.coordination.as_ref().unwrap();
                    if self.active()==Route::Relay && self.epoch()==0 && allowed && self.direct.is_some() && c.peer_ready && !c.attempted {
                        self.prepare(Route::Direct,1)?;
                        self.coordination.as_mut().unwrap().attempted=true;
                        self.phase_set(Phase::Prepared(1,Route::Direct));
                        if !self.control_send(Route::Relay,1,PREPARE_DIRECT).await{self.abandon_direct(1);}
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
                    }else if route==Route::Relay && now.duration_since(self.coordination.as_ref().unwrap().phase_since)>Duration::from_secs(3){
                        self.phase_set(phase);
                        self.control_send(Route::Relay,epoch,PREPARE_RELAY).await;
                    }
                }
                Phase::Committing(epoch,_)=>{
                    if now.duration_since(self.coordination.as_ref().unwrap().phase_since)>Duration::from_secs(3) && self.relay.is_some(){
                        self.phase_set(phase);
                        self.control_send(Route::Relay,epoch,COMMIT).await;
                    }
                }
            }
        }else if self.active()==Route::Direct && (self.direct.is_none()||!allowed)
            && !self.coordination.as_ref().unwrap().fallback_sent && self.relay.is_some(){
            let sent=self.control_send(Route::Relay,self.epoch(),FALLBACK).await;
            self.coordination.as_mut().unwrap().fallback_sent=sent;
        }
        Ok(())
    }
    async fn run(mut self,local:DuplexStream,mut command:mpsc::Receiver<Command>,mut closed:oneshot::Receiver<()>)->ResultType<()> {
        let (mut reader,mut writer)=tokio::io::split(local);
        let mut input=[0u8;CHUNK];
        let mut tick=tokio::time::interval(Duration::from_millis(250));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            self.drive_control().await?;
            if self.relay.is_none() && self.direct.is_none() {break;}
            let snapshot=self.snapshot();
            let read_enabled=self.alive(self.active())
                && snapshot.pending_frames<WINDOW_FRAMES && snapshot.pending_bytes<=WINDOW-CHUNK;
            let front=self.incoming.get(&self.next_recv).map(|b|b.slice(self.write_offset..));
            enum Event {
                OwnerClosed,
                Tick,
                Control(Option<Command>),
                Physical(Route,Option<Result<BytesMut,io::Error>>),
                Read(io::Result<usize>),
                Write(io::Result<usize>),
            }
            let event=tokio::select!{
                _=&mut closed=>Event::OwnerClosed,
                _=tick.tick()=>Event::Tick,
                c=command.recv()=>Event::Control(c),
                f=read_lane(&mut self.relay)=>Event::Physical(Route::Relay,f),
                f=read_lane(&mut self.direct)=>Event::Physical(Route::Direct,f),
                r=reader.read(&mut input),if read_enabled=>Event::Read(r),
                r=write_front(&mut writer,front)=>Event::Write(r),
            };
            match event {
                Event::Tick=>{},
                Event::Control(Some(Command::Attach(candidate,ipv6,answer)))=>{
                    let result=if self.direct.is_some() || !candidate.is_secured()
                        || (self.coordination.is_some() && !self.authorization.load(Ordering::Acquire)) {
                        Err(anyhow!("invalid candidate attachment"))
                    } else {
                        self.direct=Some(Lane::spawn(candidate));self.direct_ipv6=ipv6;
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
                Event::Control(Some(Command::Snapshot(answer)))=>{let _=answer.send(self.snapshot());}
                Event::OwnerClosed|Event::Control(None)=>break,
                Event::Physical(route,Some(Ok(bytes)))=>self.receive(route,bytes).await?,
                Event::Physical(route,_)=>{self.lane(route).take();}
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

async fn read_lane(lane:&mut Option<Lane>)->Option<Result<BytesMut,io::Error>> {
    match lane {
        Some(stream)=>stream.rx.recv().await,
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
    let mut stream=Stream::Tcp(FramedStream::from(AppPipe{io:app,closed:Some(close)},"127.0.0.1:0".parse()?));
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
    tokio::spawn(async move {
        if let Err(error)=bridge.run(local,rx,closed).await {hbb_common::log::debug!("ZZLink virtual stream closed: {}",error);}
    });
    Ok((stream,BridgeHandle(tx,authorization)))
}

#[cfg(test)]
#[path="virtual_stream_lab.rs"]
mod tests;
#[cfg(test)]
pub(crate) use tests::start_real_rtc_fixture;
