//! Independent initial ICE + QUIC candidate. The outer signaling adapter
//! has already validated server invitation, enrolled peer key, role/session
//! and signed sequence; this module never receives a raw signaling socket.
//! Mutual TLS authenticates both ephemeral certs signed by those peers; the
//! ordinary application KX/login must follow before this candidate is adopted.
use super::*;
use hbb_common::sha2::{Digest,Sha256};
use crate::rtc_signaling::InitialQuicSignal;
const LIMIT:usize=16;
const TLS_RESERVE:Duration=Duration::from_secs(3);

struct InitialHello {ufrag:String,pwd:String,cert:CertificateDer<'static>}
fn put(out:&mut Vec<u8>,value:&[u8])->ResultType<()>{
    let n=u16::try_from(value.len())?;out.extend(n.to_be_bytes());out.extend(value);Ok(())
}
fn hello(role:u8,u:&str,p:&str,cert:&CertificateDer<'static>)->ResultType<Vec<u8>>{
    if !matches!(role,1|2)||!(4..=128).contains(&u.len())||!(22..=256).contains(&p.len())
        ||!(32..=4096).contains(&cert.as_ref().len()){bail!("initial QUIC hello bounds");}
    let mut out=b"ZZQH".to_vec();out.push(role);
    put(&mut out,u.as_bytes())?;put(&mut out,p.as_bytes())?;put(&mut out,cert.as_ref())?;
    Ok(out)
}
fn part<'a>(rest:&mut &'a [u8],min:usize,max:usize)->ResultType<&'a [u8]>{
    let len=u16::from_be_bytes(rest.get(..2).ok_or_else(||anyhow!("initial hello length"))?.try_into()?) as usize;
    if !(min..=max).contains(&len){bail!("initial hello field bounds");}
    let v=rest.get(2..2+len).ok_or_else(||anyhow!("initial hello truncated"))?;
    *rest=&rest[2+len..];Ok(v)
}
fn decode_hello(wire:&[u8],role:u8)->ResultType<InitialHello>{
    if wire.get(..4)!=Some(b"ZZQH")||wire.get(4)!=Some(&role){bail!("initial QUIC hello role");}
    let mut rest=&wire[5..];
    let u=part(&mut rest,4,128)?;
    let p=part(&mut rest,22,256)?;
    let cert=part(&mut rest,32,4096)?;
    if !rest.is_empty()||!u.iter().chain(p).all(|c|c.is_ascii_alphanumeric()||b"+/-_".contains(c)){
        bail!("invalid initial ICE credentials");
    }
    Ok(InitialHello{ufrag:std::str::from_utf8(u)?.to_owned(),pwd:std::str::from_utf8(p)?.to_owned(),cert:CertificateDer::from(cert.to_vec())})
}
fn initial_address(addr:SocketAddr,fixture:bool)->ResultType<()>{
    if addr.port()<1024{bail!("initial QUIC privileged port refused");}
    if fixture{if !addr.ip().is_loopback(){bail!("fixture candidate not loopback");}}
    else{public_ice_address(addr)?;}
    Ok(())
}
fn gather(agent:&AgentGuard,fixture:bool)->ResultType<mpsc::Receiver<Vec<u8>>>{
    let (tx,rx)=mpsc::channel(LIMIT+1);
    let mut count=0usize;
    let mut v6=0usize;
    agent.on_candidate(Box::new(move|c|{
        let data=match c{
            Some(c) if count<LIMIT&&matches!(c.candidate_type(),CandidateType::ServerReflexive|CandidateType::Host|CandidateType::PeerReflexive)
                && initial_address(c.addr(),fixture).is_ok()=>{
                let value=c.marshal();if value.len()>512{return Box::pin(async{});}
                count+=1;
                v6+=usize::from(c.addr().is_ipv6());
                let mut body=b"ZZQC".to_vec();body.extend(value.as_bytes());body
            }
            Some(_)=>return Box::pin(async{}),
            None=>{
                hbb_common::throttled_log!(Duration::from_secs(2), info,
                    "ZZLink initial QUIC: local public candidates v4={} v6={}",count-v6,v6);
                b"ZZQE".to_vec()
            },
        };
        let tx=tx.clone();
        Box::pin(async move {let _=tx.try_send(data);})
    }));
    agent.gather_candidates()?;Ok(rx)
}
fn decode_candidate(body:&[u8],fixture:bool)->ResultType<Arc<dyn Candidate+Send+Sync>>{
    if !body.starts_with(b"ZZQC")||body.len()>516{bail!("initial QUIC candidate bounds");}
    let c=unmarshal_candidate(std::str::from_utf8(&body[4..])?)?;
    if !matches!(c.candidate_type(),CandidateType::Host|CandidateType::ServerReflexive|CandidateType::PeerReflexive){bail!("initial QUIC relay candidate refused");}
    initial_address(c.addr(),fixture)?;
    Ok(Arc::new(c))
}
pub(crate) async fn negotiate_initial_ice(
    signal:&mut InitialQuicSignal<'_>,controller:bool,window:Duration,fixture:bool,
)->ResultType<(Stream,SocketAddr)>{
    // Both sides receive the same signed window. Local monotonic time bounds
    // this attempt independently of remote clock or signaling jitter.
    let deadline=Instant::now()+window;
    if !ice_scope()&&!fixture{bail!("initial ICE unsupported platform");}
    let session=signal.session_id()?;
    let _permit=try_initial_permit(&QUIC_ATTEMPTS,&INITIAL_RESERVE)
        .map_err(|_|anyhow!("initial ICE attempt budget"))?;
    let mut h=Sha256::new();h.update(b"ZZLink/InitialICE/v1/attempt\0");h.update(session);
    let attempt:Id=h.finalize().into();
    let role=if controller{1}else{2};
    let network=NetworkPin::capture(fixture).await?;
    // Controlled allocates no candidate before the possession-proven signed
    // offer is received. Controller prewarms only after signed invitation.
    let mut offer=if controller{Vec::new()}else{tokio::select!{
        _=network.wait_changed()=>return Err(NetworkChanged.into()),
        offer=signal.receive_hello(true)=>offer?,
    }};
    if !controller{decode_hello(&offer,1)?;}
    let (_,_,check_window)=check_plan(attempt,role,false);
    let agent=if fixture{
        #[cfg(test)] {
            // The late-nomination fixture uses the same proven public
            // check cadence and per-pair budget, but loopback host only.
            let (interval,checks,_)=check_plan(attempt,role,false);
            AgentGuard::new(Agent::new(AgentConfig{
                include_loopback:true,
                ip_filter:Arc::new(Some(Box::new(|ip|ip.is_loopback()&&ip.is_ipv4()))),
                network_types:vec![NetworkType::Udp4],
                candidate_types:vec![CandidateType::Host],
                multicast_dns_mode:MulticastDnsMode::Disabled,
                check_interval:interval,max_binding_requests:Some(checks),
                ..Default::default()
            }).await?)
        }
        #[cfg(not(test))] {bail!("initial fixture unavailable in production");}
    }else{tokio::select!{
        _=network.wait_changed()=>return Err(NetworkChanged.into()),
        agent=public_agent(attempt,role,false,&network)=>agent?,
    }};
    let identity=Identity::new()?;
    let (u,p)=agent.get_local_user_credentials().await;
    let local_hello=hello(role,&u,&p,&identity.cert)?;
    let mut rx=gather(&agent,fixture)?;
    let mut answer=Vec::new();
    if controller {
        offer=local_hello.clone();
        signal.send_hello(true,local_hello).await?;
        answer=tokio::select!{
            _=network.wait_changed()=>return Err(NetworkChanged.into()),
            answer=signal.receive_hello(false)=>answer?,
        };
    }else{
        answer=local_hello.clone();
        signal.send_hello(false,local_hello).await?;
    }
    let remote=if controller{decode_hello(&answer,2)?}else{decode_hello(&offer,1)?};
    let mut h=Sha256::new();h.update(b"ZZLink/InitialICE/v1/signed-transcript\0");
    h.update(session);
    for v in [&offer,&answer]{h.update((v.len() as u32).to_be_bytes());h.update(v);}
    let digest:Id=h.finalize().into();
    let conn={
    let (_cancel,rx_cancel)=mpsc::channel(1);
    let check=async{
        let conn:Arc<dyn Conn+Send+Sync>=if controller{
            agent.dial(rx_cancel,remote.ufrag.clone(),remote.pwd.clone()).await?
        }else{agent.accept(rx_cancel,remote.ufrag.clone(),remote.pwd.clone()).await?};
        Ok::<_,hbb_common::anyhow::Error>(conn)
    };
    tokio::pin!(check);
    let mut selected:Option<Arc<dyn Conn+Send+Sync>>=None;
    let mut remote_ready=false;
    let mut local_end=false;let mut remote_end=false;let mut count=0usize;
    let mut local_count=0usize;
    let mut progressive=ProgressiveIce::default();
    // ICE checking never consumes the TLS reserve. A silent peer cannot
    // keep the select alive indefinitely; signed writes are bounded too.
    let started=Instant::now();
    let check_deadline=deadline.checked_sub(TLS_RESERVE)
        .ok_or_else(||anyhow!("initial QUIC negotiation budget"))?.min(started+check_window);
    while selected.is_none()||!remote_ready{
        if controller&&local_end&&remote_end&&local_count==0&&count==0&&selected.is_none(){
            bail!("initial ICE completed without candidates");
        }
        if Instant::now()>=check_deadline{bail!("initial QUIC candidate deadline");}
        let expand_at=progressive.deadline();let wake_at=expand_at.unwrap_or_else(||Instant::now()+Duration::from_secs(60));
        tokio::select!{
            biased;
            _=network.wait_changed()=>return Err(NetworkChanged.into()),
            _=tokio::time::sleep_until(check_deadline)=>bail!("initial QUIC candidate deadline"),
            result=&mut check,if selected.is_none()=>{
                selected=Some(result?);
                hbb_common::log::info!("ZZLink initial QUIC: selected pair role={} check_ms={}",role,started.elapsed().as_millis());
                tokio::time::timeout_at(check_deadline,signal.send_candidate(b"ZZQR".to_vec())).await??;
            }
            _=tokio::time::sleep_until(wake_at),if expand_at.is_some()&&selected.is_none()=>{progressive.expand(&agent)?;}
            data=rx.recv(),if !local_end=>{
                let data=data.ok_or_else(||anyhow!("initial local candidate queue closed"))?;
                local_end=data==b"ZZQE";
                if !local_end{local_count+=1;}
                tokio::time::timeout_at(check_deadline,signal.send_candidate(data)).await??;
            }
            frame=signal.receive_candidate()=>{
                let frame=frame?;
                if frame==b"ZZQR"{
                    if remote_ready{bail!("duplicate initial ICE ready");}
                    remote_ready=true;
                }else if frame==b"ZZQE"{
                    if remote_end{bail!("duplicate initial ICE end");}
                    remote_end=true;
                }else{
                    if remote_end||count>=LIMIT{bail!("initial ICE candidate budget");}
                    count+=1;let c=decode_candidate(&frame,fixture)?;
                    if selected.is_none(){progressive.add(&agent,c,Instant::now())?;}
                }
            }
        }
    }
    selected.ok_or_else(||anyhow!("initial no selected pair"))?
    };
    let addr=conn.remote_addr().ok_or_else(||anyhow!("initial nominated endpoint missing"))?;
    initial_address(addr,fixture)?;
    // Older peers select owner/2. Extra streams stay unused until application KX.
    let monitor=network.clone();
    let tls_started=Instant::now();
    let tls_deadline=deadline.min(tls_started+TLS_RESERVE);
    let candidate=tokio::select!{
        _=monitor.wait_changed()=>return Err(NetworkChanged.into()),
        result=tokio::time::timeout_at(tls_deadline,finish_ice_lane_mode(
            agent,conn,identity,remote.cert,session,attempt,digest,controller,fixture,network,true))=>result??,
    };
    hbb_common::log::info!("ZZLink initial QUIC: mutual TLS role={} elapsed_ms={}",role,tls_started.elapsed().as_millis());
    let (mut stream,_transcript)=candidate.parts();
    // TLS remains mutual/pinned. Start ordinary app KX with no pre-existing
    // app cipher so a legacy insecure fallback can never fake KX success.
    if let Stream::Tcp(inner)=&mut stream{inner.2=None;}else{bail!("invalid initial QUIC framing");}
    Ok((stream,addr))
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn initial_quic_address_scope_and_privileged_port_are_strict(){
        for addr in ["192.0.0.9:32000","192.88.99.1:32000","100.64.0.1:32000","[2001::1]:32000","[2001:1ff::1]:32000","[2001:db8::1]:32000","[2002::1]:32000","[3fff::1]:32000","[2606:4700::1111]:53"]{
            assert!(initial_address(addr.parse().unwrap(),false).is_err());
        }
        assert!(initial_address("[2606:4700::1111]:32000".parse().unwrap(),false).is_ok());
        assert!(initial_address("127.0.0.1:53".parse().unwrap(),true).is_err());
    }
    #[test]
    fn distinct_initial_hello_bounds_and_role(){
        let cert=CertificateDer::from(vec![0x30;64]);
        let mut body=hello(1,"abcd","abcdefghijklmnopqrstuv",&cert).unwrap();
        assert!(decode_hello(&body,1).is_ok());assert!(decode_hello(&body,2).is_err());
        body.push(0);assert!(decode_hello(&body,1).is_err());
        assert!(decode_candidate(b"ZZQC1 1 udp 100 10.0.0.1 5000 typ host",false).is_err());
    }
}
