import 'dart:io';
import 'dart:ui' as ui;
import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:settings_ui/settings_ui.dart';
import 'package:zzdesk/mobile/pages/settings_page.dart';
import 'package:zzdesk/common.dart' show MyTheme;

void main() {
  const captureDir = String.fromEnvironment('ZZDESK_DIALOG_CAPTURE_DIR');
  const captureFont = String.fromEnvironment('ZZDESK_DIALOG_CAPTURE_FONT');
  var loaded = false;
  setUpAll(() async {
    if (captureDir.isNotEmpty && captureFont.isNotEmpty) {
      final loader = FontLoader('SettingsScaleFont');
      loader
          .addFont(File(captureFont).readAsBytes().then(ByteData.sublistView));
      await loader.load();
      loaded = true;
    }
  });
  ThemeData fixtureTheme(TargetPlatform platform, {bool dark = false}) {
    final theme = (dark ? MyTheme.darkTheme : MyTheme.lightTheme)
        .copyWith(platform: platform, visualDensity: VisualDensity.standard);
    return loaded
        ? theme.copyWith(
            textTheme: theme.textTheme.apply(fontFamily: 'SettingsScaleFont'))
        : theme;
  }

  Future<void> capture(WidgetTester tester, String name) async {
    if (captureDir.isEmpty) return;
    final boundary = tester.renderObject<RenderRepaintBoundary>(
        find.byKey(const ValueKey('scale-settings-capture')));
    await tester.runAsync(() async {
      final image = await boundary.toImage(pixelRatio: 1);
      final bytes = await image.toByteData(format: ui.ImageByteFormat.png);
      image.dispose();
      final folder = Directory(captureDir);
      await folder.create(recursive: true);
      await File('${folder.path}/$name.png')
          .writeAsBytes(bytes!.buffer.asUint8List());
    });
  }

  for (final platform in [TargetPlatform.android, TargetPlatform.iOS]) {
    for (final width in [320.0, 390.0]) {
      for (final scale in [1.0, 1.3, 1.5, 2.0]) {
        testWidgets(
            'brand settings $platform $width scale=$scale: callbacks, fixed and long text',
            (tester) async {
          tester.view.physicalSize = Size(width, 812);
          tester.view.devicePixelRatio = 1;
          addTearDown(tester.view.resetPhysicalSize);
          addTearDown(tester.view.resetDevicePixelRatio);
          var toggles = 0;
          var pressed = 0;
          var disabledPressed = 0;
          var value = false;
          await tester.pumpWidget(MaterialApp(
            theme: fixtureTheme(platform),
            themeMode: width == 320 ? ThemeMode.dark : ThemeMode.light,
            builder: (context, child) => MediaQuery(
                data: MediaQuery.of(context)
                    .copyWith(textScaler: TextScaler.linear(scale)),
                child: RepaintBoundary(
                    key: const ValueKey('scale-settings-capture'),
                    child: child!)),
            darkTheme: fixtureTheme(platform, dark: true),
            home: Scaffold(body: StatefulBuilder(builder: (context, setState) {
              return SingleChildScrollView(
                padding: const EdgeInsets.all(16),
                child: BrandMobileSettingsSection(
                  title: const Text('Settings'),
                  tiles: [
                    SettingsTile.switchTile(
                      key: const ValueKey('real-toggle'),
                      title: const Text(
                          'Enable a very long translated connection capability'),
                      initialValue: value,
                      onToggle: (v) => setState(() {
                        value = v;
                        toggles++;
                      }),
                    ),
                    SettingsTile.switchTile(
                      key: const ValueKey('fixed-toggle'),
                      title: const Text('Managed and fixed transport option'),
                      initialValue: true,
                      onToggle: null,
                    ),
                    SettingsTile(
                      title: const Text('Relay fallback delay in seconds'),
                      value: const Text('2.5'),
                      onPressed: (context) {
                        pressed++;
                      },
                    ),
                    SettingsTile(
                      title: const Text('语言／选择适合当前使用场景的显示语言'),
                      value: const Text('一种非常长的本地化设置选项'),
                      onPressed: (_) {},
                    ),
                    SettingsTile(
                      title: const Text('Disabled by policy'),
                      enabled: false,
                      onPressed: (context) {
                        disabledPressed++;
                      },
                    ),
                  ],
                ),
              );
            })),
          ));
          await tester.pumpAndSettle();
          expect(tester.takeException(), isNull);
          expect(
              tester.getSize(find.byKey(const ValueKey('real-toggle'))).height,
              greaterThanOrEqualTo(44));
          final activeSwitch = find.descendant(
            of: find.byKey(const ValueKey('real-toggle')),
            matching: find.byType(Switch),
          );
          expect(activeSwitch, findsOneWidget);
          await tester.tap(activeSwitch);
          await tester.pumpAndSettle();
          expect(value, isTrue);
          expect(toggles, 1);
          final fixedSwitch = find.descendant(
            of: find.byKey(const ValueKey('fixed-toggle')),
            matching: find.byType(Switch),
          );
          expect(tester.widget<Switch>(fixedSwitch).onChanged, isNull);
          await tester
              .ensureVisible(find.text('Relay fallback delay in seconds'));
          await tester.tap(find.text('Relay fallback delay in seconds'));
          expect(pressed, 1);
          await tester.ensureVisible(find.text('语言／选择适合当前使用场景的显示语言'));
          await tester.pumpAndSettle();
          await capture(tester,
              'scaled-settings-${platform.name}-${width.toInt()}-$scale');
          await tester.ensureVisible(find.text('Disabled by policy'));
          await tester.tap(find.text('Disabled by policy'),
              warnIfMissed: false);
          expect(disabledPressed, 0);
          expect(tester.takeException(), isNull);
        });
      }
    }
  }
}
