//! Isolated, unadvertised application message flow v4 prototype.
//! Not connected to the existing byte-level bridge or login. All five streams
//! are reliable: input transitions and files must never become loss-tolerant
//! datagrams. Only independent application messages may bypass each other.
use super::*;
use std::collections::{BTreeMap,VecDeque};
use hbb_common::sodiumoxide::crypto::{generichash,auth::hmacsha256};

const DOMAIN:&[u8]=b"ZZLink/AppFlow/v4\0";
const KDF:&[u8]=b"ZZLink/AppFlow/v4/keys\0";
const ACK_DOMAIN:&[u8]=b"ZZLink/AppFlow/v4/ack\0";
pub(in crate::zzlink) const N:usize=5;
const MAX_PENDING:usize=16;
#[path="quic_appflow_driver.rs"]
pub(in crate::zzlink) mod driver;
#[path="quic_appflow_activation.rs"]
pub(in crate::zzlink) mod activation;
#[path="quic_appflow_adapter.rs"]
pub(in crate::zzlink) mod adapter;
#[path="quic_appflow_runtime.rs"]
pub(in crate::zzlink) mod runtime;
#[path="quic_appflow_session.rs"]
pub(in crate::zzlink) mod session;
const HEADER:usize=DOMAIN.len()+32+1+8+8+1+8*N;
const WIRE_OVERHEAD:usize=8+secretbox::MACBYTES+HEADER;

#[derive(Debug,Clone,Copy,PartialEq,Eq)]
#[repr(u8)]
pub(in crate::zzlink) enum Class{Control=0,Input=1,Video=2,Audio=3,File=4}
pub(in crate::zzlink) const CLASSES:[Class;N]=[Class::Control,Class::Input,Class::Video,Class::Audio,Class::File];
impl Class{
    pub(in crate::zzlink) fn index(self)->usize{self as usize}
    fn limit(self)->usize{match self{Self::Control=>4*1024*1024,Self::Input=>64*1024,Self::Video=>8*1024*1024,Self::Audio=>256*1024,Self::File=>2*1024*1024}}
    fn queue_limit(self)->usize{match self{Self::Control=>8*1024*1024,Self::Input=>256*1024,Self::Video=>12*1024*1024,Self::Audio=>1024*1024,Self::File=>4*1024*1024}}
    fn priority(self)->i32{match self{Self::Control=>32,Self::Input=>24,Self::Audio=>16,Self::Video=>8,Self::File=>0}}
}

// Classification is at the plaintext protobuf API, never opaque ciphertext.
// Only known data-bearing variants bypass an all-class fence. File actions,
// metadata, Done/Error, clipboard, login/options/display/audio formats,
// decoder setup and unknown fields remain an ordered control operation.
use base::message_proto::{self as proto,message,file_response,video_frame,pointer_device_event,touch_event};
use hbb_common::protobuf::Message as ProtoMessage;

fn clean(m:&impl ProtoMessage)->bool{m.special_fields().unknown_fields().iter().next().is_none()}
fn classify_message(msg:&proto::Message)->Class{
    if !clean(msg){return Class::Control;}
    match msg.union.as_ref(){
        // TestDelay is an RTT/QoS observation/echo, not a codec/display or
        // permission transition. A fence on each periodic ping would
        // reintroduce cross-class head-of-line blocking behind a file.
        Some(message::Union::TestDelay(m)) if clean(m)=>Class::Input,        Some(message::Union::MouseEvent(m)) if clean(m)=>Class::Input,
        Some(message::Union::KeyEvent(m)) if clean(m)=>Class::Input,
        Some(message::Union::GamepadInput(wire)) if crate::gamepad::valid_wire(wire.as_ref())=>Class::Input,
        Some(message::Union::GamepadStatus(1|2))=>Class::Input,
        Some(message::Union::GamepadRumble(wire)) if crate::gamepad::Rumble::decode(wire.as_ref()).is_some()=>Class::Input,
        Some(message::Union::GamepadRumbleEnable(_))=>Class::Input,
        Some(message::Union::PointerDeviceEvent(m)) if clean(m)=>{
            let Some(pointer_device_event::Union::TouchEvent(t))=m.union.as_ref() else{return Class::Control;};
            if !clean(t){return Class::Control;}
            let known=match t.union.as_ref(){
                Some(touch_event::Union::ScaleUpdate(x))=>clean(x),
                Some(touch_event::Union::PanStart(x))=>clean(x),
                Some(touch_event::Union::PanUpdate(x))=>clean(x),
                Some(touch_event::Union::PanEnd(x))=>clean(x),
                _=>false,
            };if known{Class::Input}else{Class::Control}
        }
        Some(message::Union::AudioFrame(m)) if clean(m)=>Class::Audio,
        // Encoded frames from all supported codecs share one reliable lane.
        // RGB/YUV and unknown representations may have raw extra payloads;
        // they remain in the conservative path, not a codec guess.
        Some(message::Union::VideoFrame(m)) if clean(m)=>{
            let encoded=match m.union.as_ref(){
                Some(video_frame::Union::Vp9s(x))|Some(video_frame::Union::H264s(x))|
                Some(video_frame::Union::H265s(x))|Some(video_frame::Union::Vp8s(x))|
                Some(video_frame::Union::Av1s(x))=>x,
                _=>return Class::Control,
            };
            if clean(encoded)&&encoded.frames.iter().all(clean){Class::Video}else{Class::Control}
        }
        Some(message::Union::FileResponse(m)) if clean(m)=>{
            match m.union.as_ref(){
                Some(file_response::Union::Block(b)) if clean(b)=>Class::File,
                _=>Class::Control,
            }
        }
        _=>Class::Control,
    }
}
// Fail closed on unsupported message size; production needs negotiated chunk
// framing before allowing existing large clipboard/video messages. Never split
// raw bytes and then reroute them as guessed message types.
impl Tx{
    fn message(&mut self,msg:&proto::Message)->ResultType<(Class,Vec<u8>)>{
        let class=classify_message(msg);
        let bytes=msg.write_to_bytes()?;
        let wire=if class==Class::Control{self.fence(bytes)?}else{self.data(class,bytes)?};
        Ok((class,wire))
    }
}
impl Rx{
    fn message(&mut self,class:Class,wire:&[u8])->ResultType<Vec<(Class,proto::Message)>>{
        // Validate the authenticated record's semantic class before any
        // sequence/buffer state advances. Authenticated peer cannot label a
        // command as video or file and bypass the required causal barrier.
        let r=Record::open(&self.session,class,&self.keys.data[class.index()],wire)?;
        let msg=proto::Message::parse_from_bytes(&r.payload)?;
        if classify_message(&msg)!=class{bail!("v4 message semantic class mismatch");}
        self.receive(class,wire)?.into_iter().map(|r|{
            let msg=proto::Message::parse_from_bytes(&r.payload)?;
            Ok((r.class,msg))
        }).collect()
    }
}
fn derive(root:&secretbox::Key,session:&Id,direction:u8,class:Class,purpose:u8)->ResultType<secretbox::Key>{
    let mut h=generichash::State::new(Some(32),Some(&root.0)).map_err(|_|anyhow!("v4 kdf init"))?;
    for p in [KDF,session.as_slice(),&[direction,class as u8,purpose]]{
        h.update(p).map_err(|_|anyhow!("v4 kdf update"))?;
    }
    Ok(secretbox::Key(h.finalize().map_err(|_|anyhow!("v4 kdf finish"))?.as_ref().try_into()?))
}
struct Keys{data:[secretbox::Key;N],ack:[secretbox::Key;N]}
impl Keys{
    fn new(root:&secretbox::Key,session:&Id,direction:u8)->ResultType<Self>{
        if direction>1||session==&[0;32]{bail!("invalid v4 identity");}
        let mut data=Vec::with_capacity(N);let mut ack=Vec::with_capacity(N);
        for c in CLASSES{
            data.push(derive(root,session,direction,c,0)?);
            ack.push(derive(root,session,direction,c,1)?);
        }
        Ok(Self{data:data.try_into().map_err(|_|anyhow!("v4 keys"))?,ack:ack.try_into().map_err(|_|anyhow!("v4 keys"))?})
    }
}
fn nonce(seq:u64)->secretbox::Nonce{
    let mut n=[0;secretbox::NONCEBYTES];n[..8].copy_from_slice(&seq.to_be_bytes());secretbox::Nonce(n)
}
#[derive(Debug,Clone,PartialEq,Eq)]
struct Record{class:Class,seq:u64,generation:u64,fence:Option<[u64;N]>,payload:Vec<u8>}
impl Record{
    fn seal(&self,session:&Id,key:&secretbox::Key)->Vec<u8>{
        let mut plain=Vec::with_capacity(HEADER+self.payload.len());
        plain.extend_from_slice(DOMAIN);plain.extend_from_slice(session);plain.push(self.class as u8);
        plain.extend_from_slice(&self.seq.to_be_bytes());plain.extend_from_slice(&self.generation.to_be_bytes());
        plain.push(u8::from(self.fence.is_some()));
        for count in self.fence.unwrap_or([0;N]){plain.extend_from_slice(&count.to_be_bytes());}
        plain.extend_from_slice(&self.payload);
        let mut wire=self.seq.to_be_bytes().to_vec();
        wire.extend_from_slice(&secretbox::seal(&plain,&nonce(self.seq),key));wire
    }
    fn open(session:&Id,class:Class,key:&secretbox::Key,wire:&[u8])->ResultType<Self>{
        if wire.len()<WIRE_OVERHEAD||wire.len()>WIRE_OVERHEAD+class.limit(){bail!("v4 record length");}
        let seq=u64::from_be_bytes(wire[..8].try_into()?);
        let plain=secretbox::open(&wire[8..],&nonce(seq),key).map_err(|_|anyhow!("v4 authentication failed"))?;
        if plain.len()<HEADER||!plain.starts_with(DOMAIN){bail!("v4 record domain");}
        let mut i=DOMAIN.len();
        if &plain[i..i+32]!=session{bail!("v4 wrong owner");}i+=32;
        if plain[i]!=class as u8{bail!("v4 wrong class");}i+=1;
        if u64::from_be_bytes(plain[i..i+8].try_into()?)!=seq{bail!("v4 wrong sequence binding");}i+=8;
        let generation=u64::from_be_bytes(plain[i..i+8].try_into()?);i+=8;
        let kind=plain[i];i+=1;
        let mut fence=[0;N];
        for n in &mut fence{*n=u64::from_be_bytes(plain[i..i+8].try_into()?);i+=8;}
        let fence=match(kind,class){
            (1,Class::Control) if fence[Class::Control.index()]==seq&&seq.checked_add(1)==Some(generation)=>Some(fence),
            (0,c) if c!=Class::Control&&fence==[0;N]=>None,
            _=>bail!("v4 invalid control semantics"),
        };
        Ok(Self{class,seq,generation,fence,payload:plain[i..].to_vec()})
    }
}

fn ack_token(session:&Id,class:Class,count:u64,key:&secretbox::Key)->Vec<u8>{
    let mut wire=ACK_DOMAIN.to_vec();wire.extend_from_slice(session);wire.push(class as u8);
    wire.extend_from_slice(&count.to_be_bytes());
    let tag=hmacsha256::authenticate(&wire,&hmacsha256::Key(key.0));wire.extend_from_slice(&tag.0);wire
}
struct Tx{
    session:Id,keys:Keys,next:[u64;N],acked:[u64;N],generation:u64,
    pending:[BTreeMap<u64,Vec<u8>>;N],
}
impl Tx{
    fn new(root:&secretbox::Key,session:Id,direction:u8)->ResultType<Self>{
        Ok(Self{session,keys:Keys::new(root,&session,direction)?,next:[0;N],acked:[0;N],generation:0,pending:std::array::from_fn(|_|BTreeMap::new())})
    }
    fn data(&mut self,class:Class,payload:Vec<u8>)->ResultType<Vec<u8>>{
        if class==Class::Control{bail!("control requires explicit causal fence");}
        self.record(class,payload,false)
    }
    /// A causal fence orders this control operation after every preceding
    /// emitted record in every class; subsequent data waits for its delivery.
    fn fence(&mut self,payload:Vec<u8>)->ResultType<Vec<u8>>{self.record(Class::Control,payload,true)}
    fn record(&mut self,class:Class,payload:Vec<u8>,fence:bool)->ResultType<Vec<u8>>{
        let ix=class.index();
        if (payload.is_empty()&&class!=Class::Control)||payload.len()>class.limit(){bail!("v4 payload length");}
        if self.pending[ix].len()>=MAX_PENDING||
            self.pending[ix].values().map(Vec::len).sum::<usize>()+payload.len()+WIRE_OVERHEAD>class.queue_limit(){
            bail!("v4 class backpressure");
        }
        let next=self.next[ix].checked_add(1).ok_or_else(||anyhow!("v4 counter exhausted"))?;
        let generation=if fence{self.generation.checked_add(1).ok_or_else(||anyhow!("v4 generation exhausted"))?}else{self.generation};
        let record=Record{class,seq:self.next[ix],generation,fence:if fence{Some(self.next)}else{None},payload};
        let wire=record.seal(&self.session,&self.keys.data[ix]);
        self.pending[ix].insert(self.next[ix],wire.clone());self.next[ix]=next;self.generation=generation;
        Ok(wire)
    }
    /// Only authenticated delivered counts retire pending records. Future or
    /// cross-session/class ACKs never retire replay data. This is deliberately
    /// distinct from transport-level receipt or QUIC acknowledgements.
    fn ack(&mut self,class:Class,token:&[u8])->ResultType<()>{
        let i=class.index();let h=ACK_DOMAIN.len()+32+1;
        if token.len()!=h+8+hmacsha256::TAGBYTES||!token.starts_with(ACK_DOMAIN)||
            token[ACK_DOMAIN.len()..ACK_DOMAIN.len()+32]!=self.session||token[h-1]!=class as u8{bail!("v4 ACK binding");}
        let tag=hmacsha256::Tag::from_slice(&token[h+8..]).ok_or_else(||anyhow!("v4 ACK tag"))?;
        if !hmacsha256::verify(&tag,&token[..h+8],&hmacsha256::Key(self.keys.ack[i].0)){bail!("v4 ACK authentication");}
        let count=u64::from_be_bytes(token[h..h+8].try_into()?);
        if count>self.next[i]{bail!("v4 impossible ACK");}
        if count>self.acked[i]{self.acked[i]=count;self.pending[i].retain(|seq,_|*seq>=count);}
        Ok(())
    }
    /// The logical keys/session/counters survive physical fallback. Never
    /// recreate records with new nonces, and replay each class in order.
    fn replay(&self,class:Class)->impl Iterator<Item=&Vec<u8>>{self.pending[class.index()].values()}
}
struct Rx{
    session:Id,keys:Keys,received:[u64;N],delivered:[u64;N],generation:u64,
    blocked:[VecDeque<Record>;N],
}
impl Rx{
    fn new(root:&secretbox::Key,session:Id,direction:u8)->ResultType<Self>{
        Ok(Self{session,keys:Keys::new(root,&session,direction)?,received:[0;N],delivered:[0;N],generation:0,blocked:std::array::from_fn(|_|VecDeque::new())})
    }
    /// Authenticate before duplicate handling, so a forged replay cannot
    /// influence queue, counters or subsequent ACKs.
    fn receive(&mut self,class:Class,wire:&[u8])->ResultType<Vec<Record>>{
        let ix=class.index();let r=Record::open(&self.session,class,&self.keys.data[ix],wire)?;
        if r.seq<self.received[ix]{return Ok(vec![]);}
        if r.seq!=self.received[ix]{bail!("v4 out of order class sequence");}
        if r.generation<self.generation||r.generation-self.generation>MAX_PENDING as u64{bail!("v4 impossible generation");}
        if let Some(fence)=r.fence {
            // Reject authenticated nonsense before queue mutation. A valid
            // sender has bounded undelivered records in every class.
            if fence.iter().zip(self.delivered).any(|(need,got)|*need<got||need.saturating_sub(got)>MAX_PENDING as u64){
                bail!("v4 invalid fence bounds");
            }
        }
        if self.blocked[ix].len()>=MAX_PENDING||self.blocked[ix].iter().map(|r|r.payload.len()).sum::<usize>()+r.payload.len()>class.queue_limit(){bail!("v4 receive backpressure");}
        self.received[ix]=self.received[ix].checked_add(1).ok_or_else(||anyhow!("v4 receive counter"))?;
        self.blocked[ix].push_back(r);
        self.drain()
    }
    fn drain(&mut self)->ResultType<Vec<Record>>{
        // The prototype returns a delivery batch to its immediate caller.
        // Production must ACK only after the application consumes a batch;
        // this is not a durable store across process crash.
        let mut out=Vec::new();
        loop{
            let mut progress=false;
            for c in CLASSES{
                let ix=c.index();
                let Some(front)=self.blocked[ix].front() else{continue;};
                if front.seq!=self.delivered[ix]{bail!("v4 delivery sequence");}
                let can_deliver=if let Some(fence)=front.fence{
                    if front.generation!=self.generation.checked_add(1).ok_or_else(||anyhow!("v4 generation exhausted"))?{bail!("v4 fence generation");}
                    fence.iter().zip(self.delivered).all(|(need,got)|*need<=got)
                }else{if front.generation<self.generation{bail!("v4 stale record generation");}front.generation==self.generation};
                if can_deliver{
                    let r=self.blocked[ix].pop_front().unwrap();
                    self.delivered[ix]+=1;
                    if r.fence.is_some(){self.generation=r.generation;}
                    out.push(r);progress=true;
                }
            }
            if !progress{break;}
        }Ok(out)
    }
    fn ack(&self,class:Class)->Vec<u8>{let i=class.index();ack_token(&self.session,class,self.delivered[i],&self.keys.ack[i])}
}

#[cfg(test)]
mod tests{
    use super::*;
    fn codecs()->(Tx,Rx){
        hbb_common::sodiumoxide::init().unwrap();
        let root=secretbox::gen_key();let session=fresh();
        (Tx::new(&root,session,0).unwrap(),Rx::new(&root,session,0).unwrap())
    }
    #[test]
    fn appflow_v4_replay_order_class_and_fence(){
        let (mut a,mut b)=codecs();
        let key_down=a.data(Class::Input,b"down".to_vec()).unwrap();
        let file=a.data(Class::File,vec![9;512]).unwrap();
        let key_up=a.data(Class::Input,b"up".to_vec()).unwrap();
        let fence=a.fence(b"clipboard/config".to_vec()).unwrap();
        let video=a.data(Class::Video,b"new display pixels".to_vec()).unwrap();
        // A dependent video can arrive first but it waits for fence.
        assert!(b.receive(Class::Video,&video).unwrap().is_empty());
        assert!(b.receive(Class::Control,&fence).unwrap().is_empty());
        assert!(b.receive(Class::Input,&key_up).is_err());
        let mut bad=key_down.clone();bad[10]^=1;
        assert!(b.receive(Class::Input,&bad).is_err());
        assert!(b.receive(Class::Audio,&key_down).is_err());
        assert_eq!(b.receive(Class::Input,&key_down).unwrap()[0].payload,b"down");
        assert_eq!(b.receive(Class::Input,&key_up).unwrap()[0].payload,b"up");
        assert!(b.receive(Class::Input,&key_down).unwrap().is_empty());
        assert!(b.receive(Class::Input,&bad).is_err());
        a.ack(Class::Input,&b.ack(Class::Input)).unwrap();
        assert_eq!(a.replay(Class::Input).count(),0);
        assert!(a.ack(Class::File,&b.ack(Class::Input)).is_err());
        // Fallback onto same logical owner, file was still pending.
        let replay=a.replay(Class::File).next().unwrap().clone();
        assert_eq!(replay,file);
        let got=b.receive(Class::File,&replay).unwrap();
        assert_eq!(got.iter().map(|r|r.class).collect::<Vec<_>>(),vec![Class::File,Class::Control,Class::Video]);
        assert!(b.receive(Class::File,&file).unwrap().is_empty());
        for c in CLASSES{a.ack(c,&b.ack(c)).unwrap();assert_eq!(a.replay(c).count(),0);}
    }

    #[test]
    fn appflow_v4_wrong_session_direction_and_backpressure(){
        let (mut a,mut b)=codecs();
        let wire=a.data(Class::Audio,vec![1;20]).unwrap();
        let (_,mut other)=codecs();
        assert!(other.receive(Class::Audio,&wire).is_err());
        let mut wrong=Rx::new(&secretbox::gen_key(),a.session,1).unwrap();
        assert!(wrong.receive(Class::Audio,&wire).is_err());
        assert_eq!(b.receive(Class::Audio,&wire).unwrap().len(),1);
        for _ in 0..MAX_PENDING {a.data(Class::Input,vec![1]).unwrap();}
        assert!(a.data(Class::Input,vec![1]).is_err());
        assert!(a.data(Class::Video,vec![1]).is_ok());
    }

    #[test]
    fn appflow_v4_real_protobuf_classification_and_causality(){
        let (mut tx,mut rx)=codecs();
        let mut key=proto::KeyEvent::new();key.down=true;key.set_chr(65);
        let mut down=proto::Message::new();down.set_key_event(key.clone());
        key.down=false;let mut up=proto::Message::new();up.set_key_event(key);
        let mut file=proto::Message::new();let mut fr=proto::FileResponse::new();
        let mut block=proto::FileTransferBlock::new();block.id=1;block.data=vec![5;32].into();
        fr.set_block(block);file.set_file_response(fr);
        let mut metadata=proto::Message::new();let mut misc=proto::Misc::new();
        misc.set_switch_display(proto::SwitchDisplay::new());metadata.set_misc(misc);
        let mut video=proto::Message::new();let mut vf=proto::VideoFrame::new();
        vf.set_h264s(proto::EncodedVideoFrames::new());video.set_video_frame(vf);
        let mut audio=proto::Message::new();let mut af=proto::AudioFrame::new();
        af.data=vec![1;10].into();audio.set_audio_frame(af);
        let (a,wd)=tx.message(&down).unwrap();assert_eq!(a,Class::Input);
        let (f,wf)=tx.message(&file).unwrap();assert_eq!(f,Class::File);
        let (u,wu)=tx.message(&up).unwrap();assert_eq!(u,Class::Input);
        let (m,wm)=tx.message(&metadata).unwrap();assert_eq!(m,Class::Control);
        let (v,wv)=tx.message(&video).unwrap();assert_eq!(v,Class::Video);
        let (au,wa)=tx.message(&audio).unwrap();assert_eq!(au,Class::Audio);
        assert!(rx.message(v,&wv).unwrap().is_empty());
        assert!(rx.message(au,&wa).unwrap().is_empty());
        assert!(rx.message(m,&wm).unwrap().is_empty());
        assert!(rx.message(u,&wu).is_err());
        assert_eq!(rx.message(a,&wd).unwrap(),vec![(a,down)]);
        assert_eq!(rx.message(u,&wu).unwrap(),vec![(u,up)]);
        let released=rx.message(f,&wf).unwrap();
        assert_eq!(released,vec![(f,file),(m,metadata),(v,video),(au,audio)]);
        let mut unknown=proto::Message::new();
        unknown.special_fields.mut_unknown_fields().add_varint(9999,1);
        assert_eq!(classify_message(&unknown),Class::Control);
        let mut gamepad=proto::Message::new();
        let mut gamepad_wire=vec![0;58];gamepad_wire[0]=1;gamepad_wire[1]=1;
        gamepad.set_gamepad_input(gamepad_wire.into());
        assert_eq!(classify_message(&gamepad),Class::Input);
        let mut invalid_gamepad=proto::Message::new();invalid_gamepad.set_gamepad_input(vec![0;58].into());
        assert_eq!(classify_message(&invalid_gamepad),Class::Control);
        let mut gamepad_feedback=proto::Message::new();gamepad_feedback.set_gamepad_status(1);
        assert_eq!(classify_message(&gamepad_feedback),Class::Input);
        let mut clipboard=proto::Message::new();clipboard.set_clipboard(proto::Clipboard::new());
        assert_eq!(classify_message(&clipboard),Class::Control);
        let mut login=proto::Message::new();login.set_login_request(proto::LoginRequest::new());
        assert_eq!(classify_message(&login),Class::Control);
        let mut action=proto::Message::new();action.set_file_action(proto::FileAction::new());
        assert_eq!(classify_message(&action),Class::Control);
        let mut done=proto::Message::new();let mut response=proto::FileResponse::new();
        response.set_done(proto::FileTransferDone::new());done.set_file_response(response);
        assert_eq!(classify_message(&done),Class::Control);
        // A holder of the logical secret still cannot label a control message
        // as video and have the receiver accept it through the data lane.
        let mislabeled=tx.data(Class::Video,clipboard.write_to_bytes().unwrap()).unwrap();
        assert!(rx.message(Class::Video,&mislabeled).is_err());
    }
    pub(super) struct Wire{pub(super) tx:quinn::SendStream,pub(super) rx:quinn::RecvStream}
    // Five actual QUIC streams, each explicitly bound to one class in the
    // test fixture. This is not production ALPN or owner message negotiation.
    async fn write_wire(w:&mut Wire,record:&[u8])->ResultType<()>{
        w.tx.write_all(&(record.len() as u32).to_be_bytes()).await?;
        w.tx.write_all(record).await?;Ok(())
    }
    async fn read_wire(w:&mut Wire,class:Class)->ResultType<Vec<u8>>{
        let mut n=[0;4];w.rx.read_exact(&mut n).await?;
        let n=u32::from_be_bytes(n) as usize;
        if n<=WIRE_OVERHEAD||n>WIRE_OVERHEAD+class.limit(){bail!("v4 wire length");}
        let mut record=vec![0;n];w.rx.read_exact(&mut record).await?;Ok(record)
    }
    fn test_transport()->Arc<quinn::TransportConfig>{
        let mut t=quinn::TransportConfig::default();
        t.max_concurrent_bidi_streams((N as u32).into());t.max_concurrent_uni_streams(0u32.into());
        t.stream_receive_window(8192u32.into());t.receive_window(256_000u32.into());t.send_window(512_000);
        Arc::new(t)
    }
    pub(super) async fn pair()->ResultType<(Endpoint,Endpoint,Vec<Wire>,Vec<Wire>)>{
        let a=Identity::new()?;let b=Identity::new()?;
        let ac=a.cert.clone();let bc=b.cert.clone();
        let mut c=client_cfg_mode(a,bc,Duration::from_millis(50),false)?;
        let mut s=server_cfg_mode(b,ac,Duration::from_millis(50),false)?;
        c.transport_config(test_transport());s.transport_config(test_transport());
        let mut ce=Endpoint::client("127.0.0.1:0".parse()?)?;
        let se=Endpoint::server(s,"127.0.0.1:0".parse()?)?;
        ce.set_default_client_config(c);
        let (cc,sc)=tokio::try_join!(
            async{Ok::<_,hbb_common::anyhow::Error>(ce.connect(se.local_addr()?,"zzlink.localhost")?.await?)},
            async{Ok::<_,hbb_common::anyhow::Error>(se.accept().await.ok_or_else(||anyhow!("fixture closed"))?.await?)},
        )?;
        let (left,right)=tokio::try_join!(
            async{
                let mut streams=Vec::new();
                for class in CLASSES{
                    let (mut tx,mut rx)=cc.open_bi().await?;tx.set_priority(class.priority())?;
                    tx.write_all(&[class as u8]).await?;let mut reply=[0];rx.read_exact(&mut reply).await?;
                    if reply!=[class as u8]{bail!("fixture class binding");}
                    streams.push(Wire{tx,rx});
                }Ok::<_,hbb_common::anyhow::Error>(streams)
            },
            async{
                let mut streams=Vec::new();
                for class in CLASSES{
                    let (mut tx,mut rx)=sc.accept_bi().await?;tx.set_priority(class.priority())?;
                    let mut request=[0];rx.read_exact(&mut request).await?;
                    if request!=[class as u8]{bail!("fixture class binding");}
                    tx.write_all(&request).await?;streams.push(Wire{tx,rx});
                }Ok::<_,hbb_common::anyhow::Error>(streams)
            }
        )?;
        Ok((ce,se,left,right))
    }

    #[tokio::test]
    async fn appflow_v4_real_quic_file_block_does_not_block_input_audio_video(){
        let (mut tx,mut rx)=codecs();
        let (_a,_b,mut left,mut right)=timeout(Duration::from_secs(5),pair()).await.unwrap().unwrap();
        // Exercise a real control fence first; there is no predecessor.
        let setup=tx.fence(b"initial display/codec metadata".to_vec()).unwrap();
        let ci=Class::Control.index();
        write_wire(&mut left[ci],&setup).await.unwrap();
        let got=read_wire(&mut right[ci],Class::Control).await.unwrap();
        assert_eq!(rx.receive(Class::Control,&got).unwrap()[0].payload,b"initial display/codec metadata");
        tx.ack(Class::Control,&rx.ack(Class::Control)).unwrap();
        let file=tx.data(Class::File,vec![0x35;64*1024]).unwrap();
        let down=tx.data(Class::Input,b"down".to_vec()).unwrap();
        let up=tx.data(Class::Input,b"up".to_vec()).unwrap();
        // Real gamepad protobuf packets must also pass the same physical
        // Input lane while file stream flow-control is blocked.
        let gamepad_message = |sequence: u8, pressed: bool, reset: bool| {
            let mut wire = vec![0;58];
            wire[0]=1; wire[1]=sequence; wire[9]=if reset {0x80} else {1};
            if pressed { wire[11]=0x10; }
            let mut msg=proto::Message::new(); msg.set_gamepad_input(wire.into()); msg
        };
        let gamepad_reset=gamepad_message(1,false,true);
        let gamepad_down=gamepad_message(2,true,false);
        let gamepad_up=gamepad_message(3,false,false);
        let (gr,gr_wire)=tx.message(&gamepad_reset).unwrap();
        let (gd,gd_wire)=tx.message(&gamepad_down).unwrap();
        let (gu,gu_wire)=tx.message(&gamepad_up).unwrap();
        assert_eq!([gr,gd,gu],[Class::Input;3]);
        let gr_bytes=gamepad_reset.write_to_bytes().unwrap();
        let gd_bytes=gamepad_down.write_to_bytes().unwrap();
        let gu_bytes=gamepad_up.write_to_bytes().unwrap();
        let audio=tx.data(Class::Audio,b"audio".to_vec()).unwrap();
        let video=tx.data(Class::Video,b"video".to_vec()).unwrap();
        let mut lfile=left.pop().unwrap();let mut rfile=right.pop().unwrap();
        let (blocked,())=tokio::join!(
            timeout(Duration::from_millis(500),write_wire(&mut lfile,&file)),
            async{
                tokio::time::sleep(Duration::from_millis(50)).await;
                for (class,wire,expected) in [(Class::Input,down,b"down".as_slice()),(Class::Input,up,b"up".as_slice()),(gr,gr_wire,gr_bytes.as_slice()),(gd,gd_wire,gd_bytes.as_slice()),(gu,gu_wire,gu_bytes.as_slice()),(Class::Audio,audio,b"audio".as_slice()),(Class::Video,video,b"video".as_slice())]{
                    let i=class.index();write_wire(&mut left[i],&wire).await.unwrap();
                    let got=timeout(Duration::from_millis(300),read_wire(&mut right[i],class)).await.unwrap().unwrap();
                    assert_eq!(rx.receive(class,&got).unwrap()[0].payload,expected);
                    tx.ack(class,&rx.ack(class)).unwrap();
                }
            }
        );
        assert!(blocked.is_err(),"file unexpectedly completed without receive credit");
        assert_eq!(tx.replay(Class::Input).count(),0);
        assert_eq!(tx.replay(Class::File).count(),1);
        // Close uncertain partial QUIC. Emulate the retained authenticated
        // TCP path: each record retains its class and original ciphertext,
        // with outer per-direction transport encryption independent of v4.
        // This is an isolated physical fallback, not production bridge wiring.
        drop(lfile);drop(rfile);drop(left);drop(right);drop(_a);drop(_b);
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (c,s)=tokio::join!(tokio::net::TcpStream::connect(listener.local_addr().unwrap()),listener.accept());
        let c=c.unwrap();let s=s.unwrap().0;let ca=c.local_addr().unwrap();let sa=s.local_addr().unwrap();
        let mut relay_c=FramedStream::from(c,ca);let mut relay_s=FramedStream::from(s,sa);
        let key=secretbox::gen_key();let a=fresh();let b=fresh();
        let transcript=KxTranscript{initiator_pk:&a,responder_pk:&b,advertised:1,picked:1};
        relay_c.set_key_split(key.clone(),true,&transcript).unwrap();
        relay_s.set_key_split(key,false,&transcript).unwrap();
        let mut frame=vec![Class::File as u8];
        frame.extend_from_slice(tx.replay(Class::File).next().unwrap());
        let (sent,got)=tokio::join!(relay_c.send_raw(frame),relay_s.next());
        sent.unwrap();let got=got.unwrap().unwrap();
        assert_eq!(got[0],Class::File as u8);let got=&got[1..];
        assert_eq!(rx.receive(Class::File,&got).unwrap()[0].payload,vec![0x35;64*1024]);
        assert!(rx.receive(Class::File,&got).unwrap().is_empty());
        tx.ack(Class::File,&rx.ack(Class::File)).unwrap();assert_eq!(tx.replay(Class::File).count(),0);
    }
}
