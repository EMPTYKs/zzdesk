import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:get/get.dart';
import 'package:settings_ui/settings_ui.dart';
import 'package:zzdesk/common.dart';
import 'package:zzdesk/consts.dart';
import 'package:zzdesk/common/widgets/brand_icon.dart';
import 'package:zzdesk/common/widgets/dialog.dart';
import 'package:zzdesk/desktop/pages/desktop_setting_page.dart';
import 'package:zzdesk/generated_bridge.dart';
import 'package:zzdesk/mobile/pages/settings_page.dart';
import 'package:zzdesk/models/platform_model.dart';

class _NetworkFake extends Fake implements ZzdeskImpl {
  final values = <String, String>{};
  @override
  String translate(
          {required String name, required String locale, dynamic hint}) =>
      name;
  @override
  bool mainIsInstalled({dynamic hint}) => false;
  @override
  bool isOutgoingOnly({dynamic hint}) => false;
  @override
  String mainGetBuildinOption({required String key, dynamic hint}) => '';
  @override
  Future<bool> mainIsUsingPublicServer({dynamic hint}) async => false;
  @override
  String mainGetOptionSync({required String key, dynamic hint}) =>
      values[key] ?? '';
  @override
  bool mainIsOptionFixed({required String key, dynamic hint}) => false;
}

class _SwitchStateNetworkFake extends _NetworkFake {
  _SwitchStateNetworkFake() {
    values[kOptionAllowWebSocket] = 'Y';
    values[kOptionAllowInsecureTLSFallback] = '';
    values[kOptionDisableUdp] = 'Y';
  }
  final calls = <String>[];
  @override
  bool isCustomClient({dynamic hint}) => false;
  @override
  bool mainIsOptionFixed({required String key, dynamic hint}) =>
      key == kOptionDisableUdp;
  @override
  Future<void> mainSetOption(
      {required String key, required String value, dynamic hint}) async {
    values[key] = value;
    calls.add(key);
  }
}

void _verifySwitchStateColors(SwitchThemeData theme) {
  final track = theme.trackColor!;
  final thumb = theme.thumbColor!;

  for (final states in [
    <WidgetState>{},
    {WidgetState.selected},
    {WidgetState.disabled},
    {WidgetState.selected, WidgetState.disabled},
  ]) {
    expect(track.resolve(states), isNotNull);
    expect(thumb.resolve(states), isNotNull);
  }
  expect(track.resolve({WidgetState.selected}), isNot(track.resolve({})));
  expect(
    track.resolve({WidgetState.selected, WidgetState.disabled}) !=
            track.resolve({WidgetState.selected}) ||
        thumb.resolve({WidgetState.selected, WidgetState.disabled}) !=
            thumb.resolve({WidgetState.selected}),
    isTrue,
  );
  expect(
    track.resolve({WidgetState.disabled}) != track.resolve({}) ||
        thumb.resolve({WidgetState.disabled}) != thumb.resolve({}),
    isTrue,
  );
}

Future<void> _capture(
    WidgetTester tester, EdgeInsets insets, String name) async {
  final folder = Platform.environment['ZZDESK_SETTINGS_REVIEW_SCREENSHOTS'];
  if (folder == null || folder.isEmpty) return;
  final boundary = tester.renderObject<RenderRepaintBoundary>(
      find.byKey(const ValueKey('settings-fixture-capture')));
  await tester.runAsync(() async {
    final image = await boundary.toImage(pixelRatio: 1);
    try {
      final bytes = await image.toByteData(format: ui.ImageByteFormat.png);
      if (bytes != null) {
        await File('$folder/$name.png')
            .writeAsBytes(bytes.buffer.asUint8List());
      }
    } finally {
      image.dispose();
    }
  });
}

void main() {
  setUpAll(() async {
    // Use actual system font for screenshot legibility if available. No network.
    final font = File(r'C:\Windows\Fonts\segoeui.ttf');
    if (await font.exists()) {
      final data = await font.readAsBytes();
      final loader = FontLoader('SettingsFixtureFont')
        ..addFont(Future.value(ByteData.sublistView(data)));
      await loader.load();
    }
  });

  for (final platform in [TargetPlatform.android, TargetPlatform.iOS]) {
    for (final width in [320.0, 390.0]) {
      for (final dark in [false, true]) {
        testWidgets(
            'actual settings presentation ${platform.name} ${width.toInt()} dark=$dark',
            (tester) async {
          tester.view.physicalSize = Size(width, 844);
          tester.view.devicePixelRatio = 1;
          addTearDown(tester.view.resetPhysicalSize);
          addTearDown(tester.view.resetDevicePixelRatio);
          final sourceTheme = dark ? MyTheme.darkTheme : MyTheme.lightTheme;
          final theme = sourceTheme.copyWith(
              platform: platform,
              visualDensity: VisualDensity.standard,
              textTheme: sourceTheme.textTheme
                  .apply(fontFamily: 'SettingsFixtureFont'));
          bool tcp = true;
          await tester.pumpWidget(MaterialApp(
            theme: theme,
            home: RepaintBoundary(
              key: const ValueKey('settings-fixture-capture'),
              child: Scaffold(
                appBar: AppBar(
                  title: const Text('Settings'),
                  centerTitle: true,
                  backgroundColor: theme.scaffoldBackgroundColor,
                  foregroundColor: theme.colorScheme.onSurface,
                  elevation: 0,
                  titleTextStyle: theme.textTheme.titleLarge
                      ?.copyWith(fontWeight: FontWeight.w600),
                ),
                body: StatefulBuilder(builder: (context, setState) {
                  return SettingsList(
                    contentPadding: const EdgeInsets.fromLTRB(16, 8, 16, 20),
                    lightTheme: const SettingsThemeData(
                        settingsListBackground: Colors.white),
                    darkTheme: SettingsThemeData(
                        settingsListBackground: theme.scaffoldBackgroundColor),
                    sections: [
                      BrandMobileSettingsSection(
                        title: const Text('Settings'),
                        tiles: [
                          SettingsTile(
                              title: const Text('ID/Relay Server'),
                              leading:
                                  const ZZDeskIcon(ZZDeskGlyph.cloud, size: 19),
                              onPressed: (_) {}),
                          SettingsTile(
                              title: const Text('Socks5/Http(s) Proxy'),
                              leading: const ZZDeskIcon(ZZDeskGlyph.network,
                                  size: 19),
                              onPressed: (_) {}),
                          SettingsTile.switchTile(
                              title: const Text('Use WebSocket'),
                              initialValue: false,
                              onToggle: (_) {}),
                          SettingsTile.switchTile(
                              title: const Text('Enable TCP hole punching'),
                              initialValue: tcp,
                              onToggle: (v) => setState(() => tcp = v)),
                          SettingsTile.switchTile(
                              title: const Text('Enable IPv6 P2P connection'),
                              initialValue: true,
                              onToggle: (_) {}),
                          SettingsTile.switchTile(
                              title: const Text('Enable WebRTC P2P connection'),
                              initialValue: true,
                              onToggle: null),
                          SettingsTile(
                              title:
                                  const Text('Relay fallback delay in seconds'),
                              value: const Text('2.5'),
                              onPressed: (_) {}),
                          SettingsTile.navigation(
                              title: const Text('Keyboard shortcuts'),
                              leading: const ZZDeskIcon(ZZDeskGlyph.keyboard),
                              description: const Text('On'),
                              onPressed: (_) {}),
                        ],
                      ),
                      BrandMobileSettingsSection(
                          title: const Text('Display Settings'),
                          tiles: [
                            SettingsTile(
                                title: const Text('Display Settings'),
                                leading: const ZZDeskIcon(ZZDeskGlyph.display),
                                onPressed: (_) {}),
                          ]),
                    ],
                  );
                }),
              ),
            ),
          ));
          await tester.pumpAndSettle();
          expect(tester.takeException(), isNull);
          expect(find.byType(BrandMobileSettingsSection), findsWidgets);
          final before = tester.getRect(find.text('ID/Relay Server'));
          final chevron = find.byWidgetPredicate(
              (w) => w is ZZDeskIcon && w.glyph == ZZDeskGlyph.chevronRight);
          expect(chevron, findsWidgets);
          final a = tester.getRect(chevron.first).center.dy;
          expect((before.center.dy - a).abs(), lessThanOrEqualTo(1.0));
          final valueRow = find
              .ancestor(of: find.text('2.5'), matching: find.byType(InkWell))
              .first;
          final valueChevron = find.descendant(of: valueRow, matching: chevron);
          expect(valueChevron, findsOneWidget);
          expect(
              (tester.getRect(valueChevron).center.dx -
                      tester.getRect(chevron.first).center.dx)
                  .abs(),
              lessThanOrEqualTo(1.0));
          await _capture(tester, EdgeInsets.zero,
              'settings-${platform.name}-${width.toInt()}-${dark ? 'dark' : 'light'}');
        });
      }
    }
  }

  for (final dark in [false, true]) {
    testWidgets(
        'real desktop network settings section dark=$dark with isolated fake FFI',
        (tester) async {
      platformFFI.setBindingForTesting(_NetworkFake());
      tester.view.physicalSize = const Size(1280, 800);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      final sourceTheme = dark ? MyTheme.darkTheme : MyTheme.lightTheme;
      await tester.pumpWidget(MaterialApp(
        theme: sourceTheme.copyWith(
            platform: TargetPlatform.windows,
            textTheme:
                sourceTheme.textTheme.apply(fontFamily: 'SettingsFixtureFont')),
        home: RepaintBoundary(
            key: const ValueKey('settings-fixture-capture'),
            child: const Scaffold(body: DesktopNetworkSettingsView())),
      ));
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
      expect(find.text('ID/Relay Server'), findsOneWidget);
      expect(find.text('Socks5/Http(s) Proxy'), findsOneWidget);
      expect(find.text('Use WebSocket'), findsOneWidget);
      expect(find.text('Disable UDP'), findsOneWidget);
      final rect = tester.getRect(find.text('ID/Relay Server'));
      final chevron = find.byWidgetPredicate(
          (w) => w is ZZDeskIcon && w.glyph == ZZDeskGlyph.chevronRight);
      expect(chevron, findsNWidgets(2));
      expect((rect.center.dy - tester.getRect(chevron.first).center.dy).abs(),
          lessThanOrEqualTo(1.0));
      await _capture(tester, EdgeInsets.zero,
          'settings-desktop-network-${dark ? 'dark' : 'light'}');
    });
  }
  for (final width in [320.0, 390.0]) {
    testWidgets('real mobile trusted list selection, long label, $width',
        (tester) async {
      platformFFI.setBindingForTesting(_NetworkFake());
      tester.view.physicalSize = Size(width, 844);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      final devices = [
        TrustedDevice.fromJson({
          'record_id': [1],
          'time': 0,
          'expires_at': DateTime.now()
              .add(const Duration(days: 30))
              .millisecondsSinceEpoch,
          'id': '123456789',
          'name': 'Long synthetic device username',
          'platform': 'Windows'
        }),
        TrustedDevice.fromJson({
          'record_id': [2],
          'time': 0,
          'expires_at': 0,
          'id': '987654321',
          'name': 'Synthetic Android',
          'platform': 'Android'
        }),
      ].obs;
      final selected = <Uint8List>[].obs;
      final base = width == 320 ? MyTheme.lightTheme : MyTheme.darkTheme;
      await tester.pumpWidget(MaterialApp(
        theme: base.copyWith(
            platform: TargetPlatform.android,
            textTheme: base.textTheme.apply(fontFamily: 'SettingsFixtureFont')),
        home: RepaintBoundary(
            key: const ValueKey('settings-fixture-capture'),
            child: Scaffold(
              appBar: AppBar(
                  title: const Text('Manage trusted devices'),
                  backgroundColor: base.scaffoldBackgroundColor,
                  foregroundColor: base.colorScheme.onSurface),
              body: BrandTrustedDevicesList(
                  devices: devices, selectedDevices: selected),
            )),
      ));
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
      final boxes = find.byType(Checkbox);
      expect(boxes, findsNWidgets(3));
      expect(find.byTooltip('Renew trust'), findsOneWidget);
      await tester.tap(boxes.first);
      await tester.pumpAndSettle();
      expect(selected.length, 2);
      await tester.tap(boxes.at(1));
      await tester.pumpAndSettle();
      expect(selected.length, 1);
      expect(identical(selected.single, devices[1].recordId), isTrue);
      expect(tester.takeException(), isNull);
      await _capture(
          tester, EdgeInsets.zero, 'settings-trusted-${width.toInt()}');
    });
  }
  for (final dark in [false, true]) {
    testWidgets(
        'real desktop Network selected/off/fixed brand switch states dark=$dark',
        (tester) async {
      final fake = _SwitchStateNetworkFake();
      platformFFI.setBindingForTesting(fake);
      tester.view.physicalSize = const Size(1024, 700);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      final base = dark ? MyTheme.darkTheme : MyTheme.lightTheme;
      await tester.pumpWidget(MaterialApp(
          theme: base.copyWith(
              platform: TargetPlatform.windows,
              textTheme:
                  base.textTheme.apply(fontFamily: 'SettingsFixtureFont')),
          home: const RepaintBoundary(
              key: ValueKey('settings-fixture-capture'),
              child: Scaffold(body: DesktopNetworkSettingsView()))));
      await tester.pumpAndSettle();
      final switches = find.byType(Switch);
      expect(switches, findsNWidgets(3));
      _verifySwitchStateColors(SwitchTheme.of(tester.element(switches.first)));
      expect(tester.widget<Switch>(switches.at(0)).value, isTrue);
      expect(tester.widget<Switch>(switches.at(1)).value, isFalse);
      expect(tester.widget<Switch>(switches.at(2)).value, isTrue);
      expect(tester.widget<Switch>(switches.at(2)).onChanged, isNull);
      await _capture(tester, EdgeInsets.zero,
          'settings-switch-network-${dark ? 'dark' : 'light'}');
      await tester.tap(switches.at(0));
      await tester.pumpAndSettle();
      expect(fake.calls, [kOptionAllowWebSocket]);
      expect(tester.widget<Switch>(switches.at(0)).value, isFalse);
      await tester.tap(switches.at(2), warnIfMissed: false);
      await tester.pumpAndSettle();
      expect(fake.calls, [kOptionAllowWebSocket]);
      expect(tester.widget<Switch>(switches.at(2)).value, isTrue);
      expect(tester.takeException(), isNull);
    });
  }

  for (final platform in [TargetPlatform.android, TargetPlatform.iOS]) {
    for (final dark in [false, true]) {
      testWidgets(
          'adaptive settings switch all four states ${platform.name} dark=$dark',
          (tester) async {
        tester.view.physicalSize = const Size(390, 720);
        tester.view.devicePixelRatio = 1;
        addTearDown(tester.view.resetPhysicalSize);
        addTearDown(tester.view.resetDevicePixelRatio);
        final base = dark ? MyTheme.darkTheme : MyTheme.lightTheme;
        final theme = base.copyWith(
            platform: platform,
            textTheme: base.textTheme.apply(fontFamily: 'SettingsFixtureFont'));
        bool on = true, off = false;
        int calls = 0;
        await tester.pumpWidget(MaterialApp(
            theme: theme,
            home: RepaintBoundary(
                key: const ValueKey('settings-fixture-capture'),
                child: Scaffold(
                    body: StatefulBuilder(builder: (context, setState) {
                  return SettingsList(sections: [
                    BrandMobileSettingsSection(
                        title: const Text('Connection settings'),
                        tiles: [
                          SettingsTile.switchTile(
                              title: const Text('Selected'),
                              initialValue: on,
                              onToggle: (value) => setState(() {
                                    on = value;
                                    calls++;
                                  })),
                          SettingsTile.switchTile(
                              title: const Text('Not selected'),
                              initialValue: off,
                              onToggle: (value) => setState(() {
                                    off = value;
                                    calls++;
                                  })),
                          SettingsTile.switchTile(
                              title: const Text('Fixed selected'),
                              initialValue: true,
                              onToggle: null),
                          SettingsTile.switchTile(
                              title: const Text('Fixed unselected'),
                              initialValue: false,
                              onToggle: null),
                        ])
                  ]);
                })))));
        await tester.pumpAndSettle();
        final switches = find.byType(Switch);
        expect(switches, findsNWidgets(4));
        final actualTheme = SwitchTheme.of(tester.element(switches.first));
        _verifySwitchStateColors(actualTheme);
        // The adaptive iOS/macOS widget normally discards SwitchTheme; the
        // actual brand row now forwards identical state styling explicitly.
        for (final current in tester.widgetList<Switch>(switches)) {
          expect(current.trackColor?.resolve({WidgetState.selected}),
              actualTheme.trackColor?.resolve({WidgetState.selected}));
          expect(current.thumbColor?.resolve({WidgetState.selected}),
              actualTheme.thumbColor?.resolve({WidgetState.selected}));
          expect(current.trackColor?.resolve({WidgetState.disabled}),
              actualTheme.trackColor?.resolve({WidgetState.disabled}));
        }
        expect(tester.widget<Switch>(switches.at(2)).onChanged, isNull);
        expect(tester.widget<Switch>(switches.at(3)).onChanged, isNull);
        await _capture(tester, EdgeInsets.zero,
            'settings-switch-${platform.name}-${dark ? 'dark' : 'light'}');
        await tester.tap(switches.at(0));
        await tester.pumpAndSettle();
        await tester.tap(switches.at(1));
        await tester.pumpAndSettle();
        await tester.tap(switches.at(2), warnIfMissed: false);
        await tester.pumpAndSettle();
        await tester.tap(switches.at(3), warnIfMissed: false);
        await tester.pumpAndSettle();
        expect(on, isFalse);
        expect(off, isTrue);
        expect(calls, 2);
        expect(tester.widget<Switch>(switches.at(2)).value, isTrue);
        expect(tester.widget<Switch>(switches.at(3)).value, isFalse);
        expect(tester.takeException(), isNull);
      });
    }
  }
}
