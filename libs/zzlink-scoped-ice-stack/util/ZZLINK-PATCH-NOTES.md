# ZZLink scoped UDP adaptation

Vendored from exact `rustdesk-org/webrtc` revision `e4e17990ea8342192d7164d3a8cadc48ef083d5b`, util (webrtc-util 0.11.0). Retained upstream MIT and Apache-2.0 license files and original sources.

Modification: add `Net::Scoped` and `ScopedUdpNetwork` in `src/vnet/net.rs`; interface enumeration, bind, DNS and dial use only the provider for this explicitly selected instance. No default route, process binding, global mutable configuration, new service or new dependency; the original `Net::VNet` and `Net::Ifs` branches are unchanged.

Tests in `src/vnet/net/scoped_network_test.rs`: real UDP loopback exchange through per-instance provider, separate providers, epoch failure no implicit fallback, explicit host membership, family and port enforcement, and unchanged default Net binding. Platform adapter must still prove actual Android Network.bindSocket on-device before release.
