// Presentation labels; independently persisted native options are unchanged.
const String zzlinkSettingsTitle = 'ZZLink (Experimental)';
const String zzlinkSchedulerLabel = 'Intelligent connection scheduling';

/// Keep the newer multi-stream toggle hidden when an older native library
/// is still installed. Both migration and QUIC are prerequisites.
const String zzlinkAppflowLabel =
    'QUIC multi-stream (experimental, both devices)';

bool canShowZzlinkAppflow({
  required String nativeCapability,
  required bool migration,
  required bool quic,
}) =>
    nativeCapability == 'Y' && migration && quic;
