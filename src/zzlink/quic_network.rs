//! Explicit network identity for experimental QUIC sockets. Android binds
//! individual sockets/DNS to the active Network, never the process. Other
//! platforms keep the current concrete-interface route selection.
use hbb_common::{
    anyhow::{anyhow, bail},
    tokio::{self, net::UdpSocket, time::Duration},
    ResultType,
};
use std::net::SocketAddr;
#[derive(Debug)]
pub(super) struct NetworkChanged;
impl std::fmt::Display for NetworkChanged {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("QUIC network epoch changed")
    }
}
impl std::error::Error for NetworkChanged {}
/// In-process scheduler comparison only. No Debug, serialization or persistence.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct NetworkEpoch(String);

// The desktop ICE stack already obtains local interfaces using the OS
// (GetAdaptersAddresses/getifaddrs), not STUN, DNS, ARP or a network probe.
// This deliberately describes candidate scope only, NOT the current route
// or NAT identity. It can advance a previously authorized retry; it must
// never close a healthy established connection or change socket binding.
#[cfg(any(target_os="windows",target_os="macos",test))]
fn local_scope_epoch(
    addresses:impl IntoIterator<Item=(String,std::net::IpAddr)>
)->Option<NetworkEpoch>{
    use sha2::{Digest,Sha256};
    let mut candidates=addresses.into_iter().filter(|(_,ip)|{
        !ip.is_unspecified()&&!ip.is_loopback()&&!ip.is_multicast()&&match ip{
            std::net::IpAddr::V4(v4)=>!v4.is_link_local()&&!v4.is_broadcast(),
            std::net::IpAddr::V6(v6)=>(v6.segments()[0]&0xffc0)!=0xfe80&&v6.to_ipv4_mapped().is_none(),
        }
    }).take(129).collect::<Vec<_>>();
    if candidates.is_empty()||candidates.len()>128{return None;}
    candidates.sort_unstable();
    candidates.dedup();
    let mut hash=Sha256::new();hash.update(b"ZZLink/local-scope/v1");
    for (name,ip) in candidates{
        if name.len()>256{return None;}
        hash.update((name.len() as u16).to_be_bytes());hash.update(name.as_bytes());
        match ip{
            std::net::IpAddr::V4(v4)=>{hash.update([4]);hash.update(v4.octets());}
            std::net::IpAddr::V6(v6)=>{hash.update([6]);hash.update(v6.octets());}
        }
    }
    Some(NetworkEpoch(format!("{:x}",hash.finalize())))
}

#[cfg(any(target_os="windows",target_os="macos"))]
pub(super) async fn desktop_scheduler_epoch()->Option<NetworkEpoch>{
    // At most one potentially blocking OS enumeration across all owners.
    // A timeout cannot accumulate detached workers; the permit moves into
    // the blocking task and is retained until the actual call returns.
    lazy_static::lazy_static!{
        static ref ENUMERATION:std::sync::Arc<tokio::sync::Semaphore> =
            std::sync::Arc::new(tokio::sync::Semaphore::new(1));
    }
    let permit=ENUMERATION.clone().acquire_owned().await.ok()?;
    tokio::task::spawn_blocking(move||{
        let _permit=permit;
        let interfaces=hbb_common::webrtc::zzlink_ice_util::ifaces::ifaces().ok()?;
        local_scope_epoch(interfaces.into_iter().filter_map(|i|i.addr.map(|a|(i.name,a.ip()))))
    }).await.ok()?
}

#[derive(Clone, Debug)]
pub(super) struct NetworkPin {
    #[cfg(target_os = "android")]
    snapshot: Option<String>,
}
impl NetworkPin {
    pub(super) async fn capture(fixture: bool) -> ResultType<Self> {
        #[cfg(target_os = "android")]
        {
            let snapshot = if fixture {
                None
            } else {
                let s = tokio::task::spawn_blocking(|| {
                    scrap::android::ffi::quic_network_request("snapshot")
                })
                .await??;
                parse_snapshot(&s)?;
                Some(s)
            };
            Ok(Self { snapshot })
        }
        #[cfg(not(target_os = "android"))]
        {
            let _ = fixture;
            Ok(Self {})
        }
    }
    #[cfg(target_os = "android")]
    fn handle(&self) -> ResultType<Option<i64>> {
        self.snapshot.as_deref().map(parse_snapshot).transpose()
    }
    pub(super) fn scheduler_epoch(&self) -> Option<NetworkEpoch> {
        #[cfg(target_os = "android")]
        return self.snapshot.clone().map(NetworkEpoch);
        #[cfg(not(target_os = "android"))]
        None
    }

    /// Resolves when the precise selected network identity changes.
    /// Desktop has no Android identity and deliberately stays pending.
    pub(super) async fn wait_changed(&self) {
        #[cfg(target_os = "android")]
        if self.snapshot.is_some() {
            loop {
                tokio::time::sleep(Duration::from_millis(500)).await;
                if !self.current().await {
                    return;
                }
            }
        }
        std::future::pending::<()>().await;
    }

    #[cfg(all(target_os = "android", feature = "zzlink-ice-quic-experimental"))]
    fn scope_token(&self) -> ResultType<String> {
        let snapshot = self
            .snapshot
            .as_ref()
            .ok_or_else(|| anyhow!("missing network epoch"))?;
        parse_snapshot(snapshot)?;
        Ok(snapshot.replace('|', ","))
    }

    #[cfg(all(target_os = "android", feature = "zzlink-ice-quic-experimental"))]
    pub(super) async fn scope_net(
        &self,
    ) -> ResultType<Option<std::sync::Arc<zzlink_scoped_ice_util::vnet::net::Net>>> {
        use std::sync::Arc;
        use zzlink_scoped_ice_util::vnet::{interface::Interface, net::Net};
        if self.snapshot.is_none() {
            return Ok(None); // Explicit isolated test fixture only.
        }
        let token = self.scope_token()?;
        let request = format!("scope-links|{token}");
        let links = tokio::task::spawn_blocking(move || {
            scrap::android::ffi::quic_network_request(&request)
        })
        .await??;
        let addresses = parse_scope_links(&links)?;
        if !self.current().await {
            return Err(NetworkChanged.into());
        }
        let mut addrs = Vec::new();
        for (addr, mask) in addresses {
            addrs.push(Interface::convert(addr, Some(mask))?);
        }
        // Do not use any other network interfaces. An empty list is permitted:
        // wildcard srflx sockets will still use the selected Android network.
        Ok(Some(Arc::new(Net::scoped(
            vec![Interface::new("zzlink-active".into(), addrs)],
            Arc::new(AndroidScopedUdp { pin: self.clone() }),
        ))))
    }

    pub(super) fn bind(&self, socket: &UdpSocket) -> ResultType<()> {
        #[cfg(target_os = "android")]
        {
            use std::os::fd::AsRawFd;
            if let Some(h) = self.handle()? {
                // This is deliberately synchronous and short while socket
                // ownership is alive. No timed-out worker can use a reused FD.
                if scrap::android::ffi::quic_network_request(&format!(
                    "bind|{h}|{}",
                    socket.as_raw_fd()
                ))? != "Y"
                {
                    bail!("selected Android network changed or bind unavailable");
                }
            }
        }
        #[cfg(not(target_os = "android"))]
        {
            let _ = socket;
        }
        Ok(())
    }
    pub(super) async fn resolve_v4(&self, name: String) -> ResultType<Vec<SocketAddr>> {
        #[cfg(target_os = "android")]
        if let Some(h) = self.handle()? {
            let (host, port) = name
                .rsplit_once(':')
                .ok_or_else(|| anyhow!("STUN address missing port"))?;
            let port: u16 = port.parse()?;
            if host.is_empty() || host.contains('|') || host.contains(':') || host.len() > 253 {
                bail!("unsupported IPv4 STUN address");
            }
            let request = format!("resolve|{h}|{host}");
            let text = tokio::task::spawn_blocking(move || {
                scrap::android::ffi::quic_network_request(&request)
            })
            .await??;
            return Ok(text
                .split(',')
                .filter_map(|ip| ip.parse::<std::net::Ipv4Addr>().ok())
                .take(4)
                .map(|ip| SocketAddr::from((ip, port)))
                .collect());
        }
        Ok(tokio::net::lookup_host(name)
            .await?
            .filter(|a| a.is_ipv4())
            .take(4)
            .collect())
    }
    pub(super) async fn current(&self) -> bool {
        #[cfg(target_os = "android")]
        if let Some(expected) = self.snapshot.as_ref() {
            let result = tokio::task::spawn_blocking(|| {
                scrap::android::ffi::quic_network_request("snapshot")
            })
            .await;
            return matches!(result,Ok(Ok(s)) if &s==expected);
        }
        true
    }
    #[cfg(target_os = "android")]
    async fn established_observation(&self,pending:&mut Option<tokio::task::JoinHandle<ResultType<String>>>) -> EpochObservation {
        let Some(expected)=self.snapshot.as_ref() else{return EpochObservation::Same;};
        let result=bounded_observation(pending,||tokio::task::spawn_blocking(||{
            scrap::android::ffi::quic_network_request("snapshot")
        })).await;
        match result{
            Some(Ok(s)) if parse_snapshot(&s).is_ok()=>if &s==expected{
                EpochObservation::Same
            }else{EpochObservation::Changed},
            _=>EpochObservation::Unavailable,
        }
    }
    pub(super) fn monitor(&self, conn: &quinn::Connection) -> Option<tokio::task::JoinHandle<()>> {
        #[cfg(target_os = "android")]
        if self.snapshot.is_some() {
            let pin = self.clone();
            let conn = conn.clone();
            return Some(tokio::spawn(async move {
                let mut tick = tokio::time::interval(Duration::from_secs(1));
                tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                let mut guard=EstablishedEpochGuard::default();
                let mut pending=None;
                loop {
                    tokio::select! {
                        _=conn.closed()=>break,
                        _=tick.tick()=>{
                            // An ephemeral JNI/LinkProperties failure is not
                            // proof of a different active network. New paths
                            // still require strict current(); only an existing
                            // socket gets one bounded grace observation.
                            let observation=pin.established_observation(&mut pending).await;
                            if guard.should_close(observation){
                                hbb_common::log::info!("ZZLink QUIC: Android network epoch changed or repeatedly unavailable; candidate closed");
                                conn.close(0u32.into(),b"network epoch changed");break;
                            }
                        }
                    }
                }
            }));
        }
        let _ = conn;
        None
    }
}
#[cfg(all(target_os = "android", feature = "zzlink-ice-quic-experimental"))]
struct AndroidScopedUdp {
    pin: NetworkPin,
}

#[cfg(all(target_os = "android", feature = "zzlink-ice-quic-experimental"))]
#[async_trait::async_trait]
impl zzlink_scoped_ice_util::vnet::net::ScopedUdpNetwork for AndroidScopedUdp {
    async fn bind_udp(
        &self,
        addr: SocketAddr,
    ) -> zzlink_scoped_ice_util::Result<
        std::sync::Arc<dyn zzlink_scoped_ice_util::Conn + Send + Sync>,
    > {
        use std::{os::fd::AsRawFd, sync::Arc};
        use zzlink_scoped_ice_util::Error;
        let token = self
            .pin
            .scope_token()
            .map_err(|_| Error::ErrClosedListener)?;
        let socket = UdpSocket::bind(addr).await?;
        let request = format!("scope-bind|{token}|{}", socket.as_raw_fd());
        // Keep the original fd owned and alive during synchronous JNI. No
        // timed-out detached worker can bind a reused descriptor.
        if !matches!(scrap::android::ffi::quic_network_request(&request), Ok(s) if s == "Y") {
            return Err(Error::ErrClosedListener);
        }
        Ok(Arc::new(socket))
    }

    async fn resolve_udp_addr(
        &self,
        use_ipv4: bool,
        address: &str,
    ) -> zzlink_scoped_ice_util::Result<SocketAddr> {
        use zzlink_scoped_ice_util::Error;
        let token = self
            .pin
            .scope_token()
            .map_err(|_| Error::ErrClosedListener)?;
        let (host, port) = address.rsplit_once(':').ok_or(Error::ErrAddrNotUdpAddr)?;
        let host = host
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .unwrap_or(host);
        let port = port.parse::<u16>()?;
        if port == 0
            || host.is_empty()
            || host.len() > 253
            || host.contains('|')
            || host.contains('%')
            || host.chars().any(char::is_whitespace)
        {
            return Err(Error::ErrAddrNotUdpAddr);
        }
        let mode = if use_ipv4 {
            "scope-resolve4"
        } else {
            "scope-resolve6"
        };
        let request = format!("{mode}|{token}|{host}");
        let text = tokio::task::spawn_blocking(move || {
            scrap::android::ffi::quic_network_request(&request)
        })
        .await
        .map_err(|_| Error::ErrClosedListener)?
        .map_err(|_| Error::ErrNotFound)?;
        text.split(',')
            .take(4)
            .filter_map(|ip| ip.parse::<std::net::IpAddr>().ok())
            .find(|ip| ip.is_ipv4() == use_ipv4 && valid_scope_ip(*ip))
            .map(|ip| SocketAddr::new(ip, port))
            .ok_or(Error::ErrNotFound)
    }
}

#[cfg(any(
    test,
    all(target_os = "android", feature = "zzlink-ice-quic-experimental")
))]
fn valid_scope_ip(ip: std::net::IpAddr) -> bool {
    use std::net::IpAddr;
    if ip.is_unspecified() || ip.is_loopback() || ip.is_multicast() {
        return false;
    }
    match ip {
        IpAddr::V4(v4) => !v4.is_link_local() && !v4.is_broadcast(),
        IpAddr::V6(v6) => (v6.segments()[0] & 0xffc0) != 0xfe80 && v6.to_ipv4_mapped().is_none(),
    }
}

#[cfg(any(
    test,
    all(target_os = "android", feature = "zzlink-ice-quic-experimental")
))]
fn parse_scope_links(text: &str) -> ResultType<Vec<(SocketAddr, SocketAddr)>> {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
    let links = text
        .strip_prefix("L|")
        .ok_or_else(|| anyhow!("active link unavailable"))?;
    let mut addrs = Vec::new();
    if links.is_empty() {
        return Ok(addrs);
    }
    for entry in links.split(',') {
        if addrs.len() >= 64 {
            bail!("too many active link addresses");
        }
        let (ip, prefix) = entry
            .split_once('/')
            .ok_or_else(|| anyhow!("invalid active link address"))?;
        let ip = ip.parse::<IpAddr>()?;
        let prefix = prefix.parse::<u32>()?;
        // Invalid/mapped IPv6 or multicast/link-local values are never used as
        // source candidates. No interface fallback.
        if !valid_scope_ip(ip) {
            bail!("invalid active link address");
        }
        let mask: IpAddr = match ip {
            IpAddr::V4(_) if prefix <= 32 => Ipv4Addr::from(if prefix == 0 {
                0
            } else {
                u32::MAX << (32 - prefix)
            })
            .into(),
            IpAddr::V6(_) if prefix <= 128 => Ipv6Addr::from(if prefix == 0 {
                0
            } else {
                u128::MAX << (128 - prefix)
            })
            .into(),
            _ => bail!("invalid active link prefix"),
        };
        let pair = (SocketAddr::new(ip, 0), SocketAddr::new(mask, 0));
        if !addrs.contains(&pair) {
            addrs.push(pair);
        }
    }
    Ok(addrs)
}

// A JNI/network properties lookup must not block Wi-Fi/5G revalidation
// forever. Reuse the same outstanding task after a timeout; never start
// another worker per lane until it completes. Existing one-observation
// grace and known-change / second-unavailable closure remain unchanged.
#[cfg(any(target_os="android",test))]
async fn bounded_observation<T>(
    pending:&mut Option<tokio::task::JoinHandle<T>>,
    start:impl FnOnce()->tokio::task::JoinHandle<T>,
)->Option<T>{
    let worker=pending.get_or_insert_with(start);
    match tokio::time::timeout(Duration::from_millis(750),worker).await{
        Ok(result)=>{*pending=None;result.ok()}
        Err(_)=>None,
    }
}

// Local-only bounded observation policy; never permits a new candidate or
// a different verified network. A valid mismatching epoch closes immediately.
#[cfg(any(target_os = "android", test))]
#[derive(Clone,Copy)]
enum EpochObservation {Same,Changed,Unavailable}
#[cfg(any(target_os = "android", test))]
#[derive(Default)]
struct EstablishedEpochGuard { unavailable: u8 }
#[cfg(any(target_os = "android", test))]
impl EstablishedEpochGuard{
    fn should_close(&mut self,observation:EpochObservation)->bool{
        match observation{
            EpochObservation::Same=>{self.unavailable=0;false}
            EpochObservation::Changed=>true,
            EpochObservation::Unavailable=>{
                self.unavailable=self.unavailable.saturating_add(1);
                self.unavailable>=2
            }
        }
    }
}

#[cfg(any(target_os = "android", test))]
fn parse_snapshot(s: &str) -> ResultType<i64> {
    let (handle, hash) = s
        .split_once('|')
        .ok_or_else(|| anyhow!("Android active network unavailable"))?;
    let h: i64 = handle.parse()?;
    if h == 0 || hash.len() != 64 || !hash.bytes().all(|c| c.is_ascii_hexdigit()) {
        bail!("invalid network epoch");
    }
    Ok(h)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test(start_paused=true)]
    async fn stalled_epoch_worker_is_bounded_and_not_duplicated(){
        let mut pending=None;
        let mut starts=0;
        let t=tokio::time::Instant::now();
        let first=bounded_observation(&mut pending,||{starts+=1;tokio::spawn(async{
            tokio::time::sleep(Duration::from_secs(5)).await;7
        })}).await;
        assert_eq!(first,None);
        assert_eq!(starts,1);
        assert!(t.elapsed()<=Duration::from_millis(760));
        let mut guard=EstablishedEpochGuard::default();
        assert!(!guard.should_close(EpochObservation::Unavailable));
        let next=bounded_observation(&mut pending,||{starts+=1;tokio::spawn(async{8})}).await;
        assert_eq!(next,None);
        assert_eq!(starts,1);
        assert!(guard.should_close(EpochObservation::Unavailable));
        // In production closing drops the monitor. No further attempt is
        // launched. Explicit abort here prevents a test worker from lingering.
        pending.take().unwrap().abort();
    }
    #[test]
    fn local_scope_epoch_filters_noise_and_is_order_independent(){
        let entries=|pairs:&[(&str,&str)]|pairs.iter().map(|(name,ip)|(name.to_string(),ip.parse().unwrap())).collect::<Vec<_>>();
        let a=local_scope_epoch(entries(&[("wifi","192.168.1.4"),("wifi","2001:4860::1")])).unwrap();
        let b=local_scope_epoch(entries(&[("wifi","2001:4860::1"),("loop","127.0.0.1"),("wifi","192.168.1.4"),("wifi","192.168.1.4"),("wifi","fe80::1")])).unwrap();
        assert!(a==b);
        assert!(a!=local_scope_epoch(entries(&[("ethernet","192.168.1.4"),("wifi","2001:4860::1")])).unwrap());
        assert!(local_scope_epoch(entries(&[("loop","127.0.0.1"),("link","fe80::1")])).is_none());
        assert!(local_scope_epoch((0..129).map(|i|(format!("iface{}",i),"192.168.1.4".parse().unwrap()))).is_none());
    }
    #[test]
    fn scoped_link_snapshot_validates_family_prefix_and_invalid_sources() {
        let links = parse_scope_links("L|192.168.1.4/24,2001:4860::1/64,192.168.1.4/24").unwrap();
        assert_eq!(links.len(), 2);
        assert_eq!(links[0].1.ip().to_string(), "255.255.255.0");
        assert_eq!(links[1].1.ip().to_string(), "ffff:ffff:ffff:ffff::");
        assert!(parse_scope_links("L|").unwrap().is_empty());
        for entry in [
            "",
            "192.168.1.4/24",
            "L|fe80::1/64",
            "L|::ffff:c0a8:104/96",
            "L|ff00::1/64",
            "L|0.0.0.0/24",
            "L|127.0.0.1/8",
            "L|192.168.1.4/33",
            "L|2001:4860::1/129",
            "L|bad/24",
        ] {
            assert!(
                parse_scope_links(entry).is_err(),
                "wrong source accepted: {entry}"
            );
        }
    }
    #[test]
    fn established_epoch_grace_tolerates_only_one_unknown_and_never_a_known_change(){
        use EpochObservation::*;
        let mut g=EstablishedEpochGuard::default();
        assert!(!g.should_close(Unavailable));
        assert!(!g.should_close(Same));
        assert!(!g.should_close(Unavailable));
        assert!(g.should_close(Unavailable));
        let mut g=EstablishedEpochGuard::default();
        assert!(g.should_close(Changed));
        let mut g=EstablishedEpochGuard::default();
        assert!(!g.should_close(Unavailable));
        assert!(g.should_close(Changed));
    }
    #[test]
    fn network_epoch_is_strict_and_not_a_process_binding() {
        let valid = format!("123|{}", "ab".repeat(32));
        assert_eq!(parse_snapshot(&valid).unwrap(), 123);
        for bad in ["", "0|abc", "42", "42|not-a-hash", "42|abc|def"] {
            assert!(parse_snapshot(bad).is_err());
        }
    }
}
