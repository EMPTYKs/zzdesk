import 'package:flutter_test/flutter_test.dart';
import 'package:zzdesk/common.dart';
import 'package:zzdesk/common/zzlink_appflow_option.dart';
import 'package:zzdesk/consts.dart';

void main() {
  test('master only uses explicit yes/no; empty is migration state', () {
    expect(option2bool(kOptionAllowZzlinkAll, ''), isFalse);
    expect(option2bool(kOptionAllowZzlinkAll, 'N'), isFalse);
    expect(option2bool(kOptionAllowZzlinkAll, 'Y'), isTrue);
    expect(bool2option(kOptionAllowZzlinkAll, false), 'N');
    expect(bool2option(kOptionAllowZzlinkAll, true), 'Y');
  });

  test('suite available on all native roles where allowed, independent of WebRTC', () {
    for (final cap in ['', 'N', 'Y']) {
      for (final native in [false, true]) {
        for (final disabled in [false, true]) {
          for (final incomingOnly in [false, true]) {
            for (final outgoingOnly in [false, true]) {
              for (final hostVisible in [false, true]) {
                expect(
                  canShowZzlinkSuite(
                    nativeCapability: cap,
                    native: native,
                    settingsDisabled: disabled,
                    incomingOnly: incomingOnly,
                    outgoingOnly: outgoingOnly,
                    hostSettingsVisible: hostVisible,
                  ),
                  cap == 'Y' && native && !disabled &&
                      (!incomingOnly || (!outgoingOnly && hostVisible)),
                );
              }
            }
          }
        }
      }
    }
  });
}
