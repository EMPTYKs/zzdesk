//! Actual authenticated virtual owner + real mTLS /4 class lane + live
//! common Stream adapter integration. No global settings, public network,
//! installed clients or service deployment.
use super::*;
use crate::zzlink::{OwnerFlow,appflow_wire_from_message};
use crate::zzlink::quic_candidate::{appflow_lane::fixture_pair,appflow_v4::{N,adapter::{Path,RoutePermit},runtime::CarrierBridge}};

async fn attach_v4(f:&mut RealRtcFixture,v4:bool){
    let (left,right,lt,rt,expected)=fixture_pair(f.hint,v4,v4,true).await.unwrap();
    assert_eq!(expected,v4);
    crate::zzlink::owner_control::fixture_appflow_attach(&f.controller_owner,left,right,lt,rt).await.unwrap();
    wait_pending(&f.a.control,|s|s.confirmed==Some(Route::Direct)&&s.direct_quic&&s.direct_appflow==v4).await;
    wait_pending(&f.b.control,|s|s.confirmed==Some(Route::Direct)&&s.direct_quic&&s.direct_appflow==v4).await;
}
async fn next_msg(app:&mut Stream)->Message{
    Message::parse_from_bytes(&timeout(Duration::from_secs(5),app.next()).await.unwrap().unwrap().unwrap()).unwrap()
}
async fn accept(app:&mut Stream){app.accept_appflow_message().await.unwrap();}

async fn start_flow(f:&mut RealRtcFixture)->(OwnerFlow,OwnerFlow){
    attach_v4(f,true).await;
    f.b.control.hold_acks(false).await;
    wait_pending(&f.a.control,|s|s.pending_frames==0).await;
    // Nonempty unequal history before either directional OFFER marker.
    transfer(&mut f.a.app,&mut f.b.app,key_message(true)).await;
    transfer(&mut f.b.app,&mut f.a.app,delay_message(201)).await;
    let mut a=OwnerFlow::controller_begin_mode(&mut f.a.app,f.a.control.clone(),f.controller_owner.appflow_context().unwrap()).await.unwrap().unwrap();
    // Controller sends a legitimate old message AFTER its marker while
    // host response is still pending. This must count exactly once.
    let old_after=key_message(false);
    f.a.app.send(&old_after).await.unwrap();
    let offer=next_msg(&mut f.b.app).await;
    let wire=appflow_wire_from_message(&offer).unwrap();
    // Host sends old message BEFORE its response marker. Controller must
    // process/accept this without counting it in the new baseline.
    let old_before=delay_message(202);
    f.b.app.send(&old_before).await.unwrap();
    let mut b=OwnerFlow::host_accept_mode(&mut f.b.app,f.b.control.clone(),f.host_owner.appflow_context().unwrap(),wire).await.unwrap().unwrap();
    // Offer was read before installing host observer; its acceptance is a
    // harmless no-op, never an invented app delivery.
    accept(&mut f.b.app).await;
    assert_eq!(next_msg(&mut f.a.app).await,old_before);accept(&mut f.a.app).await;
    let response=next_msg(&mut f.a.app).await;a.on_wire(appflow_wire_from_message(&response).unwrap()).unwrap();accept(&mut f.a.app).await;
    assert_eq!(next_msg(&mut f.b.app).await,old_after);accept(&mut f.b.app).await;
    // Hold a reliable app message while negotiating; it must not escape
    // old framing before both sides activate.
    let held=key_message(true);f.a.app.send(&held).await.unwrap();
    let mut held_seen=false;
    timeout(Duration::from_secs(12),async{
        loop{
            a.drive(&mut f.a.app).await.unwrap();b.drive(&mut f.b.app).await.unwrap();
            if !a.pending()&&!b.pending(){break;}
            tokio::select!{
                x=f.a.app.next()=>{
                    let m=Message::parse_from_bytes(&x.unwrap().unwrap()).unwrap();
                    a.on_wire(appflow_wire_from_message(&m).unwrap()).unwrap();
                    accept(&mut f.a.app).await;
                }
                x=f.b.app.next()=>{
                    let m=Message::parse_from_bytes(&x.unwrap().unwrap()).unwrap();
                    if let Some(w)=appflow_wire_from_message(&m){b.on_wire(w).unwrap();}
                    else{assert_eq!(m,held);assert!(!held_seen);held_seen=true;}
                    accept(&mut f.b.app).await;
                }
                _=tokio::time::sleep(Duration::from_millis(5))=>{}
            }
        }
    }).await.unwrap();
    assert!(f.a.app.appflow_installed()&&f.b.app.appflow_installed());
    if !held_seen{assert_eq!(next_msg(&mut f.b.app).await,held);accept(&mut f.b.app).await;}
    (a,b)
}
fn file_message_size(bytes:usize,value:u8)->Message{
    let mut block=base::message_proto::FileTransferBlock::new();block.id=1;block.data=vec![value;bytes].into();
    let mut fr=base::message_proto::FileResponse::new();fr.set_block(block);let mut msg=Message::new();msg.set_file_response(fr);msg
}
fn file_message()->Message{file_message_size(256*1024,9)}
fn media_video()->Message{
    let mut f=base::message_proto::EncodedVideoFrame::new();f.data=vec![7;256*1024].into();
    let mut frames=base::message_proto::EncodedVideoFrames::new();frames.frames.push(f);
    let mut vf=base::message_proto::VideoFrame::new();vf.set_h264s(frames);
    let mut m=Message::new();m.set_video_frame(vf);m
}
fn media_audio()->Message{
    let mut f=base::message_proto::AudioFrame::new();f.data=vec![5;512].into();
    let mut m=Message::new();m.set_audio_frame(f);m
}async fn exchange(a:&mut Stream,b:&mut Stream,m:Message){
    a.send(&m).await.unwrap();assert_eq!(next_msg(b).await,m);accept(b).await;
}
#[tokio::test]
async fn appflow_v4_live_owner_marker_activation_input_stall_recovery_and_shared_direct(){
    let mut f=start_real_rtc_fixture().await.unwrap();
    let (a_flow,b_flow)=start_flow(&mut f).await;
    wait_pending(&f.a.control,|s|s.quic_quality.0>0&&s.quic_quality.1>0).await;
    // Physically stop the host File stream consumer, not its application
    // handler or the whole QUIC connection. Bounded independent receive
    // queue and actual QUIC flow credit exhaust while control/input/media
    // still pass through the same live typed Stream handler acceptance.
    f.b.control.fixture_hold_appflow_file(true).await;
    let f1=file_message_size(1920*1024,1);let f2=file_message_size(1920*1024,2);
    f.a.app.send(&f1).await.unwrap();f.a.app.send(&f2).await.unwrap();
    for n in 0..8{
        exchange(&mut f.a.app,&mut f.b.app,delay_message(250+n)).await;
        exchange(&mut f.a.app,&mut f.b.app,key_message(n%2==0)).await;
        exchange(&mut f.a.app,&mut f.b.app,media_audio()).await;
        exchange(&mut f.a.app,&mut f.b.app,media_video()).await;
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let stalled=f.a.control.snapshot().await;
    assert_eq!(stalled.confirmed,Some(Route::Direct));
    assert!(stalled.appflow_file_queue>0,"File did not reach sustained physical queue backpressure");
    f.b.control.fixture_hold_appflow_file(false).await;
    assert_eq!(next_msg(&mut f.b.app).await,f1);accept(&mut f.b.app).await;
    assert_eq!(next_msg(&mut f.b.app).await,f2);accept(&mut f.b.app).await;    // File delivery outstanding without app acceptance is NOT interaction
    // stall evidence. Reverse interactive media/probes continue.
    let file=file_message();f.a.app.send(&file).await.unwrap();assert_eq!(next_msg(&mut f.b.app).await,file);
    for n in 0..8{
        exchange(&mut f.b.app,&mut f.a.app,delay_message(300+n)).await;
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert_eq!(f.a.control.snapshot().await.confirmed,Some(Route::Direct));
    accept(&mut f.b.app).await;
    let up=key_message(false);f.a.app.send(&up).await.unwrap();assert_eq!(next_msg(&mut f.b.app).await,up);
    // Hold Input application acceptance while other direction remains
    // alive and the retained authenticated relay is measured healthy.
    for n in 0..10{
        exchange(&mut f.b.app,&mut f.a.app,delay_message(400+n)).await;
        if f.a.control.snapshot().await.confirmed==Some(Route::Relay){break;}
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
    wait_pending(&f.a.control,|s|s.confirmed==Some(Route::Relay)&&s.epoch==2).await;
    wait_pending(&f.b.control,|s|s.confirmed==Some(Route::Relay)&&s.epoch==2).await;
    // Original Input token accepted after physical fallback, no repeated
    // key event/application login or ciphertext counter reset.
    accept(&mut f.b.app).await;
    assert!(f.b.app.next_timeout(50).await.is_none());
    exchange(&mut f.a.app,&mut f.b.app,key_message(true)).await;
    // Next /3 authenticated direct lane is a shared physical carrier, not
    // 5-lane QoS. The activated logical v4 session remains intact.
    attach_v4(&mut f,false).await;
    wait_pending(&f.a.control,|s|s.confirmed==Some(Route::Direct)&&s.epoch==3).await;
    exchange(&mut f.a.app,&mut f.b.app,clipboard_message(48*1024,81)).await;
    assert!(f.a.app.is_secured()&&f.b.app.is_secured());
    drop(a_flow);drop(b_flow);stop(f.a,f.b).await;
}

#[tokio::test]
async fn appflow_v4_live_owner_late_offer_response_bilateral_abort(){
    let mut f=start_real_rtc_fixture().await.unwrap();attach_v4(&mut f,true).await;
    f.b.control.hold_acks(false).await;
    let mut a=OwnerFlow::controller_begin_mode(&mut f.a.app,f.a.control.clone(),f.controller_owner.appflow_context().unwrap()).await.unwrap().unwrap();
    let offer=next_msg(&mut f.b.app).await;
    // Expire controller while host response hasn't been sent. It MUST
    // remain in observer/held mode and send authenticated stop.
    a.fixture_expire();a.drive(&mut f.a.app).await.unwrap();
    assert!(f.a.app.appflow_installed());
    let held=key_message(true);f.a.app.send(&held).await.unwrap();
    let mut b=OwnerFlow::host_accept_mode(&mut f.b.app,f.b.control.clone(),f.host_owner.appflow_context().unwrap(),
        appflow_wire_from_message(&offer).unwrap()).await.unwrap().unwrap();
    accept(&mut f.b.app).await;
    let stop_wire=next_msg(&mut f.b.app).await;
    b.on_wire(appflow_wire_from_message(&stop_wire).unwrap()).unwrap();accept(&mut f.b.app).await;
    let response=next_msg(&mut f.a.app).await;a.on_wire(appflow_wire_from_message(&response).unwrap()).unwrap();accept(&mut f.a.app).await;
    let mut held_seen=false;
    timeout(Duration::from_secs(8),async{
        loop{
            a.drive(&mut f.a.app).await.unwrap();b.drive(&mut f.b.app).await.unwrap();
            if !a.pending()&&!b.pending(){break;}
            tokio::select!{
                x=f.a.app.next()=>{let m=Message::parse_from_bytes(&x.unwrap().unwrap()).unwrap();a.on_wire(appflow_wire_from_message(&m).unwrap()).unwrap();accept(&mut f.a.app).await;}
                x=f.b.app.next()=>{let m=Message::parse_from_bytes(&x.unwrap().unwrap()).unwrap();if let Some(w)=appflow_wire_from_message(&m){b.on_wire(w).unwrap();}else{assert_eq!(m,held);assert!(!held_seen);held_seen=true;}accept(&mut f.b.app).await;}
                _=tokio::time::sleep(Duration::from_millis(5))=>{}
            }
        }
    }).await.unwrap();
    assert!(!f.a.app.appflow_installed()&&!f.b.app.appflow_installed());
    // Held reliable message arrives in legacy framing only after signed
    // bilateral abort. No reconnect and no discarded key.
    if !held_seen{assert_eq!(next_msg(&mut f.b.app).await,held);accept(&mut f.b.app).await;}
    exchange(&mut f.b.app,&mut f.a.app,delay_message(99)).await;
    drop(a);drop(b);stop(f.a,f.b).await;
}
#[tokio::test]
async fn appflow_v4_live_owner_foreign_permit_rejected(){
    let mut one=start_real_rtc_fixture().await.unwrap();let mut two=start_real_rtc_fixture().await.unwrap();
    attach_v4(&mut one,true).await;attach_v4(&mut two,true).await;
    assert!(one.a.control.appflow_permit(two.hint).await.is_none());
    assert!(two.a.control.appflow_permit(one.hint).await.is_none());
    assert!(one.a.control.authorize(two.hint).is_err());
    let permit=RoutePermit::new(two.hint,one.a.control.snapshot().await.epoch,Path::Quic);
    let mut channels=Vec::new();for _ in 0..N{let (_tx,rx)=mpsc::channel(1);channels.push(rx);}
    let (inbound,_events)=mpsc::channel(1);let (_ht,health)=tokio::sync::watch::channel(None);
    let carrier=CarrierBridge{outbound:channels.try_into().ok().unwrap(),inbound,health};
    assert!(one.a.control.attach_appflow(permit,carrier).await.is_err());
    transfer(&mut one.a.app,&mut one.b.app,key_message(false)).await;
    stop(one.a,one.b).await;stop(two.a,two.b).await;
}
