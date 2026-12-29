# Local device workspace (native clients)

Open **Accessible devices → More → Device groups** on Windows, macOS,
Android, or iOS. Create a group and use its Add devices picker for
bulk membership management; the picker uses the currently loaded recent,
favorite, and discovered peer lists. Alternatively, use an individual
device's existing context menu → Add to device group. In sufficiently wide
views, existing multiple-selection mode also exposes a group assignment
action (the group manager remains available on narrow mobile layouts).

Groups support multiple memberships, rename, remove individual references,
and delete group (confirmation). Group removal never calls peer removal,
favorite removal, or any remote operation. Device rows and Connect call the
original ordinary ID connection flow, honoring existing identity,
authentication, remote permissions, and relay settings. This is not a means
of bypassing a remote login. A group stores stable device IDs, not aliases,
passwords, authentication tokens, online flags, or a copy of peer records.
Known aliases and hostnames are derived from the existing peer models when
the dialog opens; after a peer is removed from the recent cache, the group
may still show its original ID and allows an ordinary connection by that ID.
Device group labels in the directory are not invented online status or
network endpoints. The workspace is local to this client's profile, not
an account-synchronized organization directory.

## Storage and compatibility

Versioned JSON is stored through the existing LocalConfig Flutter option
`local-device-workspace-v1`. The model deduplicates exact ID references,
rejects invalid or duplicate case-insensitive group names, bounds groups
to 50, devices per group to 1000, total UTF-8 payload to 512 KiB, and
serializes writes in the home UI isolate. Each edit reads the current
value, then verifies its write by reading back through the native binding.
A malformed or unsupported schema is not silently reset. The old recent,
favorite, LAN filters, order, alias and favorite operations are unchanged.
Existing OS desktop shortcuts are preserved. No additional backend
service, user account, dependency, remote command, or wire format is
introduced. Browser clients do not expose this feature.

## QA scope

The focused fixtures exercise model persistence/read-back/concurrency,
corrupt and failed-write behavior, group assignment, rename, explicit
membership removal, add-device picker, quick-connect result identity,
and deletion/cancel. The group dialog is covered using desktop/mobile
TargetPlatform variants; the peer list More entry and per-peer grouping
action are exercised using the production widgets with an event-shaped
test binding, and existing rename, favorite and menu semantics regressions
remain applicable. This is local widget/bridge-fixture testing, not a
physical device install or a cross-network connection test. Actual native
config disk persistence and final four-platform installation/physical
validation remain full-app acceptance checks.
