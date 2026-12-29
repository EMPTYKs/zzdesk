//! Staged, bounded handover admission. This module does not open a listener,
//! create a Connection, accept a login, or dial a peer. Integrating it requires
//! a verified candidate-channel transcript and the already authorized owner.
//! An admitted candidate is delivered only to that owner's one-shot receiver.
use hbb_common::{
    anyhow::{anyhow, bail},
    sodiumoxide::{
        crypto::{auth::hmacsha256 as mac, sign},
        randombytes,
    },
    tokio::sync::oneshot,
    ResultType, Stream,
};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, Weak},
    time::{Duration, Instant},
};

type Id = [u8; 32];
const DOMAIN: &[u8] = b"ZZLink/AttachCandidate/v1\0";
const HEADER: usize = DOMAIN.len() + 32 + 8 + 32 + 32;
const AUTH_END: usize = HEADER + mac::TAGBYTES;
const PROOF_LEN: usize = AUTH_END + sign::SIGNATUREBYTES;
const MAX_OWNERS: usize = 128;
const MAX_ATTEMPT: Duration = Duration::from_secs(15);

/// The policy facts must be taken from the live, authenticated application
/// session, never from a candidate's request or its claimed device ID.
#[derive(Clone, Copy)]
pub(super) struct AdmissionPolicy {
    pub opted_in: bool,
    pub negotiated: bool,
    pub authorized: bool,
    pub secured: bool,
    pub ordinary_remote: bool,
    pub relay: bool,
    pub prohibited: bool, // explicit relay/proxy/IP-only or restricted session
}
impl AdmissionPolicy {
    fn eligible(self) -> bool {
        self.opted_in
            && self.negotiated
            && self.authorized
            && self.secured
            && self.ordinary_remote
            && self.relay
            && !self.prohibited
    }
}

fn nonce() -> Id {
    loop {
        let mut value = [0; 32];
        value.copy_from_slice(&randombytes::randombytes(32));
        if value != [0; 32] {
            return value;
        }
    }
}

/// Transported only over the existing authenticated encrypted application
/// channel, never through the rendezvous service, configuration or logs.
pub(super) struct Credentials {
    pub session: Id,
    pub secret: mac::Key,
}

#[derive(Clone, Copy)]
pub(super) struct Reservation {
    pub session: Id,
    pub epoch: u64,
    pub candidate_transcript: Id,
    pub challenge: Id,
}
impl Reservation {
    pub fn proof(self, creds: &Credentials, identity: &sign::SecretKey) -> ResultType<Vec<u8>> {
        if self.session != creds.session {
            bail!("wrong handover owner");
        }
        let mut out = Vec::with_capacity(PROOF_LEN);
        out.extend_from_slice(DOMAIN);
        out.extend_from_slice(&self.session);
        out.extend_from_slice(&self.epoch.to_be_bytes());
        out.extend_from_slice(&self.candidate_transcript);
        out.extend_from_slice(&self.challenge);
        out.extend_from_slice(&mac::authenticate(&out, &creds.secret).0);
        out.extend_from_slice(&sign::sign_detached(&out, identity).to_bytes());
        Ok(out)
    }

    fn decode(bytes: &[u8]) -> ResultType<Self> {
        if bytes.len() != PROOF_LEN || !bytes.starts_with(DOMAIN) {
            bail!("invalid candidate proof framing");
        }
        let b = &bytes[DOMAIN.len()..HEADER];
        Ok(Self {
            session: b[..32].try_into()?,
            epoch: u64::from_be_bytes(b[32..40].try_into()?),
            candidate_transcript: b[40..72].try_into()?,
            challenge: b[72..104].try_into()?,
        })
    }
}

struct Pending {
    offer: Reservation,
    expires: Instant,
    deliver: oneshot::Sender<Stream>,
}
struct OwnerState {
    alive: bool,
    last_epoch: u64,
    pending: Option<Pending>,
}
struct Owner {
    secret: mac::Key,
    expected_peer: sign::PublicKey,
    state: Mutex<OwnerState>,
}
#[derive(Default)]
struct Inner {
    owners: Mutex<HashMap<Id, Arc<Owner>>>,
}

#[derive(Default, Clone)]
pub(super) struct Registry(Arc<Inner>);

/// Only the original authorized Connection owns this, not a global ID cache.
/// Dropping it invalidates outstanding reservations and releases their slots.
pub(super) struct Lease {
    registry: Weak<Inner>,
    id: Id,
    owner: Arc<Owner>,
}
impl Registry {
    pub fn register(
        &self,
        policy: AdmissionPolicy,
        expected_peer: sign::PublicKey,
    ) -> ResultType<(Lease, Credentials)> {
        if !policy.eligible() {
            bail!("handover not eligible");
        }
        let mut map = self
            .0
            .owners
            .lock()
            .map_err(|_| anyhow!("handover registry unavailable"))?;
        if map.len() >= MAX_OWNERS {
            bail!("handover registry full");
        }
        let mut id = nonce();
        while map.contains_key(&id) {
            id = nonce();
        }
        let secret = mac::gen_key();
        let owner = Arc::new(Owner {
            secret: secret.clone(),
            expected_peer,
            state: Mutex::new(OwnerState {
                alive: true,
                last_epoch: 0,
                pending: None,
            }),
        });
        map.insert(id, owner.clone());
        Ok((
            Lease {
                registry: Arc::downgrade(&self.0),
                id,
                owner,
            },
            Credentials {
                session: id,
                secret,
            },
        ))
    }

    /// This is not a login or an authentication bypass. The route dispatcher
    /// must independently authenticate the new physical channel and supply the
    /// transcript computed from that channel, not one copied from a proof.
    /// Never call this for ordinary incoming logins. The owner is responsible
    /// for barriers, final route selection and continued authorization.
    pub async fn submit(
        &self,
        candidate: Stream,
        verified_transcript: Id,
        proof: &[u8],
    ) -> ResultType<()> {
        if !candidate.is_secured() {
            bail!("candidate not secured");
        }
        let frame = Reservation::decode(proof)?;
        if verified_transcript == [0; 32] || verified_transcript != frame.candidate_transcript {
            bail!("candidate transcript mismatch");
        }
        let owner = {
            let map = self
                .0
                .owners
                .lock()
                .map_err(|_| anyhow!("handover registry unavailable"))?;
            map.get(&frame.session)
                .cloned()
                .ok_or_else(|| anyhow!("no live handover owner"))?
        };
        let tag = mac::Tag::from_slice(&proof[HEADER..AUTH_END])
            .ok_or_else(|| anyhow!("invalid candidate MAC"))?;
        if !mac::verify(&tag, &proof[..HEADER], &owner.secret) {
            bail!("invalid candidate authorization");
        }
        let sig = sign::Signature::from_bytes(&proof[AUTH_END..])
            .map_err(|_| anyhow!("invalid candidate signature"))?;
        if !sign::verify_detached(&sig, &proof[..AUTH_END], &owner.expected_peer) {
            bail!("wrong candidate identity");
        }
        let mut state = owner
            .state
            .lock()
            .map_err(|_| anyhow!("handover owner unavailable"))?;
        let pending = state
            .pending
            .as_ref()
            .ok_or_else(|| anyhow!("no reserved candidate"))?;
        if !state.alive
            || Instant::now() >= pending.expires
            || frame.epoch != pending.offer.epoch
            || frame.candidate_transcript != pending.offer.candidate_transcript
            || frame.challenge != pending.offer.challenge
        {
            bail!("stale or mismatched candidate");
        }
        // Exactly one successful delivery. A malformed/forged attempt never
        // consumes the reservation, and a closed receiver fails closed.
        let pending = state
            .pending
            .take()
            .ok_or_else(|| anyhow!("candidate already claimed"))?;
        pending
            .deliver
            .send(candidate)
            .map_err(|_| anyhow!("handover owner stopped"))?;
        Ok(())
    }
}

impl Lease {
    /// Must be authorized through the original encrypted session. No implicit
    /// reservation from an unsolicited candidate. Failed epochs cannot be reused.
    pub fn reserve(
        &self,
        epoch: u64,
        transcript: Id,
        ttl: Duration,
    ) -> ResultType<(Reservation, oneshot::Receiver<Stream>)> {
        if transcript == [0; 32] || ttl.is_zero() || ttl > MAX_ATTEMPT {
            bail!("invalid candidate reservation");
        }
        let mut state = self
            .owner
            .state
            .lock()
            .map_err(|_| anyhow!("handover owner unavailable"))?;
        if !state.alive || state.last_epoch.checked_add(1) != Some(epoch) {
            bail!("invalid candidate epoch");
        }
        if let Some(pending) = state.pending.as_ref() {
            if Instant::now() < pending.expires && !pending.deliver.is_closed() {
                bail!("candidate already reserved");
            }
        }
        let (deliver, receiver) = oneshot::channel();
        let offer = Reservation {
            session: self.id,
            epoch,
            candidate_transcript: transcript,
            challenge: nonce(),
        };
        state.last_epoch = epoch;
        state.pending = Some(Pending {
            offer,
            expires: Instant::now() + ttl,
            deliver,
        });
        Ok((offer, receiver))
    }

    pub fn cancel(&self, epoch: u64) {
        if let Ok(mut state) = self.owner.state.lock() {
            if state.pending.as_ref().map(|p| p.offer.epoch) == Some(epoch) {
                state.pending.take();
            }
        }
    }
    pub fn revoke(&self) {
        if let Ok(mut state) = self.owner.state.lock() {
            state.alive = false;
            state.pending.take();
        }
        if let Some(registry) = self.registry.upgrade() {
            if let Ok(mut owners) = registry.owners.lock() {
                if owners
                    .get(&self.id)
                    .map(|owner| Arc::ptr_eq(owner, &self.owner))
                    .unwrap_or(false)
                {
                    owners.remove(&self.id);
                }
            }
        }
    }
}
impl Drop for Lease {
    fn drop(&mut self){self.revoke();}
}

#[cfg(test)]
mod tests {
    use super::*;
    use base::message_proto::{Message, TestDelay};
    use hbb_common::{
        sha2::{Digest, Sha256},
        sodiumoxide::crypto::secretbox,
        tcp::{FramedStream, KxTranscript},
        tokio::{
            self,
            net::{TcpListener, TcpStream},
        },
    };
    fn policy() -> AdmissionPolicy {
        AdmissionPolicy {
            opted_in: true,
            negotiated: true,
            authorized: true,
            secured: true,
            ordinary_remote: true,
            relay: true,
            prohibited: false,
        }
    }

    async fn pair(secured: bool) -> (Stream, Stream) {
        let (a, b, _) = bound_pair(secured).await;
        (a, b)
    }

    async fn bound_pair(secured: bool) -> (Stream, Stream, Id) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (connect, accept) = tokio::join!(TcpStream::connect(addr), listener.accept());
        let left = connect.unwrap();
        let right = accept.unwrap().0;
        let la = left.local_addr().unwrap();
        let ra = right.local_addr().unwrap();
        let mut a = Stream::Tcp(FramedStream::from(left, la));
        let mut b = Stream::Tcp(FramedStream::from(right, ra));
        let mut binding = [0u8; 32];
        if secured {
            let key = secretbox::gen_key();
            let ap = nonce();
            let bp = nonce();
            let tx = KxTranscript {
                initiator_pk: &ap,
                responder_pk: &bp,
                advertised: 1,
                picked: 1,
            };
            // Fixture transcript is derived from independently fresh KX inputs,
            // rather than from the reservation or the proof supplied by the caller.
            binding = Sha256::digest([b"ZZLink/FixtureKx/v1".as_slice(), &ap, &bp].concat()).into();
            a.set_negotiated_key(key.clone(), true, &tx).unwrap();
            b.set_negotiated_key(key, false, &tx).unwrap();
        }
        (a, b, binding)
    }

    #[test]
    fn policy_requires_every_positive_and_rejects_restriction() {
        let r = Registry::default();
        let (pk, _) = sign::gen_keypair();
        for value in [
            AdmissionPolicy {
                opted_in: false,
                ..policy()
            },
            AdmissionPolicy {
                negotiated: false,
                ..policy()
            },
            AdmissionPolicy {
                authorized: false,
                ..policy()
            },
            AdmissionPolicy {
                secured: false,
                ..policy()
            },
            AdmissionPolicy {
                ordinary_remote: false,
                ..policy()
            },
            AdmissionPolicy {
                relay: false,
                ..policy()
            },
            AdmissionPolicy {
                prohibited: true,
                ..policy()
            },
        ] {
            assert!(r.register(value, pk).is_err());
        }
        assert!(r.0.owners.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn real_encrypted_candidate_delivered_once_to_same_owner() {
        let r = Registry::default();
        let (pk, sk) = sign::gen_keypair();
        let (lease, creds) = r.register(policy(), pk).unwrap();
        let (other, _) = r.register(policy(), pk).unwrap();
        let (a, mut b, id) = bound_pair(true).await;
        let (offer, rx) = lease.reserve(1, id, MAX_ATTEMPT).unwrap();
        let (_other_offer, mut other_rx) = other.reserve(1, id, MAX_ATTEMPT).unwrap();
        let proof = offer.proof(&creds, &sk).unwrap();
        r.submit(a, id, &proof).await.unwrap();
        let mut admitted = rx.await.unwrap();
        let mut m = Message::new();
        m.set_test_delay(TestDelay {
            time: 2718,
            ..Default::default()
        });
        b.send(&m).await.unwrap();
        let bytes = admitted.next().await.unwrap().unwrap();
        use hbb_common::protobuf::Message as _;
        let received = Message::parse_from_bytes(&bytes).unwrap();
        assert_eq!(received, m);
        assert!(matches!(
            other_rx.try_recv(),
            Err(oneshot::error::TryRecvError::Empty)
        ));
        let (replay, _, different_binding) = bound_pair(true).await;
        assert_ne!(id, different_binding);
        assert!(r.submit(replay, different_binding, &proof).await.is_err());
        assert!(lease.reserve(1, id, MAX_ATTEMPT).is_err());
    }

    #[tokio::test]
    async fn forgery_wrong_identity_wrong_path_and_plaintext_do_not_consume_offer() {
        let r = Registry::default();
        let (pk, sk) = sign::gen_keypair();
        let (lease, creds) = r.register(policy(), pk).unwrap();
        let id = nonce();
        let (offer, rx) = lease.reserve(1, id, MAX_ATTEMPT).unwrap();
        let (_, bad_sk) = sign::gen_keypair();
        let good = offer.proof(&creds, &sk).unwrap();
        let bad = offer.proof(&creds, &bad_sk).unwrap();
        let (a, _) = pair(true).await;
        assert!(r.submit(a, id, &bad).await.is_err());
        let (a, _) = pair(true).await;
        assert!(r.submit(a, nonce(), &good).await.is_err());
        let (a, _) = pair(false).await;
        assert!(r.submit(a, id, &good).await.is_err());
        let mut changed = good.clone();
        changed[HEADER] ^= 1;
        let (a, _) = pair(true).await;
        assert!(r.submit(a, id, &changed).await.is_err());
        let (a, _) = pair(true).await;
        assert!(r.submit(a, id, &good).await.is_ok());
        assert!(rx.await.is_ok());
    }

    #[tokio::test]
    async fn revoked_expired_and_reused_epochs_fail_without_new_session() {
        let r = Registry::default();
        let (pk, sk) = sign::gen_keypair();
        let (lease, creds) = r.register(policy(), pk).unwrap();
        let id = nonce();
        let (expired, rx) = lease.reserve(1, id, Duration::from_nanos(1)).unwrap();
        tokio::time::sleep(Duration::from_millis(2)).await;
        let proof = expired.proof(&creds, &sk).unwrap();
        let (a, _) = pair(true).await;
        assert!(r.submit(a, id, &proof).await.is_err());
        let (second, second_rx) = lease.reserve(2, id, MAX_ATTEMPT).unwrap();
        assert!(rx.await.is_err());
        assert!(lease.reserve(3, id, MAX_ATTEMPT).is_err());
        lease.cancel(2);
        assert!(second_rx.await.is_err());
        let (a, _) = pair(true).await;
        assert!(r
            .submit(a, id, &second.proof(&creds, &sk).unwrap())
            .await
            .is_err());
        let (third, third_rx) = lease.reserve(3, id, MAX_ATTEMPT).unwrap();
        drop(lease);
        let (a, _) = pair(true).await;
        assert!(r
            .submit(a, id, &third.proof(&creds, &sk).unwrap())
            .await
            .is_err());
        assert!(third_rx.await.is_err());
        assert!(r.0.owners.lock().unwrap().is_empty());
    }

    #[test]
    fn bounded_registry_releases_capacity_with_owner() {
        let r = Registry::default();
        let (pk, _) = sign::gen_keypair();
        let mut owners = Vec::new();
        for _ in 0..MAX_OWNERS {
            owners.push(r.register(policy(), pk).unwrap());
        }
        assert!(r.register(policy(), pk).is_err());
        owners.pop();
        assert!(r.register(policy(), pk).is_ok());
        drop(owners);
        assert!(r.0.owners.lock().unwrap().is_empty());
    }
}
