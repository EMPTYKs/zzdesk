//! Dedicated authenticated RTC rendezvous. The legacy PunchHole/ICE signaling is never enabled.
use hbb_common::tokio::{self, time::timeout};
use hbb_common::{
    anyhow::{anyhow, bail},
    bytes::Bytes,
    config::{self, Config},
    log,
    protobuf::Message as _,
    rendezvous_proto::{RendezvousMessage, RtcControl},
    sodiumoxide::{crypto::sign, randombytes},
    webrtc::WebRTCStream,
    websocket::WsFramedStream,
    ResultType, Stream,
};
use std::{
    net::{IpAddr, SocketAddr},
    time::{Duration,Instant},
    sync::{Arc,atomic::{AtomicBool,Ordering}},
};

#[path="rtc_candidate_quality.rs"]
mod candidate_quality;
#[path="rtc_adaptive.rs"]
mod adaptive;

const VERSION: u32 = 1;
const CAP: u64 = 1;
const CAP_DURATION:u64=2;
// Kept separate from ordinary RTC. Existing entry points request only
// CAP_DURATION. Handover is not advertised until the owner bridge is wired.
const CAP_HANDOVER:u64=4;
const CAP_INITIAL_QUIC:u64=8;
#[cfg(feature="zzlink-ice-quic-experimental")]
#[path="rtc_initial_quic.rs"]
mod initial_quic;
#[cfg(feature="zzlink-ice-quic-experimental")]
pub(crate) use initial_quic::{InitialQuicSignal,connect_initial_quic,initial_quic_available,race_initial_quic};
#[cfg(all(feature="zzlink-ice-quic-experimental",not(target_os="ios")))]
pub(crate) use initial_quic::initial_quic_listener;
const HANDOVER_MAGIC:&[u8;4]=b"ZZL1";
const HANDOVER_LEN:usize=4+4+32;
fn valid_requested_capability(caps:u64)->bool {
    caps & !(CAP_DURATION|CAP_HANDOVER|CAP_INITIAL_QUIC)==0
        && (caps & (CAP_HANDOVER|CAP_INITIAL_QUIC)==0 || caps & CAP_DURATION!=0)
        && (caps & CAP_INITIAL_QUIC==0 || cfg!(feature="zzlink-ice-quic-experimental") && caps & CAP_HANDOVER==0)
}
#[allow(dead_code)]
fn handover_payload(route_hint:&[u8;32], requested_ms:u64)->ResultType<Bytes> {
    if *route_hint==[0;32] || !(ATTEMPT_MS..=MAX_ATTEMPT_MS).contains(&requested_ms) {
        bail!("invalid RTC handover purpose");
    }
    let mut out=Vec::with_capacity(HANDOVER_LEN);
    out.extend_from_slice(HANDOVER_MAGIC);
    out.extend_from_slice(&(requested_ms as u32).to_be_bytes());
    out.extend_from_slice(route_hint);
    Ok(out.into())
}
fn handover_attempt_ms(payload:&[u8], caps:u64, expected_hint:&[u8;32],
    max_requested:Option<u64>)->ResultType<u64>
{
    let required=CAP_DURATION|CAP_HANDOVER;
    if caps&required!=required || payload.len()!=HANDOVER_LEN
        || !payload.starts_with(HANDOVER_MAGIC) || *expected_hint==[0;32]
        || payload[8..]!=expected_hint[..] {
        bail!("RTC handover purpose/capability mismatch");
    }
    agreed_attempt_ms(&payload[4..8],caps,max_requested)
}

const HELLO: u32 = 1;
const CHALLENGE: u32 = 2;
const PROVE: u32 = 3;
const READY: u32 = 4;
const OPEN: u32 = 5;
const INVITE: u32 = 6;
const OFFER: u32 = 7;
const ANSWER: u32 = 8;
const ICE: u32 = 9;
const CLOSE: u32 = 10;
const ERROR: u32 = 11;
const PING: u32 = 12;
const ENROLL_CHALLENGE: u32 = 20;
const ENROLL_PROVE: u32 = 21;
const ENROLL_READY: u32 = 22;
const ENROLL_PURPOSE: &[u8; 4] = b"ZRE1";
fn mobile_auto_id(id: &str) -> bool {
    id.len()==10 && id.bytes().all(|c| c.is_ascii_digit())
        && id.parse::<u32>().is_ok_and(|v| (1_000_000_000..2_000_000_000).contains(&v))
}
const CONTROLLER: u32 = 1;
const CONTROLLED: u32 = 2;
const MAX_SDP: usize = 16384;
const MAX_ICE: usize = 2048;
const MAX_CANDIDATES: u32 = 64;
const HANDSHAKE_MS: u64 = 1500;
const ATTEMPT_MS: u64 = 10_000;
pub(crate) use hbb_common::webrtc::SUSTAINED_HANDOVER_MS;
pub(crate) const MAX_ATTEMPT_MS:u64=60_000;
pub(crate) fn requested_attempt_ms(sole:bool,grace_ms:u64)->u64{
    if sole {grace_ms.clamp(ATTEMPT_MS,MAX_ATTEMPT_MS)}else{ATTEMPT_MS}
}
fn agreed_attempt_ms(payload:&[u8],caps:u64,max_requested:Option<u64>)->ResultType<u64>{
    let agreed=if caps&CAP_DURATION!=0 {
        let bytes:[u8;4]=payload.try_into().map_err(|_|anyhow!("RTC invalid signed duration"))?;
        u32::from_be_bytes(bytes) as u64
    }else{if !payload.is_empty(){bail!("RTC unexpected legacy duration");} ATTEMPT_MS};
    if !(ATTEMPT_MS..=MAX_ATTEMPT_MS).contains(&agreed) || max_requested.is_some_and(|v|agreed>v){bail!("RTC signed duration outside requested bounds");}
    Ok(agreed)
}

fn nonce() -> Bytes {
    randombytes::randombytes(32).into()
}

/// Canonical frame is independent of protobuf serialization/field ordering.
fn canonical(m: &RtcControl) -> Vec<u8> {
    let mut out = b"ZZDesk/RtcControl/v1\0".to_vec();
    let fields: [&[u8]; 16] = [
        &m.version.to_be_bytes(),
        &m.kind.to_be_bytes(),
        m.peer_id.as_bytes(),
        m.target_id.as_bytes(),
        &m.nonce,
        &m.channel,
        &m.challenge,
        &m.session,
        &m.role.to_be_bytes(),
        &m.seq.to_be_bytes(),
        &m.payload,
        &m.peer_pk,
        &m.capabilities.to_be_bytes(),
        m.reason.as_bytes(),
        &m.other_channel,
        &m.signed_id_pk,
    ];
    for f in fields {
        out.extend_from_slice(&(f.len() as u32).to_be_bytes());
        out.extend_from_slice(f);
    }
    out
}
fn sign_frame(m: &mut RtcControl, sk: &sign::SecretKey) {
    m.signature = sign::sign_detached(&canonical(m), sk)
        .to_bytes()
        .to_vec()
        .into();
}
fn verify(m: &RtcControl, pk: &sign::PublicKey) -> bool {
    sign::Signature::from_bytes(&m.signature)
        .map(|s| sign::verify_detached(&s, &canonical(m), pk))
        .unwrap_or(false)
}

// Only the selected configured server's host and intended TLS port are eligible.
// No user-controlled redirect, raw WS, proxy bypass or arbitrary signal destination.
fn endpoint(host: &str) -> Option<String> {
    let port = Config::get_option(config::keys::OPTION_WEBSOCKET_PORT)
        .parse::<u16>().ok().filter(|v| *v > 0).unwrap_or(443);
    endpoint_with_https_port(host, port)
}
fn endpoint_with_https_port(host: &str, configured_https_port: u16) -> Option<String> {
    let explicit = host.starts_with("wss://");
    if host.contains("://") && !explicit {
        return None;
    }
    let raw = if explicit {
        host.to_owned()
    } else {
        format!("https://{}", host)
    };
    let u = url::Url::parse(&raw).ok()?;
    if !u.username().is_empty()
        || u.password().is_some()
        || u.query().is_some()
        || u.fragment().is_some()
    {
        return None;
    }
    if explicit && u.path() != "/ws/id" {
        return None;
    }
    if !explicit && u.path() != "/" {
        return None;
    }
    let h = u.host()?;
    let authority = match h {
        url::Host::Ipv6(ip) => format!("[{}]", ip),
        _ => h.to_string(),
    };
    let port = if explicit {
        u.port().unwrap_or(443)
    } else {
        configured_https_port
    };
    Some(format!("wss://{authority}:{port}/ws/rtc"))
}
/// Authentication only; called after strict TLS and mobile controller/policy guards.
fn prepare_enrollment_proof(endpoint:&str, own_id:&str, hello:&RtcControl, challenge:&RtcControl,
    root:&sign::PublicKey, pk:&sign::PublicKey, sk:&sign::SecretKey, uuid:&[u8]) -> ResultType<RtcControl> {
    let expected=RtcControl {
        version:VERSION,kind:ENROLL_CHALLENGE,role:CONTROLLER,
        peer_id:own_id.to_owned(),nonce:hello.nonce.clone(),
        channel:challenge.channel.clone(),challenge:challenge.challenge.clone(),
        payload:Bytes::from_static(ENROLL_PURPOSE),capabilities:CAP|hello.capabilities,
        ..Default::default()
    };
    if challenge.channel.len()!=32 || challenge.challenge.len()!=32
        || canonical(challenge)!=canonical(&expected) || !verify(challenge,root) {
        bail!("RTC enrollment challenge not authenticated");
    }
    if hello.role!=CONTROLLER || !mobile_auto_id(own_id) || uuid!=pk.as_ref() || hello.capabilities & CAP_DURATION == 0 {
        bail!("RTC enrollment local identity changed");
    }
    let mut payload=Vec::with_capacity(68);
    payload.extend_from_slice(ENROLL_PURPOSE);
    payload.extend_from_slice(uuid);
    payload.extend_from_slice(hbb_common::sodiumoxide::crypto::hash::sha256::hash(endpoint.as_bytes()).as_ref());
    let mut prove=RtcControl{kind:ENROLL_PROVE,peer_pk:pk.0.to_vec().into(),payload:payload.into(),..expected};
    sign_frame(&mut prove,sk);
    Ok(prove)
}
fn validate_enrollment_receipt(receipt:&RtcControl,proof:&RtcControl,root:&sign::PublicKey)->bool {
    let expected=RtcControl{kind:ENROLL_READY,..proof.clone()};
    canonical(receipt)==canonical(&expected) && verify(receipt,root)
}
fn keys() -> ResultType<(String, sign::PublicKey, sign::SecretKey)> {
    let (sk, pk) = Config::get_existing_key_pair()
        .ok_or_else(|| anyhow!("RTC device identity not registered"))?;
    let id = Config::get_id();
    if id.is_empty() {
        bail!("RTC device identity unavailable");
    }
    let sk =
        sign::SecretKey::from_slice(&sk).ok_or_else(|| anyhow!("invalid RTC device identity"))?;
    let pk =
        sign::PublicKey::from_slice(&pk).ok_or_else(|| anyhow!("invalid RTC device identity"))?;
    Ok((id, pk, sk))
}
// A confirmed impossibility for the current owner, not a transient ICE failure.
#[derive(Debug)]
pub(crate) struct HandoverUnavailable(pub(crate) &'static str);
impl std::fmt::Display for HandoverUnavailable {
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result {f.write_str(self.0)}
}
impl std::error::Error for HandoverUnavailable {}

/// A signed terminal message for the current session is not a listener
/// failure. No CLOSE may be sent to an already retired server session.
#[derive(Debug)]
struct SessionRetired;
impl std::fmt::Display for SessionRetired{
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{f.write_str("authenticated RTC session ended")}
}
impl std::error::Error for SessionRetired{}

#[derive(Debug)]
pub(crate) struct HandoverFailureStage(pub(crate) &'static str);
impl std::fmt::Display for HandoverFailureStage{
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{f.write_str(self.0)}
}
impl std::error::Error for HandoverFailureStage{}

struct Channel {
    stream: Stream,
    root: sign::PublicKey,
    own_id: String,
    role: u32,
    channel: Bytes,
    sk: sign::SecretKey,
    ctl_seq: u32,
    pending_ping: Option<RtcControl>,
    capabilities:u64,
    requested_open_ms:u64,
}
impl Channel {
    async fn send(&mut self, m: RtcControl) -> ResultType<()> {
        let mut msg = RendezvousMessage::new();
        msg.set_rtc_control(m);
        self.stream.send(&msg).await
    }
    async fn recv(&mut self) -> ResultType<RtcControl> {
        let b = self
            .stream
            .next()
            .await
            .ok_or_else(|| anyhow!("RTC signaling closed"))??;
        if b.len() > MAX_SDP + 4096 {
            bail!("RTC signal too large");
        }
        let mut m = RendezvousMessage::parse_from_bytes(&b)?;
        if !m.has_rtc_control() {
            bail!("not an RTC signal");
        }
        let m = m.take_rtc_control();
        if m.version != VERSION {
            bail!("unsupported RTC version");
        }
        Ok(m)
    }
    async fn connect(host: &str, key: &str, role: u32) -> ResultType<Self> {
        if Config::is_proxy() {
            bail!("RTC unavailable through explicit proxy");
        }
        let endpoint = endpoint(host).ok_or_else(|| anyhow!("no valid RTC WSS route"))?;
        let root =
            crate::get_rs_pk(key).ok_or_else(|| anyhow!("RTC requires pinned server identity"))?;
        let (own_id, pk, sk) = keys()?;
        Self::connect_identity(&endpoint, root, own_id, pk, sk, role).await
    }
    async fn connect_with_handover(host:&str,key:&str,role:u32)->ResultType<Self>{
        if Config::is_proxy(){return Err(HandoverUnavailable("RTC unavailable through explicit proxy").into());}
        let endpoint=endpoint(host).ok_or_else(||HandoverUnavailable("no valid RTC WSS route"))?;
        let root=crate::get_rs_pk(key).ok_or_else(||HandoverUnavailable("RTC requires pinned server identity"))?;
        let (own_id,pk,sk)=keys()?;
        let ch=Self::connect_identity_with_cap(&endpoint,root,own_id,pk,sk,role,CAP_DURATION|CAP_HANDOVER).await?;
        if ch.capabilities&(CAP_DURATION|CAP_HANDOVER)!=(CAP_DURATION|CAP_HANDOVER){return Err(HandoverUnavailable("RTC handover unsupported").into());}
        Ok(ch)
    }
    async fn connect_identity(
        endpoint:&str,root:sign::PublicKey,own_id:String,pk:sign::PublicKey,sk:sign::SecretKey,role:u32,
    )->ResultType<Self>{
        // New duration negotiation is optional. A legacy server rejecting the
        // new HELLO may be retried once with the same strict TLS & pinned proof.
        match Self::connect_identity_with_cap(endpoint,root,own_id.clone(),pk,sk.clone(),role,CAP_DURATION).await {
            Ok(ch)=>Ok(ch),
            Err(_)=>{log::debug!("RTC duration capability unavailable; bounded legacy signaling retry");Self::connect_identity_with_cap(endpoint,root,own_id,pk,sk,role,0).await}
        }
    }
    async fn connect_identity_with_cap(
        endpoint: &str,
        root: sign::PublicKey,
        own_id: String,
        pk: sign::PublicKey,
        sk: sign::SecretKey,
        role: u32,
        requested_cap:u64,
    ) -> ResultType<Self> {
        Self::connect_identity_with_enrollment_policy(endpoint,root,own_id,pk,sk,role,requested_cap,
            |id,sk,pk| {
                if !cfg!(any(target_os="android",target_os="ios")) || Config::no_register_device()
                    || Config::get_id()!=id || !Config::rtc_enrollment_identity_persisted(id,sk.as_ref(),pk.as_ref()) {
                    return None;
                }
                Some(hbb_common::get_uuid())
            }).await
    }
    async fn connect_identity_with_enrollment_policy(
        endpoint:&str,root:sign::PublicKey,own_id:String,pk:sign::PublicKey,sk:sign::SecretKey,
        role:u32,requested_cap:u64,
        enrollment_identity:impl Fn(&str,&sign::SecretKey,&sign::PublicKey)->Option<Vec<u8>>,
    )->ResultType<Self>{
        if !valid_requested_capability(requested_cap){bail!("RTC unsupported capability request");}
        let ws = WsFramedStream::new(endpoint, None, HANDSHAKE_MS).await?;
        let mut stream = Stream::WebSocket(ws);
        if !stream.has_verified_websocket_tls() {
            bail!("RTC requires verified TLS");
        }
        log::info!("RTC signaling: strict TLS verified, role={}",role);
        stream.set_max_packet_length(MAX_SDP + 4096);
        let mut ch = Self {
            stream,
            root,
            own_id,
            role,
            channel: Bytes::new(),
            sk,
            ctl_seq: 0,
            pending_ping: None,
            capabilities:CAP|requested_cap,
            requested_open_ms:ATTEMPT_MS,
        };
        let hello = RtcControl {
            version: VERSION,
            kind: HELLO,
            peer_id: ch.own_id.clone(),
            role,
            nonce: nonce(),
            capabilities:requested_cap,
            ..Default::default()
        };
        ch.send(hello.clone()).await?;
        log::info!("RTC signaling: HELLO sent, role={}",role);
        let mut challenge = ch.recv().await?;
        if challenge.kind==ENROLL_CHALLENGE {
            if role!=CONTROLLER || !mobile_auto_id(&ch.own_id) {
                bail!("RTC controller enrollment not permitted");
            }
            let uuid=enrollment_identity(&ch.own_id,&ch.sk,&pk)
                .ok_or_else(||anyhow!("RTC enrollment local policy or durable identity unavailable"))?;
            let prove=prepare_enrollment_proof(endpoint,&ch.own_id,&hello,&challenge,&ch.root,&pk,&ch.sk,&uuid)?;
            ch.send(prove.clone()).await?;
            let receipt=ch.recv().await?;
            if !validate_enrollment_receipt(&receipt,&prove,&ch.root) {
                bail!("RTC enrollment receipt invalid");
            }
            if enrollment_identity(&ch.own_id,&ch.sk,&pk).as_deref()!=Some(uuid.as_slice()) {
                bail!("RTC enrollment local policy changed");
            }
            log::info!("RTC controller-only enrollment verified");
            // After one enrollment exchange, still require the original normal auth.
            challenge=ch.recv().await?;
        }
        let expected = RtcControl {
            version: VERSION,
            kind: CHALLENGE,
            peer_id: ch.own_id.clone(),
            role,
            nonce: hello.nonce,
            channel: challenge.channel.clone(),
            challenge: challenge.challenge.clone(),
            peer_pk: pk.0.to_vec().into(),
            capabilities: CAP|requested_cap,
            ..Default::default()
        };
        if challenge.channel.len() != 32
            || challenge.challenge.len() != 32
            || canonical(&challenge) != canonical(&expected)
            || !verify(&challenge, &ch.root)
        {
            bail!("RTC server capability/challenge not authenticated");
        }
        log::info!("RTC signaling: signed CHALLENGE verified, role={}",role);
        ch.channel = challenge.channel.clone();
        let mut prove = expected;
        prove.kind = PROVE;
        sign_frame(&mut prove, &ch.sk);
        ch.send(prove.clone()).await?;
        log::info!("RTC signaling: signed PROVE sent, role={}",role);
        let ready = ch.recv().await?;
        prove.kind = READY;
        if canonical(&ready) != canonical(&prove) || !verify(&ready, &ch.root) {
            bail!("RTC server did not authenticate endpoint");
        }
        Ok(ch)
    }
    fn accept_ping(&mut self, m: &RtcControl) -> ResultType<()> {
        let expected = self
            .pending_ping
            .as_ref()
            .ok_or_else(|| anyhow!("unsolicited RTC heartbeat"))?;
        if canonical(m) != canonical(expected) || !verify(m, &self.root) {
            bail!("RTC heartbeat mismatch");
        }
        self.pending_ping = None;
        Ok(())
    }
    fn open(&mut self,target:String,nonce:Bytes,requested_ms:u64)->ResultType<RtcControl>{
        if !(ATTEMPT_MS..=MAX_ATTEMPT_MS).contains(&requested_ms){bail!("RTC invalid duration preference");}
        self.requested_open_ms=if self.capabilities&CAP_DURATION!=0 {requested_ms}else{ATTEMPT_MS};
        let mut m=self.control(OPEN,target,nonce)?;
        if self.requested_open_ms>ATTEMPT_MS {
            m.payload=(self.requested_open_ms as u32).to_be_bytes().to_vec().into();
            sign_frame(&mut m,&self.sk);
        }
        Ok(m)
    }
    /// Dedicated OPEN. Failure must preserve the current relay; it must not
    /// be retried via ordinary OPEN. No production entry point calls it yet.
    #[allow(dead_code)]
    fn open_handover(&mut self,target:String,nonce:Bytes,requested_ms:u64,
        route_hint:&[u8;32])->ResultType<RtcControl>
    {
        let required=CAP_DURATION|CAP_HANDOVER;
        if self.role!=CONTROLLER || self.capabilities&required!=required {
            bail!("RTC handover capability unavailable");
        }
        let payload=handover_payload(route_hint,requested_ms)?;
        self.requested_open_ms=requested_ms;
        let mut m=self.control(OPEN,target,nonce)?;
        m.payload=payload;
        sign_frame(&mut m,&self.sk);
        Ok(m)
    }

    fn control(&mut self, kind: u32, target_id: String, nonce: Bytes) -> ResultType<RtcControl> {
        let mut m = RtcControl {
            version: VERSION,
            kind,
            peer_id: self.own_id.clone(),
            target_id,
            nonce,
            channel: self.channel.clone(),
            role: self.role,
            seq: self.ctl_seq,
            ..Default::default()
        };
        self.ctl_seq = self
            .ctl_seq
            .checked_add(1)
            .ok_or_else(|| anyhow!("RTC control sequence overflow"))?;
        sign_frame(&mut m, &self.sk);
        Ok(m)
    }
}
struct Session {
    id: Bytes,
    own: String,
    other: String,
    channel: Bytes,
    other_channel: Bytes,
    role: u32,
    other_pk: sign::PublicKey,
    signed_id_pk: Vec<u8>,
    send_seq: u32,
    recv_seq: u32,
    received_candidates: u32,
    attempt_ms:u64,
}
// The staged dispatcher must consume this distinct type only through
// attachment_registry; ordinary listener/controller still use Session::invite.
#[allow(dead_code)]
struct HandoverInvitation {
    session:Session,
    route_hint:[u8;32],
}
impl Session {
    // Only called after signed SDP, a direct ICE pair, verified DTLS, and app KX.
    // Both ends derive the same transcript without accepting a peer-supplied digest.
    #[allow(dead_code)]
    async fn handover_transcript(&self, stream:&Stream, hint:&[u8;32])->ResultType<[u8;32]> {
        use hbb_common::sha2::{Digest,Sha256};
        if !stream.is_secured() || *hint==[0;32] || self.id.len()!=32 {
            bail!("invalid secured handover transcript");
        }
        let local=stream.dtls_fingerprint(true).await.ok_or_else(||anyhow!("missing local DTLS fingerprint"))?;
        let remote=stream.dtls_fingerprint(false).await.ok_or_else(||anyhow!("missing remote DTLS fingerprint"))?;
        if local.is_empty() || remote.is_empty() || local==remote {bail!("invalid DTLS fingerprint pair");}
        let (c,t,cf,tf)=if self.role==CONTROLLER {
            (&self.channel,&self.other_channel,local,remote)
        } else if self.role==CONTROLLED {
            (&self.other_channel,&self.channel,remote,local)
        } else {bail!("invalid handover role");};
        let mut digest=Sha256::new();
        digest.update(b"ZZLink/RTC-Candidate/v1\0");
        digest.update(&self.id);
        digest.update(hint);
        digest.update(c);
        digest.update(t);
        digest.update((cf.len() as u32).to_be_bytes());
        digest.update(cf.as_bytes());
        digest.update((tf.len() as u32).to_be_bytes());
        digest.update(tf.as_bytes());
        Ok(digest.finalize().into())
    }
    fn invite(
        ch: &Channel,
        m: &RtcControl,
        target: Option<&str>,
        open_nonce: Option<&Bytes>,
    ) -> ResultType<Self> {
        Self::invite_for_purpose(ch,m,target,open_nonce,None,false)
    }

    /// The caller supplies a hint belonging to a live authorized owner. A
    /// signed invitation alone is NOT authorization to attach, read or login.
    #[allow(dead_code)]
    fn invite_handover(
        ch:&Channel,m:&RtcControl,target:Option<&str>,open_nonce:Option<&Bytes>,
        expected_route_hint:&[u8;32],
    )->ResultType<HandoverInvitation>{
        let session=Self::invite_for_purpose(ch,m,target,open_nonce,Some(expected_route_hint),false)?;
        Ok(HandoverInvitation { session, route_hint:*expected_route_hint })
    }

    fn invite_for_purpose(
        ch:&Channel,m:&RtcControl,target:Option<&str>,open_nonce:Option<&Bytes>,
        expected_route_hint:Option<&[u8;32]>,expected_initial:bool,
    )->ResultType<Self>{
        if m.kind != INVITE
            || m.role != ch.role
            || m.channel != ch.channel
            || m.session.len() != 32
            || m.other_channel.len() != 32
            || m.other_channel == ch.channel
            || m.nonce.len() != 32
            || !verify(m, &ch.root)
            || m.peer_id == m.target_id
            || (ch.role == CONTROLLER
                && (m.peer_id != ch.own_id
                    || Some(m.target_id.as_str()) != target
                    || open_nonce != Some(&m.nonce)))
            || (ch.role == CONTROLLED && m.target_id != ch.own_id)
        {
            bail!("invalid RTC session invitation");
        }
        let other = if ch.role == CONTROLLER {
            m.target_id.clone()
        } else {
            m.peer_id.clone()
        };
        let (id, pk) = crate::decode_id_pk(&m.signed_id_pk, &ch.root)?;
        if id != other || m.peer_pk.as_ref() != pk.as_slice() {
            bail!("RTC invitation peer identity mismatch");
        }
        let max_requested=(ch.role==CONTROLLER).then_some(ch.requested_open_ms);
        let attempt_ms=if expected_initial{
            if ch.capabilities&(CAP_DURATION|CAP_INITIAL_QUIC)!=(CAP_DURATION|CAP_INITIAL_QUIC)
                || m.payload.len()!=8 || !m.payload.starts_with(b"ZZQI") || expected_route_hint.is_some(){
                bail!("initial QUIC signed invitation purpose mismatch");
            }
            let ms=u32::from_be_bytes(m.payload[4..].try_into()?) as u64;
            if !(ATTEMPT_MS..=30_000).contains(&ms)||max_requested.is_some_and(|max|ms>max){bail!("invalid initial QUIC duration");}
            ms
        }else if let Some(hint)=expected_route_hint {
            handover_attempt_ms(&m.payload,ch.capabilities,hint,max_requested)?
        } else {
            // The regular login path never accepts a handover invitation even
            // if both sides negotiated the new capability.
            agreed_attempt_ms(&m.payload,ch.capabilities,max_requested)?
        };
        Ok(Self {
            id: m.session.clone(),
            own: ch.own_id.clone(),
            other,
            channel: ch.channel.clone(),
            other_channel: m.other_channel.clone(),
            role: ch.role,
            other_pk: sign::PublicKey(pk),
            signed_id_pk: m.signed_id_pk.to_vec(),
            send_seq: 0,
            recv_seq: 0,
            received_candidates: 0,
            attempt_ms,
        })
    }
    fn outgoing(
        &mut self,
        kind: u32,
        payload: Bytes,
        sk: &sign::SecretKey,
    ) -> ResultType<RtcControl> {
        let mut m = RtcControl {
            version: VERSION,
            kind,
            peer_id: self.own.clone(),
            target_id: self.other.clone(),
            channel: self.channel.clone(),
            other_channel: self.other_channel.clone(),
            session: self.id.clone(),
            role: self.role,
            seq: self.send_seq,
            payload,
            ..Default::default()
        };
        self.send_seq = self
            .send_seq
            .checked_add(1)
            .ok_or_else(|| anyhow!("RTC session sequence overflow"))?;
        sign_frame(&mut m, sk);
        Ok(m)
    }
    fn incoming(&mut self, m: &RtcControl) -> ResultType<()> {
        let opposite = if self.role == CONTROLLER {
            CONTROLLED
        } else {
            CONTROLLER
        };
        if m.session != self.id
            || m.peer_id != self.other
            || m.target_id != self.own
            || m.channel != self.other_channel
            || m.other_channel != self.channel
            || m.role != opposite
            || m.seq != self.recv_seq
            || !verify(m, &self.other_pk)
        {
            bail!("RTC peer signature/session/sequence mismatch");
        }
        self.recv_seq = self
            .recv_seq
            .checked_add(1)
            .ok_or_else(|| anyhow!("RTC receive sequence overflow"))?;
        if m.kind == ICE {
            self.received_candidates += 1;
            if self.received_candidates > MAX_CANDIDATES {
                bail!("RTC candidate budget exceeded");
            }
        }
        Ok(())
    }
}
fn sdp(payload: &[u8], kind: u32) -> ResultType<&str> {
    if payload.len() > MAX_SDP {
        bail!("RTC SDP too large");
    }
    let endpoint = std::str::from_utf8(payload)?;
    let encoded = endpoint
        .strip_prefix("webrtc://")
        .ok_or_else(|| anyhow!("invalid RTC SDP envelope"))?;
    let decoded = crate::decode64(encoded)?;
    let json: serde_json::Value = serde_json::from_slice(&decoded)?;
    let kind_str = if kind == OFFER {
        "offer"
    } else if kind == ANSWER {
        "answer"
    } else {
        bail!("invalid RTC SDP kind")
    };
    if json.get("type").and_then(|v| v.as_str()) != Some(kind_str) {
        bail!("RTC SDP type mismatch");
    }
    let s = json
        .get("sdp")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("invalid RTC SDP"))?;
    let mut media = s.lines().filter(|l| l.trim_start().starts_with("m="));
    if !media
        .next()
        .is_some_and(|m| m.starts_with("m=application ") && m.ends_with("webrtc-datachannel"))
        || media.next().is_some()
    {
        bail!("RTC requires exactly one data channel media line");
    }
    if !s.lines().any(|l| l.starts_with("a=fingerprint:sha-256 ")) {
        bail!("RTC SDP lacks SHA-256 DTLS fingerprint");
    }
    if s.lines().any(|l| {
        l.trim_start().starts_with("a=candidate:")
            || l.trim_start().starts_with("a=remote-candidates:")
    }) {
        bail!("RTC SDP contains unvalidated ICE candidates");
    }
    Ok(endpoint)
}
fn candidate(payload: &[u8]) -> Option<&str> {
    if payload.len() > MAX_ICE {
        return None;
    }
    let json = std::str::from_utf8(payload).ok()?;
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let c = v.get("candidate")?.as_str()?;
    let f: Vec<_> = c.split_ascii_whitespace().collect();
    if f.len() < 8
        || !f[0].starts_with("candidate:")
        || f[1] != "1"
        || !f[2].eq_ignore_ascii_case("udp")
        || f[6] != "typ"
        || !matches!(f[7], "host" | "srflx" | "prflx")
    {
        return None;
    }
    let ip = f[4].parse::<IpAddr>().ok()?;
    let port = f[5].parse::<u16>().ok()?;
    if !valid_candidate_addr(SocketAddr::new(ip, port)) {
        return None;
    }
    Some(json)
}
#[derive(Debug,Default)]
struct IceCandidateCounts {
    host_v4:u32,host_v6:u32,srflx_v4:u32,srflx_v6:u32,prflx_v4:u32,prflx_v6:u32,rejected:u32,
}
impl IceCandidateCounts {
    fn observe<'a>(&mut self,payload:&'a[u8])->Option<&'a str>{
        let Some(json)=candidate(payload) else {self.rejected+=1;return None;};
        // Existing validator already checked these exact fields. Re-read only
        // address family/type for privacy-safe aggregate diagnostics.
        let value:serde_json::Value=serde_json::from_str(json).ok()?;
        let fields:Vec<_>=value.get("candidate")?.as_str()?.split_ascii_whitespace().collect();
        let v6=matches!(fields[4].parse::<IpAddr>().ok()?,IpAddr::V6(_));
        let count=match (fields[7],v6){
            ("host",false)=>&mut self.host_v4,("host",true)=>&mut self.host_v6,
            ("srflx",false)=>&mut self.srflx_v4,("srflx",true)=>&mut self.srflx_v6,
            ("prflx",false)=>&mut self.prflx_v4,("prflx",true)=>&mut self.prflx_v6,
            _=>{self.rejected+=1;return None;}
        };
        *count+=1;Some(json)
    }
}
#[derive(Debug,Default)]
struct RtcIceDiagnostics {
    controller:bool,local:IceCandidateCounts,remote:IceCandidateCounts,
    local_sent:u32,remote_added:u32,local_complete:bool,signed_sdp_ready:bool,verified_direct:bool,
    preferred_local_class:Option<hbb_common::webrtc::DirectIceClass>,ranked_local_batches:u32,
    selected_local_class:Option<hbb_common::webrtc::DirectIceClass>,
    adaptive:Option<adaptive::Attempt>,
    current_nat_sample:Option<hbb_common::webrtc::NatMappingSample>,
    // Evidence is scoped to one owner attempt; no persistent peer history.
    handover_evidence:Option<Arc<AtomicBool>>,
    bilateral_since:Option<Instant>,
}
impl RtcIceDiagnostics {
    fn note_exchange(&mut self){
        if self.handover_evidence.is_some() && self.signed_sdp_ready &&
            self.local_sent>0 && self.remote_added>0 && self.bilateral_since.is_none(){
            self.bilateral_since=Some(Instant::now());
        }
    }
    fn credible_timeout(&self)->bool{
        !self.verified_direct && self.signed_sdp_ready && self.local_complete &&
            self.local_sent>0 && self.remote_added>0 &&
            self.bilateral_since.is_some_and(|t|t.elapsed()>=Duration::from_secs(3))
    }
}
impl Drop for RtcIceDiagnostics {
    fn drop(&mut self){
        if let Some(evidence)=self.handover_evidence.as_ref(){
            evidence.store(self.credible_timeout(),Ordering::Release);
        }
        if let Some(attempt)=self.adaptive.as_ref(){
            attempt.record(self.verified_direct,self.signed_sdp_ready,self.local_complete,self.local_sent,self.remote_added);
        }
        // Counts only, emitted once even on timeout/cancellation. No peer ID,
        // candidate IP/port, SDP, session nonce, signature or key logged.
        log::info!("RTC ICE summary {:?}",self);
    }
}
pub(crate) fn valid_candidate_addr(addr: SocketAddr) -> bool {
    if addr.port() < 1024 {
        return false;
    }
    match addr.ip() {
        IpAddr::V4(ip) => {
            !ip.is_unspecified()
                && !ip.is_loopback()
                && !ip.is_link_local()
                && !ip.is_multicast()
                && !ip.is_broadcast()
                && ip.octets()[0] != 0
        }
        IpAddr::V6(ip) => {
            !ip.is_unspecified()
                && !ip.is_loopback()
                && (ip.segments()[0] & 0xffc0) != 0xfe80
                && !ip.is_multicast()
                && ip.to_ipv4_mapped().is_none()
        }
    }
}
pub(crate) struct RtcGuard(Option<WebRTCStream>);
impl Drop for RtcGuard {
    fn drop(&mut self) {
        if let Some(s) = self.0.take() {
            s.close_detached();
        }
    }
}
impl RtcGuard {
    pub(crate) fn for_stream(stream:&Stream)->Self {
        match stream {Stream::WebRTC(s)=>Self(Some(s.clone())),_=>Self(None)}
    }
    fn stream(&self) -> &WebRTCStream {
        self.0.as_ref().expect("RTC stream guard")
    }
    fn adopt(mut self) -> WebRTCStream {
        self.0.take().expect("RTC stream guard")
    }
    pub(crate) fn release(mut self){self.0.take();}

}

async fn signal_send(
    ch: &mut Channel,
    s: &mut Session,
    kind: u32,
    payload: Bytes,
) -> ResultType<()> {
    let msg = s.outgoing(kind, payload, &ch.sk)?;
    ch.send(msg).await
}
fn authenticated_server_error(m:&RtcControl,root:&sign::PublicKey,channel:&Bytes,peer:&str,role:u32,session:&Bytes)->Option<bool>{
    if m.kind!=ERROR || &m.channel!=channel || m.role!=role || m.peer_id!=peer
        || !verify(m,root){return None;}
    if &m.session==session{Some(true)}else if m.session.is_empty(){Some(false)}else{None}
}
async fn next_session(ch: &mut Channel, s: &mut Session) -> ResultType<RtcControl> {
    loop {
        let m = ch.recv().await?;
        if m.kind == PING {
            ch.accept_ping(&m)?;
            continue;
        }
        if m.kind == ERROR {
            match authenticated_server_error(&m,&ch.root,&ch.channel,&ch.own_id,ch.role,&s.id){
                Some(true)=>return Err(SessionRetired.into()),
                Some(false)=>bail!("RTC signaling refused"),
                None=>continue,
            }
        }
        if m.session != s.id {
            continue;
        }
        s.incoming(&m)?;
        if m.kind == CLOSE {
            return Err(SessionRetired.into());
        }
        return Ok(m);
    }
}
async fn negotiate(
    ch: &mut Channel,
    s: &mut Session,
    offerer: bool,
    host_only: bool,
) -> ResultType<WebRTCStream> {
    negotiate_profile(ch,s,offerer,host_only,false,None).await
}
async fn negotiate_profile(
    ch:&mut Channel,s:&mut Session,offerer:bool,host_only:bool,
    handover:bool,evidence:Option<Arc<AtomicBool>>,
)->ResultType<WebRTCStream>{
    let mut diagnostics=RtcIceDiagnostics::default(); diagnostics.controller=offerer;
    diagnostics.handover_evidence=evidence;
    let attempt_ms=s.attempt_ms;
    let history_key=(ch.root.0,s.other_pk.0);
    diagnostics.adaptive=(!host_only).then(||adaptive::Attempt::new(history_key,attempt_ms));
    let mode=if handover && attempt_ms==SUSTAINED_HANDOVER_MS{
        log::info!("ZZLink migration: sustained authenticated ICE probe; duration={}ms",attempt_ms);
        hbb_common::webrtc::AdaptiveIceMode::SustainedHandover
    }else{diagnostics.adaptive.as_ref().map(|a|a.mode()).unwrap_or_default()};
    let preference=if host_only{None}else{candidate_quality::preference(&history_key)};
    diagnostics.preferred_local_class=preference;
    let mut heartbeat=tokio::time::interval(Duration::from_secs(15));
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    heartbeat.tick().await;
    let guard = if offerer {
        RtcGuard(Some(
            WebRTCStream::new_authenticated_adaptive("", &s.id, attempt_ms, host_only,mode).await?,
        ))
    } else {
        let offer = next_session(ch, s).await?;
        if offer.kind != OFFER {
            bail!("RTC expected peer offer");
        }
        RtcGuard(Some(
            WebRTCStream::new_authenticated_adaptive(
                sdp(&offer.payload, OFFER)?,
                &s.id,
                attempt_ms,
                host_only,
                mode,
            )
            .await?,
        ))
    };
    let local = guard.stream().local_endpoint().as_bytes().to_vec();
    sdp(&local, if offerer { OFFER } else { ANSWER })?;
    signal_send(ch, s, if offerer { OFFER } else { ANSWER }, local.into()).await?;
    log::debug!("RTC signed SDP sent; controller={}",offerer);
    let mut ice_rx = guard
        .stream()
        .take_local_ice_rx()
        .ok_or_else(|| anyhow!("RTC ICE receiver already used"))?;
    let mut sent = 0u32;
    let mut answer_ready = !offerer;
    diagnostics.signed_sdp_ready=answer_ready;
    let mut local_ice_open = true;
    let mut waiting = guard.stream().clone();
    let wait = async move { waiting.wait_connected(attempt_ms).await };
    tokio::pin!(wait);
    // The short sample runs concurrently with the real ICE negotiation,
    // once per process/minute, only after an earlier signed exchange failed.
    // No delay on initial setup, no sample result can nominate a connection.
    let sample_lease=diagnostics.adaptive.as_ref().and_then(|a|a.sample_lease());
    let mut sample_pending=sample_lease.is_some();
    let sample=async move{
        match sample_lease{Some(lease)=>Some(lease.run().await),None=>None}
    };
    tokio::pin!(sample);
    loop {
        // A nominated candidate only wins after signed SDP, remote DTLS and real direct pair.
        tokio::select! {
            biased;
            result=&mut wait, if answer_ready=>{
                result?;
                if guard.stream().is_relayed().await!=Some(false){bail!("RTC direct ICE pair not verified");}
                let (addr,class)=guard.stream().selected_direct_route().await.ok_or_else(||anyhow!("RTC nominated peer address unavailable"))?;
                if !valid_candidate_addr(addr){bail!("unsafe RTC nominated address");}
                diagnostics.verified_direct=true;
                diagnostics.selected_local_class=Some(class);
                if !host_only{candidate_quality::remember(history_key,class);}
                return Ok(guard.adopt());
            }
            result=&mut sample,if sample_pending=>{
                sample_pending=false;diagnostics.current_nat_sample=result;
            }
            _=heartbeat.tick()=>{
                if ch.pending_ping.is_some(){bail!("RTC heartbeat timed out during negotiation");}
                let ping=ch.control(PING,String::new(),Bytes::new())?;
                ch.send(ping.clone()).await?;
                ch.pending_ping=Some(ping);
            }
            msg=next_session(ch,s)=>{
                let msg=msg?;
                if !answer_ready {
                    if msg.kind!=ANSWER {bail!("RTC expected peer answer");}
                    guard.stream().set_remote_endpoint(sdp(&msg.payload,ANSWER)?).await?;
                    answer_ready=true;
                    diagnostics.signed_sdp_ready=true;
                    log::debug!("RTC signed answer accepted; awaiting ICE/DTLS");
                }else if msg.kind==ICE{
                    if let Some(c)=diagnostics.remote.observe(&msg.payload){
                        guard.stream().add_remote_ice_candidate(c).await?;
                        diagnostics.remote_added+=1;
                    }
                }else{bail!("unexpected RTC signal");}
            }
            ice=ice_rx.recv(),if local_ice_open && sent<MAX_CANDIDATES=>{
                match ice {
                    None=>{local_ice_open=false;diagnostics.local_complete=true;},
                    Some(c)=>{
                        // Only drain candidates already ready now. A first or
                        // lone candidate is sent immediately, without a batch timer.
                        let mut ready=vec![c];
                        while preference.is_some() && ready.len()<8.min((MAX_CANDIDATES-sent) as usize){
                            match ice_rx.try_recv(){
                                Ok(c)=>ready.push(c),
                                Err(tokio::sync::mpsc::error::TryRecvError::Empty)=>break,
                                Err(tokio::sync::mpsc::error::TryRecvError::Disconnected)=>{
                                    local_ice_open=false;diagnostics.local_complete=true;break;
                                }
                            }
                        }
                        ready.retain(|c|diagnostics.local.observe(c.as_bytes()).is_some());
                        if preference.is_some() && ready.len()>1{diagnostics.ranked_local_batches+=1;}
                        candidate_quality::rank_ready(&mut ready,preference);
                        for c in ready{
                            signal_send(ch,s,ICE,c.into_bytes().into()).await?;
                            sent+=1;diagnostics.local_sent+=1;
                        }
                    }
                }
            }
        }
        diagnostics.note_exchange();
    }
}

/// Set only after positively authenticated server and peer invitation; native
/// fallback must not wait on DNS, TLS or an unsupported peer.
pub(crate) async fn connect_controller(
    host: &str,
    key: &str,
    target: &str,
    ready: tokio::sync::watch::Sender<bool>,
    requested_ms:u64,
) -> ResultType<(Stream, Option<Vec<u8>>)> {
    let requested_ms=requested_ms.clamp(ATTEMPT_MS,MAX_ATTEMPT_MS);
    timeout(Duration::from_millis(requested_ms), async {
        log::info!("RTC controller: starting verified signaling");
        let mut ch = timeout(
            Duration::from_millis(HANDSHAKE_MS),
            Channel::connect(host, key, CONTROLLER),
        )
        .await.map_err(|_| anyhow!("RTC controller authentication deadline"))?
        .map_err(|_| anyhow!("RTC controller authentication failed"))?;
        log::info!("RTC controller: signed READY verified");
        let open_nonce = nonce();
        let open = ch.open(target.to_owned(),open_nonce.clone(),requested_ms)?;
        ch.send(open).await.map_err(|_| anyhow!("RTC OPEN transmission failed"))?;
        log::info!("RTC controller: signed OPEN sent");
        let invite = timeout(Duration::from_millis(HANDSHAKE_MS), ch.recv()).await
            .map_err(|_| anyhow!("RTC invitation deadline"))?
            .map_err(|_| anyhow!("RTC invitation unavailable"))?;
        let mut s = Session::invite(&ch, &invite, Some(target), Some(&open_nonce))
            .map_err(|_| anyhow!("RTC invitation rejected"))?;
        log::info!("RTC controller: signed peer invitation verified; agreed negotiation {}ms",s.attempt_ms);
        ready.send_replace(true);
        let agreed=s.attempt_ms;
        let stream = timeout(Duration::from_millis(agreed),negotiate(&mut ch, &mut s, true, false)).await
            .map_err(|_| anyhow!("RTC signed negotiation duration expired"))?
            .map_err(|_| anyhow!("RTC ICE/DTLS negotiation failed"))?;
        log::info!("RTC controller: direct ICE pair and DTLS established");
        // Own the negotiated PC until application encryption succeeds; dropping
        // the attempt during KX must close the PC and its session cache entry.
        let guard=RtcGuard(Some(stream));
        let mut conn = Stream::WebRTC(guard.stream().clone());
        let pk = crate::client::Client::secure_connection(target, s.signed_id_pk, key, &mut conn)
            .await.map_err(|_| anyhow!("RTC peer encryption handshake failed"))?;
        if !conn.is_secured() {
            bail!("RTC peer identity did not complete authentication");
        }
        drop(guard.adopt());
        Ok((conn, pk))
    })
    .await?
}

pub(crate) async fn connect_handover_controller(host:&str,key:&str,target:&str,hint:[u8;32],requested_ms:u64)
    ->ResultType<(Stream,[u8;32],RtcGuard)>{
    let evidence=Arc::new(AtomicBool::new(false));
    let outcome=timeout(Duration::from_millis(requested_ms),async{
        let mut ch=timeout(Duration::from_millis(HANDSHAKE_MS),Channel::connect_with_handover(host,key,CONTROLLER))
            .await.map_err(|_|HandoverFailureStage("signaling_auth_timeout"))?
            .map_err(|e|if e.is::<HandoverUnavailable>(){e}else{HandoverFailureStage("signaling_auth").into()})?;
        log::info!("ZZLink migration: signed handover signaling authenticated");
        let open_nonce=nonce();
        let open=ch.open_handover(target.to_owned(),open_nonce.clone(),requested_ms,&hint)
            .map_err(|_|HandoverFailureStage("open_policy"))?;
        ch.send(open).await.map_err(|_|HandoverFailureStage("open_send"))?;
        let invite=timeout(Duration::from_millis(HANDSHAKE_MS),ch.recv())
            .await.map_err(|_|HandoverFailureStage("invitation_timeout"))?
            .map_err(|_|HandoverFailureStage("invitation_unavailable"))?;
        let HandoverInvitation{mut session,route_hint}=Session::invite_handover(&ch,&invite,Some(target),Some(&open_nonce),&hint)
            .map_err(|_|HandoverFailureStage("invitation_rejected"))?;
        log::info!("ZZLink migration: signed handover invitation accepted");
        let negotiation=timeout(Duration::from_millis(session.attempt_ms),
            negotiate_profile(&mut ch,&mut session,true,false,true,Some(evidence.clone()))).await;
        let stream=negotiation
            .map_err(|_|HandoverFailureStage(if evidence.load(Ordering::Acquire){"verified_exchange_deadline"}else{"ice_deadline"}))?
            .map_err(|e|HandoverFailureStage(if e.is::<SessionRetired>(){"session_retired"}else{"ice_or_dtls"}))?;
        let guard=RtcGuard(Some(stream));
        let mut conn=Stream::WebRTC(guard.stream().clone());
        if crate::client::Client::secure_connection(target,session.signed_id_pk.clone(),key,&mut conn).await
            .map_err(|_|HandoverFailureStage("peer_identity"))?.is_none()||!conn.is_secured(){
            return Err(HandoverFailureStage("peer_identity").into());
        }
        let transcript=session.handover_transcript(&conn,&route_hint).await.map_err(|_|HandoverFailureStage("transcript"))?;
        Ok((conn,transcript,guard))
    }).await;
    outcome.map_err(|_|HandoverFailureStage(if evidence.load(Ordering::Acquire){"verified_exchange_deadline"}else{"attempt_deadline"}))?
}

// Advertise application wrapping only when the real controlled endpoint has
// positively negotiated the server's signed handover signaling capability.
static HANDOVER_LISTENER_READY:std::sync::atomic::AtomicBool=std::sync::atomic::AtomicBool::new(false);
pub(crate) fn handover_listener_ready()->bool{
    HANDOVER_LISTENER_READY.load(std::sync::atomic::Ordering::Acquire)
}
struct HandoverReadyGuard;
impl Drop for HandoverReadyGuard{
    fn drop(&mut self){HANDOVER_LISTENER_READY.store(false,std::sync::atomic::Ordering::Release);}
}

#[cfg(not(target_os = "ios"))]
async fn listen_once(server: crate::server::ServerPtr, host: &str, key: &str, authenticated:&mut bool) -> ResultType<()> {
    // A failed optional capability must not disable the ordinary RTC listener.
    let want_handover=crate::zzlink::bootstrap::host_requested();
    let mut ch=if want_handover{
        match timeout(Duration::from_millis(HANDSHAKE_MS),Channel::connect_with_handover(host,key,CONTROLLED)).await{
            Ok(Ok(ch))=>ch,
            _=>timeout(Duration::from_millis(HANDSHAKE_MS),Channel::connect(host,key,CONTROLLED)).await??,
        }
    }else{
        timeout(Duration::from_millis(HANDSHAKE_MS),Channel::connect(host,key,CONTROLLED)).await??
    };
    *authenticated=true;
    let _handover_ready=HandoverReadyGuard;
    let handover_ready=want_handover && ch.capabilities&(CAP_DURATION|CAP_HANDOVER)==(CAP_DURATION|CAP_HANDOVER);
    HANDOVER_LISTENER_READY.store(handover_ready,std::sync::atomic::Ordering::Release);
    log::info!("Authenticated WebRTC listener available; migration requested={}, negotiated={}",want_handover,handover_ready);
    let mut keep = hbb_common::tokio::time::interval(Duration::from_secs(15));
    keep.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        if !listener_enabled() || Config::get_rendezvous_server() != host
            || want_handover!=crate::zzlink::bootstrap::host_requested() {
            bail!("RTC listener policy or server changed");
        }
        tokio::select! {
            biased;
            _=keep.tick()=>{
                if ch.pending_ping.is_some(){bail!("RTC heartbeat timed out");}
                let ping=ch.control(PING,String::new(),Bytes::new())?;
                ch.send(ping.clone()).await?;
                ch.pending_ping=Some(ping);
            }
            msg=ch.recv()=>{
                let m=msg?;
                if m.kind==PING {
                    ch.accept_ping(&m)?;
                    continue;
                }
                if m.kind!=INVITE {continue;}
                let (mut s,handover_hint)=if m.payload.starts_with(HANDOVER_MAGIC){
                    if m.payload.len()!=HANDOVER_LEN {continue;}
                    let hint:[u8;32]=m.payload[8..].try_into()?;
                    let Ok(mut invite)=Session::invite_handover(&ch,&m,None,None,&hint) else {continue;};
                    if !crate::zzlink::owner_control::has_live_hint(&hint){
                        let _=signal_send(&mut ch,&mut invite.session,CLOSE,Bytes::new()).await;
                        continue;
                    }
                    (invite.session,Some(invite.route_hint))
                }else{
                    (Session::invite(&ch,&m,None,None)?,None)
                };
                log::info!("RTC listener: signed peer invitation verified; agreed negotiation {}ms",s.attempt_ms);
                let agreed=s.attempt_ms;
                let result=timeout(Duration::from_millis(agreed),negotiate_profile(&mut ch,&mut s,false,false,handover_hint.is_some(),None)).await;
                // Negotiation sends its own paced signed heartbeats. Skip/reset
                // elapsed idle ticks instead of bursting and falsely timing out.
                keep.reset();
                match result {
                    Ok(Ok(stream))=>{
                        let guard=RtcGuard(Some(stream));
                        // Recheck nomination while the PC is still RAII-owned.
                        // A disappearing pair or canceled listener cannot leak it.
                        let Some(addr)=guard.stream().selected_remote_addr().await else {continue;};
                        if !listener_enabled() || !valid_candidate_addr(addr){continue;}
                        if let Some(hint)=handover_hint {
                            tokio::spawn(async move{
                                let mut conn=Stream::WebRTC(guard.stream().clone());
                                let (sk,pk)=Config::get_key_pair();
                                if crate::server::identity_handshake_with_identity(&mut conn,true,Config::get_id(),sk,pk).await.is_err(){return;}
                                if let Ok(transcript)=s.handover_transcript(&conn,&hint).await {
                                    let _=crate::zzlink::owner_control::dispatch_candidate(hint,conn,transcript,guard);
                                }
                            });
                            continue;
                        }
                        let server=server.clone();
                        let peer_id=s.other.clone();
                        tokio::spawn(async move{
                            let _=crate::server::create_tcp_connection(server,Stream::WebRTC(guard.stream().clone()),addr,true,crate::server::ConnectionMeta{rtc_peer_id:Some(peer_id),..Default::default()}).await;
                            drop(guard);
                        });
                    }
                    Ok(Err(err)) if err.is::<SessionRetired>()=>{
                        log::info!("RTC listener: signed session ended; retaining authenticated listener");
                    }
                    _=>{log::info!("RTC listener: ICE/DTLS negotiation failed or expired");let _=signal_send(&mut ch,&mut s,CLOSE,Bytes::new()).await;}
                }
            }
        }
    }
}
/// Fixed-address IP policies cannot be safely carried across ICE re-nomination.
/// Preserve native admission instead. Use the exact existing option snapshot
/// and wildcard semantics; never rewrite either rule list.
#[cfg(not(target_os = "ios"))]
fn has_fixed_address_policy(options: &std::collections::HashMap<String, String>) -> bool {
    let entries = |k: &str| {
        options
            .get(k)
            .map(|s| {
                s.split(',')
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    };
    let whitelist = entries("whitelist");
    let restricted_whitelist = !whitelist.is_empty() && !whitelist.contains(&"0.0.0.0");
    restricted_whitelist || !entries(base::config::keys::OPTION_IP_BLACKLIST).is_empty()
}

#[cfg(not(target_os = "ios"))]
pub(crate) fn listener_enabled() -> bool {
    // Service uses explicitly synced user preference; mobile/portable may read
    // the same local preference. Never infer consent solely from a public server.
    #[cfg(target_os = "android")]
    let enabled = crate::get_webrtc_requested();
    #[cfg(not(target_os = "android"))]
    let enabled = if crate::platform::is_installed() {
        Config::get_option("enable-webrtc-listener") == "Y"
    } else {
        crate::get_webrtc_requested()
    };
    enabled
        && !Config::is_proxy()
        && !config::is_outgoing_only()
        && !config::option2bool("stop-service", &Config::get_option("stop-service"))
        && !config::is_disable_tcp_listen()
        && !has_fixed_address_policy(&Config::get_options())
}
#[cfg(not(target_os = "ios"))]
async fn until_rtc_restart<F:std::future::Future>(restart:&mut tokio::sync::watch::Receiver<u64>,work:F)->Option<F::Output>{
    tokio::select!{biased;_ = restart.changed()=>None,result=work=>Some(result)}
}
#[cfg(not(target_os = "ios"))]
fn claim_fast_listener_recovery(last:&mut Option<tokio::time::Instant>,now:tokio::time::Instant,authenticated:bool)->bool{
    if !authenticated || last.is_some_and(|at|now.saturating_duration_since(at)<Duration::from_secs(30)){return false;}
    *last=Some(now);true
}
#[cfg(not(target_os = "ios"))]
pub(crate) async fn listener(server: crate::server::ServerPtr) {
    let mut delay = 5u64;
    let mut last_fast_recovery=None;
    let mut previous = String::new();
    let mut restart=crate::rendezvous_mediator::rtc_restart_receiver();
    loop {
        let enabled = listener_enabled();
        let host = Config::get_rendezvous_server();
        if !enabled {
            previous.clear();
            delay = 5;
            let _=until_rtc_restart(&mut restart,tokio::time::sleep(Duration::from_secs(2))).await;
            continue;
        }
        if previous != host {
            previous = host.clone();
            delay = 5;
        }
        let start = tokio::time::Instant::now();
        let mut authenticated=false;
        let result=until_rtc_restart(&mut restart,async {
            let key=crate::get_key(true).await;
            listen_once(server.clone(),&host,&key,&mut authenticated).await
        }).await;
        match result {
            None=>{delay=5;continue;}, // Established RTC data tasks are independently owned.
            Some(Err(_))=>log::debug!("RTC listener disconnected or unavailable; bounded reconnect"),
            Some(Ok(()))=>{},
        }
        if start.elapsed() > Duration::from_secs(20) {delay=5;}
        // A previously proven listener gets one quick recovery per 30s.
        // Repeated failures and unauthenticated channels keep the old backoff.
        let now=tokio::time::Instant::now();
        let fast=listener_enabled() && Config::get_rendezvous_server()==host
            && claim_fast_listener_recovery(&mut last_fast_recovery,now,authenticated);
        let until=now+if fast{Duration::from_millis(300)}else{Duration::from_secs(delay)};
        let mut interrupted=false;
        while tokio::time::Instant::now()<until && listener_enabled() && Config::get_rendezvous_server()==host {
            let remaining=until.saturating_duration_since(tokio::time::Instant::now()).min(Duration::from_secs(1));
            if until_rtc_restart(&mut restart,tokio::time::sleep(remaining)).await.is_none(){interrupted=true;break;}
        }
        delay=if interrupted||fast {5}else{(delay*2).min(60)};
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn enrollment_proof_pinned_root_and_exact_identity() {
        sodiumoxide_init_for_enrollment_test();
        let (root,root_sk)=sign::gen_keypair();let (pk,sk)=sign::gen_keypair();let (fake,fake_sk)=sign::gen_keypair();
        let id="1234567890";
        let hello=RtcControl{version:VERSION,kind:HELLO,role:CONTROLLER,peer_id:id.into(),nonce:nonce(),capabilities:CAP_DURATION,..Default::default()};
        let mut challenge=RtcControl{version:VERSION,kind:ENROLL_CHALLENGE,role:CONTROLLER,peer_id:id.into(),nonce:hello.nonce.clone(),channel:nonce(),challenge:nonce(),payload:Bytes::from_static(ENROLL_PURPOSE),capabilities:CAP|CAP_DURATION,..Default::default()};
        sign_frame(&mut challenge,&root_sk);
        let endpoint="wss://127.0.0.1:443/ws/rtc";
        let proof=prepare_enrollment_proof(endpoint,id,&hello,&challenge,&root,&pk,&sk,pk.as_ref()).unwrap();
        assert_eq!(proof.kind,ENROLL_PROVE);assert!(verify(&proof,&pk));
        let mut receipt=RtcControl{kind:ENROLL_READY,..proof.clone()};sign_frame(&mut receipt,&root_sk);
        assert!(validate_enrollment_receipt(&receipt,&proof,&root));
        let mut forged=receipt.clone();sign_frame(&mut forged,&fake_sk);
        assert!(!validate_enrollment_receipt(&forged,&proof,&root));
        let mut altered=receipt.clone();altered.payload=Bytes::from_static(b"other endpoint");sign_frame(&mut altered,&root_sk);
        assert!(!validate_enrollment_receipt(&altered,&proof,&root));
        assert_eq!(&proof.payload[..4],ENROLL_PURPOSE);assert_eq!(&proof.payload[4..36],pk.as_ref());
        assert_ne!(proof.payload,prepare_enrollment_proof("wss://127.0.0.1:444/ws/rtc",id,&hello,&challenge,&root,&pk,&sk,pk.as_ref()).unwrap().payload);
        assert!(prepare_enrollment_proof(endpoint,id,&hello,&challenge,&fake,&pk,&sk,pk.as_ref()).is_err());
        assert!(prepare_enrollment_proof(endpoint,id,&hello,&challenge,&root,&pk,&sk,fake.as_ref()).is_err());
        let mut forged=challenge.clone();forged.nonce=nonce();sign_frame(&mut forged,&root_sk);
        assert!(prepare_enrollment_proof(endpoint,id,&hello,&forged,&root,&pk,&sk,pk.as_ref()).is_err());
        let mut forged=challenge.clone();sign_frame(&mut forged,&fake_sk);
        assert!(prepare_enrollment_proof(endpoint,id,&hello,&forged,&root,&pk,&sk,pk.as_ref()).is_err());
    }
    #[cfg(feature="zzlink-ice-quic-experimental")]
    #[tokio::test(flavor="multi_thread")]
    #[ignore="requires explicit isolated local enrollment TLS proxy and ephemeral server pins"]
    async fn real_controller_enrollment_over_verified_wss() -> ResultType<()> {
        assert_eq!(std::env::var("ZZDESK_QA_ENROLLMENT").as_deref(),Ok("1"));
        let dir=std::path::PathBuf::from(std::env::var("ZZDESK_QA_ENROLL_DIR")?);
        assert!(dir.is_absolute()&&dir.is_dir()&&dir.file_name().and_then(|s|s.to_str()).is_some_and(|s|s.starts_with("enrollment-wss-fixture-")));
        let info:serde_json::Value=serde_json::from_slice(&std::fs::read(dir.join("ready.json"))?)?;
        let backend:SocketAddr=info["ws"].as_str().unwrap().parse()?;
        assert_eq!(backend.ip(),IpAddr::V4(std::net::Ipv4Addr::LOCALHOST));
        let root=crate::get_rs_pk(info["root"].as_str().unwrap()).unwrap();
        let target_id=info["controlled_id"].as_str().unwrap().to_owned();
        let controller_id=info["controller_id"].as_str().unwrap().to_owned();
        let tp=sign::PublicKey::from_slice(&hbb_common::base64::decode(info["controlled_pk"].as_str().unwrap())?).unwrap();
        let ts=sign::SecretKey::from_slice(&hbb_common::base64::decode(info["controlled_sk"].as_str().unwrap())?).unwrap();
        let mut ca_params=rcgen::CertificateParams::new(Vec::<String>::new())?;
        ca_params.is_ca=rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        let ca_key=rcgen::KeyPair::generate()?;
        let ca=ca_params.self_signed(&ca_key)?;
        let params=rcgen::CertificateParams::new(vec!["127.0.0.1".into()])?;
        let leaf_key=rcgen::KeyPair::generate()?;
        let leaf=params.signed_by(&leaf_key,&ca,&ca_key)?;
        std::fs::write(dir.join("ca.pem"),ca.pem())?;
        std::fs::write(dir.join("leaf.pem"),leaf.pem())?;
        std::fs::write(dir.join("leaf-key.pem"),leaf_key.serialize_pem())?;
        // SSL_CERT_FILE affects only this explicitly isolated test process, never system trust.
        std::env::set_var("SSL_CERT_FILE",dir.join("ca.pem"));
        let proxy=std::process::Command::new("python")
            .arg(dir.join("tls_proxy.py")).arg(backend.port().to_string()).arg(&dir)
            .spawn()?;
        struct ChildGuard(std::process::Child);
        impl Drop for ChildGuard {fn drop(&mut self){let _=self.0.kill();let _=self.0.wait();}}
        let _guard=ChildGuard(proxy);
        let endpoint=timeout(Duration::from_secs(10),async{
            loop {
                if let Ok(port)=std::fs::read_to_string(dir.join("proxy.port")) {
                    break Ok::<_,hbb_common::anyhow::Error>(format!("wss://127.0.0.1:{}/ws/rtc",port.trim().parse::<u16>()?));
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }).await??;
        eprintln!("fixture target strict TLS and normal authentication");
        let mut target=Channel::connect_identity_with_cap(&endpoint,root,target_id.clone(),tp,ts,CONTROLLED,CAP_DURATION).await?;
        let (cp,cs)=sign::gen_keypair();
        eprintln!("fixture fresh controller strict TLS enrollment");
        let mut controller=Channel::connect_identity_with_enrollment_policy(&endpoint,root,controller_id.clone(),cp,cs.clone(),CONTROLLER,CAP_DURATION,
            |id,_,pk|if id==controller_id {Some(pk.0.to_vec())}else{None}).await?;
        eprintln!("fixture authenticated, request invitation");
        let open_nonce=nonce();
        let open=controller.open(target_id.clone(),open_nonce.clone(),ATTEMPT_MS)?;
        controller.send(open).await?;
        let ci=timeout(Duration::from_secs(3),controller.recv()).await??;
        let ti=timeout(Duration::from_secs(3),target.recv()).await??;
        let c=Session::invite(&controller,&ci,Some(&target_id),Some(&open_nonce))?;
        let t=Session::invite(&target,&ti,None,None)?;
        assert_eq!(c.id,t.id);
        // Reconnect through the original path, with no enrollment callback allowed.
        eprintln!("fixture invitation accepted, close previous controller channel");
        drop(controller);
        let closed=timeout(Duration::from_secs(3),target.recv()).await??;
        assert_eq!(authenticated_server_error(&closed,&root,&target.channel,&target_id,CONTROLLED,&t.id),Some(true));
        assert_eq!(closed.reason,"closed");
        eprintln!("fixture previous controller closed, ordinary reconnect");
        let _repeat=Channel::connect_identity_with_cap(&endpoint,root,controller_id,cp,cs,CONTROLLER,CAP_DURATION).await?;
        std::fs::write(dir.join("done"),b"ok")?;
        Ok(())
    }
    fn sodiumoxide_init_for_enrollment_test(){hbb_common::sodiumoxide::init().unwrap();}

    use super::*;
    #[tokio::test]
    async fn sustained_feedback_requires_complete_signed_exchange_at_deadline(){
        // Exercise the same timeout/drop boundary used by the real handover.
        for (signed,complete,sent,received,age,verified,expected) in [
            (true,true,1,1,4,false,true),
            (false,true,1,1,4,false,false),
            (true,false,1,1,4,false,false),
            (true,true,0,1,4,false,false),
            (true,true,1,0,4,false,false),
            (true,true,1,1,1,false,false),
            (true,true,1,1,4,true,false),
        ]{
            let evidence=Arc::new(AtomicBool::new(false));
            let probe=evidence.clone();
            let result=timeout(Duration::from_millis(1),async move{
                let mut _diagnostics=RtcIceDiagnostics::default();
                _diagnostics.signed_sdp_ready=signed;
                _diagnostics.local_complete=complete;
                _diagnostics.local_sent=sent;
                _diagnostics.remote_added=received;
                _diagnostics.verified_direct=verified;
                _diagnostics.bilateral_since=Some(Instant::now()-Duration::from_secs(age));
                _diagnostics.handover_evidence=Some(probe);
                std::future::pending::<()>().await;
            }).await;
            assert!(result.is_err());
            assert_eq!(evidence.load(Ordering::Acquire),expected);
        }
    }
    #[test]
    fn retired_server_error_requires_exact_signed_session_and_identity(){
        let (pk,sk)=sign::gen_keypair();
        let channel=nonce();let session=nonce();
        let mut m=RtcControl{version:VERSION,kind:ERROR,role:CONTROLLED,peer_id:"device".into(),
            channel:channel.clone(),session:session.clone(),reason:"closed".into(),..Default::default()};
        sign_frame(&mut m,&sk);
        assert_eq!(authenticated_server_error(&m,&pk,&channel,"device",CONTROLLED,&session),Some(true));
        assert_eq!(authenticated_server_error(&m,&pk,&channel,"other",CONTROLLED,&session),None);
        assert_eq!(authenticated_server_error(&m,&pk,&channel,"device",CONTROLLED,&nonce()),None);
        m.reason="forged".into();
        assert_eq!(authenticated_server_error(&m,&pk,&channel,"device",CONTROLLED,&session),None);
        m.session=Bytes::new();sign_frame(&mut m,&sk);
        assert_eq!(authenticated_server_error(&m,&pk,&channel,"device",CONTROLLED,&session),Some(false));
    }
    #[cfg(not(target_os="ios"))]
    #[test]
    fn rapid_listener_recovery_requires_authentication_and_is_rate_limited(){
        let now=tokio::time::Instant::now();let mut last=None;
        assert!(!claim_fast_listener_recovery(&mut last,now,false));
        assert!(claim_fast_listener_recovery(&mut last,now,true));
        assert!(!claim_fast_listener_recovery(&mut last,now+Duration::from_secs(29),true));
        assert!(claim_fast_listener_recovery(&mut last,now+Duration::from_secs(30),true));
    }
    #[test]
    fn signed_fields_and_replay() {
        let (pk, sk) = sign::gen_keypair();
        let mut m = RtcControl {
            version: 1,
            kind: OPEN,
            peer_id: "abc".into(),
            target_id: "def".into(),
            nonce: nonce(),
            channel: nonce(),
            role: 1,
            ..Default::default()
        };
        sign_frame(&mut m, &sk);
        assert!(verify(&m, &pk));
        m.target_id = "other".into();
        assert!(!verify(&m, &pk));
    }
    #[test]
    fn session_rejects_replay_and_cross_session() {
        let (pk, sk) = sign::gen_keypair();
        let mut s = Session {
            id: nonce(),
            own: "target".into(),
            other: "controller".into(),
            channel: nonce(),
            other_channel: nonce(),
            role: CONTROLLED,
            other_pk: pk,
            signed_id_pk: Vec::new(),
            send_seq: 0,
            recv_seq: 0,
            received_candidates: 0,
            attempt_ms:ATTEMPT_MS,
        };
        let mut m = RtcControl {
            version: 1,
            kind: ICE,
            peer_id: s.other.clone(),
            target_id: s.own.clone(),
            channel: s.other_channel.clone(),
            other_channel: s.channel.clone(),
            session: s.id.clone(),
            role: CONTROLLER,
            seq: 0,
            ..Default::default()
        };
        sign_frame(&mut m, &sk);
        assert!(s.incoming(&m).is_ok());
        assert!(s.incoming(&m).is_err());
        m.seq = 1;
        m.session = nonce();
        sign_frame(&mut m, &sk);
        assert!(s.incoming(&m).is_err());
        m.session = s.id.clone();
        sign_frame(&mut m, &sk);
        m.payload = Bytes::from_static(b"changed");
        assert!(s.incoming(&m).is_err());
    }
    #[test]
    fn candidate_validation() {
        for (addr, port, typ, expected) in [
            ("127.0.0.1", 5000, "host", false),
            ("169.254.1.2", 5000, "host", false),
            ("224.0.0.1", 5000, "host", false),
            ("0.0.0.0", 5000, "host", false),
            ("192.168.3.2", 5000, "host", true),
            ("192.168.3.2", 22, "host", false),
            ("192.168.3.2", 5000, "relay", false),
            ("::1", 5000, "host", false),
        ] {
            let c=serde_json::json!({"candidate":format!("candidate:1 1 udp 123 {addr} {port} typ {typ}")}).to_string();
            assert_eq!(candidate(c.as_bytes()).is_some(), expected);
        }
    }
    #[cfg(not(target_os = "ios"))]
    #[test]
    fn fixed_address_policy_disables_only_restricted_rtc() {
        let mut options = std::collections::HashMap::new();
        assert!(!has_fixed_address_policy(&options));
        options.insert("whitelist".to_owned(), " ,  ".to_owned());
        assert!(!has_fixed_address_policy(&options));
        options.insert("whitelist".to_owned(), "0.0.0.0,192.168.3.2".to_owned());
        assert!(!has_fixed_address_policy(&options));
        options.insert(
            "whitelist".to_owned(),
            "192.168.3.2, 198.51.100.0/24".to_owned(),
        );
        assert!(has_fixed_address_policy(&options));
        options.insert("whitelist".to_owned(), "0.0.0.0".to_owned());
        options.insert(
            base::config::keys::OPTION_IP_BLACKLIST.to_owned(),
            "198.51.100.9".to_owned(),
        );
        assert!(has_fixed_address_policy(&options));
        options.insert(
            base::config::keys::OPTION_IP_BLACKLIST.to_owned(),
            " , ".to_owned(),
        );
        assert!(!has_fixed_address_policy(&options));
    }
    #[tokio::test]
    async fn adopted_pc_guard_closes_if_selected_address_disappears() -> ResultType<()> {
        let stream=WebRTCStream::new_authenticated("", &nonce(), ATTEMPT_MS, true).await?;
        let mut witness=stream.clone();
        {
            let guard=RtcGuard(Some(stream));
            assert!(guard.stream().selected_remote_addr().await.is_none());
            // Listener address lookup returned None: dropping this otherwise
            // adopted PC must close it, not leave it in the process cache.
        }
        let error=witness.wait_connected(3000).await.unwrap_err().to_string();
        assert!(error.contains("WebRTC connection closed:"),"unexpected terminal result: {error}");
        Ok(())
    }
    #[tokio::test]
    async fn real_pc_guard_releases_on_canceled_attempt_and_failed_kx() -> ResultType<()> {
        for cancel in [true,false] {
            let stream=WebRTCStream::new_authenticated("", &nonce(), ATTEMPT_MS, true).await?;
            let mut witness=stream.clone();
            if cancel {
                let r=timeout(Duration::from_millis(20),async move {
                    let _guard=RtcGuard(Some(stream));
                    std::future::pending::<()>().await;
                }).await;
                assert!(r.is_err());
            } else {
                let r:ResultType<()> = async move {
                    let guard=RtcGuard(Some(stream));
                    let mut conn=Stream::WebRTC(guard.stream().clone());
                    // No trusted identity was supplied; managed KX must fail
                    // locally (no production connection or real user ID).
                    crate::client::Client::secure_connection("synthetic-test",vec![],hbb_common::config::RS_PUB_KEY,&mut conn).await?;
                    Ok(())
                }.await;
                assert!(r.is_err());
            }
            let error=witness.wait_connected(3000).await.unwrap_err().to_string();
            assert!(error.contains("WebRTC connection closed:"),"unexpected terminal result: {error}");
        }
        Ok(())
    }
    #[cfg(not(target_os = "ios"))]
    #[tokio::test]
    async fn explicit_restart_interrupts_retry_and_active_listener_without_lost_event(){
        for event_before_wait in [true,false] {
            let (tx,mut rx)=tokio::sync::watch::channel(0u64);
            if event_before_wait {tx.send_replace(1);}
            let work=until_rtc_restart(&mut rx,std::future::pending::<()>());
            tokio::pin!(work);
            if !event_before_wait {
                assert!(hbb_common::futures::poll!(work.as_mut()).is_pending());
                tx.send_replace(1);
            }
            assert!(timeout(Duration::from_millis(100),work).await.unwrap().is_none());
        }
        let (_tx,mut rx)=tokio::sync::watch::channel(0u64);
        // With no restart, the disabled/idle wait completes normally.
        assert!(until_rtc_restart(&mut rx,tokio::time::sleep(Duration::from_millis(10))).await.is_some());
    }
    #[test]
    fn candidate_aggregate_counts_type_family_without_exposing_addresses(){
        let mut c=IceCandidateCounts::default();
        for (ip,typ) in [("192.168.1.2","host"),("198.51.100.2","srflx"),("2001:db8::2","srflx"),("198.51.100.3","prflx"),("127.0.0.1","host")] {
            let data=serde_json::json!({"candidate":format!("candidate:1 1 udp 123 {ip} 5000 typ {typ}")}).to_string();
            let _=c.observe(data.as_bytes());
        }
        assert_eq!((c.host_v4,c.host_v6,c.srflx_v4,c.srflx_v6,c.prflx_v4,c.prflx_v6,c.rejected),(1,0,1,1,1,0,1));
    }
    #[test]
    fn signed_duration_default_bound_and_legacy_compatibility(){
        assert_eq!(requested_attempt_ms(false,60_000),10_000);
        assert_eq!(requested_attempt_ms(true,2500),10_000);
        assert_eq!(requested_attempt_ms(true,20_000),20_000);
        assert_eq!(requested_attempt_ms(true,99_900),60_000);
        assert_eq!(agreed_attempt_ms(&[],CAP,Some(10_000)).unwrap(),10_000);
        assert!(agreed_attempt_ms(&20_000u32.to_be_bytes(),CAP,Some(20_000)).is_err());
        assert_eq!(agreed_attempt_ms(&20_000u32.to_be_bytes(),CAP|CAP_DURATION,Some(20_000)).unwrap(),20_000);
        assert_eq!(agreed_attempt_ms(&60_000u32.to_be_bytes(),CAP|CAP_DURATION,None).unwrap(),60_000);
        for bad in [0u32,9_999,60_001,u32::MAX]{assert!(agreed_attempt_ms(&bad.to_be_bytes(),CAP|CAP_DURATION,None).is_err());}
        assert!(agreed_attempt_ms(&60_000u32.to_be_bytes(),CAP|CAP_DURATION,Some(20_000)).is_err());
        assert!(agreed_attempt_ms(&[],CAP|CAP_DURATION,None).is_err());
    }
    #[tokio::test]
    async fn handover_invite_is_distinct_and_never_an_ordinary_login() {
        use hbb_common::tcp::FramedStream;
        use tokio::net::{TcpListener,TcpStream};
        let (root,root_sk)=sign::gen_keypair();
        let (_own,own_sk)=sign::gen_keypair();
        let (peer,_)=sign::gen_keypair();
        let listener=TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (a,b)=tokio::join!(TcpStream::connect(listener.local_addr().unwrap()),listener.accept());
        let stream=a.unwrap(); let _remote=b.unwrap().0;
        let la=stream.local_addr().unwrap();
        let mut ch=Channel{
            stream:Stream::Tcp(FramedStream::from(stream,la)),root,
            own_id:"controller1".into(),role:CONTROLLER,channel:nonce(),sk:own_sk,
            ctl_seq:0,pending_ping:None,capabilities:CAP|CAP_DURATION|CAP_HANDOVER,
            requested_open_ms:ATTEMPT_MS,
        };
        let hint=[0x2a;32]; let open_nonce=nonce();
        let open=ch.open_handover("controlled1".into(),open_nonce.clone(),20_000,&hint).unwrap();
        assert_eq!(open.payload.len(),HANDOVER_LEN);
        assert_eq!(&open.payload[..8],b"ZZL1\0\0N ");
        let signed_id=hbb_common::rendezvous_proto::IdPk {
            id:"controlled1".into(),pk:peer.0.to_vec().into(),..Default::default()
        }.write_to_bytes().unwrap();
        let mut invite=RtcControl {
            version:VERSION,kind:INVITE,role:CONTROLLER,
            peer_id:"controller1".into(),target_id:"controlled1".into(),
            channel:ch.channel.clone(),other_channel:nonce(),session:nonce(),
            nonce:open_nonce.clone(),peer_pk:peer.0.to_vec().into(),
            signed_id_pk:sign::sign(&signed_id,&root_sk).into(),
            payload:open.payload.clone(),..Default::default()
        };
        sign_frame(&mut invite,&root_sk);
        let accepted=Session::invite_handover(&ch,&invite,Some("controlled1"),Some(&open_nonce),&hint).unwrap();
        assert_eq!(accepted.route_hint,hint);
        assert_eq!(accepted.session.attempt_ms,20_000);
        assert!(Session::invite(&ch,&invite,Some("controlled1"),Some(&open_nonce)).is_err());
        assert!(Session::invite_handover(&ch,&invite,Some("controlled1"),Some(&open_nonce),&[0x33;32]).is_err());
        // A relay or rendezvous MITM cannot truncate the payload to convert
        // the signed handover into a normal invite on either endpoint.
        let mut tamper=invite.clone();
        tamper.payload=20_000u32.to_be_bytes().to_vec().into();
        assert!(Session::invite(&ch,&tamper,Some("controlled1"),Some(&open_nonce)).is_err());
        sign_frame(&mut tamper,&root_sk);
        assert!(Session::invite(&ch,&tamper,Some("controlled1"),Some(&open_nonce)).is_ok());
        assert!(Session::invite_handover(&ch,&tamper,Some("controlled1"),Some(&open_nonce),&hint).is_err());
        ch.capabilities=CAP|CAP_DURATION;
        assert!(Session::invite_handover(&ch,&invite,Some("controlled1"),Some(&open_nonce),&hint).is_err());
        assert!(ch.open_handover("controlled1".into(),nonce(),20_000,&hint).is_err());
        assert!(!valid_requested_capability(CAP_HANDOVER));
        assert!(valid_requested_capability(CAP_DURATION|CAP_HANDOVER));
    }

    #[test]
    fn endpoint_policy() {
        for (host, expected) in [
            ("migration.example:31116", "wss://migration.example:443/ws/rtc"),
            ("192.0.2.5:31116", "wss://192.0.2.5:443/ws/rtc"),
            ("[2001:db8::12]:31116", "wss://[2001:db8::12]:443/ws/rtc")
        ] { assert_eq!(endpoint_with_https_port(host,443).as_deref(),Some(expected)); }
        assert_eq!(endpoint_with_https_port("migration.example:31116",31443).as_deref(),Some("wss://migration.example:31443/ws/rtc"));
        assert!(endpoint("ws://example.org/ws/id").is_none());
        assert!(endpoint("wss://example.org/ws/relay").is_none());
        assert_eq!(
            endpoint("wss://example.org:8443/ws/id").as_deref(),
            Some("wss://example.org:8443/ws/rtc")
        );
    }
}

// This test deliberately uses a separate Docker rendezvous with ephemeral device
// and server identities, and TLS trust anchored ONLY in its per-process CA.
// No user config or production identity is read or modified.
#[cfg(all(test, not(target_os = "ios")))]
mod integration {
    use super::*;
    use base::message_proto::{Message as AppMessage, TestDelay};
    use hbb_common::rendezvous_proto::RegisterPk;
    use hbb_common::tokio::net::UdpSocket;

    async fn register(addr: &str, id: &str, pk: &sign::PublicKey) -> ResultType<UdpSocket> {
        let addr = addr.parse::<SocketAddr>()?;
        if !addr.ip().is_loopback() {
            bail!("test registration must be loopback");
        }
        let sock = UdpSocket::bind("127.0.0.1:0").await?;
        let mut msg = RendezvousMessage::new();
        msg.set_register_pk(RegisterPk {
            id: id.to_owned(),
            uuid: randombytes::randombytes(16).into(),
            pk: pk.0.to_vec().into(),
            ..Default::default()
        });
        sock.send_to(&msg.write_to_bytes()?, addr).await?;
        let mut b = [0u8; 2048];
        let (n, from) = timeout(Duration::from_secs(3), sock.recv_from(&mut b)).await??;
        if from != addr {
            bail!("test registration source mismatch");
        }
        let reply = RendezvousMessage::parse_from_bytes(&b[..n])?;
        if !reply.has_register_pk_response() || reply.register_pk_response().result.value() != 0 {
            bail!("test synthetic peer not registered");
        }
        Ok(sock)
    }
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "requires isolated RTC server and ephemeral TLS fixture"]
    async fn real_server_signed_rtc_data_channel() -> ResultType<()> {
        real_signed_rtc_exchange(None,ATTEMPT_MS,0,false).await
    }
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "requires isolated RTC server and ephemeral TLS fixture"]
    async fn sole_rtc_delayed_real_signed_data_channel_beats_fast_native_backstop() -> ResultType<()> {
        let (tx,rx)=tokio::sync::watch::channel(false);
        let rtc=async move {
            // Real TLS, server/peer authentication, ICE/DTLS and encrypted app
            // exchange; delay the start just beyond a fast native completion.
            real_signed_rtc_exchange(Some(tx),ATTEMPT_MS,0,false).await?;
            Ok(true)
        };
        let native=async {tokio::time::sleep(Duration::from_millis(100)).await;Ok(false)};
        let got=crate::client::race_authenticated_rtc(native,rtc,rx,true,4000,|v|*v).await?;
        assert!(got,"fast native fallback canceled delayed real RTC negotiation");
        Ok(())
    }
    #[tokio::test(flavor="multi_thread")]
    #[ignore="requires isolated duration-capable RTC server and ephemeral TLS fixture"]
    async fn negotiated_20s_real_rtc_data_beyond_old_deadline() -> ResultType<()> {
        let (tx,rx)=tokio::sync::watch::channel(false);
        let rtc=async move {real_signed_rtc_exchange(Some(tx),20_000,11_000,false).await?;Ok(true)};
        let native=async {tokio::time::sleep(Duration::from_millis(100)).await;Ok(false)};
        let got=crate::client::race_authenticated_rtc(native,rtc,rx,true,20_000,|v|*v).await?;
        assert!(got,"signed 20s real RTC failed after 11s delayed offer");Ok(())
    }
    #[tokio::test(flavor="multi_thread")]
    #[ignore="requires isolated duration-capable RTC server and ephemeral TLS fixture"]
    async fn requested_20s_with_legacy_target_negotiates_10s() -> ResultType<()> {
        real_signed_rtc_exchange(None,20_000,0,true).await
    }
    #[tokio::test(flavor="multi_thread")]
    #[ignore="requires isolated handover-capable RTC server and ephemeral TLS fixture"]
    async fn real_handover_signed_rtc_candidate_channel() -> ResultType<()> {
        real_signed_rtc_exchange_for(None,SUSTAINED_HANDOVER_MS,0,false,true).await
    }
    async fn real_signed_rtc_exchange(ready: Option<tokio::sync::watch::Sender<bool>>,requested_ms:u64,delay_after_invite_ms:u64,legacy_target:bool) -> ResultType<()> {
        real_signed_rtc_exchange_for(ready,requested_ms,delay_after_invite_ms,legacy_target,false).await
    }
    async fn real_signed_rtc_exchange_for(ready: Option<tokio::sync::watch::Sender<bool>>,requested_ms:u64,delay_after_invite_ms:u64,legacy_target:bool,handover:bool) -> ResultType<()> {
        let endpoint = std::env::var("ZZDESK_RTC_TEST_ENDPOINT")?;
        let u = url::Url::parse(&endpoint)?;
        if u.scheme() != "wss" || u.host_str() != Some("127.0.0.1") || u.path() != "/ws/rtc" {
            bail!("test must use isolated local TLS");
        }
        // Only this explicit isolated loopback fixture uses a diagnostic logger.
        struct FixtureLogger;
        impl log::Log for FixtureLogger {
            fn enabled(&self,m:&log::Metadata<'_>)->bool { m.level()<=log::Level::Warn }
            fn log(&self,r:&log::Record<'_>) { if self.enabled(r.metadata()) { eprintln!("{}: {}",r.level(),r.args()); } }
            fn flush(&self) {}
        }
        static FIXTURE_LOGGER:FixtureLogger=FixtureLogger;
        if log::set_logger(&FIXTURE_LOGGER).is_ok(){log::set_max_level(log::LevelFilter::Warn);}
        let raw_root = std::env::var("ZZDESK_RTC_TEST_ROOT")?;
        let root =
            crate::get_rs_pk(&raw_root).ok_or_else(|| anyhow!("invalid ephemeral server pin"))?;
        let reg = std::env::var("ZZDESK_RTC_TEST_REGISTER")?;
        let controller_id = format!(
            "qa{}",
            uuid::Uuid::new_v4().simple().to_string()[..10].to_owned()
        );
        let controlled_id = format!(
            "qa{}",
            uuid::Uuid::new_v4().simple().to_string()[..10].to_owned()
        );
        let (cp, cs) = sign::gen_keypair();
        let (tp, ts) = sign::gen_keypair();
        let _controller_reg = register(&reg, &controller_id, &cp).await?;
        let _controlled_reg = register(&reg, &controlled_id, &tp).await?;
        let mut target = if handover {
            Channel::connect_identity_with_cap(&endpoint,root,controlled_id.clone(),tp,ts.clone(),CONTROLLED,CAP_DURATION|CAP_HANDOVER).await?
        } else if legacy_target {
            Channel::connect_identity_with_cap(&endpoint,root,controlled_id.clone(),tp,ts.clone(),CONTROLLED,0).await?
        }else{
            Channel::connect_identity(&endpoint,root,controlled_id.clone(),tp,ts.clone(),CONTROLLED).await?
        };
        if ready.is_some(){tokio::time::sleep(Duration::from_millis(500)).await;}
        let mut controller = if handover {
            Channel::connect_identity_with_cap(&endpoint,root,controller_id.clone(),cp,cs,CONTROLLER,CAP_DURATION|CAP_HANDOVER).await?
        } else {
            Channel::connect_identity(&endpoint, root, controller_id.clone(), cp, cs, CONTROLLER).await?
        };
        let open_nonce = nonce();
        let fixture=if handover {Some(crate::zzlink::start_real_rtc_fixture().await?)}else{None};
        let hint:[u8;32]=fixture.as_ref().map(|f|f.hint).unwrap_or_else(||randombytes::randombytes(32).try_into().unwrap());
        let open = if handover {
            controller.open_handover(controlled_id.clone(),open_nonce.clone(),requested_ms,&hint)?
        } else {
            controller.open(controlled_id.clone(),open_nonce.clone(),requested_ms)?
        };
        controller.send(open).await?;
        let invite_c = timeout(Duration::from_secs(3), controller.recv()).await??;
        let invite_t = timeout(Duration::from_secs(3), target.recv()).await??;
        let (mut c,mut t) = if handover {
            assert!(Session::invite(&controller,&invite_c,Some(&controlled_id),Some(&open_nonce)).is_err());
            assert!(Session::invite(&target,&invite_t,None,None).is_err());
            let c=Session::invite_handover(&controller,&invite_c,Some(&controlled_id),Some(&open_nonce),&hint)?;
            let t=Session::invite_handover(&target,&invite_t,None,None,&hint)?;
            assert_eq!(c.route_hint,t.route_hint);
            (c.session,t.session)
        } else {
            (Session::invite(&controller,&invite_c,Some(&controlled_id),Some(&open_nonce))?,
                Session::invite(&target,&invite_t,None,None)?)
        };
        assert_eq!(c.id, t.id);
        let expected=if legacy_target {ATTEMPT_MS}else{requested_ms};
        assert_eq!(c.attempt_ms,expected);assert_eq!(t.attempt_ms,expected);
        if let Some(ready)=ready {ready.send_replace(true);}
        if delay_after_invite_ms>0 {tokio::time::sleep(Duration::from_millis(delay_after_invite_ms)).await;}
        // Signed invitations are bound to both exact peers and session.
        let mut tamper = invite_c.clone();
        tamper.target_id = "wrong".into();
        assert!(Session::invite(&controller, &tamper, Some("wrong"), Some(&open_nonce)).is_err());
        let (a, b) = timeout(Duration::from_millis(expected), async {
            tokio::join!(
                negotiate_profile(&mut controller,&mut c,true,true,handover,None),
                negotiate_profile(&mut target,&mut t,false,true,handover,None)
            )
        })
        .await?;
        let mut a = Stream::WebRTC(a?);
        let mut b = Stream::WebRTC(b?);
        // Actual DTLS channel, actual client handshake and actual controlled
        // handshake (synthetic identity injected in-memory).
        assert_eq!(
            a.dtls_fingerprint(false).await,
            b.dtls_fingerprint(true).await
        );
        let (client, server) = tokio::join!(
            crate::client::Client::secure_connection(
                &controlled_id,
                c.signed_id_pk.clone(),
                &raw_root,
                &mut a
            ),
            crate::server::identity_handshake_with_identity(
                &mut b,
                true,
                controlled_id.clone(),
                ts.0.to_vec(),
                tp.0.to_vec()
            )
        );
        client?;
        server?;
        assert!(a.is_secured() && b.is_secured());
        if handover {
            let left=c.handover_transcript(&a,&hint).await?;
            let right=t.handover_transcript(&b,&hint).await?;
            assert_eq!(left,right);
            let mut wrong=hint;wrong[0]^=1;
            assert_ne!(left,c.handover_transcript(&a,&wrong).await?);
            return fixture.ok_or_else(||anyhow!("missing live logical fixture"))?.finish(a,b,left,right).await;
        }
        let mut m = AppMessage::new();
        m.set_test_delay(TestDelay {
            time: 123,
            ..Default::default()
        });
        a.send(&m).await?;
        let bytes = timeout(Duration::from_secs(3), b.next())
            .await?
            .ok_or_else(|| anyhow!("RTC peer closed"))??;
        assert_eq!(AppMessage::parse_from_bytes(&bytes)?.test_delay().time, 123);
        m.set_test_delay(TestDelay {
            time: 456,
            ..Default::default()
        });
        b.send(&m).await?;
        let bytes = timeout(Duration::from_secs(3), a.next())
            .await?
            .ok_or_else(|| anyhow!("RTC peer closed"))??;
        assert_eq!(AppMessage::parse_from_bytes(&bytes)?.test_delay().time, 456);
        Ok(())
    }
}
