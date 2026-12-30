//! Local-only wide candidate matrix, derived from our own 2x2 lab. Product unchanged.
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
        atomic::{AtomicBool, AtomicU16, AtomicUsize, Ordering},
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
const N: usize = 4;
const PAIRS: usize = N * N;
const MAGIC: &[u8; 8] = b"ZZQwide1";
const HEAD: usize = 43;
const SMALL: usize = 75;
const MTU: usize = 1200;
const WINDOW: Duration = Duration::from_millis(2800);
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
        N * slot + remote
    } else {
        N * remote + slot
    }
}
fn pair_key(secret: [u8; 32], attempt: [u8; 32], pair: usize) -> hmac::Key {
    let mut d = b"ZZLink-wide-matrix-lab-v1".to_vec();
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
    large_checks: u8,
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
    samples: [Option<Duration>; PAIRS],
    sent: usize,
}
// One task owns each socket and demultiplexes two authenticated pair IDs.
// No concurrent reads on one socket, no candidate discovery beyond the fixture.
async fn prove(
    s: UdpSocket,
    dest: [SocketAddr; N],
    role: usize,
    slot: usize,
    secret: [u8; 32],
    attempt: [u8; 32],
    enabled: u16,
    start: Tick,
    ready: Arc<[AtomicU16; 2]>,
) -> Result<Proof> {
    assert!(dest.iter().all(|x| x.ip().is_loopback()));
    let s = AsyncUdp::from_std(s)?;
    let keys: [hmac::Key; N] =
        std::array::from_fn(|i| pair_key(secret, attempt, pair(role, slot, i)));
    let mut active: Vec<_> = (0..N)
        .filter(|i| enabled & (1 << pair(role, slot, *i)) != 0)
        .collect();
    // Retain the original matching candidate as the first two probes. Cross-pairs
    // enter the same bounded window only if the initial path has not settled.
    active.sort_by_key(|i| (*i != slot, *i));
    let mut state: [ProofState; N] = std::array::from_fn(|_| ProofState::default());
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
          let i=active.iter().copied().find(|i|state[*i].small()&&state[*i].result().is_none()&&state[*i].large_checks<4)
              .unwrap_or_else(||active[if sent<2{0}else{(sent-1)%active.len()}]);
          let p=pair(role,slot,i);let kind=if state[i].small()&&state[i].result().is_none()&&state[i].large_checks<4{
              state[i].large_checks+=1;3
          }else{1};let n=nonce()?;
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
    let mut samples = [None; PAIRS];
    for i in 0..N {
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
    allowed: u16,
    oneway: u16,
    blackout: u64,
    drop_every: usize,
    small_only: u16,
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
fn fixture(inner: [[SocketAddr; N]; 2], cfg: Filter) -> Result<([[SocketAddr; N]; 2], Gate)> {
    let sockets = [
        [bind()?, bind()?, bind()?, bind()?],
        [bind()?, bind()?, bind()?, bind()?],
    ];
    let pub_addr = [
        [
            sockets[0][0].local_addr()?,
            sockets[0][1].local_addr()?,
            sockets[0][2].local_addr()?,
            sockets[0][3].local_addr()?,
        ],
        [
            sockets[1][0].local_addr()?,
            sockets[1][1].local_addr()?,
            sockets[1][2].local_addr()?,
            sockets[1][3].local_addr()?,
        ],
    ];
    let stop = Arc::new(AtomicBool::new(false));
    let datagrams = Arc::new(AtomicUsize::new(0));
    let (s, c) = (stop.clone(), datagrams.clone());
    let worker = thread::spawn(move || {
        let now = Instant::now();
        let mut opened: [[Option<Instant>; PAIRS]; 2] = [[None; PAIRS]; 2];
        let mut ordinal = [0; PAIRS];
        let mut buf = [0u8; 65536];
        while !s.load(Ordering::Acquire) {
            for to in 0..2 {
                for dst in 0..N {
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
fn nominate(a: [Option<Duration>; PAIRS], b: [Option<Duration>; PAIRS]) -> Option<usize> {
    (0..PAIRS)
        .filter_map(|p| Some((a[p]?.max(b[p]?), p)))
        .min()
        .map(|(_, p)| p)
}
async fn run(
    name: &str,
    enabled: u16,
    cfg: Filter,
    wrong_key: bool,
    wrong_cert: bool,
    expected: bool,
) -> Result<()> {
    let mut sockets = Vec::new();
    for _ in 0..2 * N {
        sockets.push(bind()?);
    }
    let addr: [[SocketAddr; N]; 2] =
        std::array::from_fn(|r| std::array::from_fn(|i| sockets[r * N + i].local_addr().unwrap()));
    let (pub_addr, gate) = fixture(addr, cfg)?;
    let secret = nonce()?;
    let other = if wrong_key { nonce()? } else { secret };
    let attempt = nonce()?;
    let ready = Arc::new([AtomicU16::new(0), AtomicU16::new(0)]);
    let start = Tick::now() + Duration::from_millis(30);
    let mut tasks = Vec::new();
    for (index, s) in sockets.into_iter().enumerate() {
        let role = index / N;
        let slot = index % N;
        let r = ready.clone();
        tasks.push(tokio::spawn(prove(
            s,
            pub_addr[1 - role],
            role,
            slot,
            if role == 0 { secret } else { other },
            attempt,
            enabled,
            start,
            r,
        )));
    }
    let mut result = Vec::new();
    for task in tasks {
        result.push(task.await??);
    }
    let sent: usize = result.iter().map(|p| p.sent).sum();
    assert!(sent <= 2 * N * LIMIT);
    let a: [Option<Duration>; PAIRS] = std::array::from_fn(|p| result[p / N].samples[p]);
    let b: [Option<Duration>; PAIRS] = std::array::from_fn(|p| result[N + p % N].samples[p]);
    let selected = nominate(a, b);
    let mut sockets: Vec<_> = result.into_iter().map(|p| Some(p.socket)).collect();
    let ok = if let Some(p) = selected {
        time::timeout(
            Duration::from_secs(3),
            exchange(
                sockets[p / N].take().unwrap(),
                sockets[N + p % N].take().unwrap(),
                pub_addr[1][p % N],
                pub_addr[0][p / N],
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
    const TWO: u16 = (1 << 0) | (1 << 1) | (1 << 4) | (1 << 5);
    const WIDE: u16 = u16::MAX;
    let base = Filter {
        allowed: WIDE,
        oneway: 0,
        blackout: 0,
        drop_every: 0,
        small_only: 0,
    };
    run("ordinary-two", TWO, base, false, false, true).await?;
    run("ordinary-wide", WIDE, base, false, false, true).await?;
    let rare = Filter {
        allowed: 1 << 14,
        ..base
    };
    run("rare-pair-two", TWO, rare, false, false, false).await?;
    run("rare-pair-wide", WIDE, rare, false, false, true).await?;
    run(
        "reverse-rare-wide",
        WIDE,
        Filter {
            allowed: 1 << 11,
            ..base
        },
        false,
        false,
        true,
    )
    .await?;
    run(
        "rare-pair-blackout-loss",
        WIDE,
        Filter {
            blackout: 200,
            drop_every: 5,
            ..rare
        },
        false,
        false,
        true,
    )
    .await?;
    run(
        "rare-one-way",
        WIDE,
        Filter {
            oneway: rare.allowed,
            ..rare
        },
        false,
        false,
        false,
    )
    .await?;
    run(
        "rare-small-only",
        WIDE,
        Filter {
            small_only: rare.allowed,
            ..rare
        },
        false,
        false,
        false,
    )
    .await?;
    run("wrong-key", WIDE, rare, true, false, false).await?;
    run("wrong-certificate", WIDE, rare, false, true, false).await?;
    run(
        "permanently-blocked",
        WIDE,
        Filter { allowed: 0, ..base },
        false,
        false,
        false,
    )
    .await?;
    println!("11/11 wide matrix scenarios PASS");
    Ok(())
}
