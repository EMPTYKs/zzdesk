//! Initial independent QUIC race over existing possession-proven WSS
//! rendezvous. No SDP, DTLS or WebRTC transport required. Separate channel
//! and signed purpose keep old RTC listener and old peers unchanged.
use super::*;

const REQUESTED_MS:u64=15_000;
const INITIAL_KX_MS:u64=3_000;
const SIGNAL_CLOSE_MS:u64=500;
const HELLO_LIMIT:usize=5+2+128+2+256+2+4096;
const CANDIDATE_LIMIT:usize=516;
const MAX_QUIC_SIGNALS:u32=18;
pub(crate) fn initial_quic_available()->bool{
    crate::zzlink::quic_candidate::controller_enabled()
        && crate::zzlink::quic_candidate::initial_ice_supported()
}
fn host_enabled()->bool{
    #[cfg(target_os="ios")] {false}
    #[cfg(not(target_os="ios"))] {
        crate::zzlink::quic_candidate::initial_ice_supported()
            && crate::zzlink::quic_candidate::host_enabled()
            && !config::is_outgoing_only()
            && !config::option2bool("stop-service",&Config::get_option("stop-service"))
            && !config::is_disable_tcp_listen()
            && !has_fixed_address_policy(&Config::get_options())
    }
}
async fn channel(host:&str,key:&str,role:u32)->ResultType<Channel>{
    if Config::is_proxy(){bail!("initial QUIC unavailable with explicit proxy");}
    let ep=endpoint(host).ok_or_else(||anyhow!("no valid signed initial signaling endpoint"))?;
    let root=crate::get_rs_pk(key).ok_or_else(||anyhow!("initial QUIC requires pinned server key"))?;
    let (own,pk,sk)=keys()?;
    // No silent legacy fallback for this purpose; old server simply makes
    // this candidate unavailable, without affecting the existing race.
    Channel::connect_identity_with_cap(&ep,root,own,pk,sk,role,CAP_DURATION|CAP_INITIAL_QUIC).await
}
fn open(ch:&mut Channel,target:String,nonce:Bytes)->ResultType<RtcControl>{
    if ch.role!=CONTROLLER||ch.capabilities&(CAP_DURATION|CAP_INITIAL_QUIC)!=(CAP_DURATION|CAP_INITIAL_QUIC){
        bail!("initial QUIC capability unavailable");
    }
    ch.requested_open_ms=REQUESTED_MS;
    let mut frame=ch.control(OPEN,target,nonce)?;
    let mut payload=b"ZZQI".to_vec();payload.extend((REQUESTED_MS as u32).to_be_bytes());
    frame.payload=payload.into();sign_frame(&mut frame,&ch.sk);
    Ok(frame)
}
fn invite(ch:&Channel,m:&RtcControl,target:Option<&str>,nonce:Option<&Bytes>)->ResultType<Session>{
    Session::invite_for_purpose(ch,m,target,nonce,None,true)
}
/// Borrowed authenticated signed message channel. Initial ICE module only
/// sees this purpose-bound adapter, never the raw WSS socket or device keys.
pub(crate) struct InitialQuicSignal<'a>{
    ch:&'a mut Channel,s:&'a mut Session,
    #[cfg(test)]
    timings:Option<FixtureTimings>,
}
#[cfg(test)]
#[derive(Clone,Copy)]
struct FixtureTimings{
    hello_delay:Duration,
    release_at:tokio::time::Instant,
}
impl<'a> InitialQuicSignal<'a>{
    fn new(ch:&'a mut Channel,s:&'a mut Session)->Self{Self{ch,s,#[cfg(test)] timings:None}}
}
impl InitialQuicSignal<'_>{
    pub(crate) fn session_id(&self)->ResultType<[u8;32]>{Ok(self.s.id.as_ref().try_into()?)}
    pub(crate) async fn send_hello(&mut self,controller:bool,body:Vec<u8>)->ResultType<()>{
        if body.len()>HELLO_LIMIT||body.get(..4)!=Some(b"ZZQH"){bail!("invalid initial hello shape");}
        #[cfg(test)]
        if let Some(t)=self.timings{tokio::time::sleep(t.hello_delay).await;}
        signal_send(self.ch,self.s,if controller{OFFER}else{ANSWER},body.into()).await
    }
    pub(crate) async fn receive_hello(&mut self,expect_controller:bool)->ResultType<Vec<u8>>{
        let msg=next_session(self.ch,self.s).await?;
        if msg.kind!=if expect_controller{OFFER}else{ANSWER}
            ||msg.payload.len()>HELLO_LIMIT||msg.payload.get(..4)!=Some(b"ZZQH"){bail!("unexpected signed initial QUIC hello");}
        Ok(msg.payload.to_vec())
    }
    pub(crate) async fn send_candidate(&mut self,body:Vec<u8>)->ResultType<()>{
        if body.len()>CANDIDATE_LIMIT||!(body.starts_with(b"ZZQC")||body==b"ZZQE"||body==b"ZZQR"){
            bail!("invalid initial QUIC candidate shape");
        }
        #[cfg(test)]
        if let Some(t)=self.timings{
            if body.starts_with(b"ZZQC"){tokio::time::sleep_until(t.release_at).await;}
        }
        signal_send(self.ch,self.s,ICE,body.into()).await
    }
    pub(crate) async fn receive_candidate(&mut self)->ResultType<Vec<u8>>{
        let msg=next_session(self.ch,self.s).await?;
        if msg.kind!=ICE||msg.payload.len()>CANDIDATE_LIMIT||self.s.received_candidates>MAX_QUIC_SIGNALS{
            bail!("unexpected signed initial QUIC candidate");
        }
        Ok(msg.payload.to_vec())
    }
}
/// True independent candidate must not delay the original path at all.
/// A successful existing relay/direct remains immediately usable. Only if
/// existing path fails may a still-running bounded new attempt complete.
pub(crate) async fn race_initial_quic<T>(
    existing:impl std::future::Future<Output=ResultType<T>>,
    quic:impl std::future::Future<Output=ResultType<T>>,
)->ResultType<T>{
    tokio::pin!(existing);tokio::pin!(quic);
    tokio::select!{
        biased;
        result=&mut existing=>match result{Ok(v)=>Ok(v),Err(e)=>quic.await.map_err(|_|e)},
        result=&mut quic=>match result{Ok(v)=>Ok(v),Err(_)=>existing.await},
    }
}
pub(crate) async fn connect_initial_quic(host:&str,key:&str,target:&str)
    ->ResultType<(Stream,Option<Vec<u8>>,Option<crate::zzlink::virtual_stream::BridgeHandle>)>{
    if !initial_quic_available(){bail!("initial QUIC disabled");}
    timeout(Duration::from_millis(REQUESTED_MS+HANDSHAKE_MS*2+SIGNAL_CLOSE_MS+INITIAL_KX_MS),async{
        let mut ch=timeout(Duration::from_millis(HANDSHAKE_MS),channel(host,key,CONTROLLER)).await??;
        let nonce=nonce();let frame=open(&mut ch,target.to_owned(),nonce.clone())?;
        let m=timeout(Duration::from_millis(HANDSHAKE_MS),async{ch.send(frame).await?;ch.recv().await}).await??;
        let mut s=invite(&ch,&m,Some(target),Some(&nonce))?;
        let duration=Duration::from_millis(s.attempt_ms);
        let (mut stream,addr)=timeout(duration,
            crate::zzlink::quic_candidate::negotiate_initial_ice(&mut InitialQuicSignal::new(&mut ch,&mut s),true,duration,false)).await??;
        let expected=s.other_pk.0.to_vec();
        let _=timeout(Duration::from_millis(SIGNAL_CLOSE_MS),signal_send(&mut ch,&mut s,CLOSE,Bytes::new())).await;
        if !initial_quic_available(){bail!("initial QUIC option changed");}
        // Ordinary peer KX/login is still mandatory. The QUIC TLS channel is
        // already mutual and pinned; the initial byte layer starts with no
        // application cipher, so fallback cannot masquerade as app KX success.
        let (pk,prepared)=timeout(Duration::from_millis(INITIAL_KX_MS),
            crate::client::Client::secure_connection_zzlink(target,s.signed_id_pk,key,&mut stream,true)).await??;
        if !stream.is_secured()||pk.as_ref()!=Some(&expected){bail!("initial QUIC application peer KX failed");}
        log::info!("ZZLink initial QUIC: authenticated peer KX established");
        if let Some(prepared)=prepared{
            let (stream,bridge)=crate::zzlink::virtual_stream::wrap_initial(stream,prepared,true,addr.is_ipv6())?;
            return Ok((stream,pk,Some(bridge)));
        }
        Ok((stream,pk,None))
    }).await?
}
#[cfg(not(target_os="ios"))]
async fn listen_once(server:crate::server::ServerPtr,host:&str,key:&str)->ResultType<()>{
    let mut ch=timeout(Duration::from_millis(HANDSHAKE_MS),channel(host,key,CONTROLLED)).await??;
    log::info!("ZZLink initial QUIC: independent authenticated signaling listener ready");
    let mut keep=tokio::time::interval(Duration::from_secs(15));
    keep.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop{
        if !host_enabled()||Config::get_rendezvous_server()!=host{bail!("initial QUIC listener policy changed");}
        tokio::select!{
            biased;
            _=keep.tick()=>{
                if ch.pending_ping.is_some(){bail!("initial QUIC heartbeat expired");}
                let ping=ch.control(PING,String::new(),Bytes::new())?;ch.send(ping.clone()).await?;ch.pending_ping=Some(ping);
            }
            incoming=ch.recv()=>{
                let m=incoming?;
                if m.kind==PING{ch.accept_ping(&m)?;continue;}
                if m.kind!=INVITE{continue;}
                let Ok(mut s)=invite(&ch,&m,None,None)else{continue;};
                let duration=Duration::from_millis(s.attempt_ms);
                let outcome=timeout(duration,crate::zzlink::quic_candidate::negotiate_initial_ice(
                    &mut InitialQuicSignal::new(&mut ch,&mut s),false,duration,false)).await;
                keep.reset();
                match outcome{
                    Ok(Ok((stream,addr)))=>{
                        // Close only signaling; underlying TLS remains owned
                        // by this verified Stream. The peer may already close
                        // simultaneously; server retired ledger handles it.
                        let _=timeout(Duration::from_millis(SIGNAL_CLOSE_MS),signal_send(&mut ch,&mut s,CLOSE,Bytes::new())).await;
                        if !host_enabled()||!valid_candidate_addr(addr){continue;}
                        let server=server.clone();let peer=s.other.clone();
                        tokio::spawn(async move{
                            let _=crate::server::create_tcp_connection(server,stream,addr,true,
                                crate::server::ConnectionMeta{rtc_peer_id:Some(peer),initial_quic:true,..Default::default()}).await;
                        });
                    }
                    Ok(Err(error)) if error.is::<SessionRetired>()=>{},
                    _=>{let _=timeout(Duration::from_millis(SIGNAL_CLOSE_MS),signal_send(&mut ch,&mut s,CLOSE,Bytes::new())).await;},
                }
            }
        }
    }
}
#[cfg(not(target_os="ios"))]
pub(crate) async fn initial_quic_listener(server:crate::server::ServerPtr){
    let mut restart=crate::rendezvous_mediator::rtc_restart_receiver();
    let mut delay=5u64;let mut previous=String::new();
    loop{
        let host=Config::get_rendezvous_server();
        if !host_enabled(){previous.clear();delay=5;let _=until_rtc_restart(&mut restart,tokio::time::sleep(Duration::from_secs(2))).await;continue;}
        if previous!=host{previous=host.clone();delay=5;}
        let start=Instant::now();
        let outcome=until_rtc_restart(&mut restart,async{let key=crate::get_key(true).await;listen_once(server.clone(),&host,&key).await}).await;
        if outcome.is_none(){delay=5;continue;}
        if start.elapsed()>Duration::from_secs(20){delay=5;}
        // Unsupported/old server is bounded and does not replace the original listener.
        let end=Instant::now()+Duration::from_secs(delay);
        while Instant::now()<end&&host_enabled()&&Config::get_rendezvous_server()==host{
            let remaining=end.saturating_duration_since(Instant::now()).min(Duration::from_secs(1));
            if until_rtc_restart(&mut restart,tokio::time::sleep(remaining)).await.is_none(){break;}
        }
        delay=(delay*2).min(60);
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    async fn signed_initial_quic_trial(window_ms:u64,late:bool)->ResultType<()> {
        use hbb_common::{tcp::FramedStream, tokio::net::{TcpListener,TcpStream}};
        use base::message_proto::{Message as AppMessage,TestDelay};
        hbb_common::sodiumoxide::init().unwrap();
        let (root,root_sk)=sign::gen_keypair();
        let (cp,cs)=sign::gen_keypair();let (tp,ts)=sign::gen_keypair();
        let raw_root=hbb_common::base64::encode(root.0);
        let listener=TcpListener::bind("127.0.0.1:0").await?;
        let (a,b)=tokio::join!(TcpStream::connect(listener.local_addr()?),listener.accept());
        let a=a?;let b=b?.0;let al=a.local_addr()?;let bl=b.local_addr()?;
        let ac=nonce();let bc=nonce();let open_nonce=nonce();let session=nonce();
        let mut ctrl=Channel{stream:Stream::Tcp(FramedStream::from(a,al)),root,own_id:"initialqa-controller".into(),role:CONTROLLER,channel:ac.clone(),sk:cs,
            ctl_seq:0,pending_ping:None,capabilities:CAP|CAP_DURATION|CAP_INITIAL_QUIC,requested_open_ms:window_ms};
        let mut host=Channel{stream:Stream::Tcp(FramedStream::from(b,bl)),root,own_id:"initialqa-controlled".into(),role:CONTROLLED,channel:bc.clone(),sk:ts.clone(),
            ctl_seq:0,pending_ping:None,capabilities:CAP|CAP_DURATION|CAP_INITIAL_QUIC,requested_open_ms:window_ms};
        let make_invite=|role,channel:Bytes,other_channel:Bytes,other_id:&str,other_pk:sign::PublicKey|->ResultType<RtcControl>{
            let id_pk=hbb_common::rendezvous_proto::IdPk{id:other_id.into(),pk:other_pk.0.to_vec().into(),..Default::default()}.write_to_bytes()?;
            let mut m=RtcControl{version:VERSION,kind:INVITE,peer_id:ctrl.own_id.clone(),target_id:host.own_id.clone(),
                nonce:open_nonce.clone(),channel,other_channel,session:session.clone(),role,
                payload:[b"ZZQI".as_slice(),&(window_ms as u32).to_be_bytes()].concat().into(),peer_pk:other_pk.0.to_vec().into(),
                signed_id_pk:sign::sign(&id_pk,&root_sk).into(),..Default::default()};
            sign_frame(&mut m,&root_sk);Ok(m)
        };
        let ai=make_invite(CONTROLLER,ac.clone(),bc.clone(),&host.own_id,tp)?;
        let bi=make_invite(CONTROLLED,bc,ac,&ctrl.own_id,cp)?;
        assert!(Session::invite(&ctrl,&ai,Some(&host.own_id),Some(&open_nonce)).is_err());
        let mut wrong=ai.clone();wrong.payload=[b"ZZQI".as_slice(),&((window_ms+1) as u32).to_be_bytes()].concat().into();sign_frame(&mut wrong,&root_sk);
        assert!(invite(&ctrl,&wrong,Some(&host.own_id),Some(&open_nonce)).is_err());
        let mut c=invite(&ctrl,&ai,Some(&host.own_id),Some(&open_nonce))?;
        let mut t=invite(&host,&bi,None,None)?;
        assert_eq!(c.attempt_ms,window_ms);assert_eq!(t.attempt_ms,window_ms);
        let duration=Duration::from_millis(window_ms);
        let started=tokio::time::Instant::now();
        let release_at=started+Duration::from_millis(10_300);
        let (left,right)=timeout(duration,async{
            let mut cs=InitialQuicSignal::new(&mut ctrl,&mut c);
            let mut ts=InitialQuicSignal::new(&mut host,&mut t);
            if late{
                let timing=FixtureTimings{hello_delay:Duration::from_millis(1_200),release_at};
                cs.timings=Some(timing);ts.timings=Some(timing);
            }
            tokio::try_join!(
                crate::zzlink::quic_candidate::negotiate_initial_ice(&mut cs,true,duration,true),
                crate::zzlink::quic_candidate::negotiate_initial_ice(&mut ts,false,duration,true)
            )
        }).await??;
        let tls_ready=started.elapsed();
        if late{assert!(tls_ready>=Duration::from_millis(10_300)&&tls_ready<duration);}
        let (mut left,la)=left;let (mut right,ra)=right;
        assert!(la.ip().is_loopback()&&ra.ip().is_loopback());
        assert!(!left.is_secured()&&!right.is_secured());
        let (client,server)=timeout(Duration::from_millis(INITIAL_KX_MS),async{tokio::join!(
            crate::client::Client::secure_connection_zzlink(&host.own_id,c.signed_id_pk.clone(),&raw_root,&mut left,true),
            crate::server::identity_handshake_zzlink(&mut right,true,host.own_id.clone(),ts.0.to_vec(),tp.0.to_vec(),!late)
        )}).await?;
        let (pk,ctrl_plan)=client?;
        assert_eq!(pk,Some(tp.0.to_vec()));
        let host_plan=server?;
        let _handles=if late{
            assert!(ctrl_plan.is_none()&&host_plan.is_none());None
        }else{
            let (a,ctrl)=crate::zzlink::virtual_stream::wrap_initial(left,ctrl_plan.unwrap(),true,false)?;
            let (b,host)=crate::zzlink::virtual_stream::wrap_initial(right,host_plan.unwrap(),false,false)?;
            left=a;right=b;Some((ctrl,host))
        };
        assert!(left.is_secured()&&right.is_secured());
        println!("signed initial QUIC fixture window_ms={window_ms} late={late} tls_ready_ms={} application_kx_ready_ms={}",tls_ready.as_millis(),started.elapsed().as_millis());
        let mut msg=AppMessage::new();msg.set_test_delay(TestDelay{time:789,..Default::default()});
        left.send(&msg).await?;
        let bytes=timeout(Duration::from_secs(2),right.next()).await?.ok_or_else(||anyhow!("initial peer closed"))??;
        assert_eq!(AppMessage::parse_from_bytes(&bytes)?.test_delay().time,789);
        msg.set_test_delay(TestDelay{time:987,..Default::default()});right.send(&msg).await?;
        let bytes=timeout(Duration::from_secs(2),left.next()).await?.ok_or_else(||anyhow!("initial peer closed"))??;
        assert_eq!(AppMessage::parse_from_bytes(&bytes)?.test_delay().time,987);
        Ok(())
    }
    #[tokio::test]
    async fn signed_initial_quic_fixture_real_ice_mutual_tls_and_application_kx()->ResultType<()>{signed_initial_quic_trial(REQUESTED_MS,false).await}

    #[tokio::test]
    async fn signed_initial_quic_late_nomination_uses_reserved_tls_budget()->ResultType<()>{
        // Identical signed message delays and actual ICE/QUIC code; no WAN
        // simulation. Withhold both candidates until 10.3s, so a 10s budget
        // cannot nominate. The 15s window must carry real app traffic.
        let start=tokio::time::Instant::now();
        let baseline=signed_initial_quic_trial(10_000,true).await;
        let elapsed=start.elapsed();
        assert!(baseline.is_err(),"10s window unexpectedly admitted late pair");
        assert!(elapsed>=Duration::from_secs(6)&&elapsed<Duration::from_secs(11),"baseline failed outside deadline: {elapsed:?}");
        let error=baseline.unwrap_err();
        assert!(error.is::<tokio::time::error::Elapsed>()||error.to_string().contains("candidate deadline"),"baseline failed for unrelated reason: {error}");
        println!("signed initial QUIC fixture window_ms=10000 deadline_ms={}",elapsed.as_millis());
        signed_initial_quic_trial(REQUESTED_MS,true).await
    }

    #[tokio::test]
    async fn initial_candidate_never_delays_existing_route_or_blocks_on_failure(){
        let before=Instant::now();
        let existing=async{Ok::<_,hbb_common::anyhow::Error>("relay")};
        let slow=async{tokio::time::sleep(Duration::from_secs(3)).await;Ok("QUIC")};
        assert_eq!(race_initial_quic(existing,slow).await.unwrap(),"relay");
        assert!(before.elapsed()<Duration::from_millis(100));
        let unavailable=async{Err(anyhow!("unsupported"))};
        let direct=async{Ok::<_,hbb_common::anyhow::Error>("WebRTC")};
        assert_eq!(race_initial_quic(direct,unavailable).await.unwrap(),"WebRTC");
        let old=async{tokio::time::sleep(Duration::from_secs(3)).await;Ok::<_,hbb_common::anyhow::Error>("TCP")};
        assert_eq!(race_initial_quic(old,async{Ok("QUIC")}).await.unwrap(),"QUIC");
    }
}

#[cfg(test)]
#[path="rtc_initial_quic_integration.rs"]
mod integration;
