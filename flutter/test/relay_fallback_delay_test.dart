import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:settings_ui/settings_ui.dart';
import 'package:zzdesk/common/relay_fallback_delay.dart';
import 'package:zzdesk/mobile/widgets/relay_fallback_delay_tile.dart';

void main() {
  const title = 'Relay fallback delay in seconds';
  test('same valid seconds and default reset on both platforms', () {
    for (final valid in ['', '0.1', '2.5', '20', '60', '99.9']) {
      expect(isValidRelayFallbackDelay(valid), isTrue, reason: valid);
    }
    for (final invalid in ['0', '0.0', '-2', '2.', '100', '2.55', 'abc']) {
      expect(isValidRelayFallbackDelay(invalid), isFalse, reason: invalid);
    }
  });

  for (final platform in [DevicePlatform.android, DevicePlatform.iOS]) {
    testWidgets('settings tile saves, reloads and resets on $platform',
        (tester) async {
      tester.view.physicalSize = const Size(390, 844);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      var stored = '';
      var writes = 0;
      var fixed = false;
      Future<void> mount() => tester.pumpWidget(MaterialApp(
            home: Scaffold(
              body: StatefulBuilder(
                builder: (context, setState) => SettingsList(
                  platform: platform,
                  sections: [
                    SettingsSection(tiles: [
                      relayFallbackDelayTile(
                        title: title,
                        applyLabel: 'Apply',
                        cancelLabel: 'Cancel',
                        stored: stored,
                        fixed: fixed,
                        save: (value) async {
                          writes++;
                          setState(() => stored = value);
                        },
                      ),
                    ]),
                  ],
                ),
              ),
            ),
          ));
      await mount();
      expect(find.text('2.5'), findsOneWidget);
      await tester.tap(find.text(title));
      await tester.pumpAndSettle();
      await tester.enterText(find.byType(TextField), '20');
      await tester.pumpAndSettle();
      await tester.tap(find.text('Apply'));
      await tester.pumpAndSettle();
      expect(stored, '20');
      expect(find.text('20'), findsOneWidget);
      await mount();
      await tester.tap(find.text(title));
      await tester.pumpAndSettle();
      expect(find.widgetWithText(TextField, '20'), findsOneWidget);
      await tester.enterText(find.byType(TextField), '60');
      await tester.pumpAndSettle();
      await tester.tap(find.text('Apply'));
      await tester.pumpAndSettle();
      expect(stored, '60');
      await tester.tap(find.text(title));
      await tester.pumpAndSettle();
      await tester.enterText(find.byType(TextField), '0');
      await tester.pumpAndSettle();
      expect(
          tester
              .widget<TextButton>(find.widgetWithText(TextButton, 'Apply'))
              .onPressed,
          isNull);
      await tester.tap(find.text('Cancel'));
      await tester.pumpAndSettle();
      expect(stored, '60');
      await tester.tap(find.text(title));
      await tester.pumpAndSettle();
      await tester.enterText(find.byType(TextField), '');
      await tester.pumpAndSettle();
      await tester.tap(find.text('Apply'));
      await tester.pumpAndSettle();
      expect(stored, '');
      expect(writes, 3);
      expect(find.text('2.5'), findsOneWidget);
      fixed = true;
      await mount();
      await tester.tap(find.text(title), warnIfMissed: false);
      await tester.pumpAndSettle();
      expect(find.byType(TextField), findsNothing);
      expect(writes, 3);
    });
  }
}
