import 'package:flutter_test/flutter_test.dart';
import 'package:zzdesk/common.dart';
import 'package:zzdesk/common/zzlink_appflow_option.dart';
import 'package:zzdesk/consts.dart';

void main() {
  test('appflow shown only with exact native capability and both prerequisites',
      () {
    for (final capability in ['', 'N', 'Y', 'true']) {
      for (final migration in [false, true]) {
        for (final quic in [false, true]) {
          expect(
              canShowZzlinkAppflow(
                  nativeCapability: capability,
                  migration: migration,
                  quic: quic),
              capability == 'Y' && migration && quic);
        }
      }
    }
  });
  test('new option is explicitly opt-in even when unset or inherited', () {
    expect(option2bool(kOptionAllowZzlinkAppflow, ''), isFalse);
    expect(option2bool(kOptionAllowZzlinkAppflow, 'N'), isFalse);
    expect(option2bool(kOptionAllowZzlinkAppflow, 'Y'), isTrue);
    expect(bool2option(kOptionAllowZzlinkAppflow, true), 'Y');
    // Both encodings of OFF (default client empty string and managed
    // client's N) are checked above. Resolving a managed-client default
    // requires the native FFI and is not part of this pure option test.
  });
}
