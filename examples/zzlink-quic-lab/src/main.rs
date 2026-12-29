//! Local research only. No device ID, credentials, discovery, NAT punching,
//! remote desktop data, or product integration. All sockets are loopback.
use std::{
    error::Error,
    net::{Ipv4Addr, SocketAddr, UdpSocket},
    sync::Arc,
    time::{Duration, Instant},
};
use quinn::{ClientConfig, Connection, Endpoint, ServerConfig, TransportConfig};
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};

type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;
const BULK_BYTES: usize = 1024 * 1024;

fn loopback() -> SocketAddr {
    SocketAddr::from((Ipv4Addr::LOCALHOST, 0))
}

fn make_pair() -> Result<(Endpoint, Endpoint)> {
    // A fresh key stays in memory; the client explicitly trusts this certificate.
    // Never turn off certificate verification or trust this sandbox CA in the OS.
    let cert = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()])?;
    let cert_der: CertificateDer<'static> = cert.cert.der().clone();
    let key = PrivatePkcs8KeyDer::from(cert.key_pair.serialize_der());
    let mut server_cfg = ServerConfig::with_single_cert(vec![cert_der.clone()], key.into())?;
    let mut transport = TransportConfig::default();
    // Bound each stream below the connection-wide window so stalled bulk data
    // cannot use all receive credits. Test picks a deliberately small window.
    transport.stream_receive_window((16 * 1024u32).into());
    transport.receive_window((128 * 1024u32).into());
    server_cfg.transport_config(Arc::new(transport));
    let server = Endpoint::server(server_cfg, loopback())?;

    let mut roots = rustls::RootCertStore::empty();
    roots.add(cert_der)?;
    let mut client = Endpoint::client(loopback())?;
    client.set_default_client_config(ClientConfig::with_root_certificates(Arc::new(roots))?);
    Ok((client, server))
}

// A request/response on its own reliable stream. High priority is relative to
// other locally queued stream data, not a claim of independent wire bandwidth.
async fn control_roundtrip(client: &Connection, server: &Connection) -> Result<Duration> {
    let start = Instant::now();
    let (mut send, mut recv) = client.open_bi().await?;
    send.set_priority(10)?;
    send.write_all(b"input-test").await?;
    send.finish()?;

    let (mut response, mut request) = server.accept_bi().await?;
    assert_eq!(request.read_to_end(32).await?, b"input-test");
    response.set_priority(10)?;
    response.write_all(b"control-ack").await?;
    response.finish()?;
    assert_eq!(recv.read_to_end(32).await?, b"control-ack");
    Ok(start.elapsed())
}

async fn probe() -> Result<()> {
    let (client, server) = make_pair()?;
    let peer = server.local_addr()?;
    let (controller, host) = tokio::try_join!(
        async { Ok::<_, Box<dyn Error + Send + Sync>>(client.connect(peer, "localhost")?.await?) },
        async {
            Ok::<_, Box<dyn Error + Send + Sync>>(
                server.accept().await.ok_or("server stopped")?.await?
            )
        },
    )?;

    // Start bulk stream and do not read it yet. Its flow-control window will
    // fill. The control roundtrip must succeed on the same connection before
    // the blocked bulk operation can finish.
    let (mut bulk_send, _bulk_response) = controller.open_bi().await?;
    bulk_send.set_priority(-10)?;
    bulk_send.write_all(b"B").await?;
    let (_bulk_ack, mut bulk_recv) = host.accept_bi().await?;
    let (blocked_tx, blocked_rx) = tokio::sync::oneshot::channel();
    let bulk = tokio::spawn(async move {
        let payload = vec![0x5a; BULK_BYTES];
        {
            let write = bulk_send.write_all(&payload);
            tokio::pin!(write);
            // Observe the actual large write future still pending before
            // opening the control stream, rather than assuming it was polled.
            tokio::select! {
                result = &mut write => {
                    result?;
                    return Err::<(), Box<dyn Error + Send + Sync>>(
                        "bulk write unexpectedly completed without any receive credit".into()
                    );
                }
                _ = tokio::time::sleep(Duration::from_millis(20)) => {}
            }
            blocked_tx.send(()).map_err(|_| "test receiver stopped")?;
            write.await?;
        }
        bulk_send.finish()?;
        Ok::<_, Box<dyn Error + Send + Sync>>(())
    });
    blocked_rx.await?;

    let elapsed = control_roundtrip(&controller, &host).await?;
    assert!(!bulk.is_finished(), "bulk stream was supposed to be flow-controlled");
    println!("PASS: control response in {elapsed:?} while bulk stream remained blocked");

    // Resume bulk read and check exact bytes, no dropped data.
    let data = bulk_recv.read_to_end(BULK_BYTES + 1).await?;
    bulk.await??;
    assert_eq!(data.len(), BULK_BYTES + 1);
    assert_eq!(data[0], b'B');
    assert!(data[1..].iter().all(|b| *b == 0x5a));
    println!("PASS: {BULK_BYTES} bulk bytes remained intact");

    // Test QUIC endpoint rebinding only (same loopback network, new UDP port).
    // This is NOT live switching from a TCP relay or proof of NAT traversal.
    let before = client.local_addr()?;
    let socket = UdpSocket::bind(loopback())?;
    let after = socket.local_addr()?;
    assert_ne!(before.port(), after.port());
    client.rebind(socket)?;
    let elapsed = control_roundtrip(&controller, &host).await?;
    tokio::time::timeout(Duration::from_secs(2), async {
        while host.remote_address() != after {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }).await?;
    println!("PASS: same QUIC connection exchanged control after local port rebind in {elapsed:?}");

    // Try a different CA and require a genuine handshake failure. A wrong trust
    // root is not silently downgraded; product fallback remains separate.
    let wrong_cert = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()])?;
    let mut wrong_roots = rustls::RootCertStore::empty();
    wrong_roots.add(wrong_cert.cert.der().clone())?;
    let mut untrusted = Endpoint::client(loopback())?;
    untrusted.set_default_client_config(ClientConfig::with_root_certificates(Arc::new(wrong_roots))?);
    let wrong = untrusted.connect(peer, "localhost")?;
    let (rejection, host_rejection) = tokio::join!(
        wrong,
        async { server.accept().await.ok_or("server stopped")?.await.map_err(Into::<Box<dyn Error + Send + Sync>>::into) },
    );
    assert!(rejection.is_err() && host_rejection.is_err(), "wrong CA must fail");
    println!("PASS: wrong trust root rejected on both endpoints");

    controller.close(0u32.into(), b"done");
    server.close(0u32.into(), b"done");
    untrusted.close(0u32.into(), b"done");
    client.close(0u32.into(), b"done");
    tokio::join!(server.wait_idle(), client.wait_idle(), untrusted.wait_idle());
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(15), probe()).await??;
    Ok(())
}
