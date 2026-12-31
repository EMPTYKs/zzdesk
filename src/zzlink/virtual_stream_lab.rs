//! Isolated regression fixtures for the same queued virtual bridge.
use super::*;
use base::message_proto::{Clipboard,KeyEvent,Message,TestDelay};
use hbb_common::{protobuf::Message as _,sodiumoxide::{crypto::secretbox,randombytes},
    tokio::net::{TcpListener,TcpStream}};
fn random_id()->SessionId {
    randombytes::randombytes(32).try_into().unwrap()
}

/// Generate fresh independent directional keys for every physical lane and
/// once more for the logical Stream. This fixture supplies the key material
/// after assumed authenticated KX, and does not replace actual authentication.
fn secure_pair(left:&mut Stream,right:&mut Stream) {
    let key=secretbox::gen_key();
    let init=random_id();
    let resp=random_id();
    let transcript=KxTranscript{initiator_pk:&init,responder_pk:&resp,advertised:1,picked:1};
    left.set_negotiated_key(key.clone(),true,&transcript).unwrap();
    right.set_negotiated_key(key,false,&transcript).unwrap();
    assert!(left.is_secured()&&right.is_secured());
}

async fn physical_pair()->(Stream,Stream){
    let listener=TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr=listener.local_addr().unwrap();
    let (a,b)=tokio::join!(TcpStream::connect(addr),listener.accept());
    let a=a.unwrap();
    let b=b.unwrap().0;
    let al=a.local_addr().unwrap();
    let bl=b.local_addr().unwrap();
    let mut a=Stream::Tcp(FramedStream::from(a,al));
    let mut b=Stream::Tcp(FramedStream::from(b,bl));
    secure_pair(&mut a,&mut b);
    (a,b)
}

type Task=tokio::task::JoinHandle<ResultType<()>>;
struct Endpoint{
    app:Stream,
    control:BridgeHandle,
    task:Task,
}

async fn endpoints()->(Endpoint,Endpoint){
    hbb_common::sodiumoxide::init().unwrap();
    let session=random_id();
    let (d1,d2)=physical_pair().await;
    endpoints_for(session,Some((d1,d2))).await
}
async fn endpoints_for(session:SessionId,direct:Option<(Stream,Stream)>)->(Endpoint,Endpoint){
    endpoints_coordinated(session,direct,false).await
}
async fn endpoints_coordinated(session:SessionId, direct:Option<(Stream,Stream)>, coordinated:bool)->(Endpoint,Endpoint){
    let (r1,r2)=physical_pair().await;
    let (d1,d2)=match direct { Some((a,b))=>(Some(a),Some(b)), None=>(None,None) };
    let (a,bridge_a)=tokio::io::duplex(DUPLEX_CAPACITY);
    let (b,bridge_b)=tokio::io::duplex(DUPLEX_CAPACITY);
    let addr="127.0.0.1:0".parse().unwrap();
    let (close_a,closed_a)=oneshot::channel();
    let (close_b,closed_b)=oneshot::channel();
    let mut a=Stream::Tcp(FramedStream::from_appflow_pipe(AppPipe{io:a,closed:Some(close_a)},addr));
    let mut b=Stream::Tcp(FramedStream::from_appflow_pipe(AppPipe{io:b,closed:Some(close_b)},addr));
    secure_pair(&mut a,&mut b);
    // The logical adapter is not a verified TCP peer or a real application
    // login; production must report actual route/security through the driver.
    a.set_max_packet_length(1024*1024);
    b.set_max_packet_length(1024*1024);
    if let Stream::Tcp(inner)=&a {assert_eq!(inner.direct_peer_addr(),None);}
    if let Stream::Tcp(inner)=&b {assert_eq!(inner.direct_peer_addr(),None);}
    let (ac,rx_a)=mpsc::channel(4);
    let (bc,rx_b)=mpsc::channel(4);
    let mut driver_a=Bridge::new(session,r1,d1).unwrap();
    let mut driver_b=Bridge::new(session,r2,d2).unwrap();
    if coordinated {
        driver_a.coordination=Some(Coordination::new(false));
        driver_b.coordination=Some(Coordination::new(true));
        driver_a.authorization.store(true,Ordering::Release);
        driver_b.authorization.store(true,Ordering::Release);
    }
    let auth_a=driver_a.authorization.clone();
    let auth_b=driver_b.authorization.clone();
    let bind_a=driver_a.owner_binding.clone();let bind_b=driver_b.owner_binding.clone();let diag_a=driver_a.diag.clone();let diag_b=driver_b.diag.clone();
    let ta=tokio::spawn(driver_a.run(bridge_a,rx_a,closed_a));
    let tb=tokio::spawn(driver_b.run(bridge_b,rx_b,closed_b));
    (Endpoint{app:a,control:BridgeHandle(ac,auth_a,bind_a,diag_a),task:ta},Endpoint{app:b,control:BridgeHandle(bc,auth_b,bind_b,diag_b),task:tb})
}

fn key_message(down:bool)->Message{
    let mut event=KeyEvent{down,..Default::default()};
    event.set_chr(0x41);
    let mut msg=Message::new();
    msg.set_key_event(event);
    msg
}
fn clipboard_message(n:usize,seed:u8)->Message{
    let payload=(0..n).map(|i|seed.wrapping_add((i%251) as u8)).collect::<Vec<_>>();
    let mut msg=Message::new();
    msg.set_clipboard(Clipboard{content:payload.into(),..Default::default()});
    msg
}
fn delay_message(time:i64)->Message{
    let mut msg=Message::new();
    msg.set_test_delay(TestDelay{time,from_client:true,..Default::default()});
    msg
}
async fn receive(app:&mut Stream)->Message{
    let bytes=app.next_timeout(3000).await.expect("app receive timeout").expect("app decryption");
    Message::parse_from_bytes(&bytes).expect("actual app Message")
}
async fn transfer(a:&mut Stream,b:&mut Stream,msg:Message){
    let (send,received)=tokio::join!(a.send(&msg),receive(b));
    send.unwrap();
    assert_eq!(received,msg);
}
async fn wait_pending(control:&BridgeHandle,predicate:impl Fn(Snapshot)->bool)->Snapshot{
    timeout(Duration::from_secs(3),async{
        loop{
            let snapshot=control.snapshot().await;
            if predicate(snapshot){return snapshot;}
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }).await.unwrap()
}
async fn stop(a:Endpoint,b:Endpoint){
    drop(a.app);
    timeout(Duration::from_secs(3),a.task).await.unwrap().unwrap().unwrap();
    timeout(Duration::from_secs(3),b.task).await.unwrap().unwrap().unwrap();
    drop(b.app);
}

#[tokio::test]
async fn same_logical_message_stream_survives_direct_and_failed_candidate_with_duplicate_replay(){
    let (mut a,mut b)=endpoints().await;
    b.control.hold_acks(true).await;
    transfer(&mut a.app,&mut b.app,key_message(true)).await;
    transfer(&mut a.app,&mut b.app,clipboard_message(64*1024,17)).await;
    let prior=wait_pending(&a.control,|s|s.pending_frames>0).await;
    assert!(prior.pending_bytes<=WINDOW);
    assert!(prior.relay_frames>0);
    // Remote permit first, then controller; already delivered chunks are
    // replayed with the same sequence on the direct lane but never appear
    // as another input/clipboard message.
    b.control.prepare(Route::Direct,1).await.unwrap();
    a.control.prepare(Route::Direct,1).await.unwrap();
    assert_eq!(a.control.snapshot().await.active,Route::Relay);
    assert_eq!(b.control.snapshot().await.active,Route::Relay);
    b.control.activate(1).await.unwrap();
    a.control.activate(1).await.unwrap();
    b.control.hold_acks(false).await;
    let state=wait_pending(&a.control,|s|s.pending_frames==0).await;
    assert!(state.direct_frames>0&&state.replayed>0);
    assert!(wait_pending(&b.control,|s|s.duplicate>0).await.duplicate>0);
    assert!(b.app.next_timeout(40).await.is_none());
    transfer(&mut a.app,&mut b.app,key_message(false)).await;
    transfer(&mut b.app,&mut a.app,delay_message(1)).await;
    // Leave actual delivered but unacknowledged data on the failed direct
    // lane. Both sides explicitly accept fallback epoch while relay remains.
    b.control.hold_acks(true).await;
    transfer(&mut a.app,&mut b.app,clipboard_message(48*1024,99)).await;
    wait_pending(&a.control,|s|s.pending_frames>0).await;
    a.control.drop_lane(Route::Direct).await;
    wait_pending(&b.control,|s|!s.direct_alive).await;
    b.control.prepare(Route::Relay,2).await.unwrap();
    a.control.prepare(Route::Relay,2).await.unwrap();
    b.control.activate(2).await.unwrap();
    a.control.activate(2).await.unwrap();
    b.control.hold_acks(false).await;
    wait_pending(&a.control,|s|s.pending_frames==0).await;
    assert!(b.app.next_timeout(40).await.is_none());
    transfer(&mut a.app,&mut b.app,delay_message(22)).await;
    transfer(&mut b.app,&mut a.app,delay_message(23)).await;
    let sa=a.control.snapshot().await;
    assert_eq!(sa.active,Route::Relay);
    assert_eq!(sa.epoch,2);
    assert!(sa.relay_alive&&!sa.direct_alive);
    // Same two logical FramedStream objects retain their directional cipher
    // counters and security state across both physical lane changes.
    assert!(a.app.is_secured()&&b.app.is_secured());
    stop(a,b).await;
}

#[tokio::test]
async fn bounded_window_backpressure_and_clean_shutdown(){
    let (a,mut b)=endpoints().await;
    let Endpoint{mut app,control,task}=a;
    let sender=tokio::spawn(async move{
        for i in 0..64u8 {app.send(&clipboard_message(16*1024,i)).await.unwrap();}
        app
    });
    let saturated=wait_pending(&control,|s|s.pending_frames==WINDOW_FRAMES
        ||s.pending_bytes>WINDOW-CHUNK).await;
    assert!(!sender.is_finished());
    assert!(saturated.pending_bytes<=WINDOW&&saturated.pending_frames<=WINDOW_FRAMES);
    let receiver=b.control.snapshot().await;
    assert!(receiver.incoming_bytes<=WINDOW&&receiver.incoming_frames<=WINDOW_FRAMES);
    for i in 0..64u8 {assert_eq!(receive(&mut b.app).await,clipboard_message(16*1024,i));}
    let app=timeout(Duration::from_secs(3),sender).await.unwrap().unwrap();
    wait_pending(&control,|s|s.pending_frames==0).await;
    stop(Endpoint{app,control,task},b).await;
}

#[tokio::test]
async fn wrong_or_unavailable_permit_never_replaces_working_path(){
    let (mut a,mut b)=endpoints().await;
    assert!(a.control.prepare(Route::Direct,2).await.is_err());
    a.control.drop_lane(Route::Direct).await;
    assert!(a.control.prepare(Route::Direct,1).await.is_err());
    assert_eq!(a.control.snapshot().await.active,Route::Relay);
    assert_eq!(a.control.snapshot().await.epoch,0);
    transfer(&mut a.app,&mut b.app,key_message(true)).await;
    transfer(&mut a.app,&mut b.app,key_message(false)).await;
    stop(a,b).await;
}

#[tokio::test]
async fn logical_owner_cancellation_closes_even_when_active_lane_is_unavailable(){
    let (a,b)=endpoints().await;
    a.control.prepare(Route::Direct,1).await.unwrap();
    b.control.prepare(Route::Direct,1).await.unwrap();
    a.control.activate(1).await.unwrap();
    b.control.activate(1).await.unwrap();
    a.control.drop_lane(Route::Direct).await;
    wait_pending(&b.control,|s|!s.direct_alive).await;
    // No read can proceed on the failed active lane. Owner Drop still
    // wakes the bounded driver without waiting for fallback or socket EOF.
    stop(a,b).await;
}

#[test]
fn strict_envelope_limit_and_cross_session_rejected(){
    let session=[1;32];
    let packet=Packet{epoch:0,seq:0,payload:Payload::Data(Bytes::from_static(b"cipher-fragment"))};
    let wire=packet.encode(&session).unwrap();
    assert_eq!(Packet::decode(&session,&wire).unwrap(),packet);
    assert!(Packet::decode(&[2;32],&wire).is_err());
    assert!(Packet::decode(&session,&wire[..wire.len()-1]).is_err());
    let mut long=wire.clone();
    long.extend_from_slice(&vec![0;CHUNK]);
    assert!(Packet::decode(&session,&long).is_err());
    assert!(Packet{epoch:1,seq:0,payload:Payload::Data(Bytes::from(vec![0;CHUNK+1]))}.encode(&session).is_err());
}

/// Real signed RTC candidate + original logical TCP lane. The policy and original
/// login here are fixture inputs; this is not a live desktop Connection.
pub(crate) struct RealRtcFixture{
    a:Endpoint,b:Endpoint,
    controller_owner:crate::zzlink::owner_control::ControllerOwner,
    host_owner:crate::zzlink::owner_control::HostOwner,
    pub hint:SessionId,
}
pub(crate) async fn start_real_rtc_fixture()->ResultType<RealRtcFixture>{
    let (mut a,mut b)=endpoints_coordinated(random_id(),None,true).await;
    assert!(!a.control.snapshot().await.direct_alive);
    b.control.hold_acks(true).await;
    transfer(&mut a.app,&mut b.app,key_message(true)).await;
    transfer(&mut a.app,&mut b.app,clipboard_message(64*1024,17)).await;
    wait_pending(&a.control,|s|s.pending_frames>0).await;
    let (controller_owner,host_owner,hint)=crate::zzlink::owner_control::fixture_begin(
        &mut a.app,&mut b.app,a.control.clone(),b.control.clone(),
    ).await?;
    Ok(RealRtcFixture{a,b,controller_owner,host_owner,hint})
}
impl RealRtcFixture{
pub(crate) async fn finish(self,left:Stream,right:Stream,left_transcript:SessionId,right_transcript:SessionId)->ResultType<()>{
    let Self{mut a,mut b,controller_owner,host_owner,hint:_}=self;
    assert!(left.is_secured()&&right.is_secured());
    assert_eq!(left_transcript,right_transcript);
    crate::zzlink::owner_control::fixture_attach(&controller_owner,left,right,left_transcript,right_transcript).await?;
    wait_pending(&a.control,|s|s.confirmed==Some(Route::Direct)).await;
    wait_pending(&b.control,|s|s.confirmed==Some(Route::Direct)).await;
    b.control.hold_acks(false).await;
    let after=wait_pending(&a.control,|s|s.pending_frames==0).await;
    assert!(after.direct_frames>0&&after.replayed>0&&after.relay_alive);
    assert!(wait_pending(&b.control,|s|s.duplicate>0).await.duplicate>0);
    assert!(b.app.next_timeout(40).await.is_none());
    transfer(&mut a.app,&mut b.app,key_message(false)).await;
    transfer(&mut b.app,&mut a.app,delay_message(91)).await;
    // Controlled failure of the new route; the original lane and cipher survive.
    a.control.drop_lane(Route::Direct).await;
    wait_pending(&a.control,|s|s.confirmed==Some(Route::Relay)&&s.epoch==2).await;
    wait_pending(&b.control,|s|s.confirmed==Some(Route::Relay)&&s.epoch==2).await;
    transfer(&mut a.app,&mut b.app,delay_message(92)).await;
    transfer(&mut b.app,&mut a.app,clipboard_message(48*1024,99)).await;
    assert!(a.app.is_secured()&&b.app.is_secured());
    stop(a,b).await;
    drop(controller_owner);drop(host_owner);
    Ok(())
}
}

#[tokio::test]
async fn automatic_two_sided_commit_and_fallback_after_one_side_loses_direct(){
    let (mut a,mut b)=endpoints_coordinated(random_id(),None,true).await;
    use crate::zzlink::session_diagnostics::{Trace,Role,Protocol,Stage};
    let rows=Arc::new(std::sync::Mutex::new(Vec::new()));
    for (handle,role) in [(&a.control,Role::Controller),(&b.control,Role::Controlled)] {
        let output=rows.clone();
        let trace=Trace::new(role,Arc::new(move|r|{output.lock().unwrap().push(serde_json::to_value(r).unwrap());true})).unwrap();
        trace.emit(Protocol::TcpRelay,Stage::Authorized,0,None);
        handle.set_trace(trace);
    }
    transfer(&mut a.app,&mut b.app,key_message(true)).await;
    let (d1,d2)=physical_pair().await;
    a.control.attach(d1).await.unwrap();
    // One-sided attachment cannot change the actual route.
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(a.control.confirmed_route().await,Some(Route::Relay));
    assert_eq!(b.control.confirmed_route().await,Some(Route::Relay));
    b.control.attach(d2).await.unwrap();
    wait_pending(&a.control,|s|s.confirmed==Some(Route::Direct)).await;
    wait_pending(&b.control,|s|s.confirmed==Some(Route::Direct)).await;
    transfer(&mut a.app,&mut b.app,key_message(false)).await;
    transfer(&mut b.app,&mut a.app,clipboard_message(64*1024,19)).await;
    a.control.drop_lane(Route::Direct).await;
    wait_pending(&a.control,|s|s.confirmed==Some(Route::Relay)&&s.epoch==2).await;
    wait_pending(&b.control,|s|s.confirmed==Some(Route::Relay)&&s.epoch==2).await;
    transfer(&mut a.app,&mut b.app,delay_message(3)).await;
    transfer(&mut b.app,&mut a.app,delay_message(4)).await;
    {let rows=rows.lock().unwrap();for role in ["controller","controlled"]{
        assert_eq!(rows.iter().filter(|r|r["role"]==role&&r["stage"]=="confirmed_route"&&r["protocol"]=="web_rtc").count(),1);
        assert_eq!(rows.iter().filter(|r|r["role"]==role&&r["stage"]=="relay_fallback"&&r["protocol"]=="tcp_relay").count(),1);
    }}
    stop(a,b).await;
}
#[tokio::test]
async fn owner_revocation_retains_existing_relay_and_rejects_new_lane(){
    let (mut a,mut b)=endpoints_coordinated(random_id(),None,true).await;
    a.control.revoke();
    let (d1,d2)=physical_pair().await;
    assert!(a.control.attach(d1).await.is_err());
    let _=b.control.attach(d2).await;
    transfer(&mut a.app,&mut b.app,delay_message(99)).await;
    assert_eq!(a.control.confirmed_route().await,Some(Route::Relay));
    stop(a,b).await;
}

#[cfg(feature="zzlink-quic-experimental")]
#[tokio::test]
async fn ice_quic_real_owner_commit_and_fallback(){
    for v6 in [false,true]{
        let RealRtcFixture{mut a,mut b,controller_owner,host_owner,hint:_}=start_real_rtc_fixture().await.unwrap();
        crate::zzlink::owner_control::fixture_ice_quic_attach(&controller_owner,&host_owner,&mut a.app,&mut b.app,false,v6).await.unwrap();
        wait_pending(&a.control,|s|s.confirmed==Some(Route::Direct)&&s.direct_quic).await;
        wait_pending(&b.control,|s|s.confirmed==Some(Route::Direct)&&s.direct_quic).await;
        b.control.hold_acks(false).await;
        transfer(&mut a.app,&mut b.app,key_message(false)).await;
        transfer(&mut b.app,&mut a.app,delay_message(141)).await;
        a.control.drop_lane(Route::Direct).await;
        wait_pending(&a.control,|s|s.confirmed==Some(Route::Relay)&&s.epoch==2).await;
        wait_pending(&b.control,|s|s.confirmed==Some(Route::Relay)&&s.epoch==2).await;
        transfer(&mut a.app,&mut b.app,delay_message(142)).await;
        stop(a,b).await;drop(controller_owner);drop(host_owner);
    }
}
#[cfg(feature="zzlink-quic-experimental")]
#[tokio::test]
async fn ice_quic_forged_owner_offer_retains_relay(){
    let RealRtcFixture{mut a,mut b,controller_owner,host_owner,hint:_}=start_real_rtc_fixture().await.unwrap();
    assert!(crate::zzlink::owner_control::fixture_ice_quic_attach(&controller_owner,&host_owner,&mut a.app,&mut b.app,true,false).await.is_err());
    b.control.hold_acks(false).await;
    assert!(!a.control.snapshot().await.direct_alive);
    assert!(!b.control.snapshot().await.direct_alive);
    transfer(&mut a.app,&mut b.app,key_message(false)).await;
    transfer(&mut b.app,&mut a.app,delay_message(94)).await;
    stop(a,b).await;drop(controller_owner);drop(host_owner);
}
#[cfg(feature="zzlink-quic-experimental")]
#[tokio::test]
async fn signed_quic_real_owner_commit_and_fallback(){
    let RealRtcFixture{mut a,mut b,controller_owner,host_owner,hint:_}=start_real_rtc_fixture().await.unwrap();
    crate::zzlink::owner_control::fixture_quic_attach(&controller_owner,&host_owner,&mut a.app,&mut b.app,false).await.unwrap();
    wait_pending(&a.control,|s|s.confirmed==Some(Route::Direct)&&s.direct_quic).await;
    wait_pending(&b.control,|s|s.confirmed==Some(Route::Direct)&&s.direct_quic).await;
    // The real QUIC and retained TCP relay both deliver authenticated,
    // numbered RTT samples before the established route is interrupted.
    wait_pending(&a.control,|s|s.quic_quality.0>0&&s.quic_quality.1>0).await;
    b.control.hold_acks(false).await;
    let after=wait_pending(&a.control,|s|s.pending_frames==0).await;
    assert!(after.direct_frames>0&&after.replayed>0&&after.relay_alive);
    assert!(wait_pending(&b.control,|s|s.duplicate>0).await.duplicate>0);
    assert!(b.app.next_timeout(40).await.is_none());
    transfer(&mut a.app,&mut b.app,key_message(false)).await;
    transfer(&mut b.app,&mut a.app,delay_message(91)).await;
    transfer(&mut a.app,&mut b.app,clipboard_message(64*1024,117)).await;
    a.control.drop_lane(Route::Direct).await;
    wait_pending(&a.control,|s|s.confirmed==Some(Route::Relay)&&s.epoch==2).await;
    wait_pending(&b.control,|s|s.confirmed==Some(Route::Relay)&&s.epoch==2).await;
    transfer(&mut a.app,&mut b.app,delay_message(92)).await;
    transfer(&mut b.app,&mut a.app,clipboard_message(48*1024,99)).await;
    assert!(a.app.is_secured()&&b.app.is_secured());
    // Actual second authenticated candidate, fresh socket and TLS channel,
    // same original owner/relay/logical app. No second login.
    crate::zzlink::owner_control::fixture_quic_attach(&controller_owner,&host_owner,&mut a.app,&mut b.app,false).await.unwrap();
    wait_pending(&a.control,|s|s.confirmed==Some(Route::Direct)&&s.epoch==3&&s.direct_quic).await;
    wait_pending(&b.control,|s|s.confirmed==Some(Route::Direct)&&s.epoch==3&&s.direct_quic).await;
    transfer(&mut a.app,&mut b.app,delay_message(112)).await;
    a.control.drop_lane(Route::Direct).await;
    wait_pending(&a.control,|s|s.confirmed==Some(Route::Relay)&&s.epoch==4).await;
    wait_pending(&b.control,|s|s.confirmed==Some(Route::Relay)&&s.epoch==4).await;
    transfer(&mut b.app,&mut a.app,key_message(true)).await;
    assert!(a.app.is_secured()&&b.app.is_secured());
    stop(a,b).await;
    drop(controller_owner);drop(host_owner);
}
#[cfg(feature="zzlink-quic-experimental")]
#[tokio::test]
async fn signed_quic_forged_offer_keeps_original_relay(){
    let RealRtcFixture{mut a,mut b,controller_owner,host_owner,hint:_}=start_real_rtc_fixture().await.unwrap();
    assert!(crate::zzlink::owner_control::fixture_quic_attach(&controller_owner,&host_owner,&mut a.app,&mut b.app,true).await.is_err());
    b.control.hold_acks(false).await;
    assert!(!a.control.snapshot().await.direct_alive);
    assert!(!b.control.snapshot().await.direct_alive);
    transfer(&mut a.app,&mut b.app,key_message(false)).await;
    transfer(&mut b.app,&mut a.app,delay_message(94)).await;
    stop(a,b).await;
    drop(controller_owner);drop(host_owner);
}

#[cfg(feature="zzlink-quic-experimental")]
#[tokio::test]
async fn measured_slow_direct_lane_returns_to_healthy_relay_without_losing_data(){
    hbb_common::sodiumoxide::init().unwrap();
    // Actual framed delayed transport simulating a poor direct path. The
    // separate signed_quic test proves the real QUIC transport; this fixture
    // isolates quality policy and cutover with physically delayed byte reads.
    let (mut a,mut b)=endpoints_coordinated(random_id(),None,true).await;
    let (left,pipe_l)=tokio::io::duplex(128*1024);
    let (right,pipe_r)=tokio::io::duplex(128*1024);
    let (rl,wl)=tokio::io::split(pipe_l);
    let (rr,wr)=tokio::io::split(pipe_r);
    async fn delayed(mut r:impl AsyncRead+Unpin,mut w:impl AsyncWrite+Unpin){
        let mut data=[0u8;8192];
        loop{
            let Ok(n)=r.read(&mut data).await else{break;};
            if n==0{break;}
            tokio::time::sleep(Duration::from_millis(120)).await;
            if w.write_all(&data[..n]).await.is_err(){break;}
        }
    }
    let t1=tokio::spawn(delayed(rl,wr));let t2=tokio::spawn(delayed(rr,wl));
    let addr="127.0.0.1:0".parse().unwrap();
    let mut left=Stream::Tcp(FramedStream::from(left,addr));
    let mut right=Stream::Tcp(FramedStream::from(right,addr));
    secure_pair(&mut left,&mut right);
    a.control.attach_transport(left,true).await.unwrap();
    b.control.attach_transport(right,true).await.unwrap();
    wait_pending(&a.control,|s|s.confirmed==Some(Route::Direct)).await;
    // User payload must work on the delayed candidate before quality decides.
    transfer(&mut a.app,&mut b.app,key_message(false)).await;
    // The driver, not the test, initiates coordinated fallback based on the
    // actual numbered direct/relay roundtrip times.
    let result=timeout(Duration::from_secs(12),async{
        loop{
            let s=a.control.snapshot().await;
            if s.confirmed==Some(Route::Relay)&&s.epoch==2{return s;}
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }).await.expect("quality policy did not return to relay");
    assert!(result.quic_quality.0>=150 && result.quic_quality.1<100);
    assert!(result.relay_alive);
    wait_pending(&b.control,|s|s.confirmed==Some(Route::Relay)&&s.epoch==2).await;
    transfer(&mut a.app,&mut b.app,clipboard_message(32*1024,82)).await;
    assert!(a.app.is_secured()&&b.app.is_secured());
    stop(a,b).await;t1.abort();t2.abort();
}


#[cfg(feature="zzlink-quic-experimental")]
#[tokio::test]
async fn matrix_crossed_pair_and_mixed_peers_commit_real_owner(){
    // No cross pair is reachable by the old matching-slot strategy.
    // Verify bilateral matrix and both mixed capability permutations.
    for (controller_matrix,host_matrix) in [(true,true),(true,false),(false,true)]{
        let RealRtcFixture{mut a,mut b,controller_owner,host_owner,hint:_}=start_real_rtc_fixture().await.unwrap();
        crate::zzlink::owner_control::fixture_quic_attach_mode(&controller_owner,&host_owner,&mut a.app,&mut b.app,false,controller_matrix,host_matrix).await.unwrap();
        wait_pending(&a.control,|s|s.confirmed==Some(Route::Direct)&&s.direct_quic).await;
        wait_pending(&b.control,|s|s.confirmed==Some(Route::Direct)&&s.direct_quic).await;
        b.control.hold_acks(false).await;
        transfer(&mut a.app,&mut b.app,key_message(false)).await;
        transfer(&mut b.app,&mut a.app,delay_message(141)).await;
        a.control.drop_lane(Route::Direct).await;
        wait_pending(&a.control,|s|s.confirmed==Some(Route::Relay)&&s.epoch==2).await;
        wait_pending(&b.control,|s|s.confirmed==Some(Route::Relay)&&s.epoch==2).await;
        transfer(&mut b.app,&mut a.app,clipboard_message(16*1024,19)).await;
        stop(a,b).await;
        drop(controller_owner);drop(host_owner);
    }
}

#[cfg(feature="zzlink-quic-experimental")]
#[tokio::test]
async fn parallel_real_encrypted_lanes_choose_only_the_host_reserved_owner(){
    let RealRtcFixture{mut a,mut b,controller_owner,host_owner,hint:_}=start_real_rtc_fixture().await.unwrap();
    // The common fixture intentionally withholds ACKs to test replay. Two
    // full setup exchanges would fill the fixed window. Drain without
    // changing the product window or timeout; this case tests arbitration.
    b.control.hold_acks(false).await;
    wait_pending(&a.control,|s|s.pending_frames==0).await;
    crate::zzlink::owner_control::fixture_race_attach(&controller_owner,&host_owner,&mut a.app,&mut b.app).await.unwrap();
    wait_pending(&a.control,|s|s.confirmed==Some(Route::Direct)&&s.direct_quic&&s.epoch==1).await;
    wait_pending(&b.control,|s|s.confirmed==Some(Route::Direct)&&s.direct_quic&&s.epoch==1).await;
    b.control.hold_acks(false).await;
    transfer(&mut a.app,&mut b.app,key_message(false)).await;
    transfer(&mut b.app,&mut a.app,delay_message(141)).await;
    a.control.drop_lane(Route::Direct).await;
    wait_pending(&a.control,|s|s.confirmed==Some(Route::Relay)&&s.epoch==2).await;
    wait_pending(&b.control,|s|s.confirmed==Some(Route::Relay)&&s.epoch==2).await;
    transfer(&mut b.app,&mut a.app,clipboard_message(16*1024,31)).await;
    stop(a,b).await;drop(controller_owner);drop(host_owner);
}


#[cfg(feature="zzlink-quic-experimental")]
#[tokio::test]
async fn real_rtc_and_quic_race_only_one_owner_commits_in_either_order(){
    for quic_wins in [false,true]{
        let RealRtcFixture{mut a,mut b,controller_owner,host_owner,hint:_}=start_real_rtc_fixture().await.unwrap();
        b.control.hold_acks(false).await;
        wait_pending(&a.control,|s|s.pending_frames==0).await;
        crate::zzlink::owner_control::fixture_mixed_real_race(&controller_owner,&host_owner,&mut a.app,&mut b.app,quic_wins).await.unwrap();
        wait_pending(&a.control,|s|s.confirmed==Some(Route::Direct)&&s.direct_quic==quic_wins&&s.epoch==1).await;
        wait_pending(&b.control,|s|s.confirmed==Some(Route::Direct)&&s.direct_quic==quic_wins&&s.epoch==1).await;
        transfer(&mut a.app,&mut b.app,key_message(true)).await;
        transfer(&mut b.app,&mut a.app,delay_message(141)).await;
        a.control.drop_lane(Route::Direct).await;
        wait_pending(&a.control,|s|s.confirmed==Some(Route::Relay)&&s.epoch==2).await;
        wait_pending(&b.control,|s|s.confirmed==Some(Route::Relay)&&s.epoch==2).await;
        transfer(&mut a.app,&mut b.app,clipboard_message(24*1024,31)).await;
        stop(a,b).await;drop(controller_owner);drop(host_owner);
    }
}


// A constrained real async byte pipe deterministically exposes the old
// whole-lane send/receive serialization under simultaneous writes. The new
// lane must keep both encrypted directions moving with identical framing.
#[cfg(feature="zzlink-quic-experimental")]
#[tokio::test]
async fn quic_lane_full_duplex_releases_simultaneous_backpressure() {
    hbb_common::sodiumoxide::init().unwrap();
    fn pair()->(Stream,Stream) {
        let (a,b)=tokio::io::duplex(512);
        let addr="127.0.0.1:0".parse().unwrap();
        let mut a=Stream::Tcp(FramedStream::from(AppPipe{io:a,closed:None},addr));
        let mut b=Stream::Tcp(FramedStream::from(AppPipe{io:b,closed:None},addr));
        secure_pair(&mut a,&mut b);
        (a,b)
    }
    // Exact legacy lane under the same byte buffer and encrypted writes.
    let (a,b)=pair();
    let mut a=Lane::spawn(a);
    let mut b=Lane::spawn(b);
    a.tx.try_send(vec![17;CHUNK]).unwrap();
    b.tx.try_send(vec![71;CHUNK]).unwrap();
    assert!(timeout(Duration::from_millis(250),async{
        tokio::join!(a.rx.recv(),b.rx.recv())
    }).await.is_err(),"legacy whole-lane backpressure must reproduce");
    drop(a);drop(b);
    let (a,b)=pair();
    let mut a=Lane::spawn_quic(a);
    let mut b=Lane::spawn_quic(b);
    let start=Instant::now();
    for round in 0..4u8 {
        let a_data=vec![round.wrapping_add(17);CHUNK];
        let b_data=vec![round.wrapping_add(71);CHUNK];
        a.tx.try_send(a_data.clone()).unwrap();
        b.tx.try_send(b_data.clone()).unwrap();
        let (from_b,from_a)=timeout(Duration::from_millis(900),async{
            tokio::join!(a.rx.recv(),b.rx.recv())
        }).await.expect("both directions progress before deadline");
        assert_eq!(from_b.unwrap().unwrap().as_ref(),b_data.as_slice());
        assert_eq!(from_a.unwrap().unwrap().as_ref(),a_data.as_slice());
    }
    println!("Legacy blocked at 250ms; QUIC full-duplex transferred {} encrypted bytes in {}ms",8*CHUNK,start.elapsed().as_millis());
}


#[cfg(feature="zzlink-quic-experimental")]
#[tokio::test]
async fn quic_full_duplex_wire_compatible_and_sessions_isolated() {
    hbb_common::sodiumoxide::init().unwrap();
    let (left1,right1)=physical_pair().await;
    let (left2,right2)=physical_pair().await;
    // Original framing/encryption interoperates with old peers. These two
    // independent physical sessions model isolation, not WAN NAT admission.
    let mut a1=Lane::spawn_quic(left1);
    let mut b1=Lane::spawn(right1);
    let mut a2=Lane::spawn_quic(left2);
    let mut b2=Lane::spawn_quic(right2);
    for round in 0..4u8 {
        let payload=|id:u8|vec![round.wrapping_add(id);CHUNK];
        let expected=[payload(1),payload(33),payload(65),payload(97)];
        a1.tx.try_send(expected[0].clone()).unwrap();
        b1.tx.try_send(expected[1].clone()).unwrap();
        a2.tx.try_send(expected[2].clone()).unwrap();
        b2.tx.try_send(expected[3].clone()).unwrap();
        let (p1,p2,p3,p4)=timeout(Duration::from_secs(2),async{
            tokio::join!(b1.rx.recv(),a1.rx.recv(),b2.rx.recv(),a2.rx.recv())
        }).await.unwrap();
        for (received,original) in [p1,p2,p3,p4].into_iter().zip(expected){
            assert_eq!(received.unwrap().unwrap().as_ref(),original.as_slice());
        }
    }
    drop(a1);drop(b1);
    let message=vec![0x91;CHUNK];
    a2.tx.try_send(message.clone()).unwrap();
    assert_eq!(timeout(Duration::from_secs(1),b2.rx.recv()).await.unwrap().unwrap().unwrap().as_ref(),message.as_slice());
}


#[cfg(feature="zzlink-ice-quic-experimental")]
#[tokio::test]
async fn concurrent_real_ice_quic_owners_share_host_registry_without_interference() {
    // Both independent authenticated owner sessions live in the same process
    // and owner registry. Actual ICE, mutual TLS and virtual application
    // admission are exercised concurrently; this is not a public NAT test.
    let (one,two)=tokio::join!(start_real_rtc_fixture(),start_real_rtc_fixture());
    let RealRtcFixture{a:mut a1,b:mut b1,controller_owner:c1,host_owner:h1,hint:_}=one.unwrap();
    let RealRtcFixture{a:mut a2,b:mut b2,controller_owner:c2,host_owner:h2,hint:_}=two.unwrap();
    let (r1,r2)=tokio::join!(
        crate::zzlink::owner_control::fixture_ice_quic_attach(&c1,&h1,&mut a1.app,&mut b1.app,false,false),
        crate::zzlink::owner_control::fixture_ice_quic_attach(&c2,&h2,&mut a2.app,&mut b2.app,false,false)
    );
    r1.unwrap();r2.unwrap();
    let direct=|s:Snapshot|s.confirmed==Some(Route::Direct)&&s.direct_quic;
    tokio::join!(
        wait_pending(&a1.control,direct),wait_pending(&b1.control,direct),
        wait_pending(&a2.control,direct),wait_pending(&b2.control,direct)
    );
    b1.control.hold_acks(false).await;
    b2.control.hold_acks(false).await;
    tokio::join!(
        transfer(&mut a1.app,&mut b1.app,clipboard_message(64*1024,27)),
        transfer(&mut a2.app,&mut b2.app,key_message(false))
    );
    tokio::join!(
        transfer(&mut b1.app,&mut a1.app,delay_message(401)),
        transfer(&mut b2.app,&mut a2.app,clipboard_message(48*1024,74))
    );
    a1.control.drop_lane(Route::Direct).await;
    wait_pending(&a1.control,|s|s.confirmed==Some(Route::Relay)&&s.epoch==2).await;
    stop(a1,b1).await;drop(c1);drop(h1);
    assert!(direct(a2.control.snapshot().await));
    assert!(direct(b2.control.snapshot().await));
    transfer(&mut a2.app,&mut b2.app,key_message(true)).await;
    transfer(&mut b2.app,&mut a2.app,delay_message(402)).await;
    stop(a2,b2).await;drop(c2);drop(h2);
}


#[cfg(feature="zzlink-quic-experimental")]
#[tokio::test]
async fn quic_silent_direct_replays_unacknowledged_input_to_verified_relay_early() {
    hbb_common::sodiumoxide::init().unwrap();
    let (mut a,mut b)=endpoints_coordinated(random_id(),None,true).await;
    let (left,pipe_l)=tokio::io::duplex(128*1024);
    let (right,pipe_r)=tokio::io::duplex(128*1024);
    let (rl,wl)=tokio::io::split(pipe_l);
    let (rr,wr)=tokio::io::split(pipe_r);
    let blocked=Arc::new(AtomicBool::new(false));
    async fn gate(mut r:impl AsyncRead+Unpin,mut w:impl AsyncWrite+Unpin,blocked:Arc<AtomicBool>){
        let mut data=[0u8;8192];
        loop{
            let Ok(n)=r.read(&mut data).await else{break;};
            if n==0{break;}
            if !blocked.load(Ordering::Acquire)&&w.write_all(&data[..n]).await.is_err(){break;}
        }
    }
    let t1=tokio::spawn(gate(rl,wr,blocked.clone()));
    let t2=tokio::spawn(gate(rr,wl,blocked.clone()));
    let addr="127.0.0.1:0".parse().unwrap();
    let mut left=Stream::Tcp(FramedStream::from(left,addr));
    let mut right=Stream::Tcp(FramedStream::from(right,addr));
    secure_pair(&mut left,&mut right);
    a.control.attach_transport(left,true).await.unwrap();
    b.control.attach_transport(right,true).await.unwrap();
    wait_pending(&a.control,|s|s.confirmed==Some(Route::Direct)&&s.quic_quality.1>0).await;
    wait_pending(&b.control,|s|s.confirmed==Some(Route::Direct)&&s.quic_quality.1>0).await;
    transfer(&mut a.app,&mut b.app,delay_message(17)).await;
    wait_pending(&a.control,|s|s.pending_frames==0).await;
    // Keep physical lane alive, but drop all direct bytes. The relay path
    // remains real and authenticated. Do not give the driver a drop command.
    blocked.store(true,Ordering::Release);
    let start=Instant::now();
    let input=key_message(true);
    a.app.send(&input).await.unwrap();
    let bytes=b.app.next_timeout(6500).await.expect("early verified-relay replay").unwrap();
    assert_eq!(Message::parse_from_bytes(&bytes).unwrap(),input);
    wait_pending(&a.control,|s|s.confirmed==Some(Route::Relay)&&s.epoch==2).await;
    wait_pending(&b.control,|s|s.confirmed==Some(Route::Relay)&&s.epoch==2).await;
    assert!(start.elapsed()<Duration::from_secs(7));
    println!("Silent direct input recovered via authenticated relay in {}ms",start.elapsed().as_millis());
    assert!(b.app.next_timeout(80).await.is_none());
    transfer(&mut b.app,&mut a.app,delay_message(18)).await;
    t1.abort();t2.abort();stop(a,b).await;
}

#[cfg(feature="zzlink-ice-quic-experimental")]
#[path="quic_recovery_lab.rs"]
mod quic_recovery_lab;

#[cfg(feature="zzlink-quic-experimental")]
#[path="quic_appflow_live_lab.rs"]
mod appflow_live;