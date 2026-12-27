import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:zzdesk/common.dart';
import 'package:zzdesk/consts.dart';
import 'package:zzdesk/desktop/pages/desktop_setting_page.dart';
import 'package:zzdesk/generated_bridge.dart';
import 'package:zzdesk/models/platform_model.dart';

class _PrivacyFake extends Fake implements ZzdeskImpl {
  Completer<String> capabilities = Completer<String>();
  Completer<void>? pendingWrite;
  final values = <String, String>{};
  int capabilityCalls = 0;
  int reads = 0;
  int writes = 0;
  bool fixed = false;
  bool ignoreWrite = false;

  @override
  String translate({required String name, required String locale, dynamic hint}) =>
      name;

  @override
  Future<String> mainGetCommon({required String key, dynamic hint}) {
    expect(key, 'supported-privacy-mode-impls');
    capabilityCalls++;
    return capabilities.future;
  }

  @override
  Future<String> mainGetOption({required String key, dynamic hint}) async {
    reads++;
    return values[key] ?? '';
  }

  @override
  bool mainIsOptionFixed({required String key, dynamic hint}) => fixed;

  @override
  bool isCustomClient({dynamic hint}) => false;

  @override
  String mainGetBuildinOption({required String key, dynamic hint}) => '';

  @override
  Future<void> mainSetOption(
      {required String key, required String value, dynamic hint}) async {
    writes++;
    pendingWrite = Completer<void>();
    await pendingWrite!.future;
    if (!ignoreWrite) values[key] = value;
  }

  // The synchronous privacy FFI must never be invoked by these widgets.
  @override
  String mainSupportedPrivacyModeImpls({dynamic hint}) =>
      throw StateError('Synchronous capability probe on UI isolate');
  @override
  String mainDefaultPrivacyModeImpl({dynamic hint}) =>
      throw StateError('Synchronous default query on UI isolate');
  @override
  String mainGetOptionSync({required String key, dynamic hint}) =>
      throw StateError('Synchronous preference query on UI isolate');
}

const _capabilities = '[["mode1","Mode one"],["mode2","Mode two"]]';
const _mode = 'privacy-mode-impl-key';

Widget _host(Widget child) => MaterialApp(
      theme: ThemeData(platform: TargetPlatform.windows),
      home: Scaffold(body: child),
    );

void main() {
  testWidgets('privacy mode delayed capability, no repeat rebuild, readback',
      (tester) async {
    final fake = _PrivacyFake();
    platformFFI.setBindingForTesting(fake);
    final fixture = ValueNotifier<int>(0);
    addTearDown(fixture.dispose);
    await tester.pumpWidget(_host(ValueListenableBuilder<int>(
        valueListenable: fixture,
        builder: (context, value, _) => Column(children: [
              Text('rebuild $value'),
              const DesktopPrivacyModeSettings(),
            ]))));
    expect(find.byType(LinearProgressIndicator), findsOneWidget);
    expect(fake.capabilityCalls, 1);
    fixture.value++;
    await tester.pump();
    expect(fake.capabilityCalls, 1);
    fake.capabilities.complete(_capabilities);
    await tester.pumpAndSettle();
    expect(fake.reads, 1);
    final second = find.widgetWithText(GestureDetector, 'Mode two');
    expect(second, findsOneWidget);
    expect(tester.widget<Radio<String>>(find.byType(Radio<String>).first).groupValue, 'mode1');
    await tester.tap(find.text('Mode two'));
    await tester.pump();
    expect(find.byType(LinearProgressIndicator), findsOneWidget);
    expect(fake.writes, 1);
    await tester.tap(find.text('Mode two'));
    await tester.pump();
    expect(fake.writes, 1);
    fake.pendingWrite!.complete();
    await tester.pumpAndSettle();
    expect(fake.values[_mode], 'mode2');
    expect(fake.reads, 2);
    expect(fake.capabilityCalls, 1);
    expect(tester.widget<Radio<String>>(find.byType(Radio<String>).first).groupValue, 'mode2');
  });

  testWidgets('privacy mode failure and retry verify actual stored value',
      (tester) async {
    final fake = _PrivacyFake()..ignoreWrite = true;
    platformFFI.setBindingForTesting(fake);
    await tester.pumpWidget(_host(const DesktopPrivacyModeSettings()));
    fake.capabilities.complete(_capabilities);
    await tester.pumpAndSettle();
    await tester.tap(find.text('Mode two'));
    await tester.pump();
    fake.pendingWrite!.complete();
    await tester.pumpAndSettle();
    expect(find.text('Failed'), findsOneWidget);
    expect(tester.widget<Radio<String>>(find.byType(Radio<String>).first).groupValue, 'mode1');
    await tester.tap(find.text('Mode two'));
    expect(fake.writes, 1);
    fake.ignoreWrite = false;
    fake.capabilities = Completer<String>()..complete(_capabilities);
    await tester.tap(find.text('Retry'));
    await tester.pumpAndSettle();
    expect(find.text('Failed'), findsNothing);
    await tester.tap(find.text('Mode two'));
    await tester.pump();
    fake.pendingWrite!.complete();
    await tester.pumpAndSettle();
    expect(fake.values[_mode], 'mode2');
  });

  testWidgets('unsupported and malformed capabilities do not invent modes',
      (tester) async {
    final fake = _PrivacyFake();
    platformFFI.setBindingForTesting(fake);
    await tester.pumpWidget(_host(const DesktopPrivacyModeSettings()));
    fake.capabilities.complete('not json');
    await tester.pumpAndSettle();
    expect(find.text('Failed'), findsOneWidget);
    expect(find.byType(Radio<String>), findsNothing);
    fake.capabilities = Completer<String>()..complete('[]');
    await tester.tap(find.text('Retry'));
    await tester.pumpAndSettle();
    expect(find.text('Unsupported privacy mode.'), findsOneWidget);
    expect(fake.writes, 0);
    expect(find.byType(Radio<String>), findsNothing);
  });

  testWidgets('privacy permission saves once and respects locked/fake values',
      (tester) async {
    final fake = _PrivacyFake();
    fake.values[kOptionEnablePrivacyMode] = bool2option(kOptionEnablePrivacyMode, false);
    platformFFI.setBindingForTesting(fake);
    final allowed = ValueNotifier<bool>(true);
    addTearDown(allowed.dispose);
    await tester.pumpWidget(_host(ValueListenableBuilder<bool>(
      valueListenable: allowed,
      builder: (context, value, _) => DesktopPrivacyPermissionSetting(
          enabled: value, fakeValue: value ? null : true),
    )));
    fake.capabilities.complete(_capabilities);
    await tester.pumpAndSettle();
    expect(tester.widget<Checkbox>(find.byType(Checkbox)).value, false);
    await tester.tap(find.text('Enable privacy mode'));
    await tester.pump();
    await tester.tap(find.text('Enable privacy mode'));
    await tester.pump();
    expect(fake.writes, 1);
    expect(tester.widget<Checkbox>(find.byType(Checkbox)).onChanged, isNull);
    fake.pendingWrite!.complete();
    await tester.pumpAndSettle();
    expect(tester.widget<Checkbox>(find.byType(Checkbox)).value, true);
    expect(fake.reads, 2);
    allowed.value = false;
    await tester.pump();
    expect(fake.capabilityCalls, 1);
    expect(tester.widget<Checkbox>(find.byType(Checkbox)).onChanged, isNull);
    await tester.tap(find.text('Enable privacy mode'));
    expect(fake.writes, 1);
  });
}
