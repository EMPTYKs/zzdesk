//! Isolated adapter contract for a real owner Bridge integration. This does
//! not install a Stream variant. The bridge must authenticate the owner and
//! route epoch before calling these methods, and must carry exact v4 frame
//! bytes on the designated QUIC class stream (all classes share relay).
use super::*;
use super::driver::{AppDriver,SendTicket,Delivery,DeliveryToken};

const CARRIER_DOMAIN:&[u8]=b"ZZLink/AppFlow/v4/carrier\0";
const CARRIER_HEAD:usize=CARRIER_DOMAIN.len()+32+8+1+1+4;
const MAX_CARRIER_BODY:usize=20*1024;
const ACK_BURST:usize=8;
pub(in crate::zzlink) fn is_carrier(bytes:&[u8])->bool{bytes.starts_with(CARRIER_DOMAIN)}
pub(in crate::zzlink) fn carrier_identity(bytes:&[u8])->ResultType<(Id,u64)>{
    if bytes.len()<=CARRIER_HEAD||bytes.len()>CARRIER_HEAD+MAX_CARRIER_BODY||!is_carrier(bytes){bail!("v4 carrier domain/size");}
    let i=CARRIER_DOMAIN.len();
    Ok((bytes[i..i+32].try_into()?,u64::from_be_bytes(bytes[i+32..i+40].try_into()?)))
}

#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub(in crate::zzlink) enum Path{Relay,Quic,Shared}
/// A production constructor belongs only to authenticated Bridge route
/// confirmation, not a UI display string, peer frame or unverified address.
#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub(in crate::zzlink) struct RoutePermit{session:Id,epoch:u64,path:Path}
impl RoutePermit{
    pub(in crate::zzlink) fn new(session:Id,epoch:u64,path:Path)->Self{Self{session,epoch,path}}
    pub(in crate::zzlink) fn session(self)->Id{self.session}
    pub(in crate::zzlink) fn epoch(self)->u64{self.epoch}
    pub(in crate::zzlink) fn path(self)->Path{self.path}
}#[derive(Debug,Clone,Copy,PartialEq,Eq)]
enum Kind{Fragment=1,Ack=2}
struct CarrierFrame{kind:Kind,class:Class,wire:Vec<u8>}
impl CarrierFrame{
    fn encode(&self,p:RoutePermit)->ResultType<Vec<u8>>{
        if self.wire.is_empty()||self.wire.len()>MAX_CARRIER_BODY{bail!("v4 carrier frame size");}
        let mut b=CARRIER_DOMAIN.to_vec();b.extend_from_slice(&p.session);b.extend_from_slice(&p.epoch.to_be_bytes());
        b.push(self.kind as u8);b.push(self.class as u8);b.extend_from_slice(&(self.wire.len() as u32).to_be_bytes());
        b.extend_from_slice(&self.wire);Ok(b)
    }
    fn decode(p:RoutePermit,physical:Class,b:&[u8])->ResultType<Self>{
        if b.len()<=CARRIER_HEAD||b.len()>CARRIER_HEAD+MAX_CARRIER_BODY||!b.starts_with(CARRIER_DOMAIN){bail!("v4 carrier domain/size");}
        let mut i=CARRIER_DOMAIN.len();
        if b[i..i+32]!=p.session{bail!("v4 carrier owner");}i+=32;
        if u64::from_be_bytes(b[i..i+8].try_into()?)!=p.epoch{bail!("v4 stale carrier epoch");}i+=8;
        let kind=match b[i]{1=>Kind::Fragment,2=>Kind::Ack,_=>bail!("v4 carrier kind")};i+=1;
        let class=CLASSES.get(b[i] as usize).copied().ok_or_else(||anyhow!("v4 carrier class"))?;i+=1;
        let n=u32::from_be_bytes(b[i..i+4].try_into()?) as usize;i+=4;
        if b.len()-i!=n||n==0||n>MAX_CARRIER_BODY{bail!("v4 carrier length");}
        // ACKs ride control, fragments on their class. The single retained
        // relay is explicitly shared, not falsely presented as five streams.
        if p.path==Path::Quic&&physical!=if kind==Kind::Ack{Class::Control}else{class}{
            bail!("v4 wrong physical class");
        }
        Ok(Self{kind,class,wire:b[i..].to_vec()})
    }
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
struct Cursor{ticket:SendTicket,offset:usize}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Pending{Ack{class:Class,accepted:u64},Fragment{cursor:Cursor,next:usize}}
pub(super) struct Egress{pub(super) class:Class,pub(super) wire:Vec<u8>}
pub(super) struct Adapter{
    driver:AppDriver,permit:RoutePermit,
    next_seq:[u64;N],offset:[usize;N],
    acks:[Option<Vec<u8>>;N],
    pending:[Option<Pending>;N],ack_burst:usize,
}
impl Adapter{
    pub(in crate::zzlink) fn new(driver:AppDriver,permit:RoutePermit)->ResultType<Self>{
        if driver.session()!=permit.session||permit.epoch==0{bail!("v4 adapter owner/epoch");}
        Ok(Self{driver,permit,next_seq:[0;N],offset:[0;N],acks:std::array::from_fn(|_|None),
            pending:[None;N],ack_burst:0})
    }
    pub(super) fn permit(&self)->RoutePermit{self.permit}
    pub(super) fn input_progress(&self)->(u64,u64,bool){
        let acked=self.driver.peer_acked(Class::Input);
        (acked,self.next_seq[Class::Input.index()].max(acked),self.driver.pending_class(Class::Control))
    }
    pub(super) fn can_send(&self,m:&proto::Message)->ResultType<bool>{self.driver.can_send(m)}
    pub(super) fn send_message(&mut self,m:&proto::Message)->ResultType<SendTicket>{self.driver.send_message(m)}
    pub(super) fn receive_message(&mut self)->ResultType<Option<Delivery>>{self.driver.receive_message()}
    pub(super) fn accepted(&mut self,t:DeliveryToken)->ResultType<()>{
        let class=t.class();let ack=self.driver.accepted(t)?;
        self.acks[class.index()]=Some(ack);Ok(())
    }
    pub(super) fn reject_delivery(&mut self){self.driver.reject_delivery();}
    /// The confirmed route can advance only for the very same owner.
    /// Fragment cursors restart on uncertain physical outcome, but the
    /// logical driver retains counters, ciphertext, accepted ACKs and
    /// partially reassembled messages. No new login and no key reset.
    pub(super) fn route_changed(&mut self,permit:RoutePermit)->ResultType<()>{
        if permit.session!=self.permit.session||permit.epoch<=self.permit.epoch{bail!("v4 invalid route change");}
        self.permit=permit;self.pending=[None;N];self.offset=[0;N];self.ack_burst=0;
        for c in CLASSES{
            let ix=c.index();
            self.next_seq[ix]=self.driver.oldest_pending(c);
            self.acks[ix]=Some(self.driver.accepted_ack(c));
        }
        Ok(())
    }
    /// Choose one authenticated carrier record for an independently
    /// writable physical class. Caller must acknowledge successful queue
    /// admission, or leave the cursor unchanged for backpressure/retry.
    pub(super) fn next_egress(&mut self,class:Class)->ResultType<Option<Egress>>{
        let ix=class.index();
        if self.pending[ix].is_some(){bail!("v4 outstanding egress admission");}
        let ticket=SendTicket::new(class,self.next_seq[ix]);
        let data=self.driver.outgoing_chunk(ticket,self.offset[ix]);
        // A ticket may not exist yet (next unsent sequence). Driver reports
        // this separately from a retired prefix or real protocol failure.
        let data=match data{
            Ok(v)=>v,
            Err(e)=>if self.driver.is_unsent(ticket){None}else{return Err(e);},
        };
        if class==Class::Control&&(self.ack_burst<ACK_BURST||data.is_none()){
            if let Some((i,ack))=self.acks.iter().enumerate().find_map(|(i,a)|a.as_ref().map(|a|(i,a))){
                let c=CLASSES[i];
                let frame=CarrierFrame{kind:Kind::Ack,class:c,wire:ack.clone()}.encode(self.permit)?;
                self.pending[ix]=Some(Pending::Ack{class:c,accepted:self.driver.accepted_count(c)});
                return Ok(Some(Egress{class,wire:frame}));
            }
        }
        if let Some((wire,next))=data{
            let frame=CarrierFrame{kind:Kind::Fragment,class,wire}.encode(self.permit)?;
            self.pending[ix]=Some(Pending::Fragment{cursor:Cursor{ticket,offset:self.offset[ix]},next});
            return Ok(Some(Egress{class,wire:frame}));
        }
        // The ticket has either been fully enqueued or cumulatively retired.
        // Do not advance beyond the driver's next allocated logical record.
        if self.driver.was_allocated(ticket){
            self.next_seq[ix]=self.next_seq[ix].checked_add(1).ok_or_else(||anyhow!("v4 egress sequence exhausted"))?;
            self.offset[ix]=0;
        }
        Ok(None)
    }
    pub(super) fn enqueued(&mut self,class:Class,success:bool)->ResultType<()>{
        let ix=class.index();let p=self.pending[ix].take().ok_or_else(||anyhow!("v4 missing egress admission"))?;
        if !success{return Ok(());} // retry exact fragment, no nonce changes
        match p{
            Pending::Ack{class:c,accepted}=>{
                // The caller serializes app acceptance and egress admission.
                // If acceptance happened while this ACK was in flight, keep
                // a potentially newer cumulative token instead of dropping it.
                if self.driver.accepted_count(c)==accepted{self.acks[c.index()]=None;}
                self.ack_burst=self.ack_burst.saturating_add(1);
            }
            Pending::Fragment{cursor,next}=>{
                if cursor.ticket.seq()!=self.next_seq[ix]||cursor.offset!=self.offset[ix]{bail!("v4 egress cursor changed");}
                self.offset[ix]=next;if class==Class::Control{self.ack_burst=0;}
            }
        }
        Ok(())
    }
    pub(super) fn receive_carrier(&mut self,permit:RoutePermit,physical:Class,wire:&[u8])->ResultType<()>{
        if permit!=self.permit{bail!("v4 unconfirmed carrier permit");}
        let c=CarrierFrame::decode(permit,physical,wire)?;
        match c.kind{
            Kind::Fragment=>self.driver.receive_chunk(c.class,&c.wire),
            Kind::Ack=>self.driver.receive_ack(c.class,&c.wire),
        }
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    use super::super::driver::Negotiated;
    fn pair()->(Adapter,Adapter){
        hbb_common::sodiumoxide::init().unwrap();
        let root=secretbox::gen_key();let session=fresh();
        let l=super::super::driver::offer(&root,&session,0,true,true).unwrap().unwrap();
        let r=super::super::driver::offer(&root,&session,1,true,true).unwrap().unwrap();
        let a=AppDriver::new(Negotiated::select(root.clone(),session,0,true,true,Some(&r)).unwrap().unwrap()).unwrap();
        let b=AppDriver::new(Negotiated::select(root,session,1,true,true,Some(&l)).unwrap().unwrap()).unwrap();
        let permit=RoutePermit{session,epoch:1,path:Path::Quic};
        (Adapter::new(a,permit).unwrap(),Adapter::new(b,permit).unwrap())
    }
    fn file()->proto::Message{
        let mut f=proto::FileTransferBlock::new();f.id=1;f.data=vec![1;128*1024].into();
        let mut r=proto::FileResponse::new();r.set_block(f);let mut m=proto::Message::new();m.set_file_response(r);m
    }
    fn pump(a:&mut Adapter,b:&mut Adapter,c:Class){
        // A finite test loop handles the deliberate cursor-advance/no-data
        // tick at the end of each logical message.
        for _ in 0..128{
            if let Some(frame)=a.next_egress(c).unwrap(){
                b.receive_carrier(b.permit,frame.class,&frame.wire).unwrap();a.enqueued(c,true).unwrap();
            }
        }
    }
    #[test]
    fn appflow_v4_adapter_backpressure_path_epoch_and_app_ack(){
        let (mut a,mut b)=pair();let message=file();
        let ticket=a.send_message(&message).unwrap();
        let first=a.next_egress(Class::File).unwrap().unwrap();
        assert!(b.receive_carrier(b.permit,Class::Input,&first.wire).is_err());
        a.enqueued(Class::File,false).unwrap();
        let repeat=a.next_egress(Class::File).unwrap().unwrap();assert_eq!(repeat.wire,first.wire);
        b.receive_carrier(b.permit,Class::File,&repeat.wire).unwrap();a.enqueued(Class::File,true).unwrap();
        assert!(b.receive_message().unwrap().is_none());
        let old=a.permit;let next=RoutePermit{session:old.session,epoch:2,path:Path::Relay};
        a.route_changed(next).unwrap();b.route_changed(next).unwrap();
        assert!(b.receive_carrier(old,Class::File,&repeat.wire).is_err());
        pump(&mut a,&mut b,Class::File);
        let delivered=b.receive_message().unwrap().unwrap();assert_eq!(delivered.message(),&message);
        // No ACK merely from fragment/reassembly/codec arrival.
        assert_eq!(a.driver.replay_tickets(Class::File),vec![ticket]);
        b.accepted(delivered.token()).unwrap();pump(&mut b,&mut a,Class::Control);
        assert!(a.driver.replay_tickets(Class::File).is_empty());
        assert!(b.receive_message().unwrap().is_none());
        assert!(a.route_changed(next).is_err());
    }
}
