#[cfg(feature = "webrtc")]
use crate::webrtc::{self, is_webrtc_endpoint};
use crate::{
    config::{Config, NetworkType},
    tcp::FramedStream,
    udp::FramedSocket,
    websocket::{self, check_ws, is_ws_endpoint},
    ResultType, Stream,
};
use anyhow::Context;
use std::{net::SocketAddr, sync::Arc};
use tokio::net::{ToSocketAddrs, UdpSocket};
use tokio_socks::{IntoTargetAddr, TargetAddr};

#[inline]
pub fn check_port<T: std::string::ToString>(host: T, port: i32) -> String {
    let host = host.to_string();
    if let Ok(ip) = host.trim_start_matches('[').trim_end_matches(']').parse::<std::net::Ipv6Addr>() {
        return format!("[{ip}]:{port}");
    }
    if !host.contains(':') {
        return format!("{host}:{port}");
    }
    host
}

#[inline]
pub fn increase_port<T: std::string::ToString>(host: T, offset: i32) -> String {
    let host = host.to_string();
    if host.parse::<std::net::SocketAddrV6>().is_ok() {
        if host.starts_with('[') {
            let tmp: Vec<&str> = host.split("]:").collect();
            if tmp.len() == 2 {
                let port: i32 = tmp[1].parse().unwrap_or(0);
                if port > 0 {
                    return format!("{}]:{}", tmp[0], port + offset);
                }
            }
        }
    } else if host.contains(':') {
        let tmp: Vec<&str> = host.split(':').collect();
        if tmp.len() == 2 {
            let port: i32 = tmp[1].parse().unwrap_or(0);
            if port > 0 {
                return format!("{}:{}", tmp[0], port + offset);
            }
        }
    }
    host
}

pub fn split_host_port<T: std::string::ToString>(host: T) -> Option<(String, i32)> {
    let host = host.to_string();
    if host.parse::<std::net::SocketAddrV6>().is_ok() {
        if host.starts_with('[') {
            let tmp: Vec<&str> = host.split("]:").collect();
            if tmp.len() == 2 {
                let port: i32 = tmp[1].parse().unwrap_or(0);
                if port > 0 {
                    return Some((format!("{}]", tmp[0]), port));
                }
            }
        }
    } else if host.contains(':') {
        let tmp: Vec<&str> = host.split(':').collect();
        if tmp.len() == 2 {
            let port: i32 = tmp[1].parse().unwrap_or(0);
            if port > 0 {
                return Some((tmp[0].to_string(), port));
            }
        }
    }
    None
}

pub fn test_if_valid_server(host: &str, test_with_proxy: bool) -> String {
    let host = check_port(host, 0);
    use std::net::ToSocketAddrs;

    if test_with_proxy && NetworkType::ProxySocks == Config::get_network_type() {
        test_if_valid_server_for_proxy_(&host)
    } else {
        match host.to_socket_addrs() {
            Err(err) => err.to_string(),
            Ok(_) => "".to_owned(),
        }
    }
}

#[inline]
pub fn test_if_valid_server_for_proxy_(host: &str) -> String {
    // `&host.into_target_addr()` is defined in `tokio-socs`, but is a common pattern for testing,
    // it can be used for both `socks` and `http` proxy.
    match &host.into_target_addr() {
        Err(err) => err.to_string(),
        Ok(_) => "".to_owned(),
    }
}

pub trait IsResolvedSocketAddr {
    fn resolve(&self) -> Option<&SocketAddr>;
}

impl IsResolvedSocketAddr for SocketAddr {
    fn resolve(&self) -> Option<&SocketAddr> {
        Some(self)
    }
}

impl IsResolvedSocketAddr for String {
    fn resolve(&self) -> Option<&SocketAddr> {
        None
    }
}

impl IsResolvedSocketAddr for &str {
    fn resolve(&self) -> Option<&SocketAddr> {
        None
    }
}

// This function checks if the target is a websocket endpoint and connects accordingly.
#[inline]
pub async fn connect_tcp<
    't,
    T: IntoTargetAddr<'t> + ToSocketAddrs + IsResolvedSocketAddr + std::fmt::Display,
>(
    target: T,
    ms_timeout: u64,
) -> ResultType<crate::Stream> {
    #[cfg(feature = "webrtc")]
    if is_webrtc_endpoint(&target.to_string()) {
        return Ok(Stream::WebRTC(
            webrtc::WebRTCStream::new(&target.to_string(), false, ms_timeout).await?,
        ));
    }
    let original = target.to_string();
    // Explicit WS endpoints are handled by the strict connector, never
    // auto-converted to a different unverified transport.
    if crate::config::use_ws() && crate::is_ip_str(&original) {
        anyhow::bail!("Secure WebSocket requires a configured WSS relay endpoint");
    }
    let target_str = check_ws(&original);
    if is_ws_endpoint(&target_str) {
        return Ok(Stream::WebSocket(
            websocket::WsFramedStream::new(target_str, None, ms_timeout).await?,
        ));
    }
    connect_tcp_local(target, None, ms_timeout).await
}

/// Bare configured addresses keep native P2P eligible. A requested WebSocket
/// alternative is restricted to the actual configured literal server and its
/// known ID/relay service ports. Never derive URLs from arbitrary peer addresses.
const AUTO_WSS_TIMEOUT_MS: u64 = 1_500;

fn literal_endpoint(endpoint: &str, default_port: i32) -> Option<(std::net::IpAddr, i32)> {
    let (host, port) = split_host_port(endpoint)
        .unwrap_or_else(|| (endpoint.to_owned(), default_port));
    Some((host.trim_start_matches('[').trim_end_matches(']').parse().ok()?, port))
}

pub fn auto_ip_wss_url(
    requested: bool,
    configured: &str,
    configured_relay: &str,
    target: &str,
    relay: bool,
    https_port: u16,
) -> Option<String> {
    use crate::config::{RELAY_PORT, RENDEZVOUS_PORT};
    if !requested || https_port == 0 { return None; }
    let (id_ip, id_port) = literal_endpoint(configured, RENDEZVOUS_PORT)?;
    let (target_ip, target_port) = literal_endpoint(target, if relay {RELAY_PORT} else {RENDEZVOUS_PORT})?;
    let allowed = if relay {
        let configured_relay = literal_endpoint(configured_relay, RELAY_PORT);
        configured_relay.map_or(target_ip == id_ip && (target_port == id_port + 1 || target_port == RELAY_PORT),
            |(ip, port)| target_ip == ip && target_port == port)
    } else {
        target_ip == id_ip && (target_port == id_port || target_port == id_port - 1)
    };
    if !allowed { return None; }
    let path = if relay { "/ws/relay" } else { "/ws/id" };
    let addr = std::net::SocketAddr::new(target_ip, https_port);
    Some(format!("wss://{addr}{path}"))
}

/// DNS override alternative is restricted to the exact selected default name.
fn auto_default_dns_wss_url(
    requested: bool,
    configured: &str,
    configured_relay: &str,
    target: &str,
    relay: bool,
    https_port: u16,
) -> Option<String> {
    use crate::config::{RELAY_PORT, RENDEZVOUS_PORT};
    if !requested || https_port == 0 || (relay && !configured_relay.is_empty()) {
        return None;
    }
    let (host, id_port) = split_host_port(configured)?;
    let (target_host, target_port) = split_host_port(target)?;
    let canonical = crate::config::normalize_default_server_host(&host).ok()?;
    if !matches!(url::Host::parse(&canonical), Ok(url::Host::Domain(_)))
        || crate::config::normalize_default_server_host(&target_host).ok()? != canonical {
        return None;
    }
    let allowed = if relay {
        target_port == id_port + 1 || target_port == RELAY_PORT
    } else {
        target_port == id_port || target_port == id_port - 1
    };
    if !allowed { return None; }
    let path = if relay { "/ws/relay" } else { "/ws/id" };
    Some(format!("wss://{host}:{https_port}{path}"))
}

pub fn requested_auto_ip_wss(target: &str, relay: bool) -> Option<String> {
    let port = Config::get_option(crate::config::keys::OPTION_WEBSOCKET_PORT)
        .parse::<u16>().ok().filter(|p| *p > 0).unwrap_or(443);
    let requested = crate::config::websocket_requested();
    let configured = Config::get_rendezvous_server();
    let configured_relay = Config::get_option(crate::config::keys::OPTION_RELAY_SERVER);
    auto_ip_wss_url(requested, &configured, &configured_relay, target, relay, port)
        .or_else(|| {
            if Config::is_using_default_server_override() {
                auto_default_dns_wss_url(requested, &configured, &configured_relay, target, relay, port)
            } else {
                None
            }
        })
}

/// An automatic route is opportunistic, but its TLS+WS handshake is strict.
/// Bound both TLS backend attempts together; never send credentials over a
/// failed or untrusted WSS connection. Callers preserve original native routes.
pub async fn try_auto_ip_wss(target: &str, relay: bool, ms_timeout: u64) -> Option<Stream> {
    let url = requested_auto_ip_wss(target, relay)?;
    let budget = ms_timeout.min(AUTO_WSS_TIMEOUT_MS);
    match crate::timeout(budget, websocket::WsFramedStream::new(&url, None, budget)).await {
        Ok(Ok(ws)) => {
            log::info!("Verified automatic WebSocket route: {url}");
            Some(Stream::WebSocket(ws))
        }
        _ => {
            log::debug!("Automatic WebSocket unavailable; retaining native route: {url}");
            None
        }
    }
}

/// Control traffic stays native while this route works, so UDP/TCP punching
/// retains real peer addresses. Only the ordinary control owner may use this
/// alternate WSS connection after a native connection failure.
pub async fn connect_rendezvous_with_auto_ws(target: &str, ms_timeout: u64) -> ResultType<Stream> {
    let native = connect_tcp(target, ms_timeout).await;
    if native.is_err() {
        if let Some(ws) = try_auto_ip_wss(target, false, ms_timeout).await { return Ok(ws); }
    }
    native
}

/// Once a relay is actually needed, honor the WebSocket preference on the
/// same configured literal server. Failed opportunistic WSS never changes
/// the native endpoint or explicit WSS TLS policy.
pub async fn connect_relay_with_auto_ws(target: &str, native_target: String, ms_timeout: u64) -> ResultType<Stream> {
    if let Some(ws) = try_auto_ip_wss(target, true, ms_timeout).await { return Ok(ws); }
    connect_tcp(native_target, ms_timeout).await
}

#[cfg(test)]
mod auto_wss_tests {
    use super::*;
    #[test]
    fn auto_default_dns_wss_scope_and_ipv6_ports() {
        let route = |requested, target, relay| auto_default_dns_wss_url(requested, "remote.example:31116", "", target, relay, 443);
        assert_eq!(route(true, "REMOTE.example:31116", false).as_deref(), Some("wss://remote.example:443/ws/id"));
        assert_eq!(route(true, "remote.example:31115", false).as_deref(), Some("wss://remote.example:443/ws/id"));
        assert_eq!(route(true, "remote.example:31117", true).as_deref(), Some("wss://remote.example:443/ws/relay"));
        assert!(route(false, "remote.example:31117", true).is_none());
        assert!(route(true, "remote.example.evil.test:31117", true).is_none());
        assert!(route(true, "192.0.2.1:31117", true).is_none());
        assert!(route(true, "remote.example:31118", true).is_none());
        assert!(route(true, "wss://remote.example/ws/id", false).is_none());
        assert!(auto_default_dns_wss_url(true, "remote.example:31116", "custom.example:31117", "remote.example:31117", true, 443).is_none());
        assert_eq!(check_port("[2001:db8::]", 31116), "[2001:db8::]:31116");
        assert_eq!(check_port("2001:db8::", 31116), "[2001:db8::]:31116");
        assert_eq!(increase_port("[2001:db8::]:31116", 1), "[2001:db8::]:31117");
        assert_eq!(split_host_port("[2001:db8::]:31116"), Some(("[2001:db8::]".to_owned(), 31116)));
    }

    #[test]
    fn auto_ip_wss_scope_and_policy() {
        let route = |requested, target, relay| auto_ip_wss_url(requested, "192.0.2.10:31116", "", target, relay, 443);
        assert_eq!(route(true, "192.0.2.10:31116", false).as_deref(), Some("wss://192.0.2.10:443/ws/id"));
        assert_eq!(route(true, "192.0.2.10:31117", true).as_deref(), Some("wss://192.0.2.10:443/ws/relay"));
        assert!(route(false, "192.0.2.10:31117", true).is_none());
        assert!(route(true, "192.0.2.11:31117", true).is_none());
        assert!(route(true, "192.0.2.10:31118", true).is_none());
        assert!(route(true, "wss://192.0.2.10/ws/id", false).is_none());
        assert!(auto_ip_wss_url(true, "example.test", "", "192.0.2.10:31117", true, 443).is_none());
        assert_eq!(auto_ip_wss_url(true, "[2001:db8::1]:31116", "", "[2001:db8::1]:31117", true, 443).as_deref(), Some("wss://[2001:db8::1]:443/ws/relay"));
        assert!(auto_ip_wss_url(true, "192.0.2.10:31116", "192.0.2.12:31117", "192.0.2.10:31117", true, 443).is_none());
    }
}

// This function connects directly to the target without checking for websocket endpoints.
pub async fn connect_tcp_local<
    't,
    T: IntoTargetAddr<'t> + ToSocketAddrs + IsResolvedSocketAddr + std::fmt::Display,
>(
    target: T,
    local: Option<SocketAddr>,
    ms_timeout: u64,
) -> ResultType<Stream> {
    if let Some(conf) = Config::get_socks() {
        return Ok(Stream::Tcp(
            FramedStream::connect(target, local, &conf, ms_timeout).await?,
        ));
    }

    if let Some(target_addr) = target.resolve() {
        if let Some(local_addr) = local {
            if local_addr.is_ipv6() && target_addr.is_ipv4() {
                let resolved_target = query_nip_io(target_addr).await?;
                return Ok(Stream::Tcp(
                    FramedStream::new(resolved_target, Some(local_addr), ms_timeout).await?,
                ));
            }
        }
    }

    Ok(Stream::Tcp(
        FramedStream::new(target, local, ms_timeout).await?,
    ))
}

#[inline]
pub fn is_ipv4(target: &TargetAddr<'_>) -> bool {
    match target {
        TargetAddr::Ip(addr) => addr.is_ipv4(),
        _ => true,
    }
}

#[inline]
pub async fn query_nip_io(addr: &SocketAddr) -> ResultType<SocketAddr> {
    tokio::net::lookup_host(format!("{}.nip.io:{}", addr.ip(), addr.port()))
        .await?
        .find(|x| x.is_ipv6())
        .context("Failed to get ipv6 from nip.io")
}

#[inline]
pub fn ipv4_to_ipv6(addr: String, ipv4: bool) -> String {
    if !ipv4 && crate::is_ipv4_str(&addr) {
        if let Some(ip) = addr.split(':').next() {
            return addr.replace(ip, &format!("{ip}.nip.io"));
        }
    }
    addr
}

/// The resolver's preferred address for `target`: first in getaddrinfo's RFC 6724 order, so NAT64's
/// synthesized IPv6 leads on a v6-only host. Preferred, not proven reachable: what `test_target`
/// falls back to, and what the controller's NAT test takes as is to spare itself the proof.
async fn resolve_target(target: &str) -> ResultType<SocketAddr> {
    tokio::net::lookup_host(target)
        .await?
        .next()
        .context(format!("Failed to look up host for {target}"))
}

/// The address of `target` a TCP connection reaches, the resolver's candidates tried in order until
/// one answers: an AAAA the server refuses is passed over for its A record, which the order alone
/// would not do. For the rendezvous registration and the punch reply, which live on what it picks.
async fn test_target(target: &str) -> ResultType<SocketAddr> {
    if let Ok(Ok(s)) = super::timeout(1000, tokio::net::TcpStream::connect(target)).await {
        if let Ok(addr) = s.peer_addr() {
            return Ok(addr);
        }
    }
    resolve_target(target).await
}

#[inline]
pub async fn new_direct_udp_for(target: &str) -> ResultType<(Arc<UdpSocket>, SocketAddr)> {
    let peer_addr = test_target(target).await?;
    let local_addr = Config::get_any_listen_addr(peer_addr.is_ipv4());
    let socket = UdpSocket::bind(local_addr).await?;
    Ok((Arc::new(socket), peer_addr))
}

/// `new_direct_udp_for` on the resolver's preferred address, with no handshake to prove it and a
/// second at most for the lookup: for the controller's NAT test, once per connection, where the
/// proof cost a round trip right before the connection it then opens to the same host.
#[inline]
pub async fn new_direct_udp_for_unverified(
    target: &str,
) -> ResultType<(Arc<UdpSocket>, SocketAddr)> {
    let peer_addr = super::timeout(1000, resolve_target(target)).await??;
    let local_addr = Config::get_any_listen_addr(peer_addr.is_ipv4());
    let socket = UdpSocket::bind(local_addr).await?;
    Ok((Arc::new(socket), peer_addr))
}

#[inline]
pub async fn new_udp_for(
    target: &str,
    ms_timeout: u64,
) -> ResultType<(FramedSocket, TargetAddr<'static>)> {
    let (ipv4, target) = if NetworkType::Direct == Config::get_network_type() {
        let addr = test_target(target).await?;
        (addr.is_ipv4(), addr.into_target_addr()?)
    } else {
        (true, target.into_target_addr()?)
    };
    Ok((
        new_udp(Config::get_any_listen_addr(ipv4), ms_timeout).await?,
        target.to_owned(),
    ))
}

async fn new_udp<T: ToSocketAddrs>(local: T, ms_timeout: u64) -> ResultType<FramedSocket> {
    match Config::get_socks() {
        None => Ok(FramedSocket::new(local).await?),
        Some(conf) => {
            let socket = FramedSocket::new_proxy(
                conf.proxy.as_str(),
                local,
                conf.username.as_str(),
                conf.password.as_str(),
                ms_timeout,
            )
            .await?;
            Ok(socket)
        }
    }
}

pub async fn rebind_udp_for(
    target: &str,
) -> ResultType<Option<(FramedSocket, TargetAddr<'static>)>> {
    if Config::get_network_type() != NetworkType::Direct {
        return Ok(None);
    }
    let addr = test_target(target).await?;
    let v4 = addr.is_ipv4();
    Ok(Some((
        FramedSocket::new(Config::get_any_listen_addr(v4)).await?,
        addr.into_target_addr()?.to_owned(),
    )))
}

#[cfg(test)]
mod tests {
    use std::net::ToSocketAddrs;

    use super::*;

    #[test]
    fn test_nat64() {
        test_nat64_async();
    }

    #[tokio::main(flavor = "current_thread")]
    async fn test_nat64_async() {
        assert_eq!(ipv4_to_ipv6("1.1.1.1".to_owned(), true), "1.1.1.1");
        assert_eq!(ipv4_to_ipv6("1.1.1.1".to_owned(), false), "1.1.1.1.nip.io");
        assert_eq!(
            ipv4_to_ipv6("1.1.1.1:8080".to_owned(), false),
            "1.1.1.1.nip.io:8080"
        );
        assert_eq!(
            ipv4_to_ipv6("zzdesk.com".to_owned(), false),
            "zzdesk.com"
        );
        if ("zzdesk.com:80")
            .to_socket_addrs()
            .unwrap()
            .next()
            .unwrap()
            .is_ipv6()
        {
            assert!(query_nip_io(&"1.1.1.1:80".parse().unwrap())
                .await
                .unwrap()
                .is_ipv6());
            return;
        }
        assert!(query_nip_io(&"1.1.1.1:80".parse().unwrap()).await.is_err());
    }

    #[test]
    fn test_test_if_valid_server() {
        assert!(!test_if_valid_server("a", false).is_empty());
        // on Linux, "1" is resolved to "0.0.0.1"
        assert!(test_if_valid_server("1.1.1.1", false).is_empty());
        assert!(test_if_valid_server("1.1.1.1:1", false).is_empty());
        assert!(test_if_valid_server("microsoft.com", false).is_empty());
        assert!(test_if_valid_server("microsoft.com:1", false).is_empty());

        // with proxy
        // `:0` indicates `let host = check_port(host, 0);` is called.
        assert!(test_if_valid_server_for_proxy_("a:0").is_empty());
        assert!(test_if_valid_server_for_proxy_("1.1.1.1:0").is_empty());
        assert!(test_if_valid_server_for_proxy_("1.1.1.1:1").is_empty());
        assert!(test_if_valid_server_for_proxy_("abc.com:0").is_empty());
        assert!(test_if_valid_server_for_proxy_("abcd.com:1").is_empty());
    }

    #[test]
    fn test_check_port() {
        assert_eq!(check_port("[1:2]:12", 32), "[1:2]:12");
        assert_eq!(check_port("1:2", 32), "[1:2]:32");
        assert_eq!(check_port("z1:2", 32), "z1:2");
        assert_eq!(check_port("1.1.1.1", 32), "1.1.1.1:32");
        assert_eq!(check_port("1.1.1.1:32", 32), "1.1.1.1:32");
        assert_eq!(check_port("test.com:32", 0), "test.com:32");
        assert_eq!(increase_port("[1:2]:12", 1), "[1:2]:13");
        assert_eq!(increase_port("1.2.2.4:12", 1), "1.2.2.4:13");
        assert_eq!(increase_port("1.2.2.4", 1), "1.2.2.4");
        assert_eq!(increase_port("test.com", 1), "test.com");
        assert_eq!(increase_port("test.com:13", 4), "test.com:17");
        assert_eq!(increase_port("1:13", 4), "1:13");
        assert_eq!(increase_port("22:1:13", 4), "22:1:13");
        assert_eq!(increase_port("z1:2", 1), "z1:3");
    }
}
