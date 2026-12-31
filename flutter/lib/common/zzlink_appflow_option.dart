// The current ZZLink UI exposes exactly one device-wide opt-in.
const String zzlinkSettingsTitle = 'ZZLink (Experimental)';
const String zzlinkSuiteLabel = 'Enable ZZLink';
const String zzlinkSuiteTip = 'ZZLink unified switch tip';
const String zzlinkLegacyHandoverTip = 'ZZLink legacy handover tip';
const String zzlinkSaveFailedLabel = 'Failed to save ZZLink preference';

bool canShowZzlinkSuite({
  required String nativeCapability,
  required bool native,
  required bool settingsDisabled,
  required bool incomingOnly,
  required bool outgoingOnly,
  required bool hostSettingsVisible,
}) =>
    native &&
    nativeCapability == 'Y' &&
    !settingsDisabled &&
    (!incomingOnly || (!outgoingOnly && hostSettingsVisible));

// Legacy labels/helpers are retained as compatibility reference; no legacy
// component switch is rendered by the unified native settings pages.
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
