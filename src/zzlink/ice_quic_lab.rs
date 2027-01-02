//! Isolated ICE-only -> Quinn adapter proof. No PeerConnection, DTLS/SCTP,
//! public STUN or TURN. This is NOT a production path or WAN acceptance.
use super::*;
#[cfg(not(all(target_os = "android", feature = "zzlink-ice-quic-experimental")))]
use hbb_common::webrtc::{zzlink_ice as ice, zzlink_ice_util as ice_util};
#[cfg(all(target_os = "android", feature = "zzlink-ice-quic-experimental"))]
use {zzlink_scoped_ice as ice, zzlink_scoped_ice_util as ice_util};
use ice_util::Conn;
use ice::{
    agent::{agent_config::AgentConfig, Agent},
    candidate::{candidate_base::unmarshal_candidate, Candidate, CandidatePair, CandidateType},
    mdns::MulticastDnsMode,
    network_type::NetworkType,
};
use quinn::{
    udp::{RecvMeta, Transmit},
    AsyncUdpSocket, UdpPoller,
};
use std::{
    collections::VecDeque,
    io::IoSliceMut,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Mutex,
    },
    task::Waker,
};
use tokio::sync::{mpsc, oneshot, Notify};
const MAX_TX: usize = 16;
const MAX_RX: usize = 128;
const POOL_MAX_CAPACITY: usize = 4096;
const MAX_DATAGRAM: usize = 4096;
#[derive(Default, Debug)]
struct Queues {
    tx: VecDeque<Vec<u8>>,
    rx: VecDeque<Vec<u8>>,
    tx_pool: Vec<Vec<u8>>,
    rx_pool: Vec<Vec<u8>>,
    read: Option<Waker>,
    write: Vec<Waker>,
    closed: bool,
}
#[derive(Debug)]
struct Shared {
    q: Mutex<Queues>,
    ready: Notify,
    local: SocketAddr,
    remote: SocketAddr,
    pooled: bool,
    tx_allocations: AtomicU64,
    rx_allocations: AtomicU64,
    rx_polls: AtomicU64,
    rx_datagrams: AtomicU64,
}
impl Shared {
    fn close(&self) {
        let (read, write) = {
            let mut q = self.q.lock().unwrap();
            q.closed = true;
            (q.read.take(), std::mem::take(&mut q.write))
        };
        if let Some(w) = read {
            w.wake();
        }
        for w in write {
            w.wake();
        }
        self.ready.notify_waiters();
    }
}
// Close an Agent even if offer parsing, gathering or dial is cancelled.
// Explicit success closes synchronously; the Drop path is a single cleanup
// task on the same runtime, never an unmanaged process or network retry.
struct AgentGuard {
    agent: Option<Arc<Agent>>,
}
impl AgentGuard {
    fn new(agent: Agent) -> Self {
        Self {
            agent: Some(Arc::new(agent)),
        }
    }
    fn arc(&self) -> Arc<Agent> {
        self.agent.as_ref().expect("live ICE agent").clone()
    }
    async fn finish(mut self) -> ResultType<()> {
        if let Some(a) = self.agent.take() {
            tokio::spawn(async move { a.close().await }).await??;
        }
        Ok(())
    }
}
impl std::ops::Deref for AgentGuard {
    type Target = Agent;
    fn deref(&self) -> &Agent {
        self.agent.as_ref().expect("live ICE agent")
    }
}
impl Drop for AgentGuard {
    fn drop(&mut self) {
        if let Some(a) = self.agent.take() {
            if let Ok(runtime) = tokio::runtime::Handle::try_current() {
                runtime.spawn(async move {
                    let _ = a.close().await;
                });
            }
        }
    }
}
// Scope for a signaled public candidate: globally routed IPv6 host
// addresses may be useful without NAT. Never accept IPv4 mapped, loopback,
// link-local, ULA, multicast, documentation, or obsolete transition space.
fn public_ice_address(addr: SocketAddr) -> ResultType<()> {
    match addr {
        SocketAddr::V4(_) => {
            address(addr, false)?;
        }
        SocketAddr::V6(v6) => {
            let oct = v6.ip().octets();
            if v6.port() == 0
                || v6.scope_id() != 0
                || v6.flowinfo() != 0
                || oct[0] & 0xe0 != 0x20
                || (oct[0] == 0x20
                    && oct[1] == 0x01
                    && (oct[2] < 2 || (oct[2] == 0x0d && oct[3] == 0xb8)))
                || (oct[0] == 0x20 && oct[1] == 0x02)
                || (oct[0] == 0x3f && oct[1] == 0xff && oct[2] & 0xf0 == 0)
            {
                bail!("not a globally scoped direct IPv6 candidate");
            }
        }
    }
    Ok(())
}
#[test]
fn ice_quic_public_address_scope_is_fail_closed() {
    for addr in [
        "[::1]:9000",
        "[::]:9000",
        "[::ffff:8.8.8.8]:9000",
        "[fc00::1]:9000",
        "[fe80::1%2]:9000",
        "[ff02::1]:9000",
        "[2001:db8::1]:9000",
        "[2001:0::1]:9000",
        "[2002::1]:9000",
        "[3fff::1]:9000",
        "[2606:4700::1]:0",
        "127.0.0.1:9000",
        "192.168.1.1:9000",
    ] {
        assert!(
            public_ice_address(addr.parse().unwrap()).is_err(),
            "scope accepted invalid candidate"
        );
    }
    for addr in ["[2606:4700::1]:9000", "[2400:cb00::1]:9000", "8.8.8.8:9000"] {
        assert!(public_ice_address(addr.parse().unwrap()).is_ok());
    }
}
#[tokio::test]
async fn ice_quic_cancelled_agent_closes_real_udp_candidates() {
    use ice::state::ConnectionState;
    let a = AgentGuard::new(
        Agent::new(AgentConfig {
            include_loopback: true,
            ip_filter: Arc::new(Some(Box::new(|ip| ip.is_loopback() && ip.is_ipv4()))),
            network_types: vec![NetworkType::Udp4],
            candidate_types: vec![CandidateType::Host],
            multicast_dns_mode: MulticastDnsMode::Disabled,
            ..Default::default()
        })
        .await
        .unwrap(),
    );
    let (tx, rx) = oneshot::channel();
    let mut tx = Some(tx);
    a.on_connection_state_change(Box::new(move |state| {
        let tx = if state == ConnectionState::Closed {
            tx.take()
        } else {
            None
        };
        Box::pin(async move {
            if let Some(t) = tx {
                let _ = t.send(());
            }
        })
    }));
    let (done_tx, done_rx) = oneshot::channel();
    let mut done_tx = Some(done_tx);
    a.on_candidate(Box::new(move |candidate| {
        let tx = if candidate.is_none() {
            done_tx.take()
        } else {
            None
        };
        Box::pin(async move {
            if let Some(t) = tx {
                let _ = t.send(());
            }
        })
    }));
    a.gather_candidates().unwrap();
    timeout(Duration::from_secs(2), done_rx)
        .await
        .unwrap()
        .unwrap();
    assert!(!a.get_local_candidates().await.unwrap().is_empty());
    let agent = a.arc();
    drop(a);
    timeout(Duration::from_secs(3), rx).await.unwrap().unwrap();
    assert!(agent.close().await.is_err(), "agent was not already closed");
}
struct IceSocket {
    shared: Arc<Shared>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}
impl std::fmt::Debug for IceSocket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("bounded pinned ICE datagram socket")
    }
}
impl Drop for IceSocket {
    fn drop(&mut self) {
        self.shared.close();
        for t in &self.tasks {
            t.abort();
        }
    }
}
fn pinned(agent: &Agent, pair: &Arc<CandidatePair>) -> bool {
    agent
        .get_selected_candidate_pair()
        .is_some_and(|p| Arc::ptr_eq(&p, pair))
}
impl IceSocket {
    fn new(agent: Arc<Agent>, conn: Arc<dyn Conn + Send + Sync>) -> ResultType<Arc<Self>> {
        Self::with_scope(agent, conn, true)
    }
    fn with_scope(
        agent: Arc<Agent>,
        conn: Arc<dyn Conn + Send + Sync>,
        fixture: bool,
    ) -> ResultType<Arc<Self>> {
        Self::with_mode(agent, conn, fixture, true)
    }
    fn with_mode(
        agent: Arc<Agent>,
        conn: Arc<dyn Conn + Send + Sync>,
        fixture: bool,
        pooled: bool,
    ) -> ResultType<Arc<Self>> {
        let pair = agent
            .get_selected_candidate_pair()
            .ok_or_else(|| anyhow!("ICE not selected"))?;
        let local = pair.local.addr();
        let remote = pair.remote.addr();
        if pair.local.candidate_type() == CandidateType::Relay
            || pair.remote.candidate_type() == CandidateType::Relay
        {
            bail!("ICE relay candidates prohibited");
        }
        if fixture {
            if !local.ip().is_loopback() || !remote.ip().is_loopback() {
                bail!("fixture requires loopback");
            }
        } else {
            let private_local = match local {
                SocketAddr::V4(v) => {
                    v.port() != 0
                        && (v.ip().is_private()
                            || (v.ip().octets()[0] == 100 && v.ip().octets()[1] & 0xc0 == 0x40))
                }
                _ => false,
            };
            if !private_local {
                public_ice_address(local)?;
            }
            public_ice_address(remote)?;
        }
        if conn.local_addr()? != local || conn.remote_addr() != Some(remote) {
            bail!("ICE address mismatch");
        }
        let shared = Arc::new(Shared {
            q: Mutex::new(Queues::default()),
            ready: Notify::new(),
            local,
            remote,
            pooled,
            tx_allocations: AtomicU64::new(0),
            rx_allocations: AtomicU64::new(0),
            rx_polls: AtomicU64::new(0),
            rx_datagrams: AtomicU64::new(0),
        });
        let send = shared.clone();
        let send_agent = agent.clone();
        let send_pair = pair.clone();
        let tx = tokio::spawn(async move {
            loop {
                let waiting = send.ready.notified();
                tokio::pin!(waiting);
                let (closed, item, wake) = {
                    let mut q = send.q.lock().unwrap();
                    let i = q.tx.pop_front();
                    let w = if i.is_some() {
                        std::mem::take(&mut q.write)
                    } else {
                        vec![]
                    };
                    (q.closed, i, w)
                };
                for w in wake {
                    w.wake();
                }
                if closed {
                    break;
                }
                if let Some(mut data) = item {
                    // Use the exact nominated pair object to write, not whichever
                    // pair happens to have become selected while the task queued.
                    if !pinned(&send_agent, &send_pair)
                        || !matches!(send_pair.write(&data).await,Ok(n)if n==data.len())
                    {
                        send.close();
                        break;
                    }
                    if !pinned(&send_agent, &send_pair) {
                        send.close();
                        break;
                    }
                    if send.pooled && data.capacity() <= POOL_MAX_CAPACITY {
                        let mut q = send.q.lock().unwrap();
                        if !q.closed && q.tx_pool.len() < MAX_TX {
                            data.clear();
                            q.tx_pool.push(data);
                        }
                    }
                } else {
                    waiting.await;
                }
            }
        });
        let recv = shared.clone();
        let recv_agent = agent.clone();
        let recv_pair = pair.clone();
        let rx = tokio::spawn(async move {
            let mut buf = vec![0u8; 65536];
            loop {
                if !pinned(&recv_agent, &recv_pair) {
                    recv.close();
                    break;
                }
                let result = conn.recv_from(&mut buf).await;
                let Ok((n, source)) = result else {
                    recv.close();
                    break;
                };
                if source != recv.remote || !pinned(&recv_agent, &recv_pair) || n > buf.len() {
                    recv.close();
                    break;
                }
                // A malformed/oversized UDP packet is not a path failure.
                // Quinn's current MTU upper bound is 1452 bytes; 4096 keeps
                // headroom while bounding queued/pool memory per candidate.
                if n == 0 || n > MAX_DATAGRAM {
                    continue;
                }
                // AgentConn exposes the selected pair, not raw per-datagram source
                // metadata. The selected-pair guards and real TLS are mandatory.
                let wake = {
                    let mut q = recv.q.lock().unwrap();
                    if q.closed {
                        break;
                    }
                    if q.rx.len() == MAX_RX {
                        None
                    } else {
                        let mut data = if recv.pooled {
                            q.rx_pool.pop().unwrap_or_default()
                        } else {
                            Vec::new()
                        };
                        if data.capacity() < n {
                            recv.rx_allocations.fetch_add(1, Ordering::Relaxed);
                            data.reserve_exact(n);
                        }
                        data.extend_from_slice(&buf[..n]);
                        q.rx.push_back(data);
                        q.read.take()
                    }
                };
                if let Some(w) = wake {
                    w.wake();
                }
            }
        });
        let monitor = shared.clone();
        let guard = tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_millis(100));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tick.tick().await;
                if !pinned(&agent, &pair) {
                    monitor.close();
                    break;
                }
            }
        });
        Ok(Arc::new(Self {
            shared,
            tasks: vec![tx, rx, guard],
        }))
    }
}
#[derive(Debug)]
struct Writable(Arc<Shared>);
impl UdpPoller for Writable {
    fn poll_writable(self: Pin<&mut Self>, cx: &mut Context) -> Poll<io::Result<()>> {
        let mut q = self.0.q.lock().unwrap();
        if q.closed {
            return Poll::Ready(Err(io::ErrorKind::BrokenPipe.into()));
        }
        if q.tx.len() < MAX_TX {
            return Poll::Ready(Ok(()));
        }
        if !q.write.iter().any(|w| w.will_wake(cx.waker())) {
            if q.write.len() >= 32 {
                return Poll::Ready(Err(io::ErrorKind::WouldBlock.into()));
            }
            q.write.push(cx.waker().clone());
        }
        Poll::Pending
    }
}
impl AsyncUdpSocket for IceSocket {
    fn create_io_poller(self: Arc<Self>) -> Pin<Box<dyn UdpPoller>> {
        Box::pin(Writable(self.shared.clone()))
    }
    fn try_send(&self, t: &Transmit) -> io::Result<()> {
        if t.destination != self.shared.remote
            || t.contents.is_empty()
            || t.contents.len() > MAX_DATAGRAM
            || t.segment_size.is_some()
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let mut q = self.shared.q.lock().unwrap();
        if q.closed {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        if q.tx.len() >= MAX_TX {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let mut data = if self.shared.pooled {
            q.tx_pool.pop().unwrap_or_default()
        } else {
            Vec::new()
        };
        if data.capacity() < t.contents.len() {
            self.shared.tx_allocations.fetch_add(1, Ordering::Relaxed);
            data.reserve_exact(t.contents.len());
        }
        data.extend_from_slice(t.contents);
        q.tx.push_back(data);
        drop(q);
        self.shared.ready.notify_one();
        Ok(())
    }
    fn poll_recv(
        &self,
        cx: &mut Context,
        bufs: &mut [io::IoSliceMut<'_>],
        meta: &mut [RecvMeta],
    ) -> Poll<io::Result<usize>> {
        let mut q = self.shared.q.lock().unwrap();
        if q.closed {
            return Poll::Ready(Err(io::ErrorKind::BrokenPipe.into()));
        }
        if bufs.is_empty() || meta.is_empty() {
            return Poll::Ready(Err(io::ErrorKind::InvalidInput.into()));
        }
        if q.rx.is_empty() {
            q.read = Some(cx.waker().clone());
            return Poll::Pending;
        }
        let limit = if self.shared.pooled {
            bufs.len().min(meta.len())
        } else {
            1
        };
        let mut received = 0;
        while received < limit {
            let Some(mut data) = q.rx.pop_front() else {
                break;
            };
            if data.len() > bufs[received].len() {
                // Dropping an oversize datagram is preferable to making the
                // endpoint fail; valid QUIC packets still pass normal AEAD checks.
                continue;
            }
            bufs[received][..data.len()].copy_from_slice(&data);
            meta[received] = RecvMeta {
                addr: self.shared.remote,
                len: data.len(),
                stride: data.len(),
                ecn: None,
                dst_ip: Some(self.shared.local.ip()),
            };
            received += 1;
            if self.shared.pooled
                && data.capacity() <= POOL_MAX_CAPACITY
                && q.rx_pool.len() < MAX_RX
            {
                data.clear();
                q.rx_pool.push(data);
            }
        }
        if received == 0 {
            q.read = Some(cx.waker().clone());
            return Poll::Pending;
        }
        self.shared.rx_polls.fetch_add(1, Ordering::Relaxed);
        self.shared
            .rx_datagrams
            .fetch_add(received as u64, Ordering::Relaxed);
        Poll::Ready(Ok(received))
    }
    fn local_addr(&self) -> io::Result<SocketAddr> {
        Ok(self.shared.local)
    }
    fn may_fragment(&self) -> bool {
        true
    }
}

// Isolated owner-bound trickle codec. Production integration must additionally
// authenticate the initial offer and bind both certificates to the owner.
const TRICKLE_DOMAIN: &[u8] = b"ZZLink/ICE-QUIC/trickle-v1\0";
const TRICKLE_MAX: usize = 512;
const TRICKLE_MAX_CANDIDATES: u8 = 16;
fn trickle_frame(
    creds: &Credentials,
    attempt: &Id,
    role: u8,
    seq: u8,
    candidate: Option<&str>,
) -> ResultType<Vec<u8>> {
    if !matches!(role, 1 | 2) || seq > TRICKLE_MAX_CANDIDATES || *attempt == [0; 32] {
        bail!("trickle frame scope");
    }
    let raw = candidate.map(str::as_bytes).unwrap_or_default();
    if raw.len() > TRICKLE_MAX
        || candidate.is_some_and(str::is_empty)
        || (candidate.is_some() && seq == TRICKLE_MAX_CANDIDATES)
    {
        bail!("trickle candidate size/count");
    }
    let mut out = TRICKLE_DOMAIN.to_vec();
    out.extend_from_slice(&creds.session);
    out.extend_from_slice(attempt);
    out.extend_from_slice(&[role, seq]);
    out.extend_from_slice(&(raw.len() as u16).to_be_bytes());
    out.extend_from_slice(raw);
    out.extend_from_slice(&mac::authenticate(&out, &creds.secret).0);
    Ok(out)
}
struct TrickleReader {
    next: u8,
    ended: bool,
}
impl TrickleReader {
    fn new() -> Self {
        Self {
            next: 0,
            ended: false,
        }
    }
    fn decode(
        &mut self,
        creds: &Credentials,
        attempt: &Id,
        role: u8,
        frame: &[u8],
        fixture: bool,
    ) -> ResultType<Option<Arc<dyn Candidate + Send + Sync>>> {
        let head = TRICKLE_DOMAIN.len() + 68;
        if self.ended
            || frame.len() < head + mac::TAGBYTES
            || frame.len() > head + TRICKLE_MAX + mac::TAGBYTES
            || !frame.starts_with(TRICKLE_DOMAIN)
        {
            bail!("trickle frame bounds");
        }
        let off = TRICKLE_DOMAIN.len();
        if frame[off..off + 32] != creds.session
            || frame[off + 32..off + 64] != *attempt
            || frame[off + 64] != role
            || frame[off + 65] != self.next
        {
            bail!("trickle session/attempt/role/sequence mismatch");
        }
        let len = u16::from_be_bytes(frame[off + 66..head].try_into()?) as usize;
        let end = head + len;
        if frame.len() != end + mac::TAGBYTES || len > TRICKLE_MAX {
            bail!("trickle invalid declared length");
        }
        let tag = mac::Tag::from_slice(&frame[end..]).ok_or_else(|| anyhow!("trickle tag"))?;
        if !mac::verify(&tag, &frame[..end], &creds.secret) {
            bail!("trickle MAC rejected");
        }
        if len == 0 {
            self.ended = true;
            return Ok(None);
        }
        if self.next >= TRICKLE_MAX_CANDIDATES {
            bail!("trickle candidate budget")
        }
        let c = Arc::new(unmarshal_candidate(std::str::from_utf8(
            &frame[head..end],
        )?)?);
        if !matches!(c.network_type(), NetworkType::Udp4 | NetworkType::Udp6)
            || c.candidate_type() == CandidateType::Relay
        {
            bail!("trickle requires direct UDP");
        }
        if fixture {
            if !c.addr().ip().is_loopback()
                || c.candidate_type() != CandidateType::Host
                || c.addr().port() == 0
            {
                bail!("fixture candidate scope");
            }
        } else {
            // Public production candidate policy is a separate review gate.
            // Do not implicitly accept private, multicast, or unverified addresses.
            public_ice_address(c.addr())?;
            if !matches!(
                c.candidate_type(),
                CandidateType::ServerReflexive | CandidateType::Host
            ) {
                bail!("candidate type");
            }
        }
        self.next += 1;
        Ok(Some(c))
    }
}
#[test]
fn ice_quic_trickle_rejects_tamper_replay_and_cross_session() {
    hbb_common::sodiumoxide::init().unwrap();
    let creds = Credentials {
        session: fresh(),
        secret: mac::gen_key(),
    };
    let attempt = fresh();
    let raw = "1 1 udp 2130706431 127.0.0.1 12345 typ host";
    let valid = trickle_frame(&creds, &attempt, 1, 0, Some(raw)).unwrap();
    let mut reader = TrickleReader::new();
    let mut bad = valid.clone();
    let idx = bad.len() - 1;
    bad[idx] ^= 1;
    assert!(reader.decode(&creds, &attempt, 1, &bad, true).is_err());
    assert!(reader.decode(&creds, &fresh(), 1, &valid, true).is_err());
    assert!(reader.decode(&creds, &attempt, 2, &valid, true).is_err());
    assert!(reader.decode(&creds, &attempt, 1, &valid, false).is_err());
    assert!(reader
        .decode(&creds, &attempt, 1, &valid, true)
        .unwrap()
        .is_some());
    assert!(reader.decode(&creds, &attempt, 1, &valid, true).is_err());
    let end = trickle_frame(&creds, &attempt, 1, 1, None).unwrap();
    assert!(reader
        .decode(&creds, &attempt, 1, &end, true)
        .unwrap()
        .is_none());
    assert!(reader.decode(&creds, &attempt, 1, &end, true).is_err());
    assert!(trickle_frame(&creds, &attempt, 1, 16, Some(raw)).is_err());
}
// Initial negotiation: owner-authenticated offer, response bound to the exact
// offer bytes, and pinned QUIC certificates. Not dispatched by production yet.
const HELLO_DOMAIN: &[u8] = b"ZZLink/ICE-QUIC/hello-v1\0";
const HELLO_HEAD: usize = HELLO_DOMAIN.len() + 32 + 32 + 1 + 32 + 1 + 1 + 2;
struct IceHello {
    ufrag: String,
    pwd: String,
    certificate: CertificateDer<'static>,
}
fn hello_digest(frame: &[u8]) -> Id {
    hbb_common::sodiumoxide::crypto::hash::sha256::hash(frame).0
}
fn valid_credential(s: &str, min: usize) -> bool {
    s.len() >= min
        && s.len() <= 128
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'+' || c == b'/')
}
fn hello_frame(
    creds: &Credentials,
    attempt: &Id,
    role: u8,
    offer_hash: &Id,
    h: &IceHello,
    signer: Option<&sign::SecretKey>,
) -> ResultType<Vec<u8>> {
    if !matches!(role, 1 | 2)
        || *attempt == [0; 32]
        || (role == 1) != signer.is_some()
        || (role == 1) != (*offer_hash == [0; 32])
        || !valid_credential(&h.ufrag, 4)
        || !valid_credential(&h.pwd, 22)
        || h.certificate.is_empty()
        || h.certificate.len() > CERT_MAX
    {
        bail!("ICE hello scope");
    }
    let mut frame = HELLO_DOMAIN.to_vec();
    frame.extend_from_slice(&creds.session);
    frame.extend_from_slice(attempt);
    frame.push(role);
    frame.extend_from_slice(offer_hash);
    frame.extend_from_slice(&[h.ufrag.len() as u8, h.pwd.len() as u8]);
    frame.extend_from_slice(&(h.certificate.len() as u16).to_be_bytes());
    frame.extend_from_slice(h.ufrag.as_bytes());
    frame.extend_from_slice(h.pwd.as_bytes());
    frame.extend_from_slice(h.certificate.as_ref());
    frame.extend_from_slice(&mac::authenticate(&frame, &creds.secret).0);
    if let Some(key) = signer {
        frame.extend_from_slice(&sign::sign_detached(&frame, key).to_bytes());
    }
    Ok(frame)
}
fn hello_read(
    creds: &Credentials,
    attempt: &Id,
    role: u8,
    offer_hash: &Id,
    frame: &[u8],
    signer: Option<&sign::PublicKey>,
) -> ResultType<IceHello> {
    let trailer = mac::TAGBYTES + if role == 1 { sign::SIGNATUREBYTES } else { 0 };
    if !matches!(role, 1 | 2)
        || *attempt == [0; 32]
        || (role == 1) != signer.is_some()
        || (role == 1) != (*offer_hash == [0; 32])
        || frame.len() < HELLO_HEAD + trailer
        || frame.len() > HELLO_HEAD + 256 + CERT_MAX + trailer
        || !frame.starts_with(HELLO_DOMAIN)
    {
        bail!("ICE hello bounds");
    }
    let off = HELLO_DOMAIN.len();
    if frame[off..off + 32] != creds.session
        || frame[off + 32..off + 64] != *attempt
        || frame[off + 64] != role
        || frame[off + 65..off + 97] != *offer_hash
    {
        bail!("ICE hello binding");
    }
    let u = frame[off + 97] as usize;
    let p = frame[off + 98] as usize;
    let c = u16::from_be_bytes(frame[off + 99..HELLO_HEAD].try_into()?) as usize;
    if !(4..=128).contains(&u) || !(22..=128).contains(&p) || !(1..=CERT_MAX).contains(&c) {
        bail!("ICE hello length");
    }
    let end = HELLO_HEAD + u + p + c;
    if frame.len() != end + trailer {
        bail!("ICE hello total length");
    }
    let tag = mac::Tag::from_slice(&frame[end..end + mac::TAGBYTES])
        .ok_or_else(|| anyhow!("ICE hello tag"))?;
    if !mac::verify(&tag, &frame[..end], &creds.secret) {
        bail!("ICE hello MAC");
    }
    if let Some(key) = signer {
        let sig = sign::Signature::from_bytes(&frame[end + mac::TAGBYTES..])
            .map_err(|_| anyhow!("ICE hello signature"))?;
        if !sign::verify_detached(&sig, &frame[..end + mac::TAGBYTES], key) {
            bail!("ICE hello owner identity");
        }
    }
    let ufrag = std::str::from_utf8(&frame[HELLO_HEAD..HELLO_HEAD + u])?.to_owned();
    let pwd = std::str::from_utf8(&frame[HELLO_HEAD + u..HELLO_HEAD + u + p])?.to_owned();
    if !valid_credential(&ufrag, 4) || !valid_credential(&pwd, 22) {
        bail!("ICE hello credentials");
    }
    let certificate = CertificateDer::from(frame[HELLO_HEAD + u + p..end].to_vec());
    Ok(IceHello {
        ufrag,
        pwd,
        certificate,
    })
}
#[test]
fn ice_quic_hello_rejects_wrong_owner_and_cross_offer() {
    hbb_common::sodiumoxide::init().unwrap();
    let creds = Credentials {
        session: fresh(),
        secret: mac::gen_key(),
    };
    let attempt = fresh();
    let (pk, sk) = sign::gen_keypair();
    let (wrong, _) = sign::gen_keypair();
    let identity = Identity::new().unwrap();
    let h = IceHello {
        ufrag: "abc1".into(),
        pwd: "abcdefghijklmnopqrstuv".into(),
        certificate: identity.cert.clone(),
    };
    let offer = hello_frame(&creds, &attempt, 1, &[0; 32], &h, Some(&sk)).unwrap();
    assert!(hello_read(&creds, &attempt, 1, &[0; 32], &offer, Some(&wrong)).is_err());
    assert!(hello_read(&creds, &fresh(), 1, &[0; 32], &offer, Some(&pk)).is_err());
    let parsed = hello_read(&creds, &attempt, 1, &[0; 32], &offer, Some(&pk)).unwrap();
    assert_eq!(parsed.certificate, h.certificate);
    let digest = hello_digest(&offer);
    let answer = hello_frame(&creds, &attempt, 2, &digest, &h, None).unwrap();
    assert!(hello_read(&creds, &attempt, 2, &fresh(), &answer, None).is_err());
    assert!(hello_read(&creds, &attempt, 2, &digest, &answer, None).is_ok());
    for i in [0, HELLO_HEAD, answer.len() - 1] {
        let mut bad = answer.clone();
        bad[i] ^= 1;
        assert!(hello_read(&creds, &attempt, 2, &digest, &bad, None).is_err());
    }
    for n in [0, HELLO_HEAD - 1, answer.len() - 1] {
        assert!(hello_read(&creds, &attempt, 2, &digest, &answer[..n], None).is_err());
    }
}
#[cfg(test)]
async fn gather_pair(
    v6: bool,
    client_cert: &CertificateDer<'static>,
    server_cert: &CertificateDer<'static>,
) -> ResultType<(
    AgentGuard,
    AgentGuard,
    Arc<dyn Conn + Send + Sync>,
    Arc<dyn Conn + Send + Sync>,
    CertificateDer<'static>,
    CertificateDer<'static>,
)> {
    fn config(v6: bool) -> AgentConfig {
        AgentConfig {
            include_loopback: true,
            ip_filter: Arc::new(Some(Box::new(move |ip| {
                ip.is_loopback() && ip.is_ipv6() == v6
            }))),
            network_types: vec![if v6 {
                NetworkType::Udp6
            } else {
                NetworkType::Udp4
            }],
            candidate_types: vec![CandidateType::Host],
            multicast_dns_mode: MulticastDnsMode::Disabled,
            check_interval: Duration::from_millis(50),
            max_binding_requests: Some(50),
            ..Default::default()
        }
    }
    let a = AgentGuard::new(Agent::new(config(v6)).await?);
    let b = AgentGuard::new(Agent::new(config(v6)).await?);
    fn bridge(
        from: &Arc<Agent>,
        to: &Arc<Agent>,
        creds: Arc<Credentials>,
        attempt: Id,
        role: u8,
    ) -> oneshot::Receiver<bool> {
        let (tx, rx) = oneshot::channel();
        let mut tx = Some(tx);
        let to = Arc::downgrade(to);
        let ok = Arc::new(AtomicBool::new(true));
        let reader = Arc::new(Mutex::new(TrickleReader::new()));
        let mut seq = 0;
        from.on_candidate(Box::new(move |candidate| {
            let peer = to.clone();
            let pass = ok.clone();
            let reader = reader.clone();
            let done = if candidate.is_none() { tx.take() } else { None };
            let wire = trickle_frame(
                &creds,
                &attempt,
                role,
                seq,
                candidate.as_ref().map(|c| c.marshal()).as_deref(),
            );
            if candidate.is_some() {
                seq = seq.saturating_add(1);
            }
            let creds = creds.clone();
            Box::pin(async move {
                let result = wire.and_then(|frame| {
                    reader
                        .lock()
                        .unwrap()
                        .decode(&creds, &attempt, role, &frame, true)
                });
                match result {
                    Ok(Some(c)) => {
                        if peer
                            .upgrade()
                            .is_none_or(|p| p.add_remote_candidate(&c).is_err())
                        {
                            pass.store(false, Ordering::Release);
                        }
                    }
                    Ok(None) => {}
                    Err(_) => {
                        pass.store(false, Ordering::Release);
                    }
                }
                if let Some(tx) = done {
                    let _ = tx.send(pass.load(Ordering::Acquire));
                }
            })
        }));
        rx
    }
    let creds = Arc::new(Credentials {
        session: fresh(),
        secret: mac::gen_key(),
    });
    let attempt = fresh();
    let ((au, ap), (bu, bp)) = tokio::join!(
        a.get_local_user_credentials(),
        b.get_local_user_credentials()
    );
    let (owner_pk, owner_sk) = sign::gen_keypair();
    let offer = hello_frame(
        &creds,
        &attempt,
        1,
        &[0; 32],
        &IceHello {
            ufrag: au,
            pwd: ap,
            certificate: client_cert.clone(),
        },
        Some(&owner_sk),
    )?;
    let accepted = hello_read(&creds, &attempt, 1, &[0; 32], &offer, Some(&owner_pk))?;
    let digest = hello_digest(&offer);
    let answer = hello_frame(
        &creds,
        &attempt,
        2,
        &digest,
        &IceHello {
            ufrag: bu,
            pwd: bp,
            certificate: server_cert.clone(),
        },
        None,
    )?;
    let accepted_answer = hello_read(&creds, &attempt, 2, &digest, &answer, None)?;
    let (a_done, b_done) = (
        bridge(&a.arc(), &b.arc(), creds.clone(), attempt, 1),
        bridge(&b.arc(), &a.arc(), creds, attempt, 2),
    );
    a.gather_candidates()?;
    b.gather_candidates()?;
    let (_at, ar) = mpsc::channel(1);
    let (_bt, br) = mpsc::channel(1);
    let (ac, (a_complete, b_complete)) = timeout(Duration::from_secs(8), async {
        tokio::join!(
            async {
                tokio::try_join!(
                    a.dial(ar, accepted_answer.ufrag, accepted_answer.pwd),
                    b.accept(br, accepted.ufrag, accepted.pwd)
                )
            },
            async { tokio::join!(a_done, b_done) }
        )
    })
    .await?;
    let (ac, bc) = ac?;
    assert!(a_complete? && b_complete?);
    let ac: Arc<dyn Conn + Send + Sync> = ac;
    let bc: Arc<dyn Conn + Send + Sync> = bc;
    Ok((
        a,
        b,
        ac,
        bc,
        accepted.certificate,
        accepted_answer.certificate,
    ))
}
#[tokio::test]
async fn ice_only_selected_direct_udp_transports_real_mutual_tls_quic() {
    run_local_echo(true, 256 * 1024, false).await;
}
#[cfg(test)]
async fn run_local_echo(pooled: bool, bytes: usize, v6: bool) -> (u128, u64, u64, u64) {
    hbb_common::sodiumoxide::init().unwrap();
    let (client, server) = (Identity::new().unwrap(), Identity::new().unwrap());
    let (a, b, ac, bc, client_cert, server_cert) =
        gather_pair(v6, &client.cert, &server.cert).await.unwrap();
    let sa = IceSocket::with_mode(a.arc(), ac, true, pooled).unwrap();
    let sb = IceSocket::with_mode(b.arc(), bc, true, pooled).unwrap();
    let remote = sb.local_addr().unwrap();
    assert_eq!(remote.is_ipv6(), v6);
    assert_eq!(sa.local_addr().unwrap().is_ipv6(), v6);
    let mut ce = Endpoint::new_with_abstract_socket(
        EndpointConfig::default(),
        None,
        sa.clone(),
        Arc::new(quinn::TokioRuntime),
    )
    .unwrap();
    let he = Endpoint::new_with_abstract_socket(
        EndpointConfig::default(),
        Some(server_cfg(server, client_cert.clone(), Duration::from_millis(60)).unwrap()),
        sb.clone(),
        Arc::new(quinn::TokioRuntime),
    )
    .unwrap();
    ce.set_default_client_config(
        client_cfg(client, server_cert.clone(), Duration::from_millis(60)).unwrap(),
    );
    let (c, h) = timeout(Duration::from_secs(5), async {
        tokio::try_join!(
            async {
                Ok::<_, hbb_common::anyhow::Error>(ce.connect(remote, "zzlink.localhost")?.await?)
            },
            async {
                Ok::<_, hbb_common::anyhow::Error>(
                    he.accept()
                        .await
                        .ok_or_else(|| anyhow!("missing incoming"))?
                        .await?,
                )
            }
        )
    })
    .await
    .unwrap()
    .unwrap();
    for (conn, cert) in [(&c, server_cert), (&h, client_cert)] {
        let got = conn
            .peer_identity()
            .unwrap()
            .downcast::<Vec<CertificateDer<'static>>>()
            .unwrap();
        assert_eq!(got.as_slice(), &[cert]);
    }
    let payload = hbb_common::sodiumoxide::randombytes::randombytes(bytes);
    let transfer_start = Instant::now();
    timeout(Duration::from_secs(8), async {
        tokio::try_join!(
            async {
                let (mut tx, mut rx) = c.open_bi().await?;
                tx.write_all(&payload).await?;
                tx.finish()?;
                assert_eq!(rx.read_to_end(bytes + 1024).await?, payload);
                Ok::<_, hbb_common::anyhow::Error>(())
            },
            async {
                let (mut tx, mut rx) = h.accept_bi().await?;
                let data = rx.read_to_end(bytes + 1024).await?;
                assert_eq!(data.len(), bytes);
                tx.write_all(&data).await?;
                tx.finish()?;
                tx.stopped().await?;
                Ok::<_, hbb_common::anyhow::Error>(())
            }
        )
    })
    .await
    .unwrap()
    .unwrap();
    assert!(c.stats().udp_tx.bytes > bytes as u64 && h.stats().udp_tx.bytes > bytes as u64);
    let elapsed = transfer_start.elapsed().as_millis();
    let allocations = [&sa, &sb]
        .iter()
        .map(|s| {
            s.shared.tx_allocations.load(Ordering::Relaxed)
                + s.shared.rx_allocations.load(Ordering::Relaxed)
        })
        .sum();
    let polls = [&sa, &sb]
        .iter()
        .map(|s| s.shared.rx_polls.load(Ordering::Relaxed))
        .sum();
    let datagrams = [&sa, &sb]
        .iter()
        .map(|s| s.shared.rx_datagrams.load(Ordering::Relaxed))
        .sum();
    for s in [&sa, &sb] {
        let q = s.shared.q.lock().unwrap();
        assert!(q.tx_pool.len() <= MAX_TX && q.rx_pool.len() <= MAX_RX);
        assert!(q
            .tx_pool
            .iter()
            .chain(q.rx_pool.iter())
            .all(|v| v.is_empty() && v.capacity() <= POOL_MAX_CAPACITY));
    }
    c.close(0u32.into(), b"fixture done");
    h.close(0u32.into(), b"fixture done");
    drop(ce);
    drop(he);
    drop(sa);
    drop(sb);
    a.finish().await.unwrap();
    b.finish().await.unwrap();
    (elapsed, allocations, polls, datagrams)
}
#[tokio::test]
async fn ice_quic_bounded_pool_real_encrypted_bulk_regression() {
    let mut baseline = 0;
    let mut optimized = 0;
    for i in 0..4 {
        // ABBA ordering reduces warm-up bias; no wall-clock speed assertion.
        let pooled = matches!(i, 1 | 2);
        let (ms, alloc, polls, datagrams) = run_local_echo(pooled, 2 * 1024 * 1024, false).await;
        println!("pool={pooled} echo_ms={ms} buffer_allocations={alloc} receive_polls={polls} received_datagrams={datagrams}");
        assert!(alloc > 0 && polls > 0 && datagrams >= polls);
        if pooled {
            optimized += alloc;
        } else {
            baseline += alloc;
        }
    }
    assert!(
        optimized < baseline / 2,
        "buffer allocation reduction not demonstrated"
    );
}

#[tokio::test]
async fn ice_quic_ipv6_direct_mutual_tls_echo() {
    // This is genuine IPv6 loopback, not an IPv4 mapped address or TURN relay.
    run_local_echo(true, 256 * 1024, true).await;
}

#[tokio::test]
async fn ice_quic_adapter_rejects_offpath_and_survives_oversize() {
    hbb_common::sodiumoxide::init().unwrap();
    let ia = Identity::new().unwrap();
    let ib = Identity::new().unwrap();
    let (a, b, ac, _bc, _, _) = gather_pair(false, &ia.cert, &ib.cert).await.unwrap();
    let socket = IceSocket::with_scope(a.arc(), ac, true).unwrap();
    let peer = socket.shared.remote;
    let wrong = SocketAddr::from(([127, 0, 0, 2], peer.port()));
    let payload = [77u8; 64];
    let invalid = Transmit {
        destination: wrong,
        ecn: None,
        contents: &payload,
        segment_size: None,
        src_ip: None,
    };
    assert!(socket.try_send(&invalid).is_err());
    let large = vec![0x71; MAX_DATAGRAM + 1];
    let invalid = Transmit {
        destination: peer,
        ecn: None,
        contents: &large,
        segment_size: None,
        src_ip: None,
    };
    assert!(socket.try_send(&invalid).is_err());
    assert!(socket.shared.q.lock().unwrap().tx.is_empty());
    let pair = b.get_selected_candidate_pair().unwrap();
    pair.write(&large).await.unwrap();
    pair.write(&payload).await.unwrap();
    let mut data = [0u8; MAX_DATAGRAM];
    let mut meta = [RecvMeta::default()];
    let count = timeout(
        Duration::from_secs(2),
        std::future::poll_fn(|cx| {
            let mut slices = [IoSliceMut::new(&mut data)];
            socket.poll_recv(cx, &mut slices, &mut meta)
        }),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(count, 1);
    assert_eq!(meta[0].len, payload.len());
    assert_eq!(&data[..payload.len()], &payload);
    drop(socket);
    a.finish().await.unwrap();
    b.finish().await.unwrap();
}

// End-to-end owner fixture: encrypted owner messages carry the exact signed
// hello and trickle frames, rather than a shared-memory candidate exchange.
pub(super) struct IceOwnedIo {
    io: Io,
    _agent: AgentGuard,
}
impl IceOwnedIo {
    pub(super) fn take_control(&mut self)->Option<FramedStream>{self.io.control.take()}
    pub(super) fn connection(&self)->Connection{self.io.conn.clone()}
    pub(super) fn take_appflow(&mut self)->Option<appflow_lane::AppFlowLanes>{self.io.appflow.take()}
}
impl AsyncRead for IceOwnedIo {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_read(cx, buf)
    }
}
impl AsyncWrite for IceOwnedIo {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.io).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_shutdown(cx)
    }
}
#[cfg(test)]
fn owner_message(wire: Vec<u8>) -> base::message_proto::Message {
    let mut misc = base::message_proto::Misc::new();
    misc.set_zzlink_owner_control(wire.into());
    let mut msg = base::message_proto::Message::new();
    msg.set_misc(misc);
    msg
}
#[cfg(test)]
async fn read_owner(stream: &mut Stream) -> ResultType<Vec<u8>> {
    use hbb_common::protobuf::Message as _;
    let bytes = stream
        .next()
        .await
        .ok_or_else(|| anyhow!("ICE owner stream closed"))??;
    let msg = base::message_proto::Message::parse_from_bytes(&bytes)?;
    Ok(msg.misc().zzlink_owner_control().to_vec())
}
#[cfg(test)]
async fn fixture_agent(v6: bool) -> ResultType<AgentGuard> {
    Ok(AgentGuard::new(
        Agent::new(AgentConfig {
            include_loopback: true,
            ip_filter: Arc::new(Some(Box::new(move |ip| {
                ip.is_loopback() && ip.is_ipv6() == v6
            }))),
            network_types: vec![if v6 {
                NetworkType::Udp6
            } else {
                NetworkType::Udp4
            }],
            candidate_types: vec![CandidateType::Host],
            multicast_dns_mode: MulticastDnsMode::Disabled,
            check_interval: Duration::from_millis(50),
            max_binding_requests: Some(50),
            ..Default::default()
        })
        .await?,
    ))
}
#[cfg(test)]
async fn fixture_trickle(
    stream: &mut Stream,
    agent: &AgentGuard,
    creds: &Credentials,
    attempt: Id,
    role: u8,
    remote: &IceHello,
) -> ResultType<Arc<dyn Conn + Send + Sync>> {
    let (send, mut receive) =
        mpsc::channel::<ResultType<Vec<u8>>>(usize::from(TRICKLE_MAX_CANDIDATES) + 1);
    let captured = Credentials {
        session: creds.session,
        secret: creds.secret.clone(),
    };
    let mut seq = 0;
    agent.on_candidate(Box::new(move |candidate| {
        let send = send.clone();
        let raw = candidate.as_ref().map(|c| c.marshal());
        let wire = trickle_frame(&captured, &attempt, role, seq, raw.as_deref());
        if candidate.is_some() {
            seq = seq.saturating_add(1);
        }
        Box::pin(async move {
            let _ = send.try_send(wire);
        })
    }));
    agent.gather_candidates()?;
    let (_cancel, rx) = mpsc::channel(1);
    let check = async {
        let conn: Arc<dyn Conn + Send + Sync> = if role == 1 {
            agent
                .dial(rx, remote.ufrag.clone(), remote.pwd.clone())
                .await?
        } else {
            agent
                .accept(rx, remote.ufrag.clone(), remote.pwd.clone())
                .await?
        };
        Ok::<_, hbb_common::anyhow::Error>(conn)
    };
    tokio::pin!(check);
    let mut reader = TrickleReader::new();
    let mut local_ended = false;
    let mut selected = None;
    // End records are consumed in this fixture so the subsequent real owner
    // admission starts at the correct application message boundary.
    while selected.is_none() || !reader.ended || !local_ended {
        tokio::select! {
            result=&mut check, if selected.is_none()=>{selected=Some(result?);}
            frame=receive.recv(),if !local_ended=>{
                let frame=frame.ok_or_else(||anyhow!("ICE local trickle closed"))??;
                let off=TRICKLE_DOMAIN.len()+66;
                local_ended=frame.get(off..off+2)==Some(&[0,0]);
                stream.send(&owner_message(frame)).await?;
            }
            frame=read_owner(stream),if !reader.ended=>{
                if let Some(c)=reader.decode(creds,&attempt,3-role,&frame?,true)?{
                    agent.add_remote_candidate(&c)?;
                }
            }
        }
    }
    let conn: Arc<dyn Conn + Send + Sync> =
        selected.ok_or_else(|| anyhow!("ICE selected pair missing"))?;
    Ok(conn)
}
async fn finish_ice_lane(
    agent: AgentGuard,
    conn: Arc<dyn Conn + Send + Sync>,
    local: Identity,
    peer_cert: CertificateDer<'static>,
    session: Id,
    attempt: Id,
    hello_hash: Id,
    controller: bool,
    fixture: bool,
    network: NetworkPin,
) -> ResultType<VerifiedLane> {
    finish_ice_lane_mode(agent,conn,local,peer_cert,session,attempt,hello_hash,controller,fixture,network,true).await
}

/// Extra streams require mutual ALPN support and an application bridge.
async fn finish_ice_lane_mode(
    agent: AgentGuard,
    conn: Arc<dyn Conn + Send + Sync>,
    local: Identity,
    peer_cert: CertificateDer<'static>,
    session: Id,
    attempt: Id,
    hello_hash: Id,
    controller: bool,
    fixture: bool,
    network: NetworkPin,
    multistream: bool,
) -> ResultType<VerifiedLane> {
    if !network.current().await {
        return Err(NetworkChanged.into());
    }
    let sock = IceSocket::with_scope(agent.arc(), conn, fixture)?;
    let before = sock.local_addr()?;
    let peer = sock.shared.remote;
    let expected = peer_cert.clone();
    let (mut ep, cfg) = if controller {
        (
            Endpoint::new_with_abstract_socket(
                EndpointConfig::default(),
                None,
                sock,
                Arc::new(quinn::TokioRuntime),
            )?,
            Some(client_cfg_modes(local, peer_cert, Duration::from_millis(60),multistream,multistream&&appflow_controller_enabled())?),
        )
    } else {
        (
            Endpoint::new_with_abstract_socket(
                EndpointConfig::default(),
                Some(server_cfg_modes(local, peer_cert, Duration::from_millis(60),multistream,multistream&&appflow_host_enabled())?),
                sock,
                Arc::new(quinn::TokioRuntime),
            )?,
            None,
        )
    };
    if let Some(cfg) = cfg {
        ep.set_default_client_config(cfg);
    }
    let connection = if controller {
        ep.connect(peer, "zzlink.localhost")?.await?
    } else {
        ep.accept()
            .await
            .ok_or_else(|| anyhow!("ICE QUIC listener closed"))?
            .await?
    };
    let cert = connection
        .peer_identity()
        .ok_or_else(|| anyhow!("ICE QUIC missing peer cert"))?
        .downcast::<Vec<CertificateDer<'static>>>()
        .map_err(|_| anyhow!("ICE QUIC peer cert type"))?;
    if cert.as_slice() != &[expected] || connection.remote_address() != peer {
        bail!("ICE QUIC selected path/certificate mismatch");
    }
    let mut ctx = session.to_vec();
    ctx.extend_from_slice(&attempt);
    ctx.extend_from_slice(&hello_hash);
    let mut exported = [0u8; 64];
    connection
        .export_keying_material(&mut exported, b"EXPORTER-ZZLink-ICE-QUIC-v1", &ctx)
        .map_err(|_| anyhow!("ICE QUIC exporter"))?;
    let transcript: Id = exported[..32].try_into()?;
    if transcript == [0; 32] {
        bail!("ICE QUIC empty exporter");
    }
    let key = secretbox::Key(exported[32..].try_into()?);
    let (mut tx, mut rx) = if controller {
        connection.open_bi().await?
    } else {
        connection.accept_bi().await?
    };
    let control=multistream::bind_primary_and_control(
        &connection,&mut tx,&mut rx,session,attempt,transcript,controller,before,
    ).await?;
    let appflow=if multistream::negotiated_appflow(&connection)?{
        Some(appflow_lane::bind(&connection,session,attempt,transcript,controller,before).await?)
    }else{None};
    if !network.current().await {
        return Err(NetworkChanged.into());
    }
    if connection.stats().udp_tx.bytes == 0 {
        bail!("ICE QUIC has no transmitted UDP bytes");
    }
    let network_task = network.monitor(&connection);
    let wire_stats_task = Some(wire_stats(&connection));
    let io = IceOwnedIo {
        io: Io {
            _endpoint: ep,
            conn: connection,
            tx,
            rx,
            control,
            appflow,
            network_task,
            wire_stats_task,
        },
        _agent: agent,
    };
    let mut stream = Stream::Tcp(FramedStream::from(io, before));
    stream.set_negotiated_key(
        key,
        controller,
        &KxTranscript {
            initiator_pk: &session,
            responder_pk: &attempt,
            advertised: 1,
            picked: 1,
        },
    )?;
    Ok(VerifiedLane {
        stream,
        transcript,
        slot: 0,
    })
}
#[cfg(test)]
pub(in crate::zzlink) async fn fixture_owner_ice_exchange(
    a: &mut Stream,
    b: &mut Stream,
    controller: &Credentials,
    host: &Credentials,
    signer: &sign::SecretKey,
    expected: &sign::PublicKey,
    v6: bool,
    corrupt: bool,
) -> ResultType<(VerifiedLane, VerifiedLane)> {
    if !a.is_secured() || !b.is_secured() || controller.session != host.session {
        bail!("ICE owner not encrypted");
    }
    timeout(Duration::from_secs(9), async {
        let attempt = fresh();
        let ca = fixture_agent(v6).await?;
        let ia = Identity::new()?;
        let (u, p) = ca.get_local_user_credentials().await;
        let mut offer = hello_frame(
            controller,
            &attempt,
            1,
            &[0; 32],
            &IceHello {
                ufrag: u,
                pwd: p,
                certificate: ia.cert.clone(),
            },
            Some(signer),
        )?;
        if corrupt {
            let last = offer.len() - 1;
            offer[last] ^= 1;
        }
        let digest = hello_digest(&offer);
        a.send(&owner_message(offer)).await?;
        let remote_offer = read_owner(b).await?;
        let accepted = hello_read(host, &attempt, 1, &[0; 32], &remote_offer, Some(expected))?;
        // Host starts no gathering before owner validation.
        let cb = fixture_agent(v6).await?;
        let ib = Identity::new()?;
        let (u, p) = cb.get_local_user_credentials().await;
        b.send(&owner_message(hello_frame(
            host,
            &attempt,
            2,
            &digest,
            &IceHello {
                ufrag: u,
                pwd: p,
                certificate: ib.cert.clone(),
            },
            None,
        )?))
        .await?;
        let accepted_answer = hello_read(
            controller,
            &attempt,
            2,
            &digest,
            &read_owner(a).await?,
            None,
        )?;
        let (ac, bc) = tokio::try_join!(
            fixture_trickle(a, &ca, controller, attempt, 1, &accepted_answer),
            fixture_trickle(b, &cb, host, attempt, 2, &accepted)
        )?;
        tokio::try_join!(
            finish_ice_lane(
                ca,
                ac,
                ia,
                accepted_answer.certificate,
                controller.session,
                attempt,
                digest,
                true,
                true,
                NetworkPin::capture(true).await?
            ),
            finish_ice_lane(
                cb,
                bc,
                ib,
                accepted.certificate,
                host.session,
                attempt,
                digest,
                false,
                true,
                NetworkPin::capture(true).await?
            )
        )
    })
    .await?
}
// Production-gated transport. No relay candidate, no IP/port scanning.
// The old matrix path remains unchanged unless both peers acknowledge this
// separate capability. Android waits for correct per-socket network pinning.
#[cfg(feature = "zzlink-ice-quic-experimental")]
const ICE_CAP_DOMAIN: &[u8] = b"ZZLink/ICE-QUIC/cap-v1\0";
#[cfg(feature = "zzlink-ice-quic-experimental")]
pub(in crate::zzlink) fn ice_scope() -> bool {
    cfg!(any(
        target_os = "windows",
        target_os = "macos",
        target_os = "linux",
        target_os = "android"
    ))
}
#[cfg(feature = "zzlink-ice-quic-experimental")]
pub(in crate::zzlink) fn ice_control_kind(data: &[u8]) -> Option<(u8, Id)> {
    for (domain, kind_offset) in [
        (ICE_CAP_DOMAIN, 0u8),
        (HELLO_DOMAIN, 4),
        (TRICKLE_DOMAIN, 6),
    ] {
        let off = domain.len();
        if data.starts_with(domain)
            && data.len() >= off + 65
            && data.len() <= HELLO_HEAD + 256 + CERT_MAX + mac::TAGBYTES + sign::SIGNATUREBYTES
        {
            let kind = *data.get(off + 64)?;
            let attempt: Id = data.get(off + 32..off + 64)?.try_into().ok()?;
            if attempt == [0; 32] {
                return None;
            }
            if kind_offset == 0 && matches!(kind, 1 | 2 | 3 | 4 | 9 | 10 | 11 | 12)
                || kind_offset != 0 && matches!(kind, 1 | 2)
            {
                return Some((kind + kind_offset, attempt));
            }
        }
    }
    None
}
#[cfg(feature = "zzlink-ice-quic-experimental")]
fn cap_frame(
    creds: &Credentials,
    attempt: Id,
    kind: u8,
    signer: Option<&sign::SecretKey>,
) -> ResultType<Vec<u8>> {
    if !matches!(kind, 1 | 2 | 3 | 4 | 9 | 10 | 11 | 12)
        || matches!(kind, 1 | 10) != signer.is_some()
        || attempt == [0; 32]
    {
        bail!("ICE capability scope");
    }
    let mut out = ICE_CAP_DOMAIN.to_vec();
    out.extend_from_slice(&creds.session);
    out.extend_from_slice(&attempt);
    out.push(kind);
    out.extend_from_slice(&mac::authenticate(&out, &creds.secret).0);
    if let Some(sk) = signer {
        out.extend_from_slice(&sign::sign_detached(&out, sk).to_bytes());
    }
    Ok(out)
}
#[cfg(feature = "zzlink-ice-quic-experimental")]
fn cap_verify(
    creds: &Credentials,
    attempt: Id,
    kind: u8,
    data: &[u8],
    signer: Option<&sign::PublicKey>,
) -> ResultType<()> {
    let off = ICE_CAP_DOMAIN.len();
    let end = off + 65;
    let total = end
        + mac::TAGBYTES
        + if matches!(kind, 1 | 10) {
            sign::SIGNATUREBYTES
        } else {
            0
        };
    if data.len() != total
        || !data.starts_with(ICE_CAP_DOMAIN)
        || data[off..off + 32] != creds.session
        || data[off + 32..off + 64] != attempt
        || data[off + 64] != kind
        || matches!(kind, 1 | 10) != signer.is_some()
    {
        bail!("ICE capability binding");
    }
    let tag = mac::Tag::from_slice(&data[end..end + mac::TAGBYTES])
        .ok_or_else(|| anyhow!("ICE capability MAC"))?;
    if !mac::verify(&tag, &data[..end], &creds.secret) {
        bail!("ICE capability MAC");
    }
    if let Some(pk) = signer {
        let sig = sign::Signature::from_bytes(&data[end + mac::TAGBYTES..])
            .map_err(|_| anyhow!("ICE capability signature"))?;
        if !sign::verify_detached(&sig, &data[..end + mac::TAGBYTES], pk) {
            bail!("ICE capability owner identity");
        }
    }
    Ok(())
}
#[cfg(feature = "zzlink-ice-quic-experimental")]
pub(in crate::zzlink) fn ice_request(
    creds: &Credentials,
    attempt: Id,
    sk: &sign::SecretKey,
) -> ResultType<Vec<u8>> {
    cap_frame(creds, attempt, 1, Some(sk))
}
#[cfg(feature = "zzlink-ice-quic-experimental")]
pub(in crate::zzlink) fn ice_request_attempt(
    creds: &Credentials,
    pk: &sign::PublicKey,
    data: &[u8],
) -> ResultType<Id> {
    let (kind, attempt) =
        ice_control_kind(data).ok_or_else(|| anyhow!("ICE capability missing"))?;
    if !matches!(kind, 1 | 10) {
        bail!("ICE capability request kind");
    }
    cap_verify(creds, attempt, kind, data, Some(pk))?;
    Ok(attempt)
}
#[cfg(feature = "zzlink-ice-quic-experimental")]
pub(in crate::zzlink) fn ice_ack(
    creds: &Credentials,
    attempt: Id,
    extended: bool,
) -> ResultType<Vec<u8>> {
    cap_frame(creds, attempt, if extended { 11 } else { 2 }, None)
}
#[cfg(feature = "zzlink-ice-quic-experimental")]
pub(in crate::zzlink) fn ice_cancel_verify(
    creds: &Credentials,
    attempt: Id,
    data: &[u8],
) -> ResultType<()> {
    cap_verify(creds, attempt, 9, data, None)
}

/// A new peer can acknowledge retirement of the exact cancelled worker.
/// The caller must first join that worker and prove it never dispatched a
/// candidate for owner admission. This is not confirmation that a path
/// worked, or permission to reuse a previous endpoint.
#[cfg(feature = "zzlink-ice-quic-experimental")]
pub(in crate::zzlink) fn ice_cancel_ack(
    creds:&Credentials, attempt:Id
) -> ResultType<Vec<u8>> {
    cap_frame(creds,attempt,12,None)
}

/// Typed error context for the scheduler. Keep the original error (including
/// NetworkChanged) in the causal chain; never treat receipt wait as a success.
#[cfg(feature = "zzlink-ice-quic-experimental")]
#[derive(Debug)]
pub(in crate::zzlink) struct IceCancelMeasurement {
    pub(in crate::zzlink) waited:Duration,
    pub(in crate::zzlink) verified:bool,
}
#[cfg(feature = "zzlink-ice-quic-experimental")]
impl std::fmt::Display for IceCancelMeasurement {
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{
        f.write_str("ICE attempt retirement measured")
    }
}
#[cfg(feature = "zzlink-ice-quic-experimental")]
impl std::error::Error for IceCancelMeasurement {}

#[cfg(feature = "zzlink-ice-quic-experimental")]
pub(in crate::zzlink) struct IceOffer {
    attempt: Id,
    digest: Id,
    remote: IceHello,
    extended: bool,
}
#[cfg(feature = "zzlink-ice-quic-experimental")]
impl IceOffer {
    pub(in crate::zzlink) fn attempt(&self) -> Id {
        self.attempt
    }
    pub(in crate::zzlink) fn set_extended(&mut self, extended: bool) {
        self.extended = extended;
    }
    pub(in crate::zzlink) fn extended(&self) -> bool {
        self.extended
    }
}
#[cfg(feature = "zzlink-ice-quic-experimental")]
pub(in crate::zzlink) fn ice_authorize_offer(
    creds: &Credentials,
    pk: &sign::PublicKey,
    data: &[u8],
) -> ResultType<IceOffer> {
    let (kind, attempt) = ice_control_kind(data).ok_or_else(|| anyhow!("ICE offer missing"))?;
    if kind != 5 {
        bail!("ICE offer kind");
    }
    Ok(IceOffer {
        attempt,
        digest: hello_digest(data),
        remote: hello_read(creds, &attempt, 1, &[0; 32], data, Some(pk))?,
        extended: false,
    })
}
#[cfg(feature = "zzlink-ice-quic-experimental")]
fn check_plan(attempt: Id, role: u8, extended: bool) -> (Duration, u16, Duration) {
    // The previous fixed 100ms/74 requests expired each unanswered pair
    // after 7.4s, before the 9s overall check deadline. Avoid synchronized
    // loss windows while keeping each pair alive throughout the deadline.
    // The authenticated persistent-cycle prefix includes a generation
    // counter. Use the fresh random suffix so the faster peer and skew
    // continue to vary for each attempt, not only for each owner.
    let fast = (role == 1) ^ (attempt[31] & 1 != 0);
    let (window, interval, checks) = if extended {
        (25_000, if fast { 275 } else { 290 }, 96)
    } else {
        let skew = 6 + u64::from(attempt[30] % 5);
        let iv = if fast { 150 - skew } else { 150 + skew };
        (9_000, iv, ((9_000 + iv - 1) / iv + 2).clamp(7, 74) as u16)
    };
    (
        Duration::from_millis(interval),
        checks,
        Duration::from_millis(window),
    )
}
// Mobile LTE observations showed destination-dependent mapping on every
// sampled socket, with fewer controller than host candidates in extended ICE.
// Explore two additional *independent* sockets to exact configured STUN
// destinations only in extended recovery. Desktop and short ICE stay intact.
#[cfg(feature = "zzlink-ice-quic-experimental")]
fn extra_stun_indices(extended:bool,role:u8,mobile:bool,count:usize,seed:u8)->Vec<usize>{
    if !extended||count==0{return Vec::new();}
    if role==2{return (0..count.min(2)).collect();}
    if role!=1||!mobile{return Vec::new();}
    let start=usize::from(seed)%count;
    (0..count.min(2)).map(|i|(start+i)%count).collect()
}

// A nonempty Android link snapshot showing IPv4 only can skip futile
// IPv6 DNS/socket checks. With IPv6 or absent evidence retain original
// dual-family exploration, including IPv4 for Android CLAT.
#[cfg(feature = "zzlink-ice-quic-experimental")]
fn mobile_network_types(has_v4:bool,has_v6:bool)->Vec<NetworkType>{
    if has_v4&&!has_v6{vec![NetworkType::Udp4]}
    else{vec![NetworkType::Udp4,NetworkType::Udp6]}
}

#[cfg(all(test,feature = "zzlink-ice-quic-experimental"))]
#[test]
fn mobile_extended_candidate_plan_is_bounded_and_keeps_desktop_unchanged(){
    assert_eq!(mobile_network_types(true,false),vec![NetworkType::Udp4]);
    assert_eq!(mobile_network_types(false,true),vec![NetworkType::Udp4,NetworkType::Udp6]);
    assert_eq!(mobile_network_types(false,false),vec![NetworkType::Udp4,NetworkType::Udp6]);
    assert_eq!(mobile_network_types(true,true),vec![NetworkType::Udp4,NetworkType::Udp6]);
    for seed in 0..=255u8{
        assert!(extra_stun_indices(false,1,true,4,seed).is_empty());
        assert!(extra_stun_indices(true,1,false,4,seed).is_empty());
        assert_eq!(extra_stun_indices(true,2,false,4,seed),vec![0,1]);
        let extra=extra_stun_indices(true,1,true,4,seed);
        assert_eq!(extra.len(),2);assert_ne!(extra[0],extra[1]);
        assert!(extra.iter().all(|i|*i<4));
        assert_eq!(extra_stun_indices(true,1,true,1,seed),vec![0]);
        assert!(extra_stun_indices(true,1,true,0,seed).is_empty());
    }
}

#[cfg(feature = "zzlink-ice-quic-experimental")]
async fn public_agent(attempt: Id, role: u8, extended: bool, network: &NetworkPin) -> ResultType<AgentGuard> {
    #[cfg(target_os = "android")]
    let net = network.scope_net().await?;
    #[cfg(not(target_os = "android"))]
    let _ = network;
    let mut urls = hbb_common::webrtc::WebRTCStream::configured_udp_stun_servers()
        .into_iter()
        .filter_map(|u| ice::url::Url::parse_url(&format!("stun:{u}")).ok())
        .take(4)
        .collect::<Vec<_>>();
    let configured=urls.len();
    let extra=extra_stun_indices(extended,role,cfg!(target_os="android"),configured,attempt[31]);
    let additional=extra.iter().map(|i|urls[*i].clone()).collect::<Vec<_>>();
    urls.extend(additional);
    #[cfg(target_os="android")]
    let network_types={
        let mut has_v4=false;
        let mut has_v6=false;
        if let Some(scoped)=net.as_ref(){
            for interface in scoped.get_interfaces().await{
                for address in interface.addrs(){
                    if address.addr().is_ipv4(){has_v4=true;}else{has_v6=true;}
                }
            }
        }
        let plan=mobile_network_types(has_v4,has_v6);
        hbb_common::log::info!("ZZLink ICE-QUIC: mobile scope v4={} v6={} family_count={} extra_stun_sockets={}",
            has_v4,has_v6,plan.len(),extra.len());
        plan
    };
    #[cfg(not(target_os="android"))]
    let network_types=vec![NetworkType::Udp4,NetworkType::Udp6];
    let (interval, checks, window) = check_plan(attempt, role, extended);
    hbb_common::log::info!("ZZLink ICE-QUIC: checks role={} window_ms={} interval_ms={} per_pair={} stun_destinations={}",
        role,window.as_millis(),interval.as_millis(),checks,urls.len());
    Ok(AgentGuard::new(
        Agent::new(AgentConfig {
            #[cfg(target_os="android")]
            deferred_srflx_from: (cfg!(target_os="android")&&role==1&&!extra.is_empty()).then_some(configured),
            urls,
            network_types,
            candidate_types: vec![CandidateType::Host, CandidateType::ServerReflexive],
            multicast_dns_mode: MulticastDnsMode::Disabled,
            ip_filter: Arc::new(Some(Box::new(|ip| match ip {
                std::net::IpAddr::V4(ip) => {
                    !ip.is_unspecified()
                        && !ip.is_loopback()
                        && !ip.is_link_local()
                        && !ip.is_multicast()
                        && !ip.is_broadcast()
                        && ip.octets()[0] != 0
                }
                std::net::IpAddr::V6(ip) => {
                    !ip.is_unspecified()
                        && !ip.is_loopback()
                        && (ip.segments()[0] & 0xffc0) != 0xfe80
                        && !ip.is_multicast()
                        && ip.to_ipv4_mapped().is_none()
                }
            }))),
            check_interval: interval,
            max_binding_requests: Some(checks),
            #[cfg(target_os = "android")]
            net,
            ..Default::default()
        })
        .await?,
    ))
}
#[cfg(feature = "zzlink-ice-quic-experimental")]
struct CheckTrace {
    started: Instant,
    role: u8,
    fixture: bool,
    local: Arc<[AtomicU64; 7]>,
    remote: [u64; 2],
    selected: bool,
    ready: bool,
    local_end: bool,
    remote_end: bool,
    first_local: Option<Duration>,
    first_remote: Option<Duration>,
    selected_at: Option<Duration>,
    ready_at: Option<Duration>,
}
#[cfg(feature = "zzlink-ice-quic-experimental")]
impl Drop for CheckTrace {
    fn drop(&mut self) {
        if !self.fixture {
            let ms = |v: Option<Duration>| v.map(|d| d.as_millis() as i64).unwrap_or(-1);
            hbb_common::log::info!("ZZLink ICE-QUIC: check_end role={} elapsed_ms={} local_v4={} local_v6={} remote_v4={} remote_v6={} selected={} peer_ready={} local_end={} remote_end={} srflx_v4={} srflx_v6={} filtered_address={} filtered_type={} filtered_budget={} local_first_ms={} remote_first_ms={} selected_ms={} ready_ms={}",
                self.role,self.started.elapsed().as_millis(),self.local[0].load(Ordering::Relaxed),self.local[1].load(Ordering::Relaxed),
                self.remote[0],self.remote[1],self.selected,self.ready,self.local_end,self.remote_end,self.local[2].load(Ordering::Relaxed),self.local[3].load(Ordering::Relaxed),
                self.local[4].load(Ordering::Relaxed),self.local[5].load(Ordering::Relaxed),self.local[6].load(Ordering::Relaxed),
                ms(self.first_local),ms(self.first_remote),ms(self.selected_at),ms(self.ready_at));
        }
    }
}
#[cfg(feature = "zzlink-ice-quic-experimental")]
async fn log_checklist(agent: &AgentGuard, role: u8) {
    // Pinned upstream exposes actual state and nomination, but leaves packet/
    // request/response counters at defaults. Do not report fictitious zeros.
    use ice::candidate::CandidatePairState;
    if let Ok(stats) = timeout(
        Duration::from_millis(200),
        agent.get_candidate_pairs_stats(),
    )
    .await
    {
        let mut states = [0usize; 5];
        let mut nominated = 0;
        for pair in &stats {
            match pair.state {
                CandidatePairState::Waiting => states[0] += 1,
                CandidatePairState::InProgress => states[1] += 1,
                CandidatePairState::Succeeded => states[2] += 1,
                CandidatePairState::Failed => states[3] += 1,
                _ => states[4] += 1,
            }
            if pair.nominated {
                nominated += 1;
            }
        }
        hbb_common::log::info!("ZZLink ICE-QUIC: checklist role={} total={} waiting={} in_progress={} succeeded={} failed={} other={} nominated={}",
            role,stats.len(),states[0],states[1],states[2],states[3],states[4],nominated);
    }
}
#[cfg(feature = "zzlink-ice-quic-experimental")]
async fn recv_ice(
    incoming: &mut mpsc::Receiver<Vec<u8>>,
    attempt: Id,
    kind: u8,
    duration: Duration,
) -> ResultType<Vec<u8>> {
    let end = Instant::now() + duration;
    for _ in 0..32 {
        let data = tokio::time::timeout_at(end, incoming.recv())
            .await?
            .ok_or_else(|| anyhow!("ICE owner closed"))?;
        if ice_control_kind(&data) == Some((kind, attempt)) {
            return Ok(data);
        }
    }
    bail!("ICE owner response budget")
}
/// Bound the initial checklist instead of flooding both agents with every
/// authenticated endpoint. Give each IP family two candidates immediately;
/// expand to all already authenticated candidates after a short head start.
/// The 9/25s attempt deadlines and total candidate limits are unchanged.
#[cfg(feature = "zzlink-ice-quic-experimental")]
#[derive(Default)]
struct ProgressiveIce {
    first: Option<Instant>,
    early: [u8;2],
    first_ip: [Option<std::net::IpAddr>;2],
    deferred: Vec<Arc<dyn Candidate+Send+Sync>>,
    open: bool,
    staged: usize,
    expanded: usize,
}
#[cfg(feature = "zzlink-ice-quic-experimental")]
impl ProgressiveIce {
    const HEAD_START:Duration=Duration::from_millis(750);
    fn deadline(&self)->Option<Instant>{
        if self.open||self.deferred.is_empty(){None}else{self.first.map(|s|s+Self::HEAD_START)}
    }
    fn add(&mut self,agent:&AgentGuard,c:Arc<dyn Candidate+Send+Sync>,now:Instant)->ResultType<()>{
        let start=*self.first.get_or_insert(now);
        if !self.open&&now.duration_since(start)>=Self::HEAD_START{self.expand(agent)?;}
        let family=usize::from(c.addr().is_ipv6());
        // Two STUN observations can describe the same egress. Give the
        // first distinct address one early slot without starving IPv6.
        let ip=c.addr().ip();
        let diverse=self.early[family]==2&&self.first_ip[family].is_some_and(|first|first!=ip);
        if self.early[family]==0{self.first_ip[family]=Some(ip);}
        else if self.first_ip[family]!=Some(ip){self.first_ip[family]=None;}
        if self.open||self.early[family]<2||diverse {
            self.early[family]=self.early[family].saturating_add(1);
            agent.add_remote_candidate(&c)?;
        }else{
            if self.deferred.len()>=usize::from(TRICKLE_MAX_CANDIDATES){bail!("ICE deferred candidate budget");}
            self.staged+=1;
            self.deferred.push(c);
        }
        Ok(())
    }
    fn expand(&mut self,agent:&AgentGuard)->ResultType<()>{
        self.open=true;
        for c in self.deferred.drain(..){
            agent.add_remote_candidate(&c)?;
            self.expanded+=1;
        }
        Ok(())
    }
}
#[cfg(feature = "zzlink-ice-quic-experimental")]
struct PreparedLocalTrickle {
    rx: mpsc::Receiver<ResultType<Vec<u8>>>,
    local: Arc<[AtomicU64; 7]>,
    started: Instant,
}

/// Start bounded local candidate gathering while the authenticated owner
/// hello is in flight. Nothing is transmitted to the peer by this callback;
/// the signed candidate queue is only drained after remote verification.
#[cfg(feature = "zzlink-ice-quic-experimental")]
fn prepare_local_trickle(
    agent: &AgentGuard,
    creds: &Credentials,
    attempt: Id,
    role: u8,
    fixture: bool,
) -> ResultType<PreparedLocalTrickle> {
    let (tx, rx) =
        mpsc::channel::<ResultType<Vec<u8>>>(usize::from(TRICKLE_MAX_CANDIDATES) + 1);
    let captured = Credentials {
        session: creds.session,
        secret: creds.secret.clone(),
    };
    let local = Arc::new(std::array::from_fn(|_|AtomicU64::new(0)));
    let counts=local.clone();
    let mut seq = 0;
    agent.on_candidate(Box::new(move |candidate| {
        let raw = match candidate {
            Some(c)
                if seq < TRICKLE_MAX_CANDIDATES
                    && (if fixture {
                        c.addr().ip().is_loopback() && c.candidate_type() == CandidateType::Host
                    } else {
                        public_ice_address(c.addr()).is_ok()
                            && (matches!(
                                c.candidate_type(),
                                CandidateType::ServerReflexive | CandidateType::Host
                            ))
                    }) =>
            {
                let family=if c.addr().is_ipv6(){1}else{0};
                local[family].fetch_add(1,Ordering::Relaxed);
                if c.candidate_type()==CandidateType::ServerReflexive {
                    local[family+2].fetch_add(1,Ordering::Relaxed);
                }
                Some(c.marshal())
            }
            Some(c) => {
                // Anonymous, bounded per-attempt counters, not endpoints or
                // evidence that no future direct route is possible.
                let reason = if seq >= TRICKLE_MAX_CANDIDATES { 6 }
                    else if !matches!(c.candidate_type(),CandidateType::ServerReflexive|CandidateType::Host) { 5 }
                    else { 4 };
                local[reason].fetch_add(1, Ordering::Relaxed);
                return Box::pin(async {});
            }
            None => None,
        };
        let wire = trickle_frame(&captured, &attempt, role, seq, raw.as_deref());
        if raw.is_some() {
            seq += 1;
        }
        let tx = tx.clone();
        Box::pin(async move {
            let _ = tx.try_send(wire);
        })
    }));
    agent.gather_candidates()?;
    Ok(PreparedLocalTrickle {rx,local:counts,started:Instant::now()})
}
#[cfg(feature = "zzlink-ice-quic-experimental")]
async fn channel_trickle_prepared(
    agent: &AgentGuard,
    creds: &Credentials,
    attempt: Id,
    role: u8,
    remote: &IceHello,
    send: &mut impl FnMut(Vec<u8>) -> ResultType<()>,
    incoming: &mut mpsc::Receiver<Vec<u8>>,
    fixture: bool,
    prepared: PreparedLocalTrickle,
) -> ResultType<Arc<dyn Conn + Send + Sync>> {
    let PreparedLocalTrickle {mut rx,local,started}=prepared;
    if !fixture {
        hbb_common::log::info!("ZZLink ICE-QUIC: local prewarm role={} overlap_ms={} buffered={}",
            role,started.elapsed().as_millis(),rx.len());
    }
    let local_trace = local.clone();
    let mut trace = CheckTrace {
        started: Instant::now(),
        role,
        fixture,
        local: local_trace,
        remote: [0, 0],
        selected: false,
        ready: false,
        local_end: false,
        remote_end: false,
        first_local: None,
        first_remote: None,
        selected_at: None,
        ready_at: None,
    };
    let (_cancel, check_rx) = mpsc::channel(1);
    let check = async {
        let c: Arc<dyn Conn + Send + Sync> = if role == 1 {
            agent
                .dial(check_rx, remote.ufrag.clone(), remote.pwd.clone())
                .await?
        } else {
            agent
                .accept(check_rx, remote.ufrag.clone(), remote.pwd.clone())
                .await?
        };
        Ok::<_, hbb_common::anyhow::Error>(c)
    };
    tokio::pin!(check);
    let mut reader = TrickleReader::new();
    let mut selected = None;
    let mut ready = false;
    let mut local_end = false;
    let mut stale = 0;
    let mut progressive=ProgressiveIce::default();
    while selected.is_none() || !ready {
        // A single advertised endpoint can still yield a peer-reflexive pair.
        // Only the controller cancels, after both authenticated lists ended empty.
        if role==1 && local_end && reader.ended && trace.first_local.is_none()
            && reader.next==0 && selected.is_none() && !ready {
            bail!("ICE no public candidates on either peer");
        }
        let expand_at=progressive.deadline();
        let wake_at=expand_at.unwrap_or_else(||Instant::now()+Duration::from_secs(60));
        tokio::select! {
            _=tokio::time::sleep_until(wake_at),if expand_at.is_some()&&selected.is_none()=>{
                progressive.expand(agent)?;
                if !fixture{hbb_common::log::info!("ZZLink ICE-QUIC: candidate checklist expanded role={} deferred_total={} released={}",role,progressive.staged,progressive.expanded);}
            }
            result=&mut check, if selected.is_none()=>{
                selected=Some(result?);trace.selected=true;
                trace.selected_at=Some(trace.started.elapsed());
                if !fixture{
                    if let Some(pair)=agent.get_selected_candidate_pair(){
                        hbb_common::log::info!("ZZLink ICE-QUIC: selected role={} local_class={:?} remote_class={:?} ipv6={}",
                            role,pair.local.candidate_type(),pair.remote.candidate_type(),pair.remote.addr().is_ipv6());
                    }
                }
                send(cap_frame(creds,attempt,role+2,None)?)?;
            }
            frame=rx.recv(),if !local_end=>{
                let data=frame.ok_or_else(||anyhow!("ICE local trickle ended"))??;
                let off=TRICKLE_DOMAIN.len()+66;
                local_end=data.get(off..off+2)==Some(&[0,0]);trace.local_end=local_end;
                if !local_end && trace.first_local.is_none() { trace.first_local=Some(trace.started.elapsed()); }
                send(data)?;
            }
            frame=incoming.recv()=>{
                let data=frame.ok_or_else(||anyhow!("ICE owner channel ended"))?;
                match ice_control_kind(&data){
                    Some((kind,id)) if id==attempt && kind==9-role=>{
                        if let Some(c)=reader.decode(creds,&attempt,3-role,&data,fixture)?{
                            trace.remote[if c.addr().is_ipv6(){1}else{0}]+=1;
                            if trace.first_remote.is_none() { trace.first_remote=Some(trace.started.elapsed()); }
                            if selected.is_none(){progressive.add(agent,c,Instant::now())?;}
                        }
                        trace.remote_end=reader.ended;
                    }
                    Some((kind,id)) if id==attempt && kind==5-role=>{
                        cap_verify(creds,attempt,kind,&data,None)?;ready=true;trace.ready=true;
                        if trace.ready_at.is_none() { trace.ready_at=Some(trace.started.elapsed()); }
                    }
                    _=>{stale+=1;if stale>32{bail!("ICE unrelated response budget");}}
                }
            }
        }
    }
    if !fixture{hbb_common::log::info!("ZZLink ICE-QUIC: progressive checklist role={} staged={} expanded={}",role,progressive.staged,progressive.expanded);}
    selected.ok_or_else(|| anyhow!("ICE no selected pair"))
}

#[cfg(all(test,feature = "zzlink-ice-quic-experimental"))]
async fn channel_trickle(
    agent: &AgentGuard, creds: &Credentials, attempt: Id, role: u8, remote: &IceHello,
    send: &mut impl FnMut(Vec<u8>) -> ResultType<()>,
    incoming: &mut mpsc::Receiver<Vec<u8>>, fixture: bool,
)->ResultType<Arc<dyn Conn+Send+Sync>> {
    let prepared=prepare_local_trickle(agent,creds,attempt,role,fixture)?;
    channel_trickle_prepared(agent,creds,attempt,role,remote,send,incoming,fixture,prepared).await
}
#[cfg(feature = "zzlink-ice-quic-experimental")]
pub(in crate::zzlink) async fn ice_controller_path(
    creds: &Credentials,
    signer: &sign::SecretKey,
    send: &mut impl FnMut(Vec<u8>) -> ResultType<()>,
    incoming: &mut mpsc::Receiver<Vec<u8>>,
    extended: bool,
    attempt: Option<Id>,
) -> ResultType<Option<VerifiedLane>> {
    if !ice_scope() {
        return Ok(None);
    }
    for _ in 0..20 {
        if incoming.try_recv().is_err() {
            break;
        }
    }
    let attempt = attempt.unwrap_or_else(fresh);
    let (request, reply) = if extended { (10, 11) } else { (1, 2) };
    send(cap_frame(creds, attempt, request, Some(signer))?)?;
    let ack = match recv_ice(incoming, attempt, reply, Duration::from_millis(700)).await {
        Ok(a) => a,
        Err(_) => {
            hbb_common::log::info!(
                "ZZLink ICE-QUIC: capability not acknowledged extended={}",
                extended
            );
            return Ok(None);
        }
    };
    cap_verify(creds, attempt, reply, &ack, None)?;
    hbb_common::log::info!(
        "ZZLink ICE-QUIC: capability acknowledged extended={}",
        extended
    );
    let (_, _, window) = check_plan(attempt, 1, extended);
    let outcome = async {
        let _permit = QUIC_ATTEMPTS
            .try_acquire()
            .map_err(|_| anyhow!("ICE QUIC candidate budget"))?;
        let network = NetworkPin::capture(false).await?;
        let agent = public_agent(attempt, 1, extended, &network).await?;
        let local = Identity::new()?;
        let (u, p) = agent.get_local_user_credentials().await;
        let offer = hello_frame(
            creds,
            &attempt,
            1,
            &[0; 32],
            &IceHello {
                ufrag: u,
                pwd: p,
                certificate: local.cert.clone(),
            },
            Some(signer),
        )?;
        let digest = hello_digest(&offer);
        let prepared=prepare_local_trickle(&agent,creds,attempt,1,false)?;
        send(offer)?;
        let answer = tokio::select! {
            _ = network.wait_changed() => return Err(NetworkChanged.into()),
            result = recv_ice(incoming, attempt, 6, Duration::from_secs(2)) => result?,
        };
        let remote = hello_read(creds, &attempt, 2, &digest, &answer, None)?;
        hbb_common::log::info!("ZZLink ICE-QUIC: authenticated offer/answer complete role=1");
        let result = tokio::select! {
            _ = network.wait_changed() => return Err(NetworkChanged.into()),
            result = timeout(window, channel_trickle_prepared(
                &agent, creds, attempt, 1, &remote, send, incoming, false, prepared
            )) => result,
        };
        log_checklist(&agent, 1).await;
        let conn = result??;
        hbb_common::log::info!("ZZLink ICE-QUIC: checks verified; entering mutual TLS role=1");
        let tls_started = Instant::now();
        let lane = timeout(
            Duration::from_secs(3),
            finish_ice_lane(
                agent,
                conn,
                local,
                remote.certificate,
                creds.session,
                attempt,
                digest,
                true,
                false,
                network,
            ),
        )
        .await??;
        hbb_common::log::info!("ZZLink ICE-QUIC: verified direct UDP and mutual TLS role=1 tls_ms={}",tls_started.elapsed().as_millis());
        Ok::<_, hbb_common::anyhow::Error>(lane)
    }
    .await;
    match outcome {
        Ok(lane) => Ok(Some(lane)),
        Err(err) => {
            // The owner relay is still active; cancel the exact failed
            // attempt before the original matrix is retried.
            let start=Instant::now();
            let mut verified=false;
            if let Ok(cancel) = cap_frame(creds, attempt, 9, None) {
                if send(cancel).is_ok(){
                    // Legacy peers do not send this optional receipt. The
                    // adaptive scheduler subtracts already-waited time from
                    // its existing conservative cooldown on missing receipt.
                    if let Ok(ack)=recv_ice(incoming,attempt,12,Duration::from_millis(700)).await {
                        verified=cap_verify(creds,attempt,12,&ack,None).is_ok();
                    }
                }
            }
            let waited=start.elapsed();
            hbb_common::log::info!("ZZLink ICE-QUIC: cancellation receipt verified={} wait_ms={}",verified,waited.as_millis());
            Err(err.context(IceCancelMeasurement{waited,verified}))
        }
    }
}
#[cfg(feature = "zzlink-ice-quic-experimental")]
pub(in crate::zzlink) async fn ice_host_path(
    creds: &Credentials,
    offer: IceOffer,
    mut send: impl FnMut(Vec<u8>) -> ResultType<()>,
    mut incoming: mpsc::Receiver<Vec<u8>>,
) -> ResultType<VerifiedLane> {
    if !ice_scope() {
        bail!("ICE QUIC platform unavailable");
    }
    let _permit = QUIC_ATTEMPTS
        .try_acquire()
        .map_err(|_| anyhow!("ICE QUIC candidate budget"))?;
    let network = NetworkPin::capture(false).await?;
    let agent = public_agent(offer.attempt, 2, offer.extended, &network).await?;
    let (_, _, window) = check_plan(offer.attempt, 2, offer.extended);
    let local = Identity::new()?;
    let (u, p) = agent.get_local_user_credentials().await;
    let prepared=prepare_local_trickle(&agent,creds,offer.attempt,2,false)?;
    send(hello_frame(
        creds,
        &offer.attempt,
        2,
        &offer.digest,
        &IceHello {
            ufrag: u,
            pwd: p,
            certificate: local.cert.clone(),
        },
        None,
    )?)?;
    hbb_common::log::info!("ZZLink ICE-QUIC: authenticated offer/answer complete role=2");
    let result = tokio::select! {
        _ = network.wait_changed() => return Err(NetworkChanged.into()),
        result = timeout(window, channel_trickle_prepared(
            &agent, creds, offer.attempt, 2, &offer.remote, &mut send,
            &mut incoming, false, prepared,
        )) => result,
    };
    log_checklist(&agent, 2).await;
    let conn = result??;
    hbb_common::log::info!("ZZLink ICE-QUIC: checks verified; entering mutual TLS role=2");
    let tls_started = Instant::now();
    let lane = timeout(
        Duration::from_secs(3),
        finish_ice_lane(
            agent,
            conn,
            local,
            offer.remote.certificate,
            creds.session,
            offer.attempt,
            offer.digest,
            false,
            false,
            network,
        ),
    )
    .await??;
    hbb_common::log::info!("ZZLink ICE-QUIC: host verified direct UDP and mutual TLS role=2 tls_ms={}",tls_started.elapsed().as_millis());
    Ok(lane)
}
#[cfg(feature = "zzlink-ice-quic-experimental")]
#[tokio::test]
async fn ice_quic_empty_completed_lists_release_the_controller_without_waiting_for_checks() {
    hbb_common::sodiumoxide::init().unwrap();
    let creds = Credentials { session: fresh(), secret: mac::gen_key() };
    let attempt = fresh();
    let agent = fixture_agent(false).await.unwrap();
    let (ufrag, pwd) = agent.get_local_user_credentials().await;
    let remote = IceHello { ufrag, pwd, certificate: Identity::new().unwrap().cert };
    let (tx, mut rx) = mpsc::channel(1);
    tx.send(trickle_frame(&creds, &attempt, 2, 0, None).unwrap()).await.unwrap();
    // Production filtering excludes the fixture's only (loopback) address.
    let result = timeout(Duration::from_secs(2),
        channel_trickle(&agent, &creds, attempt, 1, &remote, &mut |_| Ok(()), &mut rx, false)).await;
    agent.finish().await.unwrap();
    assert!(matches!(result, Ok(Err(e)) if e.to_string().contains("no public candidates")));
}
#[cfg(feature = "zzlink-ice-quic-experimental")]
#[tokio::test]
async fn ice_quic_capability_and_real_channel_trickle() {
    hbb_common::sodiumoxide::init().unwrap();
    for (v6,prewarm) in [(false,false),(true,false),(false,true),(true,true)] {
        let creds = Credentials {
            session: fresh(),
            secret: mac::gen_key(),
        };
        let attempt = fresh();
        let (pk, sk) = sign::gen_keypair();
        let cap = ice_request(&creds, attempt, &sk).unwrap();
        assert_eq!(ice_request_attempt(&creds, &pk, &cap).unwrap(), attempt);
        let (wrong, _) = sign::gen_keypair();
        assert!(ice_request_attempt(&creds, &wrong, &cap).is_err());
        let ack = ice_ack(&creds, attempt, false).unwrap();
        cap_verify(&creds, attempt, 2, &ack, None).unwrap();
        assert!(cap_verify(&creds, fresh(), 2, &ack, None).is_err());
        let cancel = cap_frame(&creds, attempt, 9, None).unwrap();
        assert!(ice_cancel_verify(&creds, attempt, &cancel).is_ok());
        assert!(ice_cancel_verify(&creds, fresh(), &cancel).is_err());
        let receipt=ice_cancel_ack(&creds,attempt).unwrap();
        assert_eq!(ice_control_kind(&receipt),Some((12,attempt)));
        assert!(cap_verify(&creds,attempt,12,&receipt,None).is_ok());
        assert!(cap_verify(&creds,fresh(),12,&receipt,None).is_err());
        assert!(cap_verify(&creds,attempt,9,&receipt,None).is_err());
        let wrong_owner=Credentials{session:creds.session,secret:mac::gen_key()};
        assert!(cap_verify(&wrong_owner,attempt,12,&receipt,None).is_err());
        let mut tampered=receipt;
        *tampered.last_mut().unwrap()^=1;
        assert!(cap_verify(&creds,attempt,12,&tampered,None).is_err());
        let ca = fixture_agent(v6).await.unwrap();
        let cb = fixture_agent(v6).await.unwrap();
        let ia = Identity::new().unwrap();
        let ib = Identity::new().unwrap();
        let (au, ap) = ca.get_local_user_credentials().await;
        let (bu, bp) = cb.get_local_user_credentials().await;
        let a = IceHello {
            ufrag: au,
            pwd: ap,
            certificate: ia.cert.clone(),
        };
        let b = IceHello {
            ufrag: bu,
            pwd: bp,
            certificate: ib.cert.clone(),
        };
        let (at, mut ar) = mpsc::channel(20);
        let (bt, mut br) = mpsc::channel(20);
        let mut asend = |w| {
            at.try_send(w)
                .map_err(|_| anyhow!("fixture channel A full"))
        };
        let mut bsend = |w| {
            bt.try_send(w)
                .map_err(|_| anyhow!("fixture channel B full"))
        };
        let (ac, bc) = timeout(Duration::from_secs(4), async {
            if prewarm {
                let pa=prepare_local_trickle(&ca,&creds,attempt,1,true)?;
                let pb=prepare_local_trickle(&cb,&creds,attempt,2,true)?;
                // Simulated signed-hello RTT. Only local queues fill; no
                // address/candidate leaves the attempt until peer is verified.
                let start=Instant::now();
                while pa.rx.is_empty()||pb.rx.is_empty(){
                    if start.elapsed()>Duration::from_secs(1){bail!("local prewarm stalled");}
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                assert!(ar.is_empty()&&br.is_empty());
                println!("ICE prewarm local signed candidate buffered in {}ms",start.elapsed().as_millis());
                tokio::try_join!(
                    channel_trickle_prepared(&ca,&creds,attempt,1,&b,&mut asend,&mut br,true,pa),
                    channel_trickle_prepared(&cb,&creds,attempt,2,&a,&mut bsend,&mut ar,true,pb)
                )
            } else {
                tokio::try_join!(
                    channel_trickle(&ca, &creds, attempt, 1, &b, &mut asend, &mut br, true),
                    channel_trickle(&cb, &creds, attempt, 2, &a, &mut bsend, &mut ar, true)
                )
            }
        })
        .await
        .unwrap()
        .unwrap();
        assert!(
            ac.local_addr().unwrap().ip().is_loopback()
                && bc.local_addr().unwrap().ip().is_loopback()
        );
        ca.finish().await.unwrap();
        cb.finish().await.unwrap();
    }
}
#[cfg(feature = "zzlink-ice-quic-experimental")]
#[tokio::test]
async fn ice_quic_old_peer_without_capability_falls_back_without_gather() {
    hbb_common::sodiumoxide::init().unwrap();
    let creds = Credentials {
        session: fresh(),
        secret: mac::gen_key(),
    };
    let (_, sk) = sign::gen_keypair();
    let (_tx, mut rx) = mpsc::channel(20);
    let mut count = 0;
    let result = ice_controller_path(
        &creds,
        &sk,
        &mut |w| {
            assert_eq!(ice_control_kind(&w).unwrap().0, 1);
            count += 1;
            Ok(())
        },
        &mut rx,
        false,
        None,
    )
    .await
    .unwrap();
    if ice_scope() {
        assert!(result.is_none() && count == 1);
    }
}
#[cfg(feature = "zzlink-ice-quic-experimental")]
#[test]
fn ice_quic_adaptive_window_matches_peer_budget() {
    // A fixed generation prefix, varied random suffix. Both roles must keep
    // complementary rates and the faster role must not be pinned to one end.
    let mut fast_roles=[false;2];
    let mut skews=std::collections::BTreeSet::new();
    for i in 0..10u8 {
        let mut a=[0;32];a[..8].copy_from_slice(&1u64.to_be_bytes());
        a[30]=i;a[31]=i&1;
        let (left,lc,w)=check_plan(a,1,false);
        let (right,rc,_)=check_plan(a,2,false);
        assert_ne!(left,right);
        assert!(left*lc as u32>=w&&right*rc as u32>=w);
        fast_roles[usize::from(left>right)]=true;
        skews.insert(left.as_millis().abs_diff(150));
    }
    assert_eq!(fast_roles,[true,true]);
    assert_eq!(skews.len(),5);

    for i in 1..=32u8 {
        let attempt = [i; 32];
        for extended in [false, true] {
            let (a, ac, w) = check_plan(attempt, 1, extended);
            let (b, bc, w2) = check_plan(attempt, 2, extended);
            assert_eq!(w, w2);
            assert_ne!(a, b);
            assert!(a * ac as u32 >= w && b * bc as u32 >= w);
            assert!(ac <= 96 && bc <= 96);
        }
    }
    hbb_common::sodiumoxide::init().unwrap();
    let creds = Credentials {
        session: fresh(),
        secret: mac::gen_key(),
    };
    let attempt = fresh();
    let (pk, sk) = sign::gen_keypair();
    let request = cap_frame(&creds, attempt, 10, Some(&sk)).unwrap();
    assert_eq!(ice_request_attempt(&creds, &pk, &request).unwrap(), attempt);
    let reply = ice_ack(&creds, attempt, true).unwrap();
    assert!(cap_verify(&creds, attempt, 11, &reply, None).is_ok());
    assert!(cap_verify(&creds, attempt, 2, &reply, None).is_err());
}
// Actual ICE protocol over an isolated virtual UDP router. No real addresses,
// external packets or fake candidate successes; the router drops traffic until
// the controlled blackout ends, then the actual agents must select and echo.
#[cfg(all(test,feature="zzlink-ice-quic-experimental"))]
async fn isolated_ice_cadence_trial(extended:bool,legacy:bool,fast:bool,blackout_ms:u64)->ResultType<(bool,u128,u64,u64)> {
    use ice_util::vnet::{chunk::Chunk, net, router};

    let mut wan = router::Router::new(router::RouterConfig {
        cidr: "0.0.0.0/0".to_owned(),
        ..Default::default()
    })?;
    let available = Arc::new(AtomicBool::new(false));
    let drops = Arc::new(AtomicU64::new(0));
    let packets=Arc::new(AtomicU64::new(0));
    let total=packets.clone();
    let allow = available.clone();
    let missed = drops.clone();
    wan.add_chunk_filter(Box::new(move |_: &(dyn Chunk + Send + Sync)| {
        total.fetch_add(1,Ordering::Relaxed);
        let ok = allow.load(Ordering::Acquire);
        if !ok {
            missed.fetch_add(1, Ordering::Relaxed);
        }
        ok
    }))
    .await;
    let wan = Arc::new(tokio::sync::Mutex::new(wan));
    let a_net = Arc::new(net::Net::new(Some(net::NetConfig {
        static_ips: vec!["192.0.2.1".into()],
        ..Default::default()
    })));
    let b_net = Arc::new(net::Net::new(Some(net::NetConfig {
        static_ips: vec!["192.0.2.2".into()],
        ..Default::default()
    })));
    for n in [&a_net, &b_net] {
        let nic = n.get_nic()?;
        wan.lock().await.add_net(nic.clone()).await?;
        nic.lock().await.set_router(wan.clone()).await?;
    }
    wan.lock().await.start().await?;
    let attempt = [9; 32];
    let config = |role, n: Arc<net::Net>| {
        let (interval, checks, _) = if legacy {
            (Duration::from_millis(100), 74, Duration::from_secs(9))
        } else if fast {
            // Higher initial cadence with the same absolute deadline and
            // bounded pair-request budget; not enabled in product.
            let iv=if role==1{100}else{108};
            (Duration::from_millis(iv),((9_000+iv-1)/iv+2) as u16,Duration::from_secs(9))
        } else {
            check_plan(attempt, role, extended)
        };
        AgentConfig {
            net: Some(n),
            network_types: vec![NetworkType::Udp4],
            candidate_types: vec![CandidateType::Host],
            multicast_dns_mode: MulticastDnsMode::Disabled,
            check_interval: interval,
            max_binding_requests: Some(checks),
            ..Default::default()
        }
    };
    let a = AgentGuard::new(Agent::new(config(1, a_net)).await?);
    let b = AgentGuard::new(Agent::new(config(2, b_net)).await?);
    fn gather(agent: &AgentGuard) -> ResultType<oneshot::Receiver<()>> {
        let (tx, rx) = oneshot::channel();
        let mut tx = Some(tx);
        agent.on_candidate(Box::new(move |c| {
            let done = if c.is_none() { tx.take() } else { None };
            Box::pin(async move {
                if let Some(t) = done {
                    let _ = t.send(());
                }
            })
        }));
        agent.gather_candidates()?;
        Ok(rx)
    }
    let (ga, gb) = (gather(&a)?, gather(&b)?);
    let (ga, gb) = timeout(Duration::from_secs(3), async { tokio::join!(ga, gb) }).await?;
    ga?;
    gb?;
    for c in a.get_local_candidates().await? {
        let remote: Arc<dyn Candidate + Send + Sync> =
            Arc::new(unmarshal_candidate(&c.marshal())?);
        b.add_remote_candidate(&remote)?;
    }
    for c in b.get_local_candidates().await? {
        let remote: Arc<dyn Candidate + Send + Sync> =
            Arc::new(unmarshal_candidate(&c.marshal())?);
        a.add_remote_candidate(&remote)?;
    }
    let ((au, ap), (bu, bp)) = tokio::join!(
        a.get_local_user_credentials(),
        b.get_local_user_credentials()
    );
    let (_at, ar) = mpsc::channel(1);
    let (_bt, br) = mpsc::channel(1);
    let start = Instant::now();
    let unblock = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(blackout_ms)).await;
        available.store(true, Ordering::Release);
    });
    let deadline = if extended {
        Duration::from_secs(25)
    } else {
        Duration::from_secs(9)
    };
    let selected = timeout(deadline, async {
        tokio::try_join!(a.dial(ar, bu, bp), b.accept(br, au, ap))
    })
    .await;
    let elapsed = start.elapsed().as_millis();
    let ok = if let Ok(Ok((ac, bc))) = selected {
        let data = [0x53u8; 64];
        let mut received = [0u8; 64];
        ac.send(&data).await?;
        let n = timeout(Duration::from_secs(2), bc.recv(&mut received)).await??;
        n == data.len() && received == data
    } else {
        false
    };
    unblock.abort();
    a.finish().await?;
    b.finish().await?;
    wan.lock().await.stop().await?;
    Ok((ok, elapsed, drops.load(Ordering::Relaxed),packets.load(Ordering::Relaxed)))
}
#[cfg(feature = "zzlink-ice-quic-experimental")]
#[tokio::test]
async fn ice_quic_real_ice_blackout_recovery_window() {
    let old = isolated_ice_cadence_trial(false,true,false,7_900).await.unwrap();
    let new = isolated_ice_cadence_trial(false,false,false,7_900).await.unwrap();
    let old_long = isolated_ice_cadence_trial(false,true,false,17_000).await.unwrap();
    let sustained = isolated_ice_cadence_trial(true,false,false,17_000).await.unwrap();
    println!("virtual real ICE blackout legacy={old:?} short={new:?} legacy_long={old_long:?} sustained={sustained:?}");
    assert!(old.2 > 0 && new.2 > 0 && old_long.2 > 0 && sustained.2 > 0);
    assert!(
        !old_long.0 && new.0 && sustained.0,
        "adapted real ICE agents failed to recover the isolated path"
    );
}
#[cfg(feature="zzlink-ice-quic-experimental")]
#[tokio::test]
async fn ice_quic_cadence_matched_fast_start_lab() {
    for blackout in [0u64,1_000,7_900] {
        let mut baseline=Vec::new();
        let mut fast=Vec::new();
        for use_fast in [false,true,true,false] {
            let result=isolated_ice_cadence_trial(false,false,use_fast,blackout).await.unwrap();
            if use_fast{fast.push(result);}else{baseline.push(result);}
        }
        println!("matched real ICE cadence blackout_ms={blackout} baseline={baseline:?} fast={fast:?}");
        // Both actual byte echoes must complete with identical 9s ceilings.
        assert!(baseline.iter().all(|r|r.0)&&fast.iter().all(|r|r.0));
    }
}
#[cfg(all(test,feature="zzlink-ice-quic-experimental"))]
#[path="ice_quic_nat_lab.rs"]
mod nat_lab;

// Deliberately ignored and explicitly gated. Peer discovery uses only the
// existing ZZDesk STUN providers and the other owned machine's ready record.
// No app login, TURN, additional rendezvous, or firewall/profile changes.
#[tokio::test]
#[ignore]
async fn ice_only_paired_owned_wan_diagnostic() {
    use serde_json::{json, Value};
    use std::{
        path::PathBuf,
        time::{SystemTime, UNIX_EPOCH},
    };
    fn now_ms() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64
    }
    fn atomic(p: &std::path::Path, v: &Value) -> ResultType<()> {
        let tmp = p.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_vec(v)?)?;
        std::fs::rename(tmp, p)?;
        Ok(())
    }
    async fn run(dir: &std::path::Path, role: u8, start: u64) -> ResultType<Value> {
        // Both local agents start gathering together; no long artificial
        // preflight delay after maps were gathered.
        atomic(&dir.join("stage.json"), &json!({"stage":"waiting_start"}))?;
        let now = now_ms();
        if start < now || start - now > 60_000 {
            bail!("invalid diagnostic start");
        }
        tokio::time::sleep(Duration::from_millis(start - now)).await;
        let urls = hbb_common::webrtc::WebRTCStream::default_stun_servers()
            .into_iter()
            .filter_map(|u| ice::url::Url::parse_url(&format!("stun:{u}")).ok())
            .take(4)
            .collect();
        let agent = AgentGuard::new(
            Agent::new(AgentConfig {
                urls,
                network_types: vec![NetworkType::Udp4],
                candidate_types: vec![CandidateType::ServerReflexive],
                multicast_dns_mode: MulticastDnsMode::Disabled,
                check_interval: Duration::from_millis(150),
                max_binding_requests: Some(74),
                ..Default::default()
            })
            .await?,
        );
        let identity = Identity::new()?;
        let (tx, rx) = oneshot::channel();
        let mut tx = Some(tx);
        let candidates = Arc::new(Mutex::new(Vec::<String>::new()));
        let collect = candidates.clone();
        agent.on_candidate(Box::new(move |c| {
            let list = collect.clone();
            let done = if c.is_none() { tx.take() } else { None };
            Box::pin(async move {
                if let Some(c) = c {
                    if c.candidate_type() == CandidateType::ServerReflexive
                        && address(c.addr(), false).is_ok()
                    {
                        let mut list = list.lock().unwrap();
                        if list.len() < 16 {
                            list.push(c.marshal());
                        }
                    }
                } else if let Some(done) = done {
                    let _ = done.send(());
                }
            })
        }));
        atomic(&dir.join("stage.json"), &json!({"stage":"gather"}))?;
        agent.gather_candidates()?;
        // All gathered candidates (same fixed providers). This is a
        // diagnostic, while the product proposal will trickle incrementally.
        let _ = timeout(Duration::from_secs(6), rx).await;
        let list = candidates.lock().unwrap().clone();
        if list.is_empty() {
            bail!("no public ICE candidates");
        }
        let (ufrag, pwd) = agent.get_local_user_credentials().await;
        let nonce = fresh()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        atomic(
            &dir.join("ready.json"),
            &json!({"nonce":nonce,"role":role,"at_ms":now_ms(),"ufrag":ufrag,"pwd":pwd,
            "cert":identity.cert.as_ref(),"candidates":list}),
        )?;
        atomic(
            &dir.join("stage_ready.json"),
            &json!({"stage":"ready","candidate_count":list.len()}),
        )?;
        let plan = timeout(Duration::from_secs(80), async {
            loop {
                if let Ok(data) = std::fs::read(dir.join("plan.json")) {
                    break data;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await?;
        let plan: Value = serde_json::from_slice(&plan)?;
        if plan["nonce"].as_str() != Some(nonce.as_str()) {
            bail!("stale ICE plan");
        }
        let peer = &plan["peer"];
        if peer["role"].as_u64() != Some(u64::from(3 - role)) {
            bail!("ICE peer role mismatch");
        }
        let remote_ufrag = peer["ufrag"]
            .as_str()
            .ok_or_else(|| anyhow!("missing ufrag"))?
            .to_owned();
        let remote_pwd = peer["pwd"]
            .as_str()
            .ok_or_else(|| anyhow!("missing pwd"))?
            .to_owned();
        if remote_ufrag.len() > 128
            || remote_pwd.len() > 128
            || remote_ufrag.len() < 4
            || remote_pwd.len() < 22
        {
            bail!("ICE credential shape");
        }
        let peer_cert: Vec<u8> = serde_json::from_value(peer["cert"].clone())?;
        if peer_cert.is_empty() || peer_cert.len() > CERT_MAX {
            bail!("peer fixture certificate shape");
        }
        let cert = CertificateDer::from(peer_cert);
        let remote_candidates = peer["candidates"]
            .as_array()
            .ok_or_else(|| anyhow!("missing candidates"))?;
        if remote_candidates.is_empty() || remote_candidates.len() > 16 {
            bail!("ICE candidate count");
        }
        for c in remote_candidates {
            let raw = c.as_str().ok_or_else(|| anyhow!("invalid candidate"))?;
            if raw.len() > 512 {
                bail!("ICE candidate length");
            }
            let c: Arc<dyn Candidate + Send + Sync> = Arc::new(unmarshal_candidate(raw)?);
            if c.candidate_type() != CandidateType::ServerReflexive
                || c.network_type() != NetworkType::Udp4
            {
                bail!("non-public/non-UDP ICE candidate");
            }
            address(c.addr(), false)?;
            agent.add_remote_candidate(&c)?;
        }
        atomic(
            &dir.join("stage_checks.json"),
            &json!({"stage":"checks","local_candidates":list.len(),"remote_candidates":remote_candidates.len()}),
        )?;
        let (_cancel, rx) = mpsc::channel(1);
        let start = Instant::now();
        let conn: Arc<dyn Conn + Send + Sync> = if role == 1 {
            timeout(
                Duration::from_secs(25),
                agent.dial(rx, remote_ufrag, remote_pwd),
            )
            .await??
        } else {
            timeout(
                Duration::from_secs(25),
                agent.accept(rx, remote_ufrag, remote_pwd),
            )
            .await??
        };
        let ice_ms = start.elapsed().as_millis();
        let pair = agent
            .get_selected_candidate_pair()
            .ok_or_else(|| anyhow!("ICE selected pair missing"))?;
        if pair.local.candidate_type() == CandidateType::Relay
            || pair.remote.candidate_type() == CandidateType::Relay
        {
            bail!("unexpected ICE relay");
        }
        let local_class = format!("{:?}", pair.local.candidate_type());
        let remote_class = format!("{:?}", pair.remote.candidate_type());
        atomic(
            &dir.join("stage_selected.json"),
            &json!({"stage":"selected","ice_ms":ice_ms,"local_class":local_class,"remote_class":remote_class}),
        )?;
        let socket = IceSocket::with_scope(agent.arc(), conn, false)?;
        let remote = socket.shared.remote;
        let ep = if role == 1 {
            let mut endpoint = Endpoint::new_with_abstract_socket(
                EndpointConfig::default(),
                None,
                socket.clone(),
                Arc::new(quinn::TokioRuntime),
            )?;
            endpoint.set_default_client_config(client_cfg(
                identity,
                cert.clone(),
                Duration::from_millis(100),
            )?);
            endpoint
        } else {
            Endpoint::new_with_abstract_socket(
                EndpointConfig::default(),
                Some(server_cfg(
                    identity,
                    cert.clone(),
                    Duration::from_millis(100),
                )?),
                socket.clone(),
                Arc::new(quinn::TokioRuntime),
            )?
        };
        let tls_start = Instant::now();
        let quic = if role == 1 {
            timeout(
                Duration::from_secs(8),
                ep.connect(remote, "zzlink.localhost")?,
            )
            .await??
        } else {
            timeout(Duration::from_secs(8), async {
                ep.accept()
                    .await
                    .ok_or_else(|| anyhow!("QUIC accept closed"))?
                    .await
                    .map_err(hbb_common::anyhow::Error::from)
            })
            .await??
        };
        let tls_ms = tls_start.elapsed().as_millis();
        let got = quic
            .peer_identity()
            .ok_or_else(|| anyhow!("missing certificate"))?
            .downcast::<Vec<CertificateDer<'static>>>()
            .map_err(|_| anyhow!("certificate type"))?;
        if got.as_slice() != &[cert] {
            bail!("identity pin mismatch");
        }
        atomic(
            &dir.join("stage_tls.json"),
            &json!({"stage":"tls","tls_ms":tls_ms}),
        )?;
        let start = Instant::now();
        timeout(Duration::from_secs(10), async {
            if role == 1 {
                let payload = hbb_common::sodiumoxide::randombytes::randombytes(64 * 1024);
                let (mut tx, mut rx) = quic.open_bi().await?;
                tx.write_all(&payload).await?;
                tx.finish()?;
                if rx.read_to_end(65 * 1024).await? != payload {
                    bail!("echo mismatch");
                }
            } else {
                let (mut tx, mut rx) = quic.accept_bi().await?;
                let data = rx.read_to_end(65 * 1024).await?;
                if data.len() != 64 * 1024 {
                    bail!("echo size");
                }
                tx.write_all(&data).await?;
                tx.finish()?;
                tx.stopped().await?;
            }
            Ok::<_, hbb_common::anyhow::Error>(())
        })
        .await??;
        let echo_ms = start.elapsed().as_millis();
        let stats = quic.stats();
        quic.close(0u32.into(), b"paired diagnostic done");
        drop(ep);
        drop(socket);
        agent.finish().await?;
        Ok(
            json!({"role":role,"direct_quic_echo":true,"ice_setup_ms":ice_ms,"tls_ms":tls_ms,"echo_64k_ms":echo_ms,"local_class":local_class,"remote_class":remote_class,
            "tx_udp_bytes":stats.udp_tx.bytes,"rx_udp_bytes":stats.udp_rx.bytes,"rtt_ms":stats.path.rtt.as_millis()}),
        )
    }
    if std::env::var("ZZDESK_QA_ISOLATED").as_deref() != Ok("1") {
        panic!("explicit isolated diagnostic required");
    }
    let dir = PathBuf::from(std::env::var("ZZDESK_ICE_WAN_DIR").unwrap());
    let role: u8 = std::env::var("ZZDESK_ICE_WAN_ROLE")
        .unwrap()
        .parse()
        .unwrap();
    assert!(matches!(role, 1 | 2));
    let start: u64 = std::env::var("ZZDESK_ICE_WAN_START_MS")
        .unwrap()
        .parse()
        .unwrap();
    assert!(
        !dir.join("ready.json").exists()
            && !dir.join("plan.json").exists()
            && !dir.join("result.json").exists()
    );
    std::fs::create_dir_all(&dir).unwrap();
    hbb_common::sodiumoxide::init().unwrap();
    let result=run(&dir,role,start).await.unwrap_or_else(|_|json!({"role":role,"direct_quic_echo":false,"status":"gather, ICE, or QUIC not confirmed"}));
    let _ = std::fs::remove_file(dir.join("ready.json"));
    let _ = std::fs::remove_file(dir.join("plan.json"));
    atomic(&dir.join("result.json"), &result).unwrap();
    println!("{}", result);
}

#[cfg(feature="zzlink-ice-quic-experimental")]
#[path="ice_quic_initial.rs"]
mod initial_quic;
#[cfg(feature="zzlink-ice-quic-experimental")]
pub(crate) use initial_quic::negotiate_initial_ice;
