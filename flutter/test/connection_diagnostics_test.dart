import 'dart:convert';
import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:zzdesk/common.dart';
import 'package:zzdesk/common/widgets/connection_diagnostics.dart';
import 'package:zzdesk/common/widgets/connection_diagnostics_assistant.dart';
import 'package:zzdesk/generated_bridge.dart';
import 'package:zzdesk/models/connection_diagnostics.dart';
import 'package:zzdesk/models/platform_model.dart';

class _Binding extends Fake implements ZzdeskImpl {
  @override
  String translate(
          {required String name, required String locale, dynamic hint}) =>
      name;

  @override
  String mainGetAppNameSync({dynamic hint}) => 'ZZDesk';

  @override
  String mainGetLocalOption({required String key, dynamic hint}) => '';

  @override
  String getLocalFlutterOption({required String k, dynamic hint}) => '';
}

Map<String, dynamic> ready(String transport, {bool direct = true}) => {
      'name': 'connection_ready',
      'secure': 'true',
      'direct': direct ? 'true' : 'false',
      'stream_type': transport,
    };

const _captureKey = ValueKey('diagnostics-capture');
String? get _screenshotFolder =>
    Platform.environment['ZZDESK_DIAGNOSTICS_SCREENSHOTS'];

Future<void> _capture(WidgetTester tester, String name) async {
  final folder = _screenshotFolder;
  if (folder == null || folder.isEmpty) return;
  final boundary = tester.renderObject<RenderRepaintBoundary>(find.byKey(_captureKey));
  await tester.runAsync(() async {
    final image = await boundary.toImage(pixelRatio: 1);
    try {
      final data = await image.toByteData(format: ui.ImageByteFormat.png);
      if (data != null) {
        await File('$folder/$name.png').writeAsBytes(data.buffer.asUint8List());
      }
    } finally {
      image.dispose();
    }
  });
}

void main() {
  setUpAll(() async {
    if (_screenshotFolder == null) return;
    final font = File(r'C:\Windows\Fonts\segoeui.ttf');
    if (await font.exists()) {
      final loader = FontLoader('DiagnosticsReviewFont')
        ..addFont(Future.value(ByteData.sublistView(await font.readAsBytes())));
      await loader.load();
    }
  });
  test('only actual selected transport, no option or loss inference', () {
    final model = ConnectionDiagnosticsModel();
    expect(model.snapshot.toRedactedJson()['direct'], isNull);
    expect(model.snapshot.applicationRttMs, isNull);
    model.recordConnectionReady(ready('WebRTC/IPv6'));
    expect(model.snapshot.transport, 'WebRTC/IPv6');
    expect(model.snapshot.direct, true);
    expect(model.snapshot.encrypted, true);
    expect(model.snapshot.directFailureReason, 'direct_selected');

    model.recordConnectionReady(ready('QUIC'));
    expect(model.snapshot.transport, 'QUIC');
    expect(model.snapshot.direct, true);
    expect(model.snapshot.encrypted, true);

    model.recordConnectionReady(ready('Relay', direct: false));
    expect(model.snapshot.transport, 'Relay');
    expect(model.snapshot.direct, false);
    expect(model.snapshot.directFailureReason, 'not_reported');
    expect(model.snapshot.toRedactedJson()['packet_loss_percent'], isNull);

    model.recordConnectionReady(ready('UDP'));
    expect(model.snapshot.transport, 'UDP/KCP');
    model.recordConnectionReady({'stream_type': 'untrusted 192.168.1.33'});
    expect(model.snapshot.transport, 'unknown');
    expect(model.snapshot.encrypted, isNull);
    expect(model.snapshot.direct, isNull);
  });

  test('native timing fields independent, old data expires', () {
    var now = Duration.zero;
    final model = ConnectionDiagnosticsModel(monotonicNow: () => now);
    model.recordConnectionReady(ready('TCP'));
    model.recordQualityStatus({'delay': '0', 'target_bitrate': '0'});
    expect(model.snapshot.applicationRttMs, isNull);
    expect(model.snapshot.targetBitrateKbps, isNull);
    model.recordQualityStatus({
      'speed': '0.00kB/s',
      'delay': '45',
      'target_bitrate': '3500',
    });
    expect(model.snapshot.receiveKibPerSecond, 0);
    expect(model.snapshot.applicationRttMs, 45);
    expect(model.snapshot.targetBitrateKbps, 3500);
    now += const Duration(seconds: 9);
    model.recordQualityStatus({'speed': '11.25kB/s'});
    expect(model.snapshot.receiveKibPerSecond, 11.25);
    expect(model.snapshot.applicationRttMs, 45);
    now += const Duration(seconds: 2);
    expect(model.snapshot.applicationRttMs, isNull);
    expect(model.snapshot.targetBitrateKbps, isNull);
    expect(model.snapshot.rttSampleAgeMs, 11000);
    expect(model.snapshot.receiveKibPerSecond, 11.25);
    expect(model.snapshot.receiveSampleAgeMs, 2000);
  });

  test('new connection or transport switch never inherits stale metrics', () {
    final model = ConnectionDiagnosticsModel();
    model.recordConnectionReady(ready('QUIC'));
    expect(model.snapshot.transport, 'QUIC');
    expect(model.snapshot.direct, true);
    expect(model.snapshot.encrypted, true);

    model.recordConnectionReady(ready('Relay', direct: false));
    model.recordQualityStatus({'speed': '3.12kB/s', 'delay': '35'});
    model.recordConnectionReady(ready('WebRTC'));
    expect(model.snapshot.transport, 'WebRTC');
    expect(model.snapshot.applicationRttMs, isNull);
    expect(model.snapshot.receiveKibPerSecond, isNull);
    model.beginConnection();
    model.recordQualityStatus({'delay': '99'});
    expect(model.snapshot.connectionState, 'connecting');
    expect(model.snapshot.applicationRttMs, isNull);
    expect(model.snapshot.direct, isNull);
    model.markDisconnected();
    expect(model.snapshot.connectionState, 'disconnected');
  });

  test('known direct failures only from explicit native events', () {
    final model = ConnectionDiagnosticsModel();
    model.recordConnectionReady(ready('TCP'));
    model.recordConnectionError({
      'title': 'Privacy mode',
      'type': 'error',
      'text': 'Timeout',
    });
    expect(model.snapshot.connectionState, 'connected');
    model.recordConnectionError({
      'title': 'Connection Error',
      'type': 'relay-hint',
      'text': 'failed for 192.168.33.55',
    });
    expect(model.snapshot.connectionState, 'disconnected');
    expect(
        model.snapshot.directFailureReason, 'direct_transport_interrupted');
    expect(model.snapshot.toReport(), isNot(contains('192.168.33.55')));

    model.beginConnection();
    model.recordConnectionError({
      'title': 'Connection Error',
      'type': 'error',
      'text': 'Failed to make direct connection to remote desktop: Please try later',
    });
    expect(model.snapshot.connectionError, 'direct_attempt_failed');
    expect(model.snapshot.directFailureReason, 'direct_attempt_failed');

    model.beginConnection();
    model.recordConnectionError({
      'title': 'Connection Error',
      'type': 'error',
      'text': 'Remote desktop is offline',
    });
    expect(model.snapshot.connectionError, 'offline');
    expect(model.snapshot.directFailureReason, 'connection_not_established');
  });

  test('report allowlist excludes raw untrusted event data', () {
    final model = ConnectionDiagnosticsModel();
    const secret = 'secret-token-101.2.3.4-device-12345678';
    model.recordConnectionReady({
      ...ready('TCP'),
      'id': secret,
      'address': secret,
      'password': secret,
    });
    model.recordQualityStatus({
      'speed': secret,
      'delay': secret,
      'target_bitrate': '-10',
      'raw_log': secret,
      'packet_loss_percent': 99,
    });
    expect(model.snapshot.toReport(), isNot(contains(secret)));
    expect(model.snapshot.receiveKibPerSecond, isNull);
    expect(model.snapshot.applicationRttMs, isNull);
    expect(model.snapshot.targetBitrateKbps, isNull);
    expect(model.snapshot.toRedactedJson()['packet_loss_percent'], isNull);
    final report = jsonDecode(model.snapshot.toReport()) as Map;
    expect(report['schema_version'], 1);
    expect(report.containsKey('id'), false);
    expect(report.containsKey('address'), false);
    expect(report.containsKey('raw_log'), false);
  });

  group('native session event and actual shared dialog', () {
    setUpAll(() async {
      isTest = true;
      platformFFI.setBindingForTesting(_Binding());
      await initGlobalFFI();
    });

    testWidgets('selected path and live measurements reach the dialog and one-click copy',
        (tester) async {
      tester.view.physicalSize = const Size(420, 800);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      String? copied;
      tester.binding.defaultBinaryMessenger
          .setMockMethodCallHandler(SystemChannels.platform, (call) async {
        if (call.method == 'Clipboard.setData') {
          copied = (call.arguments as Map)['text'] as String?;
        }
        return null;
      });
      addTearDown(() => tester.binding.defaultBinaryMessenger
          .setMockMethodCallHandler(SystemChannels.platform, null));
      await tester.pumpWidget(RepaintBoundary(
        key: _captureKey,
        child: MaterialApp(
          navigatorKey: globalKey,
          theme: ThemeData(
              brightness: Brightness.dark,
              fontFamily: _screenshotFolder == null ? null : 'DiagnosticsReviewFont'),
          home: const Scaffold(),
        ),
      ));
      final model = gFFI.connectionDiagnosticsModel;
      model.beginConnection();
      final stream =
          gFFI.ffiModel.startEventListener(gFFI.sessionId, 'private-test-peer');
      await stream(ready('WebSocket', direct: false));
      await stream({
        'name': 'update_quality_status',
        'speed': '10.25kB/s',
        'delay': '180',
        'target_bitrate': '2500',
      });
      expect(model.snapshot.transport, 'WebSocket');
      expect(model.snapshot.direct, false);
      final done = showConnectionDiagnostics(gFFI.dialogManager, model);
      await tester.pumpAndSettle();
      expect(find.text('Connection diagnostics'), findsOneWidget);
      expect(find.text('WebSocket'), findsOneWidget);
      expect(find.text('Relay connection'), findsOneWidget);
      expect(find.text('180 ms'), findsOneWidget);
      expect(find.text('10.25 KiB/s'), findsOneWidget);
      expect(find.text('No direct failure reason reported'), findsOneWidget);
      expect(find.byType(ConnectionDiagnosticsAssistant), findsOneWidget);
      await _capture(tester, 'dialog-mobile-dark-top');
      expect(find.text('Clipboard synchronization may also copy this report to the connected device if enabled.'), findsOneWidget);
      final button = find.byKey(const ValueKey('copy-diagnostic-report'));
      await tester.ensureVisible(button);
      await tester.pumpAndSettle();
      await _capture(tester, 'dialog-mobile-dark-bottom');
      await tester.tap(button);
      await tester.pump();
      expect(copied, isNotNull);
      final report = jsonDecode(copied!) as Map;
      expect(report['transport'], 'WebSocket');
      expect(report['encrypted'], true);
      expect(report['packet_loss_percent'], isNull);
      expect(copied, isNot(contains('private-test-peer')));
      expect(find.text('Diagnostic report copied'), findsOneWidget);
      await tester.tap(find.text('Close'));
      await tester.pumpAndSettle();
      await done;
      expect(find.byType(ConnectionDiagnosticsBody), findsNothing);
      expect(tester.takeException(), isNull);
    });
  });

  testWidgets('narrow large-text layout scrolls and expires stopped samples',
      (tester) async {
    tester.view.physicalSize = const Size(320, 480);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);
    var now = Duration.zero;
    final model = ConnectionDiagnosticsModel(monotonicNow: () => now)
      ..recordConnectionReady(ready('TCP'))
      ..recordQualityStatus({'speed': '3.12kB/s', 'delay': '40'});
    await tester.pumpWidget(MaterialApp(
      home: MediaQuery(
        data: const MediaQueryData(textScaler: TextScaler.linear(1.5)),
        child: Scaffold(
          body: SingleChildScrollView(
            padding: const EdgeInsets.all(12),
            child: ConnectionDiagnosticsBody(
              model: model,
              localize: (s) => s,
              showAssistant: false,
            ),
          ),
        ),
      ),
    ));
    expect(find.text('40 ms'), findsOneWidget);
    now += const Duration(seconds: 11);
    await tester.pump(const Duration(seconds: 1));
    expect(find.text('40 ms'), findsNothing);
    expect(find.text('Sample expired'), findsNWidgets(2));
    final copy = find.byKey(const ValueKey('copy-diagnostic-report'));
    await tester.ensureVisible(copy);
    expect(copy, findsOneWidget);
    expect(tester.takeException(), isNull);
    // Dispose periodic timer before the test completes.
    await tester.pumpWidget(const SizedBox.shrink());
  });

  for (final platform in [
    TargetPlatform.windows,
    TargetPlatform.macOS,
    TargetPlatform.android,
    TargetPlatform.iOS,
  ]) {
    for (final brightness in Brightness.values) {
      testWidgets('diagnostic panel $platform $brightness scrollable and valid',
          (tester) async {
        final desktop =
            platform == TargetPlatform.windows || platform == TargetPlatform.macOS;
        tester.view.physicalSize =
            desktop ? const Size(620, 520) : const Size(360, 680);
        tester.view.devicePixelRatio = 1;
        addTearDown(tester.view.resetPhysicalSize);
        addTearDown(tester.view.resetDevicePixelRatio);
        final model = ConnectionDiagnosticsModel()
          ..recordConnectionReady(ready('WebRTC/IPv6'))
          ..recordQualityStatus({'delay': '83', 'speed': '19.00kB/s'});
        await tester.pumpWidget(RepaintBoundary(
          key: _captureKey,
          child: MaterialApp(
            theme: ThemeData(
                platform: platform,
                brightness: brightness,
                fontFamily: _screenshotFolder == null ? null : 'DiagnosticsReviewFont'),
            home: Scaffold(
              body: SingleChildScrollView(
                padding: const EdgeInsets.all(16),
                child: ConnectionDiagnosticsBody(model: model, localize: (s) => s),
              ),
            ),
          ),
        ));
        expect(find.text('WebRTC/IPv6'), findsOneWidget);
        expect(find.text('83 ms'), findsOneWidget);
        expect(find.text('Direct connection'), findsOneWidget);
        await _capture(tester, 'panel-${platform.name}-${brightness.name}');
        final assistant = find.byType(ConnectionDiagnosticsAssistant);
        await tester.ensureVisible(assistant);
        expect(assistant, findsOneWidget);
        expect(tester.takeException(), isNull);
        await tester.pumpWidget(const SizedBox.shrink());
      });
    }
  }

}
