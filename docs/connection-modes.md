# ZZDesk connection modes and verification

The switches express eligible or preferred transports, not fake success.
Actual connection status is taken from the authenticated selected stream.
Do not infer UDP direct success merely from a NAT test or WSS success from
having switched on WebSocket.

| Route | Actual behavior |
| --- | --- |
| LAN TCP direct | Normal configured device ID; server same-network address selection and pre-bound local listener. No direct-IP workaround required. |
| WAN TCP direct | Native hole punching, subject to address reachability and NAT behavior. |
| UDP/KCP direct | Verified socket and ticket-bound rendezvous proof, then actual bidirectional KCP handshake. Mapping proof alone is insufficient. |
| IPv6 direct | Independent proven IPv6 socket/ticket with actual globally reachable route and suitable rendezvous IPv6 endpoint. IPv4-only setup does not claim this mode. |
| WebSocket relay | Strict trusted TLS WSS. Native direct can still win with automatic bare-host mode; explicit WSS uses verified WSS and does not suppress independently authenticated WebRTC unless true relay-only policy applies. |
| WebRTC direct | Separate strict WSS signaling with pinned server/peer signatures, signed SDP/ICE, real direct ICE pair and normal encrypted application handshake. TURN is not reported as direct. |
| Native TCP relay | A single reliable native fallback if no eligible direct route succeeds. True forced relay suppresses direct attempts. |

## User option semantics

Native TCP, UDP/KCP, IPv6 and RTC selection affect route eligibility; default
native availability and secure fallback remain. With sole WebRTC selected,
verified signed signaling receives its bounded attempt before the native
backstop. Desktop, Android and iOS expose the same persistent fallback-delay
setting; clearing it restores 2.5 seconds. Explicit sole RTC longer values
can negotiate up to 60 seconds with compatible peers and server, bounded by
actual signed agreement. Legacy peers keep the original 10-second negotiation
limit, and definitive failure returns early. For sole RTC values at or above
25 seconds, native fallback is established only after RTC fails or expires,
to avoid returning an idle connection closed at around 30 seconds. Shorter
values retain the parallel prepared backstop. Mixed automatic/default routes
do not incur the extended wait. See the detailed
[RTC signaling protocol](webrtc-authenticated-signaling.md).

## TLS and security

The server companion deployment guide describes the trusted TLS reverse proxy,
certificate validity/renewal, raw native ports, public `/ws/id`, `/ws/relay`,
`/ws/rtc` paths, and private RTC listener. Native client TLS validation and
server-pinned signed device identity are separate protections. A valid TLS
certificate alone is not proof of the peer key. Untrusted certificates, unsigned
peer IDs or invalid signatures are not silently accepted. Explicit wrong WSS
trust does not silently downgrade; automatic bare-host WSS can fall back to the
normal authenticated native route. Never embed server signing private keys in
client builds. See [identity migration](identity-migration.md).

## Real tests and limitations

Regression tests cover native LAN listener, verified UDP/KCP packets, IPv4/IPv6
families, relay ownership/deadlines, strict WSS certificate trust and framing,
managed identity signature and peer key exchange, RTC actual encrypted data,
negotiated deadline, candidate classification, replay/role policy, retry and
cleanup. Run Cargo tests locally against isolated loopback fixtures, using
synthetic peer IDs and ephemeral test identities. Production deployment needs
separate approved actual device testing.

Two real separately networked Windows devices achieved authenticated direct
WebRTC and first video frame on 26 December 2026; earlier attempts with the same
settings fell back normally after ICE connectivity checks failed. Public STUN
can return different observed endpoints across destinations even on the same
UDP socket. TCP NAT classification is not UDP mapping/filtering classification.
NAT/CGNAT, destination-dependent egress, firewalls and missing IPv6 can still
block direct traffic. TURN/native relay is a fallback, not a direct connection.
Do not promise universal P2P success.

See [UDP proof protocol](udp-rendezvous.md) and [packaging](packaging.md).
Hardware codec availability is platform- and device-dependent; use the normal
upstream capability probe and safe software fallback. The Windows synthetic
H.264/H.265 RAM encode/decode example in `libs/scrap/examples/hwcodec_roundtrip.rs`
uses only synthetic in-memory frames, not a user's real desktop.
