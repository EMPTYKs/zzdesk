import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart' hide isMacOS;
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
import 'package:zzdesk/common/widgets/app_design.dart';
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
  // This fixture represents a Mac with the existing permissions granted.
  @override
  bool mainIsCanScreenRecording({required bool prompt, dynamic hint}) => true;
  @override
  bool mainIsProcessTrusted({required bool prompt, dynamic hint}) => true;
  @override
  bool mainIsCanInputMonitoring({required bool prompt, dynamic hint}) => true;
  @override
  int getDoubleClickTime({dynamic hint}) => 500;
  @override
  bool mainAudioSupportLoopback({dynamic hint}) => false;
  @override
  Future<String> mainHandleWaylandScreencastRestoreToken(
          {required String key, required String value, dynamic hint}) async =>
      '';
  @override
  String mainGetCommonSync({required String key, dynamic hint}) => '';

  @override
  bool mainGetUseTextureRender({dynamic hint}) => true;
  @override
  String mainVideoSaveDirectory({required bool root, dynamic hint}) =>
      'C:/demo';
  @override
  Future<bool> mainSupportRemoveWallpaper({dynamic hint}) async => false;
  @override
  Future<List<String>> mainGetSoundInputs({dynamic hint}) async => [];

  @override
  bool mainHasHwcodec({dynamic hint}) => false;
  @override
  bool mainHasVram({dynamic hint}) => false;
  @override
  Future<String> mainGetLangs({dynamic hint}) async => '[["en","English"]]';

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
  Future<String> mainGetLicense({dynamic hint}) async => 'Synthetic license';
  @override
  Future<String> mainGetVersion({dynamic hint}) async => '0.0.0-test';
  @override
  Future<String> mainGetBuildDate({dynamic hint}) async => '2000-01-01';
  @override
  Future<String> mainGetFingerprint({dynamic hint}) async => 'demo-only';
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
  testWidgets('macOS workspace caption drag and click boundaries',
      (tester) async {
    isTest = true;
    platformFFI.setBindingForTesting(_LayoutClient(full: true));
    await initGlobalFFI();
    const native = MethodChannel('window_manager');
    const uniLinks = MethodChannel('uni_links/events');
    final messenger =
        TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
    final calls = <MethodCall>[];
    var maximized = false;
    messenger.setMockMethodCallHandler(native, (call) async {
      calls.add(call);
      if (call.method == 'isMaximized') return maximized;
      if (call.method == 'isFullScreen') return false;
      if (call.method == 'maximize') maximized = true;
      if (call.method == 'unmaximize') maximized = false;
      return null;
    });
    messenger.setMockMethodCallHandler(uniLinks, (call) async => null);
    addTearDown(() => messenger.setMockMethodCallHandler(native, null));
    addTearDown(() => messenger.setMockMethodCallHandler(uniLinks, null));
    final interval = VisibilityDetectorController.instance.updateInterval;
    VisibilityDetectorController.instance.updateInterval = Duration.zero;
    addTearDown(
        () => VisibilityDetectorController.instance.updateInterval = interval);
    tester.view.devicePixelRatio = 1;
    tester.view.physicalSize = const Size(1280, 800);
    addTearDown(tester.view.resetDevicePixelRatio);
    addTearDown(tester.view.resetPhysicalSize);
    stateGlobal.isPortrait.value = false;
    stateGlobal.showTabBar.value = true;
    stateGlobal.isMaximized.value = false;
    peerCardUiType.value = PeerUiType.grid;
    gFFI.recentPeersModel.peers = [
      Peer.fromJson({
        'id': '864209731',
        'platform': 'Windows',
        'alias': 'Home-PC',
        'username': 'demo',
        'hostname': 'workstation',
      })
        ..online = true,
    ];
    gFFI.serverModel.serverId.text = '123 456 789';
    gFFI.serverModel.serverPasswd.text = 'demo-only';
    await tester.pumpWidget(GetMaterialApp(
        theme: MyTheme.lightTheme,
        home: ChangeNotifierProvider.value(
            value: gFFI.peerTabModel, child: const DesktopTabPage())));
    await tester.pumpAndSettle();

    Future<void> mouseDrag(Offset start) async {
      final mouse =
          await tester.createGesture(kind: ui.PointerDeviceKind.mouse);
      await mouse.addPointer(location: start);
      await mouse.down(start);
      await mouse.moveBy(const Offset(-34, 24));
      await tester.pump();
      await mouse.up();
      await mouse.removePointer();
      await tester.pumpAndSettle();
    }

    int methodCount(String method) =>
        calls.where((call) => call.method == method).length;
    final logo = find.byWidgetPredicate((widget) =>
        widget is Image &&
        widget.image is AssetImage &&
        (widget.image as AssetImage).assetName == 'assets/icon.png');
    expect(logo, findsOneWidget);
    expect(tester.getRect(logo).left, 108);
    expect(tester.getSize(logo), const Size(38, 38));
    // macOS keeps its AppKit controls; never generate Flutter lookalikes.
    expect(find.byTooltip('Minimize'), findsNothing);
    expect(find.byTooltip('Maximize'), findsNothing);

    for (final size in [
      const Size(1280, 800),
      const Size(650, 480),
      const Size(420, 360),
    ]) {
      tester.view.physicalSize = size;
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull, reason: 'Viewport $size');
      // The actual main title bar is 68dp including its divider. Test
      // top, middle and lower blank space and the far-right whitespace.
      for (final point in [
        Offset(size.width / 2, 4),
        Offset(size.width / 2, 33),
        Offset(size.width - 4, 64),
        tester.getCenter(logo),
      ]) {
        calls.clear();
        await mouseDrag(point);
        expect(methodCount('startDragging'), 1,
            reason: 'Caption $point at $size');
        expect(
            calls.where((call) =>
                call.method == 'setMovable' &&
                (call.arguments as Map)['isMovable'] == false),
            isNotEmpty);
      }
      // The original reserved native-button area is not a Flutter drag
      // target, even when a native event falls through to the Flutter view.
      calls.clear();
      await mouseDrag(const Offset(36, 16));
      expect(methodCount('startDragging'), 0);
    }

    tester.view.physicalSize = const Size(1280, 800);
    await tester.pumpAndSettle();
    calls.clear();
    await tester.tapAt(const Offset(640, 4));
    await tester.pumpAndSettle();
    expect(methodCount('maximize'), 0);
    await tester.runAsync(
        () => Future<void>.delayed(const Duration(milliseconds: 550)));
    calls.clear();
    await tester.tapAt(const Offset(640, 4));
    await tester.tapAt(const Offset(640, 4));
    await tester.pumpAndSettle();
    expect(methodCount('maximize'), 1);
    expect(maximized, isTrue);
    await tester.runAsync(
        () => Future<void>.delayed(const Duration(milliseconds: 550)));
    calls.clear();
    await tester.tapAt(const Offset(640, 64));
    await tester.tapAt(const Offset(640, 64));
    await tester.pumpAndSettle();
    expect(methodCount('unmaximize'), 1);
    expect(maximized, isFalse);

    // Actual workspace controls remain outside the caption, including the
    // sidebar, address field and actions. Exercise normal navigation.
    final home = find.byKey(const ValueKey('workspace-nav-Home'));
    final settings = find.byKey(const ValueKey('workspace-nav-Settings'));
    final field = find.descendant(
        of: find.byType(RawAutocomplete<Peer>),
        matching: find.byType(TextField));
    calls.clear();
    await mouseDrag(tester.getCenter(home));
    await mouseDrag(tester.getCenter(field));
    expect(methodCount('startDragging'), 0);
    await tester.tap(field);
    await tester.enterText(field, 'demo123');
    await tester.pumpAndSettle();
    expect(tester.widget<TextField>(field).controller!.text, 'demo123');
    await tester.tap(settings);
    await tester.pumpAndSettle();
    expect(find.byType(DesktopSettingPage), findsOneWidget);
    await tester.tap(home);
    await tester.pumpAndSettle();
    final more = find.byKey(const ValueKey('desktop-home-more'));
    await tester.tap(more);
    await tester.pumpAndSettle();
    expect(find.text('Transfer file'), findsOneWidget);
    await tester.tapAt(const Offset(36, 16));
    await tester.pumpAndSettle();
    expect(methodCount('startDragging'), 0);
    expect(tester.takeException(), isNull);
    await tester.pumpWidget(const SizedBox.shrink());
    // The peers view has a deferred online refresh after navigation.
    await tester.pump(const Duration(milliseconds: 350));
    await tester.pumpAndSettle();
  }, variant: TargetPlatformVariant.only(TargetPlatform.macOS), skip: !isMacOS);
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
    final nativeCalls = <String>[];
    var maximized = false;
    messenger.setMockMethodCallHandler(native, (call) async {
      nativeCalls.add(call.method);
      if (call.method == 'isMaximized') return maximized;
      if (call.method == 'isFullScreen') return false;
      if (call.method == 'maximize') maximized = true;
      if (call.method == 'unmaximize') maximized = false;
      return null;
    });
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
    var darkTheme = MyTheme.darkTheme;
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
      darkTheme = darkTheme.copyWith(
          textTheme:
              darkTheme.textTheme.apply(fontFamily: 'ZZDeskReviewSegoe'));
    }
    final key = GlobalKey();
    tester.view.physicalSize = const Size(1280, 800);
    final themeMode = ValueNotifier(ThemeMode.light);
    addTearDown(themeMode.dispose);
    await tester.pumpWidget(ValueListenableBuilder<ThemeMode>(
        valueListenable: themeMode,
        builder: (_, mode, __) => GetMaterialApp(
            theme: theme,
            darkTheme: darkTheme,
            themeMode: mode,
            home: RepaintBoundary(
                key: key,
                child: ChangeNotifierProvider.value(
                    value: gFFI.peerTabModel,
                    child: const DesktopTabPage())))));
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
    // The real native caption drag must start from the empty area after the
    // logo, not only over a painted child. This probes the actual method-channel
    // handoff used by the Windows plugin, without moving a user's window.
    Future<void> mouseDrag(Offset start, Offset delta) async {
      final mouse =
          await tester.createGesture(kind: ui.PointerDeviceKind.mouse);
      await mouse.addPointer(location: start);
      await mouse.down(start);
      await mouse.moveBy(delta);
      await tester.pump();
      await mouse.up();
      await mouse.removePointer();
    }

    nativeCalls.clear();
    await mouseDrag(const Offset(640, 13), const Offset(70, 24));
    await tester.pumpAndSettle();
    expect(nativeCalls.where((m) => m == 'startDragging').length, 1);
    // The old caption double-click toggles maximize/restore using the same
    // platform channel, including the newly hit-testable empty region.
    nativeCalls.clear();
    await tester.tapAt(const Offset(640, 13));
    await tester.tapAt(const Offset(640, 13));
    await tester.pumpAndSettle();
    expect(nativeCalls.where((m) => m == 'maximize').length, 1);
    expect(maximized, isTrue);
    // The production double-click detector uses wall-clock time, not the
    // widget test clock. Separate the two real double-click sequences.
    await tester.runAsync(
        () => Future<void>.delayed(const Duration(milliseconds: 550)));
    nativeCalls.clear();
    await tester.tapAt(const Offset(640, 13));
    await tester.tapAt(const Offset(640, 13));
    await tester.pumpAndSettle();
    expect(nativeCalls.where((m) => m == 'unmaximize').length, 1);
    expect(maximized, isFalse);
    nativeCalls.clear();
    await tester.tap(find.byTooltip('Maximize'));
    await tester.pumpAndSettle();
    expect(nativeCalls.where((m) => m == 'maximize').length, 1);
    expect(nativeCalls.contains('startDragging'), isFalse);
    await tester.tap(find.byTooltip('Restore'));
    await tester.pumpAndSettle();
    expect(nativeCalls.where((m) => m == 'unmaximize').length, 1);
    expect(maximized, isFalse);
    nativeCalls.clear();
    await tester.tap(find.byTooltip('Minimize'));
    await tester.pumpAndSettle();
    expect(nativeCalls.where((m) => m == 'minimize').length, 1);
    expect(nativeCalls.contains('startDragging'), isFalse);
    // Dragging the very top resize edge must be handed to native resizing,
    // not accidentally captured by the caption.
    nativeCalls.clear();
    await mouseDrag(const Offset(640, 1), const Offset(0, 24));
    await tester.pumpAndSettle();
    expect(nativeCalls.contains('startDragging'), isFalse);
    expect(nativeCalls.contains('startResizing'), isTrue);
    // Sidebar, input and caption system controls are outside its hit region.
    nativeCalls.clear();
    await mouseDrag(
        tester.getCenter(find.byKey(const ValueKey('workspace-nav-Home'))),
        const Offset(30, 15));
    await tester.pumpAndSettle();
    expect(nativeCalls.contains('startDragging'), isFalse);

    Future<void> capture(String name) async {
      if (folder.isEmpty) return;
      await tester.runAsync(() async {
        final boundary =
            tester.renderObject<RenderRepaintBoundary>(find.byKey(key));
        final image = await boundary.toImage(pixelRatio: 1);
        final png = await image.toByteData(format: ui.ImageByteFormat.png);
        await File('$folder/chatgpt-neutral-$name.png')
            .writeAsBytes(png!.buffer.asUint8List());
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
      final nav = find.byKey(const ValueKey('desktop-workspace-navigation'));
      final compact = size.width < AppBreakpoints.compact;
      final railWidth = compact
          ? 0.0
          : (size.width < AppBreakpoints.medium ? 144.0 : 172.0) + 1;
      final contentWidth = size.width - railWidth;
      final expected = contentWidth < 640
          ? (contentWidth / 32).clamp(16.0, 24.0)
          : (contentWidth / 32).clamp(24.0, 56.0);
      expect(left, closeTo(railWidth + expected, 1), reason: 'left $size');
      expect(right, closeTo(expected, 1), reason: 'right $size');
      expect(tester.getRect(nav).left, 0);
      final homeTarget = find.byKey(const ValueKey('workspace-nav-Home'));
      final navigationSurface =
          find.byKey(const ValueKey('desktop-workspace-navigation-surface'));
      expect(tester.widget<ColoredBox>(navigationSurface).color,
          AppColors.lightSidebar);
      expect(find.ancestor(of: homeTarget, matching: find.byType(AppCard)),
          findsNothing,
          reason: 'No surrounding navigation card');
      final selection =
          find.ancestor(of: homeTarget, matching: find.byType(Material)).first;
      expect(tester.widget<Material>(selection).color, AppColors.lightSelected);
      expect(tester.getRect(homeTarget).left,
          greaterThanOrEqualTo(tester.getRect(nav).left + AppSpacing.lg));
      final inputDecoration = tester.widget<TextField>(field).decoration!;
      expect(inputDecoration.filled, isTrue);
      expect(inputDecoration.fillColor, AppColors.lightSurface);
      if (compact) {
        expect(tester.getRect(nav).width, size.width);
        expect(tester.getRect(nav).bottom, lessThan(tester.getRect(field).top));
      } else {
        expect(tester.getRect(nav).width, railWidth - 1);
        expect(tester.getRect(nav).right, lessThan(tester.getRect(field).left));
      }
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
    final toggle = find.byKey(const ValueKey('desktop-sidebar-toggle'));
    final navWidth = find.byKey(const ValueKey('desktop-workspace-navigation'));
    final fieldState = tester.state(find.byType(RawAutocomplete<Peer>));
    await tester.tap(toggle);
    await tester.pumpAndSettle();
    expect(tester.getSize(navWidth).width, 88);
    expect(
        tester.getCenter(toggle).dx, closeTo(tester.getCenter(navWidth).dx, 1));
    expect(tester.state(find.byType(RawAutocomplete<Peer>)), same(fieldState));
    expect(find.text('Home-PC'), findsOneWidget);
    expect(
        find.byKey(const ValueKey('workspace-nav-Settings')), findsOneWidget);
    expect(tester.takeException(), isNull);
    await capture('native-collapsed-sidebar-home-1280');
    await tester.tap(find.byKey(const ValueKey('workspace-nav-Settings')));
    await tester.pumpAndSettle();
    expect(find.byKey(const ValueKey('workspace-nav-Home')), findsOneWidget);
    await tester.tap(find.byKey(const ValueKey('workspace-nav-Home')));
    await tester.pumpAndSettle();
    await tester.tap(toggle);
    await tester.pumpAndSettle();
    expect(tester.getSize(navWidth).width, 172);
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
    final inactive = AppColors.secondaryText(tester.element(homeIcon));
    final active = AppColors.navigationInk(tester.element(homeIcon));
    final networkView = find.byType(DesktopNetworkSettingsView);
    expect(find.descendant(of: networkView, matching: find.byType(Card)),
        findsNothing);
    expect(find.descendant(of: networkView, matching: find.byType(Divider)),
        findsWidgets);
    expect(tabs.state.value.selected, 1);
    expect(find.byType(DesktopNetworkSettingsView), findsOneWidget);
    expect(tester.widget<ZZDeskIcon>(homeIcon).color, inactive);
    expect(tester.widget<ZZDeskIcon>(settingsIcon).color, active);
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
    expect(tester.widget<ZZDeskIcon>(homeIcon).color, active);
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
      final labelFinder = find.descendant(
          of: find.byKey(ValueKey('workspace-nav-$label')),
          matching: find.text(label));
      expect(find.ancestor(of: labelFinder, matching: find.byType(Tooltip)),
          findsNothing);
      final targetBounds =
          tester.getRect(find.byKey(ValueKey('workspace-nav-$label')));
      final navBeforeHover = await buttonPixels(targetBounds);
      await mouse.moveTo(tester.getCenter(labelFinder));
      await tester.pump(const Duration(seconds: 2));
      await tester.pumpAndSettle();
      expect(find.text(label), findsOneWidget,
          reason: 'No redundant tooltip for $label');
      expect(tabs.state.value.selected, 0);
      expect(await titlebarPixels(), orderedEquals(beforeHover),
          reason: 'No hover paint change for $label');
      expect(await buttonPixels(targetBounds), orderedEquals(navBeforeHover),
          reason: 'Workspace nav does not change on mere hover');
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
    for (final size in [
      const Size(1280, 800),
      const Size(1024, 640),
      const Size(650, 480),
      const Size(420, 360),
    ]) {
      tester.view.physicalSize = size;
      await tester.pumpAndSettle();
      expect(tabs.state.value.selected, 1);
      expect(find.byType(DesktopNetworkSettingsView), findsOneWidget);
      final compact =
          find.byKey(const ValueKey('desktop-settings-compact-categories'));
      final content = size.width < AppBreakpoints.compact
          ? size.width
          : size.width - (size.width < AppBreakpoints.medium ? 145 : 173);
      expect(compact,
          content < AppBreakpoints.medium ? findsOneWidget : findsNothing);
      expect(tester.takeException(), isNull, reason: 'Settings viewport $size');
      await capture('native-adaptive-settings-${size.width.toInt()}');
    }
    // Same real page tree: switch system style and use the original keyboard
    // activation path rather than calling the controller from a test fake.
    tester.view.physicalSize = const Size(1280, 800);
    themeMode.value = ThemeMode.dark;
    await tester.pumpAndSettle();
    expect(Theme.of(tester.element(settingsIcon)).brightness, Brightness.dark);
    expect(tabs.state.value.selected, 1);
    expect(find.byType(DesktopNetworkSettingsView), findsOneWidget);
    expect(tester.widget<ZZDeskIcon>(settingsIcon).color, AppColors.darkText);
    final darkSelection = find
        .ancestor(of: tabTarget(settingsIcon), matching: find.byType(Material))
        .first;
    expect(
        tester.widget<Material>(darkSelection).color, AppColors.darkSelected);
    expect(
        tester
            .widget<ColoredBox>(find
                .byKey(const ValueKey('desktop-workspace-navigation-surface')))
            .color,
        AppColors.darkSidebar);
    await capture('native-adaptive-settings-dark-1280');

    final highlightStrategy = FocusManager.instance.highlightStrategy;
    addTearDown(
        () => FocusManager.instance.highlightStrategy = highlightStrategy);
    FocusManager.instance.highlightStrategy =
        FocusHighlightStrategy.alwaysTraditional;
    Future<void> activate(Finder child) async {
      final focus = Focus.of(tester.element(child));
      focus.requestFocus();
      await tester.pumpAndSettle();
      expect(focus.hasFocus, isTrue);
      final ink = tester.widget<InkWell>(
          find.ancestor(of: child, matching: find.byType(InkWell)).first);
      final routeKey = (ink.key as ValueKey<String>).value;
      final ring = find.byKey(ValueKey('focus-$routeKey'));
      final decoration =
          tester.widget<DecoratedBox>(ring).decoration as BoxDecoration;
      expect(decoration.border, isNotNull,
          reason: 'Visible keyboard focus $routeKey');
      expect(decoration.border!.top.color,
          AppColors.accentText(tester.element(ring)));
      await tester.sendKeyEvent(LogicalKeyboardKey.enter);
      await tester.pumpAndSettle();
    }

    await activate(homeIcon);
    expect(tabs.state.value.selected, 0);
    expect(find.text('Home-PC'), findsOneWidget);
    expect(find.text('Ready'), findsOneWidget);
    await capture('native-adaptive-home-dark-1280');
    await activate(settingsIcon);
    expect(tabs.state.value.selected, 1);
    expect(find.byType(DesktopNetworkSettingsView), findsOneWidget);

    // Click a real different settings category and navigate back with Enter.
    final about = find.byKey(const ValueKey('desktop-settings-category-about'));
    final network =
        find.byKey(const ValueKey('desktop-settings-category-network'));
    await tester.tap(about);
    await tester.pumpAndSettle();
    expect(find.byType(DesktopAboutSettingsView), findsOneWidget);
    expect(find.text('Version: 0.0.0-test'), findsOneWidget);
    tester.view.physicalSize = const Size(420, 360);
    await tester.pumpAndSettle();
    final categoryViewport =
        find.byKey(const ValueKey('desktop-settings-compact-categories'));
    expect(tester.getRect(about).right,
        lessThanOrEqualTo(tester.getRect(categoryViewport).right));
    await tester.ensureVisible(network);
    await tester.pumpAndSettle();
    await activate(
        find.descendant(of: network, matching: find.byType(ZZDeskIcon)));
    expect(find.byType(DesktopNetworkSettingsView), findsOneWidget);
    expect(tester.takeException(), isNull);
    await capture('native-adaptive-settings-dark-420');
    await activate(homeIcon);
    expect(tabs.state.value.selected, 0);
    await capture('native-adaptive-home-dark-420');
    expect(tester.takeException(), isNull);

    await tester.pumpWidget(const SizedBox.shrink());
    await tester.pump(const Duration(milliseconds: 550));
    await tester.pumpAndSettle();
  }, variant: TargetPlatformVariant.only(TargetPlatform.windows));

  testWidgets('desktop navigation uses native keyboard focus and routes once',
      (tester) async {
    final oldStrategy = FocusManager.instance.highlightStrategy;
    addTearDown(() => FocusManager.instance.highlightStrategy = oldStrategy);
    FocusManager.instance.highlightStrategy =
        FocusHighlightStrategy.alwaysTraditional;
    var selected = false;
    var activations = 0;
    await tester.pumpWidget(MaterialApp(
      theme: MyTheme.lightTheme,
      home: Scaffold(body: StatefulBuilder(builder: (context, setState) {
        return SizedBox(
            width: 176,
            child: Column(children: [
              DesktopNavigationItem(
                navigationKey: 'focus-demo-home',
                label: 'Home',
                glyph: ZZDeskGlyph.home,
                selected: !selected,
                onPressed: () => setState(() {
                  selected = false;
                  activations++;
                }),
              ),
              DesktopNavigationItem(
                navigationKey: 'focus-demo-settings',
                label: 'Settings',
                glyph: ZZDeskGlyph.titleSettings,
                selected: selected,
                onPressed: () => setState(() {
                  selected = true;
                  activations++;
                }),
              ),
            ]));
      })),
    ));
    final settings = find.byKey(const ValueKey('focus-demo-settings'));
    final ring = find.byKey(const ValueKey('focus-focus-demo-settings'));
    final child =
        find.descendant(of: settings, matching: find.text('Settings'));
    Focus.of(tester.element(child)).requestFocus();
    await tester.pumpAndSettle();
    expect(
        (tester.widget<DecoratedBox>(ring).decoration as BoxDecoration)
            .border
            ?.top
            .color,
        AppColors.lightAccent);
    await tester.sendKeyEvent(LogicalKeyboardKey.enter);
    await tester.pumpAndSettle();
    expect(activations, 1);
    expect(selected, isTrue);
    expect(
        (tester.widget<DecoratedBox>(ring).decoration as BoxDecoration)
            .border
            ?.top
            .color,
        AppColors.lightAccent);
    expect(tester.takeException(), isNull);
  },
      variant: const TargetPlatformVariant({
        TargetPlatform.windows,
        TargetPlatform.macOS,
        TargetPlatform.linux,
      }));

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
