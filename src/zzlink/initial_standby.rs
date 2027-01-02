//! A direct-first bridge reserves epoch zero for the existing relay protocol.
//! Only an authenticated login can consume its one-shot relay invitation.
use super::*;
use crate::zzlink::{bootstrap::Prepared, quic_candidate};
use hbb_common::{
    config::{self, Config},
    rendezvous_proto::{RendezvousMessage, RequestRelay},
    socket_client,
    sodiumoxide::crypto::{kdf, secretbox},
};

pub(super) struct Pending {
    controller: bool,
    uuid: String,
    key: secretbox::Key,
    initiator: SessionId,
    responder: SessionId,
}

impl Pending {
    fn new(p: &Prepared, controller: bool) -> ResultType<Self> {
        // Never expose a logical session identifier or reuse a traffic key on the relay.
        let root = kdf::Key(p.key.0);
        let mut id = [0; 16];
        let mut key = secretbox::Key([0; 32]);
        kdf::derive_from_key(&mut id, 1, *b"ZZStand1", &root)
            .map_err(|_| anyhow!("standby invitation unavailable"))?;
        kdf::derive_from_key(&mut key.0, 2, *b"ZZStand1", &root)
            .map_err(|_| anyhow!("standby key unavailable"))?;
        Ok(Self {
            controller, uuid: uuid::Uuid::from_bytes(id).to_string(), key,
            initiator: p.initiator, responder: p.responder,
        })
    }

    fn enabled(controller: bool) -> bool {
        if controller { quic_candidate::controller_enabled() } else { quic_candidate::host_enabled() }
    }

    async fn authenticate(self, mut stream: Stream) -> ResultType<Stream> {
        stream.set_max_packet_length(256);
        stream.set_negotiated_key(self.key, self.controller, &KxTranscript {
            initiator_pk: &self.initiator, responder_pk: &self.responder, advertised: 1, picked: 1,
        })?;
        let role = u8::from(self.controller);
        stream.send_raw(vec![role]).await?;
        let proof = stream.next().await.ok_or_else(|| anyhow!("standby closed"))??;
        if proof.as_ref() != [1 - role] { bail!("standby role mismatch"); }
        Ok(stream)
    }

    async fn connect(mut self) -> ResultType<Stream> {
        let mut target = Config::get_option(base::config::keys::OPTION_RELAY_SERVER);
        if target.is_empty() {
            target = crate::increase_port(Config::get_rendezvous_server(), 1);
        }
        let target = crate::check_port(target, config::RELAY_PORT);
        let mut stream = socket_client::connect_relay_with_auto_ws(&target, target.clone(), 6000).await?;
        let mut msg = RendezvousMessage::new();
        msg.set_request_relay(RequestRelay {
            uuid: std::mem::take(&mut self.uuid), licence_key: crate::get_key(true).await,
            ..Default::default()
        });
        stream.send(&msg).await?;
        self.authenticate(stream).await
    }

    pub(super) fn start(self, tx: mpsc::Sender<Command>) {
        let controller = self.controller;
        if !Self::enabled(controller) { return; }
        tokio::spawn(async move {
            let result = tokio::select! {
                _ = tx.closed() => return,
                result = timeout(Duration::from_secs(10), self.connect()) => result,
            };
            let Ok(Ok(stream)) = result else {
                hbb_common::throttled_log!(Duration::from_secs(10), info, "ZZLink initial QUIC: standby unavailable, retaining direct");
                return;
            };
            if !Self::enabled(controller) { return; }
            let mut c = Coordination::new(!controller);
            c.enforce_options = true;
            if tx.send(Command::InstallStandby(stream, Box::new(c))).await.is_err() {
                hbb_common::log::trace!("ZZLink standby owner closed");
            }
        });
    }
}

impl BridgeHandle {
    pub(crate) async fn start_standby(&self) {
        if self.0.send(Command::StartStandby(self.0.clone())).await.is_err() {
            hbb_common::log::trace!("ZZLink initial bridge closed");
        }
    }
}

impl Bridge {
    pub(super) fn install_standby(&mut self, stream: Stream, mut c: Coordination) {
        if self.coordination.is_some() || self.relay.is_some() || !self.direct_quic ||
            self.direct.is_none() || self.epoch() != 1 || !stream.is_secured() { return; }
        c.confirmed = Route::Direct;
        c.last_direct_rx = Instant::now();
        self.relay = Some(Lane::spawn(stream));
        self.coordination = Some(c);
        self.authorization.store(true, Ordering::Release);
        hbb_common::throttled_log!(Duration::from_secs(2), info, "ZZLink initial QUIC: authenticated standby ready");
    }
}

pub(crate) fn wrap_initial(physical: Stream, prepared: Prepared, controller: bool, ipv6: bool)
    -> ResultType<(Stream, BridgeHandle)> {
    if !matches!(&physical, Stream::Tcp(s) if s.is_secured()) {
        bail!("initial QUIC physical KX required");
    }
    let initial = Pending::new(&prepared, controller)?;
    let (app, local) = tokio::io::duplex(DUPLEX_CAPACITY);
    let (close, closed) = oneshot::channel();
    let mut stream = Stream::Tcp(FramedStream::from_appflow_pipe(
        AppPipe { io: app, closed: Some(close) }, "127.0.0.1:0".parse()?,
    ));
    stream.set_negotiated_key(prepared.key, controller, &KxTranscript {
        initiator_pk: &prepared.initiator, responder_pk: &prepared.responder, advertised: 1, picked: 1,
    })?;
    if !controller { stream.set_max_packet_length(128 * 1024); }
    let (tx, rx) = mpsc::channel(4);
    let handle = BridgeHandle(tx, Arc::new(AtomicBool::new(false)),
        Arc::new(std::sync::Mutex::new(None)), Arc::new(std::sync::OnceLock::new()));
    let bridge = Bridge {
        session: prepared.session, authorization: handle.1.clone(), owner_binding: handle.2.clone(),
        diag: handle.3.clone(), initial: Some(initial), coordination: None, relay: None,
        direct: Some(Lane::spawn_quic(physical)), direct_ipv6: ipv6, direct_quic: true,
        repeat_allowed: true, carrier: None, routes: vec![Route::Relay, Route::Direct], active_epoch: 1,
        pending: BTreeMap::new(), incoming: BTreeMap::new(),
        next_send: 0, acked: 0, next_recv: 0, write_offset: 0, hold_acks: false,
        relay_frames: 0, direct_frames: 0, replayed: 0, duplicate: 0,
    };
    tokio::spawn(async move {
        if let Err(error) = bridge.run(local, rx, closed).await {
            hbb_common::log::trace!("ZZLink direct-first bridge closed: {}", error);
        }
    });
    Ok((stream, handle))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hbb_common::tokio::net::{TcpListener, TcpStream};

    async fn pair() -> ResultType<(Stream, Stream)> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let a = TcpStream::connect(addr).await?;
        let (b, _) = listener.accept().await?;
        Ok((Stream::from(a, addr), Stream::from(b, addr)))
    }

    #[tokio::test]
    async fn direct_first_fallback_delivers_unconfirmed_input_once() -> ResultType<()> {
        hbb_common::sodiumoxide::init().unwrap();
        let key = secretbox::gen_key();
        let prepared = || Prepared { session: [3;32], key: key.clone(), initiator: [1;32], responder: [2;32] };
        let (mut a, mut b) = pair().await?;
        let physical = secretbox::gen_key();
        a.set_key(physical.clone());
        b.set_key(physical);
        let (mut client, ctrl) = wrap_initial(a, prepared(), true, false)?;
        let (mut host, server) = wrap_initial(b, prepared(), false, false)?;
        assert_eq!(ctrl.confirmed_route().await, Some(Route::Direct));
        let (a, b) = pair().await?;
        let (a, b) = tokio::try_join!(super::Pending::new(&prepared(), true)?.authenticate(a),
            super::Pending::new(&prepared(), false)?.authenticate(b))?;
        for (handle, stream, leader) in [(&ctrl, a, false), (&server, b, true)] {
            handle.0.send(Command::InstallStandby(stream, Box::new(Coordination::new(leader))))
                .await.map_err(|_| anyhow!("bridge closed"))?;
        }
        server.hold_acks(true).await;
        client.send_raw(b"press".to_vec()).await?;
        assert_eq!(&timeout(Duration::from_secs(2), host.next()).await?.unwrap()?[..], b"press");
        ctrl.drop_lane(Route::Direct).await;
        client.send_raw(b"release".to_vec()).await?;
        assert_eq!(&timeout(Duration::from_secs(5), host.next()).await?.unwrap()?[..], b"release");
        server.hold_acks(false).await;
        host.send_raw(b"ok".to_vec()).await?;
        assert_eq!(&timeout(Duration::from_secs(2), client.next()).await?.unwrap()?[..], b"ok");
        assert_eq!(ctrl.confirmed_route().await, Some(Route::Relay));
        Ok(())
    }
}
