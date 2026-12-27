use futures::{SinkExt, StreamExt};
use hbb_common::{
    config::{keys, Socks5Server, APP_NAME, OVERWRITE_SETTINGS},
    socket_client,
    tcp::DynTcpStream,
    tls::{upsert_tls_cache, TlsType},
    websocket::WsFramedStream,
    Stream,
};
use rustls_pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rcgen::{BasicConstraints, CertificateParams, ExtendedKeyUsagePurpose, IsCa, KeyPair, KeyUsagePurpose};
use std::sync::OnceLock;
use std::{sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    time::timeout,
};
use tokio_rustls::{rustls, TlsAcceptor};
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};

const TIMEOUT: u64 = 5_000;
const PAYLOAD: &[u8] = b"ZZDesk websocket proxy test";

struct TestIdentity {
    ca_pem: String,
    leaf_cert: CertificateDer<'static>,
    leaf_key: Vec<u8>,
}

fn test_identity() -> &'static TestIdentity {
    static ID: OnceLock<TestIdentity> = OnceLock::new();
    ID.get_or_init(|| {
        // A trust anchor is not a TLS leaf. Generate distinct ephemeral CA and leaf.
        let mut ca_params = CertificateParams::new(Vec::<String>::new()).unwrap();
        ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        ca_params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        let ca_key = KeyPair::generate().unwrap();
        let ca = ca_params.self_signed(&ca_key).unwrap();
        let mut leaf_params = CertificateParams::new(vec![
            "websocket-target.invalid".to_owned(), "localhost".to_owned(),
            "127.0.0.1".to_owned(), "::1".to_owned(),
        ]).unwrap();
        leaf_params.is_ca = IsCa::ExplicitNoCa;
        leaf_params.use_authority_key_identifier_extension = true;
        leaf_params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        leaf_params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        let leaf_key = KeyPair::generate().unwrap();
        let leaf = leaf_params.signed_by(&leaf_key, &ca, &ca_key).unwrap();
        TestIdentity {
            ca_pem: ca.pem(),
            leaf_cert: leaf.der().clone(),
            leaf_key: leaf_key.serialize_der(),
        }
    })
}

fn tls_acceptor() -> TlsAcceptor {
    let identity = test_identity();
    let cert = identity.leaf_cert.clone();
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(identity.leaf_key.clone()));
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(vec![cert], key)
    .unwrap();
    TlsAcceptor::from(Arc::new(config))
}

async fn read_headers(stream: &mut DynTcpStream) -> String {
    let mut headers = Vec::new();
    while !headers.ends_with(b"\r\n\r\n") {
        assert!(headers.len() < 4096);
        headers.push(stream.read_u8().await.unwrap());
    }
    String::from_utf8(headers).unwrap()
}

async fn echo(stream: DynTcpStream, path: &str, host: &str) {
    let mut ws =
        tokio_tungstenite::accept_hdr_async(stream, |request: &Request, response: Response| {
            assert_eq!(request.uri().to_string(), path);
            assert_eq!(request.headers()["host"], host);
            assert!(!request.headers().contains_key("proxy-authorization"));
            Ok(response)
        })
        .await
        .unwrap();
    let message = ws.next().await.unwrap().unwrap();
    assert!(message.is_binary());
    assert_eq!(message.into_data().as_ref(), PAYLOAD);
    ws.send(PAYLOAD.to_vec().into()).await.unwrap();
    ws.close(None).await.unwrap();
}

async fn exchange(mut stream: Stream) {
    stream.send_bytes(PAYLOAD.to_vec().into()).await.unwrap();
    let reply = stream.next_timeout(TIMEOUT).await.unwrap().unwrap();
    assert_eq!(reply.as_ref(), PAYLOAD);
    if matches!(&stream, Stream::WebSocket(_)) {
        assert!(timeout(Duration::from_millis(TIMEOUT), stream.next())
            .await
            .unwrap()
            .is_none());
    }
}

fn option(key: &str, value: &str) {
    OVERWRITE_SETTINGS
        .write()
        .unwrap()
        .insert(key.into(), value.into());
}

async fn proxy_round_trip(
    scheme: &str,
    url: &str,
    tls_type: TlsType,
    auth: bool,
    configured: bool,
) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy = Socks5Server {
        proxy: format!("{scheme}://{}", listener.local_addr().unwrap()),
        username: if auth { "user".into() } else { String::new() },
        password: if auth { "pass".into() } else { String::new() },
    };
    upsert_tls_cache(&proxy.proxy, TlsType::Rustls, true);
    upsert_tls_cache(url, tls_type, true);
    let target = url::Url::parse(url).unwrap();
    let host = target.host_str().unwrap().to_owned();
    let domain = target.domain().map(str::to_owned);
    let port = target.port_or_known_default().unwrap();
    let authority = match target.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.clone(),
    };
    let path = format!(
        "{}{}",
        target.path(),
        target.query().map(|q| format!("?{q}")).unwrap_or_default()
    );
    let wss = target.scheme() == "wss";
    let scheme = scheme.to_owned();
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut stream = DynTcpStream(Box::new(stream));
        if scheme == "https" {
            stream = DynTcpStream(Box::new(tls_acceptor().accept(stream).await.unwrap()));
        }
        if scheme == "socks5" {
            let mut greeting = [0; 3];
            stream.read_exact(&mut greeting).await.unwrap();
            assert_eq!(greeting, [5, 1, 0]);
            stream.write_all(&[5, 0]).await.unwrap();
            let mut request = [0; 5];
            stream.read_exact(&mut request).await.unwrap();
            assert_eq!(&request[..4], &[5, 1, 0, 3]);
            let mut name = vec![0; request[4] as usize];
            stream.read_exact(&mut name).await.unwrap();
            assert_eq!(name, host.as_bytes());
            assert_eq!(stream.read_u16().await.unwrap(), port);
            stream
                .write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 0])
                .await
                .unwrap();
        } else {
            let headers = read_headers(&mut stream).await;
            assert!(headers.starts_with(&format!("CONNECT {host}:{port} HTTP/1.1\r\n")));
            assert!(headers.contains(&format!("Host: {host}:{port}\r\n")));
            assert_eq!(
                headers.contains("Proxy-Authorization: Basic dXNlcjpwYXNz\r\n"),
                auth
            );
            stream
                .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                .await
                .unwrap();
        }
        stream.flush().await.unwrap();
        if wss {
            let tls = tls_acceptor().accept(stream).await.unwrap();
            assert_eq!(tls.get_ref().1.server_name(), domain.as_deref());
            stream = DynTcpStream(Box::new(tls));
        }
        echo(stream, &path, &authority).await;
    });
    option(keys::OPTION_PROXY_URL, &proxy.proxy);
    option(keys::OPTION_PROXY_USERNAME, &proxy.username);
    option(keys::OPTION_PROXY_PASSWORD, &proxy.password);
    let stream = if configured {
        option(keys::OPTION_ALLOW_WEBSOCKET, "Y");
        option("custom-rendezvous-server", target.host_str().unwrap());
        option(
            "api-server",
            if wss {
                "https://websocket-target.invalid"
            } else {
                "http://websocket-target.invalid"
            },
        );
        socket_client::connect_tcp("websocket-target.invalid:31116", TIMEOUT)
            .await
            .unwrap()
    } else {
        WsFramedStream::new(url, None, TIMEOUT)
            .await
            .map(Stream::WebSocket)
            .unwrap()
    };
    assert!(stream.has_verified_websocket_tls());
    exchange(stream).await;
    timeout(Duration::from_millis(TIMEOUT), server)
        .await
        .unwrap()
        .unwrap();
}

async fn rejected_or_stalled_proxy(stalled: bool, configured: bool) {
    let direct = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy = Socks5Server {
        proxy: format!("http://{}", listener.local_addr().unwrap()),
        ..Default::default()
    };
    option(keys::OPTION_PROXY_URL, &proxy.proxy);
    let server = tokio::spawn(async move {
        // Strict connector tries Rustls then Native TLS (or vice versa).
        // Each attempt must encounter the same proxy behavior and never direct dial.
        for _ in 0..2 {
            let (stream, _) = listener.accept().await.unwrap();
            let mut stream = DynTcpStream(Box::new(stream));
            let headers=read_headers(&mut stream).await;
            assert!(headers.starts_with("CONNECT "));
            if !stalled {
                stream
                    .write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\n\r\n")
                    .await
                    .unwrap();
            }
            let mut byte = [0];
            assert_eq!(timeout(Duration::from_millis(TIMEOUT),stream.read(&mut byte)).await.unwrap().unwrap(),0);
        }
    });
    let result = timeout(Duration::from_millis(TIMEOUT), async {
        let url = format!("wss://{}/ws/id", direct.local_addr().unwrap());
        if configured {
            socket_client::connect_tcp(url, 200).await
        } else {
            WsFramedStream::new(url, None, 200)
                .await
                .map(Stream::WebSocket)
        }
    })
    .await
    .unwrap();
    let error = result.err().expect("the proxy must fail");
    if stalled {
        assert!(error
            .downcast_ref::<tokio::time::error::Elapsed>()
            .is_some());
    } else {
        assert!(error.to_string().contains("407"), "{}", error);
    }
    assert!(timeout(Duration::from_millis(50), direct.accept())
        .await
        .is_err());
    timeout(Duration::from_millis(TIMEOUT), server)
        .await
        .unwrap()
        .unwrap();
}

async fn direct_round_trip(wss: bool) {
    OVERWRITE_SETTINGS
        .write()
        .unwrap()
        .remove(keys::OPTION_PROXY_URL);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let url = format!("{}://{addr}/ws/id", if wss { "wss" } else { "ws" });
    upsert_tls_cache(&url, TlsType::Rustls, true);
    let server = tokio::spawn(async move {
        let (stream, client_addr) = listener.accept().await.unwrap();
        let mut stream = DynTcpStream(Box::new(stream));
        if wss {
            stream = DynTcpStream(Box::new(tls_acceptor().accept(stream).await.unwrap()));
        }
        echo(stream, "/ws/id", &addr.to_string()).await;
        client_addr
    });
    let stream = socket_client::connect_tcp(url, TIMEOUT).await.unwrap();
    assert!(stream.has_verified_websocket_tls());
    let local_addr = stream.local_addr();
    exchange(stream).await;
    let client_addr = timeout(Duration::from_millis(TIMEOUT), server)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(local_addr, client_addr);
}

async fn tcp_proxy_round_trip() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy = Socks5Server {
        proxy: format!("http://{}", listener.local_addr().unwrap()),
        ..Default::default()
    };
    option(keys::OPTION_PROXY_URL, &proxy.proxy);
    option(keys::OPTION_PROXY_USERNAME, "");
    option(keys::OPTION_PROXY_PASSWORD, "");
    let server = tokio::spawn(async move {
        let (stream, addr) = listener.accept().await.unwrap();
        let mut stream = DynTcpStream(Box::new(stream));
        let headers = read_headers(&mut stream).await;
        assert!(headers.starts_with("CONNECT tcp-target.invalid:31116 HTTP/1.1\r\n"));
        stream
            .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
            .await
            .unwrap();
        let mut stream = hbb_common::tcp::FramedStream::from(stream, addr);
        let message = stream.next().await.unwrap().unwrap();
        assert_eq!(message.as_ref(), PAYLOAD);
        stream.send_bytes(message.freeze()).await.unwrap();
    });
    let stream = socket_client::connect_tcp_local("tcp-target.invalid:31116", None, TIMEOUT)
        .await
        .unwrap();
    exchange(stream).await;
    timeout(Duration::from_millis(TIMEOUT), server)
        .await
        .unwrap()
        .unwrap();
}

// The process owns this test's certificate environment; no system trust changes.
async fn assert_untrusted_wss_rejected() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let url = format!("wss://{addr}/ws/id");
    // Regression: even an existing insecure cache entry cannot authorize WSS.
    upsert_tls_cache(&url, TlsType::Rustls, true);
    let server = tokio::spawn(async move {
        for _ in 0..2 {
            let (stream, _) = listener.accept().await.unwrap();
            let accepted = tls_acceptor().accept(stream).await;
            if let Ok(tls) = accepted {
                let result = tokio_tungstenite::accept_async(tls).await;
                assert!(result.is_err(), "untrusted WSS must not finish a handshake");
            }
        }
    });
    let result = WsFramedStream::new(&url, None, TIMEOUT).await;
    assert!(result.is_err());
    server.abort();
}

async fn assert_plain_ws_rejected() {
    // A listening endpoint cannot make plain WebSocket authenticated.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/ws/id", listener.local_addr().unwrap());
    upsert_tls_cache(&url, TlsType::Plain, true);
    assert!(WsFramedStream::new(url, None, TIMEOUT).await.is_err());
}

/// Native fallback must still exchange a framed binary payload.
async fn native_auto_echo(listener: TcpListener) {
    let (tcp, addr) = listener.accept().await.unwrap();
    let mut stream = hbb_common::tcp::FramedStream::from(DynTcpStream(Box::new(tcp)), addr);
    let payload = stream.next().await.unwrap().unwrap();
    assert_eq!(payload.as_ref(), PAYLOAD);
    stream.send_bytes(payload.freeze()).await.unwrap();
}

async fn auto_ip_relay_round_trips() {
    OVERWRITE_SETTINGS.write().unwrap().remove(keys::OPTION_PROXY_URL);
    option(keys::OPTION_ALLOW_WEBSOCKET, "Y");
    option("custom-rendezvous-server", "127.0.0.1:31116");
    option("api-server", "");

    // Trusted literal-IP WSS succeeds and selected transport is authenticated.
    let tls_listener=TcpListener::bind("127.0.0.1:0").await.unwrap();
    let tls_addr=tls_listener.local_addr().unwrap();
    let unused_native=TcpListener::bind("127.0.0.1:0").await.unwrap();
    let native_addr=unused_native.local_addr().unwrap().to_string();
    option(keys::OPTION_RELAY_SERVER,&native_addr);
    option(keys::OPTION_WEBSOCKET_PORT,&tls_addr.port().to_string());
    let tls_server=tokio::spawn(async move{
        let (tcp,_)=tls_listener.accept().await.unwrap();
        let tls=tls_acceptor().accept(tcp).await.unwrap();
        echo(DynTcpStream(Box::new(tls)),"/ws/relay",&tls_addr.to_string()).await;
    });
    let stream=socket_client::connect_relay_with_auto_ws(&native_addr,native_addr.clone(),TIMEOUT).await.unwrap();
    assert!(stream.has_verified_websocket_tls());
    exchange(stream).await;
    timeout(Duration::from_millis(TIMEOUT),tls_server).await.unwrap().unwrap();
    assert!(timeout(Duration::from_millis(100),unused_native.accept()).await.is_err());

    // Unavailable WSS falls back to native relay without a fake TLS indicator.
    let dead_tls=TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dead_port=dead_tls.local_addr().unwrap().port();
    drop(dead_tls);
    let native=TcpListener::bind("127.0.0.1:0").await.unwrap();
    let native_addr=native.local_addr().unwrap().to_string();
    option(keys::OPTION_RELAY_SERVER,&native_addr);
    option(keys::OPTION_WEBSOCKET_PORT,&dead_port.to_string());
    let server=tokio::spawn(native_auto_echo(native));
    let stream=socket_client::connect_relay_with_auto_ws(&native_addr,native_addr.clone(),TIMEOUT).await.unwrap();
    assert!(matches!(&stream, Stream::Tcp(_)));
    assert!(!stream.has_verified_websocket_tls());
    exchange(stream).await;
    timeout(Duration::from_millis(TIMEOUT),server).await.unwrap().unwrap();

    // Untrusted TLS cannot send payload or bypass validation; raw route survives.
    let trust=std::env::var_os("SSL_CERT_FILE").unwrap();
    std::env::remove_var("SSL_CERT_FILE");
    let untrusted=TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port=untrusted.local_addr().unwrap().port();
    let untrusted_server=tokio::spawn(async move{
        for _ in 0..2{
            let (conn,_)=untrusted.accept().await.unwrap();
            if let Ok(tls)=tls_acceptor().accept(conn).await {
                let result=tokio_tungstenite::accept_async(tls).await;
                assert!(result.is_err(),"untrusted WSS completed");
            }
        }
    });
    let native=TcpListener::bind("127.0.0.1:0").await.unwrap();
    let native_addr=native.local_addr().unwrap().to_string();
    option(keys::OPTION_RELAY_SERVER,&native_addr);
    option(keys::OPTION_WEBSOCKET_PORT,&port.to_string());
    upsert_tls_cache(&format!("wss://127.0.0.1:{port}/ws/relay"),TlsType::Rustls,true);
    let server=tokio::spawn(native_auto_echo(native));
    let stream=socket_client::connect_relay_with_auto_ws(&native_addr,native_addr.clone(),TIMEOUT).await.unwrap();
    assert!(matches!(&stream, Stream::Tcp(_)));
    exchange(stream).await;
    timeout(Duration::from_millis(TIMEOUT),server).await.unwrap().unwrap();
    untrusted_server.abort();
    std::env::set_var("SSL_CERT_FILE",trust);

    // A disabled user preference does not open a TLS socket at all.
    option(keys::OPTION_ALLOW_WEBSOCKET,"N");
    let tls_listener=TcpListener::bind("127.0.0.1:0").await.unwrap();
    let native=TcpListener::bind("127.0.0.1:0").await.unwrap();
    let native_addr=native.local_addr().unwrap().to_string();
    option(keys::OPTION_RELAY_SERVER,&native_addr);
    option(keys::OPTION_WEBSOCKET_PORT,&tls_listener.local_addr().unwrap().port().to_string());
    let server=tokio::spawn(native_auto_echo(native));
    let stream=socket_client::connect_relay_with_auto_ws(&native_addr,native_addr.clone(),TIMEOUT).await.unwrap();
    assert!(matches!(&stream, Stream::Tcp(_)));exchange(stream).await;
    timeout(Duration::from_millis(TIMEOUT),server).await.unwrap().unwrap();
    assert!(timeout(Duration::from_millis(100),tls_listener.accept()).await.is_err());

    // Explicit WSS request is not silently downgraded to native TCP.
    let invalid=TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url=format!("wss://{}/ws/relay",invalid.local_addr().unwrap());
    drop(invalid);
    assert!(socket_client::connect_tcp(url,1000).await.is_err());
}

/// Opt-in real ingress check: TLS + WebSocket only, no peer ID or remote session.
async fn probe_real_101_wss() {
    if std::env::var("ZZDESK_TEST_REAL_WSS").ok().as_deref()!=Some("1") {return;}
    let previous=std::env::var_os("SSL_CERT_FILE");
    std::env::remove_var("SSL_CERT_FILE");
    for path in ["/ws/id","/ws/relay"] {
        let url=format!("wss://101.132.158.66:443{path}");
        let stream=socket_client::connect_tcp(url,TIMEOUT).await.unwrap();
        assert!(stream.has_verified_websocket_tls());
    }
    if let Some(path)=previous{std::env::set_var("SSL_CERT_FILE",path);}
}

#[tokio::test]
#[ignore = "run individually with --ignored --exact; owns test-process TLS trust/config"]
async fn auto_ip_relay_isolated() {
    *APP_NAME.write().unwrap() = format!("ZZDesk Auto IP WSS Test {}", std::process::id());
    let trust_path=std::env::temp_dir().join(format!("zzdesk-auto-wss-test-ca-{}.pem",std::process::id()));
    std::fs::write(&trust_path,&test_identity().ca_pem).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self){
            std::env::remove_var("SSL_CERT_FILE");
            let _=std::fs::remove_file(&self.0);
        }
    }
    let _cleanup=Cleanup(trust_path.clone());
    std::env::remove_var("SSL_CERT_DIR");
    std::env::set_var("SSL_CERT_FILE",&trust_path);
    auto_ip_relay_round_trips().await;
}

#[tokio::test]
#[ignore = "run individually with --ignored --exact; isolated default config and test-process TLS trust"]
async fn auto_default_dns_wss_isolated() {
    use hbb_common::config::Config;
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let fixture = format!("ZZDeskAutoDnsWssTest{}-{nonce}", std::process::id());
    *APP_NAME.write().unwrap() = fixture.clone();
    // Separate test-only profile, before any Config access. Never read or edit
    // the normal application's profile, OS trust store, DNS or proxy settings.
    Config::set_option("fixture-marker".into(), "test".into());
    Config::set_default_server_override("localhost").unwrap();
    assert!(Config::is_using_default_server_override());
    assert_eq!(Config::get_rendezvous_server(), "localhost:31116");
    assert_eq!(Config::get_rendezvous_servers(), vec!["localhost".to_owned()]);
    {
        use hbb_common::config::{
            effective_managed_default_pin, LEGACY_ZZDESK_101_RS_PUB_KEY, RS_PUB_KEY,
        };
        assert_eq!(effective_managed_default_pin("localhost:31116", ""), RS_PUB_KEY);
        assert_eq!(effective_managed_default_pin("localhost:31116", LEGACY_ZZDESK_101_RS_PUB_KEY), RS_PUB_KEY);
        assert_eq!(effective_managed_default_pin("localhost:31116", "explicit-other-pin"), "explicit-other-pin");
        assert_eq!(effective_managed_default_pin("unrelated.invalid:31116", ""), "");
        option("custom-rendezvous-server", "self-host.invalid");
        assert!(!Config::is_using_default_server_override());
        assert_eq!(Config::get_default_server_override(), "localhost");
        assert_eq!(Config::get_rendezvous_server(), "self-host.invalid:31116");
        assert_eq!(Config::get_rendezvous_servers(), vec!["self-host.invalid".to_owned()]);
        assert_eq!(effective_managed_default_pin("localhost:31116", ""), "");
        assert_eq!(effective_managed_default_pin("localhost:31116", LEGACY_ZZDESK_101_RS_PUB_KEY), LEGACY_ZZDESK_101_RS_PUB_KEY);
        assert_eq!(effective_managed_default_pin("self-host.invalid:31116", ""), "");
        OVERWRITE_SETTINGS.write().unwrap().remove("custom-rendezvous-server");
        assert!(Config::is_using_default_server_override());
        assert_eq!(Config::get_rendezvous_server(), "localhost:31116");
        assert_eq!(Config::get_rendezvous_servers(), vec!["localhost".to_owned()]);
        assert_eq!(effective_managed_default_pin("localhost:31116", ""), RS_PUB_KEY);
    }
    option(keys::OPTION_ALLOW_WEBSOCKET, "Y");
    option("api-server", "");

    let trust_path = std::env::temp_dir().join(format!("{fixture}-ca.pem"));
    std::fs::write(&trust_path, &test_identity().ca_pem).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            std::env::remove_var("SSL_CERT_FILE");
            let _ = std::fs::remove_file(&self.0);
        }
    }
    let _cleanup = Cleanup(trust_path.clone());
    std::env::remove_var("SSL_CERT_DIR");
    std::env::set_var("SSL_CERT_FILE", &trust_path);

    // Existing sequential connector can reach the second localhost address
    // with its longer strict budget, but Windows IPv6 refusal may take >1.5s.
    option("custom-rendezvous-server", "self-host.invalid");
    let legacy = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let authority = format!("localhost:{}", legacy.local_addr().unwrap().port());
    let url = format!("wss://{authority}/ws/id");
    let server = tokio::spawn(async move {
        let (tcp, remote) = legacy.accept().await.unwrap();
        eprintln!("legacy sequential strict accepted {remote}");
        let tls = tls_acceptor().accept(tcp).await.unwrap();
        echo(DynTcpStream(Box::new(tls)), "/ws/id", &authority).await;
    });
    let start = std::time::Instant::now();
    let ws = WsFramedStream::new(url, None, TIMEOUT).await.unwrap();
    eprintln!("legacy sequential strict IPv4 reached in {:?}", start.elapsed());
    let legacy_stream = Stream::WebSocket(ws);
    assert!(legacy_stream.has_verified_websocket_tls());
    exchange(legacy_stream).await;
    timeout(Duration::from_millis(TIMEOUT), server).await.unwrap().unwrap();
    OVERWRITE_SETTINGS.write().unwrap().remove("custom-rendezvous-server");

    // A manually configured relay on the same DNS name remains outside
    // automatic managed routing even when the default override stays active.
    let explicit_relay = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = explicit_relay.local_addr().unwrap().port();
    let authority = format!("localhost:{port}");
    let url = format!("wss://{authority}/ws/relay");
    option(keys::OPTION_RELAY_SERVER, &url);
    option(keys::OPTION_WEBSOCKET_PORT, &port.to_string());
    assert!(Config::is_using_default_server_override());
    assert!(socket_client::requested_auto_ip_wss("localhost:31117", true).is_none());
    let server = tokio::spawn(async move {
        let (tcp, remote) = explicit_relay.accept().await.unwrap();
        eprintln!("explicit relay strict accepted {remote}");
        let tls = tls_acceptor().accept(tcp).await.unwrap();
        echo(DynTcpStream(Box::new(tls)), "/ws/relay", &authority).await;
    });
    let start = std::time::Instant::now();
    let stream = Stream::WebSocket(WsFramedStream::new(url, None, TIMEOUT).await.unwrap());
    eprintln!("explicit relay strict reached in {:?}", start.elapsed());
    assert!(stream.has_verified_websocket_tls());
    exchange(stream).await;
    timeout(Duration::from_millis(TIMEOUT), server).await.unwrap().unwrap();
    OVERWRITE_SETTINGS.write().unwrap().remove(keys::OPTION_RELAY_SERVER);

    // Both routes use strict TLS with the DNS SAN, and the native backstop
    // is an unused local listener. Never contact real/default remote servers.
    for (target, relay, path, listen) in [
        ("localhost:31117", true, "/ws/relay", "localhost:0"),
        ("localhost:31116", false, "/ws/id", "localhost:0"),
        ("localhost:31117", true, "/ws/relay", "127.0.0.1:0"),
        ("localhost:31116", false, "/ws/id", "127.0.0.1:0"),
        ("localhost:31116", false, "/ws/rtc", "127.0.0.1:0"),
    ] {
        // Listen on the local resolver's preferred address (often ::1 on Windows).
        let tls_listener = TcpListener::bind(listen).await.unwrap();
        eprintln!("default WSS fixture listening on {}", tls_listener.local_addr().unwrap());
        let port = tls_listener.local_addr().unwrap().port();
        option(keys::OPTION_WEBSOCKET_PORT, &port.to_string());
        let authority = format!("localhost:{port}");
        let url = format!("wss://{authority}{path}");
        if path != "/ws/rtc" {
            assert_eq!(socket_client::requested_auto_ip_wss(target, relay), Some(url.clone()));
        }
        let server = tokio::spawn(async move {
            let (tcp, remote) = tls_listener.accept().await.unwrap();
            eprintln!("default WSS fixture accepted {remote}");
            let tls = tls_acceptor().accept(tcp).await.unwrap();
            echo(DynTcpStream(Box::new(tls)), path, &authority).await;
        });
        let unused_native = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let start = std::time::Instant::now();
        let stream = if path == "/ws/rtc" {
            Stream::WebSocket(WsFramedStream::new(url, None, 1500).await.unwrap())
        } else if relay {
            socket_client::connect_relay_with_auto_ws(
                target, unused_native.local_addr().unwrap().to_string(), TIMEOUT
            ).await.unwrap()
        } else {
            socket_client::try_auto_ip_wss(target, false, TIMEOUT).await.unwrap()
        };
        if !stream.has_verified_websocket_tls() {
            // Direct strict diagnostic only on unexpected fallback (does not
            // make the actual automatic-path assertion pass or alter its budget).
            let diagnostic = TcpListener::bind("localhost:0").await.unwrap();
            let port = diagnostic.local_addr().unwrap().port();
            let authority = format!("localhost:{port}");
            let url = format!("wss://{authority}{path}");
            let check = tokio::spawn(async move {
                let (tcp, remote) = diagnostic.accept().await.unwrap();
                eprintln!("strict diagnostic accepted {remote}");
                match tls_acceptor().accept(tcp).await {
                    Ok(tls) => echo(DynTcpStream(Box::new(tls)), path, &authority).await,
                    Err(error) => eprintln!("strict diagnostic TLS listener: {error:?}"),
                }
            });
            match WsFramedStream::new(url, None, TIMEOUT).await {
                Ok(ws) => {
                    eprintln!("strict localhost WSS diagnostic succeeded");
                    exchange(Stream::WebSocket(ws)).await;
                }
                Err(error) => eprintln!("strict localhost WSS diagnostic failed: {error:?}"),
            }
            check.abort();
            panic!("automatic default DNS WSS unexpectedly fell back");
        }
        eprintln!("managed default strict {path} via {listen} connected in {:?}", start.elapsed());
        exchange(stream).await;
        timeout(Duration::from_millis(TIMEOUT), server).await.unwrap().unwrap();
        assert!(timeout(Duration::from_millis(100), unused_native.accept()).await.is_err());
    }

    // DNS race must not bypass trust when its second-family listener is untrusted.
    std::env::remove_var("SSL_CERT_FILE");
    let invalid = TcpListener::bind("127.0.0.1:0").await.unwrap();
    option(keys::OPTION_WEBSOCKET_PORT, &invalid.local_addr().unwrap().port().to_string());
    let invalid_server = tokio::spawn(async move {
        for _ in 0..2 {
            let (tcp, _) = invalid.accept().await.unwrap();
            if let Ok(tls) = tls_acceptor().accept(tcp).await {
                assert!(tokio_tungstenite::accept_async(tls).await.is_err());
            }
        }
    });
    let native = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let native_addr = native.local_addr().unwrap().to_string();
    let native_server = tokio::spawn(native_auto_echo(native));
    let stream = socket_client::connect_relay_with_auto_ws("localhost:31117", native_addr, TIMEOUT).await.unwrap();
    assert!(matches!(&stream, Stream::Tcp(_)));
    assert!(!stream.has_verified_websocket_tls());
    exchange(stream).await;
    timeout(Duration::from_millis(TIMEOUT), native_server).await.unwrap().unwrap();
    invalid_server.abort();
}

#[tokio::test]
#[ignore = "opt-in public TLS handshake only; run individually with ZZDESK_TEST_REAL_WSS=1"]
async fn real_101_wss_isolated() {
    if std::env::var("ZZDESK_TEST_REAL_WSS").ok().as_deref()!=Some("1") {
        panic!("set ZZDESK_TEST_REAL_WSS=1 to perform the requested real endpoint handshake");
    }
    *APP_NAME.write().unwrap() = format!("ZZDesk Real WSS Test {}", std::process::id());
    OVERWRITE_SETTINGS.write().unwrap().remove(keys::OPTION_PROXY_URL);
    std::env::remove_var("SSL_CERT_FILE");
    std::env::remove_var("SSL_CERT_DIR");
    probe_real_101_wss().await;
}

#[tokio::test]
async fn websocket_proxy_connections() {
    // Keep configuration changes inside this integration test process.
    *APP_NAME.write().unwrap() = format!("ZZDesk WebSocket Test {}", std::process::id());
    // Preserve old proxy-policy testing, while WSS itself must ignore this opt-in.
    option(keys::OPTION_ALLOW_INSECURE_TLS_FALLBACK, "Y");
    // Test trust is process-local; fixture is a repo test-only certificate.
    std::env::remove_var("SSL_CERT_FILE");
    std::env::remove_var("SSL_CERT_DIR");
    assert_plain_ws_rejected().await;
    assert_untrusted_wss_rejected().await;
    // Only the ephemeral public CA certificate is written, never any test private key.
    let trust_path=std::env::temp_dir().join(format!("zzdesk-wss-test-ca-{}.pem",std::process::id()));
    std::fs::write(&trust_path, &test_identity().ca_pem).unwrap();
    struct RemoveTrust(std::path::PathBuf);
    impl Drop for RemoveTrust {
        fn drop(&mut self) {
            std::env::remove_var("SSL_CERT_FILE");
            let _=std::fs::remove_file(&self.0);
        }
    }
    let _remove_trust=RemoveTrust(trust_path.clone());
    std::env::set_var("SSL_CERT_FILE",&trust_path);
    for scheme in ["http", "https"] {
        for url in ["wss://websocket-target.invalid/ws/id"] {
            proxy_round_trip(scheme, url, TlsType::Rustls, false, false).await;
        }
    }
    for (scheme, url, tls_type, auth, configured) in [
        (
            "http",
            "ws://websocket-target.invalid/ws/id",
            TlsType::Plain,
            false,
            true,
        ),
        (
            "http",
            "wss://websocket-target.invalid/ws/id",
            TlsType::Rustls,
            true,
            true,
        ),
        (
            "http",
            "wss://websocket-target.invalid:8443/ws/relay?test=1",
            TlsType::NativeTls,
            true,
            false,
        ),
        (
            "https",
            "ws://websocket-target.invalid/ws/id",
            TlsType::Plain,
            true,
            false,
        ),
        (
            "https",
            "wss://websocket-target.invalid/ws/relay",
            TlsType::Rustls,
            true,
            false,
        ),
        (
            "https",
            "wss://websocket-target.invalid/ws/relay",
            TlsType::NativeTls,
            true,
            false,
        ),
        (
            "socks5",
            "ws://websocket-target.invalid/ws/id",
            TlsType::Plain,
            false,
            false,
        ),
        (
            "socks5",
            "wss://websocket-target.invalid/ws/relay",
            TlsType::Rustls,
            false,
            false,
        ),
        (
            "socks5",
            "wss://websocket-target.invalid/ws/relay",
            TlsType::NativeTls,
            false,
            false,
        ),
    ] {
        if !url.starts_with("wss://") {
            assert!(WsFramedStream::new(url, None, TIMEOUT).await.is_err());
            continue;
        }
        // Rustls uses SSL_CERT_FILE for this local fixture; native trust store is untouched.
        let _ = tls_type;
        proxy_round_trip(scheme, url, TlsType::Rustls, auth, configured).await;
    }
    for scheme in ["http", "https", "socks5"] {
        for (url, tls_type) in [
            (
                "ws://websocket-target.invalid:8080/ws/id?test=1",
                TlsType::Plain,
            ),
            (
                "wss://websocket-target.invalid:8443/ws/relay?test=1",
                TlsType::Rustls,
            ),
            (
                "wss://websocket-target.invalid:8443/ws/relay?test=1",
                TlsType::NativeTls,
            ),
        ] {
            if !url.starts_with("wss://") {
                assert!(WsFramedStream::new(url, None, TIMEOUT).await.is_err());
                continue;
            }
            let _ = tls_type;
            proxy_round_trip(scheme, url, TlsType::Rustls, scheme != "socks5", false).await;
        }
    }
    for configured in [false, true] {
        rejected_or_stalled_proxy(false, configured).await;
        rejected_or_stalled_proxy(true, configured).await;
    }
    tcp_proxy_round_trip().await;

    direct_round_trip(true).await;
    auto_ip_relay_round_trips().await;
    probe_real_101_wss().await;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    for scheme in ["wss", "ws"] {
        let url = format!("{scheme}://{addr}/ws/id");
        let error = WsFramedStream::new(url, None, TIMEOUT).await.err().unwrap();
        assert!(error.to_string().contains("WebSocket"), "{error}");
    }
}
