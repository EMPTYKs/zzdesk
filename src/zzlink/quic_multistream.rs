//! Owner QUIC v3: mutually negotiated TLS ALPN, separate independent
//! authenticated reliable streams for opaque logical data and bridge control.
//! This is NOT message-level video/audio/file/input classification. Logical
//! application encryption and the existing byte sequence remain unchanged.
use super::*;

const LEGACY_ALPN:&[u8]=b"zzlink-owner/2";
const MULTISTREAM_ALPN:&[u8]=b"zzlink-owner/3";
const APPFLOW_ALPN:&[u8]=b"zzlink-owner/4";
const CONTROL_EXPORTER:&[u8]=b"EXPORTER-ZZLink-QUIC-Control-v1";

pub(super) fn alpn_protocols(enabled:bool,appflow:bool)->Vec<Vec<u8>>{
    if enabled&&appflow{vec![APPFLOW_ALPN.to_vec(),MULTISTREAM_ALPN.to_vec(),LEGACY_ALPN.to_vec()]}
    else if enabled{vec![MULTISTREAM_ALPN.to_vec(),LEGACY_ALPN.to_vec()]}else{vec![LEGACY_ALPN.to_vec()]}
}
fn negotiated_version(conn:&Connection)->ResultType<u8>{
    let data=conn.handshake_data().ok_or_else(||anyhow!("QUIC handshake data unavailable"))?
        .downcast::<quinn::crypto::rustls::HandshakeData>()
        .map_err(|_|anyhow!("QUIC handshake data type"))?;
    match data.protocol.as_deref(){
        Some(p) if p==APPFLOW_ALPN=>Ok(4),
        Some(p) if p==MULTISTREAM_ALPN=>Ok(3),
        Some(p) if p==LEGACY_ALPN=>Ok(2),
        _=>bail!("invalid QUIC owner ALPN")
    }
}
fn negotiated_multistream(conn:&Connection)->ResultType<bool>{Ok(negotiated_version(conn)?>=3)}
pub(super) fn negotiated_appflow(conn:&Connection)->ResultType<bool>{Ok(negotiated_version(conn)?==4)}
struct ControlIo{
    tx:quinn::SendStream,
    rx:quinn::RecvStream,
}
impl AsyncRead for ControlIo{
    fn poll_read(mut self:Pin<&mut Self>,cx:&mut Context<'_>,buf:&mut ReadBuf<'_>)->Poll<io::Result<()>>{
        AsyncRead::poll_read(Pin::new(&mut self.rx),cx,buf)
    }
}
impl AsyncWrite for ControlIo{
    fn poll_write(mut self:Pin<&mut Self>,cx:&mut Context<'_>,buf:&[u8])->Poll<io::Result<usize>>{
        AsyncWrite::poll_write(Pin::new(&mut self.tx),cx,buf)
    }
    fn poll_flush(mut self:Pin<&mut Self>,cx:&mut Context<'_>)->Poll<io::Result<()>>{
        AsyncWrite::poll_flush(Pin::new(&mut self.tx),cx)
    }
    fn poll_shutdown(mut self:Pin<&mut Self>,cx:&mut Context<'_>)->Poll<io::Result<()>>{
        AsyncWrite::poll_shutdown(Pin::new(&mut self.tx),cx)
    }
}

async fn opening_record(tx:&mut quinn::SendStream,rx:&mut quinn::RecvStream,transcript:Id,controller:bool)->ResultType<()>{
    if controller{
        tx.write_all(&transcript).await?;
        let mut reply=[0;32];
        rx.read_exact(&mut reply).await?;
        if reply!=transcript{bail!("QUIC opening reply mismatch");}
    }else{
        let mut request=[0;32];
        rx.read_exact(&mut request).await?;
        if request!=transcript{bail!("QUIC opening request mismatch");}
        tx.write_all(&transcript).await?;
    }
    Ok(())
}

async fn negotiate_control(conn:&Connection,session:Id,attempt:Id,primary_transcript:Id,controller:bool,local:SocketAddr)->ResultType<Option<FramedStream>>{
    if !negotiated_multistream(conn)?{return Ok(None);}
    let mut ctx=Vec::with_capacity(96);
    ctx.extend_from_slice(&session);
    ctx.extend_from_slice(&attempt);
    ctx.extend_from_slice(&primary_transcript);
    let mut exported=[0u8;64];
    conn.export_keying_material(&mut exported,CONTROL_EXPORTER,&ctx).map_err(|_|anyhow!("QUIC control exporter failed"))?;
    let side_transcript:Id=exported[..32].try_into()?;
    if side_transcript==[0;32]||side_transcript==primary_transcript{bail!("invalid QUIC control transcript");}
    let key=secretbox::Key(exported[32..].try_into()?);
    let (mut tx,mut rx)=if controller{conn.open_bi().await?}else{conn.accept_bi().await?};
    // Independent flow control and strict higher QUIC scheduler priority.
    // Congestion control is still shared by the same connection/path.
    tx.set_priority(32)?;
    opening_record(&mut tx,&mut rx,side_transcript,controller).await?;
    let mut stream=FramedStream::from(ControlIo{tx,rx},local);
    stream.set_key_split(key,controller,&KxTranscript{
        initiator_pk:&primary_transcript,responder_pk:&side_transcript,advertised:1,picked:1,
    })?;
    Ok(Some(stream))
}

/// First stream has already been allocated in the original order. On v3,
/// open/bind the second stream concurrently with the unchanged primary
/// opening record. No stream can carry virtual messages before owner admission.
pub(super) async fn bind_primary_and_control(conn:&Connection,tx:&mut quinn::SendStream,rx:&mut quinn::RecvStream,session:Id,attempt:Id,primary_transcript:Id,controller:bool,local:SocketAddr)->ResultType<Option<FramedStream>>{
    let (_,side)=tokio::try_join!(
        opening_record(tx,rx,primary_transcript,controller),
        negotiate_control(conn,session,attempt,primary_transcript,controller,local),
    )?;
    Ok(side)
}


#[cfg(test)]
mod tests{
    use super::*;
    struct Peer{
        _endpoint:Endpoint,
        conn:Connection,
        tx:quinn::SendStream,
        rx:quinn::RecvStream,
        side:Option<FramedStream>,
    }

    fn constrained_transport(v3:bool)->Arc<quinn::TransportConfig>{
        let mut t=quinn::TransportConfig::default();
        t.max_concurrent_bidi_streams((if v3{2u32}else{1u32}).into());
        t.max_concurrent_uni_streams(0u32.into());
        // Force a real stream-local receive-credit block while giving the
        // connection and another stream adequate credit for small records.
        t.stream_receive_window(8_192u32.into());
        t.receive_window(256_000u32.into());
        t.send_window(512_000);
        Arc::new(t)
    }

    async fn pair(client_v3:bool,server_v3:bool)->ResultType<(Peer,Peer)>{
        hbb_common::sodiumoxide::init().unwrap();
        let a=Identity::new()?;let b=Identity::new()?;
        let ac=a.cert.clone();let bc=b.cert.clone();
        let mut client_config=client_cfg_mode(a,bc.clone(),Duration::from_millis(50),client_v3)?;
        let mut server_config=server_cfg_mode(b,ac.clone(),Duration::from_millis(50),server_v3)?;
        client_config.transport_config(constrained_transport(client_v3));
        server_config.transport_config(constrained_transport(server_v3));
        let mut ce=Endpoint::client("127.0.0.1:0".parse()?)?;
        let se=Endpoint::server(server_config,"127.0.0.1:0".parse()?)?;
        ce.set_default_client_config(client_config);
        let addr=se.local_addr()?;
        let (c,s)=tokio::try_join!(
            async{Ok::<_,hbb_common::anyhow::Error>(ce.connect(addr,"zzlink.localhost")?.await?)},
            async{Ok::<_,hbb_common::anyhow::Error>(se.accept().await.ok_or_else(||anyhow!("fixture closed"))?.await?)},
        )?;
        for (conn,expected) in [(&c,&bc),(&s,&ac)] {
            let cert=conn.peer_identity().ok_or_else(||anyhow!("fixture cert missing"))?
                .downcast::<Vec<CertificateDer<'static>>>().map_err(|_|anyhow!("fixture cert type"))?;
            assert_eq!(cert.as_slice(),&[expected.clone()]);
            assert_eq!(negotiated_multistream(conn)?,client_v3&&server_v3);
        }
        let session=fresh();let attempt=fresh();
        let mut ctx=session.to_vec();ctx.extend_from_slice(&attempt);
        let mut ct=[0u8;32];let mut st=[0u8;32];
        c.export_keying_material(&mut ct,b"EXPORTER-ZZLink-Control-Fixture-Primary",&ctx)
            .map_err(|_|anyhow!("fixture primary exporter"))?;
        s.export_keying_material(&mut st,b"EXPORTER-ZZLink-Control-Fixture-Primary",&ctx)
            .map_err(|_|anyhow!("fixture primary exporter"))?;
        assert_eq!(ct,st);
        let (left,right)=tokio::try_join!(
            async{
                let (mut tx,mut rx)=c.open_bi().await?;
                let side=bind_primary_and_control(&c,&mut tx,&mut rx,session,attempt,ct,true,ce.local_addr()?).await?;
                Ok::<_,hbb_common::anyhow::Error>((tx,rx,side))
            },
            async{
                let (mut tx,mut rx)=s.accept_bi().await?;
                let side=bind_primary_and_control(&s,&mut tx,&mut rx,session,attempt,st,false,se.local_addr()?).await?;
                Ok::<_,hbb_common::anyhow::Error>((tx,rx,side))
            },
        )?;
        Ok((Peer{_endpoint:ce,conn:c,tx:left.0,rx:left.1,side:left.2},
            Peer{_endpoint:se,conn:s,tx:right.0,rx:right.1,side:right.2}))
    }

    #[tokio::test]
    async fn negotiated_multistream_keeps_authenticated_control_while_bulk_is_blocked(){
        let (mut a,mut b)=timeout(Duration::from_secs(5),pair(true,true)).await.unwrap().unwrap();
        let mut ca=a.side.take().expect("new control stream");
        let mut cb=b.side.take().expect("new control stream");
        assert!(ca.is_secured()&&cb.is_secured());
        let bulk=vec![0x3du8;64*1024];
        let start=Instant::now();
        let mut control_ms=0u128;
        let (blocked,())=tokio::join!(
            // Do not poll the receiving bulk stream, so genuine QUIC
            // stream_receive_window exhaustion must stop this large write.
            timeout(Duration::from_millis(500),a.tx.write_all(&bulk)),
            async{
                tokio::time::sleep(Duration::from_millis(60)).await;
                let sent=Instant::now();
                let proof=vec![0xd3u8;80];
                ca.send_raw(proof.clone()).await.unwrap();
                let got=timeout(Duration::from_millis(300),cb.next()).await.unwrap().unwrap().unwrap();
                assert_eq!(got.as_ref(),proof.as_slice());
                cb.send_raw(vec![0xad;64]).await.unwrap();
                let got=timeout(Duration::from_millis(300),ca.next()).await.unwrap().unwrap().unwrap();
                assert_eq!(got.as_ref(),&[0xad;64]);
                control_ms=sent.elapsed().as_millis();
            }
        );
        assert!(blocked.is_err(),"bulk stream unexpectedly completed without receiving");
        assert!(start.elapsed()>=Duration::from_millis(450));
        assert!(a.conn.stats().udp_tx.bytes>0&&b.conn.stats().udp_rx.bytes>0);
        println!("real mTLS QUIC control RTT={}ms during >=500ms bulk stream credit stall",control_ms);
        // Side traffic cannot create/corrupt bytes on the primary stream.
        let mut checked=[0u8;4096];
        b.rx.read_exact(&mut checked).await.unwrap();
        assert_eq!(checked,[0x3d;4096]);
    }

    #[tokio::test]
    async fn negotiated_multistream_mixed_legacy_remains_single_stream(){
        for (c,s) in [(true,false),(false,true),(false,false)]{
            let (mut a,mut b)=timeout(Duration::from_secs(5),pair(c,s)).await.unwrap().unwrap();
            assert!(a.side.is_none()&&b.side.is_none());
            a.tx.write_all(b"ordered legacy").await.unwrap();
            let mut actual=[0u8;14];
            b.rx.read_exact(&mut actual).await.unwrap();
            assert_eq!(&actual,b"ordered legacy");
        }
    }
}
