# ZZLink direct initial race — design and acceptance gates

Status: source-integrated independent race; isolated actual WSS + ICE + mutually authenticated QUIC + ordinary application KX verified. Full app / WAN acceptance still pending. No additional service/container/port, no deployment. Existing Phase8 post-login QUIC independent WAN success and Phase9 recovery improvements remain separate rollback points.

Current owner exchange begins after application login (src/client/io_loop.rs, src/zzlink/owner_control.rs); candidate prewarm reduces upgrade latency but does not compete before the initial path establishment. Do not delay WebRTC to force a win. Existing server rtc_control.rs authenticates enrolled identities, signs the session, limits capability bits and validates SDP/ICE grammar; it is not a blind tunnel.

Preferred route: extend the existing authenticated HBBS RTC endpoint with an explicitly mutual initial-QUIC purpose/capability distinct from WebRTC. No added listener/container/port/service; additive server software support needs approval prior to deployment, preserving timestamped rollback and old clients. New binary offer/answer/trickle must bind identities, exact server session, roles, nonce, attempt, sequence, ICE credentials and ephemeral TLS certificate fingerprint. Use standard authenticated ICE and pinned mutual TLS. No fake SDP, bypass or weakened authentication. Only allocate bounded resources after authenticated permission; reject stale, cross-session, malformed or mismatched identity. Keep ordinary login/password and device access permission check mandatory, no screen/input before authorization.

Controlled listener can advertise independent QUIC while WebRTC transport is off using same signed signaling listener. Mixed/old peers/server do not advertise capability; bypass new candidate and retain original route timing. Enter new QUIC path as a separate opt-in initial race contender; never delay other paths beyond existing grace. Adopt only actual verified path plus application handshake. Cancel losing candidates correctly; keep existing post-login upgrade as separate option. Existing verified UDP-ticket socket alternative can be studied in isolation but cannot fix networks where underlying UDP punch fails.

Gates:
- all legacy/default server and client tests; mixed capabilities, malformed/stale signatures, wrong identity, replay, authorization, concurrency and cancellation;
- actual local authenticated rendezvous and encrypted data/real ordinary login with RTC transport disabled, no additional service;
- same network ABBA cold/warm first-success/any direct, time-to-first-frame, adoption, input-to-visible P50/P95, frame cadence, queues, weak-network and long-session, same host concurrent owners, network change recovery;
- no production 101 update without explicit user approval. If later approved, keep dated image and config/db/key rollback and validate old clients/endpoints before new path. No paid CI.
