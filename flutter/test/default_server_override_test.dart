import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart' show defaultTargetPlatform;
import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:get/get.dart';
import 'package:zzdesk/common.dart';
import 'package:zzdesk/common/widgets/brand_icon.dart';
import 'package:zzdesk/common/widgets/default_server_override.dart';
import 'package:zzdesk/desktop/pages/desktop_setting_page.dart';
import 'package:zzdesk/generated_bridge.dart';
import 'package:zzdesk/mobile/pages/settings_page.dart';
import 'package:zzdesk/models/platform_model.dart';

class _DefaultServerFake extends Fake implements ZzdeskImpl {
  String overrideValue = 'previous.example.test';
  String builtin = '192.0.2.20';
  final reads = <String>[];
  final writes = <String>[];
  bool failNextWrite = false;
  final translations = <String, String>{};

  @override
  bool isDisableSettings({dynamic hint}) => false;
  @override
  String mainGetLocalOption({required String key, dynamic hint}) => '';
  @override
  String getLocalFlutterOption({required String k, dynamic hint}) => '';
  @override
  bool isCustomClient({dynamic hint}) => false;
  @override
  Future<String> mainGetLicense({dynamic hint}) async => 'Synthetic license';
  @override
  Future<String> mainGetVersion({dynamic hint}) async => '0.0.0-test';
  @override
  Future<String> mainGetBuildDate({dynamic hint}) async => '2000-01-01';
  @override
  Future<String> mainGetFingerprint({dynamic hint}) async => 'demo-only';
  @override
  Future<String> mainGetMyId({dynamic hint}) async => '123456789';
  @override
  String translate(
          {required String name, required String locale, dynamic hint}) =>
      translations[name] ?? name;
  @override
  Future<String> mainGetOption({required String key, dynamic hint}) async {
    reads.add(key);
    if (key == defaultServerOverrideOption) return overrideValue;
    if (key == defaultServerBuiltinOption) return builtin;
    throw StateError('Unexpected option read');
  }

  @override
  Future<void> mainSetOption(
      {required String key, required String value, dynamic hint}) async {
    if (key != defaultServerOverrideOption)
      throw StateError('Unexpected write');
    writes.add(value);
    if (value == 'invalid..example.test') {
      throw StateError('Enter a domain or IP address (no port or URL).');
    }
    if (failNextWrite) {
      failNextWrite = false;
      throw StateError('Synthetic backend detail: disk acknowledgement failed');
    }
    overrideValue = value.toLowerCase();
  }
}

void main() {
  const captureDir = String.fromEnvironment('ZZDESK_DIALOG_CAPTURE_DIR');
  const captureFont = String.fromEnvironment('ZZDESK_DIALOG_CAPTURE_FONT');
  var fontLoaded = false;
  setUpAll(() async {
    if (captureDir.isEmpty || captureFont.isEmpty) return;
    final file = File(captureFont);
    if (!file.existsSync()) return;
    final loader = FontLoader('DefaultServerReviewFont')
      ..addFont(file.readAsBytes().then(ByteData.sublistView));
    await loader.load();
    fontLoaded = true;
  });

  final testPlatforms = const TargetPlatformVariant({
    TargetPlatform.windows,
    TargetPlatform.macOS,
    TargetPlatform.linux,
    TargetPlatform.android,
    TargetPlatform.iOS,
  });

  testWidgets(
      'actual About version opens only at twenty and keeps default isolated',
      (tester) async {
    isTest = true;
    final fake = _DefaultServerFake();
    platformFFI.setBindingForTesting(fake);
    await initGlobalFFI();
    final platform = defaultTargetPlatform;
    final mobile =
        platform == TargetPlatform.android || platform == TargetPlatform.iOS;
    // Exercise actual production version tile/section and desktop About page.
    final width = mobile ? 320.0 : 1280.0;
    tester.view.physicalSize = Size(width, mobile ? 780 : 800);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final baseTheme = mobile ? MyTheme.darkTheme : MyTheme.lightTheme;
    final theme = baseTheme.copyWith(
      platform: platform,
      textTheme: fontLoaded
          ? baseTheme.textTheme.apply(fontFamily: 'DefaultServerReviewFont')
          : baseTheme.textTheme,
    );
    final section = BrandMobileSettingsSection(
      title: const Text('About'),
      tiles: [defaultServerVersionTile(version: '0.0.0-test', enabled: true)],
    );
    final captureKey = GlobalKey();
    await tester.pumpWidget(GetMaterialApp(
      theme: theme,
      builder: (_, child) => RepaintBoundary(key: captureKey, child: child!),
      home: Scaffold(
          body: !mobile
              ? const DesktopAboutSettingsView()
              : platform == TargetPlatform.iOS
                  ? MobileIosSettingsList(
                      title: 'Settings', sections: [section])
                  : section),
    ));
    await tester.pumpAndSettle();
    final trigger =
        find.byKey(const ValueKey('default-server-version-trigger'));
    final dialog = find.byType(DefaultServerOverrideDialog);
    final input = find.byKey(const ValueKey('default-server-input'));
    final restore = find.byKey(const ValueKey('default-server-restore'));
    final cancel = find.byKey(const ValueKey('default-server-cancel'));
    final save = find.byKey(const ValueKey('default-server-save'));

    expect(trigger, findsOneWidget);
    expect(find.text('Version: 0.0.0-test'), findsOneWidget);
    if (mobile) {
      expect(
          find.byWidgetPredicate((widget) =>
              widget is ZZDeskIcon && widget.glyph == ZZDeskGlyph.chevronRight),
          findsNothing);
    }
    Future<void> clicks(int count) async {
      for (var i = 0; i < count; i++) {
        await tester.tap(trigger);
        await tester.pump(const Duration(milliseconds: 70));
      }
      await tester.pumpAndSettle();
    }

    Future<void> open() async {
      await clicks(19);
      expect(dialog, findsNothing);
      await clicks(1);
      expect(dialog, findsOneWidget);
      expect(input, findsOneWidget);
      expect(tester.takeException(), isNull);
    }

    Future<void> close(Finder target) async {
      await tester.tap(target);
      await tester.pumpAndSettle();
      expect(dialog, findsNothing);
    }

    expect(fake.reads, isEmpty);
    // Dragging/selecting text must not count as a click.
    final start = tester.getCenter(trigger);
    final gesture = await tester.startGesture(start);
    await gesture.moveBy(const Offset(0, 35));
    await gesture.up();
    await tester.pumpAndSettle();
    // About can remain mounted while another main tab is active.
    await clicks(10);
    expect(dialog, findsNothing);
    await tester.pump(const Duration(seconds: 9));
    await clicks(19);
    expect(dialog, findsNothing);
    // Keep clicking the old version position during the modal's transition.
    await tester.tap(trigger);
    await tester.pump(const Duration(milliseconds: 1));
    for (var i = 0; i < 6; i++) {
      await tester.tapAt(start);
      await tester.pump(const Duration(milliseconds: 12));
    }
    await tester.pumpAndSettle();
    expect(dialog, findsOneWidget);
    expect(input, findsOneWidget);
    await tester.tapAt(const Offset(2, 2));
    await tester.pumpAndSettle();
    expect(dialog, findsOneWidget);
    await tester.binding.handlePopRoute();
    await tester.pumpAndSettle();
    expect(dialog, findsOneWidget, reason: 'System Back cannot dismiss');
    await tester.sendKeyEvent(LogicalKeyboardKey.escape);
    await tester.pumpAndSettle();
    expect(dialog, findsOneWidget, reason: 'Escape cannot dismiss');
    expect(fake.writes, isEmpty);
    expect(
        fake.reads, [defaultServerBuiltinOption, defaultServerOverrideOption]);
    expect(
        tester.widget<TextField>(input).controller!.text, fake.overrideValue);
    expect(find.text('Current default server'), findsOneWidget);
    expect(find.text('Built-in server'), findsOneWidget);
    if (captureDir.isNotEmpty) {
      await tester.runAsync(() async {
        final boundary =
            tester.renderObject<RenderRepaintBoundary>(find.byKey(captureKey));
        final image = await boundary.toImage(pixelRatio: 1);
        final png = await image.toByteData(format: ui.ImageByteFormat.png);
        image.dispose();
        await Directory(captureDir).create(recursive: true);
        await File(
                '$captureDir/default-server-${platform.name}-${width.toInt()}.png')
            .writeAsBytes(png!.buffer.asUint8List());
      });
    }
    await tester.enterText(input, 'unsaved.example.test');
    await close(cancel);
    expect(fake.writes, isEmpty);
    expect(fake.overrideValue, 'previous.example.test');

    await open();
    const addressError = 'Enter a domain or IP address (no port or URL).';
    const saveError = 'Could not save the default server. Please try again.';
    String? fieldError() =>
        tester.widget<TextField>(input).decoration!.errorText;
    for (final invalid in [
      '',
      'https://invalid.example.test',
      'example.test:443'
    ]) {
      await tester.enterText(input, invalid);
      await tester.tap(save);
      await tester.pumpAndSettle();
      expect(dialog, findsOneWidget);
      expect(fieldError(), addressError);
      expect(fake.writes, isEmpty, reason: 'obvious invalid input stays local');
    }
    await tester.enterText(input, 'invalid..example.test');
    await tester.tap(save);
    await tester.pumpAndSettle();
    expect(dialog, findsOneWidget);
    expect(fieldError(), addressError);
    expect(fake.writes.last, 'invalid..example.test');
    expect(fake.overrideValue, 'previous.example.test');

    fake.failNextWrite = true;
    await tester.enterText(input, 'NEW.EXAMPLE.TEST');
    await tester.tap(save);
    await tester.pumpAndSettle();
    expect(dialog, findsOneWidget);
    expect(fieldError(), saveError);
    expect(find.textContaining('Synthetic backend detail'), findsNothing);
    expect(
        tester.widget<TextField>(input).controller!.text, 'NEW.EXAMPLE.TEST');
    expect(fake.overrideValue, 'previous.example.test');
    // Retry the same input directly after a transient backend failure.
    await close(save);
    expect(fake.overrideValue, 'new.example.test');

    await open();
    expect(
        tester.widget<TextField>(input).controller!.text, 'new.example.test');
    await tester.tap(restore);
    await tester.pumpAndSettle();
    expect(tester.widget<TextField>(input).controller!.text, fake.builtin);
    final savedWrites = List<String>.of(fake.writes);
    await close(cancel);
    expect(fake.writes, savedWrites);
    expect(fake.overrideValue, 'new.example.test');

    await open();
    await tester.tap(restore);
    await tester.pumpAndSettle();
    await close(save);
    expect(fake.writes.last, '');
    expect(fake.overrideValue, '');
    await open();
    expect(tester.widget<TextField>(input).controller!.text, fake.builtin);
    await tester.tapAt(const Offset(2, 2));
    await tester.pumpAndSettle();
    expect(dialog, findsOneWidget);
    await close(cancel);
    await clicks(19);
    expect(dialog, findsNothing);
    expect(
        fake.reads.every((key) =>
            key == defaultServerBuiltinOption ||
            key == defaultServerOverrideOption),
        isTrue);
    expect(tester.takeException(), isNull);
    await tester.pumpWidget(const SizedBox.shrink());
    await tester.pumpAndSettle();
  }, variant: testPlatforms);

  testWidgets(
      'missing builtin or unavailable service never invents an editable default',
      (tester) async {
    isTest = true;
    final fake = _DefaultServerFake()
      ..builtin = ''
      ..overrideValue = '!zzdesk-default-service-unavailable';
    platformFFI.setBindingForTesting(fake);
    await initGlobalFFI();
    await tester.pumpWidget(MaterialApp(
        home: Scaffold(
      body: DefaultServerVersionTapTarget(
        enabled: true,
        child: const Text('Version: test'),
      ),
    )));
    for (var i = 0; i < 20; i++) {
      await tester.tap(find.text('Version: test'));
    }
    await tester.pumpAndSettle();
    final dialog = find.byType(DefaultServerOverrideDialog);
    final input = find.byKey(const ValueKey('default-server-input'));
    final save = find.byKey(const ValueKey('default-server-save'));
    final cancel = find.byKey(const ValueKey('default-server-cancel'));
    const versionError =
        'The app and service versions do not match. Close and reopen or reinstall the app, then try again.';
    const serviceError =
        'Could not read the default server from the service. Close and reopen the app, then try again.';
    expect(dialog, findsOneWidget);
    expect(find.text(versionError), findsOneWidget);
    expect(find.text(serviceError), findsNothing,
        reason: 'Missing builtin takes priority');
    expect(input, findsNothing);
    expect(
        tester
            .widget<ElevatedButton>(find.descendant(
                of: save, matching: find.byType(ElevatedButton)))
            .onPressed,
        isNull);
    expect(fake.writes, isEmpty);

    fake.builtin = '192.0.2.20';
    await tester.tap(find.text('Retry'));
    await tester.pumpAndSettle();
    expect(find.text(versionError), findsNothing);
    expect(find.text(serviceError), findsOneWidget);
    expect(input, findsNothing);
    expect(find.text('!zzdesk-default-service-unavailable'), findsNothing);
    expect(
        tester
            .widget<ElevatedButton>(find.descendant(
                of: save, matching: find.byType(ElevatedButton)))
            .onPressed,
        isNull);

    fake.overrideValue = 'recovered.example.test';
    await tester.tap(find.text('Retry'));
    await tester.pumpAndSettle();
    expect(find.text(serviceError), findsNothing);
    expect(tester.widget<TextField>(input).controller!.text,
        'recovered.example.test');
    expect(fake.writes, isEmpty);
    await tester.tap(cancel);
    await tester.pumpAndSettle();
    expect(dialog, findsNothing);
    expect(tester.takeException(), isNull);
  });

  // Old native bridges only recognize the existing Settings key.
  for (final expected in const <List<String>>[
    [
      '设置',
      '默认服务器',
      '当前默认服务器',
      '内置服务器',
      '已配置的自建服务器优先。',
      '请输入域名或 IP 地址（不含端口或 URL）。',
      '默认服务器保存失败，请重试。',
      '应用与服务版本不一致，请关闭后重新打开或重新安装，再重试。',
      '无法从服务读取默认服务器配置，请关闭后重新打开应用，再重试。'
    ],
    [
      '設定',
      '預設伺服器',
      '目前的預設伺服器',
      '內建伺服器',
      '自訂伺服器設定優先。',
      '請輸入網域或 IP 位址（不含連接埠或 URL）。',
      '無法儲存預設伺服器設定，請重試。',
      '應用程式與服務版本不一致，請關閉後重新開啟或重新安裝，再重試。',
      '無法從服務讀取預設伺服器設定，請關閉後重新開啟應用程式，再重試。'
    ],
    [
      'Preferences',
      'Default server',
      'Current default server',
      'Built-in server',
      'Explicit server settings take precedence.',
      'Enter a domain or IP address (no port or URL).',
      'Could not save the default server. Please try again.',
      'The app and service versions do not match. Close and reopen or reinstall the app, then try again.',
      'Could not read the default server from the service. Close and reopen the app, then try again.'
    ],
  ]) {
    testWidgets(
        'old native default-server translations use app language: ${expected[0]}',
        (tester) async {
      final fake = _DefaultServerFake()
        ..builtin = ''
        ..overrideValue = '!zzdesk-default-service-unavailable';
      fake.translations['Settings'] = expected[0];
      platformFFI.setBindingForTesting(fake);
      await initGlobalFFI();
      await tester.pumpWidget(MaterialApp(
        home: Scaffold(body: const DefaultServerOverrideDialog()),
      ));
      await tester.pumpAndSettle();
      final input = find.byKey(const ValueKey('default-server-input'));
      final save = find.byKey(const ValueKey('default-server-save'));
      expect(find.text(expected[1]), findsOneWidget);
      expect(find.text(expected[7]), findsOneWidget);
      expect(input, findsNothing);

      fake.builtin = '192.0.2.20';
      await tester.tap(find.text('Retry'));
      await tester.pumpAndSettle();
      expect(find.text(expected[8]), findsOneWidget);
      expect(input, findsNothing);

      fake.overrideValue = 'previous.example.test';
      await tester.tap(find.text('Retry'));
      await tester.pumpAndSettle();
      expect(find.text(expected[2]), findsOneWidget);
      expect(find.text(expected[3]), findsOneWidget);
      expect(find.text(expected[4]), findsOneWidget);
      expect(find.text(expected[5]), findsOneWidget);

      await tester.enterText(input, '');
      await tester.tap(save);
      await tester.pumpAndSettle();
      expect(
          tester.widget<TextField>(input).decoration!.errorText, expected[5]);

      fake.failNextWrite = true;
      await tester.enterText(input, 'retry.example.test');
      await tester.tap(save);
      await tester.pumpAndSettle();
      expect(
          tester.widget<TextField>(input).decoration!.errorText, expected[6]);

      // A new native translation must always outrank the fallback.
      fake.translations['Default server'] = 'Existing native translation';
      await tester.enterText(input, '');
      await tester.tap(save);
      await tester.pumpAndSettle();
      expect(find.text('Existing native translation'), findsWidgets);
      expect(tester.takeException(), isNull);
      await tester.pumpWidget(const SizedBox.shrink());
      await tester.pumpAndSettle();
    });
  }

  testWidgets('disabled version trigger is inert', (tester) async {
    final fake = _DefaultServerFake();
    platformFFI.setBindingForTesting(fake);
    await tester.pumpWidget(MaterialApp(
        home: Scaffold(
      body: DefaultServerVersionTapTarget(
        enabled: false,
        child: const Text('Version: test'),
      ),
    )));
    for (var i = 0; i < 25; i++) {
      await tester.tap(find.text('Version: test'));
    }
    await tester.pumpAndSettle();
    expect(find.byType(DefaultServerOverrideDialog), findsNothing);
    expect(fake.reads, isEmpty);
    expect(fake.writes, isEmpty);
  });
}
