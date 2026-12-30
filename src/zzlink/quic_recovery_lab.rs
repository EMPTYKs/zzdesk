//! Actual authenticated loopback ICE/QUIC owner recovery fixture.
/// This uses a test-only withheld delivery ACK, not a simulated RTT.
/// Both direct QUIC and the authenticated relay remain live initially.
use super::*;

#[tokio::test]
async fn real_quic_ack_stall_with_live_reverse_traffic_falls_back_without_duplicate() {
    let RealRtcFixture{mut a,mut b,controller_owner,host_owner,hint:_}=start_real_rtc_fixture().await.unwrap();
    crate::zzlink::owner_control::fixture_ice_quic_attach(&controller_owner,&host_owner,&mut a.app,&mut b.app,false,false).await.unwrap();
    wait_pending(&a.control,|s|s.confirmed==Some(Route::Direct)&&s.direct_quic).await;
    wait_pending(&b.control,|s|s.confirmed==Some(Route::Direct)&&s.direct_quic).await;
    b.control.hold_acks(false).await;
    wait_pending(&a.control,|s|s.pending_frames==0).await;
    wait_pending(&a.control,|s|s.quic_quality.0>0&&s.quic_quality.1>0).await;

    // Delivery to the original logical app succeeds; only its cumulative
    // outbound ACK is held. The reverse direction continues carrying
    // actual encrypted application frames, so receive-liveness alone
    // cannot detect this failure and the QUIC lane is not dead.
    b.control.hold_acks(true).await;
    let before=a.control.snapshot().await;
    transfer(&mut a.app,&mut b.app,key_message(false)).await;
    wait_pending(&a.control,|s|s.pending_frames>0).await;
    let started=Instant::now();
    let mut reverse_frames=0;
    while started.elapsed()<Duration::from_millis(6500) {
        if a.control.snapshot().await.confirmed==Some(Route::Relay){break;}
        transfer(&mut b.app,&mut a.app,delay_message(1000+reverse_frames)).await;
        reverse_frames+=1;
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert!(reverse_frames>4,"reverse application traffic was not exercised");
    let a_relay=wait_pending(&a.control,|s|s.confirmed==Some(Route::Relay)&&s.epoch==2).await;
    let b_relay=wait_pending(&b.control,|s|s.confirmed==Some(Route::Relay)&&s.epoch==2).await;
    assert!(started.elapsed()<Duration::from_secs(7),"fallback did not occur before the old hard liveness cutoff");
    assert!(a_relay.replayed>before.replayed);
    // The previously delivered input was replayed only at transport level
    // and suppressed by the existing next_recv sequence at the app pipe.
    assert!(b_relay.duplicate>0||wait_pending(&b.control,|s|s.duplicate>0).await.duplicate>0);
    b.control.hold_acks(false).await;
    wait_pending(&a.control,|s|s.pending_frames==0).await;
    assert!(b.app.next_timeout(100).await.is_none(),"duplicate logical input delivered");
    transfer(&mut a.app,&mut b.app,key_message(true)).await;
    transfer(&mut b.app,&mut a.app,delay_message(9001)).await;
    println!("Authenticated loopback QUIC ACK-stall recovery in {}ms; {} live reverse frames; duplicate suppressed",
        started.elapsed().as_millis(),reverse_frames);
    stop(a,b).await;drop(controller_owner);drop(host_owner);
}
