import 'package:flutter_test/flutter_test.dart';
import 'package:zzdesk/common.dart';
import 'package:zzdesk/generated_bridge.dart';
import 'package:zzdesk/models/platform_model.dart';

class _GamingBinding extends Fake implements ZzdeskImpl {
  final requests = <String>[];

  @override
  String translate(
          {required String name, required String locale, dynamic hint}) =>
      name;

  @override
  String getLocalFlutterOption({required String k, dynamic hint}) => '';

  @override
  String mainGetLocalOption({required String key, dynamic hint}) => '';

  @override
  Future<void> sessionPeerOption({
    required SessionID sessionId,
    required String name,
    required String value,
    dynamic hint,
  }) async {
    requests.add('$name:$value');
  }
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  final binding = _GamingBinding();
  final oldMobile = isMobile;
  var initialized = false;

  setUpAll(() async {
    isTest = true;
    isMobile = true;
    platformFFI.setBindingForTesting(binding);
    await initGlobalFFI();
    initialized = true;
  });

  tearDownAll(() {
    if (initialized) gFFI.ffiModel.releaseGamepadGamingMode();
    isMobile = oldMobile;
  });

  testWidgets('gaming mode uses only live session request and negotiated cap',
      (tester) async {
    final model = gFFI.ffiModel;
    binding.requests.clear();
    model.pi.features.gamepadGamingMode.value = false;
    await model.requestGamepadGamingMode(true);
    expect(binding.requests, isEmpty);

    model.pi.features.gamepadGamingMode.value = true;
    await model.requestGamepadGamingMode(true);
    expect(binding.requests, ['__gamepad-gaming-mode-v1:Y']);
    expect(model.gamepadGamingPending.value, isTrue);
    expect(model.gamepadGamingEnabled.value, isFalse);
    expect(model.gamepadGamingTargetFps.value, 0);

    final event = model.startEventListener(gFFI.sessionId, 'gaming-fixture');
    await event({
      'name': 'gamepad_gaming_status',
      'enabled': 'Y',
      'targetFps': '60',
    });
    expect(model.gamepadGamingPending.value, isFalse);
    expect(model.gamepadGamingEnabled.value, isTrue);
    expect(model.gamepadGamingTargetFps.value, 60);
    model.releaseGamepadGamingMode();
    await tester.pump();
    expect(binding.requests, [
      '__gamepad-gaming-mode-v1:Y',
      '__gamepad-gaming-mode-v1:N',
    ]);
    expect(model.gamepadGamingEnabled.value, isFalse);
    expect(model.gamepadGamingTargetFps.value, 0);
  });

  testWidgets('terminal host status disables only the gamepad toolbar capability',
      (tester) async {
    final model = gFFI.ffiModel;
    model.pi.features.gamepadInput.value = true;
    model.pi.features.gamepadGamingMode.value = true;
    final event = model.startEventListener(gFFI.sessionId, 'gamepad-status-fixture');
    await event({'name': 'gamepad_unavailable'});
    expect(model.pi.features.gamepadInput.value, isFalse);
    expect(model.pi.features.gamepadGamingMode.value, isTrue);
  });

  testWidgets('old peer status is ignored and malformed target cap is hidden',
      (tester) async {
    final model = gFFI.ffiModel;
    final event = model.startEventListener(gFFI.sessionId, 'gaming-fixture');
    model.pi.features.gamepadGamingMode.value = false;
    await event({
      'name': 'gamepad_gaming_status',
      'enabled': 'Y',
      'targetFps': '120',
    });
    expect(model.gamepadGamingEnabled.value, isFalse);

    model.pi.features.gamepadGamingMode.value = true;
    await event({
      'name': 'gamepad_gaming_status',
      'enabled': 'Y',
      'targetFps': '9999',
    });
    expect(model.gamepadGamingTargetFps.value, 0);
    await event({
      'name': 'gamepad_gaming_status',
      'enabled': 'N',
      'targetFps': '30',
    });
    expect(model.gamepadGamingEnabled.value, isFalse);
    expect(model.gamepadGamingTargetFps.value, 0);
  });
}
