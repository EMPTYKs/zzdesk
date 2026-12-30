//! Isolated application-flow activation gate. Control records travel only on
//! the existing authenticated, ordered owner stream; new physical streams
//! cannot deliver application data until the gate confirms BOTH sides.
//! This module does not alter login, Stream, the old bridge or normal routing.
use super::*;
use super::driver::{self,Negotiated,AppDriver};

pub(super) const OFFER_DOMAIN:&[u8]=b"ZZLink/AppFlow/v4/activation-offer\0";
pub(super) const FRAME_DOMAIN:&[u8]=b"ZZLink/AppFlow/v4/activation-control\0";
const FRAME_HEAD:usize=FRAME_DOMAIN.len()+32+32+8+1+1+8+8;
const HELD_COUNT:usize=32;
const HELD_BYTES:usize=2*1024*1024;

fn activation_key(root:&secretbox::Key,session:&Id,role:u8)->ResultType<hmacsha256::Key>{
    Ok(hmacsha256::Key(derive(root,session,role,Class::Control,4)?.0))
}
pub(super) fn offer(root:&secretbox::Key,session:&Id,attempt:&Id,epoch:u64,role:u8,authorized:bool,enabled:bool)->ResultType<Option<Vec<u8>>>{
    if attempt==&[0;32]||epoch==0||role>1{bail!("v4 activation identity");}
    let Some(profile)=driver::offer(root,session,role,authorized,enabled)? else{return Ok(None);};
    let mut b=OFFER_DOMAIN.to_vec();b.extend_from_slice(session);b.extend_from_slice(attempt);
    b.extend_from_slice(&epoch.to_be_bytes());b.push(role);b.extend_from_slice(&profile);
    let tag=hmacsha256::authenticate(&b,&activation_key(root,session,role)?);b.extend_from_slice(&tag.0);
    Ok(Some(b))
}
pub(super) fn verify_offer(root:&secretbox::Key,session:&Id,attempt:&Id,epoch:u64,role:u8,wire:&[u8])->ResultType<Vec<u8>>{
    let expected=offer(root,session,attempt,epoch,role,true,true)?.unwrap();
    if wire.len()!=expected.len(){bail!("v4 activation offer length");}
    let end=wire.len()-hmacsha256::TAGBYTES;
    let tag=hmacsha256::Tag::from_slice(&wire[end..]).ok_or_else(||anyhow!("v4 activation offer tag"))?;
    if !hmacsha256::verify(&tag,&wire[..end],&activation_key(root,session,role)?)||wire[..end]!=expected[..end]{
        bail!("v4 activation offer/profile/session/attempt/epoch mismatch");
    }
    Ok(wire[OFFER_DOMAIN.len()+32+32+8+1..end].to_vec())
}

#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub(super) enum Code{Drain=1,Drained=2,Ready=3,Commit=4,CommitAck=5,Confirm=6,Confirmed=7,Abort=8}
impl Code{
    fn parse(v:u8)->ResultType<Self>{Ok(match v{
        1=>Self::Drain,2=>Self::Drained,3=>Self::Ready,4=>Self::Commit,
        5=>Self::CommitAck,6=>Self::Confirm,7=>Self::Confirmed,8=>Self::Abort,
        _=>bail!("v4 activation control kind"),
    })}
}
// Authenticated pre-response decline/abort uses the same owner/attempt/
// epoch control domain. No unilateral legacy detach after an unanswered
// offer: wait for the peer's signed stop, or terminate on uncertainty.
pub(super) fn stop(root:&secretbox::Key,session:&Id,attempt:&Id,epoch:u64,role:u8,counts:Counts)->ResultType<Vec<u8>>{
    if role>1||epoch==0{bail!("v4 stop identity");}
    let mut b=FRAME_DOMAIN.to_vec();b.extend_from_slice(session);b.extend_from_slice(attempt);
    b.extend_from_slice(&epoch.to_be_bytes());b.push(role);b.push(Code::Abort as u8);
    b.extend_from_slice(&counts.sent.to_be_bytes());b.extend_from_slice(&counts.applied.to_be_bytes());
    let tag=hmacsha256::authenticate(&b,&activation_key(root,session,role)?);b.extend_from_slice(&tag.0);Ok(b)
}
pub(super) fn verify_stop(root:&secretbox::Key,session:&Id,attempt:&Id,epoch:u64,role:u8,wire:&[u8])->ResultType<()>{
    if wire.len()!=FRAME_HEAD+hmacsha256::TAGBYTES||!wire.starts_with(FRAME_DOMAIN){bail!("v4 stop frame");}
    let i=FRAME_DOMAIN.len();
    if &wire[i..i+32]!=session||&wire[i+32..i+64]!=attempt||
       u64::from_be_bytes(wire[i+64..i+72].try_into()?)!=epoch||wire[i+72]!=role||wire[i+73]!=Code::Abort as u8{
        bail!("v4 stop binding");
    }
    let tag=hmacsha256::Tag::from_slice(&wire[FRAME_HEAD..]).ok_or_else(||anyhow!("v4 stop tag"))?;
    if !hmacsha256::verify(&tag,&wire[..FRAME_HEAD],&activation_key(root,session,role)?){bail!("v4 stop authentication");}
    Ok(())
}#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub(super) struct Counts{pub(super) sent:u64,pub(super) applied:u64}
#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub(super) enum Stage{Draining,Ready,Committing,Active,Aborting,Legacy,Failed}
#[derive(Debug)]
pub(super) enum Submit{Legacy(proto::Message),Held,V4(proto::Message),Backpressure(proto::Message)}
pub(super) struct Gate{
    profile:Option<Negotiated>,root:secretbox::Key,session:Id,attempt:Id,epoch:u64,role:u8,
    stage:Stage,counts:Counts,
    drain_sent:bool,peer_drain:Option<u64>,drained_sent:bool,peer_drained:bool,
    ready_sent:bool,peer_ready:bool,commit_sent:bool,peer_commit:bool,
    commit_ack_sent:bool,peer_commit_ack:bool,confirm_sent:bool,peer_confirm:bool,
    confirmed_sent:bool,abort_sent:bool,peer_abort:bool,pending:Option<Code>,
    held:VecDeque<proto::Message>,held_bytes:usize,held_draining:bool,held_dispatch_bytes:usize,held_dispatch_count:usize,
}
impl Gate{
    /// Called only after the existing authenticated owner is live, not for
    /// ordinary file/tunnel/login sessions. The caller tracks exact counts
    /// from the same owner stream baseline (application messages, excluding
    /// these activation controls) and has already obtained both offers.
    pub(super) fn begin(root:secretbox::Key,session:Id,attempt:Id,epoch:u64,role:u8,authorized:bool,enabled:bool,peer_offer:Option<&[u8]>,counts:Counts)->ResultType<Option<Self>>{
        if offer(&root,&session,&attempt,epoch,role,authorized,enabled)?.is_none(){return Ok(None);}
        let Some(peer)=peer_offer else{return Ok(None);};
        let peer=match verify_offer(&root,&session,&attempt,epoch,1-role,peer){
            Ok(p)=>p,Err(_)=>return Ok(None), // no new wire was committed
        };
        let Some(profile)=Negotiated::select(root.clone(),session,role,authorized,enabled,Some(&peer))? else{return Ok(None);};
        Ok(Some(Self{profile:Some(profile),root,session,attempt,epoch,role,stage:Stage::Draining,counts,
            drain_sent:false,peer_drain:None,drained_sent:false,peer_drained:false,
            ready_sent:false,peer_ready:false,commit_sent:false,peer_commit:false,commit_ack_sent:false,peer_commit_ack:false,
            confirm_sent:false,peer_confirm:false,confirmed_sent:false,abort_sent:false,peer_abort:false,pending:None,
            held:VecDeque::new(),held_bytes:0,held_draining:false,held_dispatch_bytes:0,held_dispatch_count:0}))
    }
    pub(super) fn stage(&self)->Stage{self.stage}
    pub(super) fn committed(&self)->bool{self.commit_sent||self.peer_commit||self.stage==Stage::Active}
    /// Application dispatcher must use this gate BEFORE any old-stream send.
    /// No old application message can be sent once quiesce begins. A full
    /// bounded queue returns the original message to the caller; never drop
    /// or send it around the gate. New flow is only selected in Active.
    pub(super) fn submit(&mut self,m:proto::Message)->ResultType<Submit>{
        match self.stage{
            Stage::Legacy if self.held.is_empty()&&!self.held_draining=>Ok(Submit::Legacy(m)),
            Stage::Active if self.held.is_empty()&&!self.held_draining=>Ok(Submit::V4(m)),
            Stage::Failed=>bail!("v4 activation owner failed"),
            _=>{
                let n=usize::try_from(m.compute_size())?;
                if self.held.len()+self.held_dispatch_count>=HELD_COUNT||n>HELD_BYTES||self.held_bytes+n>HELD_BYTES{
                    return Ok(Submit::Backpressure(m));
                }
                self.held_bytes+=n;self.held.push_back(m);Ok(Submit::Held)
            }
        }
    }
    /// The application consumer increments only after its existing handler
    /// accepted an old-stream message. Receiving marker bytes alone is not
    /// enough. No old application frame is legal beyond the peer's marker.
    pub(super) fn legacy_can_deliver(&self)->bool{
        !matches!(self.stage,Stage::Active|Stage::Failed)&&
            (self.stage==Stage::Legacy||self.peer_drain.map_or(true,|n|self.counts.applied<n))
    }    pub(super) fn legacy_applied(&mut self)->ResultType<()>{
        if self.stage==Stage::Active||self.stage==Stage::Failed{bail!("v4 old app frame after activation");}
        let next=self.counts.applied.checked_add(1).ok_or_else(||anyhow!("v4 drain receive counter"))?;
        if self.stage!=Stage::Legacy&&self.peer_drain.is_some_and(|expected|next>expected){self.stage=Stage::Failed;bail!("v4 old app frame after drain marker");}
        self.counts.applied=next;Ok(())
    }
    /// Held messages become accessible only after authenticated bilateral
    /// resolution. Preserve FIFO order; root adapter dispatches them to
    /// the chosen mode (and handles backpressure) before newer app sends.
    pub(super) fn take_held(&mut self)->ResultType<VecDeque<proto::Message>>{
        if !matches!(self.stage,Stage::Active|Stage::Legacy){bail!("v4 activation unresolved");}
        if self.held_draining{bail!("v4 held dispatch still pending");}
        self.held_draining=!self.held.is_empty();
        self.held_dispatch_count=self.held.len();self.held_dispatch_bytes=self.held.iter().map(|m|m.compute_size() as usize).sum();
        // Bytes remain charged until dispatch success, even while the
        // application adapter temporarily owns the queue batch.
        Ok(std::mem::take(&mut self.held))
    }
    pub(super) fn held_flushed(&mut self,success:bool)->ResultType<()>{
        if !self.held_draining||!success||self.held_dispatch_bytes>self.held_bytes{self.stage=Stage::Failed;bail!("v4 held queue dispatch failed");}
        self.held_bytes-=self.held_dispatch_bytes;self.held_dispatch_bytes=0;self.held_dispatch_count=0;self.held_draining=false;Ok(())
    }
    pub(super) fn prepare_driver(&mut self)->ResultType<AppDriver>{
        if !self.committed(){bail!("v4 carrier prepare before bilateral commit");}
        AppDriver::new(self.profile.take().ok_or_else(||anyhow!("v4 carrier already prepared"))?)
    }    pub(super) fn into_driver(&mut self)->ResultType<AppDriver>{
        if self.stage!=Stage::Active{bail!("v4 activation incomplete");}
        AppDriver::new(self.profile.take().ok_or_else(||anyhow!("v4 activation already consumed"))?)
    }
    fn encode(&self,code:Code)->ResultType<Vec<u8>>{
        let mut b=FRAME_DOMAIN.to_vec();b.extend_from_slice(&self.session);b.extend_from_slice(&self.attempt);
        b.extend_from_slice(&self.epoch.to_be_bytes());b.push(self.role);b.push(code as u8);
        b.extend_from_slice(&self.counts.sent.to_be_bytes());b.extend_from_slice(&self.counts.applied.to_be_bytes());
        let tag=hmacsha256::authenticate(&b,&activation_key(&self.root,&self.session,self.role)?);b.extend_from_slice(&tag.0);Ok(b)
    }
    fn decode(&self,b:&[u8])->ResultType<(Code,Counts)>{
        if b.len()!=FRAME_HEAD+hmacsha256::TAGBYTES||!b.starts_with(FRAME_DOMAIN){bail!("v4 activation control length/domain");}
        let tag=hmacsha256::Tag::from_slice(&b[FRAME_HEAD..]).ok_or_else(||anyhow!("v4 activation tag"))?;
        if !hmacsha256::verify(&tag,&b[..FRAME_HEAD],&activation_key(&self.root,&self.session,1-self.role)?){bail!("v4 activation control authentication");}
        let mut i=FRAME_DOMAIN.len();
        if b[i..i+32]!=self.session||b[i+32..i+64]!=self.attempt{bail!("v4 activation control binding");}i+=64;
        if u64::from_be_bytes(b[i..i+8].try_into()?)!=self.epoch||b[i+8]!=1-self.role{bail!("v4 activation epoch/role");}i+=9;
        let code=Code::parse(b[i])?;i+=1;
        let sent=u64::from_be_bytes(b[i..i+8].try_into()?);i+=8;
        let applied=u64::from_be_bytes(b[i..i+8].try_into()?);
        Ok((code,Counts{sent,applied}))
    }
    fn drained(&self)->bool{
        self.drain_sent&&self.drained_sent&&self.peer_drained&&self.peer_drain==Some(self.counts.applied)
    }
    fn exact(&self,c:Counts)->bool{c.sent==self.counts.applied&&c.applied==self.counts.sent}
    /// Produces one ordered control frame. Caller MUST report successful
    /// old encrypted-stream send before polling/processing another frame.
    pub(super) fn next_control(&mut self)->ResultType<Option<(Code,Vec<u8>)>>{
        if self.pending.is_some(){bail!("v4 activation write unresolved");}
        let code=match self.stage{
            Stage::Aborting if !self.abort_sent=>Some(Code::Abort),
            Stage::Draining|Stage::Ready|Stage::Committing=>{
                if !self.drain_sent{Some(Code::Drain)}
                else if !self.drained_sent&&self.peer_drain==Some(self.counts.applied){Some(Code::Drained)}
                else if !self.ready_sent&&self.drained(){Some(Code::Ready)}
                else if self.role==0&&self.ready_sent&&self.peer_ready&&!self.commit_sent{Some(Code::Commit)}
                else if self.role==1&&self.peer_commit&&!self.commit_ack_sent{Some(Code::CommitAck)}
                else if self.role==0&&self.peer_commit_ack&&!self.confirm_sent{Some(Code::Confirm)}
                else if self.role==1&&self.peer_confirm&&!self.confirmed_sent{Some(Code::Confirmed)}
                else{None}
            }
            _=>None,
        };
        if let Some(c)=code{let b=self.encode(c)?;self.pending=Some(c);Ok(Some((c,b)))}else{Ok(None)}
    }
    pub(super) fn sent(&mut self,code:Code,success:bool)->ResultType<()>{
        if self.stage==Stage::Failed||self.pending.take()!=Some(code)||!success{self.stage=Stage::Failed;bail!("v4 activation uncertain control write");}
        match code{
            Code::Drain=>self.drain_sent=true,
            Code::Drained=>self.drained_sent=true,
            Code::Ready=>{self.ready_sent=true;self.stage=Stage::Ready;}
            Code::Commit=>{self.commit_sent=true;self.stage=Stage::Committing;}
            Code::CommitAck=>self.commit_ack_sent=true,
            Code::Confirm=>self.confirm_sent=true,
            Code::Confirmed=>{self.confirmed_sent=true;self.stage=Stage::Active;}
            Code::Abort=>{self.abort_sent=true;if self.peer_abort{self.stage=Stage::Legacy;self.profile=None;}}
        }Ok(())
    }
    pub(super) fn receive(&mut self,wire:&[u8])->ResultType<()>{
        let result=self.receive_inner(wire);
        if result.is_err()&&self.committed(){self.stage=Stage::Failed;}
        result
    }
    fn receive_inner(&mut self,wire:&[u8])->ResultType<()>{
        if self.stage==Stage::Failed||self.pending.is_some(){bail!("v4 activation concurrent unresolved send or terminal owner");}
        let (code,c)=self.decode(wire)?;
        match code{
            Code::Abort=>{
                if self.committed(){self.stage=Stage::Failed;bail!("v4 unilateral downgrade after commit");}
                self.peer_abort=true;self.stage=Stage::Aborting;
                if self.abort_sent{self.stage=Stage::Legacy;self.profile=None;}
                return Ok(());
            }
            // Late in-flight precommit control is ignored while the old
            // framing remains in authenticated bilateral abort.
            _ if matches!(self.stage,Stage::Aborting|Stage::Legacy)=>{
                if matches!(code,Code::Commit|Code::CommitAck|Code::Confirm|Code::Confirmed){
                    self.stage=Stage::Failed;bail!("v4 commit raced abort");
                }
                return Ok(());
            }
            _ if matches!(self.stage,Stage::Active|Stage::Failed)=>bail!("v4 unexpected control after activation resolution"),
            _=>{}
        }
        match code{
            Code::Drain if self.peer_drain.is_none()&&c.sent>=self.counts.applied&&c.applied<=self.counts.sent=>{
                self.peer_drain=Some(c.sent);
            }
            Code::Drained if self.drain_sent&&!self.peer_drained&&c.applied==self.counts.sent&&self.peer_drain==Some(c.sent)=>{
                self.peer_drained=true;
            }
            Code::Ready if self.drained()&&!self.peer_ready&&self.exact(c)=>{
                self.peer_ready=true;
            }
            Code::Commit if self.role==1&&self.ready_sent&&self.peer_ready&&!self.peer_commit&&self.exact(c)=>{
                self.peer_commit=true;self.stage=Stage::Committing;
            }
            Code::CommitAck if self.role==0&&self.commit_sent&&!self.peer_commit_ack&&self.exact(c)=>{
                self.peer_commit_ack=true;
            }
            Code::Confirm if self.role==1&&self.commit_ack_sent&&!self.peer_confirm&&self.exact(c)=>{
                self.peer_confirm=true;
            }
            Code::Confirmed if self.role==0&&self.confirm_sent&&self.exact(c)=>{
                self.stage=Stage::Active;
            }
            _=>bail!("v4 activation invalid phase/counters"),
        }
        Ok(())
    }
    /// Before commit, retain the old framing and perform explicit bilateral
    /// abort; only after peer resolves it is it safe to deliver held app
    /// messages. A timeout after a commit/pending uncertain write is terminal
    /// for this owner, never a unilateral legacy downgrade.
    pub(super) fn adopt_pre_response_stop(&mut self)->ResultType<()>{
        if self.stage!=Stage::Draining||self.drain_sent||self.pending.is_some()||self.committed(){
            bail!("v4 pre-response stop cannot be adopted");
        }
        // Controller already sent the same authenticated Abort on the old
        // owner stream before this late response. Do not send it twice.
        self.abort_sent=true;self.stage=Stage::Aborting;Ok(())
    }    pub(super) fn timeout(&mut self)->ResultType<()>{
        if self.committed()||self.pending.is_some()||self.stage==Stage::Aborting{
            self.stage=Stage::Failed;bail!("v4 activation timeout with uncertain peer");
        }
        if !matches!(self.stage,Stage::Legacy|Stage::Failed){self.stage=Stage::Aborting;}
        Ok(())
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    fn endpoints()->(Gate,Gate){
        hbb_common::sodiumoxide::init().unwrap();
        let root=secretbox::gen_key();let session=fresh();let attempt=fresh();
        let a=offer(&root,&session,&attempt,1,0,true,true).unwrap().unwrap();
        let b=offer(&root,&session,&attempt,1,1,true,true).unwrap().unwrap();
        // Left sent seven old messages, but right has applied only five.
        let left=Gate::begin(root.clone(),session,attempt,1,0,true,true,Some(&b),Counts{sent:7,applied:3}).unwrap().unwrap();
        let right=Gate::begin(root,session,attempt,1,1,true,true,Some(&a),Counts{sent:3,applied:5}).unwrap().unwrap();
        (left,right)
    }
    fn step(a:&mut Gate,b:&mut Gate)->Option<Code>{
        let (c,wire)=a.next_control().unwrap()?;
        a.sent(c,true).unwrap();b.receive(&wire).unwrap();Some(c)
    }
    fn input()->proto::Message{
        let mut k=proto::KeyEvent::new();k.down=true;k.set_chr(65);
        let mut m=proto::Message::new();m.set_key_event(k);m
    }
    #[test]
    fn appflow_v4_activation_requires_exact_drain_mutual_commit_and_held_order(){
        let (mut a,mut b)=endpoints();
        assert!(matches!(a.submit(input()).unwrap(),Submit::Held));
        assert!(a.take_held().is_err());assert!(a.into_driver().is_err());
        assert_eq!(step(&mut a,&mut b),Some(Code::Drain));
        assert_eq!(step(&mut b,&mut a),Some(Code::Drain));
        assert_eq!(step(&mut a,&mut b),Some(Code::Drained));
        assert!(b.next_control().unwrap().is_none()); // applied still 5, not 7
        b.legacy_applied().unwrap();b.legacy_applied().unwrap();
        assert_eq!(step(&mut b,&mut a),Some(Code::Drained));
        assert_eq!(step(&mut a,&mut b),Some(Code::Ready));
        assert_eq!(step(&mut b,&mut a),Some(Code::Ready));
        assert_eq!(step(&mut a,&mut b),Some(Code::Commit));
        assert!(a.into_driver().is_err()&&b.into_driver().is_err());
        assert_eq!(step(&mut b,&mut a),Some(Code::CommitAck));
        assert_eq!(step(&mut a,&mut b),Some(Code::Confirm));
        assert_eq!(step(&mut b,&mut a),Some(Code::Confirmed));
        assert_eq!((a.stage(),b.stage()),(Stage::Active,Stage::Active));
        let mut left=a.into_driver().unwrap();let mut right=b.into_driver().unwrap();
        assert!(a.into_driver().is_err());
        let held=a.take_held().unwrap();assert_eq!(held.len(),1);
        let t=left.send_message(&held[0]).unwrap();let mut offset=0;
        while let Some((chunk,next))=left.outgoing_chunk(t,offset).unwrap(){
            right.receive_chunk(t.class(),&chunk).unwrap();offset=next;
        }
        let d=right.receive_message().unwrap().unwrap();assert_eq!(d.message(),&held[0]);
        let ack=right.accepted(d.token()).unwrap();left.receive_ack(t.class(),&ack).unwrap();
        assert!(left.replay_tickets(t.class()).is_empty());
        a.held_flushed(true).unwrap();assert!(matches!(a.submit(input()).unwrap(),Submit::V4(_)));
    }
    #[test]
    fn appflow_v4_activation_prelogin_mismatch_timeout_and_abort(){
        hbb_common::sodiumoxide::init().unwrap();
        let root=secretbox::gen_key();let session=fresh();let attempt=fresh();
        let mut b=offer(&root,&session,&attempt,1,1,true,true).unwrap().unwrap();
        assert!(Gate::begin(root.clone(),session,attempt,1,0,false,true,Some(&b),Counts{sent:0,applied:0}).unwrap().is_none());
        assert!(Gate::begin(root.clone(),session,attempt,1,0,true,true,None,Counts{sent:0,applied:0}).unwrap().is_none());
        let last=b.len()-1;b[last]^=1;
        assert!(Gate::begin(root,session,attempt,1,0,true,true,Some(&b),Counts{sent:0,applied:0}).unwrap().is_none());
        let (mut a,mut b)=endpoints();
        for _ in 0..HELD_COUNT{assert!(matches!(a.submit(input()).unwrap(),Submit::Held));}
        assert!(matches!(a.submit(input()).unwrap(),Submit::Backpressure(_)));
        a.timeout().unwrap();assert_eq!(a.stage(),Stage::Aborting);
        assert_eq!(step(&mut a,&mut b),Some(Code::Abort));
        assert_eq!(step(&mut b,&mut a),Some(Code::Abort));
        assert_eq!((a.stage(),b.stage()),(Stage::Legacy,Stage::Legacy));
        assert_eq!(a.take_held().unwrap().len(),HELD_COUNT);a.held_flushed(true).unwrap();
        assert!(a.into_driver().is_err());
        assert!(matches!(a.submit(input()).unwrap(),Submit::Legacy(_)));
    }
    #[test]
    fn appflow_v4_activation_fails_closed_after_commit_or_wrong_epoch(){
        let (mut a,mut b)=endpoints();
        b.legacy_applied().unwrap();b.legacy_applied().unwrap();
        let mut reached=false;
        for _ in 0..16{
            if step(&mut a,&mut b)==Some(Code::Commit){reached=true;break;}
            let _=step(&mut b,&mut a);
        }
        assert!(reached);
        assert!(a.timeout().is_err());assert_eq!(a.stage(),Stage::Failed);
        assert!(b.timeout().is_err());assert_eq!(b.stage(),Stage::Failed);
        let (mut a,mut b)=endpoints();
        let (_,wire)=a.next_control().unwrap().unwrap();a.sent(Code::Drain,true).unwrap();
        b.epoch=2;assert!(b.receive(&wire).is_err());
    }
}
