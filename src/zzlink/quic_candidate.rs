//! Experimental QUIC lane: explicit feature and two-end owner opt-in only.
//! The existing authenticated application owner is the authorization anchor.
//! Public candidates must be bounded IPv4 STUN observations; fixture loopback is separate.
//! Fresh owner-bound negotiation, real mutual TLS, exporter-bound framing,
//! and a typed verified lane. No secret/config/device-id is sent to rendezvous.
use super::{
    attachment_registry::Credentials,
    quic_network::{NetworkChanged, NetworkPin},
};
use hbb_common::{
    anyhow::{anyhow, bail},
    sodiumoxide::{
        crypto::{auth::hmacsha256 as mac, secretbox, sign},
        randombytes,
    },
    tcp::{FramedStream, KxTranscript},
    tokio::{
        self,
        io::{AsyncRead, AsyncWrite, ReadBuf},
        net::UdpSocket,
        time::{timeout, Duration, Instant},
    },
    ResultType, Stream,
};
use quinn::{
    crypto::rustls::{QuicClientConfig, QuicServerConfig},
    ClientConfig, Connection, Endpoint, EndpointConfig, ServerConfig,
};
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};
use std::{
    io,
    net::{Ipv4Addr, SocketAddr},
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
};

#[path = "quic_matrix.rs"]
mod matrix;
#[path = "quic_stun_probe.rs"]
mod stun_probe;
#[path = "quic_multistream.rs"]
mod multistream;
#[path="quic_appflow_lane.rs"]
pub(super) mod appflow_lane;
#[path="quic_appflow_v4.rs"]
pub(super) mod appflow_v4;
#[cfg(any(test,feature="zzlink-ice-quic-experimental"))]
#[path = "ice_quic_lab.rs"]
mod ice_quic_lab;
#[cfg(test)]
pub(super) use ice_quic_lab::fixture_owner_ice_exchange;
#[cfg(feature="zzlink-ice-quic-experimental")]
pub(crate) use ice_quic_lab::negotiate_initial_ice;
#[cfg(feature="zzlink-ice-quic-experimental")]
pub(crate) fn initial_ice_supported()->bool{ice_quic_lab::ice_scope()}
#[cfg(feature="zzlink-ice-quic-experimental")]
pub(super) use ice_quic_lab::{ice_scope,ice_request_attempt,ice_ack,ice_cancel_verify,ice_cancel_ack,IceCancelMeasurement,ice_authorize_offer,ice_host_path,ice_controller_path,ice_control_kind};

type Id = [u8; 32];
const DOMAIN: &[u8] = b"ZZLink/QUIC/owner-v2\0";
const PROBE_DOMAIN: &[u8] = b"ZZLink/QUIC/probe-v2\0";
const CERT_MAX: usize = 2048;
const PROBE_HEAD: usize = PROBE_DOMAIN.len() + 32 + 1 + 1 + 32;
const PROBE_LEN: usize = PROBE_HEAD + mac::TAGBYTES;
// RFC 9000 Initial needs at least 1200 UDP payload bytes, not just a tiny ping.
const PROBE_MTU: usize = 1200;
const OFFER_HEAD: usize = DOMAIN.len() + 1 + 32 + 32 + 1 + 2;
const MAX_CANDIDATES: usize = 4;
const MAX_SOCKETS: usize = 2;
const MAX_ADDRESSES: usize = MAX_CANDIDATES * MAX_SOCKETS;
const MAX_OFFER: usize =
    OFFER_HEAD + 7 * MAX_ADDRESSES + 2 + CERT_MAX + mac::TAGBYTES + sign::SIGNATUREBYTES;
const TTL: Duration = Duration::from_secs(5);
const LABEL: &[u8] = b"EXPORTER-ZZLink-QUIC-v2";

fn fresh() -> Id {
    loop {
        let id: Id = randombytes::randombytes(32).try_into().unwrap();
        if id != [0; 32] {
            return id;
        }
    }
}
// Independent QUIC does not require or enable legacy WebRTC handover.
// Existing transport admission/peer negotiation still applies separately.
pub(crate) fn controller_enabled() -> bool {
    super::preferences::controller_feature_enabled(super::preferences::Feature::Quic)
        && !hbb_common::config::is_incoming_only()
        && !hbb_common::config::Config::is_proxy()
}
pub(crate) fn host_enabled() -> bool {
    #[cfg(target_os = "ios")]
    {
        false
    }
    #[cfg(not(target_os = "ios"))]
    {
        super::preferences::host_feature_enabled(super::preferences::Feature::Quic)
            && !hbb_common::config::is_outgoing_only()
            && !hbb_common::config::Config::is_proxy()
    }
}
pub(super) fn appflow_controller_enabled()->bool{
    controller_enabled()
        && super::preferences::controller_feature_enabled(super::preferences::Feature::Appflow)
        && appflow_v4::session::capacity_available()
}
pub(super) fn appflow_host_enabled()->bool{
    host_enabled()
        && super::preferences::host_feature_enabled(super::preferences::Feature::Appflow)
        && appflow_v4::session::capacity_available()
}pub(crate) fn is_control(data: &[u8]) -> bool {
    #[cfg(feature="zzlink-ice-quic-experimental")]
    if ice_control_kind(data).is_some(){return true;}
    data.starts_with(DOMAIN)
}
pub(super) fn is_answer(data: &[u8]) -> bool {
    data.starts_with(DOMAIN) && data.get(DOMAIN.len()) == Some(&2) && data.len() <= MAX_OFFER
}
const SYNC_LEN: usize = DOMAIN.len() + 1 + 64 + mac::TAGBYTES;
pub(super) fn is_sync(data: &[u8]) -> bool {
    data.starts_with(DOMAIN) && data.get(DOMAIN.len()) == Some(&3) && data.len() == SYNC_LEN
}
fn sync_frame(creds: &Credentials, attempt: Id) -> Vec<u8> {
    let mut b = DOMAIN.to_vec();
    b.push(3);
    b.extend_from_slice(&creds.session);
    b.extend_from_slice(&attempt);
    b.extend_from_slice(&mac::authenticate(&b, &creds.secret).0);
    b
}
fn verify_sync(creds: &Credentials, attempt: Id, data: &[u8]) -> ResultType<()> {
    if !is_sync(data)
        || data[DOMAIN.len() + 1..DOMAIN.len() + 33] != creds.session
        || data[DOMAIN.len() + 33..DOMAIN.len() + 65] != attempt
    {
        bail!("QUIC sync binding");
    }
    let end = SYNC_LEN - mac::TAGBYTES;
    let tag = mac::Tag::from_slice(&data[end..]).ok_or_else(|| anyhow!("QUIC sync MAC"))?;
    if !mac::verify(&tag, &data[..end], &creds.secret) {
        bail!("QUIC sync unauthorized");
    }
    Ok(())
}
const PATH_READY: u8 = 4;
const PATH_NOMINATE: u8 = 5;
const PATH_ACK: u8 = 6;
const MATRIX_REQUEST: u8 = 7;
const MATRIX_ACK: u8 = 8;
const MATRIX_READY: u8 = 9;
// Authenticated owner-only rollover. Older peers ignore these control kinds.
const CYCLE_REQUEST: u8 = 10;
const CYCLE_ACK: u8 = 11;
fn path_body_len(kind: u8) -> Option<usize> {
    match kind {
        PATH_READY => Some(4),
        PATH_NOMINATE | PATH_ACK => Some(1),
        MATRIX_REQUEST | MATRIX_ACK | CYCLE_REQUEST | CYCLE_ACK => Some(0),
        MATRIX_READY => Some(2 * matrix::PAIRS),
        _ => None,
    }
}
fn is_path_control(data: &[u8], kind: u8) -> bool {
    path_body_len(kind).is_some_and(|n| {
        data.starts_with(DOMAIN) && data.get(DOMAIN.len()) == Some(&kind) && data.len() == SYNC_LEN + n
    })
}
pub(super) fn is_controller_control(data: &[u8]) -> bool {
    #[cfg(feature="zzlink-ice-quic-experimental")]
    if matches!(ice_control_kind(data),Some((2|4|6|8|11|12,_))){return true;}
    is_answer(data)
        || is_path_control(data, PATH_READY)
        || is_path_control(data, PATH_ACK)
        || is_path_control(data, MATRIX_ACK)
        || is_path_control(data, MATRIX_READY)
        || is_path_control(data, CYCLE_ACK)
}
pub(super) fn is_host_control(data: &[u8]) -> bool {
    is_sync(data) || is_path_control(data, PATH_NOMINATE)
}
fn path_frame(creds: &Credentials, attempt: Id, kind: u8, body: &[u8]) -> ResultType<Vec<u8>> {
    if path_body_len(kind) != Some(body.len()) {
        bail!("invalid QUIC nomination length");
    }
    let mut out = DOMAIN.to_vec();
    out.push(kind);
    out.extend_from_slice(&creds.session);
    out.extend_from_slice(&attempt);
    out.extend_from_slice(body);
    out.extend_from_slice(&mac::authenticate(&out, &creds.secret).0);
    Ok(out)
}
fn verify_path<'a>(
    creds: &Credentials,
    attempt: Id,
    kind: u8,
    data: &'a [u8],
) -> ResultType<&'a [u8]> {
    if !is_path_control(data, kind)
        || data[DOMAIN.len() + 1..DOMAIN.len() + 33] != creds.session
        || data[DOMAIN.len() + 33..DOMAIN.len() + 65] != attempt
    {
        bail!("QUIC nomination binding");
    }
    let end = data.len() - mac::TAGBYTES;
    let tag = mac::Tag::from_slice(&data[end..]).ok_or_else(|| anyhow!("QUIC nomination MAC"))?;
    if !mac::verify(&tag, &data[..end], &creds.secret) {
        bail!("QUIC nomination unauthorized");
    }
    Ok(&data[DOMAIN.len() + 65..end])
}
pub(super) fn is_matrix_request(data: &[u8]) -> bool {
    data.len() == SYNC_LEN + sign::SIGNATUREBYTES
        && is_path_control(&data[..SYNC_LEN], MATRIX_REQUEST)
}
fn matrix_request_frame(
    creds: &Credentials,
    attempt: Id,
    identity: &sign::SecretKey,
) -> ResultType<Vec<u8>> {
    let mut data = path_frame(creds, attempt, MATRIX_REQUEST, &[])?;
    data.extend_from_slice(&sign::sign_detached(&data, identity).to_bytes());
    Ok(data)
}
pub(super) fn matrix_request_attempt(
    creds: &Credentials,
    expected: &sign::PublicKey,
    data: &[u8],
) -> ResultType<Id> {
    if !is_matrix_request(data) {
        bail!("invalid QUIC matrix request");
    }
    let control = &data[..SYNC_LEN];
    let attempt: Id = control[DOMAIN.len() + 33..DOMAIN.len() + 65].try_into()?;
    if attempt == [0; 32] {
        bail!("invalid matrix attempt");
    }
    verify_path(creds, attempt, MATRIX_REQUEST, control)?;
    let signature = sign::Signature::from_bytes(&data[SYNC_LEN..])
        .map_err(|_| anyhow!("matrix request signature"))?;
    if !sign::verify_detached(&signature, control, expected) {
        bail!("matrix prepare identity mismatch");
    }
    Ok(attempt)
}
// Bind every post-rollover attempt to a fresh monotonic owner generation.
fn cycle_id(creds:&Credentials, cycle:u64)->Id {
    let mut material=b"ZZLink/QUIC/retry-cycle/v1\0".to_vec();
    material.extend_from_slice(&creds.session);
    material.extend_from_slice(&cycle.to_be_bytes());
    let tag=mac::authenticate(&material,&creds.secret);
    let mut id=[0;32];
    id[..8].copy_from_slice(&cycle.to_be_bytes());
    id[8..].copy_from_slice(&tag.0[..24]);
    id
}
pub(super) fn cycle_attempt(creds:&Credentials,cycle:u64)->Id {
    let mut attempt=fresh();
    if cycle!=0 {attempt[..16].copy_from_slice(&cycle_id(creds,cycle)[..16]);}
    attempt
}
pub(super) fn attempt_in_cycle(creds:&Credentials,cycle:u64,attempt:Id)->bool {
    cycle==0 || attempt[..16]==cycle_id(creds,cycle)[..16]
}
pub(super) fn is_cycle_request(data:&[u8])->bool {
    data.len()==SYNC_LEN+sign::SIGNATUREBYTES&&is_path_control(&data[..SYNC_LEN],CYCLE_REQUEST)
}
fn signed_cycle_request(creds:&Credentials,identity:&sign::SecretKey,cycle:u64)->ResultType<Vec<u8>> {
    let mut data=path_frame(creds,cycle_id(creds,cycle),CYCLE_REQUEST,&[])?;
    data.extend_from_slice(&sign::sign_detached(&data,identity).to_bytes());
    Ok(data)
}
pub(super) fn verify_cycle_request(creds:&Credentials,expected:&sign::PublicKey,data:&[u8])->ResultType<u64> {
    if !is_cycle_request(data){bail!("invalid retry cycle request");}
    let control=&data[..SYNC_LEN];
    let id:Id=control[DOMAIN.len()+33..DOMAIN.len()+65].try_into()?;
    let cycle=u64::from_be_bytes(id[..8].try_into()?);
    if cycle==0||id!=cycle_id(creds,cycle){bail!("invalid retry generation");}
    verify_path(creds,id,CYCLE_REQUEST,control)?;
    let signature=sign::Signature::from_bytes(&data[SYNC_LEN..]).map_err(|_|anyhow!("retry cycle signature"))?;
    if !sign::verify_detached(&signature,control,expected){bail!("retry cycle identity mismatch");}
    Ok(cycle)
}
pub(super) fn cycle_ack(creds:&Credentials,cycle:u64)->ResultType<Vec<u8>> {
    path_frame(creds,cycle_id(creds,cycle),CYCLE_ACK,&[])
}
pub(super) async fn request_cycle(creds:&Credentials,identity:&sign::SecretKey,cycle:u64,
    mut send:impl FnMut(Vec<u8>)->ResultType<()>,incoming:&mut tokio::sync::mpsc::Receiver<Vec<u8>>)->ResultType<()> {
    let id=cycle_id(creds,cycle);
    send(signed_cycle_request(creds,identity,cycle)?)?;
    let end=Instant::now()+Duration::from_secs(2);
    for _ in 0..32 {
        let data=tokio::time::timeout_at(end,incoming.recv()).await?.ok_or_else(||anyhow!("retry owner closed"))?;
        if control_matches(&data,&creds.session,&id,CYCLE_ACK){
            verify_path(creds,id,CYCLE_ACK,&data)?;
            return Ok(());
        }
    }
    bail!("retry cycle acknowledgement missing")
}
async fn next_answer(
    rx: &mut tokio::sync::mpsc::Receiver<Vec<u8>>,
    creds: &Credentials,
    attempt: Id,
    requested: bool,
) -> ResultType<(Vec<u8>, bool)> {
    let end = Instant::now() + Duration::from_secs(5);
    let mut matrix = false;
    for _ in 0..8 {
        let msg = tokio::time::timeout_at(end, rx.recv())
            .await?
            .ok_or_else(|| anyhow!("QUIC answer closed"))?;
        if requested
            && control_matches(&msg, &creds.session, &attempt, MATRIX_ACK)
            && verify_path(creds, attempt, MATRIX_ACK, &msg).is_ok()
        {
            matrix = true;
            continue;
        }
        if control_matches(&msg, &creds.session, &attempt, 2) {
            return Ok((msg, matrix));
        }
    }
    bail!("QUIC answer budget")
}
fn rtt_ms(value: Duration) -> u16 {
    value.as_millis().clamp(1, u16::MAX as u128) as u16
}
fn choose_slot(local: [u16; MAX_SOCKETS], remote: [u16; MAX_SOCKETS], relay: u64) -> Option<usize> {
    // Only the intersection of real two-way proofs can win. Conservative
    // quality gate: never sacrifice an established healthy relay merely
    // for the label "direct"; require material, not tiny, RTT degradation.
    (0..MAX_SOCKETS)
        .filter(|i| local[*i] != 0 && remote[*i] != 0)
        .filter(|i| {
            let direct = u64::from(local[*i].max(remote[*i]));
            relay < 25 || direct < 150 || direct <= relay.saturating_mul(3) / 2 + 50
        })
        .min_by_key(|i| (local[*i].max(remote[*i]), *i))
}
fn samples(proven: &[Option<Proven>; MAX_SOCKETS]) -> [u16; MAX_SOCKETS] {
    std::array::from_fn(|i| proven[i].as_ref().map(|p| rtt_ms(p.rtt)).unwrap_or(0))
}
fn ready_wire(values: [u16; MAX_SOCKETS]) -> [u8; 4] {
    let a = values[0].to_be_bytes();
    let b = values[1].to_be_bytes();
    [a[0], a[1], b[0], b[1]]
}
fn ready_read(data: &[u8]) -> ResultType<[u16; MAX_SOCKETS]> {
    Ok([
        u16::from_be_bytes(data[..2].try_into()?),
        u16::from_be_bytes(data[2..4].try_into()?),
    ])
}
fn control_matches(data: &[u8], session: &Id, attempt: &Id, kind: u8) -> bool {
    data.len() >= DOMAIN.len() + 65
        && data.starts_with(DOMAIN)
        && data[DOMAIN.len()] == kind
        && data[DOMAIN.len() + 1..DOMAIN.len() + 33] == *session
        && data[DOMAIN.len() + 33..DOMAIN.len() + 65] == *attempt
}
async fn next_control(
    rx: &mut tokio::sync::mpsc::Receiver<Vec<u8>>,
    creds: &Credentials,
    attempt: Id,
    kind: u8,
    budget: Duration,
) -> ResultType<Vec<u8>> {
    let end = Instant::now() + budget;
    // Delayed/duplicated messages from the prior attempt cannot consume a
    // fresh one. Absolute time and receive count prevent an endless wait.
    for _ in 0..8 {
        let msg = tokio::time::timeout_at(end, rx.recv())
            .await?
            .ok_or_else(|| anyhow!("QUIC control closed"))?;
        if control_matches(&msg, &creds.session, &attempt, kind) {
            return Ok(msg);
        }
    }
    bail!("QUIC stale control budget")
}
fn address(addr: SocketAddr, fixture: bool) -> ResultType<([u8; 4], u16)> {
    if let SocketAddr::V4(a) = addr {
        let valid = if fixture {
            a.ip().is_loopback()
        } else {
            super::candidate_discovery_lab::public_address(addr)
        };
        if valid && a.port() >= 1024 {
            return Ok((a.ip().octets(), a.port()));
        }
    }
    bail!("QUIC candidate outside authorized address policy")
}

struct Identity {
    cert: CertificateDer<'static>,
    key: PrivatePkcs8KeyDer<'static>,
}
impl Identity {
    fn new() -> ResultType<Self> {
        let c = rcgen::generate_simple_self_signed(vec!["zzlink.localhost".into()])?;
        Ok(Self {
            cert: c.cert.der().clone(),
            key: PrivatePkcs8KeyDer::from(c.key_pair.serialize_der()),
        })
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CandidateAddress {
    slot: u8,
    addr: SocketAddr,
}
#[derive(Clone)]
struct Description {
    attempt: Id,
    preparation_ms: u16,
    addresses: Vec<CandidateAddress>,
    cert: CertificateDer<'static>,
}
fn encode(
    creds: &Credentials,
    role: u8,
    desc: &Description,
    identity: Option<&sign::SecretKey>,
    fixture: bool,
) -> ResultType<Vec<u8>> {
    if !matches!(role, 1 | 2)
        || desc.attempt == [0; 32]
        || creds.session == [0; 32]
        || desc.cert.is_empty()
        || desc.cert.len() > CERT_MAX
        || (role == 1) != identity.is_some()
        || desc.addresses.is_empty()
        || desc.addresses.len() > MAX_ADDRESSES
        || desc.preparation_ms > 5000
        || (role == 1 && desc.preparation_ms != 0)
    {
        bail!("invalid QUIC description");
    }
    let mut b = DOMAIN.to_vec();
    b.push(role);
    b.extend_from_slice(&creds.session);
    b.extend_from_slice(&desc.attempt);
    b.push(desc.addresses.len() as u8);
    b.extend_from_slice(&desc.preparation_ms.to_be_bytes());
    for (i, addr) in desc.addresses.iter().enumerate() {
        if desc.addresses[..i].contains(addr) {
            bail!("duplicate QUIC candidate");
        }
        if addr.slot as usize >= MAX_SOCKETS
            || desc
                .addresses
                .iter()
                .filter(|x| x.slot == addr.slot)
                .count()
                > MAX_CANDIDATES
        {
            bail!("QUIC socket group limit");
        }
        let (ip, port) = address(addr.addr, fixture)?;
        b.push(addr.slot);
        b.extend_from_slice(&ip);
        b.extend_from_slice(&port.to_be_bytes());
    }
    b.extend_from_slice(&(desc.cert.len() as u16).to_be_bytes());
    b.extend_from_slice(desc.cert.as_ref());
    b.extend_from_slice(&mac::authenticate(&b, &creds.secret).0);
    if let Some(key) = identity {
        b.extend_from_slice(&sign::sign_detached(&b, key).to_bytes());
    }
    Ok(b)
}
fn decode(
    creds: &Credentials,
    role: u8,
    wire: &[u8],
    expected_attempt: Option<Id>,
    controller: Option<&sign::PublicKey>,
    fixture: bool,
) -> ResultType<Description> {
    let trailer = mac::TAGBYTES + if role == 1 { sign::SIGNATUREBYTES } else { 0 };
    if !matches!(role, 1 | 2)
        || (role == 1) != controller.is_some()
        || wire.len() < OFFER_HEAD + 7 + 2 + trailer + 1
        || wire.len() > MAX_OFFER
        || !wire.starts_with(DOMAIN)
        || wire[DOMAIN.len()] != role
    {
        bail!("invalid QUIC offer shape");
    }
    let header = &wire[DOMAIN.len() + 1..OFFER_HEAD];
    let session: Id = header[..32].try_into()?;
    let attempt: Id = header[32..64].try_into()?;
    let count = header[64] as usize;
    let preparation_ms = u16::from_be_bytes(header[65..67].try_into()?);
    if session != creds.session
        || attempt == [0; 32]
        || expected_attempt.is_some_and(|a| a != attempt)
        || count == 0
        || count > MAX_ADDRESSES
        || preparation_ms > 5000
        || (role == 1 && preparation_ms != 0)
    {
        bail!("QUIC offer binding mismatch");
    }
    let cert_start = OFFER_HEAD + count * 7 + 2;
    if wire.len() < cert_start + trailer + 1 {
        bail!("truncated QUIC description");
    }
    let len = u16::from_be_bytes(wire[cert_start - 2..cert_start].try_into()?) as usize;
    if len == 0 || len > CERT_MAX || wire.len() != cert_start + len + trailer {
        bail!("QUIC certificate length");
    }
    let end = cert_start + len;
    let tag = mac::Tag::from_slice(&wire[end..end + mac::TAGBYTES])
        .ok_or_else(|| anyhow!("QUIC offer MAC"))?;
    if !mac::verify(&tag, &wire[..end], &creds.secret) {
        bail!("QUIC offer unauthorized");
    }
    if let Some(key) = controller {
        let sig = sign::Signature::from_bytes(&wire[end + mac::TAGBYTES..])
            .map_err(|_| anyhow!("QUIC offer signature"))?;
        if !sign::verify_detached(&sig, &wire[..end + mac::TAGBYTES], key) {
            bail!("QUIC controller identity mismatch");
        }
    }
    let mut addresses = vec![];
    for part in wire[OFFER_HEAD..cert_start - 2].chunks_exact(7) {
        let slot = part[0];
        if slot as usize >= MAX_SOCKETS
            || addresses
                .iter()
                .filter(|x: &&CandidateAddress| x.slot == slot)
                .count()
                >= MAX_CANDIDATES
        {
            bail!("QUIC socket group limit");
        }
        let addr = SocketAddr::from((
            Ipv4Addr::from(<[u8; 4]>::try_from(&part[1..5])?),
            u16::from_be_bytes(part[5..7].try_into()?),
        ));
        address(addr, fixture)?;
        let new = CandidateAddress { slot, addr };
        if addresses.contains(&new) {
            bail!("duplicate QUIC candidate");
        }
        addresses.push(new);
    }
    Ok(Description {
        attempt,
        preparation_ms,
        addresses,
        cert: CertificateDer::from(wire[cert_start..end].to_vec()),
    })
}
fn probe_key(creds: &Credentials, attempt: &Id, slot: u8) -> mac::Key {
    let mut input = PROBE_DOMAIN.to_vec();
    input.extend_from_slice(&creds.session);
    input.extend_from_slice(attempt);
    input.push(slot);
    mac::Key(mac::authenticate(&input, &creds.secret).0)
}
fn probe_frame(key: &mac::Key, attempt: &Id, role: u8, kind: u8, nonce: &Id) -> Vec<u8> {
    let mut out = PROBE_DOMAIN.to_vec();
    out.extend_from_slice(attempt);
    out.push(role);
    out.push(kind);
    out.extend_from_slice(nonce);
    if matches!(kind, 3 | 4) {
        out.resize(PROBE_MTU - mac::TAGBYTES, 0);
    }
    out.extend_from_slice(&mac::authenticate(&out, key).0);
    out
}
fn probe_parse(key: &mac::Key, attempt: &Id, role: u8, b: &[u8]) -> Option<(u8, Id)> {
    if !matches!(b.len(), PROBE_LEN | PROBE_MTU)
        || !b.starts_with(PROBE_DOMAIN)
        || b[PROBE_DOMAIN.len()..PROBE_DOMAIN.len() + 32] != *attempt
        || b[PROBE_DOMAIN.len() + 32] != role
    {
        return None;
    }
    let kind = b[PROBE_DOMAIN.len() + 33];
    let expected = match kind {
        1 | 2 => PROBE_LEN,
        3 | 4 => PROBE_MTU,
        _ => return None,
    };
    if b.len() != expected {
        return None;
    }
    let end = b.len() - mac::TAGBYTES;
    if !mac::verify(&mac::Tag::from_slice(&b[end..])?, &b[..end], key) {
        return None;
    }
    Some((kind, b[PROBE_HEAD - 32..PROBE_HEAD].try_into().ok()?))
}
struct Proven {
    socket: UdpSocket,
    peer: SocketAddr,
    rtt: Duration,
    slot: u8,
    network: NetworkPin,
}
// Rollover attempts carry a monotonic authenticated generation in their
// prefix. The suffix is newly randomized for every candidate: pacing must
// not accidentally become deterministic across all owners of one generation.
// Windows reports a UDP ICMP port-unreachable from any destination as
// WSAECONNRESET on the shared unconnected socket. It is not evidence that
// the other signed candidate paths are dead. Never suppress other errors,
// and bound even these indications within the original probe deadline.
fn retryable_candidate_icmp(error:&io::Error,count:&mut u8)->bool {
    #[cfg(target_os="windows")]
    if error.raw_os_error()==Some(10054)&&*count<32 {
        *count+=1;
        return true;
    }
    let _=(error,count);
    false
}
fn attempt_pacing_seed(attempt:&Id)->u64 {
    u64::from_be_bytes(attempt[24..32].try_into().expect("fixed attempt identifier"))
}
fn paced_interval(sent: u32, seed: u64, fixture: bool) -> Duration {
    let base = if fixture {
        40
    } else if sent <= 8 {
        55
    } else if sent <= 20 {
        85
    } else {
        130
    };
    let spread = base / 5;
    let mut x = seed.wrapping_add(u64::from(sent).wrapping_mul(0x9e3779b97f4a7c15));
    x ^= x >> 30;
    x = x.wrapping_mul(0xbf58476d1ce4e5b9);
    x ^= x >> 27;
    Duration::from_millis(base - spread + x % (spread * 2 + 1))
}
struct PathState {
    addr: SocketAddr,
    seen: bool,
    rtt: Option<Duration>,
    padded_seen: bool,
    padded_rtt: Option<Duration>,
    padded_tries: u8,
}
impl PathState {
    fn new(addr: SocketAddr) -> Self {
        Self {
            addr,
            seen: false,
            rtt: None,
            padded_seen: false,
            padded_rtt: None,
            padded_tries: 0,
        }
    }
    fn small(&self) -> bool {
        self.seen && self.rtt.is_some()
    }
    fn proved(&self) -> bool {
        self.small() && self.padded_seen && self.padded_rtt.is_some()
    }
}
async fn prove(
    socket: UdpSocket,
    peers: &[SocketAddr],
    attempt: Id,
    role: u8,
    key: mac::Key,
    fixture: bool,
    slot: u8,
    network: NetworkPin,
) -> ResultType<Proven> {
    if !network.current().await {
        return Err(NetworkChanged.into());
    }
    let local = socket.local_addr()?;
    if !local.is_ipv4()
        || local.ip().is_unspecified()
        || local.port() == 0
        || fixture != local.ip().is_loopback()
        || peers.is_empty()
        || peers.len() > MAX_CANDIDATES
    {
        bail!("invalid QUIC bound interface/candidates");
    }
    for p in peers {
        address(*p, fixture)?;
    }
    let mut states: Vec<_> = peers.iter().map(|a| PathState::new(*a)).collect();
    let deadline = Instant::now() + Duration::from_millis(if fixture { 900 } else { 2800 });
    let mut next_send = Instant::now();
    let seed =
        attempt_pacing_seed(&attempt) ^ (u64::from(role) << 8) ^ u64::from(slot);
    let mut outstanding: Vec<(Id, SocketAddr, Instant, u8)> = vec![];
    let mut learned = false;
    let mut preferred = None;
    let mut nominated = None;
    let mut complete_at = None;
    let mut sends = 0;
    let mut receive = 0;
    let mut icmp_errors=0u8;
    let mut cursor = 0;
    let mut data = [0u8; PROBE_MTU + 1];
    loop {
        let end = complete_at.unwrap_or(deadline);
        tokio::select! {
            biased;
            _=tokio::time::sleep_until(end)=>break,
            _=tokio::time::sleep_until(next_send),if sends<32=>{
                let i=nominated.or_else(||preferred.take()).unwrap_or_else(||{let i=cursor%states.len();cursor+=1;i});
                let dest=states[i].addr;let nonce=fresh();
                // The first authenticated small exchange opens the mapping.
                // Only then try the full Initial-sized proof, max four per path.
                let kind=if states[i].small()&&!states[i].proved()&&states[i].padded_tries<4{
                    states[i].padded_tries+=1;3
                }else{1};
                outstanding.push((nonce,dest,Instant::now(),kind));sends+=1;
                next_send=Instant::now()+paced_interval(sends,seed,fixture);
                let _=tokio::time::timeout_at(end,socket.send_to(&probe_frame(&key,&attempt,role,kind,&nonce),dest)).await;
            }
            result=socket.recv_from(&mut data)=>{
                let (n,from)=match result{Ok(v)=>v,Err(e) if retryable_candidate_icmp(&e,&mut icmp_errors)=>continue,Err(e)=>return Err(e.into())};
                receive+=1;if receive>128{bail!("QUIC receive budget");}
                if !peers.iter().any(|a|a.ip()==from.ip())||address(from,fixture).is_err(){continue;}
                let Some((kind,nonce))=probe_parse(&key,&attempt,3-role,&data[..n])else{continue;};
                let i=match states.iter().position(|s|s.addr==from){
                    Some(i)=>i,
                    None if !learned&&nominated.is_none()&&kind==1=>{
                        learned=true;let i=states.len();states.push(PathState::new(from));
                        preferred=Some(i);i
                    }
                    None=>continue,
                };
                if matches!(kind,1|3){
                    if kind==1{states[i].seen=true;}else{states[i].padded_seen=true;}
                    let _=tokio::time::timeout_at(end,socket.send_to(&probe_frame(&key,&attempt,role,kind+1,&nonce),from)).await;
                }else if let Some(j)=outstanding.iter().position(|(n,d,_,k)|*n==nonce&&*d==from&&*k+1==kind){
                    let (_,_,sent,k)=outstanding.swap_remove(j);
                    let elapsed=sent.elapsed();
                    let sample=if k==1{&mut states[i].rtt}else{&mut states[i].padded_rtt};
                    *sample=Some(sample.map_or(elapsed,|x|x.min(elapsed)));
                }
                if states[i].small()&&!states[i].proved()&&states[i].padded_tries<4&&nominated.is_none(){preferred=Some(i);}
                if states[i].proved()&&nominated.is_none(){
                    nominated=Some(i);complete_at=Some(deadline.min(Instant::now()+Duration::from_millis(if fixture{120}else{250})));
                }
            }
        }
    }
    if !fixture {
        hbb_common::log::info!(
            "ZZLink QUIC: peer proof candidates={} sent={} received={} learned={} small_verified={} mtu1200_verified={}",
            peers.len(),sends,receive,learned,states.iter().filter(|p|p.small()).count(),nominated.is_some()
        );
    }
    let state = nominated
        .map(|i| &states[i])
        .ok_or_else(|| anyhow!("QUIC bidirectional path not proved"))?;
    if !network.current().await {
        return Err(NetworkChanged.into());
    }
    Ok(Proven {
        socket,
        peer: state.addr,
        rtt: state.rtt.unwrap().max(state.padded_rtt.unwrap()),
        slot,
        network,
    })
}
fn roots(cert: CertificateDer<'static>) -> ResultType<rustls::RootCertStore> {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(cert)?;
    Ok(roots)
}
fn transport(rtt: Duration, multistream: bool,appflow:bool) -> Arc<quinn::TransportConfig> {
    let mut t = quinn::TransportConfig::default();
    t.initial_rtt(rtt.clamp(Duration::from_millis(50), Duration::from_millis(500)));
    // Transport idle maintenance covers initial-direct sessions too, where
    // the virtual stream's authenticated quality ping may not be present.
    // Quinn sends this only during inactivity; no change to the finite idle
    // timeout, pinned mTLS, migration policy or legacy transports.
    t.keep_alive_interval(Some(Duration::from_secs(5)));
    t.max_concurrent_bidi_streams((if multistream&&appflow{7u32}else if multistream{2u32}else{1u32}).into());
    t.max_concurrent_uni_streams(0u32.into());
    Arc::new(t)
}
fn client_cfg(
    local: Identity,
    remote: CertificateDer<'static>,
    rtt: Duration,
) -> ResultType<ClientConfig> {
    client_cfg_modes(local,remote,rtt,true,appflow_controller_enabled())
}
fn client_cfg_mode(local:Identity,remote:CertificateDer<'static>,rtt:Duration,multistream:bool)->ResultType<ClientConfig>{
    client_cfg_modes(local,remote,rtt,multistream,false)
}
fn client_cfg_modes(local:Identity,remote:CertificateDer<'static>,rtt:Duration,multistream:bool,appflow:bool)->ResultType<ClientConfig>{
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut cfg = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_root_certificates(roots(remote)?)
        .with_client_auth_cert(vec![local.cert], local.key.into())?;
    cfg.alpn_protocols = multistream::alpn_protocols(multistream,appflow);
    cfg.enable_early_data = false;
    let mut out = ClientConfig::new(Arc::new(QuicClientConfig::try_from(cfg)?));
    out.transport_config(transport(rtt,multistream,appflow));
    Ok(out)
}
fn server_cfg(
    local: Identity,
    remote: CertificateDer<'static>,
    rtt: Duration,
) -> ResultType<ServerConfig> {
    server_cfg_modes(local,remote,rtt,true,appflow_host_enabled())
}
fn server_cfg_mode(local:Identity,remote:CertificateDer<'static>,rtt:Duration,multistream:bool)->ResultType<ServerConfig>{
    server_cfg_modes(local,remote,rtt,multistream,false)
}
fn server_cfg_modes(local:Identity,remote:CertificateDer<'static>,rtt:Duration,multistream:bool,appflow:bool)->ResultType<ServerConfig>{
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let verify = rustls::server::WebPkiClientVerifier::builder_with_provider(
        Arc::new(roots(remote)?),
        provider.clone(),
    )
    .build()?;
    let mut cfg = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_client_cert_verifier(verify)
        .with_single_cert(vec![local.cert], local.key.into())?;
    cfg.alpn_protocols = multistream::alpn_protocols(multistream,appflow);
    cfg.max_early_data_size = 0;
    let mut out = ServerConfig::with_crypto(Arc::new(QuicServerConfig::try_from(cfg)?));
    out.migration(false);
    out.transport_config(transport(rtt,multistream,appflow));
    Ok(out)
}
// Distinguish transport-layer measurements from application message loss.
// No endpoint addresses, IDs, credentials, or packet contents are emitted.
fn wire_stats(conn: &Connection) -> tokio::task::JoinHandle<()> {
    let conn = conn.clone();
    tokio::spawn(async move {
        let mut previous = conn.stats();
        let mut tick = tokio::time::interval_at(
            Instant::now() + Duration::from_secs(10),
            Duration::from_secs(10),
        );
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _=conn.closed()=>break,
                _=tick.tick()=>{
                    let now=conn.stats();
                    let tx=now.udp_tx.bytes.saturating_sub(previous.udp_tx.bytes);
                    let rx=now.udp_rx.bytes.saturating_sub(previous.udp_rx.bytes);
                    let packets=now.path.sent_packets.saturating_sub(previous.path.sent_packets);
                    let losses=now.path.lost_packets.saturating_sub(previous.path.lost_packets);
                    let events=now.path.congestion_events.saturating_sub(previous.path.congestion_events);
                    // At least some real traffic; loss detection can lag the
                    // send window, so log counts, not a misleading percentage.
                    if tx>0||rx>0{
                        hbb_common::log::info!("ZZLink QUIC wire: rtt_ms={} cwnd_bytes={} udp_tx_bytes_10s={} udp_rx_bytes_10s={} sent_packets={} declared_lost_packets={} congestion_events={}",
                            now.path.rtt.as_millis(),now.path.cwnd,tx,rx,packets,losses,events);
                    }
                    previous=now;
                }
            }
        }
    })
}
struct Io {
    _endpoint: Endpoint,
    conn: Connection,
    tx: quinn::SendStream,
    rx: quinn::RecvStream,
    control: Option<FramedStream>,
    appflow:Option<appflow_lane::AppFlowLanes>,
    network_task: Option<tokio::task::JoinHandle<()>>,
    wire_stats_task: Option<tokio::task::JoinHandle<()>>,
}
impl Drop for Io {
    fn drop(&mut self) {
        if let Some(task) = self.network_task.take() {
            task.abort();
        }
        if let Some(task) = self.wire_stats_task.take() {
            task.abort();
        }
        self.conn.close(0u32.into(), b"owner closed");
    }
}
impl AsyncRead for Io {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        AsyncRead::poll_read(Pin::new(&mut self.rx), cx, buf)
    }
}
impl AsyncWrite for Io {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        AsyncWrite::poll_write(Pin::new(&mut self.tx), cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        AsyncWrite::poll_flush(Pin::new(&mut self.tx), cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        AsyncWrite::poll_shutdown(Pin::new(&mut self.tx), cx)
    }
}
/// Called only after the candidate is admitted by the existing authorized
/// owner. The optional control stream is bound to this very TLS connection;
/// no lookup by device ID or transcript, no global socket/side-channel table.
pub(super) fn take_control_stream(stream:&mut FramedStream)->Option<FramedStream>{
    if !stream.is_secured(){return None;}
    if let Some(io)=stream.downcast_transport_mut::<Io>(){return io.control.take();}
    #[cfg(any(test,feature="zzlink-ice-quic-experimental"))]
    if let Some(io)=stream.downcast_transport_mut::<ice_quic_lab::IceOwnedIo>(){
        return io.take_control();
    }
    None
}
/// Only an already secured, concrete QUIC carrier exposes its local
/// transport measurements. This clone is owned by the corresponding lane.
pub(super) fn measured_connection(stream:&mut FramedStream)->Option<Connection>{
    if !stream.is_secured(){return None;}
    if let Some(io)=stream.downcast_transport_mut::<Io>(){return Some(io.conn.clone());}
    #[cfg(any(test,feature="zzlink-ice-quic-experimental"))]
    if let Some(io)=stream.downcast_transport_mut::<ice_quic_lab::IceOwnedIo>(){return Some(io.connection());}
    None
}
pub(super) fn take_appflow_streams(stream:&mut FramedStream)->Option<appflow_lane::AppFlowLanes>{
    if !stream.is_secured(){return None;}
    if let Some(io)=stream.downcast_transport_mut::<Io>(){return io.appflow.take();}
    #[cfg(any(test,feature="zzlink-ice-quic-experimental"))]
    if let Some(io)=stream.downcast_transport_mut::<ice_quic_lab::IceOwnedIo>(){return io.take_appflow();}
    None
}/// Constructed only after signed offer, bidirectional proof, mutual TLS, exact
/// remote path check and channel binding. Not an ordinary incoming login.
pub(super) struct VerifiedLane {
    stream: Stream,
    transcript: Id,
    slot: u8,
}
impl VerifiedLane {
    fn family_ipv6(&self)->bool{
        matches!(&self.stream,Stream::Tcp(stream) if stream.local_addr().is_ipv6())
    }
    pub(super) fn parts(self) -> (Stream, Id) {
        (self.stream, self.transcript)
    }
}
async fn connect(
    path: Proven,
    local: Identity,
    remote: CertificateDer<'static>,
    session: Id,
    attempt: Id,
    controller: bool,
) -> ResultType<VerifiedLane> {
    if !path.network.current().await {
        return Err(NetworkChanged.into());
    }
    let before = path.socket.local_addr()?;
    let peer = path.peer;
    let expected_cert = remote.clone();
    let sock = path.socket.into_std()?;
    let (mut ep, cfg) = if controller {
        (
            Endpoint::new(
                EndpointConfig::default(),
                None,
                sock,
                Arc::new(quinn::TokioRuntime),
            )?,
            Some(client_cfg(local, remote, path.rtt)?),
        )
    } else {
        (
            Endpoint::new(
                EndpointConfig::default(),
                Some(server_cfg(local, remote, path.rtt)?),
                sock,
                Arc::new(quinn::TokioRuntime),
            )?,
            None,
        )
    };
    if ep.local_addr()? != before {
        bail!("QUIC socket changed");
    }
    let conn = if let Some(cfg) = cfg {
        ep.set_default_client_config(cfg);
        ep.connect(peer, "zzlink.localhost")?.await?
    } else {
        ep.accept()
            .await
            .ok_or_else(|| anyhow!("QUIC listener closed"))?
            .await?
    };
    let presented = conn
        .peer_identity()
        .ok_or_else(|| anyhow!("QUIC peer certificate missing"))?
        .downcast::<Vec<CertificateDer<'static>>>()
        .map_err(|_| anyhow!("QUIC peer certificate type"))?;
    if presented.len() != 1 || presented[0] != expected_cert {
        bail!("QUIC certificate pin mismatch");
    }
    if conn.remote_address() != peer {
        bail!("QUIC unproved route");
    }
    let mut ctx = session.to_vec();
    ctx.extend_from_slice(&attempt);
    ctx.push(path.slot);
    let mut exported = [0u8; 64];
    conn.export_keying_material(&mut exported, LABEL, &ctx)
        .map_err(|_| anyhow!("QUIC exporter failed"))?;
    let transcript: Id = exported[..32].try_into()?;
    let key = secretbox::Key(exported[32..].try_into()?);
    if transcript == [0; 32] {
        bail!("invalid QUIC transcript");
    }
    // A dedicated encrypted opening record wakes accept_bi; the owner proof
    // subsequently binds this real TLS channel to the original logical session.
    let (mut tx, mut rx) = if controller {
        conn.open_bi().await?
    } else {
        conn.accept_bi().await?
    };
    let control=multistream::bind_primary_and_control(
        &conn,&mut tx,&mut rx,session,attempt,transcript,controller,before,
    ).await?;
    let appflow=if multistream::negotiated_appflow(&conn)?{
        Some(appflow_lane::bind(&conn,session,attempt,transcript,controller,before).await?)
    }else{None};
    if !path.network.current().await {
        return Err(NetworkChanged.into());
    }
    let network_task = path.network.monitor(&conn);
    #[cfg(test)]
    {
        // A real TLS/exporter exchange necessarily transmitted packets.
        assert!(conn.stats().path.sent_packets > 0);
        assert!(conn.stats().udp_tx.bytes > 0);
    }
    let wire_stats_task = Some(wire_stats(&conn));
    let io = Io {
        _endpoint: ep,
        conn,
        tx,
        rx,
        control,
        appflow,
        network_task,
        wire_stats_task,
    };
    // Reuse proven byte framing, not the public TCP dial/login code. Route
    // classification belongs to the explicit candidate kind in owner dispatch.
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
        slot: path.slot,
    })
}

/// The exact encrypted owner channels are used for capability messages before
/// opening QUIC. Only the current real owner credentials and controller
/// signing key are accepted. This fixture cannot dial public endpoints.
#[cfg(test)]
pub(super) async fn fixture_exchange(
    a: &mut Stream,
    b: &mut Stream,
    controller: &Credentials,
    host: &Credentials,
    identity: &sign::SecretKey,
    expected: &sign::PublicKey,
    corrupt: bool,
) -> ResultType<(VerifiedLane, VerifiedLane)> {
    fixture_exchange_mode(
        a, b, controller, host, identity, expected, corrupt, false, false,
    )
    .await
}
#[cfg(test)]
pub(super) async fn fixture_exchange_mode(
    a: &mut Stream,
    b: &mut Stream,
    controller: &Credentials,
    host: &Credentials,
    identity: &sign::SecretKey,
    expected: &sign::PublicKey,
    corrupt: bool,
    controller_matrix: bool,
    host_matrix: bool,
) -> ResultType<(VerifiedLane, VerifiedLane)> {
    fixture_exchange_options(a,b,controller,host,identity,expected,corrupt,controller_matrix,host_matrix,None).await
}
#[cfg(test)]
async fn fixture_exchange_options(
    a:&mut Stream,b:&mut Stream,controller:&Credentials,host:&Credentials,
    identity:&sign::SecretKey,expected:&sign::PublicKey,corrupt:bool,
    controller_matrix:bool,host_matrix:bool,multi_egress:Option<bool>,
)->ResultType<(VerifiedLane,VerifiedLane)> {
    let matrix = controller_matrix && host_matrix;
    use base::message_proto::Message;
    use hbb_common::protobuf::Message as _;
    if !a.is_secured() || !b.is_secured() || controller.session != host.session {
        bail!("QUIC requires existing encrypted owner");
    }
    async fn local(
        dead: SocketAddr,
        controller: bool,
        matrix: bool,
        second_observed:Option<SocketAddr>,
    ) -> ResultType<Vec<CandidateSocket>> {
        // Test both role assignments: the controller's slot 0 or host's
        // slot 1 leaves from a third source IP not present in its offer.
        let differing=second_observed.is_some();
        let a = UdpSocket::bind(if differing&&controller{"127.0.0.3:0"}else{"127.0.0.1:0"}).await?;
        let b = UdpSocket::bind(if differing&&!controller{"127.0.0.3:0"}else{"127.0.0.1:0"}).await?;
        let addr = b.local_addr()?;
        let a_addr = a.local_addr()?;
        let network = NetworkPin::capture(true).await?;
        if matrix {
            return Ok(vec![
                CandidateSocket {
                    socket: a,
                    addresses: if controller {
                        if let Some(other)=second_observed{vec![dead,other]}else{vec![a_addr]}
                    }else{vec![dead]},
                    network: network.clone(),
                },
                CandidateSocket {
                    socket: b,
                    addresses: if !controller {
                        if let Some(other)=second_observed{vec![dead,other]}else{vec![addr]}
                    }else{vec![dead]},
                    network,
                },
            ]);
        }
        // Hold the silent advertised socket separately. First distinct
        // socket group cannot win; only the second has a real path.
        Ok(vec![
            CandidateSocket {
                socket: a,
                addresses: vec![dead],
                network: network.clone(),
            },
            CandidateSocket {
                socket: b,
                addresses: vec![dead, addr],
                network,
            },
        ])
    }
    fn as_msg(wire: Vec<u8>) -> Message {
        let mut misc = base::message_proto::Misc::new();
        misc.set_zzlink_owner_control(wire.into());
        let mut m = Message::new();
        m.set_misc(misc);
        m
    }
    async fn transfer(from: &mut Stream, to: &mut Stream, wire: Vec<u8>) -> ResultType<Vec<u8>> {
        from.send(&as_msg(wire)).await?;
        let msg = Message::parse_from_bytes(
            &to.next()
                .await
                .ok_or_else(|| anyhow!("QUIC owner closed"))??,
        )?;
        Ok(msg.misc().zzlink_owner_control().to_vec())
    }
    let dead_addr = if matrix { "127.0.0.2:0" } else { "127.0.0.1:0" };
    let dead_a = UdpSocket::bind(dead_addr).await?;
    let dead_b = UdpSocket::bind(dead_addr).await?;
    let addr_a = dead_a.local_addr()?;
    let addr_b = dead_b.local_addr()?;
    let extra=if multi_egress.is_some(){Some(UdpSocket::bind("127.0.0.1:0").await?)}else{None};
    let extra_addr=extra.as_ref().map(|s|s.local_addr()).transpose()?;
    timeout(TTL, async {
        let (offer_tx, mut offer_rx) = tokio::sync::mpsc::channel(2);
        let (answer_tx, mut answer_rx) = tokio::sync::mpsc::channel(2);
        let (to_host, mut from_controller) = tokio::sync::mpsc::channel::<Vec<u8>>(1);
        let (host_tx, mut host_rx) = tokio::sync::mpsc::channel(2);
        let (sync_tx, sync_rx) = tokio::sync::mpsc::channel::<Vec<u8>>(2);
        let controller_run = controller_path_with(
            controller,
            identity,
            |wire| {
                offer_tx
                    .try_send(wire)
                    .map_err(|_| anyhow!("fixture offer queue"))
            },
            &mut answer_rx,
            local(addr_a, true, matrix,if multi_egress==Some(true){extra_addr}else{None}),
            true,
            controller_matrix,
            None,
        );
        let host_run = async {
            let wire = from_controller
                .recv()
                .await
                .ok_or_else(|| anyhow!("fixture missing offer"))?;
            let offer = AuthorizedOffer(decode(host, 1, &wire, None, Some(expected), true)?);
            host_path_with(
                host,
                offer,
                |wire| {
                    host_tx
                        .try_send(wire)
                        .map_err(|_| anyhow!("fixture answer queue"))
                },
                sync_rx,
                local(addr_b, false, matrix,if multi_egress==Some(false){extra_addr}else{None}),
                true,
                matrix,
            )
            .await
        };
        let relay = async {
            let mut advertised_attempt = None;
            if controller_matrix {
                let request = offer_rx
                    .recv()
                    .await
                    .ok_or_else(|| anyhow!("matrix request missing"))?;
                let request = transfer(a, b, request).await?;
                // Old host ignores the extra owner frame, no added network wait.
                if host_matrix {
                    advertised_attempt = Some(matrix_request_attempt(host, expected, &request)?);
                }
            }
            let mut offer = offer_rx
                .recv()
                .await
                .ok_or_else(|| anyhow!("fixture missing offer"))?;
            if matrix {
                let decoded = decode(host, 1, &offer, None, Some(expected), true)?;
                assert_eq!(advertised_attempt, Some(decoded.attempt));
            }
            if corrupt {
                let n = offer.len() - 1;
                offer[n] ^= 1;
            }
            to_host
                .try_send(transfer(a, b, offer).await?)
                .map_err(|_| anyhow!("fixture host queue"))?;
            if matrix {
                let ack = host_rx
                    .recv()
                    .await
                    .ok_or_else(|| anyhow!("matrix ACK missing"))?;
                answer_tx
                    .try_send(transfer(b, a, ack).await?)
                    .map_err(|_| anyhow!("matrix ACK queue"))?;
            }
            let answer = host_rx
                .recv()
                .await
                .ok_or_else(|| anyhow!("fixture missing answer"))?;
            answer_tx
                .try_send(transfer(b, a, answer).await?)
                .map_err(|_| anyhow!("fixture controller queue"))?;
            let sync = offer_rx
                .recv()
                .await
                .ok_or_else(|| anyhow!("fixture missing sync"))?;
            sync_tx
                .try_send(transfer(a, b, sync).await?)
                .map_err(|_| anyhow!("fixture sync queue"))?;
            let ready = host_rx
                .recv()
                .await
                .ok_or_else(|| anyhow!("fixture missing path ready"))?;
            answer_tx
                .try_send(transfer(b, a, ready).await?)
                .map_err(|_| anyhow!("fixture ready queue"))?;
            let nomination = offer_rx
                .recv()
                .await
                .ok_or_else(|| anyhow!("fixture missing nomination"))?;
            sync_tx
                .try_send(transfer(a, b, nomination).await?)
                .map_err(|_| anyhow!("fixture nomination queue"))?;
            let ack = host_rx
                .recv()
                .await
                .ok_or_else(|| anyhow!("fixture missing nomination ack"))?;
            answer_tx
                .try_send(transfer(b, a, ack).await?)
                .map_err(|_| anyhow!("fixture ack queue"))?;

            Ok::<_, hbb_common::anyhow::Error>(())
        };
        let (a, b, ()) = tokio::try_join!(controller_run, host_run, relay)?;
        let expected_slot = if matrix { 0x81 } else { 1 };
        assert_eq!(a.slot, expected_slot);
        assert_eq!(b.slot, expected_slot);
        Ok((a, b))
    })
    .await?
}
#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature="zzlink-ice-quic-experimental")]
    #[test]
    fn new_authenticated_initial_session_has_bounded_overflow_when_shared_busy(){
        let shared=tokio::sync::Semaphore::new(8);
        let reserve=tokio::sync::Semaphore::new(2);
        let main=try_initial_permit(&shared,&reserve).unwrap();
        assert_eq!(shared.available_permits(),7);
        assert_eq!(reserve.available_permits(),2);
        let background:Vec<_>=(0..7).map(|_|shared.try_acquire().unwrap()).collect();
        assert!(shared.try_acquire().is_err());
        let a=try_initial_permit(&shared,&reserve).unwrap();
        let b=try_initial_permit(&shared,&reserve).unwrap();
        assert!(try_initial_permit(&shared,&reserve).is_err());
        drop(a);
        assert!(try_initial_permit(&shared,&reserve).is_ok());
        drop(b);drop(main);drop(background);
        assert_eq!(shared.available_permits(),8);
        assert_eq!(reserve.available_permits(),2);
        shared.close();
        assert!(try_initial_permit(&shared,&reserve).is_err());
        assert_eq!(reserve.available_permits(),2);
    }
    #[tokio::test]
    async fn experimental_quic_idle_keepalive_preserves_authenticated_connection(){
        async fn pair(keepalive:bool)->ResultType<(Endpoint,Endpoint,Connection,Connection)>{
            let c=Identity::new()?;
            let s=Identity::new()?;
            let (cc,sc)=(c.cert.clone(),s.cert.clone());
            let mut client=client_cfg_mode(c,sc,Duration::from_millis(60),false)?;
            let mut server=server_cfg_mode(s,cc,Duration::from_millis(60),false)?;
            // Same production transport builder. Scale only the test's finite
            // idle deadline to avoid a 30s regression; production 5s keepalive
            // remains exact. A/B differs only in whether keepalive is enabled.
            let mut trans=transport(Duration::from_millis(60),false,false);
            let cfg=Arc::get_mut(&mut trans).unwrap();
            cfg.max_idle_timeout(Some(Duration::from_secs(8).try_into()?));
            if !keepalive{cfg.keep_alive_interval(None);}
            client.transport_config(trans.clone());
            server.transport_config(trans);
            let mut ce=Endpoint::client("127.0.0.1:0".parse()?)?;
            ce.set_default_client_config(client);
            let se=Endpoint::server(server,"127.0.0.1:0".parse()?)?;
            let (c,s)=tokio::join!(
                ce.connect(se.local_addr()?,"zzlink.localhost")?,
                async{let conn=se.accept().await.ok_or_else(||anyhow!("listener closed"))?.await?; Ok::<_,hbb_common::anyhow::Error>(conn)}
            );
            Ok((ce,se,c?,s?))
        }
        let (base,improved)=tokio::join!(pair(false),pair(true));
        let (_bc,_bs,old,old_host)=base.unwrap();
        let (_nc,_ns,new,new_host)=improved.unwrap();
        // Keep the underlying connections and endpoints alive; do not send
        // application messages during the idle interval.
        tokio::time::sleep(Duration::from_secs(11)).await;
        assert!(old.close_reason().is_some()||old_host.close_reason().is_some());
        assert!(new.close_reason().is_none()&&new_host.close_reason().is_none());
        timeout(Duration::from_secs(3),async{
            let (mut tx,_)=new.open_bi().await.unwrap();
            tx.write_all(b"alive").await.unwrap();
            tx.finish().unwrap();
            let (_,mut rx)=new_host.accept_bi().await.unwrap();
            assert_eq!(rx.read_to_end(32).await.unwrap(),b"alive");
        }).await.unwrap();
        new.close(0u32.into(),b"done");
        new_host.close(0u32.into(),b"done");
    }
    async fn multiegress_matrix_real_quic_trial(controller_egress:bool){
        use hbb_common::tokio::net::{TcpListener,TcpStream};
        hbb_common::sodiumoxide::init().unwrap();
        let listener=TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr=listener.local_addr().unwrap();
        let(a,b)=tokio::join!(TcpStream::connect(addr),listener.accept());
        let a=a.unwrap();let b=b.unwrap().0;
        let aa=a.local_addr().unwrap();let bb=b.local_addr().unwrap();
        let mut a=Stream::Tcp(FramedStream::from(a,aa));let mut b=Stream::Tcp(FramedStream::from(b,bb));
        let key=secretbox::gen_key();let init=fresh();let resp=fresh();
        let transcript=KxTranscript{initiator_pk:&init,responder_pk:&resp,advertised:1,picked:1};
        a.set_negotiated_key(key.clone(),true,&transcript).unwrap();
        b.set_negotiated_key(key,false,&transcript).unwrap();
        let c=Credentials{session:fresh(),secret:mac::gen_key()};
        let h=Credentials{session:c.session,secret:c.secret.clone()};
        let(pk,sk)=sign::gen_keypair();
        let(x,y)=fixture_exchange_options(&mut a,&mut b,&c,&h,&sk,&pk,false,true,true,Some(controller_egress)).await.unwrap();
        let(mut x,tx)=x.parts();let(mut y,ty)=y.parts();
        assert_eq!(tx,ty);assert!(x.is_secured()&&y.is_secured());
        let data=vec![0x51;32*1024];let answer=vec![0xa7;16*1024];
        timeout(Duration::from_secs(3),async{
            x.send_raw(data.clone()).await.unwrap();
            assert_eq!(&y.next().await.unwrap().unwrap()[..],&data[..]);
            y.send_raw(answer.clone()).await.unwrap();
            assert_eq!(&x.next().await.unwrap().unwrap()[..],&answer[..]);
        }).await.unwrap();
    }
    #[tokio::test]
    async fn multiegress_matrix_real_quic_mutual_tls_and_payload(){
        multiegress_matrix_real_quic_trial(false).await;
        multiegress_matrix_real_quic_trial(true).await;
    }
    #[tokio::test]
    async fn parallel_preparation_overlap_and_cancellation_are_real() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let t = Instant::now();
        let attempt = fresh();
        let p = MatrixPreparation::with_gather_fixture(attempt, async {
            tokio::time::sleep(Duration::from_millis(260)).await;
            Ok(vec![])
        });
        tokio::time::sleep(Duration::from_millis(260)).await;
        assert!(p.matches(attempt));
        assert!(!p.matches(fresh()));
        p.take().await.unwrap();
        assert!(
            t.elapsed() < Duration::from_millis(440),
            "parallel gather failed to overlap"
        );
        struct Guard(Arc<AtomicBool>);
        impl Drop for Guard {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Release);
            }
        }
        let dropped = Arc::new(AtomicBool::new(false));
        let d = dropped.clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        let p = MatrixPreparation::with_gather_fixture(fresh(), async move {
            let _guard = Guard(d);
            let _ = tx.send(());
            std::future::pending::<ResultType<Vec<CandidateSocket>>>().await
        });
        rx.await.unwrap();
        let wait = tokio::spawn(p.take());
        wait.abort();
        let _ = wait.await;
        tokio::time::timeout(Duration::from_secs(1), async {
            while !dropped.load(Ordering::Acquire) {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
    }
    #[tokio::test]
    async fn matrix_capability_requires_exact_fresh_authenticated_ack() {
        hbb_common::sodiumoxide::init().unwrap();
        let creds = Credentials {
            session: fresh(),
            secret: mac::gen_key(),
        };
        let attempt = fresh();
        let old = fresh();
        let (pk, sk) = sign::gen_keypair();
        let request = matrix_request_frame(&creds, attempt, &sk).unwrap();
        assert_eq!(
            matrix_request_attempt(&creds, &pk, &request).unwrap(),
            attempt
        );
        let (wrong, _) = sign::gen_keypair();
        assert!(matrix_request_attempt(&creds, &wrong, &request).is_err());
        let (mut bad, valid) = (
            path_frame(&creds, attempt, MATRIX_ACK, &[]).unwrap(),
            path_frame(&creds, attempt, MATRIX_ACK, &[]).unwrap(),
        );
        *bad.last_mut().unwrap() ^= 1;
        let fake_answer = path_frame(&creds, attempt, PATH_ACK, &[0]).unwrap();
        let mut answer = fake_answer;
        answer[DOMAIN.len()] = 2;
        let (tx, mut rx) = tokio::sync::mpsc::channel(5);
        tx.send(path_frame(&creds, old, MATRIX_ACK, &[]).unwrap())
            .await
            .unwrap();
        tx.send(bad.clone()).await.unwrap();
        tx.send(answer.clone()).await.unwrap();
        assert!(!next_answer(&mut rx, &creds, attempt, true).await.unwrap().1);
        tx.send(valid.clone()).await.unwrap();
        tx.send(answer.clone()).await.unwrap();
        assert!(next_answer(&mut rx, &creds, attempt, true).await.unwrap().1);
        tx.send(valid).await.unwrap();
        tx.send(answer).await.unwrap();
        assert!(
            !next_answer(&mut rx, &creds, attempt, false)
                .await
                .unwrap()
                .1
        );
        let mut tampered = request;
        *tampered.last_mut().unwrap() ^= 1;
        assert!(matrix_request_attempt(&creds, &pk, &tampered).is_err());
        assert_eq!(matrix::choose([10, 0, 0, 0], [0, 10, 0, 0], 20), None);
        assert_eq!(matrix::choose([0, 20, 30, 0], [0, 25, 40, 0], 20), Some(1));
    }
    #[tokio::test]
    async fn delayed_previous_attempt_control_cannot_poison_fresh_nomination() {
        hbb_common::sodiumoxide::init().unwrap();
        let creds = Credentials {
            session: fresh(),
            secret: mac::gen_key(),
        };
        let old = fresh();
        let current = fresh();
        let (tx, mut rx) = tokio::sync::mpsc::channel(4);
        tx.send(path_frame(&creds, old, PATH_READY, &ready_wire([21, 0])).unwrap())
            .await
            .unwrap();
        tx.send(path_frame(&creds, current, PATH_READY, &ready_wire([0, 40])).unwrap())
            .await
            .unwrap();
        let msg = next_control(
            &mut rx,
            &creds,
            current,
            PATH_READY,
            Duration::from_millis(100),
        )
        .await
        .unwrap();
        assert_eq!(
            ready_read(verify_path(&creds, current, PATH_READY, &msg).unwrap()).unwrap(),
            [0, 40]
        );
    }
    #[tokio::test]
    async fn small_packets_alone_cannot_nominate_a_real_quic_socket() {
        hbb_common::sodiumoxide::init().unwrap();
        use std::sync::atomic::{AtomicUsize, Ordering};
        let a = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let b = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let aa = a.local_addr().unwrap();
        let ba = b.local_addr().unwrap();
        let attempt = fresh();
        let key = mac::gen_key();
        let peer_key = key.clone();
        let small = Arc::new(AtomicUsize::new(0));
        let big = Arc::new(AtomicUsize::new(0));
        let (sc, bc) = (small.clone(), big.clone());
        let peer = tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_millis(50));
            let mut buf = [0; PROBE_MTU + 1];
            loop {
                tokio::select! {
                    _=tick.tick()=>{let _=b.send_to(&probe_frame(&peer_key,&attempt,2,1,&fresh()),aa).await;},
                    packet=b.recv_from(&mut buf)=>{
                        let Ok((n,from))=packet else{break;};if from!=aa{continue;}
                        if let Some((kind,nonce))=probe_parse(&peer_key,&attempt,1,&buf[..n]){
                            if kind==1{sc.fetch_add(1,Ordering::Relaxed);let _=b.send_to(&probe_frame(&peer_key,&attempt,2,2,&nonce),aa).await;}
                            if kind==3{bc.fetch_add(1,Ordering::Relaxed);} // actual 1200B received but path model rejects it
                        }
                    }
                }
            }
        });
        let result = prove(
            a,
            &[ba],
            attempt,
            1,
            key,
            true,
            0,
            NetworkPin::capture(true).await.unwrap(),
        )
        .await;
        peer.abort();
        assert!(small.load(Ordering::Relaxed) > 0);
        assert!(big.load(Ordering::Relaxed) > 0);
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn first_padded_probe_loss_is_recovered_without_new_socket() {
        hbb_common::sodiumoxide::init().unwrap();
        use std::sync::atomic::{AtomicUsize, Ordering};
        let a = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let b = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let aa = a.local_addr().unwrap();
        let ba = b.local_addr().unwrap();
        let attempt = fresh();
        let key = mac::gen_key();
        let peer_key = key.clone();
        let dropped = Arc::new(AtomicUsize::new(0));
        let large = dropped.clone();
        let peer = tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_millis(45));
            let mut buf = [0; PROBE_MTU + 1];
            loop {
                tokio::select! {
                    _=tick.tick()=>{
                        let kind=if large.load(Ordering::Relaxed)>=2{3}else{1};
                        let _=b.send_to(&probe_frame(&peer_key,&attempt,2,kind,&fresh()),aa).await;
                    }
                    packet=b.recv_from(&mut buf)=>{
                        let Ok((n,from))=packet else{break;};if from!=aa{continue;}
                        if let Some((kind,nonce))=probe_parse(&peer_key,&attempt,1,&buf[..n]){
                            if kind==1 || (kind==3 && large.fetch_add(1,Ordering::Relaxed)>0){
                                let _=b.send_to(&probe_frame(&peer_key,&attempt,2,kind+1,&nonce),aa).await;
                            }
                        }
                    }
                }
            }
        });
        let path = prove(
            a,
            &[ba],
            attempt,
            1,
            key,
            true,
            0,
            NetworkPin::capture(true).await.unwrap(),
        )
        .await
        .unwrap();
        peer.abort();
        assert!(dropped.load(Ordering::Relaxed) >= 2);
        assert_eq!(path.peer, ba);
        assert_eq!(path.socket.local_addr().unwrap(), aa);
    }
    #[test]
    fn joint_nomination_never_crosses_unproved_socket_pairs_or_bad_quality() {
        assert_eq!(choose_slot([30, 0], [0, 20], 50), None);
        assert_eq!(choose_slot([0, 35], [22, 40], 50), Some(1));
        assert_eq!(choose_slot([85, 25], [80, 30], 50), Some(1));
        assert_eq!(choose_slot([300, 320], [290, 310], 60), None);
        assert_eq!(choose_slot([150, 0], [160, 0], 0), Some(0)); // unknown relay metric
        assert_eq!(ready_read(&ready_wire([25, 70])).unwrap(), [25, 70]);
        let creds = Credentials {
            session: fresh(),
            secret: mac::gen_key(),
        };
        let attempt = fresh();
        let frame = path_frame(&creds, attempt, PATH_NOMINATE, &[1]).unwrap();
        assert_eq!(
            verify_path(&creds, attempt, PATH_NOMINATE, &frame).unwrap(),
            [1]
        );
        assert!(verify_path(&creds, attempt, PATH_ACK, &frame).is_err());
        assert!(verify_path(&creds, fresh(), PATH_NOMINATE, &frame).is_err());
        let v: Vec<_> = (1..=32)
            .map(|i| paced_interval(i, 13, false).as_millis())
            .collect();
        assert!(v.iter().all(|x| *x >= 44 && *x <= 156));
        assert_ne!(
            v,
            (1..=32)
                .map(|i| paced_interval(i, 77, false).as_millis())
                .collect::<Vec<_>>()
        );
    }
    #[test]
    fn quic_offer_requires_active_owner_role_and_signature() {
        hbb_common::sodiumoxide::init().unwrap();
        let creds = Credentials {
            session: fresh(),
            secret: mac::gen_key(),
        };
        let (pk, sk) = sign::gen_keypair();
        let (wrong, _) = sign::gen_keypair();
        let desc = Description {
            attempt: fresh(),
            preparation_ms: 0,
            addresses: vec![CandidateAddress {
                slot: 0,
                addr: "127.0.0.1:12345".parse().unwrap(),
            }],
            cert: Identity::new().unwrap().cert,
        };
        let multiple = Description {
            addresses: vec![
                CandidateAddress {
                    slot: 0,
                    addr: "127.0.0.1:12345".parse().unwrap(),
                },
                CandidateAddress {
                    slot: 1,
                    addr: "127.0.0.1:12346".parse().unwrap(),
                },
            ],
            ..desc.clone()
        };
        let multi_frame = encode(&creds, 1, &multiple, Some(&sk), true).unwrap();
        assert_eq!(
            decode(&creds, 1, &multi_frame, Some(desc.attempt), Some(&pk), true)
                .unwrap()
                .addresses,
            multiple.addresses
        );
        let duplicate = Description {
            addresses: vec![desc.addresses[0]; 2],
            ..desc.clone()
        };
        assert!(encode(&creds, 1, &duplicate, Some(&sk), true).is_err());
        let too_many = Description {
            addresses: vec![desc.addresses[0]; 5],
            ..desc.clone()
        };
        assert!(encode(&creds, 1, &too_many, Some(&sk), true).is_err());
        let sync = sync_frame(&creds, desc.attempt);
        assert!(verify_sync(&creds, desc.attempt, &sync).is_ok());
        assert!(verify_sync(&creds, fresh(), &sync).is_err());
        let mut bad_sync = sync;
        let last = bad_sync.len() - 1;
        bad_sync[last] ^= 1;
        assert!(verify_sync(&creds, desc.attempt, &bad_sync).is_err());
        let frame = encode(&creds, 1, &desc, Some(&sk), true).unwrap();
        assert!(decode(&creds, 1, &frame, Some(desc.attempt), Some(&pk), true).is_ok());
        assert!(decode(&creds, 1, &frame, Some(fresh()), Some(&pk), true).is_err());
        assert!(decode(&creds, 1, &frame, None, Some(&wrong), true).is_err());
        assert!(decode(&creds, 2, &frame, None, None, true).is_err());
        assert!(decode(&creds, 1, &frame[..frame.len() - 1], None, Some(&pk), true).is_err());
        let mut bad = frame.clone();
        bad[OFFER_HEAD] ^= 1;
        assert!(decode(&creds, 1, &bad, None, Some(&pk), true).is_err());
        let other = Credentials {
            session: creds.session,
            secret: mac::gen_key(),
        };
        assert!(decode(&other, 1, &frame, None, Some(&pk), true).is_err());
        let public = Description {
            addresses: vec![CandidateAddress {
                slot: 0,
                addr: "192.0.2.1:12345".parse().unwrap(),
            }],
            ..desc
        };
        assert!(encode(&creds, 1, &public, Some(&sk), true).is_err());
    }
}

// No public listener or rendezvous protocol change. Discovery uses only already
// configured STUN destinations, and at most four observed public IPv4 endpoints. The original discovery socket moves through probe into QUIC.
struct CandidateSocket {
    socket: UdpSocket,
    addresses: Vec<SocketAddr>,
    network: NetworkPin,
}
fn describe(slots: &[CandidateSocket]) -> Vec<CandidateAddress> {
    slots
        .iter()
        .enumerate()
        .flat_map(|(i, s)| {
            s.addresses.iter().map(move |a| CandidateAddress {
                slot: i as u8,
                addr: *a,
            })
        })
        .collect()
}
async fn prove_slots(
    slots: Vec<CandidateSocket>,
    remote: &Description,
    creds: &Credentials,
    role: u8,
    fixture: bool,
) -> ResultType<[Option<Proven>; MAX_SOCKETS]> {
    let pin = slots.first().map(|s| s.network.clone());
    async fn one(
        local: Option<CandidateSocket>,
        remote: &Description,
        creds: &Credentials,
        role: u8,
        fixture: bool,
        slot: u8,
    ) -> Option<Proven> {
        let local = local?;
        let candidates: Vec<_> = remote
            .addresses
            .iter()
            .filter(|a| a.slot == slot)
            .map(|a| a.addr)
            .collect();
        if candidates.is_empty() {
            return None;
        }
        prove(
            local.socket,
            &candidates,
            remote.attempt,
            role,
            probe_key(creds, &remote.attempt, slot),
            fixture,
            slot,
            local.network,
        )
        .await
        .ok()
    }
    let mut iter = slots.into_iter();
    let (a, b) = tokio::join!(
        one(iter.next(), remote, creds, role, fixture, 0),
        one(iter.next(), remote, creds, role, fixture, 1)
    );
    if let Some(pin) = pin {
        if !pin.current().await {
            return Err(NetworkChanged.into());
        }
    }
    Ok([a, b])
}
/// Resolve only the existing configured STUN destinations, concurrently
/// with the same per-destination deadline and list-order preference.
/// Returning one address per configured destination preserves the current
/// probe budget and does not add any third-party endpoints.
async fn resolve_matrix_stun<F, Fut>(names: Vec<String>, resolve: F)
    -> (Vec<SocketAddr>, usize, usize)
where
    F: Fn(String) -> Fut,
    Fut: std::future::Future<Output = ResultType<Vec<SocketAddr>>>,
{
    use super::candidate_discovery_lab::public_address;
    let results = hbb_common::futures::future::join_all(
        names.into_iter().take(4).map(|name| timeout(Duration::from_millis(500), resolve(name)))
    ).await;
    let mut endpoints = Vec::new();
    let mut unavailable = 0;
    let mut filtered = 0;
    for result in results {
        match result {
            Ok(Ok(addrs)) => {
                if let Some(addr) = addrs.into_iter().find(|a| a.is_ipv4() && public_address(*a)) {
                    if !endpoints.contains(&addr) { endpoints.push(addr); }
                } else { filtered += 1; }
            }
            _ => unavailable += 1,
        }
    }
    (endpoints, unavailable, filtered)
}

// Positive observation only: repeated mapping from more than one
// configured STUN responder may be a useful first-slot tie preference.
// It is not a NAT-type determination and never removes another socket
// or overrides real authenticated path/RTT nomination.
fn mapping_rank(pattern:super::candidate_discovery_lab::Pattern,responses:usize)->u8{
    use super::candidate_discovery_lab::Pattern;
    u8::from(pattern==Pattern::SameObservedMapping&&responses>=2)
}
async fn gather_public() -> ResultType<Vec<CandidateSocket>> {
    use super::candidate_discovery_lab::gather;
    let pin = NetworkPin::capture(false).await?;
    let started = Instant::now();
    let names = hbb_common::webrtc::WebRTCStream::configured_udp_stun_servers()
        .into_iter().take(4).collect::<Vec<_>>();
    let configured = names.len();
    let (endpoints, unavailable, filtered) = resolve_matrix_stun(names, |name| pin.resolve_v4(name)).await;
    hbb_common::log::info!(
        "ZZLink QUIC: matrix DNS configured={} approved={} unavailable={} filtered={} elapsed_ms={}",
        configured, endpoints.len(), unavailable, filtered, started.elapsed().as_millis()
    );
    if !pin.current().await {
        return Err(NetworkChanged.into());
    }
    if endpoints.is_empty() { bail!("no approved IPv4 STUN"); }
    // Route lookup is local (UDP connect sends no packet). A single
    // unreachable configured destination must not discard other approved
    // candidates. Keep the original primary route whenever it is usable.
    let mut interface = None;
    for server in &endpoints {
        let route = UdpSocket::bind("0.0.0.0:0").await?;
        pin.bind(&route)?;
        if route.connect(*server).await.is_ok() {
            let ip = route.local_addr()?.ip();
            if !ip.is_unspecified() { interface = Some(ip); break; }
        }
    }
    let interface = interface.ok_or_else(|| anyhow!("no approved IPv4 STUN route"))?;
    if !pin.current().await {
        return Err(NetworkChanged.into());
    }
    async fn one(
        interface: std::net::IpAddr,
        pin: NetworkPin,
        endpoints: &[SocketAddr],
    ) -> ResultType<(CandidateSocket,u8)> {
        let socket = UdpSocket::bind(SocketAddr::new(interface, 0)).await?;
        pin.bind(&socket)?;
        let started = Instant::now();
        let disc = gather(socket, endpoints, Duration::from_millis(1500), false).await?;
        let mut mappings = Vec::new();
        for observation in &disc.observations {
            address(observation.mapped, false)?;
            if !mappings.contains(&observation.mapped) {
                mappings.push(observation.mapped);
            }
        }
        mappings.sort_by_key(|a| {
            std::cmp::Reverse(disc.observations.iter().filter(|o| o.mapped == *a).count())
        });
        mappings.truncate(MAX_CANDIDATES);
        hbb_common::log::info!(
            "ZZLink QUIC: matrix STUN approved={} responses={} distinct={} elapsed_ms={}",
            endpoints.len(), disc.observations.len(), mappings.len(), started.elapsed().as_millis()
        );
        if mappings.is_empty() {
            bail!("no STUN mapping");
        }
        if !pin.current().await {
            return Err(NetworkChanged.into());
        }
        let rank=mapping_rank(disc.pattern,disc.observations.len());
        Ok((CandidateSocket{
            socket:disc.socket,addresses:mappings,network:pin,
        },rank))
    }
    let (a, b) = tokio::join!(
        one(interface, pin.clone(), &endpoints),
        one(interface, pin.clone(), &endpoints)
    );
    if !pin.current().await {
        return Err(NetworkChanged.into());
    }
    let mut observed:Vec<_>=[a,b].into_iter().filter_map(Result::ok).collect();
    // Stable sort preserves original ordering on equal evidence. Both
    // sockets and all previous candidate addresses are retained.
    observed.sort_by_key(|(_,rank)|std::cmp::Reverse(*rank));
    let slots:Vec<_>=observed.into_iter().map(|(socket,_)| socket).collect();
    if slots.is_empty() {
        bail!("no approved QUIC socket mappings");
    }
    hbb_common::log::info!(
        "ZZLink QUIC: independently gathered socket count={}",
        slots.len()
    );
    Ok(slots)
}
lazy_static::lazy_static! {
    static ref QUIC_ATTEMPTS:tokio::sync::Semaphore=tokio::sync::Semaphore::new(8);
    static ref MATRIX_PREPARATIONS:tokio::sync::Semaphore=tokio::sync::Semaphore::new(8);
    // Keep the eight existing attempt slots intact. Two bounded overflow
    // permits are only for newly authenticated initial invitations, never
    // long-running background retries or preparation. This avoids a cold
    // start being rejected solely because unrelated owners are probing.
    #[cfg(feature="zzlink-ice-quic-experimental")]
    static ref INITIAL_RESERVE:tokio::sync::Semaphore=tokio::sync::Semaphore::new(2);
}
#[cfg(feature="zzlink-ice-quic-experimental")]
fn try_initial_permit<'a>(
    shared:&'a tokio::sync::Semaphore,reserve:&'a tokio::sync::Semaphore
)->Result<tokio::sync::SemaphorePermit<'a>,tokio::sync::TryAcquireError>{
    match shared.try_acquire(){
        Ok(permit)=>Ok(permit),
        Err(tokio::sync::TryAcquireError::NoPermits)=>reserve.try_acquire(),
        Err(error)=>Err(error),
    }
}
/// One bounded preparation per authenticated current owner. Drop aborts
/// outstanding work on session loss; no process-wide socket or DNS changes.
pub(super) struct MatrixPreparation {
    attempt: Id,
    started: Instant,
    task: Option<tokio::task::JoinHandle<ResultType<Vec<CandidateSocket>>>>,
}
impl MatrixPreparation {
    pub(super) fn start(attempt: Id) -> Self {
        let task = tokio::spawn(async {
            let _permit = MATRIX_PREPARATIONS
                .try_acquire()
                .map_err(|_| anyhow!("QUIC prepare busy"))?;
            gather_public().await
        });
        Self {
            attempt,
            started: Instant::now(),
            task: Some(task),
        }
    }
    #[cfg(test)]
    fn with_gather_fixture(
        attempt: Id,
        gather: impl std::future::Future<Output = ResultType<Vec<CandidateSocket>>> + Send + 'static,
    ) -> Self {
        Self {
            attempt,
            started: Instant::now(),
            task: Some(tokio::spawn(gather)),
        }
    }
    pub(super) fn matches(&self, attempt: Id) -> bool {
        self.attempt == attempt && self.started.elapsed() < Duration::from_secs(5)
    }
    async fn take(mut self) -> ResultType<Vec<CandidateSocket>> {
        // Borrow the JoinHandle: cancellation drops self, whose Drop aborts
        // the still-running gather instead of detaching it.
        let result = self
            .task
            .as_mut()
            .ok_or_else(|| anyhow!("QUIC prepare missing"))?
            .await??;
        self.task.take();
        for slot in &result {
            if !slot.network.current().await {
                return Err(NetworkChanged.into());
            }
        }
        Ok(result)
    }
}
impl Drop for MatrixPreparation {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}
/// Host validates the controller's exact existing owner before gathering any
/// candidate. A single attempt is consumed by its owner, not by an external ID.
pub(super) struct AuthorizedOffer(Description);
impl AuthorizedOffer {
    pub(super) fn attempt(&self) -> Id {
        self.0.attempt
    }
}
pub(super) fn authorize_offer(
    creds: &Credentials,
    expected: &sign::PublicKey,
    data: &[u8],
) -> ResultType<AuthorizedOffer> {
    Ok(AuthorizedOffer(decode(
        creds,
        1,
        data,
        None,
        Some(expected),
        false,
    )?))
}
pub(super) async fn host_path(
    creds: &Credentials,
    offer: AuthorizedOffer,
    send: impl FnMut(Vec<u8>) -> ResultType<()>,
    incoming: tokio::sync::mpsc::Receiver<Vec<u8>>,
    matrix: bool,
    prepared: Option<MatrixPreparation>,
) -> ResultType<VerifiedLane> {
    let gather = async move {
        if let Some(p) = prepared {
            match p.take().await {
                Ok(slots) => {
                    hbb_common::log::info!(
                        "ZZLink QUIC matrix: parallel candidate preparation reused"
                    );
                    return Ok(slots);
                }
                Err(e) if e.is::<NetworkChanged>() => return Err(e),
                Err(_) => {}
            }
        }
        gather_public().await
    };
    host_path_with(creds, offer, send, incoming, gather, false, matrix).await
}
async fn host_path_with(
    creds: &Credentials,
    offer: AuthorizedOffer,
    mut send: impl FnMut(Vec<u8>) -> ResultType<()>,
    mut incoming: tokio::sync::mpsc::Receiver<Vec<u8>>,
    gather: impl std::future::Future<Output = ResultType<Vec<CandidateSocket>>>,
    fixture: bool,
    matrix: bool,
) -> ResultType<VerifiedLane> {
    let _permit = QUIC_ATTEMPTS
        .try_acquire()
        .map_err(|_| anyhow!("QUIC attempt budget busy"))?;
    let remote = offer.0;
    let started = Instant::now();
    let slots = gather.await?;
    let local = Identity::new()?;
    let desc = Description {
        attempt: remote.attempt,
        preparation_ms: started.elapsed().as_millis().min(5000) as u16,
        addresses: describe(&slots),
        cert: local.cert.clone(),
    };
    if matrix {
        send(path_frame(creds, remote.attempt, MATRIX_ACK, &[])?)?;
    }
    send(encode(creds, 2, &desc, None, fixture)?)?;
    let sync = next_control(
        &mut incoming,
        creds,
        remote.attempt,
        3,
        Duration::from_secs(4),
    )
    .await?;
    verify_sync(creds, remote.attempt, &sync)?;
    if matrix {
        let proved = matrix::prove(slots, &remote, creds, 2, fixture).await?;
        let values = proved.samples();
        send(path_frame(
            creds,
            remote.attempt,
            MATRIX_READY,
            &matrix::encode_ready(values),
        )?)?;
        if values == [0; matrix::PAIRS] {
            bail!("no verified QUIC matrix pair");
        }
        let nomination = proved.wait_for_control(creds,remote.attempt,next_control(
            &mut incoming,
            creds,
            remote.attempt,
            PATH_NOMINATE,
            Duration::from_secs(4),
        )).await?;
        let chosen = verify_path(creds, remote.attempt, PATH_NOMINATE, &nomination)?[0] as usize;
        let path = proved.take(chosen)?;
        send(path_frame(
            creds,
            remote.attempt,
            PATH_ACK,
            &[chosen as u8],
        )?)?;
        return connect(
            path,
            local,
            remote.cert,
            creds.session,
            remote.attempt,
            false,
        )
        .await;
    }
    let mut proved = prove_slots(slots, &remote, creds, 2, fixture).await?;
    let values = samples(&proved);
    send(path_frame(
        creds,
        remote.attempt,
        PATH_READY,
        &ready_wire(values),
    )?)?;
    if values == [0; MAX_SOCKETS] {
        bail!("no verified QUIC slot");
    }
    let nomination = next_control(
        &mut incoming,
        creds,
        remote.attempt,
        PATH_NOMINATE,
        Duration::from_secs(4),
    )
    .await?;
    let chosen = verify_path(creds, remote.attempt, PATH_NOMINATE, &nomination)?[0] as usize;
    let path = proved
        .get_mut(chosen)
        .and_then(Option::take)
        .ok_or_else(|| anyhow!("unverified QUIC slot nomination"))?;
    send(path_frame(
        creds,
        remote.attempt,
        PATH_ACK,
        &[chosen as u8],
    )?)?;
    connect(
        path,
        local,
        remote.cert,
        creds.session,
        remote.attempt,
        false,
    )
    .await
}
pub(super) async fn controller_path(
    creds: &Credentials,
    identity: &sign::SecretKey,
    send: impl FnMut(Vec<u8>) -> ResultType<()>,
    incoming: &mut tokio::sync::mpsc::Receiver<Vec<u8>>,
) -> ResultType<VerifiedLane> {
    controller_path_with(
        creds,
        identity,
        send,
        incoming,
        gather_public(),
        false,
        true,
        None,
    )
    .await
}
pub(super) fn controller_round_limit()->u8{
    #[cfg(feature="zzlink-ice-quic-experimental")]
    if ice_scope(){return 3;}
    2
}
pub(super) fn controller_round_timeout(round:u8)->Duration{
    Duration::from_secs(if round==3&&controller_round_limit()==3{33}else{16})
}
// Preserve the original first cycle and all three modes. On subsequent
// cycles alternate which independent technique wins the first fresh NAT
// mapping window, instead of repeating the same failed order forever.
fn mode_for_round(round:u8,cycle:u64,ice_available:bool)->u8 {
    if ice_available&&cycle%2==1 {
        match round {1=>2,2=>1,_=>round}
    }else{round}
}
fn planned_mode(round:u8,cycle:u64,ice_available:bool,preferred:Option<u8>)->u8{
    if ice_available&&cycle>0{
        if let Some(first)=preferred.filter(|m|matches!(m,1|2)){
            return match round{1=>first,2=>3-first,_=>round};
        }
    }
    mode_for_round(round,cycle,ice_available)
}
pub(super) async fn controller_path_mode(
    creds:&Credentials,identity:&sign::SecretKey,
    #[allow(unused_mut)] mut send:impl FnMut(Vec<u8>)->ResultType<()>,
    incoming:&mut tokio::sync::mpsc::Receiver<Vec<u8>>,
    #[allow(unused_variables)] round:u8,
    cycle:u64,
    preferred:Option<u8>,
)->ResultType<(VerifiedLane,u8,bool)>{
    #[cfg(feature="zzlink-ice-quic-experimental")]
    let ice_available=ice_scope();
    #[cfg(not(feature="zzlink-ice-quic-experimental"))]
    let ice_available=false;
    let mode=planned_mode(round,cycle,ice_available,preferred);
    hbb_common::log::info!("ZZLink QUIC: candidate technique={} cycle={} round={}",
        if ice_available&&mode==1{"short-ice"}else if ice_available&&mode==3{"extended-ice"}else{"matrix"},cycle,round);
    #[cfg(feature="zzlink-ice-quic-experimental")]
    if matches!(mode,1|3) && ice_available{
        if let Some(lane)=ice_controller_path(creds,identity,&mut send,incoming,mode==3,Some(cycle_attempt(creds,cycle))).await?{
            let ipv6=lane.family_ipv6();
            return Ok((lane,mode,ipv6));
        }
        if mode==3{bail!("extended ICE QUIC capability unavailable");}
    }
    let lane=if cycle==0{controller_path(creds,identity,send,incoming).await?}
        else{controller_path_with(creds,identity,send,incoming,gather_public(),false,true,Some(cycle_attempt(creds,cycle))).await?};
    let ipv6=lane.family_ipv6();
    Ok((lane,2,ipv6))
}
#[derive(Debug)]
pub(super) struct EmptyMatrix;
impl std::fmt::Display for EmptyMatrix {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("neither peer verified a QUIC matrix pair")
    }
}
impl std::error::Error for EmptyMatrix {}

fn verified_matrix_ready(
    creds: &Credentials, attempt: Id, ready: &[u8], local: [u16; matrix::PAIRS],
) -> ResultType<[u16; matrix::PAIRS]> {
    let remote = matrix::decode_ready(verify_path(creds, attempt, MATRIX_READY, ready)?)?;
    // An authenticated empty READY ends the host worker without nomination.
    // A missing READY or asymmetric proof must keep the ordinary cooldown.
    if remote == [0; matrix::PAIRS] && local == [0; matrix::PAIRS] {
        bail!(EmptyMatrix);
    }
    Ok(remote)
}

async fn controller_path_with(
    creds: &Credentials,
    identity: &sign::SecretKey,
    mut send: impl FnMut(Vec<u8>) -> ResultType<()>,
    incoming: &mut tokio::sync::mpsc::Receiver<Vec<u8>>,
    gather: impl std::future::Future<Output = ResultType<Vec<CandidateSocket>>>,
    fixture: bool,
    matrix: bool,
    attempt: Option<Id>,
) -> ResultType<VerifiedLane> {
    let _permit = QUIC_ATTEMPTS
        .try_acquire()
        .map_err(|_| anyhow!("QUIC attempt budget busy"))?;
    let attempt = attempt.unwrap_or_else(fresh);
    // Clearing stale controls before sending PREPARE prevents consuming the
    // later valid ACK, and does not wait for a capability round trip.
    for _ in 0..4 {
        if incoming.try_recv().is_err() {
            break;
        }
    }
    if matrix {
        send(matrix_request_frame(creds, attempt, identity)?)?;
    }
    let slots = gather.await?;
    let local = Identity::new()?;
    let desc = Description {
        attempt,
        preparation_ms: 0,
        addresses: describe(&slots),
        cert: local.cert.clone(),
    };
    let sent = Instant::now();
    send(encode(creds, 1, &desc, Some(identity), fixture)?)?;
    let (data, matrix) = next_answer(incoming, creds, attempt, matrix).await?;
    let remote = decode(creds, 2, &data, Some(attempt), None, fixture)?;
    let relay_rtt = sent
        .elapsed()
        .saturating_sub(Duration::from_millis(remote.preparation_ms as u64));
    let half = (relay_rtt / 2).min(Duration::from_millis(250));
    send(sync_frame(creds, attempt))?;
    tokio::time::sleep(half).await;
    if matrix {
        let proved = matrix::prove(slots, &remote, creds, 1, fixture).await?;
        let ready = proved.wait_for_control(creds,attempt,next_control(
            incoming,
            creds,
            attempt,
            MATRIX_READY,
            Duration::from_secs(4),
        )).await?;
        let local_samples = proved.samples();
        let remote_samples = verified_matrix_ready(creds, attempt, &ready, local_samples)?;
        let chosen = matrix::choose(
            local_samples,
            remote_samples,
            relay_rtt.as_millis().min(u64::MAX as u128) as u64,
        )
        .ok_or_else(|| anyhow!("no common qualified QUIC matrix pair"))?;
        send(path_frame(creds, attempt, PATH_NOMINATE, &[chosen as u8])?)?;
        let ack = proved.wait_for_control(creds,attempt,
            next_control(incoming, creds, attempt, PATH_ACK, Duration::from_secs(4))).await?;
        if verify_path(creds, attempt, PATH_ACK, &ack)? != [chosen as u8] {
            bail!("QUIC matrix nomination mismatch");
        }
        let path = proved.take(chosen)?;
        if !fixture {
            hbb_common::log::info!(
                "ZZLink QUIC matrix: mutually selected pair={} direct_rtt_ms={}",
                chosen,
                rtt_ms(path.rtt)
            );
        }
        return connect(path, local, remote.cert, creds.session, attempt, true).await;
    }
    let mut proved = prove_slots(slots, &remote, creds, 1, fixture).await?;
    let remote_ready =
        next_control(incoming, creds, attempt, PATH_READY, Duration::from_secs(4)).await?;
    let remote_samples = ready_read(verify_path(creds, attempt, PATH_READY, &remote_ready)?)?;
    let chose = choose_slot(
        samples(&proved),
        remote_samples,
        relay_rtt.as_millis().min(u64::MAX as u128) as u64,
    )
    .ok_or_else(|| anyhow!("no common QUIC slot of acceptable quality"))?;
    let path = proved[chose]
        .take()
        .ok_or_else(|| anyhow!("QUIC local slot missing"))?;
    send(path_frame(creds, attempt, PATH_NOMINATE, &[chose as u8])?)?;
    let ack = next_control(incoming, creds, attempt, PATH_ACK, Duration::from_secs(4)).await?;
    if verify_path(creds, attempt, PATH_ACK, &ack)? != [chose as u8] {
        bail!("QUIC nomination mismatch");
    }
    if !fixture {
        hbb_common::log::info!(
            "ZZLink QUIC: mutually selected socket slot={} direct_rtt_ms={}",
            chose,
            rtt_ms(path.rtt)
        );
    }
    connect(path, local, remote.cert, creds.session, attempt, true).await
}

#[cfg(test)]
mod persistent_cycle_tests{
    use super::*;
    #[test]
    fn only_matching_authenticated_empty_matrix_qualifies_for_shorter_wait() {
        hbb_common::sodiumoxide::init().unwrap();
        let creds = Credentials { session: fresh(), secret: mac::gen_key() };
        let attempt = fresh();
        let empty = [0; matrix::PAIRS];
        let mut wire = path_frame(&creds, attempt, MATRIX_READY, &matrix::encode_ready(empty)).unwrap();
        let qualifies = |id, frame: &[u8], local| verified_matrix_ready(&creds, id, frame, local)
            .is_err_and(|e| e.is::<EmptyMatrix>());
        assert!(qualifies(attempt, &wire, empty));
        assert!(!qualifies(fresh(), &wire, empty));
        assert!(!qualifies(attempt, &wire, [20, 0, 0, 0]));
        *wire.last_mut().unwrap() ^= 1;
        assert!(!qualifies(attempt, &wire, empty));
    }
    #[test]
    fn generation_prefix_does_not_control_fresh_probe_pacing(){
        let mut left=[0;32];left[..8].copy_from_slice(&1u64.to_be_bytes());
        let mut right=left;right[31]=0x87;
        assert_ne!(attempt_pacing_seed(&left),attempt_pacing_seed(&right));
        let a:Vec<_>=(1..=32).map(|i|paced_interval(i,attempt_pacing_seed(&left),false)).collect();
        let b:Vec<_>=(1..=32).map(|i|paced_interval(i,attempt_pacing_seed(&right),false)).collect();
        assert_ne!(a,b);
        assert!(a.iter().chain(b.iter()).all(|d|(44..=156).contains(&d.as_millis())));
    }
    #[test]
    fn subsequent_cycles_diversify_order_without_removing_any_technique(){
        for cycle in 0..=20u64 {
            let order=[mode_for_round(1,cycle,true),mode_for_round(2,cycle,true),mode_for_round(3,cycle,true)];
            assert_eq!(order,if cycle%2==0{[1,2,3]}else{[2,1,3]});
            assert_eq!([mode_for_round(1,cycle,false),mode_for_round(2,cycle,false)],[1,2]);
        }
    }
    #[cfg(target_os="windows")]
    #[test]
    fn unconnected_udp_icmp_is_bounded_and_other_errors_remain_fatal(){
        let err=io::Error::from_raw_os_error(10054);
        let mut count=0;
        for _ in 0..32{assert!(retryable_candidate_icmp(&err,&mut count));}
        assert!(!retryable_candidate_icmp(&err,&mut count));
        assert_eq!(count,32);
        let mut count=0;
        for n in [5,10053,10060,10065]{assert!(!retryable_candidate_icmp(&io::Error::from_raw_os_error(n),&mut count));}
        assert_eq!(count,0);
    }
    #[tokio::test]
    async fn retry_cycle_ack_is_authenticated_and_old_attempts_cannot_reenter(){
        hbb_common::sodiumoxide::init().unwrap();
        let creds=Credentials{session:[5;32],secret:mac::gen_key()};
        let wrong=Credentials{session:[6;32],secret:creds.secret.clone()};
        let (pk,sk)=sign::gen_keypair();
        let (other,_)=sign::gen_keypair();
        let mut prev=cycle_attempt(&creds,0);
        for n in 1..=100{
            let request=signed_cycle_request(&creds,&sk,n).unwrap();
            assert_eq!(verify_cycle_request(&creds,&pk,&request).unwrap(),n);
            assert!(verify_cycle_request(&creds,&other,&request).is_err());
            assert!(verify_cycle_request(&wrong,&pk,&request).is_err());
            let current=cycle_attempt(&creds,n);
            assert!(attempt_in_cycle(&creds,n,current));
            assert!(!attempt_in_cycle(&creds,n,prev));
            assert!(!attempt_in_cycle(&wrong,n,current));
            prev=current;
        }
        let (tx,mut rx)=tokio::sync::mpsc::channel(4);
        tx.try_send(cycle_ack(&creds,1).unwrap()).unwrap();
        tx.try_send(cycle_ack(&creds,2).unwrap()).unwrap();
        assert!(request_cycle(&creds,&sk,2,|wire|{
            assert_eq!(verify_cycle_request(&creds,&pk,&wire).unwrap(),2);
            Ok(())
        },&mut rx).await.is_ok());
        let mut damaged=cycle_ack(&creds,3).unwrap();
        *damaged.last_mut().unwrap()^=1;
        tx.try_send(damaged).unwrap();
        assert!(request_cycle(&creds,&sk,3,|_|Ok(()),&mut rx).await.is_err());
    }
}

#[cfg(test)]
mod matrix_dns_tests {
    use super::*;

    #[tokio::test(start_paused=true)]
    async fn concurrent_resolver_preserves_preference_filter_and_budget() {
        let start = Instant::now();
        let names = ["slow", "primary", "duplicate", "private", "not-configured"]
            .into_iter().map(str::to_string).collect();
        let (endpoints, unavailable, filtered) = resolve_matrix_stun(names, |name| async move {
            match name.as_str() {
                "slow" => {
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    Ok(vec![])
                }
                "primary" => {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    Ok(vec!["10.0.0.1:3478".parse().unwrap(), "8.8.8.8:3478".parse().unwrap()])
                }
                "duplicate" => Ok(vec!["8.8.8.8:3478".parse().unwrap()]),
                "private" => Ok(vec!["192.168.1.1:3478".parse().unwrap()]),
                _ => panic!("unconfigured destination resolved")
            }
        }).await;
        assert_eq!(endpoints, vec!["8.8.8.8:3478".parse::<SocketAddr>().unwrap()]);
        assert_eq!((unavailable, filtered), (1, 1));
        assert!(start.elapsed() < Duration::from_millis(950));
    }

    #[tokio::test(start_paused=true)]
    async fn all_dns_deadlines_share_one_window_and_return_no_candidate() {
        let started = Instant::now();
        let (endpoints, unavailable, filtered) = resolve_matrix_stun(
            (0..4).map(|i| i.to_string()).collect(), |_| async {
                tokio::time::sleep(Duration::from_secs(2)).await;
                Ok(vec![])
            }
        ).await;
        assert!(endpoints.is_empty());
        assert_eq!((unavailable, filtered), (4, 0));
        assert!(started.elapsed() < Duration::from_millis(1200));
    }
}

#[cfg(test)]
#[test]
fn measured_history_plan_changes_order_not_attempts_or_deadlines(){
    for cycle in 0..8{
        for preferred in [None,Some(1),Some(2),Some(3)]{
            let mut modes=(1..=3).map(|round|planned_mode(round,cycle,true,preferred)).collect::<Vec<_>>();
            modes.sort_unstable();assert_eq!(modes,vec![1,2,3]);
            assert_eq!(planned_mode(3,cycle,true,preferred),3);
            assert_eq!(planned_mode(1,cycle,false,preferred),1);
        }
    }
    assert_eq!(planned_mode(1,1,true,None),2);
    assert_eq!(planned_mode(1,1,true,Some(1)),1);
    // Deterministic controlled fixture, not measured WAN: the first
    // matrix consumes its 16s maximum, short ICE succeeds in 2s.
    let time=|prior|{
        let mut elapsed=0;
        for round in 1..=3{
            if planned_mode(round,1,true,prior)==1{return elapsed+2;}
            elapsed+=controller_round_timeout(round).as_secs();
        }
        elapsed
    };
    assert_eq!(time(None),18);
    assert_eq!(time(Some(1)),2);
}

#[cfg(test)]
#[test]
fn repeat_mapping_is_only_positive_tie_priority_not_nat_prediction(){
    use super::candidate_discovery_lab::Pattern::*;
    assert_eq!(mapping_rank(SameObservedMapping,2),1);
    for pattern in [DifferentObservedMapping,SingleObservation,NoObservation]{
        assert_eq!(mapping_rank(pattern,4),0);
    }
    assert_eq!(mapping_rank(SameObservedMapping,1),0);
    let mut sockets=[("different",mapping_rank(DifferentObservedMapping,2)),("same",mapping_rank(SameObservedMapping,2))];
    sockets.sort_by_key(|(_,r)|std::cmp::Reverse(*r));
    assert_eq!(sockets.map(|(s,_)|s),["same","different"]);
}
