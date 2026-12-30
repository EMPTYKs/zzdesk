//! Original isolated binary experiment. No production signaling, external
//! addresses, port guessing, credentials, relay migration, or desktop traffic.
//! Real UDP packets through a loopback stateful filtering fixture and real
//! QUIC mTLS. The fixture models filtering, not an actual carrier NAT.
use quinn::{
    crypto::rustls::{QuicClientConfig, QuicServerConfig},
    ClientConfig, Endpoint, EndpointConfig, ServerConfig,
};
use ring::{
    hmac,
    rand::{SecureRandom, SystemRandom},
};
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};
use std::{
    error::Error,
    net::{Ipv4Addr, SocketAddr, UdpSocket},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};
use tokio::{
    net::UdpSocket as AsyncUdp,
    time::{self, Instant as TInstant},
};

type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;
const HEADER: usize = 42; // magic(8), role(1), kind(1), challenge(32)
const SIZE: usize = HEADER + 32;
const MAGIC: &[u8; 8] = b"ZZQlab01";
const PROBE: u8 = 1;
const ACK: u8 = 2;
const WINDOW: Duration = Duration::from_millis(560);
const PACE: Duration = Duration::from_millis(40);
const MAX_RX: usize = 128;

fn random() -> Result<[u8; 32]> {
    let mut b = [0; 32];
    SystemRandom::new()
        .fill(&mut b)
        .map_err(|_| "random failure")?;
    Ok(b)
}
fn bind() -> Result<UdpSocket> {
    let s = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
    s.set_nonblocking(true)?;
    Ok(s)
}
fn frame(key: &hmac::Key, role: u8, kind: u8, challenge: &[u8; 32]) -> [u8; SIZE] {
    let mut b = [0; SIZE];
    b[..8].copy_from_slice(MAGIC);
    b[8] = role;
    b[9] = kind;
    b[10..HEADER].copy_from_slice(challenge);
    let tag = hmac::sign(key, &b[..HEADER]);
    b[HEADER..].copy_from_slice(tag.as_ref());
    b
}
fn parse(key: &hmac::Key, b: &[u8], expected_role: u8) -> Option<(u8, [u8; 32])> {
    if b.len() != SIZE || &b[..8] != MAGIC || b[8] != expected_role || !matches!(b[9], PROBE | ACK)
    {
        return None;
    }
    hmac::verify(key, &b[..HEADER], &b[HEADER..]).ok()?;
    Some((b[9], b[10..HEADER].try_into().ok()?))
}

// Both peers use the same owned socket from challenge through QUIC. The key is
// fresh per fixture attempt (stands in for authenticated rendezvous material).
// Require both an incoming authenticated challenge and our own nonce response.
// No address learned from unauthenticated packets; a single authenticated
// source-port correction may be enabled in the fixture.
// Deliberately continue paced replies through a shared bounded settle window.
async fn prove(
    socket: UdpSocket,
    peer: SocketAddr,
    role: u8,
    secret: [u8; 32],
    start: TInstant,
    learn_source: bool,
    ready: Arc<[AtomicBool; 2]>,
) -> Result<(UdpSocket, bool, SocketAddr, Option<Duration>)> {
    if !peer.ip().is_loopback() {
        return Err("lab is loopback only".into());
    }
    let socket = AsyncUdp::from_std(socket)?;
    let key = hmac::Key::new(hmac::HMAC_SHA256, &secret);
    let mut outstanding: Vec<([u8; 32], SocketAddr, TInstant)> = Vec::new();
    let mut sample: Option<Duration> = None;
    let deadline = start + WINDOW;
    time::sleep_until(start).await;
    let mut tick = time::interval_at(start, PACE);
    tick.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
    let mut seen = false;
    let mut echoed = false;
    let mut current = peer;
    let mut learned = false;
    let mut reads = 0;
    let mut sent = 0;
    let mut b = [0; SIZE + 1];
    loop {
        tokio::select! {
            biased;
            _ = time::sleep_until(deadline) => break,
            _ = tick.tick(), if sent < 14 => {
                // Model the authenticated two-party READY barrier in-process.
                // Keep responding until both peers are ready, then hand off early.
                if ready.iter().all(|r|r.load(Ordering::Acquire)) { break; }
                let nonce=random()?;
                let request=frame(&key,role,PROBE,&nonce);
                outstanding.push((nonce,current,TInstant::now()));
                time::timeout_at(deadline, socket.send_to(&request,current)).await??;
                sent+=1;
            }
            r = socket.recv_from(&mut b) => {
                let (n,from)=r?;
                reads+=1;
                if reads>MAX_RX { return Err("receive budget".into()); }
                if from.ip()!=peer.ip() || !from.ip().is_loopback() { continue; }
                let Some((kind,c))=parse(&key,&b[..n],3-role) else { continue; };
                if from!=current {
                    // One bounded source-port correction ONLY after HMAC
                    // validation (fresh attempt key). Never guess destinations.
                    // Clear old proof; require fresh two-way proof on new path.
                    if !learn_source || learned || (seen && echoed) ||
                        kind!=PROBE { continue; }
                    current=from;
                    learned=true;
                    seen=false;
                    echoed=false;
                    outstanding.clear();
                    sample=None;
                }
                if kind==PROBE {
                    seen=true;
                    time::timeout_at(deadline,socket.send_to(&frame(&key,role,ACK,&c),current)).await??;
                } else if kind==ACK {
                    if let Some(i)=outstanding.iter().position(|(n,d,_)|*n==c && *d==from) {
                        let (_,_,sent_at)=outstanding.swap_remove(i);
                        let elapsed=sent_at.elapsed();
                        sample=Some(sample.map_or(elapsed,|previous|previous.min(elapsed)));
                        echoed=true;
                    }
                }
                if seen && echoed { ready[(role-1) as usize].store(true,Ordering::Release); }
            }
        }
    }
    Ok((socket.into_std()?, seen && echoed, current, sample))
}

#[derive(Clone, Copy)]
struct Filter {
    restrict: bool,
    blackout_ms: u64,
    drop_mod: u64,
    permanent: bool,
    mapping_changes: bool,
    stable_side_permissive: bool,
    max_payload: usize,
    loss_offset: u64,
}
struct Gate {
    stop: Arc<AtomicBool>,
    dropped: Arc<AtomicU64>,
    passed: Arc<AtomicU64>,
    handle: Option<thread::JoinHandle<()>>,
}
impl Drop for Gate {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            h.join().expect("fixture thread");
        }
    }
}
// Each side has an inner and advertised/public loopback address. Incoming
// packet A->pubB is delivered FROM pubA to innerB only once B has emitted
// outbound traffic toward pubA. Receives and sends are real OS datagrams;
// this models endpoint-specific filtering and a single changed mapping, not
// a full address allocator or a real CGNAT implementation.
fn fixture(inner: [SocketAddr; 2], cfg: Filter) -> Result<([SocketAddr; 3], Gate)> {
    let sockets = [bind()?, bind()?, bind()?];
    let pub_addr = [
        sockets[0].local_addr()?,
        sockets[1].local_addr()?,
        sockets[2].local_addr()?,
    ];
    let stop = Arc::new(AtomicBool::new(false));
    let dropped = Arc::new(AtomicU64::new(0));
    let passed = Arc::new(AtomicU64::new(0));
    let (s, d, p) = (stop.clone(), dropped.clone(), passed.clone());
    let handle = thread::spawn(move || {
        let now = Instant::now();
        let mut opens: [Option<Instant>; 2] = [None, None];
        let mut ordinal = 0u64;
        let mut opened_b_alt = false;
        let mut b = [0u8; 65535];
        while !s.load(Ordering::Relaxed) {
            for route in 0..3 {
                let to = if route == 2 { 0 } else { route };
                let from = 1 - to;
                for _ in 0..32 {
                    match sockets[route].recv_from(&mut b) {
                        Ok((n, source)) if source == inner[from] => {
                            let t = Instant::now();
                            opens[from] = Some(t);
                            if route == 2 {
                                opened_b_alt = true;
                            }
                            ordinal += 1;
                            // When A's mapping varies by destination, the
                            // published old mapping no longer reaches A.
                            if (cfg.mapping_changes && route == 0)
                                || (!cfg.mapping_changes && route == 2)
                            {
                                d.fetch_add(1, Ordering::Relaxed);
                                continue;
                            }
                            let mut open = opens[to].is_some_and(|at| {
                                t.duration_since(at) < Duration::from_millis(1000)
                            });
                            if cfg.mapping_changes && to == 1 {
                                open = cfg.stable_side_permissive || opened_b_alt;
                            }
                            if n > cfg.max_payload
                                || cfg.permanent
                                || now.elapsed() < Duration::from_millis(cfg.blackout_ms)
                                || (cfg.restrict && !open)
                                || (cfg.drop_mod > 0
                                    && (ordinal + cfg.loss_offset) % cfg.drop_mod == 0)
                            {
                                d.fetch_add(1, Ordering::Relaxed);
                                continue;
                            }
                            let egress = if cfg.mapping_changes && from == 0 {
                                2
                            } else {
                                from
                            };
                            if sockets[egress].send_to(&b[..n], inner[to]).is_ok() {
                                p.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                        Ok(_) => {}
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                        Err(e) => panic!("fixture recv: {e}"),
                    }
                }
            }
            thread::sleep(Duration::from_millis(1));
        }
    });
    Ok((
        pub_addr,
        Gate {
            stop,
            dropped,
            passed,
            handle: Some(handle),
        },
    ))
}

// Simulated existing authenticated control path. Measure actual elapsed RTT
// of a local message exchange with deterministic per-direction delays. The
// initiator schedules half-RTT, the responder receives the sync after one
// leg. No shared wall clock or internet endpoints are used.
async fn coordinate() -> Result<[TInstant; 2]> {
    let (ping_tx, ping_rx) = tokio::sync::oneshot::channel();
    let (pong_tx, pong_rx) = tokio::sync::oneshot::channel();
    let (sync_tx, sync_rx) = tokio::sync::oneshot::channel();
    let leg = Duration::from_millis(24);
    let a = async {
        let sent = TInstant::now();
        time::sleep(leg).await;
        ping_tx.send(()).map_err(|_| "control ping")?;
        pong_rx.await?;
        let half = sent.elapsed() / 2;
        let sync = TInstant::now();
        time::sleep(leg).await;
        sync_tx.send(()).map_err(|_| "control sync")?;
        Ok::<_, Box<dyn Error + Send + Sync>>(sync + half)
    };
    let b = async {
        ping_rx.await?;
        time::sleep(leg).await;
        pong_tx.send(()).map_err(|_| "control pong")?;
        sync_rx.await?;
        Ok::<_, Box<dyn Error + Send + Sync>>(TInstant::now())
    };
    let (a, b) = tokio::try_join!(a, b)?;
    Ok([a, b])
}
fn tls(wrong_client: bool) -> Result<(ClientConfig, ServerConfig)> {
    let host = rcgen::generate_simple_self_signed(vec!["localhost".into()])?;
    let controller = rcgen::generate_simple_self_signed(vec!["controller.localhost".into()])?;
    let attacker = rcgen::generate_simple_self_signed(vec!["wrong.localhost".into()])?;
    let host_cert: CertificateDer<'static> = host.cert.der().clone();
    let client_cert = controller.cert.der().clone();
    let mut trusted = rustls::RootCertStore::empty();
    trusted.add(client_cert.clone())?;
    let verify = rustls::server::WebPkiClientVerifier::builder(Arc::new(trusted)).build()?;
    let mut server = rustls::ServerConfig::builder()
        .with_client_cert_verifier(verify)
        .with_single_cert(
            vec![host_cert.clone()],
            PrivatePkcs8KeyDer::from(host.key_pair.serialize_der()).into(),
        )?;
    server.alpn_protocols = vec![b"zzlink-lab/1".to_vec()];
    let mut trusted = rustls::RootCertStore::empty();
    trusted.add(host_cert)?;
    let identity = if wrong_client { attacker } else { controller };
    let mut client = rustls::ClientConfig::builder()
        .with_root_certificates(trusted)
        .with_client_auth_cert(
            vec![identity.cert.der().clone()],
            PrivatePkcs8KeyDer::from(identity.key_pair.serialize_der()).into(),
        )?;
    client.alpn_protocols = vec![b"zzlink-lab/1".to_vec()];
    Ok((
        ClientConfig::new(Arc::new(QuicClientConfig::try_from(client)?)),
        ServerConfig::with_crypto(Arc::new(QuicServerConfig::try_from(server)?)),
    ))
}

// Direct is counted ONLY after both sides have completed mutual TLS and the
// opposite side has echoed a fresh 32-byte application challenge exactly.
async fn exchange(
    a: UdpSocket,
    b: UdpSocket,
    peer: SocketAddr,
    expected_controller: SocketAddr,
    wrong_client: bool,
    rtt: [Option<Duration>; 2],
) -> Result<()> {
    let original = [a.local_addr()?, b.local_addr()?];
    let (mut client_cfg, mut server_cfg) = tls(wrong_client)?;
    // Use measured, non-retransmitted direct challenge RTT only; no relay
    // delay substitution. Conservative lab clamp avoids a sub-tick PTO.
    for (side, sample) in rtt.into_iter().enumerate() {
        if let Some(sample) = sample {
            let mut config = quinn::TransportConfig::default();
            config.initial_rtt(sample.clamp(Duration::from_millis(50), Duration::from_millis(500)));
            if side == 0 {
                client_cfg.transport_config(Arc::new(config));
            } else {
                server_cfg.transport_config(Arc::new(config));
            }
        }
    }
    let mut client = Endpoint::new(
        EndpointConfig::default(),
        None,
        a,
        Arc::new(quinn::TokioRuntime),
    )?;
    let server = Endpoint::new(
        EndpointConfig::default(),
        Some(server_cfg),
        b,
        Arc::new(quinn::TokioRuntime),
    )?;
    assert_eq!([client.local_addr()?, server.local_addr()?], original);
    client.set_default_client_config(client_cfg);
    let (controller, host) = tokio::try_join!(
        async { Ok::<_, Box<dyn Error + Send + Sync>>(client.connect(peer, "localhost")?.await?) },
        async {
            Ok::<_, Box<dyn Error + Send + Sync>>(
                server.accept().await.ok_or("no incoming")?.await?,
            )
        }
    )?;
    if host.remote_address() != expected_controller || controller.remote_address() != peer {
        return Err("QUIC path mismatch".into());
    }
    let challenge = random()?;
    let ((), ()) = tokio::try_join!(
        async {
            let (mut tx, mut rx) = controller.open_bi().await?;
            tx.write_all(&challenge).await?;
            tx.finish()?;
            if rx.read_to_end(33).await? != challenge {
                return Err("bad application echo".into());
            }
            Ok::<_, Box<dyn Error + Send + Sync>>(())
        },
        async {
            let (mut tx, mut rx) = host.accept_bi().await?;
            let bytes = rx.read_to_end(33).await?;
            if bytes.len() != 32 {
                return Err("bad application challenge".into());
            }
            tx.write_all(&bytes).await?;
            tx.finish()?;
            tx.stopped().await?;
            Ok::<_, Box<dyn Error + Send + Sync>>(())
        }
    )?;
    client.close(0u32.into(), b"done");
    server.close(0u32.into(), b"done");
    Ok(())
}
#[derive(Debug)]
struct Outcome {
    proved: bool,
    direct: bool,
    ms: u128,
    passed: u64,
    dropped: u64,
    failure: Option<String>,
}
async fn run(
    cfg: Filter,
    enhanced: bool,
    wrong_client: bool,
    wrong_key: bool,
    learn_source: bool,
    rebind: bool,
) -> Result<Outcome> {
    let start = Instant::now();
    let (a, b) = (bind()?, bind()?);
    let own = [a.local_addr()?, b.local_addr()?];
    let (public, gate) = fixture(own, cfg)?;
    let (a, b, proved, remote_a, remote_b, rtt) = if enhanced {
        let starts = coordinate().await?;
        let key = random()?;
        let key2 = if wrong_key { random()? } else { key };
        let ready = Arc::new([AtomicBool::new(false), AtomicBool::new(false)]);
        let ((a, pa, remote_b, rtt_a), (b, pb, remote_a, rtt_b)) = tokio::try_join!(
            prove(a, public[1], 1, key, starts[0], learn_source, ready.clone()),
            prove(b, public[0], 2, key2, starts[1], learn_source, ready)
        )?;
        assert_eq!([a.local_addr()?, b.local_addr()?], own);
        (a, b, pa && pb, remote_a, remote_b, [rtt_a, rtt_b])
    } else {
        (a, b, false, public[0], public[1], [None, None])
    };
    let mut failure = None;
    if proved {
        assert_eq!(
            remote_a,
            if cfg.mapping_changes {
                public[2]
            } else {
                public[0]
            }
        );
        assert_eq!(remote_b, public[1]);
    }
    let direct = if enhanced && !proved {
        failure = Some("probe not verified".into());
        false
    } else {
        let a = if rebind { bind()? } else { a };
        match time::timeout(
            Duration::from_millis(1800),
            exchange(a, b, remote_b, remote_a, wrong_client, rtt),
        )
        .await
        {
            Ok(Ok(())) => true,
            Ok(Err(e)) => {
                println!("  transport rejected: {e}");
                failure = Some(e.to_string());
                false
            }
            Err(_) => {
                failure = Some("transport deadline".into());
                false
            }
        }
    };
    Ok(Outcome {
        proved,
        direct,
        ms: start.elapsed().as_millis(),
        passed: gate.passed.load(Ordering::Relaxed),
        dropped: gate.dropped.load(Ordering::Relaxed),
        failure,
    })
}

async fn run_suite() -> Result<()> {
    let open = Filter {
        restrict: false,
        blackout_ms: 0,
        drop_mod: 0,
        permanent: false,
        mapping_changes: false,
        stable_side_permissive: false,
        max_payload: 65535,
        loss_offset: 0,
    };
    let gated = Filter {
        restrict: true,
        ..open
    };
    let cases = [
        ("open", open, false, false, false, false, false, true),
        (
            "restricted-baseline",
            gated,
            false,
            false,
            false,
            false,
            false,
            false,
        ),
        (
            "restricted-coordinated",
            gated,
            true,
            false,
            false,
            false,
            false,
            true,
        ),
        (
            "blackout+loss",
            Filter {
                blackout_ms: 210,
                drop_mod: 7,
                ..gated
            },
            true,
            false,
            false,
            false,
            false,
            true,
        ),
        (
            "changed-mapping-fixed",
            Filter {
                mapping_changes: true,
                stable_side_permissive: true,
                ..gated
            },
            true,
            false,
            false,
            false,
            false,
            false,
        ),
        (
            "changed-mapping-learned",
            Filter {
                mapping_changes: true,
                stable_side_permissive: true,
                ..gated
            },
            true,
            false,
            false,
            true,
            false,
            true,
        ),
        (
            "changed-mapping-both-strict",
            Filter {
                mapping_changes: true,
                ..gated
            },
            true,
            false,
            false,
            true,
            false,
            false,
        ),
        (
            "rebind-loses-proof",
            gated,
            true,
            false,
            false,
            false,
            true,
            false,
        ),
        (
            "small-probe-only",
            Filter {
                max_payload: 1000,
                ..gated
            },
            true,
            false,
            false,
            true,
            false,
            false,
        ),
        (
            "permanent-block",
            Filter {
                permanent: true,
                ..gated
            },
            true,
            false,
            false,
            true,
            false,
            false,
        ),
        (
            "wrong-attempt-key",
            gated,
            true,
            false,
            true,
            true,
            false,
            false,
        ),
        (
            "wrong-client-cert",
            gated,
            true,
            true,
            false,
            true,
            false,
            false,
        ),
    ];
    // Authenticated parser negatives are independent of the network fixture.
    let key = hmac::Key::new(hmac::HMAC_SHA256, &random()?);
    let mut bytes = frame(&key, 1, PROBE, &random()?);
    assert!(parse(&key, &bytes, 1).is_some());
    assert!(parse(&key, &bytes, 2).is_none());
    let new_attempt = hmac::Key::new(hmac::HMAC_SHA256, &random()?);
    assert!(parse(&new_attempt, &bytes, 1).is_none());
    assert!(parse(&key, &bytes[..SIZE - 1], 1).is_none());
    bytes[24] ^= 1;
    assert!(parse(&key, &bytes, 1).is_none());
    println!("PASS binary frame length / role / stale attempt / tag failures");
    for (name, cfg, enhanced, wrong_client, wrong_key, learn_source, rebind, expected) in cases {
        let n = if name == "restricted-coordinated"
            || name == "blackout+loss"
            || name == "changed-mapping-learned"
        {
            5
        } else {
            1
        };
        for seed in 0..n {
            let o = run(
                Filter {
                    loss_offset: seed,
                    ..cfg
                },
                enhanced,
                wrong_client,
                wrong_key,
                learn_source,
                rebind,
            )
            .await?;
            println!(
                "{name}[{seed}] proof={} direct={} elapsed_ms={} forwarded={} dropped={}",
                o.proved, o.direct, o.ms, o.passed, o.dropped
            );
            assert_eq!(o.direct, expected, "{name}");
            if name == "wrong-client-cert"
                || name == "rebind-loses-proof"
                || name == "small-probe-only"
            {
                assert!(o.proved);
            }
            if name == "wrong-client-cert" {
                assert!(o
                    .failure
                    .as_deref()
                    .is_some_and(|v| v.contains("certificate")));
            }
            if name == "rebind-loses-proof" || name == "small-probe-only" {
                assert_eq!(o.failure.as_deref(), Some("transport deadline"));
            }
            if name == "wrong-attempt-key" || name == "permanent-block" {
                assert!(!o.proved);
            }
        }
    }
    println!("PASS all 24 loopback packet-path trials; no public traffic");
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    run_suite().await
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn full_packet_path_regression() {
        super::run_suite().await.unwrap();
    }
}
