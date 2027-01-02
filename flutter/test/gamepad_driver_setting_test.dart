import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:zzdesk/desktop/pages/gamepad_driver_setting.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  const channel = MethodChannel('test/zzdesk/gamepad-driver');
  final calls = <String>[];
  var status = 'missing';
  var launchStatus = 'installing';
  final messenger =
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
  setUp(() {
    calls.clear();
    status = 'missing';
    launchStatus = 'installing';
    messenger.setMockMethodCallHandler(channel, (call) async {
      calls.add(call.method);
      if (call.method == 'gamepadDriverStatus') return status;
      if (call.method == 'installGamepadDriver') return launchStatus;
      throw MissingPluginException();
    });
  });
  tearDown(() => messenger.setMockMethodCallHandler(channel, null));

  Future<void> mount(WidgetTester tester, {bool enabled = true}) async {
    await tester.pumpWidget(MaterialApp(
        home: Scaffold(
      body: GamepadDriverSetting(
          enabled: enabled, text: (key) => key, channel: channel),
    )));
    await tester.pumpAndSettle();
  }

  testWidgets('shows missing status without launching the installer',
      (tester) async {
    await mount(tester);
    expect(find.text('Gamepad driver missing'), findsOneWidget);
    expect(find.text('Install gamepad driver'), findsOneWidget);
    expect(find.text('Refresh'), findsNothing);
    expect(calls, ['gamepadDriverStatus']);
  });

  testWidgets('no manual refresh, status rechecks on app resume', (tester) async {
    await mount(tester);
    status = 'ready';
    tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.paused);
    tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.resumed);
    await tester.pumpAndSettle();
    expect(find.text('Gamepad driver running'), findsOneWidget);
    expect(find.text('Refresh'), findsNothing);
    expect(calls.where((call) => call == 'gamepadDriverStatus').length,
        greaterThanOrEqualTo(2));
    expect(calls, isNot(contains('installGamepadDriver')));
  });

  testWidgets('cancel confirmation never calls native install', (tester) async {
    await mount(tester);
    await tester.tap(find.text('Install gamepad driver'));
    await tester.pumpAndSettle();
    expect(find.text('Gamepad driver install confirmation'), findsOneWidget);
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(calls, ['gamepadDriverStatus']);
  });

  testWidgets('explicit install then polls until driver runs', (tester) async {
    await mount(tester);
    await tester.tap(find.text('Install gamepad driver'));
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(FilledButton, 'Install'));
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 50));
    expect(calls, ['gamepadDriverStatus', 'installGamepadDriver']);
    expect(find.text('Gamepad driver installing'), findsOneWidget);
    expect(find.widgetWithText(OutlinedButton, 'Install gamepad driver'),
        findsNothing);
    status = 'ready';
    await tester.pump(const Duration(seconds: 2));
    await tester.pumpAndSettle();
    expect(find.text('Gamepad driver running'), findsOneWidget);
    expect(calls,
        ['gamepadDriverStatus', 'installGamepadDriver', 'gamepadDriverStatus']);
  });

  testWidgets('locked safety settings cannot launch installer', (tester) async {
    await mount(tester, enabled: false);
    final button = tester.widget<OutlinedButton>(
        find.widgetWithText(OutlinedButton, 'Install gamepad driver'));
    expect(button.onPressed, isNull);
    expect(calls, ['gamepadDriverStatus']);
  });

  testWidgets('already-installed driver cannot be replaced', (tester) async {
    status = 'installed';
    await mount(tester);
    expect(find.text('Gamepad driver restart required'), findsOneWidget);
    expect(find.widgetWithText(OutlinedButton, 'Install gamepad driver'),
        findsNothing);
    expect(calls, ['gamepadDriverStatus']);
  });

  testWidgets('failed package signature never offers repeat installation',
      (tester) async {
    launchStatus = 'invalid_package';
    await mount(tester);
    await tester.tap(find.text('Install gamepad driver'));
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(FilledButton, 'Install'));
    await tester.pumpAndSettle();
    expect(find.text('Gamepad driver signature invalid'), findsOneWidget);
    expect(find.widgetWithText(OutlinedButton, 'Install gamepad driver'),
        findsNothing);
  });

  testWidgets('missing bundled bytes give explicit guidance', (tester) async {
    status = 'package_missing';
    await mount(tester);
    expect(find.text('Gamepad driver package missing'), findsOneWidget);
    expect(find.widgetWithText(OutlinedButton, 'Install gamepad driver'),
        findsNothing);
  });
}
