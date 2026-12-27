import 'package:back_button_interceptor/back_button_interceptor.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:zzdesk/common.dart';
import 'package:zzdesk/common/shared_state.dart';
import 'package:zzdesk/common/widgets/toolbar.dart';
import 'package:zzdesk/consts.dart';
import 'package:zzdesk/generated_bridge.dart';
import 'package:zzdesk/mobile/pages/remote_page.dart';
import 'package:zzdesk/mobile/widgets/dialog.dart';
import 'package:zzdesk/models/platform_model.dart';

class _PrivacyBinding extends Fake implements ZzdeskImpl {
  final List<String> calls = [];
  VoidCallback? response;

  @override
  String translate(
          {required String name, required String locale, dynamic hint}) =>
      name;
  @override
  String getLocalFlutterOption({required String k, dynamic hint}) => '';
  @override
  String mainGetLocalOption({required String key, dynamic hint}) => '';
  @override
  Future<String?> sessionGetViewStyle(
          {required SessionID sessionId, dynamic hint}) async =>
      kRemoteViewStyleOriginal;
  @override
  Future<String?> sessionGetImageQuality(
          {required SessionID sessionId, dynamic hint}) async =>
      kRemoteImageQualityBalanced;
  @override
  Future<String> sessionAlternativeCodecs(
          {required SessionID sessionId, dynamic hint}) async =>
      '{}';
  @override
  Future<String?> sessionGetOption(
          {required SessionID sessionId,
          required String arg,
          dynamic hint}) async =>
      '';
  @override
  bool sessionGetToggleOptionSync(
          {required SessionID sessionId, required String arg, dynamic hint}) =>
      false;
  @override
  bool sessionIsMultiUiSession({required SessionID sessionId, dynamic hint}) =>
      false;
  @override
  bool mainHasFileClipboard({dynamic hint}) => false;
  @override
  bool mainCurrentIsWayland({dynamic hint}) => false;
  @override
  String mainGetDisplays({dynamic hint}) => '[]';
  @override
  String mainGetBuildinOption({required String key, dynamic hint}) => 'Y';
  @override
  Future<void> sessionTogglePrivacyMode(
      {required SessionID sessionId,
      required String implKey,
      required bool on,
      dynamic hint}) async {
    calls.add('$implKey:$on');
    response?.call();
  }

  @override
  Future<void> sessionToggleOption(
      {required SessionID sessionId,
      required String value,
      dynamic hint}) async {
    calls.add(value);
    response?.call();
  }
}

void main() {
  const peerId = 'privacy-fixture-peer';
  const mask = 'privacy_mode_impl_exclude_from_capture';
  const virtual = 'privacy_mode_impl_virtual_display';
  final binding = _PrivacyBinding();
  final oldMobile = isMobile;

  setUpAll(() async {
    isTest = true;
    isMobile = true;
    platformFFI.setBindingForTesting(binding);
    await initGlobalFFI();
    PrivacyModeState.init(peerId);
    ShowRemoteCursorState.init(peerId);
    ShowRemoteCursorLockState.init(peerId);
  });
  tearDownAll(() {
    isMobile = oldMobile;
    PrivacyModeState.delete(peerId);
    ShowRemoteCursorState.delete(peerId);
    ShowRemoteCursorLockState.delete(peerId);
  });

  Future<void> home(WidgetTester tester, TargetPlatform platform,
      {List<dynamic>? implementations,
      String active = '',
      bool allowed = true,
      bool viewOnly = false}) async {
    binding.calls.clear();
    binding.response = null;
    final model = gFFI.ffiModel;
    model.pi
      ..platform = kPeerPlatformWindows
      ..version = '1.0.1'
      ..currentDisplay = 0;
    model.pi.features.privacyMode = true;
    model.pi.platformAdditions.clear();
    if (implementations != null) {
      model.pi.platformAdditions[kPlatformAdditionsSupportedPrivacyModeImpl] =
          implementations;
    }
    model.permissions
      ..clear()
      ..['privacy_mode'] = allowed;
    model.setViewOnly(peerId, viewOnly);
    PrivacyModeState.find(peerId).value = active;
    gFFI.dialogManager.dismissAll();
    await tester.binding.setSurfaceSize(const Size(390, 844));
    addTearDown(() async {
      gFFI.dialogManager.dismissAll();
      await tester.pump();
      await tester.binding.setSurfaceSize(null);
    });
    await tester.pumpWidget(MaterialApp(
      navigatorKey: globalKey,
      theme: ThemeData(platform: platform),
      home: Scaffold(
          body: Builder(
              builder: (context) => Center(
                    child: TextButton(
                      onPressed: () =>
                          showOptions(context, peerId, gFFI.dialogManager),
                      child: const Text('Test remote options'),
                    ),
                  ))),
    ));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Test remote options'));
    await tester.pumpAndSettle();
  }

  Finder choice(String label) => find.widgetWithText(CheckboxListTile, label);
  Future<void> visible(WidgetTester tester, Finder finder) async {
    await tester.ensureVisible(finder);
    await tester.pumpAndSettle();
  }

  void immediateResponse(String title) {
    binding.response = () {
      gFFI.dialogManager.show(
          (setState, close, context) => CustomAlertDialog(
                title: Text(title),
                content: const Text("Simulated remote response"),
                actions: [
                  TextButton(
                      onPressed: close, child: const Text('Confirm response'))
                ],
              ),
          backDismiss: true);
    };
  }

  for (final platform in [TargetPlatform.android, TargetPlatform.iOS]) {
    testWidgets('multiple real submenu $platform active mode can be disabled',
        (tester) async {
      await home(tester, platform, active: mask, implementations: [
        [mask, 'Mask mode'],
        [virtual, 'Virtual mode']
      ]);
      final entry = find.widgetWithText(ListTile, 'Privacy mode');
      await visible(tester, entry);
      await tester.tap(entry);
      await tester.pumpAndSettle();
      final item = choice('Mask mode');
      expect(tester.widget<CheckboxListTile>(item).value, isTrue);
      await tester.tap(item);
      await tester.pumpAndSettle();
      expect(binding.calls, ['$mask:false']);
      expect(find.byType(CustomAlertDialog), findsNothing);
      expect(find.text('Test remote options'), findsOneWidget);
    });

    testWidgets(
        'actual showOptions $platform permission absent hides privacy mode',
        (tester) async {
      await home(tester, platform, allowed: false, implementations: [
        [mask, 'Mask mode'],
        [virtual, 'Virtual mode']
      ]);
      expect(find.text('Privacy mode'), findsNothing);
      expect(binding.calls, isEmpty);
      await tester.tapAt(const Offset(2, 2));
      await tester.pumpAndSettle();
      expect(find.byType(CustomAlertDialog), findsNothing);
      expect(find.text('Test remote options'), findsOneWidget);
    });
    testWidgets(
        'single actual showOptions $platform enable and immediate overlay',
        (tester) async {
      await home(tester, platform, implementations: [
        [mask, 'Mask mode']
      ]);
      final item = choice('Privacy mode');
      expect(item, findsOneWidget);
      await visible(tester, item);
      immediateResponse('Immediate remote response');
      final callback = tester.widget<CheckboxListTile>(item).onChanged!;
      // Null and a rapid duplicate callback must not dispatch or dismiss twice.
      callback(null);
      await tester.pump();
      expect(item, findsOneWidget);
      expect(binding.calls, isEmpty);
      callback(true);
      callback(true);
      await tester.pumpAndSettle();
      expect(binding.calls, ['$mask:true']);
      expect(item, findsNothing);
      expect(find.text('Immediate remote response'), findsOneWidget);
      expect(find.byType(CustomAlertDialog), findsOneWidget);
      await tester.tap(find.text('Confirm response'));
      await tester.pumpAndSettle();
      expect(find.text('Test remote options'), findsOneWidget);
      expect(find.byType(CustomAlertDialog), findsNothing);
    });

    testWidgets(
        'single actual showOptions $platform disable and disabled permission',
        (tester) async {
      await home(tester, platform,
          active: mask,
          implementations: [
            [mask, 'Mask mode']
          ],
          allowed: false);
      final item = choice('Privacy mode');
      expect(tester.widget<CheckboxListTile>(item).value, isTrue);
      await visible(tester, item);
      await tester.tap(item);
      await tester.pumpAndSettle();
      expect(binding.calls, ['$mask:false']);
      expect(item, findsNothing);
      expect(find.text('Test remote options'), findsOneWidget);
    });

    testWidgets(
        'multiple real showOptions $platform opens one submenu, cross-option tap dispatches once',
        (tester) async {
      await home(tester, platform, implementations: [
        [mask, 'Mask mode'],
        [virtual, 'Virtual mode']
      ]);
      final entry = find.widgetWithText(ListTile, 'Privacy mode');
      expect(entry, findsOneWidget);
      await visible(tester, entry);
      final open = tester.widget<ListTile>(entry).onTap!;
      open();
      open();
      await tester.pumpAndSettle();
      expect(find.byType(CustomAlertDialog), findsOneWidget);
      expect(choice('Mask mode'), findsOneWidget);
      expect(choice('Virtual mode'), findsOneWidget);
      expect(find.text('Show quality monitor'), findsNothing);
      expect(binding.calls, isEmpty);
      final one =
          tester.widget<CheckboxListTile>(choice('Mask mode')).onChanged!;
      final two =
          tester.widget<CheckboxListTile>(choice('Virtual mode')).onChanged!;
      immediateResponse('Instant error');
      one(null);
      expect(binding.calls, isEmpty);
      one(true);
      two(true);
      await tester.pumpAndSettle();
      expect(binding.calls, ['$mask:true']);
      expect(choice('Mask mode'), findsNothing);
      expect(choice('Virtual mode'), findsNothing);
      expect(find.text('Instant error'), findsOneWidget);
      expect(find.byType(CustomAlertDialog), findsOneWidget);
    });

    testWidgets(
        'multiple actual submenu $platform cancellation closes only chooser without mutation',
        (tester) async {
      await home(tester, platform, implementations: [
        [mask, 'Mask mode'],
        [virtual, 'Virtual mode']
      ]);
      final entry = find.widgetWithText(ListTile, 'Privacy mode');
      await visible(tester, entry);
      await tester.tap(entry);
      await tester.pumpAndSettle();
      expect(choice('Mask mode'), findsOneWidget);
      await tester.tapAt(const Offset(2, 2));
      await tester.pumpAndSettle();
      expect(binding.calls, isEmpty);
      expect(find.byType(CustomAlertDialog), findsNothing);
      expect(find.text('Test remote options'), findsOneWidget);
    });

    testWidgets(
        'actual submenu $platform view-only rows disabled and null no-op',
        (tester) async {
      await home(tester, platform,
          active: virtual,
          viewOnly: true,
          implementations: [
            [mask, 'Mask mode'],
            [virtual, 'Virtual mode']
          ]);
      final entry = find.widgetWithText(ListTile, 'Privacy mode');
      await visible(tester, entry);
      await tester.tap(entry);
      await tester.pumpAndSettle();
      for (final label in ['Mask mode', 'Virtual mode']) {
        final item = choice(label);
        expect(tester.widget<CheckboxListTile>(item).onChanged, isNull);
        await tester.tap(item);
        await tester.pumpAndSettle();
      }
      expect(binding.calls, isEmpty);
      expect(find.byType(CustomAlertDialog), findsOneWidget);
      await BackButtonInterceptor.popRoute();
      await tester.pumpAndSettle();
      expect(binding.calls, isEmpty);
      expect(find.byType(CustomAlertDialog), findsNothing);
      expect(find.text('Test remote options'), findsOneWidget);
    });
  }
}
