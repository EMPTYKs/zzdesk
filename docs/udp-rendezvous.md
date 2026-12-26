# ZZDesk verified UDP rendezvous

## Why TCP relay was selected

The open-source server does not reply to unauthenticated UDP TestNatRequest
messages, and deliberately does not process UDP PunchHoleRequest,
PunchHoleSent or LocalAddr as a reflection/amplification precaution. Its
legacy TCP punch handler did not transfer a verified UDP port or mark the
response as an observed UDP endpoint. Merely returning a NAT-test port would
not produce a working direct KCP route.

## New paired client/server protocol

The new extension retains the ordinary rendezvous and app authentication
semantics. A real direct TCP connection obtains an unpredictable short-lived
ticket bound to that TCP endpoint and target peer. The data UDP socket is
bound to the same concrete local address as the TCP connection.

1. The controller requests a ticket over raw TCP, then sends the padded
   challenge request on its data UDP socket.
2. The server returns a challenge only to the observed same-IP tuple, once,
   with no larger datagram. The controller echoes the challenge from that
   exact tuple. The validated mapping is queried and consumed using the
   original TCP connection and target peer.
3. The server forwards only the verified mapping to the registered peer
   using the existing rendezvous path; a separate short-lived ticket is
   associated with this specific controller, peer and registered IP.
4. The controlled endpoint performs the same UDP proof on its own data
   socket and queries using the same direct TCP connection that will report
   the punch result.
5. The server consumes the controlled ticket and responds to the saved
   controller TCP sink, using only the verified mapping and marking
   is_udp. The clients run the unchanged peer punch and KCP handshake.

Unknown, missing, invalid, expired, used, mismatched tickets do not grant a
UDP route. Legacy unauthenticated UDP punch messages remain ignored. Raw
WebSocket/proxy-origin identity is not trusted for this extension. The
existing TCP/relay and session access controls remain in place.

This is return-routability proof and off-path reflection/replay protection,
not a new encrypted identity layer. Raw OSS TCP signalling is not guaranteed
encrypted, so active on-path token interception remains outside this
guarantee. The ordinary remote-session authentication is still required.
Loss of a challenge, endpoint-dependent UDP mappings, rate exhaustion,
old software or network policy may cause normal TCP direct or relay fallback.
The TCP NAT test classifies TCP only. A separately ticket-proven UDP mapping
may still attempt bounded KCP even when TCP NAT is symmetric. Explicit relay
policy, proxy policy, and server LAN/relay policy still forbid this route.
UDP and encrypted WebRTC signalling run on distinct legs, so missing WebRTC
key exchange cannot block a UDP proof. The legacy TCP leg stays available;
a UDP response must not be treated as a TCP destination.

## Local tests (no production deployment)

- Server: cargo test --offline --locked --lib
- Server: cargo test --offline --locked --test udp_ticket_integration
- Client: cargo test --locked --offline --release --lib --features hwcodec,vram,flutter udp_probe::tests
- Client: the kcp_stream tests include a combined punch/KCP synthetic roundtrip.
- Client: the ignored verified_rendezvous_to_kcp_roundtrip (TCP NAT2,
  verified UDP and KCP framed data) and legacy_rendezvous_to_tcp_direct_roundtrip
  (legacy rendezvous and bidirectional TCP framed data without HBbr) tests
  require the server's local test fixture and a loopback-only port. Never
  point them at a deployed server.

A server listener, a successful NAT probe, and raw UDP payload exchange are
not equivalent to a completed KCP stream. KCP and full remote UI/session
behavior should be checked independently.

Both ends and the rendezvous server must support the extension for the new
path. Updating just the server is not sufficient for old clients. Deploy
only after a separately approved maintenance window and backup; preserve
the current TCP relay route while rolling out compatible clients.

## 2026-12-26: effective transport policy and verified IPv6

- An independent IPv6 route is considered only when the requested option is
  enabled, policy/proxy does not force relay, a global local route exists,
  and the configured rendezvous itself has an IPv6 literal or an AAAA address
  for the same hostname. An IPv4 literal does not cause speculative DNS or
  alternate-host discovery. An IPv4-only deployment cannot prove IPv6 candidates; it safely retains
  the native IPv4/relay path.
- `TestNatRequest.udp_probe_family` (6) and response field (5) distinguish
  the explicit IPv6 family value 6 from the original same-IP proof value 0.
  The controlled notification field 12 carries this route family. The server
  forwards only a return-routable observed IPv6 socket; no client-reported
  IPv6 address is accepted as a candidate. Legacy self-reported IPv6 punching
  is not used by the new client. Original ID/login and force-relay still apply.
- Every independently proven UDP leg receives its bounded punch window and
  only an ACK earns the additional handshake window. A losing/failed leg
  releases only its own deadline. The direct_only request field 14 and
  notification field 13 prevent competing candidate legs from separately
  requesting relay when one existing native lane owns that fallback.
- The saved WebRTC preference is not itself an authenticated server capability.
  Legacy unverified SDP/ICE signaling remains disabled. The dedicated signed
  RTC signaling route runs independently of native UDP and TCP and is described
  in [authenticated WebRTC signaling](webrtc-authenticated-signaling.md).
  It never suppresses native paths purely because a legacy offer was supplied.
- The saved WebSocket preference is distinct from a usable WSS route. A raw
  IPv4/IPv6 literal does not get auto-converted to plaintext WS. Explicit WSS
  validates the actual TLS certificate and endpoint; failure is not an
  insecure downgrade. Only an actually verified TLS stream may omit redundant
  rendezvous transport encryption. Actual remote identity checks remain.
- Isolated global IPv6 addresses and real IPv6 KCP loopback are implementation
  tests, not evidence of a public IPv6 connection on current networks. The
  user-facing connection status follows the established transport, not toggles.
- When WebSocket is requested and an existing literal-IP ID/relay server
  exposes verified HTTPS WebSocket endpoints, the client can use its same-IP
  `/ws/id` and `/ws/relay` on 443 (or the already configured WebSocket port).
  Native UDP registration and TCP signaling retain first priority for direct
  connectivity. Failing native signaling or repeated unanswered UDP
  registration can try verified WSS; a verified WSS registration is treated
  as a relay-only registration. If a session actually needs relay, verified
  WSS is preferred before the original native relay. Only the exact configured
  IP and expected service ports are eligible; no third-party/peer-supplied
  addresses are probed. Each automatic WSS handshake has a 1.5-second total
  budget. Failed automatic attempts retain the original native transport
  without bypassing its normal authentication; explicitly configured WSS
  fails closed on trust errors. A real established TLS socket, not desire or
  configuration alone, determines the session's WSS label.
- The TLS and raw relay tests use ephemeral test certificates, never modify
  OS trust, and require explicit opt-in to probe either deployed WSS endpoint.
