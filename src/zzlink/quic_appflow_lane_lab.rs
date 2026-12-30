//! Explicit test-only local owner/4 TLS fixture. No global/persisted option
//! override. Application owner admission still uses its real signed proof.
use super::*;
pub(in crate::zzlink) async fn local_pair(session:Id,controller_v4:bool,host_v4:bool,host_v3:bool)->ResultType<(Stream,Stream,Id,Id,bool)>{
    let left=Identity::new()?;let right=Identity::new()?;
    let lc=left.cert.clone();let rc=right.cert.clone();
    let mut client=client_cfg_modes(left,rc.clone(),Duration::from_millis(50),true,controller_v4)?;
    let mut server=server_cfg_modes(right,lc.clone(),Duration::from_millis(50),host_v3,host_v4)?;
    // Fixture-only per-stream receive credit guarantees a genuine physical
    // File stall when its consumer stops, without shrinking the shared
    // connection credit enough to block unrelated class streams.
    let constrained=|v3:bool,v4:bool|{
        let mut t=quinn::TransportConfig::default();
        t.max_concurrent_bidi_streams((if v3&&v4{7u32}else if v3{2u32}else{1u32}).into());
        t.max_concurrent_uni_streams(0u32.into());
        t.stream_receive_window(64_000u32.into());t.receive_window(8_000_000u32.into());t.send_window(8_000_000);
        Arc::new(t)
    };
    client.transport_config(constrained(true,controller_v4));
    server.transport_config(constrained(host_v3,host_v4));
    let mut ce=Endpoint::client("127.0.0.1:0".parse()?)?;
    let se=Endpoint::server(server,"127.0.0.1:0".parse()?)?;ce.set_default_client_config(client);
    let (c,s)=tokio::try_join!(
        async{Ok::<_,hbb_common::anyhow::Error>(ce.connect(se.local_addr()?,"zzlink.localhost")?.await?)},
        async{Ok::<_,hbb_common::anyhow::Error>(se.accept().await.ok_or_else(||anyhow!("v4 fixture endpoint closed"))?.await?)}
    )?;
    for (conn,expected) in [(&c,&rc),(&s,&lc)]{
        let cert=conn.peer_identity().ok_or_else(||anyhow!("v4 fixture missing cert"))?
            .downcast::<Vec<CertificateDer<'static>>>().map_err(|_|anyhow!("v4 fixture cert type"))?;
        if cert.as_slice()!=[expected.clone()]{bail!("v4 fixture certificate mismatch");}
    }
    let expected=controller_v4&&host_v4&&host_v3;
    assert_eq!(multistream::negotiated_appflow(&c)?,expected);
    assert_eq!(multistream::negotiated_appflow(&s)?,expected);
    let attempt=fresh();
    async fn open(conn:&Connection,ep:Endpoint,session:Id,attempt:Id,controller:bool)->ResultType<(Stream,Id)>{
        let mut context=session.to_vec();context.extend_from_slice(&attempt);
        let mut exported=[0u8;64];
        conn.export_keying_material(&mut exported,b"EXPORTER-ZZLink-Appflow-Owner-Fixture",&context).map_err(|_|anyhow!("v4 fixture key"))?;
        let transcript:Id=exported[..32].try_into()?;let key=secretbox::Key(exported[32..].try_into()?);
        let (mut tx,mut rx)=if controller{conn.open_bi().await?}else{conn.accept_bi().await?};
        let local=ep.local_addr()?;
        let control=multistream::bind_primary_and_control(conn,&mut tx,&mut rx,session,attempt,transcript,controller,local).await?;
        let appflow=if multistream::negotiated_appflow(conn)?{Some(super::bind(conn,session,attempt,transcript,controller,local).await?)}else{None};
        let io=Io{_endpoint:ep,conn:conn.clone(),tx,rx,control,appflow,network_task:None,wire_stats_task:None};
        let mut stream=Stream::Tcp(FramedStream::from(io,local));
        stream.set_negotiated_key(key,controller,&KxTranscript{
            initiator_pk:&session,responder_pk:&attempt,advertised:1,picked:1,
        })?;
        Ok((stream,transcript))
    }
    let ((a,at),(b,bt))=tokio::try_join!(open(&c,ce,session,attempt,true),open(&s,se,session,attempt,false))?;
    Ok((a,b,at,bt,expected))
}

#[tokio::test]
async fn appflow_v4_physical_alpn_mixed_optout(){
    hbb_common::sodiumoxide::init().unwrap();
    for (c,h,h3) in [(true,true,true),(true,false,true),(false,true,true),(true,false,false)]{
        let (mut a,mut b,at,bt,expected)=timeout(Duration::from_secs(5),local_pair(fresh(),c,h,h3)).await.unwrap().unwrap();
        assert_eq!(at,bt);
        a.send_raw(b"owner legacy".to_vec()).await.unwrap();
        assert_eq!(b.next().await.unwrap().unwrap().as_ref(),b"owner legacy");
        let Stream::Tcp(a)=&mut a else{panic!("fixture transport")};
        let Stream::Tcp(b)=&mut b else{panic!("fixture transport")};
        let side_a=take_appflow_streams(a);let side_b=take_appflow_streams(b);
        assert_eq!(side_a.is_some(),expected);assert_eq!(side_b.is_some(),expected);
        if let (Some(mut x),Some(mut y))=(side_a,side_b){
            for i in 0..CLASS_COUNT{
                assert!(x[i].is_secured()&&y[i].is_secured());
                x[i].send_raw(vec![i as u8;64]).await.unwrap();
                assert_eq!(y[i].next().await.unwrap().unwrap().as_ref(),vec![i as u8;64]);
            }
        }
    }
}
