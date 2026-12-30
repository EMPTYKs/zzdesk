//! Isolated NAT topology: actual upstream ICE/STUN packets over virtual UDP
//! sockets, no public Internet, no router/firewall or installed-app changes.
use super::*;
use super::ice_util::vnet::router::Nic;
use super::ice_util::vnet::{nat::{NatType,EndpointDependencyType as E},net,router};
type Router=Arc<tokio::sync::Mutex<router::Router>>;

async fn attach_net(n:&Arc<net::Net>,r:&Router)->ResultType<()> {
    let nic=n.get_nic()?;
    r.lock().await.add_net(nic.clone()).await?;
    nic.lock().await.set_router(r.clone()).await?;
    Ok(())
}
async fn attach_router(lan:&Router,wan:&Router)->ResultType<()> {
    wan.lock().await.add_router(lan.clone()).await?;
    lan.lock().await.set_router(wan.clone()).await?;
    Ok(())
}
async fn new_lan(wan:&Router,local:&str,public:&str,nat:NatType)->ResultType<Arc<net::Net>> {
    let router=Arc::new(tokio::sync::Mutex::new(router::Router::new(router::RouterConfig{
        cidr:format!("{local}/24"),static_ips:vec![public.into()],nat_type:Some(nat),
        ..Default::default()
    })?));
    let net=Arc::new(net::Net::new(Some(net::NetConfig{static_ips:vec![local.into()],..Default::default()})));
    attach_net(&net,&router).await?;
    attach_router(&router,wan).await?;
    Ok(net)
}
fn nat(mapping:E,filtering:E)->NatType {
    NatType{mapping_behavior:mapping,filtering_behavior:filtering,..Default::default()}
}
async fn gather(agent:&AgentGuard)->ResultType<oneshot::Receiver<()>> {
    let (tx,rx)=oneshot::channel();
    let mut tx=Some(tx);
    agent.on_candidate(Box::new(move|c|{
        let done=if c.is_none(){tx.take()}else{None};
        Box::pin(async move{if let Some(t)=done{let _=t.send(());}})
    }));
    agent.gather_candidates()?;
    Ok(rx)
}
struct Tasks(Vec<tokio::task::JoinHandle<()>>);
impl Drop for Tasks {
    fn drop(&mut self){for t in &self.0 {t.abort();}}
}
async fn bind_stun(net:&Arc<net::Net>,ip:&str)->ResultType<tokio::task::JoinHandle<()>> {
    let addr:SocketAddr=format!("{ip}:3478").parse()?;
    let conn=net.bind(addr).await?;
    // RFC Binding success response on this virtual-only socket. No public
    // listener and no arbitrary forwarding, only exact request transaction.
    Ok(tokio::spawn(async move{
        let mut buf=[0u8;2048];
        while let Ok((n,from))=conn.recv_from(&mut buf).await {
            if n<20||buf[..2]!=[0,1]||buf[4..8]!=[0x21,0x12,0xa4,0x42]{continue;}
            let SocketAddr::V4(from)=from else{continue;};
            let mut reply=Vec::with_capacity(32);
            reply.extend([1,1,0,12]);
            reply.extend_from_slice(&buf[4..20]);
            reply.extend([0,0x20,0,8,0,1]);
            reply.extend((from.port()^0x2112).to_be_bytes());
            reply.extend(from.ip().octets().iter().zip([0x21,0x12,0xa4,0x42]).map(|(a,b)|*a^b));
            let _=conn.send_to(&reply,from.into()).await;
        }
    }))
}
#[derive(Debug)]
struct Observation {ok:bool,elapsed_ms:u128,local_srflx:usize,remote_srflx:usize,cleanup_ok:bool}
async fn run_case(nat_a:NatType,nat_b:NatType,sockets_a:usize,sockets_b:usize,progressive:bool)->ResultType<Observation>{
    let wan=Arc::new(tokio::sync::Mutex::new(router::Router::new(router::RouterConfig{
        cidr:"0.0.0.0/0".into(),..Default::default()
    })?));
    println!("NAT test constructing first LAN");
    let a_net=new_lan(&wan,"10.10.0.1","192.0.2.10",nat_a).await?;
    println!("NAT test constructing second LAN");
    let b_net=new_lan(&wan,"10.20.0.1","198.51.100.10",nat_b).await?;
    let server_ips=["203.0.113.1","203.0.113.2"];
    let mut servers=Vec::new();
    for ip in server_ips{
        let n=Arc::new(net::Net::new(Some(net::NetConfig{static_ips:vec![ip.into()],..Default::default()})));
        attach_net(&n,&wan).await?;servers.push(n);
    }
    println!("NAT test starting virtual routers");
    wan.lock().await.start().await?;
    println!("NAT test virtual routers started");
    let mut tasks=Tasks(Vec::new());
    for (n,ip) in servers.iter().zip(server_ips){tasks.0.push(bind_stun(n,ip).await?);}
    let config=|n:Arc<net::Net>,sockets:usize|->ResultType<AgentConfig>{
        let urls=(0..sockets).map(|i|ice::url::Url::parse_url(&format!("stun:{}:3478",server_ips[i%2])))
            .collect::<std::result::Result<Vec<_>,_>>()?;
        Ok(AgentConfig{
            urls,net:Some(n),network_types:vec![NetworkType::Udp4],
            candidate_types:vec![CandidateType::Host,CandidateType::ServerReflexive],
            multicast_dns_mode:MulticastDnsMode::Disabled,check_interval:Duration::from_millis(150),
            max_binding_requests:Some(62),..Default::default()
        })
    };
    println!("NAT test virtual STUN bound");
    let a=AgentGuard::new(Agent::new(config(a_net,sockets_a)?).await?);
    let b=AgentGuard::new(Agent::new(config(b_net,sockets_b)?).await?);
    println!("NAT test gathering real ICE candidates");
    let (ga,gb)=(gather(&a).await?,gather(&b).await?);
    let (ga,gb)=timeout(Duration::from_secs(5),async{tokio::join!(ga,gb)}).await?;
    ga?;gb?;
    println!("NAT test gathering complete");
    let mut ca=0;let mut cb=0;
    let mut pending_a=ProgressiveIce::default();
    let mut pending_b=ProgressiveIce::default();
    for c in a.get_local_candidates().await? {
        if c.candidate_type()==CandidateType::ServerReflexive {
            ca+=1;let r:Arc<dyn Candidate+Send+Sync>=Arc::new(unmarshal_candidate(&c.marshal())?);
            if progressive{pending_b.add(&b,r,Instant::now())?;}else{b.add_remote_candidate(&r)?;}
        }
    }
    for c in b.get_local_candidates().await? {
        if c.candidate_type()==CandidateType::ServerReflexive {
            cb+=1;let r:Arc<dyn Candidate+Send+Sync>=Arc::new(unmarshal_candidate(&c.marshal())?);
            if progressive{pending_a.add(&a,r,Instant::now())?;}else{a.add_remote_candidate(&r)?;}
        }
    }
    let ((au,ap),(bu,bp))=tokio::join!(a.get_local_user_credentials(),b.get_local_user_credentials());
    let (_at,ar)=mpsc::channel(1);let (_bt,br)=mpsc::channel(1);
    let start=Instant::now();
    println!("NAT test candidate counts {ca}/{cb}");
    let path=timeout(Duration::from_secs(9),async{
        let check=async{let (ac,bc)=tokio::try_join!(a.dial(ar,bu,bp),b.accept(br,au,ap))?;Ok::<_,hbb_common::anyhow::Error>((ac,bc))};
        tokio::pin!(check);
        if progressive {
            tokio::select!{
                result=&mut check=>return result,
                _=tokio::time::sleep(ProgressiveIce::HEAD_START)=>{
                    pending_a.expand(&a)?;pending_b.expand(&b)?;
                }
            }
        }
        check.await
    }).await;
    let elapsed_ms=start.elapsed().as_millis();
    let ok=if let Ok(Ok((ac,bc)))=path{
        let challenge=[0x51;128];let mut got=[0u8;128];
        ac.send(&challenge).await?;
        let n=timeout(Duration::from_secs(2),bc.recv(&mut got)).await??;
        n==challenge.len()&&got==challenge
    }else{false};
    println!("NAT test actual byte exchange={ok}; closing");
    let ca_closed=matches!(timeout(Duration::from_secs(2),a.finish()).await,Ok(Ok(())));
    let cb_closed=matches!(timeout(Duration::from_secs(2),b.finish()).await,Ok(Ok(())));
    drop(tasks);
    let router_closed=matches!(timeout(Duration::from_secs(2),async{wan.lock().await.stop().await}).await,Ok(Ok(())));
    let cleanup_ok=ca_closed&&cb_closed&&router_closed;
    Ok(Observation{ok,elapsed_ms,local_srflx:ca,remote_srflx:cb,cleanup_ok})
}
// The upstream virtual router's failed-pair cleanup may hang. Each
// topology has its own bounded runtime and records cleanup separately.
fn trial(a:NatType,b:NatType,count:usize,progressive:bool)->Observation{
    trial_asymmetric(a,b,count,count,progressive)
}
fn trial_asymmetric(a:NatType,b:NatType,count_a:usize,count_b:usize,progressive:bool)->Observation{
    let rt=tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let observed=rt.block_on(async{
        timeout(Duration::from_secs(25),run_case(a,b,count_a,count_b,progressive)).await.expect("isolated topology deadline").unwrap()
    });
    rt.shutdown_timeout(Duration::from_secs(1));
    observed
}
#[test]
#[ignore = "isolated NAT topology experiment; run explicitly and report cleanup"]
fn actual_ice_nat_mapping_filter_diversity_lab(){
    let restricted=nat(E::EndpointIndependent,E::EndpointAddrPortDependent);
    let open=nat(E::EndpointIndependent,E::EndpointIndependent);
    let symmetric=nat(E::EndpointAddrPortDependent,E::EndpointAddrPortDependent);
    for (name,a,b) in [("restricted-pair",restricted,restricted),("one-symmetric",symmetric,open),("both-symmetric",symmetric,symmetric)] {
        let old=trial(a,b,2,false);
        let wide=trial(a,b,6,false);
        println!("actual NAT {name} 2-socket={old:?} 6-socket={wide:?}");
        assert!(old.local_srflx>0&&old.remote_srflx>0&&wide.local_srflx>0&&wide.remote_srflx>0);
        assert!(old.elapsed_ms<10_000&&wide.elapsed_ms<10_000);
        if name=="restricted-pair"{assert!(old.ok||wide.ok,"reference restricted topology never worked");}
        if !old.cleanup_ok||!wide.cleanup_ok {
            println!("upstream virtual cleanup deadline observed; runtime isolated");
        }
        // Symmetric observations are measured, not asserted as success and
        // never converted to a false direct label on absent byte exchange.
    }
}

#[test]
#[ignore = "isolated matched NAT topology benchmark; run explicitly"]
fn actual_ice_nat_progressive_pair_checklist_lab(){
    let restricted=nat(E::EndpointIndependent,E::EndpointAddrPortDependent);
    let open=nat(E::EndpointIndependent,E::EndpointIndependent);
    let symmetric=nat(E::EndpointAddrPortDependent,E::EndpointAddrPortDependent);
    for (name,a,b) in [("restricted-pair",restricted,restricted),("one-symmetric",symmetric,open)] {
        for count in [4,6]{
            let mut reference=Vec::new();
            let mut staged=Vec::new();
            // Matched four or six mapped sockets, alternating full and
            // staged remote checklist. Real echo defines success.
            for progressive in [false,true,true,false]{
                let observed=trial(a,b,count,progressive);
                assert!(observed.local_srflx>0&&observed.remote_srflx>0);
                if progressive{staged.push(observed);}else{reference.push(observed);}
            }
            println!("matched progressive actual ICE {name} sockets={count}: all={reference:?} staged={staged:?}");
        }
    }
}

#[test]
#[ignore = "isolated mobile candidate diversity comparison; real virtual ICE packets"]
fn actual_ice_mobile_controller_diversity_lab(){
    let restricted=nat(E::EndpointIndependent,E::EndpointAddrPortDependent);
    let open=nat(E::EndpointIndependent,E::EndpointIndependent);
    let symmetric=nat(E::EndpointAddrPortDependent,E::EndpointAddrPortDependent);
    let count=4+extra_stun_indices(true,1,true,4,1).len();
    for (name,a,b) in [("one-symmetric",symmetric,open),("restricted",restricted,restricted),("strict-both",symmetric,symmetric)] {
        let baseline=trial_asymmetric(a,b,4,6,true);
        let candidate=trial_asymmetric(a,b,count,6,true);
        println!("mobile actual ICE {name} 4/6={baseline:?} new6/6={candidate:?}");
        assert_eq!(baseline.local_srflx,4);
        assert_eq!(candidate.local_srflx,6);
        assert_eq!(baseline.remote_srflx,6);
        assert_eq!(candidate.remote_srflx,6);
        assert!(baseline.elapsed_ms<10_000 && candidate.elapsed_ms<10_000);
        // Never treat candidate count or simulated NAT as a production success.
        // Both topologies must exchange data to be marked successful.
    }
}
