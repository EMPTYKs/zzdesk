//! Isolated ZZLink handover control-plane lab. Never compiled in production.
//! Two independently encrypted transports are bound to the *same* previously
//! authorized session by an ephemeral secret, expected peer identity and a
//! locally verified candidate-channel transcript. This lab does not attach a
//! real application Connection, negotiate with historical releases, or claim
//! live migration. After the commit exchange begins, unilateral abort is unsafe:
//! both paths must remain live until coordinated fallback/drain.
use hbb_common::{
    anyhow::{anyhow, bail},
    sha2::{Digest, Sha256},
    sodiumoxide::{
        crypto::{auth::hmacsha256 as mac, secretbox, sign},
        randombytes,
    },
    tcp::{FramedStream, KxTranscript},
    tokio::{
        self,
        net::{TcpListener, TcpStream},
    },
    ResultType, Stream,
};

const DOMAIN: &[u8] = b"ZZLink/HandoverControl/v1\0";
const HEADER: usize = DOMAIN.len() + 2 + 32 + 8 + 32 + 32 + 32 + 16;
const SIGNED: usize = HEADER + mac::TAGBYTES;
const PACKET: usize = SIGNED + sign::SIGNATUREBYTES;
type Id = [u8; 32];

fn random_id() -> Id {
    let mut out = [0u8; 32];
    out.copy_from_slice(&randombytes::randombytes(32));
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    Controller = 1,
    Controlled = 2,
}
impl Role {
    fn other(self) -> Self {
        match self {
            Self::Controller => Self::Controlled,
            Self::Controlled => Self::Controller,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Probe = 1,
    Accept,
    Ready,
    ReadyAck,
    Barrier,
    Switch,
    SwitchAck,
    Confirm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Reserved,
    Probe,
    Accepted,
    Ready,
    Bound,
    Draining,
    Drained,
    Switching,
    SwitchAck,
    Direct,
    Aborted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Route {
    Relay,
    Direct,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Barrier {
    tx: u64,
    rx: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Control {
    stage: Stage,
    role: Role,
    session: Id,
    epoch: u64,
    path: Id,
    a: Id,
    b: Id,
    barrier: Barrier,
}

impl Control {
    fn encode(&self, secret: &mac::Key, identity: &sign::SecretKey) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(PACKET);
        bytes.extend_from_slice(DOMAIN);
        bytes.extend_from_slice(&[self.stage as u8, self.role as u8]);
        bytes.extend_from_slice(&self.session);
        bytes.extend_from_slice(&self.epoch.to_be_bytes());
        bytes.extend_from_slice(&self.path);
        bytes.extend_from_slice(&self.a);
        bytes.extend_from_slice(&self.b);
        bytes.extend_from_slice(&self.barrier.tx.to_be_bytes());
        bytes.extend_from_slice(&self.barrier.rx.to_be_bytes());
        let tag = mac::authenticate(&bytes, secret);
        bytes.extend_from_slice(&tag.0);
        let sig = sign::sign_detached(&bytes, identity);
        bytes.extend_from_slice(&sig.to_bytes());
        bytes
    }

    fn decode(bytes: &[u8], secret: &mac::Key, remote: &sign::PublicKey) -> ResultType<Self> {
        if bytes.len() != PACKET || !bytes.starts_with(DOMAIN) {
            bail!("invalid handover framing");
        }
        let tag = mac::Tag::from_slice(&bytes[HEADER..SIGNED])
            .ok_or_else(|| anyhow!("invalid handover MAC"))?;
        if !mac::verify(&tag, &bytes[..HEADER], secret) {
            bail!("wrong handover session secret");
        }
        let sig = sign::Signature::from_bytes(&bytes[SIGNED..])
            .map_err(|_| anyhow!("invalid handover signature"))?;
        if !sign::verify_detached(&sig, &bytes[..SIGNED], remote) {
            bail!("wrong handover identity");
        }
        let mut body = &bytes[DOMAIN.len()..HEADER];
        let stage = match take::<1>(&mut body)?[0] {
            1 => Stage::Probe,
            2 => Stage::Accept,
            3 => Stage::Ready,
            4 => Stage::ReadyAck,
            5 => Stage::Barrier,
            6 => Stage::Switch,
            7 => Stage::SwitchAck,
            8 => Stage::Confirm,
            _ => bail!("unsupported handover stage"),
        };
        let role = match take::<1>(&mut body)?[0] {
            1 => Role::Controller,
            2 => Role::Controlled,
            _ => bail!("invalid handover role"),
        };
        let frame = Self {
            stage,
            role,
            session: take(&mut body)?,
            epoch: u64::from_be_bytes(take(&mut body)?),
            path: take(&mut body)?,
            a: take(&mut body)?,
            b: take(&mut body)?,
            barrier: Barrier {
                tx: u64::from_be_bytes(take(&mut body)?),
                rx: u64::from_be_bytes(take(&mut body)?),
            },
        };
        if !body.is_empty() {
            bail!("trailing handover data");
        }
        Ok(frame)
    }
}

fn take<const N: usize>(buf: &mut &[u8]) -> ResultType<[u8; N]> {
    if buf.len() < N {
        bail!("short handover control");
    }
    let (part, tail) = buf.split_at(N);
    *buf = tail;
    Ok(part.try_into()?)
}

/// Lifetime of a live authenticated session; not cloneable (epoch allocation
/// cannot fork). Both endpoints must agree on a fresh epoch and verified
/// candidate binding over the existing authorized session before reserve().
struct Session {
    id: Id,
    role: Role,
    secret: mac::Key,
    local: sign::SecretKey,
    remote: sign::PublicKey,
    last_epoch: u64,
}

impl Session {
    fn reserve(&mut self, path: Id, epoch: u64) -> ResultType<Attempt> {
        if path == [0; 32] || self.last_epoch.checked_add(1) != Some(epoch) {
            bail!("invalid or reused handover epoch");
        }
        self.last_epoch = epoch;
        Ok(Attempt {
            role: self.role,
            session: self.id,
            secret: self.secret.clone(),
            local: self.local.clone(),
            remote: self.remote,
            epoch,
            path,
            a: [0; 32],
            b: [0; 32],
            phase: Phase::Reserved,
            local_barrier: None,
            remote_barrier: None,
        })
    }
}

struct Attempt {
    role: Role,
    session: Id,
    epoch: u64,
    path: Id,
    secret: mac::Key,
    local: sign::SecretKey,
    remote: sign::PublicKey,
    a: Id,
    b: Id,
    phase: Phase,
    local_barrier: Option<Barrier>,
    remote_barrier: Option<Barrier>,
}

impl Attempt {
    fn packet(&self, stage: Stage, barrier: Barrier) -> Vec<u8> {
        Control {
            stage,
            role: self.role,
            session: self.session,
            epoch: self.epoch,
            path: self.path,
            a: self.a,
            b: self.b,
            barrier,
        }
        .encode(&self.secret, &self.local)
    }

    fn empty(&self, stage: Stage) -> Vec<u8> {
        self.packet(stage, Barrier { tx: 0, rx: 0 })
    }

    fn expect(&self, bytes: &[u8], stage: Stage) -> ResultType<Control> {
        let f = Control::decode(bytes, &self.secret, &self.remote)?;
        if f.stage != stage
            || f.role != self.role.other()
            || f.session != self.session
            || f.epoch != self.epoch
            || f.path != self.path
            || f.a == [0; 32]
            || (stage != Stage::Probe && f.b == [0; 32])
            || (stage == Stage::Probe && f.b != [0; 32])
            || (stage != Stage::Barrier && f.barrier != (Barrier { tx: 0, rx: 0 }))
        {
            bail!("handover transcript mismatch");
        }
        if stage != Stage::Probe && f.a != self.a {
            bail!("handover controller nonce mismatch");
        }
        if !matches!(stage, Stage::Probe | Stage::Accept) && f.b != self.b {
            bail!("handover controlled nonce mismatch");
        }
        Ok(f)
    }

    fn state(&self, role: Role, phase: Phase) -> ResultType<()> {
        if self.role != role || self.phase != phase {
            bail!("unexpected handover phase");
        }
        Ok(())
    }

    fn probe(&mut self) -> ResultType<Vec<u8>> {
        self.state(Role::Controller, Phase::Reserved)?;
        self.a = random_id();
        self.phase = Phase::Probe;
        Ok(self.empty(Stage::Probe))
    }

    fn accept_probe(&mut self, bytes: &[u8]) -> ResultType<Vec<u8>> {
        self.state(Role::Controlled, Phase::Reserved)?;
        let f = self.expect(bytes, Stage::Probe)?;
        self.a = f.a;
        self.b = random_id();
        self.phase = Phase::Accepted;
        Ok(self.empty(Stage::Accept))
    }

    fn accept_challenge(&mut self, bytes: &[u8]) -> ResultType<Vec<u8>> {
        self.state(Role::Controller, Phase::Probe)?;
        let f = self.expect(bytes, Stage::Accept)?;
        self.b = f.b;
        self.phase = Phase::Ready;
        Ok(self.empty(Stage::Ready))
    }

    fn accept_ready(&mut self, bytes: &[u8]) -> ResultType<Vec<u8>> {
        self.state(Role::Controlled, Phase::Accepted)?;
        self.expect(bytes, Stage::Ready)?;
        self.phase = Phase::Bound;
        Ok(self.empty(Stage::ReadyAck))
    }

    fn accept_ready_ack(&mut self, bytes: &[u8]) -> ResultType<()> {
        self.state(Role::Controller, Phase::Ready)?;
        self.expect(bytes, Stage::ReadyAck)?;
        self.phase = Phase::Bound;
        Ok(())
    }

    // Caller has paused new application sends and knows all previous
    // sequence frames were acknowledged. The control-plane proof does not
    // infer an ACK from socket writability or candidate reachability.
    fn barrier(&mut self, tx: u64, acknowledged: u64, rx: u64) -> ResultType<Vec<u8>> {
        if self.phase != Phase::Bound || tx != acknowledged {
            bail!("handover not drained locally");
        }
        let mark = Barrier { tx, rx };
        self.local_barrier = Some(mark);
        self.phase = Phase::Draining;
        Ok(self.packet(Stage::Barrier, mark))
    }

    fn accept_barrier(&mut self, bytes: &[u8]) -> ResultType<()> {
        if self.phase != Phase::Draining {
            bail!("handover missing local barrier");
        }
        let peer = self.expect(bytes, Stage::Barrier)?.barrier;
        let own = self
            .local_barrier
            .ok_or_else(|| anyhow!("handover local barrier missing"))?;
        if own.tx != peer.rx || own.rx != peer.tx {
            bail!("handover peer stream not drained");
        }
        self.remote_barrier = Some(peer);
        self.phase = Phase::Drained;
        Ok(())
    }

    // The initiator permits candidate receives before the final exchange.
    // Receiver permits candidate receives before sending SwitchAck. Neither
    // side needs a simultaneous global commit; old relay remains receivable.
    fn switch(&mut self) -> ResultType<Vec<u8>> {
        self.state(Role::Controller, Phase::Drained)?;
        self.phase = Phase::Switching;
        Ok(self.empty(Stage::Switch))
    }

    fn accept_switch(&mut self, bytes: &[u8]) -> ResultType<Vec<u8>> {
        self.state(Role::Controlled, Phase::Drained)?;
        self.expect(bytes, Stage::Switch)?;
        self.phase = Phase::SwitchAck;
        Ok(self.empty(Stage::SwitchAck))
    }

    fn accept_switch_ack(&mut self, bytes: &[u8]) -> ResultType<Vec<u8>> {
        self.state(Role::Controller, Phase::Switching)?;
        self.expect(bytes, Stage::SwitchAck)?;
        self.phase = Phase::Direct;
        Ok(self.empty(Stage::Confirm))
    }

    fn confirm(&mut self, bytes: &[u8]) -> ResultType<()> {
        self.state(Role::Controlled, Phase::SwitchAck)?;
        self.expect(bytes, Stage::Confirm)?;
        self.phase = Phase::Direct;
        Ok(())
    }

    fn send_route(&self) -> Route {
        if self.phase == Phase::Direct {
            Route::Direct
        } else {
            Route::Relay
        }
    }

    fn accepts(&self, route: Route) -> bool {
        route == Route::Relay
            || matches!(
                self.phase,
                Phase::Switching | Phase::SwitchAck | Phase::Direct
            )
    }

    // Never silently discard the dual-lane receive state: another side may
    // already have received an authenticated commit and sent a direct frame.
    // Once switching begins a separate coordinated sequence fallback is
    // mandatory. The existing ordering ledger lab illustrates that part.
    fn abort_before_switch(&mut self) -> ResultType<()> {
        if matches!(
            self.phase,
            Phase::Switching | Phase::SwitchAck | Phase::Direct
        ) {
            bail!("coordinated fallback required");
        }
        self.phase = Phase::Aborted;
        Ok(())
    }
}

// Actual TCP sockets using the repository's existing directional key exchange
// cipher construction. The lab supplies freshly generated keys in-process;
// real key exchange and authenticated candidate signaling are separate parts
// of integration. Channel-binding hash is obtained from this local verified
// transcript, not accepted from a received Handover control packet.
async fn secured_pair() -> (Stream, Stream, Id) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (left, right) = tokio::join!(TcpStream::connect(addr), listener.accept());
    let left = left.unwrap();
    let right = right.unwrap().0;
    let la = left.local_addr().unwrap();
    let ra = right.local_addr().unwrap();
    let mut left = Stream::Tcp(FramedStream::from(left, la));
    let mut right = Stream::Tcp(FramedStream::from(right, ra));
    let key = secretbox::gen_key();
    let init = random_id();
    let resp = random_id();
    let transcript = KxTranscript {
        initiator_pk: &init,
        responder_pk: &resp,
        advertised: 1,
        picked: 1,
    };
    let binding: Id = Sha256::digest([b"ZZLink/LabKx/v1".as_slice(), &init, &resp].concat()).into();
    left.set_negotiated_key(key.clone(), true, &transcript)
        .unwrap();
    right.set_negotiated_key(key, false, &transcript).unwrap();
    assert!(left.is_secured() && right.is_secured());
    (left, right, binding)
}

async fn relay_session(a: &mut Stream, b: &mut Stream) -> (Session, Session) {
    // Models the post-login moment ONLY. Upstream application authorization,
    // key continuity and capability exchange are preconditions, not simulated
    // as a second login.
    let secret = mac::gen_key();
    let id = random_id();
    let (apk, ask) = sign::gen_keypair();
    let (bpk, bsk) = sign::gen_keypair();
    a.send_raw([id.as_slice(), &secret.0].concat())
        .await
        .unwrap();
    let data = b.next_timeout(1000).await.unwrap().unwrap();
    assert_eq!(data.len(), 64);
    let remote_id = data[..32].try_into().unwrap();
    let remote_secret = mac::Key::from_slice(&data[32..]).unwrap();
    (
        Session {
            id,
            role: Role::Controller,
            secret,
            local: ask,
            remote: bpk,
            last_epoch: 0,
        },
        Session {
            id: remote_id,
            role: Role::Controlled,
            secret: remote_secret,
            local: bsk,
            remote: apk,
            last_epoch: 0,
        },
    )
}

async fn exchange(a: &mut Stream, b: &mut Stream, bytes: Vec<u8>) -> Vec<u8> {
    a.send_raw(bytes).await.unwrap();
    b.next_timeout(1000).await.unwrap().unwrap().to_vec()
}

async fn bind_candidate(a: &mut Attempt, b: &mut Attempt, da: &mut Stream, db: &mut Stream) {
    let p = exchange(da, db, a.probe().unwrap()).await;
    let q = exchange(db, da, b.accept_probe(&p).unwrap()).await;
    let r = exchange(da, db, a.accept_challenge(&q).unwrap()).await;
    let s = exchange(db, da, b.accept_ready(&r).unwrap()).await;
    a.accept_ready_ack(&s).unwrap();
}

#[tokio::test]
async fn independent_encrypted_candidate_binds_same_authorized_relay_and_switches() {
    sodiumoxide_init();
    let (mut ra, mut rb, _) = secured_pair().await;
    let (mut sa, mut sb) = relay_session(&mut ra, &mut rb).await;
    let (mut da, mut db, path) = secured_pair().await;
    let (mut a, mut b) = (sa.reserve(path, 1).unwrap(), sb.reserve(path, 1).unwrap());

    assert_eq!(
        exchange(&mut ra, &mut rb, b"modifier-down".to_vec()).await,
        b"modifier-down"
    );
    bind_candidate(&mut a, &mut b, &mut da, &mut db).await;
    assert_eq!(a.send_route(), Route::Relay);
    assert!(!a.accepts(Route::Direct));

    // Both simulated application sequence highwaters were acknowledged;
    // transmit the barriers over the existing encrypted relay.
    let ab = exchange(&mut ra, &mut rb, a.barrier(1, 1, 0).unwrap()).await;
    let ba = exchange(&mut rb, &mut ra, b.barrier(0, 0, 1).unwrap()).await;
    a.accept_barrier(&ba).unwrap();
    b.accept_barrier(&ab).unwrap();

    let sw = exchange(&mut da, &mut db, a.switch().unwrap()).await;
    let ack = exchange(&mut db, &mut da, b.accept_switch(&sw).unwrap()).await;
    let confirm = a.accept_switch_ack(&ack).unwrap();
    assert_eq!(a.send_route(), Route::Direct);
    assert_eq!(b.send_route(), Route::Relay);
    assert!(a.accepts(Route::Relay) && b.accepts(Route::Direct));
    // The controlled side can accept direct frames before final confirmation;
    // its own sends remain on relay until confirmation actually arrives.
    let confirm = exchange(&mut da, &mut db, confirm).await;
    b.confirm(&confirm).unwrap();
    assert_eq!(b.send_route(), Route::Direct);
    assert_eq!(
        exchange(&mut da, &mut db, b"modifier-up".to_vec()).await,
        b"modifier-up"
    );
    // Relay stays encrypted, ordered and usable; not prematurely tore down.
    assert_eq!(
        exchange(&mut rb, &mut ra, b"relay-kept".to_vec()).await,
        b"relay-kept"
    );
    assert!(a.abort_before_switch().is_err());
    assert!(b.abort_before_switch().is_err());
}

#[tokio::test]
async fn wrong_identity_secret_epoch_binding_and_replay_rejected_without_relay_loss() {
    sodiumoxide_init();
    let (mut ra, mut rb, _) = secured_pair().await;
    let (mut sa, mut sb) = relay_session(&mut ra, &mut rb).await;
    let (mut da, mut db, path) = secured_pair().await;
    let (mut a, mut b) = (sa.reserve(path, 1).unwrap(), sb.reserve(path, 1).unwrap());
    let p = a.probe().unwrap();
    let f = Control::decode(&p, &a.secret, &b.remote).unwrap();
    let (_other_pk, other_sk) = sign::gen_keypair();
    let wrong_identity = f.encode(&a.secret, &other_sk);
    let wrong_secret = f.encode(&mac::gen_key(), &a.local);
    let wrong_session = Control {
        session: random_id(),
        ..f
    }
    .encode(&a.secret, &a.local);
    let wrong_epoch = Control { epoch: 2, ..f }.encode(&a.secret, &a.local);
    let wrong_role = Control {
        role: Role::Controlled,
        ..f
    }
    .encode(&a.secret, &a.local);
    let wrong_path = Control {
        path: random_id(),
        ..f
    }
    .encode(&a.secret, &a.local);
    let mut tampered = p.clone();
    tampered[HEADER - 1] ^= 1;
    let mut trailing = p.clone();
    trailing.push(0);
    for invalid in [
        wrong_identity,
        wrong_secret,
        wrong_session,
        wrong_epoch,
        wrong_role,
        wrong_path,
        tampered,
        trailing,
    ] {
        let packet = exchange(&mut da, &mut db, invalid).await;
        assert!(b.accept_probe(&packet).is_err());
        assert_eq!(b.phase, Phase::Reserved);
        assert_eq!(b.send_route(), Route::Relay);
    }
    let packet = exchange(&mut da, &mut db, p.clone()).await;
    let accept = b.accept_probe(&packet).unwrap();
    assert!(b.accept_probe(&p).is_err());
    assert!(sa.reserve(path, 1).is_err() && sb.reserve(path, 1).is_err());
    let flipped = Control::decode(&accept, &b.secret, &a.remote).unwrap();
    let wrong_nonce = Control {
        a: random_id(),
        ..flipped
    }
    .encode(&b.secret, &b.local);
    assert!(a.accept_challenge(&wrong_nonce).is_err());
    a.abort_before_switch().unwrap();
    b.abort_before_switch().unwrap();
    assert_eq!(a.send_route(), Route::Relay);
    assert!(!b.accepts(Route::Direct));
    assert_eq!(
        exchange(&mut ra, &mut rb, b"still-authorized".to_vec()).await,
        b"still-authorized"
    );
    assert!(sa.reserve(path, 2).is_ok() && sb.reserve(path, 2).is_ok());
}

#[tokio::test]
async fn failed_barrier_never_switches_and_missing_final_confirm_keeps_safe_dual_lane() {
    sodiumoxide_init();
    let (mut ra, mut rb, _) = secured_pair().await;
    let (mut sa, mut sb) = relay_session(&mut ra, &mut rb).await;
    let (mut da, mut db, path) = secured_pair().await;
    let (mut a, mut b) = (sa.reserve(path, 1).unwrap(), sb.reserve(path, 1).unwrap());
    bind_candidate(&mut a, &mut b, &mut da, &mut db).await;
    assert!(a.barrier(2, 1, 0).is_err());
    let ab = a.barrier(1, 1, 0).unwrap();
    let ba = b.barrier(0, 0, 0).unwrap(); // missing remote delivery
    assert!(a.accept_barrier(&ba).is_err());
    assert!(b.accept_barrier(&ab).is_err());
    assert!(a.switch().is_err());
    a.abort_before_switch().unwrap();
    b.abort_before_switch().unwrap();
    assert_eq!(
        exchange(&mut ra, &mut rb, b"relay-resumed".to_vec()).await,
        b"relay-resumed"
    );
    drop(da);
    drop(db);

    let (mut da, mut db, path) = secured_pair().await;
    let (mut a, mut b) = (sa.reserve(path, 2).unwrap(), sb.reserve(path, 2).unwrap());
    bind_candidate(&mut a, &mut b, &mut da, &mut db).await;
    let ab = a.barrier(2, 2, 0).unwrap();
    let ba = b.barrier(0, 0, 2).unwrap();
    a.accept_barrier(&ba).unwrap();
    b.accept_barrier(&ab).unwrap();
    let sw = a.switch().unwrap();
    let ack = b.accept_switch(&sw).unwrap();
    let _lost_confirm = a.accept_switch_ack(&ack).unwrap();
    // Lost final acknowledgement: asymmetric send routes are safe only if
    // both sides still receive on both lanes and the ordering ledger handles
    // sequence/ACK replay. Neither side may independently discard a lane.
    assert_eq!(a.send_route(), Route::Direct);
    assert_eq!(b.send_route(), Route::Relay);
    assert!(a.accepts(Route::Relay) && b.accepts(Route::Direct));
    assert!(a.abort_before_switch().is_err() && b.abort_before_switch().is_err());
    assert_eq!(
        exchange(&mut rb, &mut ra, b"reply-on-relay".to_vec()).await,
        b"reply-on-relay"
    );
    assert_eq!(
        exchange(&mut da, &mut db, b"send-on-candidate".to_vec()).await,
        b"send-on-candidate"
    );
}

fn sodiumoxide_init() {
    hbb_common::sodiumoxide::init().expect("libsodium init");
}
