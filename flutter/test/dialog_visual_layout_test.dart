import 'dart:async';
import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter/cupertino.dart'
    show CupertinoAlertDialog, CupertinoDialogAction;
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:get/get.dart';
import 'package:settings_ui/settings_ui.dart';
import 'package:uuid/uuid.dart';
import 'package:zzdesk/common.dart';
import 'package:zzdesk/common/widgets/brand_icon.dart';
import 'package:zzdesk/common/widgets/app_design.dart';
import 'package:zzdesk/common/widgets/dialog.dart';
import 'package:zzdesk/common/widgets/custom_password.dart' as password;
import 'package:password_strength/password_strength.dart';
import 'package:zzdesk/common/widgets/setting_widgets.dart';
import 'package:zzdesk/mobile/pages/settings_page.dart';
import 'package:zzdesk/consts.dart';
import 'package:zzdesk/generated_bridge.dart';
import 'package:zzdesk/mobile/widgets/dialog.dart';
import 'package:zzdesk/mobile/widgets/relay_fallback_delay_tile.dart';
import 'package:zzdesk/models/platform_model.dart';

class _Binding extends Fake implements ZzdeskImpl {
  Completer<String>? botVerification;
  @override
  bool mainHasValidBotSync({dynamic hint}) => false;
  @override
  Future<String> mainVerifyBot({required String token, dynamic hint}) =>
      botVerification!.future;
  @override
  bool mainHasValid2FaSync({dynamic hint}) => false;
  @override
  Future<String> mainGenerate2Fa({dynamic hint}) async =>
      'otpauth://totp/LayoutDemo?secret=JBSWY3DPEHPK3PXP';

  @override
  String translate(
          {required String name, required String locale, dynamic hint}) =>
      const {
        'enable-bot-desc':
            'Enter your example bot token to authorize its connection. No value is sent during this fixture.',
        'enable-2fa-title': 'Two-factor authentication',
        'enable-2fa-desc':
            'Scan this example test QR code and enter its verification code.',
        'still_click_uac_tip':
            'Still requires the remote user to click OK on the UAC window of running ZZDesk.',
        'elevation_username_tip': r'Input username or domain\username',
        'verify_zzdesk_password_tip': 'Verify ZZDesk password',
        'whitelist_sep': 'Separated by comma, semicolon, spaces or new line',
        'whitelist_cidr_tip': 'CIDR notation is supported, e.g. 203.0.113.0/24',
      }[name] ??
      name;

  @override
  String mainGetLocalOption({required String key, dynamic hint}) => '';

  @override
  String getLocalFlutterOption({required String k, dynamic hint}) => '';

  @override
  bool isCustomClient({dynamic hint}) => false;

  @override
  Future<String> mainGetOption({required String key, dynamic hint}) async =>
      key == kOptionWhitelist ? '198.51.100.123;2001:db8::/64' : '';

  @override
  bool mainIsOptionFixed({required String key, dynamic hint}) => false;
}

void main() {
  const captureDir = String.fromEnvironment('ZZDESK_DIALOG_CAPTURE_DIR');
  const captureFont = String.fromEnvironment('ZZDESK_DIALOG_CAPTURE_FONT');
  final captureKey = GlobalKey();
  var captureFontLoaded = false;

  // Optional visual QA output from the actual Flutter render tree, never from
  // HTML. No file writes in the ordinary test suite. A supplied local system
  // font avoids Flutter test's Ahem placeholder in review screenshots.
  Future<void> capture(WidgetTester tester, String name) async {
    if (captureDir.isEmpty) return;
    await tester.pumpAndSettle();
    final boundary =
        captureKey.currentContext!.findRenderObject() as RenderRepaintBoundary;
    // Automated flutter_test replaces physical shadows with a thick outline.
    // Restore normal production shadow paint for the capture only, then put
    // the test framework's debug flag back exactly as it was.
    final originalShadowFlag = debugDisableShadows;
    void invalidatePaint(RenderObject node) {
      node.markNeedsPaint();
      node.visitChildren(invalidatePaint);
    }

    try {
      debugDisableShadows = false;
      invalidatePaint(boundary);
      await tester.pump();
      await tester.runAsync(() async {
        final image = await boundary.toImage(pixelRatio: 1);
        final data = await image.toByteData(format: ui.ImageByteFormat.png);
        image.dispose();
        final dir = Directory(captureDir);
        await dir.create(recursive: true);
        await File('${dir.path}/$name.png')
            .writeAsBytes(data!.buffer.asUint8List());
      });
    } finally {
      debugDisableShadows = originalShadowFlag;
      invalidatePaint(boundary);
      await tester.pump();
    }
  }

  final fixtureBinding = _Binding();
  setUpAll(() async {
    isTest = true;
    platformFFI.setBindingForTesting(fixtureBinding);
    await initGlobalFFI();
    if (captureDir.isNotEmpty && captureFont.isNotEmpty) {
      final font = FontLoader('ZZDeskReviewSystemFont');
      font.addFont(File(captureFont).readAsBytes().then(ByteData.sublistView));
      await font.load();
      // Windows widget captures have no Apple system font; use the supplied
      // local review font under the Cupertino aliases for readable fixtures.
      // No production font asset or Apple font copy is involved.
      for (final family in ['CupertinoSystemText', 'CupertinoSystemDisplay']) {
        final system = FontLoader(family);
        system.addFont(
            File(captureFont).readAsBytes().then(ByteData.sublistView));
        await system.load();
      }
      captureFontLoaded = true;
    }
  });

  Future<void> mount(WidgetTester tester, Size size, ThemeMode mode,
      {Widget? body, TargetPlatform? platform, double scale = 1}) async {
    tester.view.physicalSize = size;
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);
    final target = platform ??
        (size.width < 560 ? TargetPlatform.android : TargetPlatform.windows);
    ThemeData reviewTheme(ThemeData theme) {
      final platformTheme = theme.copyWith(
        platform: target,
        visualDensity:
            target == TargetPlatform.android || target == TargetPlatform.iOS
                ? VisualDensity.standard
                : theme.visualDensity,
      );
      return captureFontLoaded
          ? platformTheme.copyWith(
              textTheme:
                  theme.textTheme.apply(fontFamily: 'ZZDeskReviewSystemFont'),
              primaryTextTheme: theme.primaryTextTheme
                  .apply(fontFamily: 'ZZDeskReviewSystemFont'),
            )
          : platformTheme;
    }

    await tester.pumpWidget(MaterialApp(
      navigatorKey: globalKey,
      builder: (context, child) => MediaQuery(
        data: MediaQuery.of(context)
            .copyWith(textScaler: TextScaler.linear(scale)),
        child: RepaintBoundary(key: captureKey, child: child),
      ),
      theme: reviewTheme(MyTheme.lightTheme),
      darkTheme: reviewTheme(MyTheme.darkTheme),
      themeMode: mode,
      home: Scaffold(body: body),
    ));
    await tester.pumpAndSettle();
  }

  void verifySingleLine(WidgetTester tester, Finder field) {
    final widget = tester.widget<TextField>(field);
    expect(widget.minLines, 1);
    expect(widget.maxLines, 1);
    expect(tester.getSize(field).height, inInclusiveRange(44.0, 48.5),
        reason:
            'Single-line editor must stay near its original 44–48dp height.');
  }

  for (final size in [
    const Size(320, 640),
    const Size(390, 844),
    const Size(1024, 768),
    const Size(1280, 900)
  ]) {
    for (final mode in [ThemeMode.light, ThemeMode.dark]) {
      testWidgets('real server settings and destructive dialog $size $mode',
          (tester) async {
        await mount(tester, size, mode);

        // Open the same entry used by the application. Use invented fields
        // and cancel, never invoking the actual server-configuration callback.
        showServerSettingsWithValue(
            ServerConfig(
                idServer: '[2001:db8:1234:5678:9abc:def0:1234:5678]:21116',
                relayServer: 'relay-testing-internal.example.invalid:21117',
                key: 'DemoPublicKeyForLayoutOnly'),
            gFFI.dialogManager,
            null);
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
        final fields = find.byType(TextField);
        expect(fields, findsWidgets);
        for (final field in fields.evaluate()) {
          final editor = find.byWidget(field.widget);
          final rect = tester.getRect(editor);
          verifySingleLine(tester, editor);
          expect(rect.left, greaterThanOrEqualTo(0));
          expect(rect.right, lessThanOrEqualTo(size.width));
          // Wide forms must not regress from the old 500dp content width.
          // A narrow viewport uses nearly all actual content space.
          expect(rect.width,
              greaterThanOrEqualTo(size.width >= 1024 ? 370 : size.width - 70));
        }
        const longIpv4 = '198.51.100.123:21116';
        const longIpv6 = '[2001:db8:1234:5678:9abc:def0:1234:5678]:21116';
        const longHostname = 'relay-testing-internal.example.invalid:21117';
        for (final value in [longIpv4, longHostname, longIpv6]) {
          await tester.enterText(fields.first, value);
          await tester.pump();
          expect(
              tester.widget<TextField>(fields.first).controller!.text, value);
        }
        await capture(tester, 'server-${size.width.toInt()}-${mode.name}');
        await tester.tap(find.text('Cancel'));
        await tester.pumpAndSettle();

        var submitted = false;
        const longTitle =
            'Delete a deliberately long device alias with translated words and '
            'extra confirmation text so its entire content remains readable?';
        deleteConfirmDialog(() async => submitted = true, longTitle);
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
        final title = find.text(longTitle);
        expect(title, findsOneWidget);
        expect(tester.widget<Text>(title).maxLines, isNull);
        expect(tester.getRect(title).right, lessThanOrEqualTo(size.width));
        await capture(tester, 'delete-${size.width.toInt()}-${mode.name}');
        await tester.tap(find.text('Cancel'));
        await tester.pumpAndSettle();
        expect(submitted, isFalse);
        expect(tester.takeException(), isNull);
      });
    }
  }

  for (final size in [
    const Size(320, 640),
    const Size(390, 844),
    const Size(1024, 768),
    const Size(1280, 900)
  ]) {
    testWidgets('IP rules and IPv6 port field keep usable width $size',
        (tester) async {
      final mode = size.width == 390 ? ThemeMode.dark : ThemeMode.light;
      await mount(tester, size, mode);
      changeIpList(kOptionWhitelist);
      await tester.pumpAndSettle();
      final field = find.byType(TextField);
      expect(field, findsOneWidget);
      final width = tester.getSize(field).width;
      expect(width,
          greaterThanOrEqualTo(size.width >= 1024 ? 500 : size.width - 70));
      const rules =
          '198.51.100.123\n2001:db8:1234:5678:9abc:def0::/80\n203.0.113.0/24';
      expect(tester.widget<TextField>(field).maxLines, isNull);
      await tester.enterText(field, rules);
      expect(tester.widget<TextField>(field).controller!.text, rules);
      await tester.pumpAndSettle();
      expect(tester.getSize(field).height, greaterThan(48.0),
          reason: 'Multiline IP rules must remain capable of growing.');
      await capture(tester, 'ip-rules-${size.width.toInt()}-${mode.name}');
      await tester.tap(find.text('Cancel'));
      await tester.pumpAndSettle();
      const ipv6 = '2001:db8:1234:5678:9abc:def0:1234:5678';
      final result = changeDirectAccessPort(ipv6, '31118');
      await tester.pumpAndSettle();
      final port = find.byType(TextField);
      expect(port, findsOneWidget);
      verifySingleLine(tester, port);
      expect(find.text('$ipv6 :'), findsOneWidget);
      expect(tester.getSize(port).width,
          greaterThanOrEqualTo(size.width >= 1024 ? 400 : size.width - 70));
      final originalHeight = tester.getSize(port).height;
      await tester.enterText(port, '65535');
      await tester.pumpAndSettle();
      expect(tester.widget<TextField>(port).controller!.text, '65535');
      expect(tester.getSize(port).height, originalHeight);
      expect(tester.takeException(), isNull);
      await capture(tester, 'ipv6-port-${size.width.toInt()}-${mode.name}');
      await tester.tap(find.text('Cancel'));
      await tester.pumpAndSettle();
      await result;
      expect(tester.takeException(), isNull);

      // Actual short IPv4 prefix path on wide windows and separate address
      // label on narrow Android-density windows.
      final ipv4Result = changeDirectAccessPort('192.0.2.123', '31118');
      await tester.pumpAndSettle();
      verifySingleLine(tester, find.byType(TextField));
      await capture(tester, 'ipv4-port-${size.width.toInt()}-${mode.name}');
      await tester.tap(find.text('Cancel'));
      await tester.pumpAndSettle();
      await ipv4Result;

      // Original auto-disconnect editor, same numeric input contract.
      final timeoutResult = changeAutoDisconnectTimeout('10');
      await tester.pumpAndSettle();
      final timeout = find.byType(TextField);
      verifySingleLine(tester, timeout);
      await tester.enterText(timeout, '120');
      await tester.pumpAndSettle();
      verifySingleLine(tester, timeout);
      await capture(tester, 'auto-timeout-${size.width.toInt()}-${mode.name}');
      await tester.tap(find.text('Cancel'));
      await tester.pumpAndSettle();
      await timeoutResult;
      expect(tester.takeException(), isNull);
    });
  }

  for (final size in [
    const Size(320, 640),
    const Size(390, 844),
    const Size(1024, 768),
    const Size(1280, 900)
  ]) {
    testWidgets('real elevation dialog options remain cancelable $size',
        (tester) async {
      final mode = size.width == 390 ? ThemeMode.dark : ThemeMode.light;
      await mount(tester, size, mode);
      showRequestElevationDialog(const Uuid().v4obj(), gFFI.dialogManager);
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
      final credentials =
          find.text('Transmit the username and password of administrator');
      expect(credentials, findsOneWidget);
      // Compare each first line rather than the middle of the entire wrapped
      // paragraph; this keeps the radio aligned even with lengthy languages.
      final choices = [
        find.text('Ask the remote user for authentication'),
        credentials,
      ];
      for (var index = 0; index < choices.length; index++) {
        final paragraph = tester.renderObject<RenderParagraph>(choices[index]);
        final box = paragraph
            .getBoxesForSelection(
                const TextSelection(baseOffset: 0, extentOffset: 1))
            .first;
        final labelCenter =
            paragraph.localToGlobal(Offset(0, (box.top + box.bottom) / 2)).dy;
        final controlCenter =
            tester.getCenter(find.byType(Radio<String>).at(index)).dy;
        expect((labelCenter - controlCenter).abs(), lessThanOrEqualTo(5));
      }
      await capture(tester, 'elevation-${size.width.toInt()}-${mode.name}');
      await tester.tap(credentials);
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
      expect(find.byType(TextField), findsNWidgets(2));
      for (final field in find.byType(TextField).evaluate()) {
        final editor = find.byWidget(field.widget);
        final rect = tester.getRect(editor);
        verifySingleLine(tester, editor);
        expect(rect.left, greaterThanOrEqualTo(0));
        expect(rect.right, lessThanOrEqualTo(size.width));
      }
      await capture(
          tester, 'elevation-credentials-${size.width.toInt()}-${mode.name}');
      // No credential submit or actual session is ever started.
      await tester.tap(find.text('Cancel'));
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
    });
  }

  testWidgets(
      'password field remains focused and visibility does not alter text',
      (tester) async {
    final controller = TextEditingController();
    addTearDown(controller.dispose);
    await mount(tester, const Size(320, 640), ThemeMode.dark,
        body: Padding(
          padding: const EdgeInsets.all(24),
          child: PasswordWidget(controller: controller),
        ));
    verifySingleLine(tester, find.byType(TextField));
    await tester.enterText(find.byType(TextField), 'demo-value');
    await tester.pump();
    expect(
        tester.widget<TextField>(find.byType(TextField)).obscureText, isTrue);
    final lockIcon = find.byWidgetPredicate(
        (widget) => widget is ZZDeskIcon && widget.glyph == ZZDeskGlyph.lock);
    expect(tester.getSize(lockIcon), const Size(18, 18));
    final icon = find.byWidgetPredicate((widget) =>
        widget is ZZDeskIcon && widget.glyph == ZZDeskGlyph.visibilityOff);
    expect(icon, findsOneWidget);
    await tester.tap(icon);
    await tester.pumpAndSettle();
    expect(
        tester.widget<TextField>(find.byType(TextField)).obscureText, isFalse);
    expect(controller.text, 'demo-value');
    expect(tester.takeException(), isNull);
    await capture(tester, 'password-320-dark');
    await tester.pumpWidget(const SizedBox.shrink());
  });

  for (final platform in [DevicePlatform.android, DevicePlatform.iOS]) {
    testWidgets('relay delay keeps single-line editor height on $platform',
        (tester) async {
      final isAndroid = platform == DevicePlatform.android;
      final size = isAndroid ? const Size(320, 640) : const Size(390, 844);
      final mode = isAndroid ? ThemeMode.light : ThemeMode.dark;
      var writes = 0;
      await mount(tester, size, mode,
          platform: isAndroid ? TargetPlatform.android : TargetPlatform.iOS,
          body: SettingsList(
            platform: platform,
            sections: [
              SettingsSection(tiles: [
                relayFallbackDelayTile(
                  title: 'Relay fallback delay in seconds',
                  applyLabel: 'Apply',
                  cancelLabel: 'Cancel',
                  stored: '',
                  fixed: false,
                  save: (_) async {
                    writes++;
                  },
                ),
              ])
            ],
          ));
      await tester.tap(find.text('Relay fallback delay in seconds'));
      await tester.pumpAndSettle();
      final editor = find.byType(TextField);
      verifySingleLine(tester, editor);
      await tester.enterText(editor, '60');
      await tester.pumpAndSettle();
      verifySingleLine(tester, editor);
      await capture(tester, 'relay-delay-${size.width.toInt()}-${mode.name}');
      await tester.tap(find.text('Cancel'));
      await tester.pumpAndSettle();
      expect(writes, 0);
      expect(tester.takeException(), isNull);
    });
  }

  for (final width in [320.0, 390.0]) {
    for (final scale in [1.0, 1.3, 1.5, 2.0]) {
      testWidgets('system-scale real settings dialogs $width $scale',
          (tester) async {
        final size = Size(width, width == 320 ? 640 : 844);
        final mode = width == 320 ? ThemeMode.dark : ThemeMode.light;
        await mount(tester, size, mode, scale: scale);
        showServerSettingsWithValue(
            ServerConfig(
                idServer: '[2001:db8:1234:5678:9abc:def0::1]:21116',
                relayServer: 'long-relay-name.example.invalid:21117',
                key: 'demo-public-key'),
            gFFI.dialogManager,
            null);
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
        final first = find.byType(TextField).first;
        final initialHeight = tester.getSize(first).height;
        expect(initialHeight, greaterThanOrEqualTo(44));
        if (scale == 1) expect(initialHeight, lessThanOrEqualTo(48.5));
        await tester.enterText(
            first, 'long-server-address.example.invalid:21116');
        tester.view.viewInsets = const FakeViewPadding(bottom: 250);
        addTearDown(tester.view.resetViewInsets);
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
        expect(tester.widget<TextField>(first).controller!.text,
            'long-server-address.example.invalid:21116');
        await capture(tester, 'scaled-server-${width.toInt()}-$scale-keyboard');
        if (scale >= 1.5) {
          // With keyboard and large text the dialog scrolls instead of
          // crushing the fields. The final input remains reachable/editable.
          final last = find.byType(TextField).last;
          await tester.ensureVisible(last);
          await tester.pumpAndSettle();
          await tester.enterText(last, 'demo-edited-key');
          expect(tester.widget<TextField>(last).controller!.text,
              'demo-edited-key');
          expect(tester.takeException(), isNull);
          await capture(tester,
              'scaled-server-${width.toInt()}-$scale-keyboard-scrolled');
        }
        tester.view.resetViewInsets();
        await tester.pumpAndSettle();
        await tester.tap(find.text('Cancel'));
        await tester.pumpAndSettle();
        final portResult = changeDirectAccessPort(
            '2001:db8:1234:5678:9abc:def0:1234:5678', '31118');
        await tester.pumpAndSettle();
        final port = find.byType(TextField);
        expect(tester.getSize(port).height, greaterThanOrEqualTo(44));
        await tester.enterText(port, '65535');
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
        await capture(tester, 'scaled-port-${width.toInt()}-$scale');
        await tester.tap(find.text('Cancel'));
        await tester.pumpAndSettle();
        await portResult;
        var submitted = false;
        const title = '确认删除这条设备记录吗？请先确认远程连接与身份信息是否正确。';
        deleteConfirmDialog(() async => submitted = true, title);
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
        await capture(tester, 'scaled-confirm-${width.toInt()}-$scale');
        await tester.tap(find.text('Cancel'));
        await tester.pumpAndSettle();
        expect(submitted, isFalse);
        expect(tester.takeException(), isNull);
      });
    }
  }

  for (final width in [320.0, 390.0]) {
    for (final scale in [1.5, 2.0]) {
      testWidgets('scaled settings titles not clipped $width $scale',
          (tester) async {
        const title = 'Manage trusted devices';
        await mount(tester, Size(width, 844), ThemeMode.dark,
            scale: scale,
            body: Builder(
                builder: (context) => Scaffold(
                      appBar: brandMobileSettingsAppBar(context, title,
                          actions: [
                            IconButton(
                                onPressed: () {},
                                icon: const Icon(Icons.delete))
                          ]),
                      body: const Text('Body'),
                    )));
        final titleRect = tester.getRect(find.text(title));
        final barRect = tester.getRect(find.byType(AppBar));
        expect(
            tester
                .renderObject<RenderParagraph>(find.text(title))
                .didExceedMaxLines,
            isFalse);
        expect(titleRect.top, greaterThanOrEqualTo(barRect.top));
        expect(titleRect.bottom, lessThanOrEqualTo(barRect.bottom));
        expect(tester.takeException(), isNull);
        await capture(tester, 'scaled-settings-title-${width.toInt()}-$scale');
      });
      testWidgets('scaled quality values remain readable $width $scale',
          (tester) async {
        await mount(tester, Size(width, 844), ThemeMode.dark,
            scale: scale,
            body: CustomAlertDialog(
                content: customImageQualityWidget(
                    initQuality: 2000,
                    initFps: 120,
                    setQuality: null,
                    setFps: null,
                    showFps: true,
                    showMoreQuality: true)));
        expect(tester.takeException(), isNull);
        final quality =
            tester.renderObject<RenderParagraph>(find.text('2000%'));
        final qualityBoxes = quality.getBoxesForSelection(
            const TextSelection(baseOffset: 0, extentOffset: 5));
        expect(qualityBoxes.map((e) => e.top).toSet(), hasLength(1),
            reason: 'Numeric bitrate stays on one line');
        final fps = tester.renderObject<RenderParagraph>(find.text('120'));
        expect(
            fps
                .getBoxesForSelection(
                    const TextSelection(baseOffset: 0, extentOffset: 3))
                .map((e) => e.top)
                .toSet(),
            hasLength(1));
        await capture(tester, 'scaled-quality-${width.toInt()}-$scale');
      });
      testWidgets('scaled trusted devices and relay entry $width $scale',
          (tester) async {
        final devices = <TrustedDevice>[
          TrustedDevice.fromJson({
            'record_id': [1, 2, 3],
            'time': 0,
            'expires_at': DateTime.now().millisecondsSinceEpoch + 86400000 * 10,
            'id': '1234567890123456',
            'name': 'Long example machine label 中文示例设备名',
            'platform': 'Windows'
          })
        ].obs;
        final selected = <Uint8List>[].obs;
        await mount(tester, Size(width, 844), ThemeMode.dark,
            scale: scale,
            platform:
                width == 320 ? TargetPlatform.android : TargetPlatform.iOS,
            body: BrandTrustedDevicesList(
                devices: devices, selectedDevices: selected));
        expect(tester.takeException(), isNull);
        final renew = find.byType(IconButton);
        expect(renew, findsOneWidget);
        expect(tester.getSize(renew).width,
            greaterThanOrEqualTo(width == 320 ? 48 : 44));
        expect(tester.getSize(renew).height,
            greaterThanOrEqualTo(width == 320 ? 48 : 44));
        await tester.tap(find.byType(Checkbox).last);
        await tester.pumpAndSettle();
        expect(selected, hasLength(1));
        await capture(tester, 'scaled-trusted-${width.toInt()}-$scale');
        var writes = 0;
        await mount(tester, Size(width, 844), ThemeMode.dark,
            scale: scale,
            body: SettingsList(sections: [
              BrandMobileSettingsSection(tiles: [
                relayFallbackDelayTile(
                    title: 'Relay fallback delay in seconds',
                    applyLabel: 'Apply',
                    cancelLabel: 'Cancel',
                    stored: '2.5',
                    fixed: false,
                    save: (_) async {
                      writes++;
                    })
              ])
            ]));
        await tester.tap(find.text('Relay fallback delay in seconds'));
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
        final field = find.byType(TextField);
        expect(tester.getSize(field).height, greaterThanOrEqualTo(44));
        await tester.enterText(field, '60');
        await tester.pumpAndSettle();
        await capture(tester, 'scaled-relay-${width.toInt()}-$scale');
        await tester.tap(find.text('Cancel'));
        await tester.pumpAndSettle();
        expect(writes, 0);
        expect(tester.takeException(), isNull);
      });
    }
  }

  testWidgets(
      'native Telegram and 2FA use actual modal entry and loading state',
      (tester) async {
    await mount(tester, const Size(320, 640), ThemeMode.dark, scale: 1.5);
    var complete = 0;
    fixtureBinding.botVerification = Completer<String>();
    changeBot(callback: () => complete++);
    await tester.pumpAndSettle();
    expect(find.byType(TextField), findsOneWidget);
    await tester.enterText(find.byType(TextField), 'layout-only-test-token');
    final previousWidth = tester.getRect(find.byType(CustomAlertDialog)).width;
    await tester.tap(find.text('OK'));
    await tester.pump();
    expect(find.byType(AppLoading), findsOneWidget);
    expect(find.text('OK'), findsNothing);
    expect(tester.getRect(find.byType(CustomAlertDialog)).width, previousWidth);
    fixtureBinding.botVerification!.complete('Example verification error');
    await tester.pumpAndSettle();
    expect(find.byType(AppLoading), findsNothing);
    expect(find.text('Example verification error'), findsOneWidget);
    expect(complete, 0);
    await capture(tester, 'native-bot-error-320-dark');
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    change2fa(callback: () => complete++);
    await tester.pumpAndSettle();
    expect(find.text('Two-factor authentication'), findsOneWidget);
    expect(tester.takeException(), isNull);
    final editing = find.byType(TextField);
    expect(editing, findsOneWidget);
    expect(tester.getSize(editing).height, greaterThanOrEqualTo(44));
    await capture(tester, 'native-2fa-320-dark');
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(complete, 0);
    expect(tester.takeException(), isNull);
  });

  for (final width in [320.0, 390.0, 1280.0]) {
    for (final mode in [ThemeMode.light, ThemeMode.dark]) {
      testWidgets(
          'native password strength segments preserve status $width $mode',
          (tester) async {
        final value = ''.obs;
        await mount(tester, Size(width, 844), mode,
            scale: width == 320 ? 2 : 1,
            body: CustomAlertDialog(
              title: const Text('Password strength'),
              content: SizedBox(
                  width: 260,
                  child: password.PasswordStrengthIndicator(password: value)),
            ));
        final bars = find.byWidgetPredicate((w) =>
            w is Container &&
            w.constraints?.minHeight == 6 &&
            w.decoration is BoxDecoration);
        expect(bars, findsNWidgets(3));
        expect(find.text('Weak'), findsNothing);
        for (final sample in [
          'a',
          'Example-42-abcdef!',
          'a7&Zk92qp!G55#v3Qx'
        ]) {
          value.value = sample;
          await tester.pumpAndSettle();
          final score = estimatePasswordStrength(sample);
          final label = score < .33
              ? 'Weak'
              : score < .67
                  ? 'Medium'
                  : 'Strong';
          expect(find.text(label), findsOneWidget);
          expect(tester.takeException(), isNull);
          final text = tester.widget<Text>(find.text(label));
          final background =
              mode == ThemeMode.dark ? const Color(0xFF232429) : Colors.white;
          double contrast(Color a, Color b) {
            final x = a.computeLuminance(), y = b.computeLuminance();
            return ((x > y ? x : y) + .05) / ((x > y ? y : x) + .05);
          }

          expect(contrast(text.style!.color!, background),
              greaterThanOrEqualTo(4.5));
        }
        await capture(tester, 'native-strength-${width.toInt()}-${mode.name}');
        value.value = '';
        await tester.pumpAndSettle();
        expect(find.text('Strong'), findsNothing);
        expect(tester.takeException(), isNull);
      });
    }
  }

  for (final platform in [
    TargetPlatform.iOS,
    TargetPlatform.android,
    TargetPlatform.windows
  ]) {
    for (final scale in [1.0, 2.0]) {
      testWidgets('local device deletion native confirmation $platform $scale',
          (tester) async {
        final width = platform == TargetPlatform.windows
            ? 1280.0
            : (scale == 2 ? 320.0 : 390.0);
        await mount(tester, Size(width, 844), ThemeMode.dark,
            platform: platform,
            scale: platform == TargetPlatform.windows ? 1 : scale);
        var confirms = 0;
        const title = '确认删除选中的本地设备记录吗？Confirm local device removal.';
        deleteConfirmDialog(() async => confirms++, title);
        await tester.pumpAndSettle();
        final apple = platform == TargetPlatform.iOS;
        expect(find.byType(CupertinoAlertDialog),
            apple ? findsOneWidget : findsNothing);
        expect(find.byType(AlertDialog), apple ? findsNothing : findsOneWidget);
        if (apple) {
          final actions = find.byType(CupertinoDialogAction);
          expect(actions, findsNWidgets(2));
          expect(
              tester
                  .widget<CupertinoDialogAction>(actions.first)
                  .isDefaultAction,
              isTrue);
          expect(
              tester
                  .widget<CupertinoDialogAction>(actions.last)
                  .isDestructiveAction,
              isTrue);
          final cancel = tester.getRect(actions.first);
          final ok = tester.getRect(actions.last);
          expect(cancel.height, greaterThanOrEqualTo(44));
          expect(ok.height, greaterThanOrEqualTo(44));
        }
        // The original overlay is modal: tapping outside cannot delete or dismiss.
        await tester.tapAt(const Offset(2, 2));
        await tester.pumpAndSettle();
        expect(find.text(title), findsOneWidget);
        expect(confirms, 0);
        await capture(
            tester, 'apple-confirm-${platform.name}-${width.toInt()}-$scale');
        await tester.tap(find.text('Cancel'));
        await tester.pumpAndSettle();
        expect(confirms, 0);
        expect(find.text(title), findsNothing);
        deleteConfirmDialog(() async => confirms++, title);
        await tester.pumpAndSettle();
        await tester.tap(find.text('OK'));
        await tester.pumpAndSettle();
        expect(confirms, 1);
        expect(find.text(title), findsNothing);
        expect(tester.takeException(), isNull);
      });
    }
  }

  for (final mode in [ThemeMode.light, ThemeMode.dark]) {
    testWidgets('neutral ordinary dialog headings and text actions $mode',
        (tester) async {
      await mount(tester, const Size(390, 844), mode,
          platform: TargetPlatform.android);
      var cancelled = 0;
      var submitted = 0;
      renameDialog(
          oldName: 'Illustrative local device name',
          onSubmit: (_) => submitted++,
          onCancel: () => cancelled++);
      await tester.pumpAndSettle();
      final icon = find.byWidgetPredicate(
          (w) => w is ZZDeskIcon && w.glyph == ZZDeskGlyph.edit);
      expect(icon, findsOneWidget);
      final glyph = tester.widget<ZZDeskIcon>(icon);
      expect(glyph.color,
          mode == ThemeMode.dark ? AppColors.darkText : AppColors.lightText);
      final actions = find.byType(AppButton);
      expect(actions, findsNWidgets(2));
      for (final item in actions.evaluate()) {
        final action = item.widget as AppButton;
        expect(action.icon, isNull,
            reason: 'Ordinary text labels need no redundant glyphs');
      }
      final field = find.byType(TextField);
      verifySingleLine(tester, field);
      expect(tester.getSize(field).width, greaterThanOrEqualTo(320));
      await capture(tester, 'chatgpt-neutral-rename-${mode.name}');
      await tester.tap(find.text('Cancel'));
      await tester.pumpAndSettle();
      expect(cancelled, 1);
      expect(submitted, 0);
      expect(tester.takeException(), isNull);

      deleteConfirmDialog(
          () async => submitted++, 'Confirm local record removal?');
      await tester.pumpAndSettle();
      final trash = find.byWidgetPredicate(
          (w) => w is ZZDeskIcon && w.glyph == ZZDeskGlyph.trash);
      expect(trash, findsOneWidget);
      expect(tester.widget<ZZDeskIcon>(trash).color,
          mode == ThemeMode.dark ? AppColors.darkError : AppColors.lightError);
      await capture(tester, 'chatgpt-neutral-delete-${mode.name}');
      await tester.tap(find.text('Cancel'));
      await tester.pumpAndSettle();
      expect(submitted, 0);
      expect(tester.takeException(), isNull);
    });
  }

  testWidgets('security confirmation keeps original non-Cupertino shell on iOS',
      (tester) async {
    await mount(tester, const Size(390, 844), ThemeMode.light,
        platform: TargetPlatform.iOS, scale: 1.3);
    var confirms = 0;
    CommonConfirmDialog(gFFI.dialogManager,
        'Confirm security configuration change?', () => confirms++);
    await tester.pumpAndSettle();
    expect(find.byType(CupertinoAlertDialog), findsNothing);
    expect(find.byType(AlertDialog), findsOneWidget);
    await tester.tapAt(const Offset(2, 2));
    await tester.pumpAndSettle();
    expect(find.text('Confirm security configuration change?'), findsOneWidget);
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(confirms, 0);
    expect(tester.takeException(), isNull);
  });

  testWidgets(
      'trusted device table retains readable size and selection on mobile',
      (tester) async {
    final devices = <TrustedDevice>[
      TrustedDevice.fromJson({
        'record_id': [1, 2, 3],
        'time': 0,
        'expires_at': 0,
        'id': '1234567890123456',
        'name': 'A deliberately long test device alias for narrow viewports',
        'platform': 'Windows',
      }),
    ].obs;
    final selected = <Uint8List>[].obs;
    await mount(tester, const Size(320, 640), ThemeMode.light,
        body: CustomAlertDialog(
          title: const Text('Trusted devices'),
          content: trustedDevicesTable(devices, selected),
        ));
    expect(tester.takeException(), isNull);
    final horizontal = find.byWidgetPredicate((widget) =>
        widget is SingleChildScrollView &&
        widget.scrollDirection == Axis.horizontal);
    expect(horizontal, findsOneWidget);
    expect(find.byType(DataTable), findsOneWidget);
    final rows = find.byType(Checkbox);
    expect(rows, findsNWidgets(2));
    await tester.tap(rows.last);
    await tester.pumpAndSettle();
    expect(selected, hasLength(1));
    expect(tester.takeException(), isNull);
    await capture(tester, 'trusted-table-320-light');
  });
}
