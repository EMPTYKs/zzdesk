//! Local-only matrix experiment. The product path remains unchanged.
use quinn::{
    crypto::rustls::{QuicClientConfig, QuicServerConfig},
    ClientConfig, Endpoint, EndpointConfig, ServerConfig,
};
use ring::{
    hmac,
    rand::{SecureRandom, SystemRandom},
};
use rustls::pki_types::PrivatePkcs8KeyDer;
use std::{
    error::Error,
    net::{Ipv4Addr, SocketAddr, UdpSocket},
    sync::{
        atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};
use tokio::{
    net::UdpSocket as AsyncUdp,
    time::{self, Instant as Tick},
};
type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;
const MAGIC: &[u8; 8] = b"ZZQmat01";
const HEAD: usize = 43;
const SMALL: usize = 75;
const MTU: usize = 1200;
const WINDOW: Duration = Duration::from_millis(1500);
const LIMIT: usize = 32;
fn bind() -> Result<UdpSocket> {
    let s = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
    s.set_nonblocking(true)?;
    Ok(s)
}
fn nonce() -> Result<[u8; 32]> {
    let mut x = [0; 32];
    SystemRandom::new().fill(&mut x).map_err(|_| "rng")?;
    Ok(x)
}
fn pair(role: usize, slot: usize, remote: usize) -> usize {
    if role == 0 {
        2 * slot + remote
    } else {
        2 * remote + slot
    }
}
fn pair_key(secret: [u8; 32], attempt: [u8; 32], pair: usize) -> hmac::Key {
    let mut d = b"ZZLink-matrix-lab-v1".to_vec();
    d.extend(attempt);
    d.push(pair as u8);
    hmac::Key::new(
        hmac::HMAC_SHA256,
        hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, &secret), &d).as_ref(),
    )
}
fn frame(k: &hmac::Key, role: usize, p: usize, kind: u8, n: [u8; 32]) -> Vec<u8> {
    let mut d = MAGIC.to_vec();
    d.extend([role as u8, p as u8, kind]);
    d.extend(n);
    if kind >= 3 {
        d.resize(MTU - 32, 0);
    }
    let tag = hmac::sign(k, &d);
    d.extend(tag.as_ref());
    d
}
fn parse(k: &hmac::Key, role: usize, p: usize, d: &[u8]) -> Option<(u8, [u8; 32])> {
    if !matches!(d.len(), SMALL | MTU)
        || !d.starts_with(MAGIC)
        || d[8] != role as u8
        || d[9] != p as u8
    {
        return None;
    }
    let kind = d[10];
    if !matches!(kind, 1..=4) || (kind >= 3) != (d.len() == MTU) {
        return None;
    }
    let end = d.len() - 32;
    hmac::verify(k, &d[..end], &d[end..]).ok()?;
    Some((kind, d[11..HEAD].try_into().ok()?))
}
#[derive(Default)]
struct ProofState {
    seen: [bool; 2],
    rtt: [Option<Duration>; 2],
    out: Vec<([u8; 32], u8, Tick)>,
}
impl ProofState {
    fn small(&self) -> bool {
        self.seen[0] && self.rtt[0].is_some()
    }
    fn result(&self) -> Option<Duration> {
        if self.small() && self.seen[1] {
            Some(self.rtt[0]?.max(self.rtt[1]?))
        } else {
            None
        }
    }
}
struct Proof {
    socket: UdpSocket,
    samples: [Option<Duration>; 4],
    sent: usize,
}
// One task owns each socket and demultiplexes two authenticated pair IDs.
// No concurrent reads on one socket, no candidate discovery beyond the fixture.
async fn prove(
    s: UdpSocket,
    dest: [SocketAddr; 2],
    role: usize,
    slot: usize,
    secret: [u8; 32],
    attempt: [u8; 32],
    enabled: u8,
    start: Tick,
    ready: Arc<[AtomicU8; 2]>,
) -> Result<Proof> {
    assert!(dest.iter().all(|x| x.ip().is_loopback()));
    let s = AsyncUdp::from_std(s)?;
    let keys: [hmac::Key; 2] =
        std::array::from_fn(|i| pair_key(secret, attempt, pair(role, slot, i)));
    let mut active: Vec<_> = (0..2)
        .filter(|i| enabled & (1 << pair(role, slot, *i)) != 0)
        .collect();
    // Retain the original matching candidate as the first two probes. Cross-pairs
    // enter the same bounded window only if the initial path has not settled.
    active.sort_by_key(|i| (*i != slot, *i));
    let mut state: [ProofState; 2] = std::array::from_fn(|_| ProofState::default());
    let deadline = start + WINDOW;
    let mut tick = time::interval_at(start, Duration::from_millis(40));
    tick.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
    let mut finish: Option<Tick> = None;
    let mut sent = 0;
    let mut received = 0;
    let mut buf = [0u8; MTU + 1];
    time::sleep_until(start).await;
    loop {
        let end = finish.unwrap_or(deadline).min(deadline);
        tokio::select! {biased;
         _=time::sleep_until(end)=>break,
         _=tick.tick()=>{
          if ready[0].load(Ordering::Acquire)&ready[1].load(Ordering::Acquire)!=0&&finish.is_none(){finish=Some(Tick::now()+Duration::from_millis(120));}
          if active.is_empty()||sent>=LIMIT{continue;}
          let i=active[if sent<2{0}else{(sent-1)%active.len()}];let p=pair(role,slot,i);let kind=if state[i].small() && sent%5!=4{3}else{1};let n=nonce()?;
          state[i].out.push((n,kind,Tick::now()));time::timeout_at(end,s.send_to(&frame(&keys[i],role,p,kind,n),dest[i])).await??;sent+=1;
         },
         r=s.recv_from(&mut buf)=>{
          let(n,from)=r?;received+=1;if received>256{return Err("receive budget".into());}
          let Some(i)=dest.iter().position(|x|*x==from)else{continue;};
          let p=pair(role,slot,i);if enabled&(1<<p)==0{continue;}
          let Some((kind,n))=parse(&keys[i],1-role,p,&buf[..n])else{continue;};
          if kind==1||kind==3{state[i].seen[(kind/2)as usize]=true;time::timeout_at(end,s.send_to(&frame(&keys[i],role,p,kind+1,n),from)).await??;}
          else if let Some(j)=state[i].out.iter().position(|(c,k,_)|*c==n&&*k+1==kind){
           let(_,k,t)=state[i].out.swap_remove(j);let i2=(k/2)as usize;let dt=t.elapsed();
           state[i].rtt[i2]=Some(state[i].rtt[i2].map_or(dt,|x|x.min(dt)));
          }
          if state[i].result().is_some(){ready[role].fetch_or(1<<p,Ordering::AcqRel);}
         }
        }
    }
    let mut samples = [None; 4];
    for i in 0..2 {
        samples[pair(role, slot, i)] = state[i].result();
    }
    Ok(Proof {
        socket: s.into_std()?,
        samples,
        sent,
    })
}
#[derive(Clone, Copy)]
struct Filter {
    allowed: u8,
    oneway: u8,
    blackout: u64,
    drop_every: usize,
    small_only: u8,
}
struct Gate {
    stop: Arc<AtomicBool>,
    datagrams: Arc<AtomicUsize>,
    worker: Option<thread::JoinHandle<()>>,
}
impl Drop for Gate {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(h) = self.worker.take() {
            h.join().expect("fixture");
        }
    }
}
fn fixture(inner: [[SocketAddr; 2]; 2], cfg: Filter) -> Result<([[SocketAddr; 2]; 2], Gate)> {
    let sockets = [[bind()?, bind()?], [bind()?, bind()?]];
    let pub_addr = [
        [sockets[0][0].local_addr()?, sockets[0][1].local_addr()?],
        [sockets[1][0].local_addr()?, sockets[1][1].local_addr()?],
    ];
    let stop = Arc::new(AtomicBool::new(false));
    let datagrams = Arc::new(AtomicUsize::new(0));
    let (s, c) = (stop.clone(), datagrams.clone());
    let worker = thread::spawn(move || {
        let now = Instant::now();
        let mut opened: [[Option<Instant>; 4]; 2] = [[None; 4]; 2];
        let mut ordinal = [0; 4];
        let mut buf = [0u8; 65536];
        while !s.load(Ordering::Acquire) {
            for to in 0..2 {
                for dst in 0..2 {
                    for _ in 0..32 {
                        match sockets[to][dst].recv_from(&mut buf) {
                            Ok((n, source)) => {
                                let from = 1 - to;
                                let Some(src) = inner[from].iter().position(|a| *a == source)
                                else {
                                    continue;
                                };
                                let p = pair(from, src, dst);
                                let t = Instant::now();
                                opened[from][p] = Some(t);
                                ordinal[p] += 1;
                                c.fetch_add(1, Ordering::Relaxed);
                                if cfg.allowed & (1 << p) == 0
                                    || (cfg.oneway & (1 << p) != 0 && from == 1)
                                    || now.elapsed() < Duration::from_millis(cfg.blackout)
                                    || (cfg.drop_every > 0 && ordinal[p] % cfg.drop_every == 0)
                                    || (cfg.small_only & (1 << p) != 0 && n >= MTU)
                                    || !opened[to][p].is_some_and(|x| {
                                        t.duration_since(x) < Duration::from_secs(4)
                                    })
                                {
                                    continue;
                                }
                                let _ = sockets[from][src].send_to(&buf[..n], inner[to][dst]);
                            }
                            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                            Err(e) => panic!("{e}"),
                        }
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
            datagrams,
            worker: Some(worker),
        },
    ))
}
fn tls(wrong: bool) -> Result<(ClientConfig, ServerConfig)> {
    let host = rcgen::generate_simple_self_signed(vec!["localhost".into()])?;
    let ctrl = rcgen::generate_simple_self_signed(vec!["controller.localhost".into()])?;
    let fake = rcgen::generate_simple_self_signed(vec!["fake.localhost".into()])?;
    let mut roots = rustls::RootCertStore::empty();
    roots.add(ctrl.cert.der().clone())?;
    let verifier = rustls::server::WebPkiClientVerifier::builder(Arc::new(roots)).build()?;
    let server = rustls::ServerConfig::builder()
        .with_client_cert_verifier(verifier)
        .with_single_cert(
            vec![host.cert.der().clone()],
            PrivatePkcs8KeyDer::from(host.key_pair.serialize_der()).into(),
        )?;
    let mut roots = rustls::RootCertStore::empty();
    roots.add(host.cert.der().clone())?;
    let ctrl = if wrong { fake } else { ctrl };
    let client = rustls::ClientConfig::builder()
        .with_root_certificates(roots)
        .with_client_auth_cert(
            vec![ctrl.cert.der().clone()],
            PrivatePkcs8KeyDer::from(ctrl.key_pair.serialize_der()).into(),
        )?;
    Ok((
        ClientConfig::new(Arc::new(QuicClientConfig::try_from(client)?)),
        ServerConfig::with_crypto(Arc::new(QuicServerConfig::try_from(server)?)),
    ))
}
async fn exchange(
    a: UdpSocket,
    b: UdpSocket,
    peer: SocketAddr,
    expected: SocketAddr,
    wrong: bool,
) -> Result<()> {
    let local = [a.local_addr()?, b.local_addr()?];
    let (client, server) = tls(wrong)?;
    let mut c = Endpoint::new(
        EndpointConfig::default(),
        None,
        a,
        Arc::new(quinn::TokioRuntime),
    )?;
    let h = Endpoint::new(
        EndpointConfig::default(),
        Some(server),
        b,
        Arc::new(quinn::TokioRuntime),
    )?;
    assert_eq!([c.local_addr()?, h.local_addr()?], local);
    c.set_default_client_config(client);
    let (cconn, hconn) = tokio::try_join!(
        async { Ok::<_, Box<dyn Error + Send + Sync>>(c.connect(peer, "localhost")?.await?) },
        async { Ok::<_, Box<dyn Error + Send + Sync>>(h.accept().await.ok_or("no host")?.await?) }
    )?;
    if cconn.remote_address() != peer || hconn.remote_address() != expected {
        return Err("path mismatch".into());
    }
    let challenge = nonce()?;
    tokio::try_join!(
        async {
            let (mut w, mut r) = cconn.open_bi().await?;
            w.write_all(&challenge).await?;
            w.finish()?;
            if r.read_to_end(33).await? != challenge {
                return Err("echo".into());
            }
            Ok::<_, Box<dyn Error + Send + Sync>>(())
        },
        async {
            let (mut w, mut r) = hconn.accept_bi().await?;
            let d = r.read_to_end(33).await?;
            if d.len() != 32 {
                return Err("challenge".into());
            }
            w.write_all(&d).await?;
            w.finish()?;
            w.stopped().await?;
            Ok::<_, Box<dyn Error + Send + Sync>>(())
        }
    )?;
    c.close(0u32.into(), b"done");
    h.close(0u32.into(), b"done");
    Ok(())
}
fn nominate(a: [Option<Duration>; 4], b: [Option<Duration>; 4]) -> Option<usize> {
    (0..4)
        .filter_map(|p| Some((a[p]?.max(b[p]?), p)))
        .min()
        .map(|(_, p)| p)
}
async fn run(
    name: &str,
    enabled: u8,
    cfg: Filter,
    wrong_key: bool,
    wrong_cert: bool,
    expected: bool,
) -> Result<()> {
    let (a0, a1, b0, b1) = (bind()?, bind()?, bind()?, bind()?);
    let (pub_addr, gate) = fixture(
        [
            [a0.local_addr()?, a1.local_addr()?],
            [b0.local_addr()?, b1.local_addr()?],
        ],
        cfg,
    )?;
    let secret = nonce()?;
    let other = if wrong_key { nonce()? } else { secret };
    let attempt = nonce()?;
    let ready = Arc::new([AtomicU8::new(0), AtomicU8::new(0)]);
    let start = Tick::now() + Duration::from_millis(30);
    let (a0, a1, b0, b1) = tokio::try_join!(
        prove(
            a0,
            pub_addr[1],
            0,
            0,
            secret,
            attempt,
            enabled,
            start,
            ready.clone()
        ),
        prove(
            a1,
            pub_addr[1],
            0,
            1,
            secret,
            attempt,
            enabled,
            start,
            ready.clone()
        ),
        prove(
            b0,
            pub_addr[0],
            1,
            0,
            other,
            attempt,
            enabled,
            start,
            ready.clone()
        ),
        prove(
            b1,
            pub_addr[0],
            1,
            1,
            other,
            attempt,
            enabled,
            start,
            ready.clone()
        )
    )?;
    let sent = a0.sent + a1.sent + b0.sent + b1.sent;
    assert!(sent <= 4 * LIMIT);
    let selected = nominate(
        [a0.samples[0], a0.samples[1], a1.samples[2], a1.samples[3]],
        [b0.samples[0], b1.samples[1], b0.samples[2], b1.samples[3]],
    );
    let (mut a, mut b) = (
        [Some(a0.socket), Some(a1.socket)],
        [Some(b0.socket), Some(b1.socket)],
    );
    let ok = if let Some(p) = selected {
        time::timeout(
            Duration::from_secs(3),
            exchange(
                a[p / 2].take().unwrap(),
                b[p % 2].take().unwrap(),
                pub_addr[1][p % 2],
                pub_addr[0][p / 2],
                wrong_cert,
            ),
        )
        .await
        .is_ok_and(|r| r.is_ok())
    } else {
        false
    };
    println!(
        "{name}: selected={selected:?}, QUIC_echo={ok}, ms={}, probes={sent}, datagrams={}",
        start.elapsed().as_millis(),
        gate.datagrams.load(Ordering::Relaxed)
    );
    assert_eq!(ok, expected, "{name}");
    Ok(())
}
#[tokio::main]
async fn main() -> Result<()> {
    rustls::crypto::ring::default_provider()
        .install_default()
        .ok();
    let base = Filter {
        allowed: 15,
        oneway: 0,
        blackout: 0,
        drop_every: 0,
        small_only: 0,
    };
    run("ordinary-matching", 9, base, false, false, true).await?;
    run("ordinary-matrix", 15, base, false, false, true).await?;
    let cross = Filter { allowed: 2, ..base };
    run("cross-only-original", 9, cross, false, false, false).await?;
    run("cross-only-matrix", 15, cross, false, false, true).await?;
    run(
        "reverse-cross-only",
        15,
        Filter { allowed: 4, ..base },
        false,
        false,
        true,
    )
    .await?;
    run(
        "cross-filter-loss",
        15,
        Filter {
            blackout: 200,
            drop_every: 5,
            ..cross
        },
        false,
        false,
        true,
    )
    .await?;
    run(
        "one-way-rejected",
        15,
        Filter { oneway: 2, ..cross },
        false,
        false,
        false,
    )
    .await?;
    run(
        "small-only-rejected",
        15,
        Filter {
            small_only: 2,
            ..cross
        },
        false,
        false,
        false,
    )
    .await?;
    run("wrong-key-rejected", 15, cross, true, false, false).await?;
    run("wrong-certificate-rejected", 15, cross, false, true, false).await?;
    run(
        "permanently-blocked",
        15,
        Filter { allowed: 0, ..base },
        false,
        false,
        false,
    )
    .await?;
    println!("11/11 isolated matrix scenarios PASS");
    Ok(())
}
