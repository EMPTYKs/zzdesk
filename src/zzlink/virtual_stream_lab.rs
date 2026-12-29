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
    let mut a=Stream::Tcp(FramedStream::from(AppPipe{io:a,closed:Some(close_a)},addr));
    let mut b=Stream::Tcp(FramedStream::from(AppPipe{io:b,closed:Some(close_b)},addr));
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
    let ta=tokio::spawn(driver_a.run(bridge_a,rx_a,closed_a));
    let tb=tokio::spawn(driver_b.run(bridge_b,rx_b,closed_b));
    (Endpoint{app:a,control:BridgeHandle(ac,auth_a),task:ta},Endpoint{app:b,control:BridgeHandle(bc,auth_b),task:tb})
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
