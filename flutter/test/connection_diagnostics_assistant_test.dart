import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:zzdesk/common/widgets/connection_diagnostics_assistant.dart';

const _report = <String, dynamic>{
  'schema_version': 1,
  'connection_state': 'connected',
  'transport': 'Relay',
  'direct': false,
  'encrypted': true,
  'application_rtt_ms': 300,
  'rtt_sample_age_ms': 1000,
  'remote_ip': '192.0.2.122',
  'peer_id': 'PRIVATE-ID',
};

Future<void> showAssistant(
  WidgetTester tester, {
  required Future<void> Function(String) copy,
  bool chinese = false,
  bool dark = false,
  double scale = 1,
}) async {
  await tester.pumpWidget(MaterialApp(
    theme: ThemeData(
      brightness: dark ? Brightness.dark : Brightness.light,
      useMaterial3: true,
    ),
    builder: (context, child) => MediaQuery(
      data:
          MediaQuery.of(context).copyWith(textScaler: TextScaler.linear(scale)),
      child: child!,
    ),
    home: Scaffold(
      body: SingleChildScrollView(
        child: Padding(
          padding: const EdgeInsets.all(12),
          child: ConnectionDiagnosticsAssistant(
            report: _report,
            languageCode: chinese ? 'zh_CN' : 'en',
            copyText: copy,
          ),
        ),
      ),
    ),
  ));
  await tester.tap(find.byKey(const ValueKey('diagnostics-assistant')));
  await tester.pumpAndSettle();
}

Future<void> review(WidgetTester tester) async {
  final button = find.byKey(const ValueKey('review-ai-diagnostics'));
  await tester.ensureVisible(button);
  await tester.tap(button);
  await tester.pumpAndSettle();
}

void main() {
  testWidgets('manual review and cancel do not copy or transmit anything',
      (tester) async {
    final copied = <String>[];
    await showAssistant(tester, copy: (text) async => copied.add(text));
    expect(find.text('Relay path selected'), findsOneWidget);
    expect(copied, isEmpty);
    await review(tester);
    expect(copied, isEmpty);
    expect(find.text('AI prompt preview'), findsOneWidget);
    expect(find.textContaining('copied text may also be sent to the connected remote device'), findsOneWidget);
    final prompt = tester
        .widget<SelectableText>(
            find.byKey(const ValueKey('redacted-ai-prompt-text')))
        .data!;
    expect(prompt, isNot(contains('192.0.2.122')));
    expect(prompt, isNot(contains('PRIVATE-ID')));
    await tester.tap(find.text('Close'));
    await tester.pumpAndSettle();
    expect(copied, isEmpty);
  });

  testWidgets(
      'only explicit clipboard confirmation copies the exact reviewed text',
      (tester) async {
    final copied = <String>[];
    await showAssistant(tester, copy: (text) async => copied.add(text));
    await review(tester);
    final reviewed = tester
        .widget<SelectableText>(
            find.byKey(const ValueKey('redacted-ai-prompt-text')))
        .data!;
    final button = find.byKey(const ValueKey('copy-redacted-ai-prompt'));
    await tester.tap(button);
    await tester.pumpAndSettle();
    expect(copied, [reviewed]);
    expect(find.text('Copied to clipboard. No AI service was called.'), findsOneWidget);
    final copiedButton = tester.widget<FilledButton>(button);
    expect(copiedButton.onPressed, isNull);
  });

  testWidgets('clipboard failure is explicit and recoverable', (tester) async {
    var attempts = 0;
    await showAssistant(tester, copy: (text) async {
      attempts++;
      if (attempts == 1) throw StateError('clipboard unavailable');
    });
    await review(tester);
    final button = find.byKey(const ValueKey('copy-redacted-ai-prompt'));
    await tester.tap(button);
    await tester.pumpAndSettle();
    expect(find.text('Copy failed. Try again.'), findsOneWidget);
    await tester.tap(button);
    await tester.pumpAndSettle();
    expect(attempts, 2);
    expect(tester.widget<FilledButton>(button).onPressed, isNull);
  });

  testWidgets('Chinese and narrow dark UI remain usable', (tester) async {
    tester.view.physicalSize = const Size(320, 640);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);
    await showAssistant(tester, copy: (_) async {}, chinese: true, dark: true);
    expect(find.text('本地分析与 AI 协助'), findsOneWidget);
    await review(tester);
    expect(find.text('AI 排查提示词预览'), findsOneWidget);
    expect(tester.takeException(), isNull);
    final button = find.byKey(const ValueKey('copy-redacted-ai-prompt'));
    expect(tester.getRect(button).right, lessThanOrEqualTo(320));
    await tester.tap(button);
    await tester.pumpAndSettle();
    expect(tester.takeException(), isNull);
  });

  testWidgets('two-times text scale keeps review and copy usable',
      (tester) async {
    tester.view.physicalSize = const Size(360, 720);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);
    final copied = <String>[];
    await showAssistant(tester,
        copy: (text) async => copied.add(text),
        chinese: true,
        dark: true,
        scale: 2);
    await review(tester);
    expect(tester.takeException(), isNull);
    final button = find.byKey(const ValueKey('copy-redacted-ai-prompt'));
    await tester.tap(button);
    await tester.pumpAndSettle();
    expect(copied, hasLength(1));
    expect(tester.takeException(), isNull);
  });
}
