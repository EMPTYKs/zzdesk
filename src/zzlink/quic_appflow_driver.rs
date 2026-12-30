//! v4 application queue/fragment driver (isolated, not advertised).
//! The logical protobuf message is authenticated as a whole with the v4
//! class cipher. A separately keyed fragment MAC allows bounded incremental
//! reassembly without allocating from unauthenticated transport headers.
use super::*;

const CAP_DOMAIN:&[u8]=b"ZZLink/AppFlow/v4/capability\0";
const FRAG_DOMAIN:&[u8]=b"ZZLink/AppFlow/v4/fragment\0";
const CHUNK:usize=16*1024;
const TOTAL_BUFFER:usize=32*1024*1024;
const FRAG_HEADER:usize=FRAG_DOMAIN.len()+32+1+8+4+4+2;
const MAX_CHUNK_WIRE:usize=FRAG_HEADER+CHUNK+hmacsha256::TAGBYTES;
// A single explicit profile for the first prototype. No opportunistic peer
// supplied allocation ceiling. A different profile must negotiate anew.
fn caps(class:Class)->usize{class.queue_limit()}
fn profile()->Vec<u8>{
    let mut b=vec![4,5];b.extend_from_slice(&(CHUNK as u32).to_be_bytes());
    for class in CLASSES{
        b.extend_from_slice(&(class.limit() as u32).to_be_bytes());
        b.extend_from_slice(&(caps(class) as u32).to_be_bytes());
    }
    b.extend_from_slice(&(TOTAL_BUFFER as u32).to_be_bytes());b
}
pub(super) fn offer(root:&secretbox::Key,session:&Id,role:u8,authorized:bool,enabled:bool)->ResultType<Option<Vec<u8>>>{
    if role>1||session==&[0;32]{bail!("v4 invalid negotiation identity");}
    if !authorized||!enabled{return Ok(None);}
    let mut out=CAP_DOMAIN.to_vec();out.extend_from_slice(session);out.push(role);out.extend_from_slice(&profile());
    // Logical owner secret, not transport TLS exporter: the profile survives
    // a physical route change, but cannot be copied across owner sessions.
    let key=derive(root,session,role,Class::Control,3)?;
    let tag=hmacsha256::authenticate(&out,&hmacsha256::Key(key.0));
    out.extend_from_slice(&tag.0);Ok(Some(out))
}
pub(super) struct Negotiated{root:secretbox::Key,session:Id,role:u8}
impl Negotiated{
    /// Only a caller that has already completed existing owner login and
    /// permissions may provide authorized=true. An absent legacy offer is
    /// a clean opt-out; an authenticated-wire mismatch is an error rather
    /// than downgrade-by-fallback after either side has switched framing.
    pub(super) fn select(root:secretbox::Key,session:Id,role:u8,authorized:bool,enabled:bool,remote:Option<&[u8]>)->ResultType<Option<Self>>{
        if offer(&root,&session,role,authorized,enabled)?.is_none(){return Ok(None);}
        let Some(remote)=remote else{return Ok(None);};
        let expected=offer(&root,&session,1-role,true,true)?.unwrap();
        if remote.len()!=expected.len(){bail!("v4 capability profile length");}
        let end=remote.len()-hmacsha256::TAGBYTES;
        if remote[..end]!=expected[..end]{bail!("v4 capability binding/profile mismatch");}
        let key=derive(&root,&session,1-role,Class::Control,3)?;
        let tag=hmacsha256::Tag::from_slice(&remote[end..]).ok_or_else(||anyhow!("v4 capability tag"))?;
        if !hmacsha256::verify(&tag,&remote[..end],&hmacsha256::Key(key.0)){bail!("v4 capability authentication");}
        Ok(Some(Self{root,session,role}))
    }
}

struct Chunk<'a>{seq:u64,total:usize,offset:usize,payload:&'a[u8]}
fn chunk_key(root:&secretbox::Key,session:&Id,role:u8,class:Class)->ResultType<secretbox::Key>{
    derive(root,session,role,class,2)
}
fn make_chunk(session:&Id,class:Class,key:&secretbox::Key,seq:u64,wire:&[u8],offset:usize)->ResultType<Vec<u8>>{
    if wire.len()<WIRE_OVERHEAD||wire.len()>class.limit()+WIRE_OVERHEAD||
        offset>=wire.len()||offset%CHUNK!=0{bail!("v4 chunk generation bounds");}
    let payload=&wire[offset..wire.len().min(offset+CHUNK)];
    let mut out=Vec::with_capacity(FRAG_HEADER+payload.len()+hmacsha256::TAGBYTES);
    out.extend_from_slice(FRAG_DOMAIN);out.extend_from_slice(session);out.push(class as u8);
    out.extend_from_slice(&seq.to_be_bytes());out.extend_from_slice(&(wire.len() as u32).to_be_bytes());
    out.extend_from_slice(&(offset as u32).to_be_bytes());out.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    out.extend_from_slice(payload);
    let tag=hmacsha256::authenticate(&out,&hmacsha256::Key(key.0));out.extend_from_slice(&tag.0);Ok(out)
}
fn open_chunk<'a>(session:&Id,class:Class,key:&secretbox::Key,wire:&'a[u8])->ResultType<Chunk<'a>>{
    if wire.len()<FRAG_HEADER+hmacsha256::TAGBYTES+1||wire.len()>MAX_CHUNK_WIRE||!wire.starts_with(FRAG_DOMAIN){bail!("v4 chunk frame");}
    let end=wire.len()-hmacsha256::TAGBYTES;
    let tag=hmacsha256::Tag::from_slice(&wire[end..]).ok_or_else(||anyhow!("v4 chunk tag"))?;
    if !hmacsha256::verify(&tag,&wire[..end],&hmacsha256::Key(key.0)){bail!("v4 chunk authentication");}
    let mut i=FRAG_DOMAIN.len();
    if &wire[i..i+32]!=session||wire[i+32]!=class as u8{bail!("v4 chunk owner/class");}i+=33;
    let seq=u64::from_be_bytes(wire[i..i+8].try_into()?);i+=8;
    let total=u32::from_be_bytes(wire[i..i+4].try_into()?) as usize;i+=4;
    let offset=u32::from_be_bytes(wire[i..i+4].try_into()?) as usize;i+=4;
    let n=u16::from_be_bytes(wire[i..i+2].try_into()?) as usize;i+=2;
    if total<WIRE_OVERHEAD||total>class.limit()+WIRE_OVERHEAD||offset>=total||
        offset%CHUNK!=0||n==0||n!=CHUNK.min(total-offset)||i+n!=end{bail!("v4 chunk bounds");}
    Ok(Chunk{seq,total,offset,payload:&wire[i..end]})
}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) struct SendTicket{class:Class,seq:u64}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) struct DeliveryToken{session:Id,class:Class,seq:u64}
pub(super) struct Delivery{token:DeliveryToken,message:proto::Message}
impl SendTicket{
    pub(super) fn new(class:Class,seq:u64)->Self{Self{class,seq}}
    pub(super) fn class(self)->Class{self.class}
    pub(super) fn seq(self)->u64{self.seq}
}
impl DeliveryToken{pub(super) fn class(self)->Class{self.class}}
impl Delivery{
    pub(super) fn token(&self)->DeliveryToken{self.token}
    pub(super) fn message(&self)->&proto::Message{&self.message}
}struct Partial{seq:u64,total:usize,bytes:Vec<u8>}
pub(super) struct AppDriver{
    tx:Tx,rx:Rx,
    send_frag:[secretbox::Key;N],recv_frag:[secretbox::Key;N],
    partial:[Option<Partial>;N],
    ready:VecDeque<Record>,
    inflight:Option<(DeliveryToken,usize)>,
    accepted:[u64;N],
    failed:bool,
}
impl AppDriver{
    pub(super) fn new(profile:Negotiated)->ResultType<Self>{
        let Negotiated{root,session,role}=profile;
        let mut send_frag=Vec::with_capacity(N);let mut recv_frag=Vec::with_capacity(N);
        for class in CLASSES{
            send_frag.push(chunk_key(&root,&session,role,class)?);
            recv_frag.push(chunk_key(&root,&session,1-role,class)?);
        }
        Ok(Self{
            tx:Tx::new(&root,session,role)?,rx:Rx::new(&root,session,1-role)?,
            send_frag:send_frag.try_into().map_err(|_|anyhow!("v4 fragment keys"))?,
            recv_frag:recv_frag.try_into().map_err(|_|anyhow!("v4 fragment keys"))?,
            partial:std::array::from_fn(|_|None),ready:VecDeque::new(),inflight:None,accepted:[0;N],failed:false,
        })
    }
    pub(super) fn session(&self)->Id{self.tx.session}
    pub(super) fn oldest_pending(&self,c:Class)->u64{
        self.tx.pending[c.index()].keys().next().copied().unwrap_or(self.tx.next[c.index()])
    }
    pub(super) fn is_unsent(&self,t:SendTicket)->bool{t.seq==self.tx.next[t.class.index()]}
    pub(super) fn was_allocated(&self,t:SendTicket)->bool{t.seq<self.tx.next[t.class.index()]}
    pub(super) fn accepted_count(&self,c:Class)->u64{self.accepted[c.index()]}
    pub(super) fn peer_acked(&self,c:Class)->u64{self.tx.acked[c.index()]}
    pub(super) fn pending_class(&self,c:Class)->bool{!self.tx.pending[c.index()].is_empty()}    fn ensure_active(&self)->ResultType<()>{if self.failed{bail!("v4 owner terminated");}Ok(())}
    fn send_memory(&self,c:Class)->usize{self.tx.pending[c.index()].values().map(Vec::len).sum()}
    fn recv_memory(&self,c:Class)->usize{
        self.partial[c.index()].as_ref().map_or(0,|p|p.bytes.len())+
        self.rx.blocked[c.index()].iter().map(|r|r.payload.len()).sum::<usize>()+
        self.ready.iter().filter(|r|r.class==c).map(|r|r.payload.len()).sum::<usize>()+
        self.inflight.as_ref().filter(|(t,_)|t.class==c).map_or(0,|(_,n)|*n)
    }
    /// Queue a plaintext typed message only after the existing application
    /// permission checks and mutual owner negotiation. No legacy byte-stream
    /// APIs or application side-effects are invoked inside the driver.
    pub(super) fn can_send(&self,msg:&proto::Message)->ResultType<bool>{
        self.ensure_active()?;let class=classify_message(msg);
        let n=usize::try_from(msg.compute_size())?.checked_add(WIRE_OVERHEAD).ok_or_else(||anyhow!("v4 message size"))?;
        if n>class.limit()+WIRE_OVERHEAD{bail!("v4 message exceeds negotiated class limit");}
        Ok(self.tx.pending[class.index()].len()<MAX_PENDING&&self.send_memory(class)+n<=caps(class)&&
            CLASSES.iter().map(|c|self.send_memory(*c)).sum::<usize>()+n<=TOTAL_BUFFER)
    }    pub(super) fn send_message(&mut self,msg:&proto::Message)->ResultType<SendTicket>{
        self.ensure_active()?;let class=classify_message(msg);
        let n=usize::try_from(msg.compute_size())?.checked_add(WIRE_OVERHEAD).ok_or_else(||anyhow!("v4 message size"))?;
        if n>class.limit()+WIRE_OVERHEAD||self.send_memory(class)+n>caps(class)||
            CLASSES.iter().map(|c|self.send_memory(*c)).sum::<usize>()+n>TOTAL_BUFFER{bail!("v4 send backpressure/size");}
        let seq=self.tx.next[class.index()];let (actual,_)=self.tx.message(msg)?;
        if class!=actual{bail!("v4 classifier mismatch");}
        Ok(SendTicket{class,seq})
    }
    /// Caller schedules each class independently. The fragment is generated
    /// from retained ciphertext; there is no extra long-lived send copy, and
    /// retry starts at offset zero on an authenticated replacement path.
    pub(super) fn outgoing_chunk(&self,t:SendTicket,offset:usize)->ResultType<Option<(Vec<u8>,usize)>>{
        self.ensure_active()?;
        let Some(wire)=self.tx.pending[t.class.index()].get(&t.seq) else{
            if t.seq<self.tx.acked[t.class.index()]{return Ok(None);}
            bail!("v4 invalid ticket");
        };
        if offset==wire.len(){return Ok(None);}
        let next=wire.len().min(offset.checked_add(CHUNK).ok_or_else(||anyhow!("v4 fragment offset"))?);
        Ok(Some((make_chunk(&self.tx.session,t.class,&self.send_frag[t.class.index()],t.seq,wire,offset)?,next)))
    }
    pub(super) fn replay_tickets(&self,class:Class)->Vec<SendTicket>{
        self.tx.pending[class.index()].keys().map(|seq|SendTicket{class,seq:*seq}).collect()
    }
    /// Persist fragments across a transport cutover, but never trust a wire
    /// message class or allocation length until the chunk MAC verifies.
    pub(super) fn receive_chunk(&mut self,class:Class,wire:&[u8])->ResultType<()>{
        self.ensure_active()?;
        let ix=class.index();
        let chunk=open_chunk(&self.rx.session,class,&self.recv_frag[ix],wire)?;
        let expected=self.rx.received[ix];
        if chunk.seq<expected{return Ok(());}
        if chunk.seq!=expected{bail!("v4 fragment sequence gap");}
        if let Some(part)=self.partial[ix].as_ref(){
            if part.seq!=chunk.seq||part.total!=chunk.total{bail!("v4 conflicting fragment header");}
            if chunk.offset<part.bytes.len(){
                let end=chunk.offset+chunk.payload.len();
                if end>part.bytes.len()||&part.bytes[chunk.offset..end]!=chunk.payload{bail!("v4 conflicting fragment replay");}
                return Ok(());
            }
            if chunk.offset!=part.bytes.len(){bail!("v4 fragment offset gap");}
        }else{
            if chunk.offset!=0{bail!("v4 fragment initial offset");}
            if expected.saturating_sub(self.accepted[ix])>=MAX_PENDING as u64{bail!("v4 receive application queue full");}
        }
        if self.recv_memory(class)+chunk.payload.len()>caps(class)||
            CLASSES.iter().map(|c|self.recv_memory(*c)).sum::<usize>()+chunk.payload.len()>TOTAL_BUFFER{bail!("v4 receive backpressure");}
        let part=self.partial[ix].get_or_insert_with(||Partial{seq:chunk.seq,total:chunk.total,bytes:Vec::with_capacity(chunk.payload.len())});
        part.bytes.try_reserve_exact(chunk.payload.len())?;
        part.bytes.extend_from_slice(chunk.payload);
        if part.bytes.len()!=part.total{return Ok(());}
        let part=self.partial[ix].take().unwrap();
        // Complete message integrity and semantic class are verified before
        // accepting sequence or advancing the causal fence. The outer
        // fragment sequence must agree with the encrypted record sequence.
        let result=(||->ResultType<Vec<Record>>{
            let record=Record::open(&self.rx.session,class,&self.rx.keys.data[ix],&part.bytes)?;
            if record.seq!=part.seq{bail!("v4 fragment/record sequence mismatch");}
            let msg=proto::Message::parse_from_bytes(&record.payload)?;
            if classify_message(&msg)!=class{bail!("v4 fragment semantic class mismatch");}
            self.rx.receive(class,&part.bytes)
        })();
        match result{
            Ok(records)=>{self.ready.extend(records);Ok(())}
            Err(e)=>{self.failed=true;Err(e)}
        }
    }
    /// Deliver exactly one item at a time in the codec's causal ordering.
    /// This is an application queue API, not an ACK upon socket receipt. A
    /// handler must call accepted after its existing authorization/business
    /// operation succeeds; until then subsequent delivery is withheld.
    pub(super) fn receive_message(&mut self)->ResultType<Option<Delivery>>{
        self.ensure_active()?;
        if self.inflight.is_some(){return Ok(None);}
        let Some(record)=self.ready.pop_front() else{return Ok(None);};
        let message=match proto::Message::parse_from_bytes(&record.payload){Ok(m)=>m,Err(e)=>{self.failed=true;return Err(e.into());}};
        let token=DeliveryToken{session:self.rx.session,class:record.class,seq:record.seq};
        self.inflight=Some((token,record.payload.len()));
        Ok(Some(Delivery{token,message}))
    }
    pub(super) fn accepted(&mut self,token:DeliveryToken)->ResultType<Vec<u8>>{
        self.ensure_active()?;
        let Some((current,_))=self.inflight else{bail!("v4 no application delivery awaiting acceptance");};
        if token!=current||token.seq!=self.accepted[token.class.index()]{bail!("v4 invalid application acceptance");}
        let i=token.class.index();
        self.accepted[i]=self.accepted[i].checked_add(1).ok_or_else(||anyhow!("v4 application count"))?;
        self.inflight=None;Ok(self.accepted_ack(token.class))
    }
    /// Retransmit the most recent authenticated app ACK after physical
    /// fallback even when no new message is delivered. Never ACK transport
    /// receipt or a message that has not been accepted by its handler.
    pub(super) fn accepted_ack(&self,class:Class)->Vec<u8>{
        ack_token(&self.rx.session,class,self.accepted[class.index()],&self.rx.keys.ack[class.index()])
    }
    pub(super) fn receive_ack(&mut self,class:Class,wire:&[u8])->ResultType<()>{self.ensure_active()?;self.tx.ack(class,wire)}
    pub(super) fn reject_delivery(&mut self){self.failed=true;}
}

#[cfg(test)]
mod tests{
    use super::*;
    fn pair()->(AppDriver,AppDriver){
        hbb_common::sodiumoxide::init().unwrap();
        let root=secretbox::gen_key();let session=fresh();
        let a=offer(&root,&session,0,true,true).unwrap().unwrap();let b=offer(&root,&session,1,true,true).unwrap().unwrap();
        let left=Negotiated::select(root.clone(),session,0,true,true,Some(&b)).unwrap().unwrap();
        let right=Negotiated::select(root,session,1,true,true,Some(&a)).unwrap().unwrap();
        (AppDriver::new(left).unwrap(),AppDriver::new(right).unwrap())
    }
    fn transfer(a:&AppDriver,b:&mut AppDriver,t:SendTicket){
        let mut offset=0;
        while let Some((chunk,next))=a.outgoing_chunk(t,offset).unwrap(){
            b.receive_chunk(t.class,&chunk).unwrap();offset=next;
        }
    }
    fn video(n:usize)->proto::Message{
        let mut vf=proto::VideoFrame::new();let mut frames=proto::EncodedVideoFrames::new();
        let mut f=proto::EncodedVideoFrame::new();f.data=vec![0x45;n].into();f.key=true;frames.frames.push(f);
        vf.set_h264s(frames);let mut msg=proto::Message::new();msg.set_video_frame(vf);msg
    }
    fn file(n:usize)->proto::Message{
        let mut f=proto::FileTransferBlock::new();f.id=7;f.file_num=2;f.data=vec![0x87;n].into();
        let mut r=proto::FileResponse::new();r.set_block(f);let mut msg=proto::Message::new();msg.set_file_response(r);msg
    }
    fn input(down:bool)->proto::Message{
        let mut k=proto::KeyEvent::new();k.down=down;k.set_chr(65);
        let mut msg=proto::Message::new();msg.set_key_event(k);msg
    }
    fn audio()->proto::Message{
        let mut a=proto::AudioFrame::new();a.data=vec![0x23;100].into();
        let mut msg=proto::Message::new();msg.set_audio_frame(a);msg
    }
    fn clipboard(n:usize)->proto::Message{
        let mut c=proto::Clipboard::new();c.content=vec![0x33;n].into();
        let mut msg=proto::Message::new();msg.set_clipboard(c);msg
    }
    #[test]
    fn appflow_v4_fragment_negotiation_legacy_optout_and_mac(){
        hbb_common::sodiumoxide::init().unwrap();
        let root=secretbox::gen_key();let session=fresh();
        assert!(Negotiated::select(root.clone(),session,0,true,true,None).unwrap().is_none());
        assert!(offer(&root,&session,0,false,true).unwrap().is_none());
        assert!(offer(&root,&session,0,true,false).unwrap().is_none());
        let mut b=offer(&root,&session,1,true,true).unwrap().unwrap();
        let last=b.len()-1;b[last]^=1;
        assert!(Negotiated::select(root.clone(),session,0,true,true,Some(&b)).is_err());
        let b=offer(&root,&fresh(),1,true,true).unwrap().unwrap();
        assert!(Negotiated::select(root,session,0,true,true,Some(&b)).is_err());
    }
    #[test]
    fn appflow_v4_fragment_replay_barrier_and_application_acceptance(){
        let (mut a,mut b)=pair();
        let large=clipboard(1024*1024);let fence=a.send_message(&large).unwrap();assert_eq!(fence.class,Class::Control);
        let large_video=video(2*1024*1024);let v=a.send_message(&large_video).unwrap();assert_eq!(v.class,Class::Video);
        let key=a.send_message(&input(true)).unwrap();
        transfer(&a,&mut b,v);transfer(&a,&mut b,key);
        assert!(b.receive_message().unwrap().is_none());
        let (first,next)=a.outgoing_chunk(fence,0).unwrap().unwrap();
        let (second,_)=a.outgoing_chunk(fence,next).unwrap().unwrap();
        assert!(b.receive_chunk(Class::Control,&second).is_err());
        let mut bad=first.clone();bad[FRAG_HEADER]^=1;
        assert!(b.receive_chunk(Class::Control,&bad).is_err());
        assert!(b.receive_chunk(Class::Input,&first).is_err());
        b.receive_chunk(Class::Control,&first).unwrap();
        b.receive_chunk(Class::Control,&first).unwrap(); // exact partial replay
        assert!(b.receive_message().unwrap().is_none());
        // Physical fallback starts at offset zero; existing partial is not
        // reset and prior chunk replay is authenticated and ignored.
        transfer(&a,&mut b,fence);
        let delivered=b.receive_message().unwrap().unwrap();
        assert_eq!(delivered.message,large);
        assert!(b.receive_message().unwrap().is_none());
        a.receive_ack(Class::Control,&b.accepted_ack(Class::Control)).unwrap();
        assert_eq!(a.replay_tickets(Class::Control),vec![fence]);
        let ack=b.accepted(delivered.token).unwrap();a.receive_ack(Class::Control,&ack).unwrap();
        assert!(a.replay_tickets(Class::Control).is_empty());
        assert!(b.accepted(delivered.token).is_err());
        let mut messages=Vec::new();
        while let Some(d)=b.receive_message().unwrap(){
            let class=d.token.class;let ack=b.accepted(d.token).unwrap();
            a.receive_ack(class,&ack).unwrap();messages.push(d.message);
        }
        assert_eq!(messages,vec![input(true),large_video]);
        b.receive_chunk(Class::Control,&first).unwrap(); // old delivered replay
        assert!(b.receive_message().unwrap().is_none());
    }
    #[test]
    fn appflow_v4_fragment_queue_limits_and_reject_delivery(){
        let (mut a,mut b)=pair();
        assert!(a.send_message(&video(Class::Video.limit()+1)).is_err());
        let down=a.send_message(&input(true)).unwrap();
        transfer(&a,&mut b,down);
        let delivered=b.receive_message().unwrap().unwrap();
        b.reject_delivery();
        assert!(b.accepted(delivered.token).is_err());
        assert!(b.receive_message().is_err());
        assert_eq!(a.replay_tickets(Class::Input),vec![down]);
    }

    async fn write_chunk(w:&mut super::super::tests::Wire,chunk:&[u8])->ResultType<()>{
        w.tx.write_all(&(chunk.len() as u32).to_be_bytes()).await?;
        w.tx.write_all(chunk).await?;Ok(())
    }
    async fn read_chunk(w:&mut super::super::tests::Wire)->ResultType<Vec<u8>>{
        let mut n=[0u8;4];w.rx.read_exact(&mut n).await?;
        let n=u32::from_be_bytes(n) as usize;
        if !(FRAG_HEADER+hmacsha256::TAGBYTES+1..=MAX_CHUNK_WIRE).contains(&n){bail!("v4 fixture fragment size");}
        let mut chunk=vec![0;n];w.rx.read_exact(&mut chunk).await?;Ok(chunk)
    }
    async fn quic_transfer(a:&AppDriver,b:&mut AppDriver,left:&mut super::super::tests::Wire,right:&mut super::super::tests::Wire,t:SendTicket){
        let mut offset=0;
        while let Some((chunk,next))=a.outgoing_chunk(t,offset).unwrap(){
            let (sent,got)=tokio::join!(write_chunk(left,&chunk),read_chunk(right));
            sent.unwrap();b.receive_chunk(t.class,&got.unwrap()).unwrap();offset=next;
        }
    }
    fn deliver(a:&mut AppDriver,b:&mut AppDriver,expected:proto::Message){
        let d=b.receive_message().unwrap().unwrap();assert_eq!(d.message,expected);
        let ack=b.accepted(d.token).unwrap();a.receive_ack(d.token.class,&ack).unwrap();
    }
    #[tokio::test]
    async fn appflow_v4_fragment_real_quic_media_during_file_stall_and_tcp_fallback(){
        let (mut a,mut b)=pair();
        let (_e1,_e2,mut left,mut right)=timeout(Duration::from_secs(5),super::super::tests::pair()).await.unwrap().unwrap();
        let c=Class::Control.index();
        let clip=clipboard(1024*1024);
        let setup=a.send_message(&clip).unwrap();
        timeout(Duration::from_secs(8),quic_transfer(&a,&mut b,&mut left[c],&mut right[c],setup)).await.unwrap();
        deliver(&mut a,&mut b,clip);
        let large_file=file(768*1024);let ft=a.send_message(&large_file).unwrap();
        let mut delay=proto::TestDelay::new();delay.time=33;delay.from_client=true;
        let mut ping=proto::Message::new();ping.set_test_delay(delay);
        let pt=a.send_message(&ping).unwrap();assert_eq!(pt.class,Class::Input);        let large_video=video(1280*1024);let vt=a.send_message(&large_video).unwrap();
        let down=input(true);let up=input(false);let sound=audio();
        let kt=a.send_message(&down).unwrap();let ku=a.send_message(&up).unwrap();let at=a.send_message(&sound).unwrap();
        let mut lfile=left.pop().unwrap();let rfile=right.pop().unwrap();
        let (fragment,_)=a.outgoing_chunk(ft,0).unwrap().unwrap();
        // Guaranteed real per-stream credit exhaustion: no file reads.
        // Other streams operate concurrently, including large fragmented
        // video and ordered key down/up. We don't claim this proves WAN QoS.
        let (blocked,())=tokio::join!(
            timeout(Duration::from_millis(500),write_chunk(&mut lfile,&fragment)),
            async{
                tokio::time::sleep(Duration::from_millis(50)).await;
                for (ticket,msg) in [(pt,ping),(kt,down),(ku,up),(at,sound),(vt,large_video)]{
                    let i=ticket.class.index();
                    timeout(Duration::from_secs(8),quic_transfer(&a,&mut b,&mut left[i],&mut right[i],ticket)).await.unwrap();
                    deliver(&mut a,&mut b,msg);
                }
            }
        );
        assert!(blocked.is_err(),"file unexpectedly completed without receive credit");
        let mut misc=proto::Misc::new();misc.set_switch_display(proto::SwitchDisplay::new());
        let mut display=proto::Message::new();display.set_misc(misc);
        let fence=a.send_message(&display).unwrap();
        quic_transfer(&a,&mut b,&mut left[c],&mut right[c],fence).await;
        assert!(b.receive_message().unwrap().is_none());
        // A fresh authenticated physical TCP fallback carries class+chunk
        // exactly. App owner, direction keys, accepted counts and barrier
        // state are unchanged despite uncertain partial QUIC transmission.
        drop(lfile);drop(rfile);drop(left);drop(right);drop(_e1);drop(_e2);
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (x,y)=tokio::join!(tokio::net::TcpStream::connect(listener.local_addr().unwrap()),listener.accept());
        let x=x.unwrap();let y=y.unwrap().0;let xa=x.local_addr().unwrap();let ya=y.local_addr().unwrap();
        let mut sx=FramedStream::from(x,xa);let mut sy=FramedStream::from(y,ya);
        let key=secretbox::gen_key();let p=fresh();let q=fresh();
        let kx=KxTranscript{initiator_pk:&p,responder_pk:&q,advertised:1,picked:1};
        sx.set_key_split(key.clone(),true,&kx).unwrap();sy.set_key_split(key,false,&kx).unwrap();
        let mut offset=0;
        while let Some((chunk,next))=a.outgoing_chunk(ft,offset).unwrap(){
            let mut record=vec![ft.class as u8];record.extend_from_slice(&chunk);
            let (sent,got)=tokio::join!(sx.send_raw(record),sy.next());sent.unwrap();
            let got=got.unwrap().unwrap();assert_eq!(got[0],Class::File as u8);
            b.receive_chunk(Class::File,&got[1..]).unwrap();offset=next;
        }
        deliver(&mut a,&mut b,large_file);deliver(&mut a,&mut b,display);
        for class in CLASSES{assert!(a.replay_tickets(class).is_empty());}
    }
}
