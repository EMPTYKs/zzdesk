# Authenticated WebRTC direct candidate (RTC signaling v1)

ZZDesk has an authenticated WebRTC direct-only route in addition to native TCP,
verified UDP/KCP, IPv6, LAN and native/WSS relay. Legacy unauthenticated SDP/ICE
messages remain disabled. The actual selected, authenticated data transport—not
an enabled switch—determines the status shown to the user.

## Scope and fallback

- The controller enables the existing WebRTC setting, uses a normal configured
  server/device ID, and does not request true forced relay, explicit proxy,
  another server, switch-sides or a special login flow. Explicit verified WSS
  transport is compatible with independent RTC; its legacy socket restriction
  is not a real relay-only policy.
- The controlled endpoint enables WebRTC. Installed desktop UI persists the
  preference and reconciles the service mirror with bounded IPC retries and
  readback, following the latest value and applicable fixed policy. Mobile and
  portable use their own setting.
- Registered device identities prove possession of their Ed25519 keys. A
  controller-only endpoint may use a previously registered canonical persisted
  key even when native incoming service is offline, on a server supporting that
  rule; an unknown identity is rejected. A controlled endpoint must remain
  recently registered and available. No incoming service is started by the
  client to obtain RTC access; no arbitrary key/ID claims are accepted.
- TURN is intentionally excluded from this direct-only leg. A direct result
  requires a real nominated UDP ICE pair (host/srflx/prflx) and authenticated
  DTLS plus normal ZZDesk peer identity exchange. Native relay is the single
  fallback. NAT/CGNAT, endpoint-dependent routing/filtering and lack of real
  IPv6 routes may still prevent direct connections.

## Strict TLS, identity and protocol

The dedicated endpoint is `wss://<configured-host>:<trusted-TLS-port>/ws/rtc`.
It never downgrades to plaintext or redirects to another host. The dedicated
server listener is disabled unless configured; expose it only via the trusted
TLS reverse proxy on a private service network, never as a public plaintext port.
See the ZZDesk server repository deployment documentation for HBBS/HBbr and TLS
configuration. The legacy native service ports remain independent.

The pinned HBBS root signs a random challenge, supported capability, readiness
and both session invitations. Each endpoint proves possession of its own
registered key. The server pairs the exact registered IDs and authenticated
channels; the signed invitation binds both channel IDs, nonce, role and the
other peer's existing signed identity/public key. Peer-signed OFFER, ANSWER,
ICE and CLOSE frames bind sender, receiver, session, role and monotonic sequence.
No candidate-controlled address is used for server routing. SDP is bounded,
data-channel-only and contains no embedded candidates. Candidate validation
rejects loopback, link-local, multicast, unspecified endpoints, low ports and
TURN. A unique server-issued session namespace prevents stale WebRTC cache reuse.

DTLS validates fingerprints carried by the authenticated SDP, and the normal
ZZDesk encrypted identity exchange additionally binds the controlled DTLS
fingerprint to the signed peer identity. The controlled side verifies the login
ID against the signed signaling ID before normal password/2FA/IP restrictions
and permission checks. Restrictive fixed-address IP white/blacklists fall back
to native transport because an ICE pair may migrate. Invalid/missing signed
identity fails closed. The client never silently trusts an alternate key.

## Negotiated timeout (up to 60 seconds)

The existing `relay-fallback-delay` option is expressed in seconds; the
desktop, Android and iOS settings use the same stored key and input validation.
Clearing the field restores its 2.5s default. The UI accepts positive values
from 0.1 to 99.9 seconds with at most one decimal; the native RTC attempt
remains bounded as described below. Mixed automatic mode and native direct
winners keep their normal scheduling: a ready native direct candidate wins
immediately, and unsupported/unverified RTC does not hold a native relay.
Only an explicitly sole eligible RTC selection reserves bounded signaling
before using its native fallback. For values below 25 seconds, the configured
grace starts once the signed invitation and prepared native fallback are both
ready. For values at or above 25 seconds, the normal authenticated native
future is not polled until RTC definitively fails or the bounded attempt
expires. This avoids returning a stale relay or controlled connection after
its existing approximately 30-second idle deadline and never starts a second
RTC attempt or concurrent fallback relay. No server idle limit is changed.
Definitive RTC failure always allows immediate fallback.

The original default negotiation deadline remains 10s. A sole RTC selection
with an explicit longer delay may request 10,000–60,000ms, clamped to the 60s
absolute maximum from attempt start. For example, 20s and 60s are real bounded
requests, not minimum sleeps. A shorter configured grace can still end the
attempt early. The controlled endpoint adopts only the server-signed agreed
value, and the existing server session TTL remains 60s from OPEN. The outer
RTC deadline is distinct from the ICE implementation's approximately 30-second
checking-failure deadline; it also covers signaling and secure data-channel
establishment. After a long RTC attempt ends, establishing the fresh native
connection can take additional time. Mixed-mode defaults and true forced
relay are unaffected.

Backward-compatible duration capability, no new protobuf fields:

- Legacy unsigned HELLO requests capability 0; server-signed CHALLENGE, PROVE
  and READY carry CAP1. Duration-capable HELLO requests bit 2; those signed
  frames carry CAP3 (base 1 plus duration 2). A new endpoint retries legacy
  signaling at most once within its bounded pre-auth phase after unsupported
  HELLO, with the same strict TLS and pinned identity proof.
- A signed OPEN has an empty payload for the legacy 10s default. Only a
  CAP2-enabled channel may send exactly four big-endian duration bytes in
  range 10,000–60,000. Both authenticated peers must advertise CAP2 for an
  extended agreement. The server sends a signed four-byte agreed duration to
  each capable recipient and an empty payload to legacy recipients. A legacy
  target retains 10s. Controller rejects an agreement above its requested
  value; all peers reject malformed, out-of-range, unsigned and stale frames.
- Signed PING/echo remains paced during long negotiation; idle heartbeat
  skips/reset elapsed ticks. Session capacity, expiry and per-peer quotas are
  preserved. Canceling an attempt closes its ICE/DTLS PC on all early exits;
  established data tasks are independent of signaling reconnection. The
  listener responds to the existing explicit network/rendezvous restart
  event with bounded reconnect, without resetting an established data channel.

## Tests and operational interpretation

Use the isolated server fixture, strict ephemeral TLS CA/IP-SAN certificate,
synthetic registered IDs and host-only ICE. Run the ignored integration tests
listed in `src/rtc_signaling.rs` only against that fixture; required environment
variables are described by that module. The final tests cover signed data
exchange in both directions, delayed actual data channel beyond the old 10s
bound, legacy duration fallback, wrong/replayed identity, forced policy,
resource cleanup and relay deadline bounds. The long sole RTC regression
also uses a real local TCP connection: after 31 seconds of simulated RTC
failure, a fresh connection delivers application bytes without triggering the
30-second idle deadline. Android and iOS settings widget tests exercise
20/60-second input, cancellation, reset, persisted display and fixed options.
No production traffic is sent by these isolated tests.

Operational logs contain only aggregate local/remote ICE candidate counters
by address family and candidate type, sent/added counts, and signaling phase;
these diagnostics do not emit candidate addresses, SDP, keys, signatures or
session nonces. The LAN and WAN direct status is independent of configured
preference. On 26 December 2026, real cross-network Windows endpoints achieved
signed READY, invitation, connected ICE/DTLS, authenticated WebRTC direct
status and first video frame on two attempts. Other attempts properly fell
back after ICE did not connect. That evidence is not a guarantee across NAT,
CGNAT, IPv6, restricted networks or every platform. Android, macOS, Linux and
iOS platform coverage must be stated separately; iOS is controller-only.
