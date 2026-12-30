//! A real-socket proof for the opt-in per-agent operations. All endpoints are
//! loopback. No default-network replacement, external traffic, or DNS.
use async_trait::async_trait;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, atomic::Ordering};
use tokio::net::UdpSocket;
use webrtc_util::{Error, Result, Conn};
use webrtc_util::vnet::{net::{Net, ScopedUdpNetwork}, interface::Interface};
use std::sync::atomic::{AtomicBool, AtomicUsize};
use tokio::time::{timeout, Duration};

struct Provider {
    alive: AtomicBool,
    binds: AtomicUsize,
    resolves: AtomicUsize,
    wrong_family: bool,
    endpoint: SocketAddr,
}

impl Provider {
    fn new(endpoint: SocketAddr) -> Self {
        Self {
            alive: AtomicBool::new(true),
            binds: AtomicUsize::new(0),
            resolves: AtomicUsize::new(0),
            wrong_family: false,
            endpoint,
        }
    }
}

#[async_trait]
impl ScopedUdpNetwork for Provider {
    async fn bind_udp(&self, addr: SocketAddr) -> Result<Arc<dyn Conn + Send + Sync>> {
        self.binds.fetch_add(1, Ordering::SeqCst);
        if !self.alive.load(Ordering::SeqCst) {
            return Err(Error::ErrClosedListener);
        }
        Ok(Arc::new(UdpSocket::bind(addr).await?))
    }

    async fn resolve_udp_addr(&self, use_ipv4: bool, address: &str) -> Result<SocketAddr> {
        self.resolves.fetch_add(1, Ordering::SeqCst);
        if !self.alive.load(Ordering::SeqCst) {
            return Err(Error::ErrNotFound);
        }
        // This fixture recognizes only an invented non-resolvable hostname.
        // A mistaken default DNS lookup cannot satisfy this test.
        let (host, port) = address.rsplit_once(':').ok_or(Error::ErrAddrNotUdpAddr)?;
        if host != "only-scoped.invalid" {
            return Err(Error::ErrNotFound);
        }
        let port = port.parse::<u16>()?;
        let ip = if self.wrong_family && use_ipv4 {
            Ipv6Addr::LOCALHOST.into()
        } else {
            self.endpoint.ip()
        };
        Ok(SocketAddr::new(ip, port))
    }
}

fn iface(ip: IpAddr) -> Interface {
    Interface::new(
        "scope-fixture".into(),
        vec![Interface::convert(SocketAddr::new(ip, 0), None).unwrap()],
    )
}

#[tokio::test]
async fn scoped_net_real_udp_dial_bind_and_dns_isolated() -> Result<()> {
    let server = UdpSocket::bind("127.0.0.1:0").await?;
    let addr = server.local_addr()?;
    let a = Arc::new(Provider::new(addr));
    let b = Arc::new(Provider::new(addr));
    let net_a = Net::scoped(vec![iface(addr.ip())], a.clone());
    let net_b = Net::scoped(vec![iface(addr.ip())], b.clone());
    assert!(!net_a.is_virtual());
    assert!(net_a.get_nic().is_err());
    assert_eq!(net_a.get_interface("scope-fixture").await.unwrap().name(), "scope-fixture");
    assert_eq!(net_a.get_interfaces().await.len(), 1);
    let remote = format!("only-scoped.invalid:{}", addr.port());
    let client = net_a.dail(true, &remote).await?;
    let sent = b"scoped udp only";
    client.send(sent).await?;
    let mut buf = [0u8; 32];
    let (n, from) = timeout(Duration::from_secs(2), server.recv_from(&mut buf))
        .await.map_err(|_| Error::ErrTimeout)??;
    assert_eq!(&buf[..n], sent);
    assert_eq!(from.port(), client.local_addr()?.port());
    server.send_to(b"echo", from).await?;
    let n = timeout(Duration::from_secs(2), client.recv(&mut buf))
        .await.map_err(|_| Error::ErrTimeout)??;
    assert_eq!(&buf[..n], b"echo");
    assert_eq!(a.binds.load(Ordering::SeqCst), 1);
    assert_eq!(a.resolves.load(Ordering::SeqCst), 1);
    assert_eq!(b.binds.load(Ordering::SeqCst), 0);
    assert_eq!(b.resolves.load(Ordering::SeqCst), 0);

    // One dead network epoch cannot use default or the other scoped provider.
    a.alive.store(false, Ordering::SeqCst);
    assert!(net_a.dail(true, &remote).await.is_err());
    assert!(net_a.bind("127.0.0.1:0".parse().unwrap()).await.is_err());
    assert!(net_b.dail(true, &remote).await.is_ok());

    // Native legacy branches have not been redirected to the provider.
    let default = Net::new(None);
    assert!(default.bind("127.0.0.1:0".parse().unwrap()).await.is_ok());
    assert!(default.resolve_addr(true, "127.0.0.1:1234").await.is_ok());
    assert_eq!(b.binds.load(Ordering::SeqCst), 1);
    assert_eq!(b.resolves.load(Ordering::SeqCst), 1);
    Ok(())
}

#[tokio::test]
async fn scoped_net_rejects_invalid_interface_and_dns_family() -> Result<()> {
    let mut provider = Provider::new("127.0.0.1:0".parse().unwrap());
    provider.wrong_family = true;
    let a = Arc::new(provider);
    let net = Net::scoped(vec![iface(Ipv4Addr::LOCALHOST.into())], a.clone());
    // Even before bind provider is called, reject an explicit source IP that
    // was not supplied by the selected network.
    assert_eq!(
        net.bind("127.0.0.2:0".parse().unwrap()).await.err(),
        Some(Error::ErrCantAssignRequestedAddr)
    );
    assert_eq!(a.binds.load(Ordering::SeqCst), 0);
    assert!(net.resolve_addr(true, "only-scoped.invalid:1234").await.is_err());
    assert_eq!(a.resolves.load(Ordering::SeqCst), 1);
    Ok(())
}

#[tokio::test]
async fn scoped_net_real_ipv6_isolated_dns_and_bind() -> Result<()> {
    let server = UdpSocket::bind("[::1]:0").await?;
    let address = server.local_addr()?;
    let provider = Arc::new(Provider::new(address));
    let net = Net::scoped(vec![iface(address.ip())], provider.clone());
    let client = net.dail(false, &format!("only-scoped.invalid:{}", address.port())).await?;
    assert!(client.local_addr()?.is_ipv6());
    client.send(b"v6").await?;
    let mut buf = [0u8; 8];
    let (n,from) = timeout(Duration::from_secs(2), server.recv_from(&mut buf))
        .await.map_err(|_| Error::ErrTimeout)??;
    assert_eq!(&buf[..n], b"v6");
    assert!(from.is_ipv6());
    assert_eq!(provider.binds.load(Ordering::SeqCst), 1);
    assert_eq!(provider.resolves.load(Ordering::SeqCst), 1);
    Ok(())
}
