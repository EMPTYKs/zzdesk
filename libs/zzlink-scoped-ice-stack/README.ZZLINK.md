# Android-only scoped ICE stack

This is an exact source copy of `rustdesk-org/webrtc` commit `e4e17990ea8342192d7164d3a8cadc48ef083d5b`: ice, util, stun, turn and mdns. Original MIT/Apache 2.0 notices and crate files remain. No PeerConnection, DTLS, SCTP or media stack is included. This independent optional target-specific graph will leave the original desktop and WebRTC git graph unchanged.

Only `util/src/vnet/net.rs` and a new unit test are modified; see util/ZZLINK-PATCH-NOTES.md. All inter-crate source paths and versions match the pinned commit. Root optional Android aliases may select these path crates; default native/legacy builds need not compile them.

No new Internet service or network authorization is provided. Scoped providers must retain active-network identity and fail closed.
