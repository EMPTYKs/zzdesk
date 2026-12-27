import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:get/get.dart';
import 'package:zzdesk/common/widgets/brand_icon.dart';
import 'package:zzdesk/common/widgets/app_design.dart';
import 'package:zzdesk/common.dart';
import 'package:zzdesk/desktop/pages/desktop_setting_page.dart';
import 'package:zzdesk/generated_bridge.dart';
import 'package:zzdesk/models/platform_model.dart';
import 'package:zzdesk/consts.dart';

class _UnlockFake extends Fake implements ZzdeskImpl {
  bool permissionAllowed = false;
  bool settingsDisabled = false;
  @override
  bool isDisableSettings({dynamic hint}) => settingsDisabled;
  @override
  Future<String> mainGetLicense({dynamic hint}) async =>
      'AGPL-3.0 fixture license';
  @override
  Future<String> mainGetVersion({dynamic hint}) async => '1.0.1';
  @override
  Future<String> mainGetBuildDate({dynamic hint}) async => '2026-12-26';
  @override
  Future<String> mainGetFingerprint({dynamic hint}) async =>
      'fixture-no-real-fingerprint';
  @override
  Future<String> mainGetMyId({dynamic hint}) async => '000000000';
  int authCalls = 0;
  @override
  String translate(
          {required String name, required String locale, dynamic hint}) =>
      name;
  @override
  String mainGetUnlockPin({dynamic hint}) => '';
  @override
  Future<bool> mainCheckSuperUserPermission({dynamic hint}) async {
    authCalls++;
    return permissionAllowed;
  }

  @override
  bool mainIsInstalled({dynamic hint}) => true;
  @override
  bool isOutgoingOnly({dynamic hint}) => false;
  @override
  String mainGetBuildinOption({required String key, dynamic hint}) => '';
  @override
  Future<bool> mainIsUsingPublicServer({dynamic hint}) async => false;
  @override
  String mainGetOptionSync({required String key, dynamic hint}) => '';
  @override
  bool mainIsOptionFixed({required String key, dynamic hint}) =>
      key == kOptionAllowWebSocket;
}

Future<void> _capture(WidgetTester tester, String name) async {
  final folder = Platform.environment['ZZDESK_SETTINGS_REVIEW_SCREENSHOTS'];
  if (folder == null || folder.isEmpty) return;
  final boundary = tester.renderObject<RenderRepaintBoundary>(
      find.byKey(const ValueKey('unlock-review-capture')));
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
    final font = File(r'C:\Windows\Fonts\segoeui.ttf');
    if (await font.exists()) {
      final loader = FontLoader('UnlockFixtureFont')
        ..addFont(Future.value(ByteData.sublistView(await font.readAsBytes())));
      await loader.load();
    }
  });

  for (final dark in [false, true]) {
    testWidgets(
        'actual security unlock entry: $dark zero elevation and original authorization',
        (tester) async {
      final fake = _UnlockFake();
      platformFFI.setBindingForTesting(fake);
      tester.view.physicalSize = const Size(960, 320);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      final base = dark ? MyTheme.darkTheme : MyTheme.lightTheme;
      final theme = base.copyWith(
          platform: TargetPlatform.windows,
          textTheme: base.textTheme.apply(fontFamily: 'UnlockFixtureFont'));
      bool locked = true;
      var unlocks = 0;
      await tester.pumpWidget(MaterialApp(
          theme: theme,
          home: RepaintBoundary(
            key: const ValueKey('unlock-review-capture'),
            child: Scaffold(body: StatefulBuilder(builder: (context, setState) {
              return Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    const Padding(
                        padding: EdgeInsets.fromLTRB(24, 20, 24, 4),
                        child: Text('Security',
                            style: TextStyle(
                                fontSize: 21, fontWeight: FontWeight.w600))),
                    SettingsUnlockRow(
                        locked: locked,
                        label: 'Unlock Security Settings',
                        onUnlock: () => setState(() {
                              locked = false;
                              unlocks++;
                            })),
                    const SizedBox(height: 18),
                    IgnorePointer(
                        child: SettingsUnlockButton(
                            label: 'Unavailable settings action',
                            onPressed: null)),
                  ]);
            })),
          )));
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
      final f = find.widgetWithText(OutlinedButton, 'Unlock Security Settings');
      expect(f, findsOneWidget);
      final s = tester.widget<OutlinedButton>(f).style!;
      for (final states in [
        <WidgetState>{},
        {WidgetState.hovered},
        {WidgetState.focused},
        {WidgetState.pressed},
        {WidgetState.disabled},
      ]) {
        expect(s.elevation!.resolve(states), 0);
        expect(s.shadowColor!.resolve(states), Colors.transparent);
        expect(s.overlayColor!.resolve(states), Colors.transparent);
        expect(s.side!.resolve(states)!.width, 1);
      }
      final context = tester.element(f);
      expect(s.backgroundColor!.resolve({}), AppColors.surface(context));
      expect(s.backgroundColor!.resolve({WidgetState.hovered}),
          AppColors.activeTint(context));
      expect(s.foregroundColor!.resolve({WidgetState.hovered}),
          AppColors.navigationInk(context));
      expect(s.side!.resolve({WidgetState.focused})!.color,
          AppColors.accentText(context));
      expect(s.side!.resolve({WidgetState.focused})!.color,
          isNot(s.side!.resolve({})!.color));
      expect(tester.getSize(f).height, greaterThanOrEqualTo(44));
      await _capture(
          tester, 'settings-unlock-security-${dark ? 'dark' : 'light'}');
      final mouse =
          await tester.createGesture(kind: ui.PointerDeviceKind.mouse);
      await mouse.addPointer(location: Offset.zero);
      await mouse.moveTo(tester.getCenter(f));
      await tester.pumpAndSettle();
      await _capture(
          tester, 'settings-unlock-security-${dark ? 'dark' : 'light'}-hover');
      await mouse.removePointer();
      await tester.tap(f);
      await tester.pumpAndSettle();
      expect(fake.authCalls, 1);
      expect(unlocks, 0);
      expect(f, findsOneWidget);
      fake.permissionAllowed = true;
      await tester.tap(f);
      await tester.pumpAndSettle();
      expect(fake.authCalls, 2);
      expect(unlocks, 1);
      expect(f, findsNothing);
      expect(tester.takeException(), isNull);
    });
  }

  testWidgets(
      'actual network route stays locked if authorization denied, fixed switch remains disabled after unlock',
      (tester) async {
    final fake = _UnlockFake();
    platformFFI.setBindingForTesting(fake);
    tester.view.physicalSize = const Size(960, 700);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);
    await tester.pumpWidget(MaterialApp(
        theme: MyTheme.lightTheme,
        home: const Scaffold(body: DesktopNetworkSettingsView())));
    await tester.pumpAndSettle();
    final button =
        find.widgetWithText(OutlinedButton, 'Unlock Network Settings');
    expect(button, findsOneWidget);
    final switches = find.byType(Switch);
    expect(switches, findsWidgets);
    expect(
        tester.widgetList<Switch>(switches).every((w) => w.onChanged == null),
        isTrue);
    await tester.tap(button);
    await tester.pumpAndSettle();
    expect(button, findsOneWidget);
    expect(fake.authCalls, 1);
    fake.permissionAllowed = true;
    await tester.tap(button);
    await tester.pumpAndSettle();
    expect(button, findsNothing);
    expect(fake.authCalls, 2);
    final after = tester.widgetList<Switch>(switches).toList();
    expect(after.any((w) => w.onChanged != null), isTrue);
    expect(after.any((w) => w.onChanged == null), isTrue);
    expect(tester.takeException(), isNull);
  });
  for (final width in [1280.0, 1024.0, 320.0]) {
    testWidgets('actual About once, version retained, $width', (tester) async {
      platformFFI.setBindingForTesting(_UnlockFake());
      tester.view.physicalSize = Size(width, 720);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      final base = MyTheme.lightTheme;
      await tester.pumpWidget(MaterialApp(
        theme: base.copyWith(
            textTheme: base.textTheme.apply(fontFamily: 'UnlockFixtureFont')),
        home: const RepaintBoundary(
            key: ValueKey('unlock-review-capture'),
            child: Scaffold(
                body: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                  Padding(
                      padding: EdgeInsets.fromLTRB(24, 22, 24, 2),
                      child: Text('About',
                          style: TextStyle(
                              fontSize: 21, fontWeight: FontWeight.w600))),
                  Expanded(child: DesktopAboutSettingsView()),
                ]))),
      ));
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
      expect(find.text('About'), findsOneWidget);
      expect(find.text('About ZZDesk'), findsNothing);
      expect(find.text('Slogan_tip'), findsNothing);
      expect(find.text('Version: 1.0.1'), findsOneWidget);
      expect(find.textContaining('AGPL-3.0 fixture license'), findsOneWidget);
      await _capture(tester, 'settings-about-${width.toInt()}');
    });
  }

  for (final width in [1280.0, 1024.0, 320.0]) {
    testWidgets(
        'actual Proxy fields retain desktop width and adapt narrow $width',
        (tester) async {
      platformFFI.setBindingForTesting(_UnlockFake());
      tester.view.physicalSize = Size(width, 720);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      final proxy = TextEditingController(text: 'example.invalid:1080');
      final user = TextEditingController(text: 'fixture');
      final pwd = TextEditingController(text: 'sample');
      addTearDown(proxy.dispose);
      addTearDown(user.dispose);
      addTearDown(pwd.dispose);
      final obscure = true.obs;
      final base = MyTheme.lightTheme;
      await tester.pumpWidget(MaterialApp(
        theme: base.copyWith(
            textTheme: base.textTheme.apply(fontFamily: 'UnlockFixtureFont')),
        home: RepaintBoundary(
            key: const ValueKey('unlock-review-capture'),
            child: Scaffold(
              body: Center(
                  child: ConstrainedBox(
                constraints: BoxConstraints(maxWidth: width - 32),
                child: SettingsProxyFields(
                  proxyController: proxy,
                  userController: user,
                  pwdController: pwd,
                  proxyMessage: '',
                  fixed: false,
                  obscure: obscure,
                  mobile: width < 400,
                  maxPasswordLength: 128,
                  inProgress: false,
                ),
              )),
            )),
      ));
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
      final form = find.byType(SettingsProxyFields);
      if (width >= 1024) {
        expect(tester.getSize(form).width, greaterThanOrEqualTo(500));
      }
      if (width == 320) {
        expect(tester.getSize(form).width, lessThanOrEqualTo(288));
      }
      final fields = find.byType(TextField);
      expect(fields, findsNWidgets(3));
      for (final el in fields.evaluate()) {
        final inputWidth = tester.getSize(find.byWidget(el.widget)).width;
        expect(inputWidth, greaterThanOrEqualTo(width >= 1024 ? 350 : 220));
      }
      // Measure the actual outlined editor, not the counter/helper text below.
      final editorHeights = <double>[];
      final labels = ['Server', 'Username', 'Password'];
      for (var index = 0; index < labels.length; index++) {
        final editable = find.descendant(
            of: fields.at(index), matching: find.byType(EditableText));
        final inputBody = InputDecorator.containerOf(tester.element(editable));
        expect(inputBody, isNotNull);
        final editorHeight = inputBody!.size.height;
        editorHeights.add(editorHeight);
        expect(editorHeight, inInclusiveRange(44.0, 48.5),
            reason: '${labels[index]} editor height should match other inputs');
        if (width >= 1024) {
          final inputCenter =
              inputBody.localToGlobal(Offset.zero).dy + editorHeight / 2;
          expect(
              (tester.getRect(find.text(labels[index])).center.dy - inputCenter)
                  .abs(),
              lessThanOrEqualTo(3.0));
        }
      }
      expect(
          editorHeights.reduce((a, b) => a > b ? a : b) -
              editorHeights.reduce((a, b) => a < b ? a : b),
          lessThanOrEqualTo(3.0));
      expect(tester.widget<TextField>(fields.at(2)).obscureText, isTrue);
      await tester.tap(find.byWidgetPredicate(
          (w) => w is ZZDeskIcon && w.glyph == ZZDeskGlyph.visibilityOff));
      await tester.pumpAndSettle();
      expect(tester.widget<TextField>(fields.at(2)).obscureText, isFalse);
      expect(pwd.text, 'sample');
      expect(tester.takeException(), isNull);
      await _capture(tester, 'settings-proxy-${width.toInt()}');
    });
  }
  for (final width in [419.0, 320.0]) {
    testWidgets(
        'actual Network settings retains usable controls on resize $width',
        (tester) async {
      final fake = _UnlockFake();
      platformFFI.setBindingForTesting(fake);
      tester.view.physicalSize = const Size(960, 720);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      await tester.pumpWidget(MaterialApp(
        theme: MyTheme.lightTheme,
        home: const RepaintBoundary(
          key: ValueKey('unlock-review-capture'),
          child: Scaffold(body: DesktopNetworkSettingsView()),
        ),
      ));
      await tester.pumpAndSettle();
      final switches = find.byType(Switch);
      expect(switches, findsWidgets);
      final wideSizes = switches
          .evaluate()
          .map((element) => tester.getSize(find.byWidget(element.widget)))
          .toList();
      final button =
          find.widgetWithText(OutlinedButton, 'Unlock Network Settings');
      expect(button, findsOneWidget);
      final wideHeight = tester.getSize(button).height;
      // Resize the existing route rather than constructing a different mock UI.
      tester.view.physicalSize = Size(width, 720);
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
      expect(button, findsOneWidget);
      expect(
          tester.getSize(button).height, greaterThanOrEqualTo(wideHeight - 1));
      final narrowSizes = switches
          .evaluate()
          .map((element) => tester.getSize(find.byWidget(element.widget)))
          .toList();
      expect(narrowSizes.length, wideSizes.length);
      for (var i = 0; i < narrowSizes.length; i++) {
        expect(
            narrowSizes[i].width, greaterThanOrEqualTo(wideSizes[i].width - 1));
        expect(narrowSizes[i].height,
            greaterThanOrEqualTo(wideSizes[i].height - 1));
      }
      // All visible native network rows and labels must remain within the viewport.
      for (final el in find.byType(ListTile).evaluate()) {
        final geometry = tester.getRect(find.byWidget(el.widget));
        expect(geometry.left, greaterThanOrEqualTo(0));
        expect(geometry.right, lessThanOrEqualTo(width));
      }
      for (final label in [
        'ID/Relay Server',
        'Socks5/Http(s) Proxy',
        'Use WebSocket',
        'Allow insecure TLS fallback',
        'Disable UDP'
      ]) {
        final f = find.text(label);
        expect(f, findsOneWidget);
        final bounds = tester.getRect(f);
        expect(bounds.width, greaterThan(0));
        expect(bounds.right, lessThanOrEqualTo(width));
      }
      await tester.tap(button);
      await tester.pumpAndSettle();
      expect(fake.authCalls, 1);
      expect(button, findsOneWidget);
      expect(tester.takeException(), isNull);
      await _capture(tester, 'settings-network-narrow-${width.toInt()}');
    });
  }
}
