//! Explicit pre-application framing negotiation on an encrypted physical
//! Stream. This does not grant login or candidate admission authority.
use hbb_common::{
    anyhow::{anyhow,bail},
    sodiumoxide::{crypto::secretbox,randombytes},
    tokio::time::{timeout,Duration},
    ResultType,Stream,
};
pub(crate) const VERSION:u32=1;
const DOMAIN:&[u8]=b"ZZLink/Bootstrap/v1\0";
const DEADLINE:Duration=Duration::from_secs(3);
type Id=[u8;32];

/// Explicit independent opt-in. Older installations and users who only
/// enabled the earlier initial-route ZZLink experiment keep their old path.
fn requested(value:&str)->bool {value=="Y"}
pub(crate) fn production_available()->bool {
    requested(&crate::ui_interface::get_option(base::config::keys::OPTION_ALLOW_ZZLINK_MIGRATION))
}
pub(crate) fn host_requested()->bool {
    #[cfg(not(target_os="ios"))]
    {requested(&hbb_common::config::Config::get_option(base::config::keys::OPTION_ALLOW_ZZLINK_MIGRATION)) && crate::rtc_signaling::listener_enabled()}
    #[cfg(target_os="ios")]
    {false}
}
pub(crate) fn host_available()->bool{
    host_requested() && crate::rtc_signaling::handover_listener_ready()
}
pub(crate) fn controller_available()->bool{
    production_available()&&crate::get_webrtc_requested()&&!hbb_common::config::Config::is_proxy()
}
// QUIC uses the existing authenticated logical owner but has a wholly
// independent data path. Do not change the legacy RTC listener predicates.
pub(crate) fn host_owner_requested()->bool{
    #[cfg(feature="zzlink-quic-experimental")]
    if super::quic_candidate::host_enabled(){return true;}
    host_requested()
}
pub(crate) fn host_owner_available()->bool{
    #[cfg(feature="zzlink-quic-experimental")]
    if super::quic_candidate::host_enabled(){return true;}
    host_available()
}
pub(crate) fn controller_owner_available()->bool{
    #[cfg(feature="zzlink-quic-experimental")]
    if super::quic_candidate::controller_enabled(){return true;}
    controller_available()
}
pub(crate) fn selected(offered:u32,eligible:bool)->u32 {
    if offered==VERSION&&eligible {VERSION}else{0}
}
#[allow(dead_code)]
pub(crate) struct Prepared {
    pub session:Id,
    pub key:secretbox::Key,
    pub initiator:Id,
    pub responder:Id,
}
fn fresh()->Id {
    loop {let id:Id=randombytes::randombytes(32).try_into().unwrap();if id!=[0;32]{return id;}}
}
fn frame(kind:u8,fields:&[&[u8]])->Vec<u8> {
    let mut out=DOMAIN.to_vec();out.push(kind);
    for field in fields {out.extend_from_slice(field);}
    out
}
fn parse(wire:&[u8],kind:u8,n:usize)->ResultType<&[u8]> {
    if wire.len()!=DOMAIN.len()+1+n||!wire.starts_with(DOMAIN)||wire[DOMAIN.len()]!=kind {
        bail!("invalid ZZLink bootstrap frame");
    }
    Ok(&wire[DOMAIN.len()+1..])
}
async fn read(stream:&mut Stream)->ResultType<Vec<u8>>{
    Ok(stream.next().await.ok_or_else(||anyhow!("ZZLink bootstrap stream closed"))??.to_vec())
}
pub(crate) async fn host(stream:&mut Stream)->ResultType<Prepared>{
    if !stream.is_secured()||stream.is_webrtc(){bail!("ZZLink bootstrap requires encrypted non-RTC relay");}
    timeout(DEADLINE,async {
        let session=fresh();let responder=fresh();let key=secretbox::gen_key();
        stream.send_raw(frame(1,&[&session,&key.0,&responder])).await?;
        let wire=read(stream).await?;
        let payload=parse(&wire,2,96)?;
        let initiator:Id=payload[64..96].try_into()?;
        if payload[..32]!=session||payload[32..64]!=responder||initiator==[0;32]||initiator==responder{
            bail!("ZZLink bootstrap confirmation mismatch");
        }
        stream.send_raw(frame(3,&[&session,&initiator])).await?;
        Ok(Prepared{session,key,initiator,responder})
    }).await?
}
pub(crate) async fn controller(stream:&mut Stream)->ResultType<Prepared>{
    if !stream.is_secured()||stream.is_webrtc(){bail!("ZZLink bootstrap requires encrypted non-RTC relay");}
    timeout(DEADLINE,async {
        let wire=read(stream).await?;
        let payload=parse(&wire,1,96)?;
        let session:Id=payload[..32].try_into()?;
        let key=secretbox::Key::from_slice(&payload[32..64]).ok_or_else(||anyhow!("invalid ZZLink bootstrap key"))?;
        let responder:Id=payload[64..96].try_into()?;
        if session==[0;32]||responder==[0;32] {bail!("invalid ZZLink bootstrap nonce");}
        let initiator=fresh();
        if initiator==responder {bail!("duplicate ZZLink bootstrap nonce");}
        stream.send_raw(frame(2,&[&session,&responder,&initiator])).await?;
        let wire=read(stream).await?;
        let payload=parse(&wire,3,64)?;
        if payload[..32]!=session||payload[32..64]!=initiator {bail!("ZZLink bootstrap ACK mismatch");}
        Ok(Prepared{session,key,initiator,responder})
    }).await?
}
#[cfg(test)]
mod tests {
    use super::*;
    use hbb_common::{tcp::{FramedStream,KxTranscript},tokio::{self,net::{TcpListener,TcpStream}}};
    async fn pair(secured:bool)->(Stream,Stream){
        let listener=TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (a,b)=tokio::join!(TcpStream::connect(listener.local_addr().unwrap()),listener.accept());
        let a=a.unwrap();let b=b.unwrap().0;let addr=a.local_addr().unwrap();
        let mut a=Stream::Tcp(FramedStream::from(a,addr));
        let mut b=Stream::Tcp(FramedStream::from(b,addr));
        if secured{
            let key=secretbox::gen_key();let i=fresh();let r=fresh();
            let t=KxTranscript{initiator_pk:&i,responder_pk:&r,advertised:1,picked:1};
            a.set_negotiated_key(key.clone(),true,&t).unwrap();b.set_negotiated_key(key,false,&t).unwrap();
        }
        (a,b)
    }
    #[tokio::test]
    async fn independent_encrypted_bootstrap_keeps_original_cipher_and_framing(){
        hbb_common::sodiumoxide::init().unwrap();
        let (mut a,mut b)=pair(true).await;
        let (a1,b1)=tokio::join!(controller(&mut a),host(&mut b));
        let a1=a1.unwrap();let b1=b1.unwrap();
        assert_eq!(a1.session,b1.session);assert_eq!(a1.key.0,b1.key.0);
        assert_eq!(a1.initiator,b1.initiator);assert_eq!(a1.responder,b1.responder);
        assert_ne!(a1.initiator,a1.responder);
        a.send_raw(b"first application message".to_vec()).await.unwrap();
        assert_eq!(read(&mut b).await.unwrap(),b"first application message");
        b.send_raw(b"host response".to_vec()).await.unwrap();
        assert_eq!(read(&mut a).await.unwrap(),b"host response");
    }
    #[tokio::test]
    async fn unauthenticated_physical_stream_and_wrong_confirmation_fail_closed(){
        let (mut a,mut b)=pair(false).await;
        assert!(controller(&mut a).await.is_err());assert!(host(&mut b).await.is_err());
        let (mut a,mut b)=pair(true).await;
        let bad=async{let _=read(&mut a).await.unwrap();a.send_raw(frame(2,&[&[6;96]])).await.unwrap();};
        let (_,result)=tokio::join!(bad,host(&mut b));assert!(result.is_err());
    }
    #[tokio::test]
    async fn actual_signed_identity_handshake_new_old_and_opt_out_combinations() {
        use hbb_common::{sodiumoxide::crypto::sign,protobuf::Message as _,rendezvous_proto::IdPk};
        hbb_common::sodiumoxide::init().unwrap();
        for (host_allow,controller_allow) in [(true,true),(true,false),(false,true),(false,false)] {
            let (root_pk,root_sk)=sign::gen_keypair();let (host_pk,host_sk)=sign::gen_keypair();
            let peer="qa-bootstrap-peer";
            let signed=sign::sign(&IdPk{id:peer.into(),pk:host_pk.0.to_vec().into(),..Default::default()}.write_to_bytes().unwrap(),&root_sk);
            let pin=crate::encode64(root_pk.0);
            let (mut a,mut b)=pair(false).await;
            let (client,server)=tokio::join!(
                crate::client::Client::secure_connection_zzlink(peer,signed,&pin,&mut a,controller_allow),
                crate::server::identity_handshake_zzlink(&mut b,true,peer.into(),host_sk.0.to_vec(),host_pk.0.to_vec(),host_allow),
            );
            let (pk,client)=client.unwrap();let server=server.unwrap();
            assert_eq!(pk.unwrap(),host_pk.0);
            assert_eq!(client.is_some(),host_allow&&controller_allow);
            assert_eq!(server.is_some(),host_allow&&controller_allow);
            assert!(a.is_secured()&&b.is_secured());
            async fn application_exchange(a:&mut Stream,b:&mut Stream){
                a.send_raw(b"app frame".to_vec()).await.unwrap();
                assert_eq!(read(b).await.unwrap(),b"app frame");
                b.send_raw(b"host frame".to_vec()).await.unwrap();
                assert_eq!(read(a).await.unwrap(),b"host frame");
            }
            if let (Some(c),Some(h))=(client,server) {
                assert_eq!(c.session,h.session);assert_eq!(c.key.0,h.key.0);
                let (mut a,_a_owner)=crate::zzlink::virtual_stream::wrap(a,c,true).unwrap();
                let (mut b,_b_owner)=crate::zzlink::virtual_stream::wrap(b,h,false).unwrap();
                timeout(Duration::from_secs(3),application_exchange(&mut a,&mut b)).await.unwrap();
                let large=vec![91u8;512*1024];
                let (sent,received)=timeout(Duration::from_secs(5),async{tokio::join!(b.send_raw(large.clone()),read(&mut a))}).await.unwrap();
                sent.unwrap();assert_eq!(received.unwrap(),large);
            } else {
                timeout(Duration::from_secs(3),application_exchange(&mut a,&mut b)).await.unwrap();
            }
        }
    }
    #[test]
    fn legacy_or_unknown_version_never_selected() {
        assert_eq!(selected(0,true),0);assert_eq!(selected(2,true),0);
        assert_eq!(selected(VERSION,false),0);assert_eq!(selected(VERSION,true),VERSION);
        assert!(!requested(""));assert!(!requested("N"));assert!(requested("Y"));
    }
}
