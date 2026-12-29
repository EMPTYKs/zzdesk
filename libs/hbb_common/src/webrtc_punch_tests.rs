use super::*;
use webrtc::ice::network_type::NetworkType;
use webrtc::util::vnet::{
    chunk::Chunk,
    net::{Net, NetConfig},
    router::{Nic, Router, RouterConfig},
};

#[test]
fn signed_punch_budget_respects_deadline_and_existing_packet_cap() {
    for ms in [0, 1000, 2500, 10_000, 20_000, 30_000, 60_000, u64::MAX] {
        let (interval, count) = WebRTCStream::signed_ice_check_plan(ms);
        assert!((150..=200).contains(&(interval.as_millis() as u64)));
        assert!((7..=74).contains(&count));
        if (1000..=10_000).contains(&ms) {
            assert!(interval.as_millis() * u128::from(count) >= u128::from(ms));
        }
    }
}

#[test]
fn coordinated_roles_spread_phase_within_original_bounds(){
    for seed in 0..=255u8{
        for window in [1000,2500,10_000,20_000,60_000]{
            let a=WebRTCStream::coordinated_ice_check_plan(window,&[seed,seed],true);
            let b=WebRTCStream::coordinated_ice_check_plan(window,&[seed,seed],false);
            for (interval,n) in [a,b]{
                assert!((7..=74).contains(&n));
                if window<=10_000{
                    assert!((140..=160).contains(&interval.as_millis()));
                    assert!(interval.as_millis()*u128::from(n)>=u128::from(window));
                }else{
                    assert_eq!((interval,n),WebRTCStream::signed_ice_check_plan(window));
                }
            }
            if window<=10_000{assert_ne!(a.0,b.0);}
        }
    }
    // Deterministic periodic availability fixture: an aligned 150ms train
    // can miss the same narrow window forever. A drifting schedule samples it.
    let hit=|interval:u128,n:u16,phase:u128|{
        (0..n).any(|i|(interval*u128::from(i)+phase)%150<15)
    };
    let (old,n)=WebRTCStream::signed_ice_check_plan(10_000);
    let baseline=(0..150).filter(|phase|hit(old.as_millis(),n,*phase)).count();
    let (a,an)=WebRTCStream::coordinated_ice_check_plan(10_000,&[48,19],true);
    let (b,bn)=WebRTCStream::coordinated_ice_check_plan(10_000,&[48,19],false);
    let improved=(0..150).filter(|phase|hit(a.as_millis(),an,*phase)&&hit(b.as_millis(),bn,*phase)).count();
    println!("Periodic gate, both probe trains hit: baseline={baseline}/150 coordinated={improved}/150");
    assert!(improved>baseline);
}

#[test]
fn signed_filter_skips_unusable_but_keeps_real_local_routes(){
    for ip in ["0.0.0.0","127.0.0.1","169.254.3.4","224.0.0.1","255.255.255.255","::","::1","fe80::1","ff02::1","::ffff:192.168.1.2"]{
        assert!(!WebRTCStream::signed_local_ip_usable(ip.parse().unwrap()),"{}",ip);
    }
    for ip in ["192.168.1.2","10.8.0.5","172.16.1.2","100.64.1.2","203.0.113.3","fd00::1","2001:db8::1"]{
        assert!(WebRTCStream::signed_local_ip_usable(ip.parse().unwrap()),"{}",ip);
    }
}

async fn isolated_peer(
    net: Arc<Net>,
    signed: bool,
    offerer: bool,
    coordinated: bool,
    mode:AdaptiveIceMode,
) -> ResultType<RTCPeerConnection> {
    isolated_peer_with_config(net,signed,offerer,coordinated,mode,RTCConfiguration::default()).await
}
async fn isolated_peer_with_config(
    net:Arc<Net>,signed:bool,offerer:bool,coordinated:bool,mode:AdaptiveIceMode,config:RTCConfiguration,
)->ResultType<RTCPeerConnection>{
    let mut engine = SettingEngine::default();
    engine.set_vnet(Some(net));
    engine.set_network_types(vec![NetworkType::Udp4]);
    engine.set_ice_multicast_dns_mode(MulticastDnsMode::Disabled);
    if signed && mode!=AdaptiveIceMode::Baseline{
        let duration=if mode==AdaptiveIceMode::SustainedHandover{SUSTAINED_HANDOVER_MS}else{10_000};
        if let Some((interval,n))=nat_adaptive::probe_plan(mode,duration,&[48,19],offerer){
            engine.set_ice_check_interval(Some(interval));engine.set_ice_max_binding_requests(Some(n));
        }
    }else if signed&&coordinated{
        WebRTCStream::configure_coordinated_ice(&mut engine,&[48,19],offerer,10_000);
    }else{
        WebRTCStream::configure_ice_checks(&mut engine,signed,offerer,10_000);
    }
    Ok(APIBuilder::new()
        .with_setting_engine(engine)
        .build()
        .new_peer_connection(config)
        .await?)
}

// Real ICE, DTLS, SCTP and data-channel payloads over an isolated virtual router.
// No public traffic, real interfaces, server configuration or production identity.
async fn run_delayed_path(
    offer_signed: bool,
    answer_signed: bool,
    blocked_ms: u64,
    drop_every: usize,
) -> ResultType<Option<u128>> {
    run_delayed_path_profile(offer_signed,answer_signed,blocked_ms,drop_every,false,false).await
}

async fn run_delayed_path_profile(
    offer_signed:bool,answer_signed:bool,blocked_ms:u64,drop_every:usize,
    offer_coordinated:bool,answer_coordinated:bool,
)->ResultType<Option<u128>>{
    run_delayed_path_adaptive(offer_signed,answer_signed,blocked_ms,drop_every,offer_coordinated,answer_coordinated,AdaptiveIceMode::Baseline,AdaptiveIceMode::Baseline).await
}
async fn run_delayed_path_adaptive(
    offer_signed:bool,answer_signed:bool,blocked_ms:u64,drop_every:usize,
    offer_coordinated:bool,answer_coordinated:bool,
    offer_mode:AdaptiveIceMode,answer_mode:AdaptiveIceMode,
)->ResultType<Option<u128>>{
    run_delayed_path_with_plan(offer_signed,answer_signed,blocked_ms,drop_every,offer_coordinated,answer_coordinated,offer_mode,answer_mode,None,9000).await
}

// Test-only hook: compare an identical virtual link using an explicit bounded
// probe plan. No production signaling, timer, candidate or dependency changes.
async fn isolated_peer_fixed_plan(net:Arc<Net>,plan:(Duration,u16))->ResultType<RTCPeerConnection>{
    let mut engine=SettingEngine::default();
    engine.set_vnet(Some(net));
    engine.set_network_types(vec![NetworkType::Udp4]);
    engine.set_ice_multicast_dns_mode(MulticastDnsMode::Disabled);
    engine.set_ice_check_interval(Some(plan.0));
    engine.set_ice_max_binding_requests(Some(plan.1));
    Ok(APIBuilder::new().with_setting_engine(engine).build().new_peer_connection(RTCConfiguration::default()).await?)
}
async fn run_delayed_path_with_plan(
    offer_signed:bool,answer_signed:bool,blocked_ms:u64,drop_every:usize,
    offer_coordinated:bool,answer_coordinated:bool,offer_mode:AdaptiveIceMode,answer_mode:AdaptiveIceMode,
    plan:Option<((Duration,u16),(Duration,u16))>,deadline_ms:u64,
)->ResultType<Option<u128>>{
    let permitted = Arc::new(AtomicBool::new(false));
    let gate = permitted.clone();
    let post_gate_packets = Arc::new(AtomicUsize::new(0));
    let packets = post_gate_packets.clone();
    let router = Router::new(RouterConfig {
        cidr: "192.168.77.0/24".to_owned(),
        ..Default::default()
    })?;
    router
        .add_chunk_filter(Box::new(move |_: &(dyn Chunk + Send + Sync)| {
            gate.load(Ordering::Acquire)
                && (drop_every == 0
                    || (packets.fetch_add(1, Ordering::Relaxed) + 1) % drop_every != 0)
        }))
        .await;
    let router = Arc::new(Mutex::new(router));
    let mut nets = Vec::new();
    for ip in ["192.168.77.1", "192.168.77.2"] {
        let net = Arc::new(Net::new(Some(NetConfig {
            static_ips: vec![ip.to_owned()],
            ..Default::default()
        })));
        let nic = net.get_nic()?;
        router.lock().await.add_net(nic.clone()).await?;
        nic.lock().await.set_router(router.clone()).await?;
        nets.push(net);
    }
    router.lock().await.start().await?;
    let (a,b)=match plan{
        Some((a,b))=>(isolated_peer_fixed_plan(nets[0].clone(),a).await?,isolated_peer_fixed_plan(nets[1].clone(),b).await?),
        None=>(isolated_peer(nets[0].clone(),offer_signed,true,offer_coordinated,offer_mode).await?,isolated_peer(nets[1].clone(),answer_signed,false,answer_coordinated,answer_mode).await?),
    };
    let result = async {
        let (received, mut rx) = mpsc::channel(1);
        b.on_data_channel(Box::new(move |dc| {
            let received = received.clone();
            Box::pin(async move {
                dc.on_message(Box::new(move |message| {
                    let received = received.clone();
                    Box::pin(async move {
                        let _ = received.try_send(message.data);
                    })
                }));
            })
        }));
        let channel = a.create_data_channel("punch-fixture", None).await?;
        let (opened, mut opening) = mpsc::channel(1);
        channel.on_open(Box::new(move || {
            Box::pin(async move {
                let _ = opened.try_send(());
            })
        }));
        let offer = a.create_offer(None).await?;
        let mut gathered = a.gathering_complete_promise().await;
        a.set_local_description(offer).await?;
        timeout(Duration::from_secs(3), gathered.recv()).await?;
        b.set_remote_description(
            a.local_description()
                .await
                .ok_or_else(|| anyhow::anyhow!("offer missing"))?,
        )
        .await?;
        let answer = b.create_answer(None).await?;
        let mut gathered = b.gathering_complete_promise().await;
        b.set_local_description(answer).await?;
        timeout(Duration::from_secs(3), gathered.recv()).await?;
        a.set_remote_description(
            b.local_description()
                .await
                .ok_or_else(|| anyhow::anyhow!("answer missing"))?,
        )
        .await?;
        let started = Instant::now();
        let gate = permitted.clone();
        let open_gate = async move {
            tokio::time::sleep(Duration::from_millis(blocked_ms)).await;
            gate.store(true, Ordering::Release);
        };
        let exchange = async {
            opening
                .recv()
                .await
                .ok_or_else(|| anyhow::anyhow!("data channel closed"))?;
            channel
                .send(&Bytes::from_static(b"ZZDesk-delayed-path"))
                .await?;
            let payload = rx
                .recv()
                .await
                .ok_or_else(|| anyhow::anyhow!("payload missing"))?;
            if payload != Bytes::from_static(b"ZZDesk-delayed-path") {
                return Err(anyhow::anyhow!("payload mismatch"));
            }
            Ok::<u128, anyhow::Error>(started.elapsed().as_millis())
        };
        match timeout(Duration::from_millis(deadline_ms), async {
            let (_, answer) = tokio::join!(open_gate, exchange);
            answer
        })
        .await
        {
            Ok(res) => res.map(Some),
            Err(_) => Ok(None),
        }
    }
    .await;
    let _ = a.close().await;
    let _ = b.close().await;
    router.lock().await.stop().await?;
    result
}

#[tokio::test]
async fn signed_punch_recovers_after_initial_packet_blackout() -> ResultType<()> {
    let legacy = run_delayed_path(false, false, 3500, 0).await?;
    let signed = run_delayed_path(true, true, 3500, 0).await?;
    println!("initial 3500ms packet blackout: legacy={legacy:?}ms signed={signed:?}ms");
    assert!(
        signed.is_some(),
        "signed route must recover within unchanged deadline"
    );
    Ok(())
}

#[tokio::test]
async fn signed_punch_keeps_fast_path_and_bounded_failure() -> ResultType<()> {
    let fast = run_delayed_path(true, true, 0, 0).await?;
    assert!(fast.is_some_and(|duration| duration < 3000));
    let blocked = run_delayed_path(true, true, 20_000, 0).await?;
    assert!(
        blocked.is_none(),
        "blocked path cannot be reported as direct"
    );
    println!("fast signed={fast:?}ms; permanently blocked within fixture deadline={blocked:?}");
    Ok(())
}

#[tokio::test]
async fn upgraded_controller_works_with_legacy_answerer_and_loss() -> ResultType<()> {
    let mixed = run_delayed_path(true, false, 3500, 0).await?;
    println!("mixed upgraded controller, legacy answerer: {mixed:?}ms");
    assert!(
        mixed.is_some(),
        "upgrade must not require a new wire protocol"
    );
    let lossy = run_delayed_path(true, true, 2500, 10).await?;
    println!("2500ms initial blackout, then every tenth packet dropped: {lossy:?}ms");
    assert!(
        lossy.is_some(),
        "signed route must recover under intermittent loss"
    );
    Ok(())
}

// Extreme impairment does not guarantee an ICE/DTLS outcome. If it succeeds,
// run_delayed_path verifies the delivered application payload; any timeout
// remains no direct result and cannot bypass the original deadline.
#[tokio::test]
async fn severe_loss_never_creates_false_direct_result() -> ResultType<()> {
    let result = run_delayed_path(true, true, 4500, 5).await?;
    println!("4500ms blackout + deterministic 20% packet loss: {result:?}ms");
    Ok(())
}


#[tokio::test]
async fn coordinated_profiles_preserve_actual_ice_data_and_mixed_versions()->ResultType<()>{
    let fast=run_delayed_path_profile(true,true,0,0,true,true).await?;
    let delayed=run_delayed_path_profile(true,true,3500,0,true,true).await?;
    let mixed=run_delayed_path_profile(true,true,3500,0,true,false).await?;
    let reverse=run_delayed_path_profile(true,true,3500,0,false,true).await?;
    println!("Coordinated actual ICE/DTLS/SCTP: fast={fast:?}ms delayed={delayed:?}ms mixed={mixed:?}ms reverse={reverse:?}ms");
    assert!(fast.is_some_and(|v|v<3000));
    assert!(delayed.is_some()&&mixed.is_some()&&reverse.is_some());
    Ok(())
}

#[tokio::test]
async fn adaptive_ice_modes_keep_direct_payload_and_mixed_peer_compatibility()->ResultType<()>{
    let baseline=run_delayed_path_profile(true,true,3500,0,true,true).await?;
    let dense=run_delayed_path_adaptive(true,true,3500,0,true,true,AdaptiveIceMode::DenseWindow,AdaptiveIceMode::DenseWindow).await?;
    let wide=run_delayed_path_adaptive(true,true,3500,0,true,true,AdaptiveIceMode::WideSweep,AdaptiveIceMode::WideSweep).await?;
    let mixed=run_delayed_path_adaptive(true,true,2500,10,true,true,AdaptiveIceMode::DenseWindow,AdaptiveIceMode::Baseline).await?;
    let reverse=run_delayed_path_adaptive(true,true,2500,10,true,true,AdaptiveIceMode::Baseline,AdaptiveIceMode::WideSweep).await?;
    println!("Real virtual ICE/DTLS/SCTP data: previous={baseline:?}ms dense={dense:?}ms wide={wide:?}ms mixed={mixed:?}ms reverse={reverse:?}ms");
    assert!(baseline.is_some()&&dense.is_some()&&wide.is_some()&&mixed.is_some()&&reverse.is_some());
    Ok(())
}

// An isolated WAN with two real vnet NAPT routers and a STUN responder.
// Neither the public Internet nor the user's production peers are contacted.
async fn adaptive_nat_fixture(hard_both:bool,mode:AdaptiveIceMode)->ResultType<Option<u128>>{
    nat_socket_fixture(hard_both,mode,None).await
}

// Emulates a port-dependent WAN path: the first N real public mappings of
// the controlled endpoint reach STUN but cannot carry peer datagrams.
// This is a selective path impairment, not proof of any carrier's NAT policy.
async fn nat_socket_fixture(hard_both:bool,mode:AdaptiveIceMode,diversity:Option<(usize,bool)>)->ResultType<Option<u128>>{
    use webrtc::util::vnet::nat::{EndpointDependencyType as E,NatType};
    let wan=Arc::new(Mutex::new(Router::new(RouterConfig{cidr:"0.0.0.0/0".into(),..Default::default()})?));
    let home:IpAddr="198.18.0.2".parse()?;
    let mobile:IpAddr="198.18.0.1".parse()?;
    let stun_ip:IpAddr="198.18.0.10".parse()?;
    let observed=Arc::new(std::sync::Mutex::new(Vec::<u16>::new()));
    if let Some((blocked,_))=diversity {
        let observed=observed.clone();
        wan.lock().await.add_chunk_filter(Box::new(move |c:&(dyn Chunk+Send+Sync)|{
            let (src,dst)=(c.source_addr(),c.destination_addr());
            let mut known=observed.lock().unwrap();
            if src.ip()==home && dst.ip()==stun_ip {
                if !known.contains(&src.port()){known.push(src.port());}
                return true;
            }
            if blocked==0{return true;}
            let port=if src.ip()==home&&dst.ip()==mobile{Some(src.port())}
                else if src.ip()==mobile&&dst.ip()==home{Some(dst.port())}else{None};
            port.map_or(true,|p|known.iter().position(|q|*q==p).is_some_and(|i|i>=blocked))
        })).await;
    }
    let stun_net=Arc::new(Net::new(Some(NetConfig{static_ips:vec!["198.18.0.10".into()],..Default::default()})));
    let nic=stun_net.get_nic()?;
    wan.lock().await.add_net(nic.clone()).await?;
    nic.lock().await.set_router(wan.clone()).await?;
    let mut nets=Vec::new();
    let mut routers=Vec::new();
    for (index,external,local,cidr) in [(0,"198.18.0.1","192.168.71.1","192.168.71.0/24"),(1,"198.18.0.2","192.168.72.1","192.168.72.0/24")]{
        let behavior=if index==0||hard_both{E::EndpointAddrPortDependent}else{E::EndpointIndependent};
        let inner=Arc::new(Mutex::new(Router::new(RouterConfig{
            cidr:cidr.into(),static_ips:vec![external.into()],
            nat_type:Some(NatType{mapping_behavior:behavior,filtering_behavior:behavior,..Default::default()}),..Default::default()
        })?));
        let net=Arc::new(Net::new(Some(NetConfig{static_ips:vec![local.into()],..Default::default()})));
        let nic=net.get_nic()?;inner.lock().await.add_net(nic.clone()).await?;
        nic.lock().await.set_router(inner.clone()).await?;
        wan.lock().await.add_router(inner.clone()).await?;
        inner.lock().await.set_router(wan.clone()).await?;
        nets.push(net);routers.push(inner);
    }
    wan.lock().await.start().await?;
    let listener=stun_net.bind("198.18.0.10:3478".parse()?).await?;
    let responder=listener.clone();
    let stun=tokio::spawn(async move{
        let mut buf=[0u8;512];
        while let Ok((n,src))=responder.recv_from(&mut buf).await{
            if n<20 || buf[..2]!=[0,1] || buf[4..8]!=0x2112a442u32.to_be_bytes(){continue;}
            let IpAddr::V4(ip)=src.ip() else{continue;};
            let mut reply=Vec::with_capacity(32);reply.extend_from_slice(&[1,1,0,12]);
            reply.extend_from_slice(&buf[4..20]);reply.extend_from_slice(&[0,0x20,0,8,0,1]);
            reply.extend_from_slice(&(src.port()^0x2112).to_be_bytes());
            reply.extend_from_slice(&(u32::from(ip)^0x2112a442).to_be_bytes());
            if responder.send_to(&reply,src).await.is_err(){break;}
        }
    });
    let config=RTCConfiguration{ice_servers:vec![RTCIceServer{urls:vec!["stun:198.18.0.10:3478".into();if diversity.is_some(){4}else{1}],..Default::default()}],..Default::default()};
    let mut controlled=config.clone();
    if matches!(diversity,Some((_,true))) {
        controlled.ice_servers=WebRTCStream::signed_stun_servers(controlled.ice_servers,AdaptiveIceMode::SustainedHandover,false,SUSTAINED_HANDOVER_MS);
    }
    let a=isolated_peer_with_config(nets[0].clone(),true,true,true,mode,config).await?;
    let b=isolated_peer_with_config(nets[1].clone(),true,false,true,mode,controlled).await?;
    let result=async{
        let (received,mut rx)=mpsc::channel(1);
        b.on_data_channel(Box::new(move |dc| {
            let sender=received.clone();
            Box::pin(async move{dc.on_message(Box::new(move|msg|{
                let sender=sender.clone();Box::pin(async move{let _=sender.try_send(msg.data);})
            }));})
        }));
        let channel=a.create_data_channel("adaptive-nat-fixture",None).await?;
        let (opened,mut opening)=mpsc::channel(1);
        channel.on_open(Box::new(move||Box::pin(async move{let _=opened.try_send(());})));
        let offer=a.create_offer(None).await?;let mut gathered=a.gathering_complete_promise().await;
        a.set_local_description(offer).await?;timeout(Duration::from_secs(4),gathered.recv()).await.map_err(|_|anyhow::anyhow!("virtual candidate gathering deadline"))?;
        b.set_remote_description(a.local_description().await.ok_or_else(||anyhow::anyhow!("missing offer"))?).await?;
        let answer=b.create_answer(None).await?;let mut gathered=b.gathering_complete_promise().await;
        b.set_local_description(answer).await?;timeout(Duration::from_secs(4),gathered.recv()).await.map_err(|_|anyhow::anyhow!("virtual candidate gathering deadline"))?;
        a.set_remote_description(b.local_description().await.ok_or_else(||anyhow::anyhow!("missing answer"))?).await?;
        let now=Instant::now();
        match timeout(Duration::from_secs(8),async{
            opening.recv().await.ok_or_else(||anyhow::anyhow!("no channel"))?;
            channel.send(&Bytes::from_static(b"adaptive-verified")).await?;
            let got=rx.recv().await.ok_or_else(||anyhow::anyhow!("no payload"))?;
            if got!=Bytes::from_static(b"adaptive-verified"){return Err(anyhow::anyhow!("bad payload"));}
            Ok::<_,anyhow::Error>(now.elapsed().as_millis())
        }).await{
            Ok(v)=>v.map(Some),Err(_)=>Ok(None)
        }
    }.await;
    // Bound fixture teardown independently of the candidate deadline. A
    // close on a blocked virtual socket must not hang the test runner.
    let close_a=timeout(Duration::from_secs(3),a.close()).await;
    let close_b=timeout(Duration::from_secs(3),b.close()).await;
    stun.abort();let _=timeout(Duration::from_secs(3),listener.close()).await;
    // Router::stop returns an owned future that stops the children. Never
    // hold the parent mutex while awaiting a child; a queued child packet
    // may still be trying to acquire the parent mutex in the vnet router.
    timeout(Duration::from_secs(3),async{
        let stopping={let mut parent=wan.lock().await;parent.stop()};
        stopping.await
    }).await.map_err(|_|anyhow::anyhow!("virtual WAN teardown deadline"))??;
    drop(routers);
    if let Some((blocked,expanded))=diversity {
        println!("Socket diversity fixture: blocked={blocked} expanded={expanded} actual mappings={} payload={result:?}",observed.lock().unwrap().len());
        assert_eq!(observed.lock().unwrap().len(),if expanded{5}else{4});
    }
    if result.as_ref().is_ok_and(|r|r.is_some()) {
        close_a.map_err(|_|anyhow::anyhow!("offerer fixture close timeout"))??;
        close_b.map_err(|_|anyhow::anyhow!("answerer fixture close timeout"))??;
    }
    result
}

#[test]
fn socket_diversity_only_signed_extended_controlled_and_capped(){
    let config=vec![RTCIceServer{urls:vec!["stun:a.example:3478".into(),"stun:b.example:3478".into(),"stun:c.example:3478".into(),"stun:d.example:3478".into(),"turn:private.example:3478".into()],..Default::default()}];
    for (mode,offer,ms,expected) in [(AdaptiveIceMode::Baseline,false,25_000,4),(AdaptiveIceMode::SustainedHandover,true,25_000,4),(AdaptiveIceMode::SustainedHandover,false,10_000,4),(AdaptiveIceMode::SustainedHandover,false,25_000,6)]{
        let got=WebRTCStream::signed_stun_servers(config.clone(),mode,offer,ms);
        let urls:Vec<_>=got.iter().flat_map(|s|s.urls.iter()).collect();
        assert_eq!(urls.len(),expected);
        assert!(urls.iter().all(|u|u.starts_with("stun:")));
        assert_eq!(urls[..4],config[0].urls[..4].iter().collect::<Vec<_>>());
        if expected==6{assert_eq!(urls[4],urls[0]);assert_eq!(urls[5],urls[1]);}
    }
    let too_many=vec![RTCIceServer{urls:(0..5).map(|n|format!("stun:s{n}.example:3478")).collect(),..Default::default()}];
    assert_eq!(WebRTCStream::signed_stun_servers(too_many.clone(),AdaptiveIceMode::SustainedHandover,false,25_000),too_many);
}

#[tokio::test]
async fn socket_diversity_actual_ice_dtls_payload()->ResultType<()>{
    let base=nat_socket_fixture(false,AdaptiveIceMode::SustainedHandover,Some((4,false))).await?;
    let expanded=nat_socket_fixture(false,AdaptiveIceMode::SustainedHandover,Some((4,true))).await?;
    let impossible=nat_socket_fixture(true,AdaptiveIceMode::SustainedHandover,Some((4,true))).await?;
    assert!(base.is_none());assert!(expanded.is_some());assert!(impossible.is_none());
    Ok(())
}

// The nested vnet routers can deadlock during teardown when many simultaneous
// candidate pairs are reachable, even with the baseline configuration. Use
// real OS loopback UDP sockets for the unobstructed-path comparison instead.
// Both STUN responders and every host candidate remain on loopback.
async fn real_loopback_stun_pool(expanded:bool)->ResultType<u128>{
    use std::collections::HashSet;
    let seen=Arc::new(std::sync::Mutex::new(HashSet::<SocketAddr>::new()));
    let mut responders=Vec::new();let mut urls=Vec::new();
    for _ in 0..2{
        let udp=tokio::net::UdpSocket::bind("127.0.0.1:0").await?;
        let url=format!("stun:{}",udp.local_addr()?);urls.extend([url.clone(),url]);
        let seen=seen.clone();responders.push(tokio::spawn(async move{
            let mut buf=[0u8;512];
            while let Ok((n,src))=udp.recv_from(&mut buf).await{
                if n<20||buf[..2]!=[0,1]||buf[4..8]!=0x2112a442u32.to_be_bytes(){continue;}
                let IpAddr::V4(ip)=src.ip()else{continue;};
                seen.lock().unwrap().insert(src);
                let mut reply=vec![1,1,0,12];reply.extend_from_slice(&buf[4..20]);reply.extend_from_slice(&[0,0x20,0,8,0,1]);
                reply.extend_from_slice(&(src.port()^0x2112).to_be_bytes());
                reply.extend_from_slice(&(u32::from(ip)^0x2112a442).to_be_bytes());
                if udp.send_to(&reply,src).await.is_err(){break;}
            }
        }));
    }
    let peer=|servers:Vec<RTCIceServer>|async move{
        let mut engine=SettingEngine::default();
        engine.set_network_types(vec![NetworkType::Udp4]);engine.set_include_loopback_candidate(true);
        engine.set_ip_filter(Box::new(|ip:IpAddr|ip.is_loopback()));
        engine.set_ice_multicast_dns_mode(MulticastDnsMode::Disabled);
        let (interval,n)=nat_adaptive::probe_plan(AdaptiveIceMode::SustainedHandover,SUSTAINED_HANDOVER_MS,&[48,19],false).unwrap();
        engine.set_ice_check_interval(Some(interval));engine.set_ice_max_binding_requests(Some(n));
        APIBuilder::new().with_setting_engine(engine).build().new_peer_connection(RTCConfiguration{ice_servers:servers,..Default::default()}).await
    };
    let a=peer(Vec::new()).await?;
    let mode=if expanded{AdaptiveIceMode::SustainedHandover}else{AdaptiveIceMode::Baseline};
    let b=peer(WebRTCStream::signed_stun_servers(vec![RTCIceServer{urls,..Default::default()}],mode,false,SUSTAINED_HANDOVER_MS)).await?;
    let result=timeout(Duration::from_secs(10),async{
        let (send,mut recv)=mpsc::channel(1);
        b.on_data_channel(Box::new(move|dc|{let send=send.clone();Box::pin(async move{dc.on_message(Box::new(move|m|{let send=send.clone();Box::pin(async move{let _=send.try_send(m.data);})}));})}));
        let dc=a.create_data_channel("local-socket-diversity",None).await?;
        let (tx,mut rx)=mpsc::channel(1);dc.on_open(Box::new(move||Box::pin(async move{let _=tx.try_send(());})));
        let offer=a.create_offer(None).await?;let mut gather=a.gathering_complete_promise().await;a.set_local_description(offer).await?;gather.recv().await;
        b.set_remote_description(a.local_description().await.ok_or_else(||anyhow::anyhow!("missing offer"))?).await?;
        let answer=b.create_answer(None).await?;let mut gather=b.gathering_complete_promise().await;b.set_local_description(answer).await?;gather.recv().await;
        let now=Instant::now();a.set_remote_description(b.local_description().await.ok_or_else(||anyhow::anyhow!("missing answer"))?).await?;
        rx.recv().await.ok_or_else(||anyhow::anyhow!("no direct channel"))?;
        dc.send(&Bytes::from_static(b"socket-diversity-loopback")).await?;
        assert_eq!(recv.recv().await.unwrap(),Bytes::from_static(b"socket-diversity-loopback"));
        Ok::<_,anyhow::Error>(now.elapsed().as_millis())
    }).await;
    let ca=timeout(Duration::from_secs(3),a.close()).await;
    let cb=timeout(Duration::from_secs(3),b.close()).await;
    for task in responders{task.abort();let _=task.await;}
    ca??;cb??;
    let ms=result??;let count=seen.lock().unwrap().len();
    println!("real OS loopback sockets={count}, expanded={expanded}, payload={ms}ms");
    assert_eq!(count,if expanded{6}else{4});Ok(ms)
}

#[tokio::test]
async fn socket_diversity_easy_real_os_loopback()->ResultType<()>{
    real_loopback_stun_pool(false).await?;real_loopback_stun_pool(true).await?;Ok(())
}

#[tokio::test]
async fn adaptive_isolated_napt_with_stun_does_not_claim_blocked_pair()->ResultType<()>{
    let old=adaptive_nat_fixture(false,AdaptiveIceMode::Baseline).await?;
    let dense=adaptive_nat_fixture(false,AdaptiveIceMode::DenseWindow).await?;
    let wide=adaptive_nat_fixture(false,AdaptiveIceMode::WideSweep).await?;
    let both_hard=adaptive_nat_fixture(true,AdaptiveIceMode::DenseWindow).await?;
    println!("Isolated NAPT, verified payload: prior={old:?}ms dense={dense:?}ms wide={wide:?}ms both destination-dependent & filtered={both_hard:?}ms");
    assert!(old.is_some()&&dense.is_some()&&wide.is_some());
    assert!(both_hard.is_none(),"restricted NAPT fixture must not falsely report direct");
    Ok(())
}

// Regression: the configured longer deadline does not necessarily mean
// the previous 74-packet train stays active throughout it. Keep the relay
// available outside this isolated fixture; test real payload delivery rather
// than treating any STUN response as a working connection.
#[tokio::test]
async fn sustained_background_probe_25s()->ResultType<()>{
    let baseline=WebRTCStream::signed_ice_check_plan(25_000);
    let sustained=(nat_adaptive::probe_plan(AdaptiveIceMode::SustainedHandover,25_000,&[48,19],true).unwrap(),nat_adaptive::probe_plan(AdaptiveIceMode::SustainedHandover,25_000,&[48,19],false).unwrap());
    let run=|blocked,drop,plan|run_delayed_path_with_plan(true,true,blocked,drop,true,true,AdaptiveIceMode::Baseline,AdaptiveIceMode::Baseline,Some(plan),25_000);
    let (old,new,fast,blocked)=tokio::join!(run(18_000,0,(baseline,baseline)),run(18_000,0,sustained),run(0,0,sustained),run(30_000,0,sustained));
    let (old,new,fast,blocked)=(old?,new?,fast?,blocked?);
    println!("EXPERIMENT 25s same deadline 18s blackout: old={old:?}ms sustained={new:?}ms fast={fast:?}ms permanent={blocked:?}");
    assert!(new.is_some(),"sustained probe must deliver actual authenticated ICE/DTLS/SCTP fixture payload");
    assert!(fast.is_some_and(|v|v<3000),"fast virtual path remains responsive");
    assert!(blocked.is_none(),"no direct success on blocked path");
    Ok(())
}

#[tokio::test]
async fn sustained_background_probe_mixed_loss()->ResultType<()>{
    let baseline=WebRTCStream::signed_ice_check_plan(25_000);
    let a=nat_adaptive::probe_plan(AdaptiveIceMode::SustainedHandover,25_000,&[48,19],true).unwrap();
    let b=nat_adaptive::probe_plan(AdaptiveIceMode::SustainedHandover,25_000,&[48,19],false).unwrap();
    let run=|blocked,drop,plan|run_delayed_path_with_plan(true,true,blocked,drop,true,true,AdaptiveIceMode::Baseline,AdaptiveIceMode::Baseline,Some(plan),25_000);
    let (old,new,mixed,reverse,fast_old,fast_new)=tokio::join!(run(18_000,10,(baseline,baseline)),run(18_000,10,(a,b)),run(18_000,10,(a,baseline)),run(18_000,10,(baseline,b)),run(0,0,(baseline,baseline)),run(0,0,(a,b)));
    let (old,new,mixed,reverse,fast_old,fast_new)=(old?,new?,mixed?,reverse?,fast_old?,fast_new?);
    println!("EXPERIMENT 18s blackout + 10% loss: old={old:?}ms sustained={new:?}ms mixed={mixed:?}ms reverse={reverse:?}ms easy_old={fast_old:?}ms easy_new={fast_new:?}ms");
    assert!(new.is_some(),"both enhanced endpoints should deliver real data under deterministic loss");
    assert!(fast_old.is_some_and(|v|v<3000)&&fast_new.is_some_and(|v|v<3000),"easy path should remain responsive");
    Ok(())
}
