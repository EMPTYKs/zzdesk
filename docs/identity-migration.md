# ZZDesk transport identity migration

## Current status and security principles

The managed server identity migration and TLS deployment were authorized and
completed on 26 December 2026. The server now signs peer identities with its
protected Ed25519 private key; clients carry only the corresponding public
pin. Existing device IDs, device key pairs, passwords and database were
preserved. Old clients pinned to the previous managed key must upgrade.

The native managed client updates the pin only when the selected endpoint is
the exact managed server and a stored override exactly matches the old managed
public pin. Unrelated custom servers, explicit other pins, fixed settings and
all other local preferences remain untouched. Invalid or missing managed
server signatures fail closed; a connection is reported secure only after
actual authenticated peer key exchange, not merely because TLS exists.

HBBS holds the protected signing key; HBbr receives the public pin required
for relay matching and never needs signing private material. Do not infer or
recover a private key from a public value. Never put server private keys in
source control, build outputs, chat, environment variables, command arguments,
Compose files, logs or client packages.

## Safe migration procedure for another deployment

1. Inventory existing server image digests, mounts, flags, network/ports,
   database/owners and current public pins. Keep an encrypted protected backup
   and record a rollback procedure. Redact credentials and private material.
2. Generate a fresh server signing identity only in an isolated persistent
   directory on the approved server. Use the native server key-file mechanism
   with restrictive owner-only directory and file permissions (`0700` and
   `0600` on Linux; `umask 077`). Run HBBS with its identity file, not a secret
   argument. Do not copy the signing key off the server or to HBbr.
3. Distribute only the new public key. Update the client default and exact
   managed old-pin override migration, never unrelated explicit overrides.
   Validate signed synthetic identity positive, wrong/missing/old pin negative,
   and controlled DTLS fingerprint binding. Do not recreate device IDs.
4. Configure TLS from a trusted certificate matching the configured hostname
   or literal IP SAN. Publish only the trusted HTTPS/WSS reverse proxy paths;
   do not expose the private plaintext RTC signaling backend publicly or trust
   arbitrary forwarding headers. Use the server project deployment docs.
5. Stage native and signed client builds first, verify artifact hashes and
   signing, and test in isolated environment with synthetic identities. During
   an approved maintenance window confirm no active sessions; preserve native
   ports, data and prior images, switch signing identity and public relay pin
   atomically, verify existing clients upgraded and signed peers can connect.
6. Verify native TCP/UDP, LAN, relay and strict WSS positive/negative;
   authenticated RTC positive, replay/missing/forged proof negative; real
   connection-label and first-frame behavior. Never hide an actual insecure
   connection warning or weaken authentication to make a route appear working.

## Rollback

Stop only approved changed services, restore the exact recorded previous image,
protected identity mount, flags/ports and public pin to HBBS/HBbr and the
corresponding client package/config. Preserve the database and user IDs; restore
an older DB snapshot only if a schema change requires that rollback and the
operator explicitly approves. Check old-pin signed sessions and transport
health. Keep the new protected key safely for future retry, not in client files.

## Related documentation

- [Connection modes and validation](connection-modes.md)
- [Verified UDP rendezvous](udp-rendezvous.md)
- [Authenticated WebRTC signaling](webrtc-authenticated-signaling.md)
- [Client packaging](packaging.md)

The historical POC is superseded by the actual dedicated authenticated RTC
protocol. No unauthenticated legacy SDP forwarding is enabled. Server
production deployment details and certificate renewal are in the companion
ZZDesk server repository; do not paste operational secrets into either repo.
