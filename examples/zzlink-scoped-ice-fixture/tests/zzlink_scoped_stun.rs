//! Real UDP STUN fixture, loopback only.
use async_trait::async_trait;
use std::{net::{IpAddr, Ipv4Addr, SocketAddr}, sync::{Arc, atomic::{AtomicBool, AtomicUsize, Ordering}}};
use tokio::{net::UdpSocket, sync::oneshot, time::{timeout, Duration}};
use webrtc_ice::{agent::{Agent, agent_config::AgentConfig}, candidate::CandidateType, mdns::MulticastDnsMode, network_type::NetworkType, url::Url};
use webrtc_util::{Conn, Error, Result, vnet::{net::{Net, ScopedUdpNetwork}, interface::Interface}};
struct Scoped { server: SocketAddr, bound: Arc<AtomicUsize>, resolves: AtomicUsize, alive: AtomicBool }
#[async_trait]
impl ScopedUdpNetwork for Scoped {
    async fn bind_udp(&self, addr: SocketAddr) -> Result<Arc<dyn Conn + Send + Sync>> {
        if !self.alive.load(Ordering::Acquire) { return Err(Error::ErrClosedListener); }
        let local = if addr.ip().is_unspecified() { SocketAddr::from((Ipv4Addr::LOCALHOST, addr.port())) } else { addr };
        let socket = UdpSocket::bind(local).await?;
        self.bound.fetch_add(1, Ordering::Release);
        Ok(Arc::new(socket))
    }
    async fn resolve_udp_addr(&self, v4: bool, addr: &str) -> Result<SocketAddr> {
        self.resolves.fetch_add(1, Ordering::Relaxed);
        if !v4 || !self.alive.load(Ordering::Acquire) || addr != format!("only-scoped.invalid:{}", self.server.port()) {
            return Err(Error::ErrNotFound);
        }
        Ok(self.server)
    }
}
#[tokio::test]
async fn real_ice_stun_uses_scoped_socket_and_dns_before_first_packet() {
    let stun = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let endpoint = stun.local_addr().unwrap();
    let bound = Arc::new(AtomicUsize::new(0));
    let server_bound = bound.clone();
    let responder = tokio::spawn(async move {
        let mut buf = [0u8; 512];
        let (n, peer) = timeout(Duration::from_secs(3),stun.recv_from(&mut buf)).await.unwrap().unwrap();
        assert!(n >= 20 && buf[..2] == [0,1]);
        assert!(server_bound.load(Ordering::Acquire) > 0, "STUN sent before socket binding");
        let mut resp = vec![1,1,0,12,0x21,0x12,0xa4,0x42];
        resp.extend_from_slice(&buf[8..20]);
        resp.extend_from_slice(&[0,0x20,0,8,0,1]);
        resp.extend_from_slice(&(peer.port() ^ 0x2112).to_be_bytes());
        if let IpAddr::V4(ip) = peer.ip() {
            resp.extend_from_slice(&(u32::from(ip) ^ 0x2112a442).to_be_bytes());
        } else { panic!("wrong source family"); }
        stun.send_to(&resp,peer).await.unwrap();
        peer
    });
    let provider = Arc::new(Scoped { server:endpoint,bound,resolves:AtomicUsize::new(0),alive:AtomicBool::new(true) });
    let iface = Interface::new("fixture-only".into(), vec![Interface::convert("127.0.0.1:0".parse().unwrap(),None).unwrap()]);
    let net = Arc::new(Net::scoped(vec![iface],provider.clone()));
    let agent = Agent::new(AgentConfig {
        urls: vec![Url::parse_url(&format!("stun:only-scoped.invalid:{}", endpoint.port())).unwrap()],
        network_types: vec![NetworkType::Udp4],
        candidate_types: vec![CandidateType::ServerReflexive],
        multicast_dns_mode: MulticastDnsMode::Disabled,
        net: Some(net.clone()),
        include_loopback: true,
        ..Default::default()
    }).await.unwrap();
    let (tx,rx) = oneshot::channel();
    let mut tx=Some(tx);
    agent.on_candidate(Box::new(move |candidate| {
        if candidate.is_none() {
            if let Some(tx)=tx.take() { let _=tx.send(()); }
        }
        Box::pin(async {})
    }));
    agent.gather_candidates().unwrap();
    timeout(Duration::from_secs(4),rx).await.unwrap().unwrap();
    let peer=responder.await.unwrap();
    let candidates=agent.get_local_candidates().await.unwrap();
    assert!(candidates.iter().any(|c| c.candidate_type()==CandidateType::ServerReflexive && c.address()=="127.0.0.1" && c.port()==peer.port()));
    assert_eq!(provider.resolves.load(Ordering::Relaxed),1);
    provider.alive.store(false,Ordering::Release);
    assert!(net.bind("0.0.0.0:0".parse().unwrap()).await.is_err());
    timeout(Duration::from_secs(2),agent.close()).await.unwrap().unwrap();
}
