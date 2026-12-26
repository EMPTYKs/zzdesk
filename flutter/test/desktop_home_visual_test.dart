import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:get/get.dart';
import 'package:provider/provider.dart';
import 'package:zzdesk/common.dart';
import 'package:zzdesk/consts.dart';
import 'package:zzdesk/desktop/pages/connection_page.dart';
import 'package:zzdesk/desktop/pages/desktop_tab_page.dart';
import 'package:zzdesk/desktop/pages/desktop_setting_page.dart';
import 'package:zzdesk/desktop/widgets/tabbar_widget.dart';
import 'package:zzdesk/models/state_model.dart';
import 'package:zzdesk/common/widgets/peer_card.dart';
import 'package:zzdesk/common/widgets/brand_icon.dart';
import 'package:visibility_detector/visibility_detector.dart';
import 'package:zzdesk/generated_bridge.dart';
import 'package:zzdesk/models/peer_model.dart';
import 'package:zzdesk/models/platform_model.dart';

/// Native service operations are deliberately absent. This exercises the
/// production desktop connection layout using the same fake binding as the
/// existing autocomplete test, with a local-information fixture.
class _LayoutClient extends Fake implements ZzdeskImpl {
  _LayoutClient({this.full = false});
  final bool full;
  @override
  bool isDisableSettings({dynamic hint}) => false;
  @override
  bool isCustomClient({dynamic hint}) => false;
  @override
  bool isDisableInstallation({dynamic hint}) => true;
  @override
  bool mainIsInstalled({dynamic hint}) => false;
  @override
  Future<bool> isPresetPassword({dynamic hint}) async => false;
  @override
  Future<String> mainGetMyId({dynamic hint}) async => '123456789';
  @override
  Future<String> mainGetError({dynamic hint}) async => '';
  @override
  Future<String> mainGetOption({required String key, dynamic hint}) async => '';
  @override
  String mainGetOptionSync({required String key, dynamic hint}) => '';
  @override
  Future<String> mainGetCommon({required String key, dynamic hint}) async =>
      'true';
  @override
  Future<List<String>> mainGetFav({dynamic hint}) async => ['864209731'];
  @override
  Future<void> mainLoadFavPeers({dynamic hint}) async {}
  @override
  Future<bool> mainIsUsingPublicServer({dynamic hint}) async => false;
  @override
  Future<void> queryOnlines({required List<String> ids, dynamic hint}) async {}

  @override
  bool isOutgoingOnly({dynamic hint}) => false;
  @override
  bool isIncomingOnly({dynamic hint}) => false;
  @override
  bool mainIsOptionFixed({required String key, dynamic hint}) => false;
  @override
  String mainGetLocalOption({required String key, dynamic hint}) => '';
  @override
  String mainGetBuildinOption({required String key, dynamic hint}) => '';
  @override
  String getLocalFlutterOption({required String k, dynamic hint}) =>
      k == kOptionPeerTabVisible && !full ? '[false,false,false]' : '';
  @override
  Future<void> setLocalFlutterOption(
      {required String k, required String v, dynamic hint}) async {}
  @override
  String translate(
          {required String name, required String locale, dynamic hint}) =>
      name == 'desk_tip'
          ? 'Your desktop can be accessed with this ID and password.'
          : name;
  @override
  Future<String> mainGetLastRemoteId({dynamic hint}) async => '';
  @override
  Future<void> mainLoadRecentPeers({dynamic hint}) async {}
  @override
  Future<void> mainLoadLanPeers({dynamic hint}) async {}
  @override
  Future<String> mainGetConnectStatus({dynamic hint}) async =>
      '{"status_num":1,"video_conn_count":0}';
}

void main() {
  testWidgets(
      'full desktop production home displays four fictional devices and unique settings',
      (tester) async {
    isTest = true;
    platformFFI.setBindingForTesting(_LayoutClient(full: true));
    await initGlobalFFI();
    const native = MethodChannel('window_manager');
    const uniLinks = MethodChannel('uni_links/events');
    final messenger =
        TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
    messenger.setMockMethodCallHandler(
        native, (call) async => call.method == 'isMaximized' ? false : null);
    addTearDown(() => messenger.setMockMethodCallHandler(native, null));
    messenger.setMockMethodCallHandler(uniLinks, (call) async => null);
    addTearDown(() => messenger.setMockMethodCallHandler(uniLinks, null));
    final interval = VisibilityDetectorController.instance.updateInterval;
    VisibilityDetectorController.instance.updateInterval = Duration.zero;
    addTearDown(
        () => VisibilityDetectorController.instance.updateInterval = interval);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.resetDevicePixelRatio);
    addTearDown(tester.view.resetPhysicalSize);
    stateGlobal.isPortrait.value = false;
    stateGlobal.showTabBar.value = true;
    peerCardUiType.value = PeerUiType.grid;
    peerFavoriteIds.value = {'864209731'};
    Peer sample(String id, String system, String alias) => Peer.fromJson({
          'id': id,
          'platform': system,
          'alias': alias,
          'username': 'demo',
          'hostname': 'workstation'
        })
          ..online = true;
    gFFI.recentPeersModel.peers = [
      sample('864209731', 'Windows', 'Home-PC'),
      sample('512834902', 'Mac OS', 'MacBook'),
      sample('319582640', 'Linux', 'Linux-Workstation'),
      sample('712508349', 'Android', 'Android-Phone'),
    ];
    gFFI.serverModel.serverId.text = '123 456 789';
    gFFI.serverModel.serverPasswd.text = 'demo-only';
    const folder = String.fromEnvironment('ZZDESK_DESKTOP_FULL_REVIEW');
    const fontPath = String.fromEnvironment('ZZDESK_UI_REVIEW_FONT');
    var theme = MyTheme.lightTheme;
    if (folder.isNotEmpty && fontPath.isNotEmpty) {
      final bytes = ByteData.sublistView(File(fontPath).readAsBytesSync());
      for (final family in ['ZZDeskReviewSegoe', 'WorkSans']) {
        final loader = FontLoader(family)..addFont(Future.value(bytes));
        await tester.runAsync(loader.load);
      }
      final symbols = FontLoader('Tabbar')
        ..addFont(rootBundle.load('assets/tabbar.ttf'));
      await tester.runAsync(symbols.load);
      theme = theme.copyWith(
          textTheme: theme.textTheme.apply(fontFamily: 'ZZDeskReviewSegoe'));
    }
    final key = GlobalKey();
    tester.view.physicalSize = const Size(1280, 800);
    await tester.pumpWidget(GetMaterialApp(
        theme: theme,
        home: RepaintBoundary(
            key: key,
            child: ChangeNotifierProvider.value(
                value: gFFI.peerTabModel, child: const DesktopTabPage()))));
    await tester.pumpAndSettle();
    // Windows restores the original icon-only titlebar, not a new wordmark.
    expect(find.text('ZZDesk'), findsNothing);
    final logo = find.byWidgetPredicate((widget) =>
        widget is Image &&
        widget.image is AssetImage &&
        (widget.image as AssetImage).assetName == 'assets/icon.png');
    expect(logo, findsOneWidget);
    expect(find.byTooltip('Settings'), findsNothing);
    expect(find.byKey(const ValueKey('desktop-title-settings')), findsNothing);
    final tabs = Get.find<DesktopTabController>();
    expect(tabs.length, 2);
    expect(tabs.state.value.selected, 0);
    expect(tabs.state.value.tabs.last.key, kTabLabelSettingPage);
    expect(tabs.state.value.tabs.last.closable, isFalse);
    expect(find.byType(DesktopSettingPage, skipOffstage: false), findsNothing);
    expect(find.text(kTabLabelSettingPage), findsOneWidget);
    expect(find.text('Home-PC'), findsOneWidget);
    expect(find.text('MacBook'), findsOneWidget);
    expect(find.text('Ready'), findsOneWidget);
    expect(tester.takeException(), isNull);
    Future<void> capture(String name) async {
      if (folder.isEmpty) return;
      await tester.runAsync(() async {
        final boundary =
            tester.renderObject<RenderRepaintBoundary>(find.byKey(key));
        final image = await boundary.toImage(pixelRatio: 1);
        final png = await image.toByteData(format: ui.ImageByteFormat.png);
        await File('$folder/$name.png').writeAsBytes(png!.buffer.asUint8List());
        image.dispose();
      });
    }

    final field = find.descendant(
        of: find.byType(RawAutocomplete<Peer>),
        matching: find.byType(TextField));
    final more = find.byKey(const ValueKey('desktop-home-more'));
    final connect = find.byKey(const ValueKey('desktop-home-connect'));
    for (final size in [
      const Size(1280, 800),
      const Size(1440, 900),
      const Size(1920, 1080),
      const Size(1024, 640),
      const Size(650, 480),
      const Size(420, 360),
    ]) {
      tester.view.physicalSize = size;
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull, reason: 'Viewport $size');
      final left = tester.getRect(field).left;
      final right = size.width - tester.getRect(more).right;
      final expected = size.width < 640
          ? (size.width / 32).clamp(16.0, 24.0)
          : (size.width / 32).clamp(24.0, 56.0);
      expect(left, closeTo(expected, 1), reason: 'left $size');
      expect(right, closeTo(expected, 1), reason: 'right $size');
      expect(
          tester.getRect(field).right, lessThan(tester.getRect(connect).left));
      expect(
          tester.getRect(connect).right, lessThan(tester.getRect(more).left));
      expect(tester.getSize(connect).height, 48);
      expect(
          find.byKey(const ValueKey('desktop-title-settings')), findsNothing);
      // The Windows min/max/close block is exactly the original f92ebaa
      // native-style 27x27 control region: flush top/right, no trailing inset.
      expect(tester.getRect(logo), const Rect.fromLTWH(5, 5.5, 16, 16),
          reason: 'Original f92ebaa Windows logo geometry at $size');
      final minBounds = tester.getRect(find.byTooltip('Minimize'));
      final maxBounds = tester.getRect(find.byTooltip('Maximize'));
      final closeBounds = tester.getRect(find.byTooltip('Close'));
      for (final bounds in [minBounds, maxBounds, closeBounds]) {
        expect(bounds.size, const Size(27, 27));
        expect(bounds.top, closeTo(0, 0.1));
      }
      expect(closeBounds.right, closeTo(size.width, 0.1));
      expect(minBounds.right, maxBounds.left);
      expect(maxBounds.right, closeBounds.left);
      expect(tester.getRect(find.byType(OnlineStatusWidget)).bottom,
          closeTo(size.height, 1),
          reason: 'status $size');
      debugPrint('Desktop $size: left=$left right=$right '
          'workspace=${size.width - left - right}; '
          'connect=${tester.getSize(connect)}');
      final workspace =
          find.byKey(const ValueKey('desktop-home-workspace-scroll'));
      expect(tester.getRect(connect).bottom,
          lessThanOrEqualTo(tester.getRect(workspace).bottom),
          reason: 'Connection row remains visible in $size');
      await capture('native-single-settings-home-${size.width.toInt()}');
    }
    // The last viewport is 420x360. Reach the details instead of clipping
    // them into a 2px list. Restore the original size and verify the same
    // content remains scrollable without recreating the input.
    final workspace =
        find.byKey(const ValueKey('desktop-home-workspace-scroll'));
    final controller =
        tester.widget<SingleChildScrollView>(workspace).controller!;
    expect(controller.position.maxScrollExtent, greaterThan(100));
    await tester.ensureVisible(find.text('Home-PC'));
    await tester.pumpAndSettle();
    expect(tester.getRect(find.text('Home-PC')).bottom,
        lessThanOrEqualTo(tester.getRect(workspace).bottom));
    expect(controller.offset, greaterThan(0));
    await capture('native-single-settings-home-420-scrolled');
    tester.view.physicalSize = const Size(300, 280);
    await tester.pumpAndSettle();
    final horizontal =
        find.byKey(const ValueKey('desktop-home-workspace-horizontal'));
    final horizontalController =
        tester.widget<SingleChildScrollView>(horizontal).controller!;
    expect(horizontalController.position.maxScrollExtent, 20);
    expect(tester.takeException(), isNull);
    await tester.ensureVisible(connect);
    await tester.pumpAndSettle();
    expect(horizontalController.offset, greaterThan(0));
    expect(tester.getRect(connect).right,
        lessThanOrEqualTo(tester.getRect(horizontal).right));
    await capture('native-single-settings-home-300');
    tester.view.physicalSize = const Size(1280, 800);
    await tester.pumpAndSettle();
    expect(controller.offset, 0);
    expect(horizontalController.offset, 0);
    expect(find.text('Home-PC'), findsOneWidget);
    expect(tester.takeException(), isNull);
    // Only Connect, address input and device card bodies may react to
    // pointer hover on the Windows home. Read actual rendered button pixels;
    // icon-only tooltips remain available outside the measured bounds.
    Future<List<int>> buttonPixels(Rect bounds) async {
      final result = await tester.runAsync(() async {
        final boundary =
            tester.renderObject<RenderRepaintBoundary>(find.byKey(key));
        final image = await boundary.toImage(pixelRatio: 1);
        try {
          final raw =
              (await image.toByteData(format: ui.ImageByteFormat.rawRgba))!;
          final bytes =
              raw.buffer.asUint8List(raw.offsetInBytes, raw.lengthInBytes);
          final pixels = <int>[];
          for (var y = bounds.top.ceil(); y < bounds.bottom.floor(); y++) {
            final start = (y * image.width + bounds.left.ceil()) * 4;
            final end = (y * image.width + bounds.right.floor()) * 4;
            pixels.addAll(bytes.sublist(start, end));
          }
          return pixels;
        } finally {
          image.dispose();
        }
      });
      return result!;
    }

    final actionMouse =
        await tester.createGesture(kind: ui.PointerDeviceKind.mouse);
    const neutral = Offset(500, 45);
    await actionMouse.addPointer(location: neutral);
    await tester.pumpAndSettle();
    for (final finder in [
      find.byTooltip('Copy').first,
      find.byTooltip('Copy').last,
      find.byTooltip('Refresh Password'),
      find.byTooltip('Change Password'),
      more,
    ]) {
      final bounds = tester.getRect(finder);
      final before = await buttonPixels(bounds);
      await actionMouse.moveTo(bounds.center);
      await tester.pump(const Duration(milliseconds: 180));
      expect(await buttonPixels(bounds), orderedEquals(before),
          reason: 'Non-whitelist homepage button must not change on hover');
      await actionMouse.moveTo(neutral);
      await tester.pumpAndSettle();
    }
    await actionMouse.removePointer();
    await tester.pumpAndSettle();

    // The Settings label exists at startup, but its native settings page
    // must remain lazy. First access by a real deep link to Network must
    // preserve the requested subpage rather than replacing it with General.
    DesktopSettingPage.switch2page(SettingsTabKey.network);
    await tester.pumpAndSettle();
    expect(tabs.length, 2);
    expect(tabs.state.value.selected, 1);
    expect(find.byType(DesktopSettingPage), findsOneWidget);
    expect(find.byType(DesktopNetworkSettingsView), findsOneWidget);
    Finder navGlyph(ZZDeskGlyph glyph) => find.byWidgetPredicate(
        (w) => w is ZZDeskIcon && w.glyph == glyph && w.size == 18);
    final homeIcon = navGlyph(ZZDeskGlyph.home);
    final settingsIcon = navGlyph(ZZDeskGlyph.titleSettings);
    Finder tabTarget(Finder icon) =>
        find.ancestor(of: icon, matching: find.byType(InkWell)).first;
    Finder navLabel(Finder icon, String label) =>
        find.descendant(of: tabTarget(icon), matching: find.text(label));
    final inactive = Theme.of(tester.element(homeIcon))
        .colorScheme
        .onSurface
        .withOpacity(0.72);
    expect(tabs.state.value.selected, 1);
    expect(find.byType(DesktopNetworkSettingsView), findsOneWidget);
    expect(tester.widget<ZZDeskIcon>(homeIcon).color, inactive);
    expect(tester.widget<ZZDeskIcon>(settingsIcon).color, MyTheme.brandAction);
    for (final entry in [
      (homeIcon, kTabLabelHomePage),
      (settingsIcon, kTabLabelSettingPage)
    ]) {
      expect(tester.getSize(entry.$1), const Size(18, 18));
      expect(tester.getCenter(entry.$1).dy,
          closeTo(tester.getCenter(navLabel(entry.$1, entry.$2)).dy, 0.5));
    }
    await capture('native-main-nav-settings-selected');
    await tester.tap(navLabel(homeIcon, kTabLabelHomePage));
    await tester.pumpAndSettle();
    expect(tabs.state.value.selected, 0);
    expect(find.text('Home-PC'), findsOneWidget);
    expect(tester.widget<ZZDeskIcon>(homeIcon).color, MyTheme.brandAction);
    expect(tester.widget<ZZDeskIcon>(settingsIcon).color, inactive);
    expect(tester.widget<InkWell>(tabTarget(settingsIcon)).canRequestFocus,
        isTrue);
    await capture('native-main-nav-home-selected');
    // The user wants fully labeled main tabs to stay entirely still under
    // mouse hover. Compare actual rendered titlebar pixels, not just styles.
    Future<List<int>> titlebarPixels() async {
      final result = await tester.runAsync(() async {
        final boundary =
            tester.renderObject<RenderRepaintBoundary>(find.byKey(key));
        final image = await boundary.toImage(pixelRatio: 1);
        try {
          final bytes =
              await image.toByteData(format: ui.ImageByteFormat.rawRgba);
          return bytes!.buffer
              .asUint8List(bytes.offsetInBytes, 28 * image.width * 4)
              .toList();
        } finally {
          image.dispose();
        }
      });
      return result!;
    }

    final mouse = await tester.createGesture(kind: ui.PointerDeviceKind.mouse);
    await mouse.addPointer(location: const Offset(500, 45));
    await tester.pumpAndSettle();
    final beforeHover = await titlebarPixels();
    for (final label in [kTabLabelHomePage, kTabLabelSettingPage]) {
      final labelFinder = find.text(label);
      expect(find.ancestor(of: labelFinder, matching: find.byType(Tooltip)),
          findsNothing);
      await mouse.moveTo(tester.getCenter(labelFinder));
      await tester.pump(const Duration(seconds: 2));
      await tester.pumpAndSettle();
      expect(find.text(label), findsOneWidget,
          reason: 'No redundant tooltip for $label');
      expect(tabs.state.value.selected, 0);
      expect(await titlebarPixels(), orderedEquals(beforeHover),
          reason: 'No hover paint change for $label');
    }
    await mouse.removePointer();
    await tester.pumpAndSettle();
    await capture('native-main-nav-no-hover');
    await tester.tap(navLabel(settingsIcon, kTabLabelSettingPage));
    await tester.pumpAndSettle();
    expect(tabs.state.value.selected, 1);
    expect(tabs.length, 2);
    expect(find.byType(DesktopNetworkSettingsView), findsOneWidget);
    await tester.tap(navLabel(homeIcon, kTabLabelHomePage));
    await tester.pumpAndSettle();
    expect(tabs.state.value.selected, 0);
    await tester.tap(navLabel(settingsIcon, kTabLabelSettingPage));
    await tester.pumpAndSettle();
    expect(tabs.state.value.selected, 1);
    expect(tabs.length, 2);
    expect(find.byType(DesktopNetworkSettingsView), findsOneWidget);
    await tester.pumpWidget(const SizedBox.shrink());
    await tester.pump(const Duration(milliseconds: 550));
    await tester.pumpAndSettle();
  }, variant: TargetPlatformVariant.only(TargetPlatform.windows));

  testWidgets(
      'desktop connection row fits while resizing and retains the caret',
      (tester) async {
    isTest = true;
    platformFFI.setBindingForTesting(_LayoutClient());
    await initGlobalFFI();
    Get.put<RxBool>(false.obs, tag: 'stop-service');
    addTearDown(() => Get.delete<RxBool>(tag: 'stop-service'));
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.resetDevicePixelRatio);
    addTearDown(tester.view.resetPhysicalSize);

    tester.view.physicalSize = const Size(1280, 800);
    // Optional local visual inspection. Normal CI runs never write images.
    const reviewPath = String.fromEnvironment('ZZDESK_DESKTOP_REVIEW_PNG');
    const reviewFont = String.fromEnvironment('ZZDESK_UI_REVIEW_FONT');
    ThemeData theme = MyTheme.lightTheme;
    if (reviewPath.isNotEmpty && reviewFont.isNotEmpty) {
      final file = File(reviewFont);
      if (file.existsSync()) {
        final loader = FontLoader('ZZDeskReviewSegoe')
          ..addFont(Future.value(ByteData.sublistView(file.readAsBytesSync())));
        await tester.runAsync(loader.load);
        theme = theme.copyWith(
          textTheme: theme.textTheme.apply(fontFamily: 'ZZDeskReviewSegoe'),
          primaryTextTheme:
              theme.primaryTextTheme.apply(fontFamily: 'ZZDeskReviewSegoe'),
        );
      }
    }
    const repaintKey = ValueKey('desktop-home-review-boundary');
    await tester.pumpWidget(MaterialApp(
      theme: theme,
      home: RepaintBoundary(
        key: repaintKey,
        child: ChangeNotifierProvider.value(
          value: gFFI.peerTabModel,
          child: const Scaffold(
            body: ConnectionPage(
              localInfo:
                  SizedBox(height: 72, child: Text('Local info fixture')),
            ),
          ),
        ),
      ),
    ));
    await tester.pumpAndSettle();
    if (reviewPath.isNotEmpty) {
      final boundary =
          tester.renderObject<RenderRepaintBoundary>(find.byKey(repaintKey));
      await tester.runAsync(() async {
        final image = await boundary.toImage(pixelRatio: 1);
        try {
          final png = await image.toByteData(format: ui.ImageByteFormat.png);
          if (png != null) {
            await File(reviewPath).writeAsBytes(
              png.buffer.asUint8List(png.offsetInBytes, png.lengthInBytes),
            );
          }
        } finally {
          image.dispose();
        }
      });
    }
    final field = find.descendant(
        of: find.byType(RawAutocomplete<Peer>),
        matching: find.byType(TextField));
    final connect = find.byKey(const ValueKey('desktop-home-connect'));
    final more = find.byKey(const ValueKey('desktop-home-more'));

    expect(field, findsOneWidget);
    expect(connect, findsOneWidget);
    expect(more, findsOneWidget);
    expect(tester.getRect(field).right, lessThan(tester.getRect(connect).left));
    expect(tester.getRect(connect).right, lessThan(tester.getRect(more).left));
    expect(tester.getRect(more).right, lessThan(1280));
    expect(tester.getSize(more).height, 48);

    await tester.showKeyboard(field);
    await tester.enterText(field, 'demo123');
    await tester.pumpAndSettle();
    expect(tester.widget<TextField>(field).focusNode!.hasFocus, isTrue);

    for (final size in [const Size(650, 480), const Size(420, 360)]) {
      tester.view.physicalSize = size;
      final oldErrorHandler = FlutterError.onError;
      FlutterError.onError = (details) {
        debugPrint('Viewport $size: ${details.toString()}');
        oldErrorHandler?.call(details);
      };
      try {
        await tester.pumpAndSettle();
      } finally {
        FlutterError.onError = oldErrorHandler;
      }
      expect(tester.takeException(), isNull, reason: 'Viewport $size');
      expect(
          tester.getRect(field).right, lessThan(tester.getRect(connect).left));
      expect(tester.getRect(more).right, lessThan(size.width));
      expect(tester.widget<TextField>(field).focusNode!.hasFocus, isTrue);
      expect(tester.widget<TextField>(field).controller!.selection,
          const TextSelection.collapsed(offset: 7));
      expect(tester.widget<TextField>(field).controller!.text, 'demo123');
    }
    expect(find.byType(OnlineStatusWidget), findsOneWidget);
    // Open the menu from an edge, not just the 19px artwork.
    await tester.tapAt(tester.getRect(more).topLeft + const Offset(4, 4));
    await tester.pumpAndSettle();
    expect(find.text('Transfer file'), findsOneWidget);
    expect(find.text('Request approval'), findsOneWidget);
    // Dismiss without invoking a real connection or setting change.
    await tester.tapAt(const Offset(2, 2));
    await tester.pumpAndSettle();
    await tester.pumpWidget(const SizedBox.shrink());
    await tester.pumpAndSettle();
  }, variant: TargetPlatformVariant.only(TargetPlatform.windows));
}
