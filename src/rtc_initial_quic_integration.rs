//! Explicit two-process, loopback-only interoperability test. The matching
//! test-only server Hub owns an ephemeral DB and synthetic enrolled keys;
//! WSS is terminated by a locally generated ephemeral CA/leaf TLS proxy.
use super::*;
use base::message_proto::{Message as AppMessage,TestDelay};

#[tokio::test(flavor="multi_thread",worker_threads=2)]
#[ignore="requires isolated loopback QA Hub, TLS proxy and ephemeral enrollment"]
async fn actual_initial_quic_signed_wss_server_and_application_kx()->ResultType<()>{
    let dir=std::path::PathBuf::from(std::env::var("ZZDESK_QA_INITIAL_DIR")?);
    let endpoint=std::env::var("ZZDESK_QA_INITIAL_ENDPOINT")?;
    let url=url::Url::parse(&endpoint)?;
    if url.scheme()!="wss"||url.host_str()!=Some("127.0.0.1")||url.path()!="/ws/rtc"{bail!("initial QA requires isolated loopback TLS");}
    if !dir.is_absolute()||!dir.file_name().and_then(|x|x.to_str()).is_some_and(|s|s.starts_with("initial-wss-fixture-")){bail!("invalid initial QA fixture");}
    let value:serde_json::Value=serde_json::from_slice(&std::fs::read(dir.join("ready.json"))?)?;
    let read=|k:&str|value[k].as_str().ok_or_else(||anyhow!("fixture field missing"));
    let raw_root=read("root")?.to_owned();
    let root=crate::get_rs_pk(&raw_root).ok_or_else(||anyhow!("bad fixture root"))?;
    let aid=read("controller_id")?.to_owned();let bid=read("controlled_id")?.to_owned();
    let cp=sign::PublicKey::from_slice(&hbb_common::base64::decode(read("controller_pk")?)?).ok_or_else(||anyhow!("bad controller key"))?;
    let tp=sign::PublicKey::from_slice(&hbb_common::base64::decode(read("controlled_pk")?)?).ok_or_else(||anyhow!("bad controlled key"))?;
    let cs=sign::SecretKey::from_slice(&hbb_common::base64::decode(read("controller_sk")?)?).ok_or_else(||anyhow!("bad controller secret"))?;
    let ts=sign::SecretKey::from_slice(&hbb_common::base64::decode(read("controlled_sk")?)?).ok_or_else(||anyhow!("bad controlled secret"))?;
    let mut host=Channel::connect_identity_with_cap(&endpoint,root,bid.clone(),tp,ts.clone(),CONTROLLED,CAP_DURATION|CAP_INITIAL_QUIC).await?;
    let mut ctrl=Channel::connect_identity_with_cap(&endpoint,root,aid,cp,cs,CONTROLLER,CAP_DURATION|CAP_INITIAL_QUIC).await?;
    let n=nonce();let frame=open(&mut ctrl,bid.clone(),n.clone())?;ctrl.send(frame).await?;
    let ai=timeout(Duration::from_secs(3),ctrl.recv()).await??;
    let bi=timeout(Duration::from_secs(3),host.recv()).await??;
    let mut c=invite(&ctrl,&ai,Some(&bid),Some(&n))?;
    let mut t=invite(&host,&bi,None,None)?;
    assert_eq!(c.id,t.id);
    let duration=Duration::from_secs(9);
    let (left,right)=timeout(duration,async{
        let mut left=InitialQuicSignal::new(&mut ctrl,&mut c);
        let mut right=InitialQuicSignal::new(&mut host,&mut t);
        tokio::try_join!(
            crate::zzlink::quic_candidate::negotiate_initial_ice(&mut left,true,duration,true),
            crate::zzlink::quic_candidate::negotiate_initial_ice(&mut right,false,duration,true)
        )
    }).await??;
    let (mut left,la)=left;let (mut right,ra)=right;assert!(la.ip().is_loopback()&&ra.ip().is_loopback());
    assert!(!left.is_secured()&&!right.is_secured());
    let (client,server)=tokio::join!(
        crate::client::Client::secure_connection(&bid,c.signed_id_pk.clone(),&raw_root,&mut left),
        crate::server::identity_handshake_with_identity(&mut right,true,bid.clone(),ts.0.to_vec(),tp.0.to_vec())
    );
    assert_eq!(client?,Some(tp.0.to_vec()));server?;
    assert!(left.is_secured()&&right.is_secured());
    let mut msg=AppMessage::new();msg.set_test_delay(TestDelay{time:812,..Default::default()});
    left.send(&msg).await?;
    let data=timeout(Duration::from_secs(3),right.next()).await?.ok_or_else(||anyhow!("fixture closed"))??;
    assert_eq!(AppMessage::parse_from_bytes(&data)?.test_delay().time,812);
    msg.set_test_delay(TestDelay{time:813,..Default::default()});right.send(&msg).await?;
    let data=timeout(Duration::from_secs(3),left.next()).await?.ok_or_else(||anyhow!("fixture closed"))??;
    assert_eq!(AppMessage::parse_from_bytes(&data)?.test_delay().time,813);
    let _=signal_send(&mut ctrl,&mut c,CLOSE,Bytes::new()).await;
    std::fs::write(dir.join("done"),b"verified signed WSS ICE mutually authenticated QUIC and app KX")?;
    Ok(())
}
