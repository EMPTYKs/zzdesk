# ZZLink live transport migration review (P0 acceptance boundary)

## Current status

The runtime connection scheduler and native UDP optimization remain the
existing authenticated paths with the new default-off policy. Live handover
is **not** enabled. The separate `src/zzlink/migration_protocol_lab.rs`
module is compiled only for tests. It exercises a proposed handover control
boundary, not an application session migration or a claim of higher Internet
direct-connection rates.

## Concrete integration blockers

- `src/client/io_loop.rs` creates one concrete `hbb_common::Stream` from
  `Client::start`; it owns the KCP guard, the RTC guard and the chosen route
  Boolean/label, and passes `&mut Stream` to input, clipboard, peer message,
  file and QoS helpers. An error/EOF leads to closing/restarting the session.
- `src/server/connection.rs` constructs one `Connection<'a>` borrowing a
  `&'a mut Stream`. Its authorization, 2FA, hash challenge, permissions,
  input/video subscriptions, file jobs, IPC and closure lifecycle are tied
  to that object. `src/server.rs::create_tcp_connection` enters this
  ordinary new connection lifecycle.
- `src/rtc_signaling.rs` currently accepts independently authenticated RTC
  candidates by calling `create_tcp_connection`. Doing that for handover
  starts a second login and cannot preserve the old application session.
  The candidate must instead be routed to a one-time reserved upgrade slot
  of the already-authorized session on the correct controlled endpoint.
- `libs/hbb_common/src/stream.rs` is a three-variant enum with transport
  specific security, send/receive methods, liveness, raw-mode and RTC
  disposal. `libs/hbb_common/src/tcp.rs` owns a framing codec and directional
  encryption counters; moving plaintext/frames or reusing the encryption
  state on an independently negotiated new transport risks ordering or
  nonce reuse. A plain reconnect or replacing a stream variable is not a
  valid migration.
- Old peer capability and policy must be negotiated after existing
  authenticated login, not inferred from versions, device IDs or UI flags.
  Explicit relay/proxy/restricted policies remain authoritative. File,
  tunnel, terminal, camera and legacy peers require explicit compatible
  handling or opt out; never send unknown protocol frames to old peers by
  default.

## Safe integration architecture

A transport-neutral application stream adapter should preserve the one
authorized session object and its framing/permissions. It needs direction
independent sequence/acknowledgement state, bounded queues and cancellation,
candidate and old-path liveness ownership, and explicit metadata for actual
selected connection type. A new transport is negotiated and authenticated
independently; its channel-binding proof and expected peer identity must be
attached to a fresh session-scoped upgrade request with a one-time epoch and
deadline over the old encrypted authorized channel. Route the new transport
to the reserved session, never to a new login. Preserve old-path state until
the remote acknowledgement and data drain, then coordinate teardown; on
failure use sequence-aware fallback without applying input twice.

For native-only support a lower-byte adapter around TCP framing is another
possible starting point, but does not by itself cover WSS, RTC, KCP teardown,
transport liveness status, or raw tunneling. A shared stream enum adapter is
more coherent. Neither should be silently bolted into the current shared
transport submodule without compatibility review.

## Control-plane lab tests

The test uses local TCP sockets and repository directional key derivation
(`KxTranscript` version 1, distinct independently generated test keys).
It assumes the initial relay is already authorized; the lab does **not**
simulate remote login as proof of authorization. The ephemeral session
secret is transmitted over that encrypted path. Candidate handshake
messages bind the session ID, epoch, independently obtained candidate
transcript, role, controller/controlled random challenges, stage and
barrier high-water marks to a fixed-domain HMAC-SHA256 and Ed25519 signature
using existing sodiumoxide APIs. Peer identity and MAC must both verify;
reject bad framing, cross-session/candidate/epoch, replay and wrong nonce.

Tests verify real encrypted relay remains available through candidate
handshake, drain and cutover; a failed candidate or missing cumulative ACK
does not permit switching. A lost final confirmation can leave asymmetric
send routes, so both endpoints must still accept both paths during that
interval. After the commit handshake begins, unilateral abort is rejected;
fallback must be coordinated with sequence/acknowledgement replay. Existing
`migration_lab.rs` covers ordered data and fallback on actual loopback
sockets. These labs must be merged into one actual duplex transport adapter
before any live feature: the sequence ledger's strict current-route gate
must implement the temporary authenticated dual-lane receive window with
epoch checks, and the fallback epoch/ack must be negotiated, not toggled
locally.
