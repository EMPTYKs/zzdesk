import 'dart:io';
import 'dart:ui' as ui;
import 'package:flutter/material.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/gestures.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:provider/provider.dart';
import 'package:zzdesk/common.dart';
import 'package:zzdesk/common/widgets/brand_icon.dart';
import 'package:zzdesk/common/widgets/peer_card.dart';
import 'package:zzdesk/common/widgets/peer_tab_page.dart';
import 'package:zzdesk/common/widgets/peers_view.dart';
import 'package:visibility_detector/visibility_detector.dart';
import 'package:zzdesk/generated_bridge.dart';
import 'package:zzdesk/models/peer_model.dart';
import 'package:zzdesk/models/model.dart';
import 'package:zzdesk/mobile/pages/connection_page.dart';
import 'package:zzdesk/mobile/pages/home_page.dart';
import 'package:zzdesk/models/platform_model.dart';
import 'package:zzdesk/models/state_model.dart';

class _PeerBinding extends Fake implements ZzdeskImpl {
  @override
  bool isCustomClient({dynamic hint}) => true;
  @override
  Future<String> mainGetLastRemoteId({dynamic hint}) async => '';
  @override
  Future<void> mainLoadLanPeers({dynamic hint}) async {}
  @override
  Future<void> mainDiscover({dynamic hint}) async {}
  bool chinese = false;
  static const zh = {
    'Control Remote Desktop': '控制远程桌面',
    'Connect': '连接',
    'Remote ID': '远程 ID',
    'Accessible devices': '可访问的设备',
    'Recent sessions': '最近访问过',
    'Favorites': '收藏',
    'Discovered': '已发现',
    'Share screen': '共享屏幕',
    'Settings': '设置',
    'Clear': '清空',
    'Search': '搜索',
    'More': '更多',
  };
  String sampleText(String name) => chinese ? (zh[name] ?? name) : name;
  final List<String> favorites = ['512834902'];
  int writes = 0;
  @override
  String mainGetLocalOption({required String key, dynamic hint}) => '';
  @override
  String getLocalFlutterOption({required String k, dynamic hint}) => '';
  @override
  String mainGetBuildinOption({required String key, dynamic hint}) => '';
  @override
  String translate(
          {required String name, required String locale, dynamic hint}) =>
      sampleText(name);
  @override
  Future<List<String>> mainGetFav({dynamic hint}) async => favorites.toList();
  @override
  Future<void> mainStoreFav({required List<String> favs, dynamic hint}) async {
    writes++;
    favorites
      ..clear()
      ..addAll(favs);
  }

  @override
  Future<void> mainLoadFavPeers({dynamic hint}) async {}
  @override
  Future<void> mainLoadRecentPeers({dynamic hint}) async {}
  @override
  Future<bool> mainIsUsingPublicServer({dynamic hint}) async => false;
  @override
  Future<void> queryOnlines({required List<String> ids, dynamic hint}) async {}
  @override
  bool mainIsOptionFixed({required String key, dynamic hint}) => false;
  @override
  Future<void> setLocalFlutterOption(
      {required String k, required String v, dynamic hint}) async {}
}

Future<void> _optionalExport(WidgetTester tester, Key key, String name) async {
  const export = bool.fromEnvironment('ZZDESK_EXPORT_REVIEW');
  const folder = String.fromEnvironment('ZZDESK_DESKTOP_FULL_REVIEW');
  if (!export || folder.isEmpty) return;
  await tester.runAsync(() async {
    final boundary =
        tester.renderObject<RenderRepaintBoundary>(find.byKey(key));
    final image = await boundary.toImage(pixelRatio: 1);
    final data = await image.toByteData(format: ui.ImageByteFormat.png);
    await Directory(folder).create(recursive: true);
    await File('$folder/$name').writeAsBytes(data!.buffer.asUint8List());
    image.dispose();
  });
}

Widget _testCard(Peer peer) => RecentPeerCard(peer: peer);
Peer _sample(String id, String platform, String alias) => Peer.fromJson({
      'id': id,
      'platform': platform,
      'alias': alias,
      'username': 'demo',
      'hostname': 'workstation'
    })
      ..online = true;

const _exportReview = bool.fromEnvironment('ZZDESK_EXPORT_REVIEW');
void main() {
  setUpAll(() async {
    const fontPath = String.fromEnvironment('ZZDESK_UI_REVIEW_FONT');
    if (_exportReview && fontPath.isNotEmpty) {
      final font = File(fontPath);
      if (font.existsSync()) {
        final loader = FontLoader('ReviewSegoe');
        loader.addFont(
            Future.value(ByteData.sublistView(await font.readAsBytes())));
        await loader.load();
      }
    }
    final cjkPath = Platform.environment['ZZDESK_VISUAL_QA_FONT'];
    if (_exportReview && cjkPath != null && File(cjkPath).existsSync()) {
      final font = File(cjkPath);
      final loader = FontLoader('ReviewCJK')
        ..addFont(Future.value(ByteData.sublistView(await font.readAsBytes())));
      await loader.load();
    }
  });
  testWidgets(
      'production connection page with real peer list and compact composer',
      (tester) async {
    final binding = _PeerBinding();
    isTest = true;
    platformFFI.setBindingForTesting(binding);
    await initGlobalFFI();
    stateGlobal.isPortrait.value = true;
    final oldMobile = isMobile;
    isMobile = true;
    addTearDown(() => isMobile = oldMobile);
    peerCardUiType.value = PeerUiType.grid;
    peerFavoriteIds.value = Set<String>.from(binding.favorites);
    final a = _sample('864209731', 'Windows', 'Home-PC');
    final b = _sample('512834902', 'Mac OS', 'MacBook');
    final c = _sample('319582640', 'Linux', 'Linux Workstation');
    final d = _sample('712508349', 'Android', 'Android Phone');
    gFFI.recentPeersModel.peers = [a, b, c, d];
    gFFI.favoritePeersModel.peers = [b];
    gFFI.lanPeersModel.peers = [a, c];
    peerSearchText.value = '';
    peerSearchTextController.clear();
    addTearDown(() {
      peerSearchText.value = '';
      peerSearchTextController.clear();
    });
    gFFI.peerTabModel.setCurrentTab(0);
    final oldInterval = VisibilityDetectorController.instance.updateInterval;
    VisibilityDetectorController.instance.updateInterval = Duration.zero;
    addTearDown(() =>
        VisibilityDetectorController.instance.updateInterval = oldInterval);
    const links = MethodChannel('uni_links/events');
    final messenger =
        TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
    messenger.setMockMethodCallHandler(links, (_) async => null);
    addTearDown(() => messenger.setMockMethodCallHandler(links, null));
    addTearDown(tester.view.reset);
    final key = GlobalKey();
    final platform = defaultTargetPlatform;
    final page = ConnectionPage(appBarActions: []);
    final target = platform == TargetPlatform.android ? 48.0 : 44.0;
    for (final width in [320.0, 390.0, 430.0]) {
      for (final dark in [false, true]) {
        for (final scale in [1.0, 2.0]) {
          for (final comparison in [false, true]) {
            if (comparison && (width != 390 || dark || scale != 1)) continue;
            binding.chinese = !comparison && (width != 320 || dark);
            String tr(String key) => binding.sampleText(key);
            final dpr = width == 320 ? 2.0 : (width == 430 ? 3.0 : 1.0);
            final safeTop = comparison
                ? 0.0
                : (platform == TargetPlatform.iOS ? 44.0 : 24.0);
            final safeBottom = comparison
                ? 0.0
                : (platform == TargetPlatform.iOS ? 34.0 : 24.0);
            tester.view.devicePixelRatio = dpr;
            tester.view.physicalSize = Size(width * dpr, 844 * dpr);
            tester.view.padding =
                FakeViewPadding(top: safeTop * dpr, bottom: safeBottom * dpr);
            tester.view.viewPadding = tester.view.padding;
            final base = (dark ? MyTheme.darkTheme : MyTheme.lightTheme)
                .copyWith(platform: platform);
            final family = binding.chinese &&
                    Platform.environment['ZZDESK_VISUAL_QA_FONT'] != null
                ? 'ReviewCJK'
                : 'ReviewSegoe';
            final theme = _exportReview && Platform.isWindows
                ? base.copyWith(
                    textTheme: base.textTheme.apply(fontFamily: family))
                : base;
            await tester.pumpWidget(MaterialApp(
              theme: theme,
              builder: (context, child) => MediaQuery(
                data: MediaQuery.of(context)
                    .copyWith(textScaler: TextScaler.linear(scale)),
                child: child!,
              ),
              home: MultiProvider(
                providers: [
                  ChangeNotifierProvider.value(value: gFFI.ffiModel),
                  ChangeNotifierProvider.value(value: gFFI.peerTabModel),
                ],
                child: RepaintBoundary(
                  key: key,
                  child: MobileHomeShell(
                    title: MobileHomeBrandTitle(
                        name: tr('Control Remote Desktop')),
                    isConnection: true,
                    items: [
                      BottomNavigationBarItem(
                          icon: const ZZDeskIcon(ZZDeskGlyph.connection),
                          label: tr('Connect')),
                      if (platform == TargetPlatform.android)
                        BottomNavigationBarItem(
                            icon: const ZZDeskIcon(ZZDeskGlyph.share),
                            label: tr('Share screen')),
                      BottomNavigationBarItem(
                          icon: const ZZDeskIcon(ZZDeskGlyph.settings),
                          label: tr('Settings')),
                    ],
                    currentIndex: 0,
                    onSelect: (_) {},
                    isSettings: false,
                    body: page,
                  ),
                ),
              ),
            ));
            await tester.pumpAndSettle();
            final composer = tester.getRect(
                find.byKey(const ValueKey('mobile-connection-composer')));
            final appBar = tester.getRect(
                find.byKey(const ValueKey('mobile-connection-header')));
            final heading = find.byKey(const ValueKey('mobile-device-header'));
            final headingRect = tester.getRect(heading);
            final segments = find.byKey(const ValueKey('peer-segment-control'));
            final segmentRect = tester.getRect(segments);
            final button = find.byType(FilledButton);
            final buttonPaint = tester.getRect(find
                .descendant(of: button, matching: find.byType(Material))
                .first);
            final editor = tester.getRect(find.descendant(
                of: find.byKey(const ValueKey('mobile-connection-composer')),
                matching: find.byType(EditableText)));
            final clear = tester
                .getRect(find.byKey(const ValueKey('mobile-id-clear-slot')));
            final card = find.byType(RecentPeerCard).first;
            final cardRect = tester.getRect(card);
            Finder glyph(Finder scope, ZZDeskGlyph glyph) => find.descendant(
                of: scope,
                matching: find.byWidgetPredicate(
                    (w) => w is ZZDeskIcon && w.glyph == glyph));
            final moreHead = tester.getCenter(glyph(heading, ZZDeskGlyph.more));
            expect(glyph(heading, ZZDeskGlyph.search), findsNothing);
            final moreRow = tester.getCenter(glyph(card, ZZDeskGlyph.more));
            final starRow = tester.getCenter(glyph(card, ZZDeskGlyph.star));
            final nav = tester.getRect(find.byType(MobileHomeNavigation));
            expect(composer.left, closeTo(16, .5));
            expect(composer.right, closeTo(width - 16, .5));
            expect(composer.top - appBar.bottom, closeTo(8, .5));
            expect(headingRect.top - composer.bottom, closeTo(12, .5));
            expect(headingRect.left, closeTo(composer.left, .5));
            expect(segmentRect.left, closeTo(composer.left, .5));
            expect(segmentRect.width, 200);
            expect(segmentRect.height, 52);
            expect(
                tester.getCenter(
                    find.byKey(const ValueKey('peer-filter-sliding-pill'))),
                tester.getCenter(
                    find.byKey(const ValueKey('peer-filter-item-0'))));
            expect(cardRect.top - segmentRect.bottom, closeTo(8, .5));
            expect(cardRect.left, closeTo(composer.left, .5));
            expect(cardRect.right, closeTo(composer.right, .5));
            expect(editor.left - composer.left, closeTo(16, .5));
            expect(clear.center.dy, closeTo(editor.center.dy, .5));
            expect(clear.width, target);
            expect(clear.height, target);
            expect(tester.getSize(button).height, greaterThanOrEqualTo(target));
            expect(composer.right - buttonPaint.right, closeTo(8, .5));
            if (scale == 1) {
              final buttonContext = tester.element(button);
              final label =
                  find.descendant(of: button, matching: find.byType(Text));
              expect(label, findsOneWidget);
              final actualLabel = tester.widget<Text>(label).data!;
              final painter = TextPainter(
                text: TextSpan(
                    text: actualLabel,
                    style: Theme.of(buttonContext).textTheme.labelLarge),
                textDirection: Directionality.of(buttonContext),
                textScaler: MediaQuery.textScalerOf(buttonContext),
              )..layout();
              final innerWidth = composer.width - 16;
              final nominalWidth = composer.width <= 330 ? 64.0 : 72.0;
              final measuredWidth =
                  (painter.width + 16).clamp(nominalWidth, double.infinity);
              // The source preserves 144dp for the ID and its separate clear
              // target. Artificial Ahem (or a genuinely long translation)
              // can force the intentional vertical fallback at 320dp.
              final mustStack = innerWidth - measuredWidth - 4 < 144;
              painter.dispose();
              if (_exportReview && Platform.isWindows)
                expect(mustStack, isFalse);
              if (mustStack) {
                final idRect = tester.getRect(find.byType(MobileRemoteIdField));
                final buttonRect = tester.getRect(button);
                expect(buttonRect.top - idRect.bottom, closeTo(4, .5));
                expect(buttonPaint.left, closeTo(composer.left + 8, .5));
                expect(buttonPaint.width, closeTo(innerWidth, .5));
                expect(
                    buttonPaint.center.dy - editor.center.dy, closeTo(52, .5));
                expect(tester.getRect(button).height, greaterThanOrEqualTo(48));
              } else {
                expect(buttonPaint.center.dy, closeTo(editor.center.dy, .5));
              }

              expect(
                  tester.renderObject<RenderParagraph>(label).didExceedMaxLines,
                  isFalse);
              expect(
                  buttonPaint.contains(tester.getRect(label).center), isTrue);
              expect(buttonPaint.height, closeTo(40, .5));
              expect(headingRect.height, 48);
            }
            if (scale == 1)
              expect(moreHead.dy, closeTo(headingRect.center.dy, .5));
            expect(headingRect.contains(moreHead), isTrue);
            void verifyReadableLabel(String label, Rect containingRect) {
              final finder = find.text(label);
              final paragraph = tester.renderObject<RenderParagraph>(finder);
              final natural = TextPainter(
                text: paragraph.text,
                textDirection: paragraph.textDirection,
                textScaler: paragraph.textScaler,
              )..layout(maxWidth: paragraph.size.width);
              final naturalLines = natural.computeLineMetrics().length;
              natural.dispose();
              final needsEllipsis = paragraph.maxLines != null &&
                  naturalLines > paragraph.maxLines!;
              if (_exportReview && Platform.isWindows || !needsEllipsis) {
                expect(paragraph.didExceedMaxLines, isFalse, reason: label);
              } else {
                // The default widget-test Ahem face can be much wider than
                // the system typeface. Check the explicit accessible fallback
                // rather than pretending an impossible line count fits.
                expect(paragraph.didExceedMaxLines, isTrue, reason: label);
                expect(paragraph.overflow, TextOverflow.ellipsis);
                expect(paragraph.text.toPlainText(), label);
              }
              expect(containingRect.contains(tester.getCenter(finder)), isTrue);
            }

            verifyReadableLabel(tr('Accessible devices'), headingRect);
            expect(starRow.dy, closeTo(moreRow.dy, .5));
            expect(moreHead.dx, closeTo(moreRow.dx, .5));
            expect(find.text(tr('Control Remote Desktop')), findsNothing);
            expect(appBar.height, closeTo(safeTop, .5));
            expect(composer.top, closeTo(safeTop + 8, .5));
            expect(nav.bottom, closeTo(844, .5));
            expect(nav.top, lessThan(844 - safeBottom));
            final capsule = tester
                .getRect(find.byKey(const ValueKey('mobile-home-tab-capsule')));
            expect(capsule.center.dx, closeTo(width / 2, .5));
            expect(capsule.bottom, closeTo(844 - safeBottom - 4, .5));
            expect(capsule.height, 48);
            final searchCapsule =
                find.byKey(const ValueKey('mobile-peer-search-capsule'));
            final searchRect = tester.getRect(searchCapsule);
            final searchField =
                find.byKey(const ValueKey('mobile-peer-search-input'));
            expect(searchRect.left, closeTo(composer.left, .5));
            expect(searchRect.right, closeTo(composer.right, .5));
            expect(searchRect.bottom, closeTo(nav.top - 4, .5));
            expect(searchRect.height, greaterThanOrEqualTo(target));
            expect(
                tester.getCenter(glyph(searchCapsule, ZZDeskGlyph.search)).dy,
                closeTo(searchRect.center.dy, .5));
            expect(tester.getCenter(searchField).dy,
                closeTo(searchRect.center.dy, .5));
            final searchEditable = find.descendant(
                of: searchField, matching: find.byType(EditableText));
            expect(tester.getCenter(searchEditable).dy,
                closeTo(searchRect.center.dy, 2));
            expect(find.byKey(const ValueKey('mobile-peer-search-clear')),
                findsNothing);
            expect(cardRect.bottom <= searchRect.top || scale > 1.5, isTrue);
            final navCount = platform == TargetPlatform.android ? 3 : 2;
            final firstIconCenter = tester.getCenter(
                find.byKey(const ValueKey('mobile-home-tab-icon-0')));
            for (var i = 0; i < navCount; i++) {
              final item = find.byKey(ValueKey('mobile-home-tab-item-$i'));
              final itemRect = tester.getRect(item);
              final iconCenter = tester
                  .getCenter(find.byKey(ValueKey('mobile-home-tab-icon-$i')));
              expect(itemRect.width, greaterThanOrEqualTo(target));
              expect(itemRect.height, greaterThanOrEqualTo(target));
              expect(itemRect.center, iconCenter);
              expect(iconCenter.dy, closeTo(firstIconCenter.dy, .5));
              expect(find.descendant(of: item, matching: find.byType(Text)),
                  findsNothing);
            }
            final activeState =
                find.byKey(const ValueKey('mobile-home-tab-indicator'));
            expect(tester.getCenter(activeState), firstIconCenter);
            expect(tester.getSize(activeState), const Size(64, 40));
            expect(find.text(tr('Accessible devices')), findsOneWidget);
            for (var i = 0; i < 3; i++) {
              final hit = find.byKey(ValueKey('peer-filter-item-$i'));
              final tabGlyph =
                  find.descendant(of: hit, matching: find.byType(ZZDeskIcon));
              expect(tester.getSize(hit).height, greaterThanOrEqualTo(target));
              expect(tester.getSize(hit).width, greaterThanOrEqualTo(target));
              expect(tester.getCenter(hit), tester.getCenter(tabGlyph));
              expect(
                  tester.widget<ZZDeskIcon>(tabGlyph).glyph,
                  [
                    ZZDeskGlyph.clock,
                    ZZDeskGlyph.star,
                    ZZDeskGlyph.network
                  ][i]);
              expect(find.descendant(of: hit, matching: find.byType(Text)),
                  findsNothing);
              expect(tester.getRect(hit).center.dy,
                  closeTo(segmentRect.center.dy, .5));
            }
            expect(find.text('Home-PC'), findsOneWidget);
            if (scale > 1.5) {
              for (final label in ['Home-PC', '864 209 731 · Windows']) {
                final text = find.text(label);
                expect(text, findsOneWidget);
                verifyReadableLabel(label, cardRect);
              }
            }

            if (scale == 1) expect(find.text('MacBook'), findsOneWidget);
            expect(tester.takeException(), isNull);
            debugPrint(
                'mobile spacing $platform width=$width dpr=$dpr dark=$dark scale=$scale composer=${composer.size} heading gap=${headingRect.top - composer.bottom} tab gap=${cardRect.top - segmentRect.bottom} icon x=${moreHead.dx}/${moreRow.dx}');
            if (scale == 1 || width == 320) {
              await _optionalExport(
                  tester,
                  key,
                  comparison
                      ? 'production-mobile-spacing-${platform.name}-comparison.png'
                      : 'production-mobile-spacing-${platform.name}-${width.toInt()}-${dark ? 'dark' : 'light'}-${scale.toInt()}x.png');
            }
          }
        }
      }
    }
    final peerScroll = find
        .descendant(
            of: find.byType(PeerTabPage), matching: find.byType(Scrollable))
        .last;
    await tester.scrollUntilVisible(find.text('Android Phone'), 180,
        scrollable: peerScroll);
    await tester.pumpAndSettle();
    final footer = find.byKey(const ValueKey('mobile-peer-search-capsule'));
    expect(tester.getRect(find.text('Android Phone')).bottom,
        lessThan(tester.getRect(footer).top));
    await tester.scrollUntilVisible(find.text('Home-PC'), -180,
        scrollable: peerScroll);
    await tester.pumpAndSettle();
    final search = find.byKey(const ValueKey('mobile-peer-search-input'));
    final clearSearch = find.byKey(const ValueKey('mobile-peer-search-clear'));
    final searchGlyph = find.descendant(
        of: footer,
        matching: find.byWidgetPredicate(
            (w) => w is ZZDeskIcon && w.glyph == ZZDeskGlyph.search));
    await tester.tap(searchGlyph);
    await tester.pumpAndSettle();
    expect(tester.widget<TextField>(search).focusNode!.hasFocus, isTrue);
    expect(tester.getSize(footer).height, greaterThanOrEqualTo(target));
    await tester.showKeyboard(search);
    tester.view.viewInsets =
        FakeViewPadding(bottom: 300 * tester.view.devicePixelRatio);
    await tester.pumpAndSettle();
    final keyboardTop = 844 - 300;
    expect(tester.getRect(search).bottom, lessThanOrEqualTo(keyboardTop));
    final beforeSearchWidth = tester.getSize(search).width;
    await tester.enterText(search, 'MacBook');
    await tester.pumpAndSettle();
    expect(tester.getSize(search).width, beforeSearchWidth);
    expect(peerSearchText.value, 'MacBook');
    expect(find.text('Home-PC'), findsNothing);
    expect(find.text('MacBook'), findsNWidgets(2)); // editor + matching peer
    expect(tester.getSize(clearSearch).width, greaterThanOrEqualTo(target));
    expect(tester.getSize(clearSearch).height, greaterThanOrEqualTo(target));
    await tester.testTextInput.receiveAction(TextInputAction.search);
    tester.view.viewInsets = const FakeViewPadding();
    await tester.pumpAndSettle();
    expect(tester.widget<TextField>(search).focusNode!.hasFocus, isFalse);
    await _optionalExport(
        tester, key, 'production-mobile-search-${platform.name}-filtered.png');
    await tester.tap(find.byKey(const ValueKey('peer-filter-item-1')));
    await tester.pumpAndSettle();
    expect(peerSearchText.value, 'MacBook');
    expect(find.text('Home-PC'), findsNothing);
    expect(find.text('MacBook'), findsNWidgets(2));
    await tester.tap(find.byKey(const ValueKey('peer-filter-item-2')));
    await tester.pumpAndSettle();
    expect(find.text('Home-PC'), findsNothing);
    expect(peerSearchText.value, 'MacBook');
    await tester.tap(clearSearch);
    await tester.pumpAndSettle();
    expect(peerSearchText.value, isEmpty);
    expect(find.text('Home-PC'), findsOneWidget);
    expect(find.text('Linux Workstation'), findsOneWidget);
    expect(clearSearch, findsNothing);
    await tester.tap(find.byKey(const ValueKey('peer-filter-item-0')));
    await tester.pumpAndSettle();
    expect(find.text('Home-PC'), findsOneWidget);
    await tester.longPress(find.byKey(const ValueKey('peer-filter-item-0')));
    await tester.pumpAndSettle();
    expect(find.text(binding.sampleText('Recent sessions')), findsOneWidget);
    expect(find.text(binding.sampleText('Favorites')), findsOneWidget);
    expect(find.text(binding.sampleText('Discovered')), findsOneWidget);
    await tester.tapAt(const Offset(8, 8));
    await tester.pumpAndSettle();
    expect(gFFI.peerTabModel.currentTab, 0);
    expect(tester.takeException(), isNull);
    await tester.pumpWidget(const SizedBox.shrink());
    await tester.pumpAndSettle();
  },
      variant:
          TargetPlatformVariant({TargetPlatform.android, TargetPlatform.iOS}));

  testWidgets(
      'Only actual device list scrolls: empty, few, many, keyboard, narrow and landscape',
      (tester) async {
    final binding = _PeerBinding();
    isTest = true;
    platformFFI.setBindingForTesting(binding);
    await initGlobalFFI();
    final oldMobile = isMobile;
    isMobile = true;
    addTearDown(() => isMobile = oldMobile);
    final oldInterval = VisibilityDetectorController.instance.updateInterval;
    VisibilityDetectorController.instance.updateInterval = Duration.zero;
    addTearDown(() =>
        VisibilityDetectorController.instance.updateInterval = oldInterval);
    const links = MethodChannel('uni_links/events');
    final messenger =
        TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
    messenger.setMockMethodCallHandler(links, (_) async => null);
    addTearDown(() => messenger.setMockMethodCallHandler(links, null));
    addTearDown(tester.view.reset);
    peerSearchText.value = '';
    peerSearchTextController.clear();
    addTearDown(() {
      peerSearchText.value = '';
      peerSearchTextController.clear();
    });
    gFFI.peerTabModel.setCurrentTab(0);
    peerCardUiType.value = PeerUiType.list;
    stateGlobal.isPortrait.value = true;
    final page = ConnectionPage(appBarActions: []);
    final key = GlobalKey();
    final platform = defaultTargetPlatform;
    final scale = ValueNotifier<double>(1);
    final dark = ValueNotifier<bool>(false);
    addTearDown(scale.dispose);
    addTearDown(dark.dispose);
    tester.view.devicePixelRatio = 1;
    tester.view.physicalSize = const Size(390, 844);
    ThemeData countReviewTheme(bool darkMode) {
      final base = (darkMode ? MyTheme.darkTheme : MyTheme.lightTheme)
          .copyWith(platform: platform);
      const fontPath = String.fromEnvironment('ZZDESK_UI_REVIEW_FONT');
      if (_exportReview && fontPath.isNotEmpty && File(fontPath).existsSync()) {
        return base.copyWith(
            textTheme: base.textTheme.apply(fontFamily: 'ReviewSegoe'));
      }
      return base;
    }

    await tester.pumpWidget(ValueListenableBuilder<bool>(
      valueListenable: dark,
      builder: (_, darkMode, __) => MaterialApp(
        theme: countReviewTheme(darkMode),
        builder: (_, child) => ValueListenableBuilder<double>(
            valueListenable: scale,
            builder: (context, value, _) => MediaQuery(
                data: MediaQuery.of(context)
                    .copyWith(textScaler: TextScaler.linear(value)),
                child: child!)),
        home: MultiProvider(
          providers: [
            ChangeNotifierProvider.value(value: gFFI.ffiModel),
            ChangeNotifierProvider.value(value: gFFI.peerTabModel)
          ],
          child: RepaintBoundary(
              key: key,
              child: MobileHomeShell(
                  title: const MobileHomeBrandTitle(name: 'ZZDesk'),
                  isConnection: true,
                  isSettings: false,
                  items: [
                    const BottomNavigationBarItem(
                        icon: ZZDeskIcon(ZZDeskGlyph.connection),
                        label: 'Connect'),
                    if (platform == TargetPlatform.android)
                      const BottomNavigationBarItem(
                          icon: ZZDeskIcon(ZZDeskGlyph.share),
                          label: 'Share screen'),
                    const BottomNavigationBarItem(
                        icon: ZZDeskIcon(ZZDeskGlyph.settings),
                        label: 'Settings')
                  ],
                  currentIndex: 0,
                  onSelect: (_) {},
                  body: page)),
        ),
      ),
    ));
    await tester.pumpAndSettle();
    final composer = find.byKey(const ValueKey('mobile-connection-composer'));
    final heading = find.byKey(const ValueKey('mobile-device-header'));
    final filter = find.byKey(const ValueKey('peer-segment-control'));
    final search = find.byKey(const ValueKey('mobile-peer-search-capsule'));
    final searchInput = find.byKey(const ValueKey('mobile-peer-search-input'));
    final nav = find.byType(MobileHomeNavigation);
    final vertical = find.descendant(
        of: find.byType(PeerTabPage),
        matching: find.byWidgetPredicate((w) =>
            w is Scrollable &&
            axisDirectionToAxis(w.axisDirection) == Axis.vertical));
    Future<void> load(int count) async {
      gFFI.recentPeersModel.peers = List.generate(
          count,
          (i) => _sample('${900000001 + i}', 'Windows',
              'Device-${(i + 1).toString().padLeft(2, '0')}'));
      gFFI.recentPeersModel.notifyListeners();
      await tester.pumpAndSettle();
    }

    List<Rect> fixedRects() =>
        [composer, heading, filter, search, nav].map(tester.getRect).toList();
    for (final width in [320.0, 390.0, 430.0]) {
      tester.view.physicalSize = Size(width, 844);
      dark.value = width == 320;
      scale.value = 1;
      await tester.pumpAndSettle();
      for (final count in [0, 1, 4, 24]) {
        await load(count);
        final before = fixedRects();
        expect(
            find.byWidgetPredicate((w) =>
                w is CustomScrollView && w.scrollDirection == Axis.vertical),
            findsNothing);
        final viewportCenter =
            Offset(width / 2, (before[2].bottom + before[3].top) / 2);
        if (count == 0) {
          expect(vertical, findsNothing);
          await tester.dragFrom(viewportCenter, const Offset(0, -250));
          await tester.pumpAndSettle();
        } else {
          expect(vertical, findsOneWidget);
          final position = tester.state<ScrollableState>(vertical).position;
          if (count <= 4) {
            expect(position.maxScrollExtent, 0);
            await tester.dragFrom(viewportCenter, const Offset(0, -250));
            await tester.pumpAndSettle();
            await tester.dragFrom(viewportCenter, const Offset(0, 250));
            await tester.pumpAndSettle();
            expect(position.pixels, 0);
          } else {
            expect(position.maxScrollExtent, greaterThan(0));
            await tester.dragFrom(viewportCenter, const Offset(0, -240));
            await tester.pumpAndSettle();
            expect(position.pixels, greaterThan(0));
            expect(fixedRects(), before);
            await tester.scrollUntilVisible(find.text('Device-24'), 300,
                scrollable: vertical);
            await tester.pumpAndSettle();
            expect(tester.getRect(find.text('Device-24')).bottom,
                lessThan(before[3].top));
            await _optionalExport(tester, key,
                'mobile-fixed-list-${platform.name}-${width.toInt()}-last.png');
            await tester.scrollUntilVisible(find.text('Device-01'), -300,
                scrollable: vertical);
            await tester.pumpAndSettle();
            // ensureVisible aligns the inner label, not the row's top.
            // A subsequent physical downward drag reaches the list start.
            await tester.dragFrom(viewportCenter, const Offset(0, 160));
            await tester.pumpAndSettle();
            expect(position.pixels, 0);
          }
        }
        expect(fixedRects(), before);
        expect(tester.takeException(), isNull);
        if (width == 390 && count <= 4)
          await _optionalExport(
              tester, key, 'mobile-fixed-list-${platform.name}-390-$count.png');
      }
    }
    // Landscape / 2x font / keyboard use the same bounded list. Focused
    // search and remote-ID fields remain visible without an outer scroll.
    tester.view.physicalSize = const Size(844, 390);
    stateGlobal.isPortrait.value = false;
    scale.value = 2;
    await tester.pumpAndSettle();
    expect(tester.takeException(), isNull);
    await tester.tap(searchInput);
    await tester.showKeyboard(searchInput);
    tester.view.viewInsets = const FakeViewPadding(bottom: 180);
    await tester.pumpAndSettle();
    expect(tester.getRect(search).bottom, lessThanOrEqualTo(210));
    await tester.enterText(searchInput, 'Device-24');
    await tester.pumpAndSettle();
    expect(peerSearchText.value, 'Device-24');
    expect(tester.takeException(), isNull);
    await tester.testTextInput.receiveAction(TextInputAction.search);
    tester.view.viewInsets = const FakeViewPadding();
    await tester.pumpAndSettle();
    expect(composer, findsOneWidget);
    expect(heading, findsOneWidget);
    expect(filter, findsOneWidget);
    expect(tester.takeException(), isNull);
    final idField =
        find.descendant(of: composer, matching: find.byType(TextField));
    await tester.showKeyboard(idField);
    tester.view.viewInsets = const FakeViewPadding(bottom: 180);
    await tester.pumpAndSettle();
    expect(tester.getRect(composer).bottom, lessThanOrEqualTo(210));
    await tester.enterText(idField, '123456');
    await tester.pumpAndSettle();
    expect(tester.widget<TextField>(idField).controller!.text, '123 456');
    expect(tester.takeException(), isNull);
    FocusManager.instance.primaryFocus?.unfocus();
    tester.view.viewInsets = const FakeViewPadding();
    await tester.pumpAndSettle();
    expect(search, findsOneWidget);
    expect(heading, findsOneWidget);
    expect(filter, findsOneWidget);
    expect(tester.takeException(), isNull);
    await tester.pumpWidget(const SizedBox.shrink());
    // Drain the existing peer model's final 300ms online-query wait; the
    // disposed PeersView exits that loop after the delay completes.
    await tester.pump(const Duration(milliseconds: 350));
    await tester.pumpAndSettle();
  },
      variant:
          TargetPlatformVariant({TargetPlatform.android, TargetPlatform.iOS}));

  testWidgets(
      'Actual mobile connection search preserves query and peer state across rail and other pages',
      (tester) async {
    final binding = _PeerBinding();
    isTest = true;
    platformFFI.setBindingForTesting(binding);
    await initGlobalFFI();
    final oldMobile = isMobile;
    isMobile = true;
    addTearDown(() => isMobile = oldMobile);
    stateGlobal.isPortrait.value = true;
    gFFI.recentPeersModel.peers = [
      _sample('864209731', 'Windows', 'Home-PC'),
      _sample('512834902', 'Mac OS', 'MacBook')
    ];
    gFFI.peerTabModel.setCurrentTab(0);
    peerSearchText.value = '';
    peerSearchTextController.clear();
    final oldInterval = VisibilityDetectorController.instance.updateInterval;
    VisibilityDetectorController.instance.updateInterval = Duration.zero;
    addTearDown(() =>
        VisibilityDetectorController.instance.updateInterval = oldInterval);
    const links = MethodChannel('uni_links/events');
    final messenger =
        TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
    messenger.setMockMethodCallHandler(links, (_) async => null);
    addTearDown(() => messenger.setMockMethodCallHandler(links, null));
    addTearDown(tester.view.reset);
    tester.view.devicePixelRatio = 1;
    tester.view.physicalSize = const Size(390, 844);
    final page = ConnectionPage(appBarActions: []);
    var selected = 0;
    await tester.pumpWidget(MaterialApp(
        theme: MyTheme.lightTheme.copyWith(platform: defaultTargetPlatform),
        home: MultiProvider(
          providers: [
            ChangeNotifierProvider.value(value: gFFI.ffiModel),
            ChangeNotifierProvider.value(value: gFFI.peerTabModel)
          ],
          child: StatefulBuilder(
              builder: (context, setState) => MobileHomeShell(
                    title: const MobileHomeBrandTitle(name: 'ZZDesk'),
                    isConnection: selected == 0,
                    isSettings: selected == 1,
                    items: const [
                      BottomNavigationBarItem(
                          icon: ZZDeskIcon(ZZDeskGlyph.connection),
                          label: 'Connect'),
                      BottomNavigationBarItem(
                          icon: ZZDeskIcon(ZZDeskGlyph.settings),
                          label: 'Settings')
                    ],
                    currentIndex: selected,
                    onSelect: (value) => setState(() => selected = value),
                    body: selected == 0 ? page : const Text('Settings page'),
                  )),
        )));
    await tester.pumpAndSettle();
    final peerState = tester.state(find.byType(PeerTabPage));
    final search = find.byKey(const ValueKey('mobile-peer-search-input'));
    await tester.enterText(search, 'MacBook');
    await tester.testTextInput.receiveAction(TextInputAction.search);
    await tester.pumpAndSettle();
    tester.view.physicalSize = const Size(1024, 768);
    stateGlobal.isPortrait.value = false;
    await tester.pumpAndSettle();
    expect(find.byType(MobileHomeRail), findsOneWidget);
    expect(search, findsNothing);
    final restored = find.descendant(
        of: find.byType(PeerSearchBar), matching: find.byType(TextField));
    expect(restored, findsOneWidget);
    expect(tester.widget<TextField>(restored).controller,
        same(peerSearchTextController));
    expect(peerSearchText.value, 'MacBook');
    expect(tester.state(find.byType(PeerTabPage)), same(peerState));
    tester.view.physicalSize = const Size(390, 844);
    stateGlobal.isPortrait.value = true;
    await tester.pumpAndSettle();
    expect(search, findsOneWidget);
    expect(tester.widget<TextField>(search).controller!.text, 'MacBook');
    expect(tester.state(find.byType(PeerTabPage)), same(peerState));
    await tester.tap(find.byKey(const ValueKey('mobile-home-tab-item-1')));
    await tester.pumpAndSettle();
    expect(find.byType(MobilePeerSearchField), findsNothing);
    expect(find.text('Settings page'), findsOneWidget);
    await tester.tap(find.byKey(const ValueKey('mobile-home-tab-item-0')));
    await tester.pumpAndSettle();
    expect(search, findsOneWidget);
    expect(tester.widget<TextField>(search).controller!.text, 'MacBook');
    await tester.tap(find.byKey(const ValueKey('mobile-peer-search-clear')));
    await tester.pumpAndSettle();
    expect(peerSearchText.value, isEmpty);
    expect(tester.takeException(), isNull);
    await tester.pumpWidget(const SizedBox.shrink());
    await tester.pumpAndSettle();
  },
      variant:
          TargetPlatformVariant({TargetPlatform.android, TargetPlatform.iOS}));

  testWidgets('all approved local brand SVG glyphs load without layout errors',
      (tester) async {
    await tester.pumpWidget(MaterialApp(
        home: Scaffold(
            body: Wrap(
      spacing: 8,
      runSpacing: 8,
      children: ZZDeskGlyph.values
          .map((glyph) => ZZDeskIcon(glyph, size: 24))
          .toList(),
    ))));
    await tester.pumpAndSettle();
    expect(find.byType(ZZDeskIcon), findsNWidgets(ZZDeskGlyph.values.length));
    expect(tester.takeException(), isNull);
  });

  testWidgets(
      'production device tabs with visible peers resize and select without overflow',
      (tester) async {
    final binding = _PeerBinding();
    isTest = true;
    platformFFI.setBindingForTesting(binding);
    await initGlobalFFI();
    peerFavoriteIds.value = Set<String>.from(binding.favorites);
    peerCardUiType.value = PeerUiType.grid;
    final a = _sample('864209731', 'Windows', 'Home-PC');
    final b = _sample('512834902', 'Mac OS', 'MacBook');
    final c = _sample('319582640', 'Linux', 'Linux Workstation');
    final d = _sample('712508349', 'Android', 'Android Phone');
    gFFI.recentPeersModel.peers = [a, b, c, d];
    gFFI.favoritePeersModel.peers = [b];
    final priorInterval = VisibilityDetectorController.instance.updateInterval;
    VisibilityDetectorController.instance.updateInterval = Duration.zero;
    addTearDown(() =>
        VisibilityDetectorController.instance.updateInterval = priorInterval);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.resetDevicePixelRatio);
    addTearDown(tester.view.resetPhysicalSize);
    final key = GlobalKey();
    final platform = defaultTargetPlatform;
    final base = MyTheme.lightTheme.copyWith(platform: platform);
    final theme = _exportReview && Platform.isWindows
        ? base.copyWith(
            textTheme: base.textTheme.apply(fontFamily: 'ReviewSegoe'))
        : base;
    final variantSuffix = platform == TargetPlatform.macOS
        ? '-macos-widget'
        : platform == TargetPlatform.linux
            ? '-linux-widget'
            : '';
    stateGlobal.isPortrait.value = false;
    tester.view.physicalSize = const Size(1024, 640);
    await tester.pumpWidget(MaterialApp(
        theme: theme,
        home: Scaffold(
          body: ChangeNotifierProvider.value(
            value: gFFI.peerTabModel,
            child: RepaintBoundary(
                key: key,
                child: ColoredBox(
                  color: theme.scaffoldBackgroundColor,
                  child: const Padding(
                    padding: EdgeInsets.all(18),
                    child: PeerTabPage(),
                  ),
                )),
          ),
        )));
    await tester.pumpAndSettle();
    expect(find.text('Home-PC'), findsOneWidget);
    expect(find.text('MacBook'), findsOneWidget);
    final appleSegments = find.byKey(const ValueKey('peer-segment-control'));
    expect(appleSegments, findsOneWidget);
    expect(tester.takeException(), isNull);
    await _optionalExport(
        tester, key, 'native-peer-tabs-desktop$variantSuffix.png');
    await tester.tap(find.byTooltip('More'));
    await tester.pumpAndSettle();
    expect(find.text('Select'), findsOneWidget);
    await tester.tap(find.text('Select'));
    await tester.pumpAndSettle();
    expect(gFFI.peerTabModel.multiSelectionMode, isTrue);
    await tester.tap(find.byTooltip('Close'));
    await tester.pumpAndSettle();
    expect(gFFI.peerTabModel.multiSelectionMode, isFalse);
    final searchAction = find.byTooltip('Search');
    final searchInk = tester.widget<InkWell>(
        find.descendant(of: searchAction, matching: find.byType(InkWell)));
    expect(searchInk.hoverColor, Colors.transparent);
    final favoritesTab = find.byKey(const ValueKey('peer-filter-item-1'));
    final favoriteGlyph =
        find.descendant(of: favoritesTab, matching: find.byType(ZZDeskIcon));
    final normalColor = tester.widget<ZZDeskIcon>(favoriteGlyph).color;
    final mouse = await tester.createGesture(kind: PointerDeviceKind.mouse);
    await mouse.addPointer(location: tester.getCenter(favoritesTab));
    await tester.pump(const Duration(seconds: 2));
    expect(find.byKey(const ValueKey('peer-filter-item-1')), findsOneWidget);
    expect(tester.widget<ZZDeskIcon>(favoriteGlyph).color, normalColor);
    final redundantHint =
        find.ancestor(of: favoritesTab, matching: find.byType(Tooltip));
    expect(redundantHint, findsNothing);
    await mouse.removePointer();
    final handle = tester.ensureSemantics();
    final favoriteSemantics = find.bySemanticsLabel('Favorites');
    expect(favoriteSemantics, findsOneWidget);
    expect(
        tester
            .getSemantics(favoriteSemantics)
            .hasFlag(ui.SemanticsFlag.isSelected),
        isFalse);
    final pill = find.byKey(const ValueKey('peer-filter-sliding-pill'));
    final left = tester.getCenter(pill).dx;
    final target = tester.getCenter(favoritesTab).dx;
    Focus.of(tester.element(favoriteGlyph)).requestFocus();
    await tester.pump();
    await tester.sendKeyEvent(LogicalKeyboardKey.enter);
    await tester.pump();
    expect(gFFI.peerTabModel.currentTab, 1);
    expect(tester.getCenter(pill).dx, left);
    await tester.pump(const Duration(milliseconds: 50));
    expect(tester.getCenter(pill).dx, greaterThan(left));
    expect(tester.getCenter(pill).dx, lessThan(target));
    await tester.pumpAndSettle();
    expect(tester.getCenter(pill), tester.getCenter(favoritesTab));
    expect(
        tester
            .getSemantics(favoriteSemantics)
            .hasFlag(ui.SemanticsFlag.isSelected),
        isTrue);
    handle.dispose();
    expect(find.text('MacBook'), findsOneWidget);
    expect(find.text('Home-PC'), findsNothing);
    await tester.tap(find.byTooltip('More'));
    await tester.pumpAndSettle();
    expect(find.text('Sort by'), findsOneWidget);
    await tester.tap(find.text('Remote Host'));
    await tester.pumpAndSettle();
    expect(peerSort.value, PeerSortType.remoteHost);
    await tester.tap(find.byKey(const ValueKey('peer-filter-item-0')));
    await tester.pumpAndSettle();
    expect(find.text('Home-PC'), findsOneWidget);
    final recent = find.byKey(const ValueKey('peer-filter-item-0'));
    final originalOrder =
        gFFI.peerTabModel.visibleEnabledOrderedIndexs.toList();
    final drag = await tester.startGesture(tester.getCenter(favoritesTab),
        kind: PointerDeviceKind.mouse);
    await tester.pump(const Duration(milliseconds: 200));
    await drag.moveBy(const Offset(-15, 0));
    await tester.pump(const Duration(milliseconds: 50));
    await drag.moveBy(const Offset(-35, 0));
    await tester.pump(const Duration(milliseconds: 250));
    await drag.up();
    await tester.pumpAndSettle();
    expect(gFFI.peerTabModel.visibleEnabledOrderedIndexs, [1, 0, 2]);
    expect(gFFI.peerTabModel.currentTab, 0);
    expect(tester.getCenter(pill), tester.getCenter(recent));
    gFFI.peerTabModel.reorder(0, 2);
    await tester.pumpAndSettle();
    expect(gFFI.peerTabModel.visibleEnabledOrderedIndexs, originalOrder);
    final cancelled = await tester.startGesture(tester.getCenter(favoritesTab),
        kind: PointerDeviceKind.mouse);
    await cancelled.moveBy(const Offset(-15, 0));
    await tester.pump(const Duration(milliseconds: 50));
    await cancelled.moveBy(const Offset(-25, 0));
    await tester.pump(const Duration(milliseconds: 100));
    await cancelled.cancel();
    await tester.pumpAndSettle();
    expect(gFFI.peerTabModel.visibleEnabledOrderedIndexs, originalOrder);
    expect(
        tester
            .widget<Opacity>(
                find.ancestor(of: pill, matching: find.byType(Opacity)).first)
            .opacity,
        1);
    // Retarget the same pill before it reaches its previous destination.
    await tester.tap(favoritesTab);
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 40));
    final middle = tester.getCenter(pill).dx;
    await tester.tap(recent);
    await tester.pump();
    expect(tester.getCenter(pill).dx, closeTo(middle, 1));
    await tester.pumpAndSettle();
    expect(tester.getCenter(pill), tester.getCenter(recent));
    tester.platformDispatcher.accessibilityFeaturesTestValue =
        const FakeAccessibilityFeatures(disableAnimations: true);
    addTearDown(tester.platformDispatcher.clearAccessibilityFeaturesTestValue);
    await tester.pumpAndSettle();
    await tester.tap(favoritesTab);
    await tester.pump();
    expect(tester.getCenter(pill), tester.getCenter(favoritesTab));
    await tester.tap(recent);
    await tester.pump();
    expect(tester.getCenter(pill), tester.getCenter(recent));
    tester.platformDispatcher.clearAccessibilityFeaturesTestValue();
    await tester.pumpAndSettle();
    for (final width in [390.0, 320.0]) {
      stateGlobal.isPortrait.value = true;
      tester.view.physicalSize = Size(width, 640);
      await tester.pumpAndSettle();
      expect(find.text('Home-PC'), findsOneWidget);
      expect(tester.takeException(), isNull);
      for (var i = 0; i < 3; i++) {
        final hit = find.byKey(ValueKey('peer-filter-item-$i'));
        expect(tester.getSize(hit).height, greaterThanOrEqualTo(48));
        expect(find.descendant(of: hit, matching: find.byType(Text)),
            findsNothing);
      }
      if (width == 390)
        await _optionalExport(
            tester, key, 'native-peer-tabs-mobile$variantSuffix.png');
    }
    await tester.pumpWidget(const SizedBox.shrink());
    await tester.pump(const Duration(milliseconds: 500));
    await tester.pumpAndSettle();
  },
      variant: TargetPlatformVariant({
        TargetPlatform.windows,
        TargetPlatform.macOS,
        TargetPlatform.linux
      }));

  testWidgets(
      'Android narrow device card scales text, preserves glyphs and has separate 48dp actions',
      (tester) async {
    final previousMobile = isMobile;
    final previousPortrait = stateGlobal.isPortrait.value;
    isMobile = true;
    stateGlobal.isPortrait.value = true;
    addTearDown(() {
      isMobile = previousMobile;
      stateGlobal.isPortrait.value = previousPortrait;
    });
    final binding = _PeerBinding();
    isTest = true;
    platformFFI.setBindingForTesting(binding);
    await initGlobalFFI();
    peerFavoriteIds.value = Set<String>.from(binding.favorites);
    final sample = _sample('864209731', 'Windows', 'A very long device name');
    tester.view.physicalSize = const Size(320, 640);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);
    for (final scale in [1.0, 1.3, 1.5, 2.0]) {
      await tester.pumpWidget(MaterialApp(
        theme: MyTheme.lightTheme,
        builder: (context, child) => MediaQuery(
            data: MediaQuery.of(context)
                .copyWith(textScaler: TextScaler.linear(scale)),
            child: child!),
        home: Scaffold(
            body: ChangeNotifierProvider.value(
          value: gFFI.peerTabModel,
          child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: 18),
              child: Column(children: [_testCard(sample)])),
        )),
      ));
      await tester.pumpAndSettle();
      final star = find.byType(IconButton);
      final more = find.byWidgetPredicate(
          (w) => w is ZZDeskIcon && w.glyph == ZZDeskGlyph.more);
      final moreHit =
          find.ancestor(of: more, matching: find.byType(InkWell)).first;
      final starRect = tester.getRect(star);
      final moreRect = tester.getRect(moreHit);
      expect(starRect.size, const Size(48, 48));
      expect(moreRect.size, const Size(48, 48));
      expect(starRect.right, lessThanOrEqualTo(moreRect.left));
      expect(tester.getSize(more), const Size(20, 20));
      final card = tester.getRect(find.byType(RecentPeerCard));
      expect(card.right - tester.getRect(more).right,
          inInclusiveRange(14.0, 18.0));
      final starNode = tester.getSemantics(star);
      expect(starNode.getSemanticsData().hasAction(ui.SemanticsAction.tap),
          isTrue);
      final moreNode = tester.getSemantics(moreHit);
      expect(moreNode.getSemanticsData().hasAction(ui.SemanticsAction.tap),
          isTrue);
      expect(find.text(sample.alias), findsOneWidget);
      expect(tester.takeException(), isNull);
      if (scale == 1.0) {
        // The expanded edge belongs to the independent favorite action.
        await tester.tapAt(Offset(starRect.left + 1, starRect.center.dy));
        await tester.pumpAndSettle();
        expect(binding.writes, 1);
        expect(binding.favorites, contains(sample.id));
        expect(tester.takeException(), isNull);
      }
    }
    await tester.pumpWidget(const SizedBox.shrink());
    await tester.pumpAndSettle();
  },
      variant: TargetPlatformVariant.only(TargetPlatform.android),
      semanticsEnabled: true);

  for (final desktop in [true, false]) {
    for (final dark in [false, true]) {
      final variant =
          '${desktop ? 'desktop' : 'mobile'}-${dark ? 'dark' : 'light'}';
      testWidgets('actual peer card $variant stable favourite and color',
          (tester) async {
        final binding = _PeerBinding();
        isTest = true;
        platformFFI.setBindingForTesting(binding);
        await initGlobalFFI();
        stateGlobal.isPortrait.value = !desktop;
        peerCardUiType.value = PeerUiType.grid;
        peerFavoriteIds.value = Set<String>.from(binding.favorites);
        tester.view.devicePixelRatio = 1;
        addTearDown(tester.view.resetDevicePixelRatio);
        addTearDown(tester.view.resetPhysicalSize);
        tester.view.physicalSize = Size(desktop ? 900 : 320, 640);
        final a = _sample(
            '864209731', 'Windows', 'Home-PC very long demo workstation');
        final b = _sample('512834902', 'Mac OS', 'MacBook');
        final key = GlobalKey();
        final base = dark ? MyTheme.darkTheme : MyTheme.lightTheme;
        final theme = _exportReview && Platform.isWindows
            ? base.copyWith(
                textTheme: base.textTheme.apply(fontFamily: 'ReviewSegoe'))
            : base;
        await tester.pumpWidget(MaterialApp(
          theme: theme,
          home: Scaffold(
              body: ChangeNotifierProvider.value(
            value: gFFI.peerTabModel,
            child: RepaintBoundary(
                key: key,
                child: ColoredBox(
                  color: theme.scaffoldBackgroundColor,
                  child: Padding(
                    padding: const EdgeInsets.all(18),
                    child: desktop
                        ? Row(children: [
                            Expanded(
                                child:
                                    SizedBox(height: 88, child: _testCard(a))),
                            const SizedBox(width: 12),
                            Expanded(
                                child:
                                    SizedBox(height: 88, child: _testCard(b))),
                          ])
                        : Column(children: [_testCard(a), _testCard(b)]),
                  ),
                )),
          )),
        ));
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
        expect(find.text(a.alias), findsOneWidget);
        expect(find.textContaining('\u00B7 Windows'), findsOneWidget);
        final hash = str2color(a.id + a.platform, 0x7f);
        final box = find.byWidgetPredicate((w) =>
            w is Container &&
            w.decoration is BoxDecoration &&
            (w.decoration as BoxDecoration).color == hash);
        expect(box, findsOneWidget);
        final firstCard = find.byType(RecentPeerCard).first;
        final cardRect = tester.getRect(firstCard);
        final more = find.descendant(
            of: firstCard,
            matching: find.byWidgetPredicate(
                (w) => w is ZZDeskIcon && w.glyph == ZZDeskGlyph.more));
        expect(more, findsOneWidget);
        final moreRect = tester.getRect(more);
        expect(cardRect.right - moreRect.right, inInclusiveRange(14.0, 18.0));
        final moreHit =
            find.ancestor(of: more, matching: find.byType(InkWell)).first;
        expect(tester.getSize(moreHit).width,
            greaterThanOrEqualTo(desktop ? 40 : 44));
        expect(tester.getSize(moreHit).height,
            greaterThanOrEqualTo(desktop ? 40 : 44));
        final quick = find.byTooltip('Add to Favorites').first;
        final oldRect = tester.getRect(quick);
        final quickButtonFinder =
            find.descendant(of: firstCard, matching: find.byType(IconButton));
        expect(quickButtonFinder, findsOneWidget);
        final quickButton = tester.widget<IconButton>(quickButtonFinder);
        expect(quickButton.hoverColor, Colors.transparent);
        final moreInks =
            find.ancestor(of: more, matching: find.byType(InkWell));
        expect(
            moreInks.evaluate().any(
                (e) => (e.widget as InkWell).hoverColor == Colors.transparent),
            isTrue);
        final initialStar = quickButton.icon as ZZDeskIcon;
        expect(initialStar.glyph, ZZDeskGlyph.star);
        expect(initialStar.size, 18);
        expect(initialStar.outlineColor, isNull);
        expect(initialStar.color,
            dark ? const Color(0xFFAAAAAA) : const Color(0xFF737373));
        await tester.tapAt(oldRect.center,
            kind: PointerDeviceKind.mouse, buttons: kSecondaryMouseButton);
        await tester.pumpAndSettle();
        await tester.dragFrom(oldRect.center, const Offset(-110, 0),
            kind: PointerDeviceKind.mouse);
        await tester.pumpAndSettle();
        expect(binding.writes, 0);
        await tester.tap(quick);
        await tester.pumpAndSettle();
        expect(binding.favorites, contains(a.id));
        expect(binding.writes, 1);
        final remove = find.byTooltip('Remove from Favorites').first;
        expect(tester.getRect(remove), oldRect);
        final selectedStar =
            tester.widget<IconButton>(quickButtonFinder).icon as ZZDeskIcon;
        expect(selectedStar.glyph, ZZDeskGlyph.starFilled);
        expect(selectedStar.size, initialStar.size);
        expect(selectedStar.color,
            dark ? const Color(0xFFFFC451) : const Color(0xFFF5A623));
        expect(
            selectedStar.outlineColor, dark ? isNull : const Color(0xFFAC6800));
        if (!dark) {
          // Contrast against the actual card surface, not the new workspace
          // which is behind the card and does not touch the star.
          final cardSurface = tester.widget<AnimatedContainer>(find
              .descendant(
                  of: firstCard, matching: find.byType(AnimatedContainer))
              .first);
          final color = (cardSurface.decoration as BoxDecoration).color!;
          final contrast = (color.computeLuminance() + 0.05) /
              (selectedStar.outlineColor!.computeLuminance() + 0.05);
          expect(contrast, greaterThanOrEqualTo(3));
          // The desktop click can hover-tint the surface. Compare the
          // original gold outline on unhovered card as well as the actual
          // currently visible contrast.
          final restingSurface = MyTheme.surface(tester.element(firstCard));
          final restingContrast = (restingSurface.computeLuminance() + 0.05) /
              (selectedStar.outlineColor!.computeLuminance() + 0.05);
          expect(restingContrast, closeTo(4.44, 0.15));
        }
        await _optionalExport(
            tester, key, 'native-peer-$variant-gold-outline.png');
        await tester.tap(remove);
        await tester.pumpAndSettle();
        expect(binding.favorites, isNot(contains(a.id)));
        expect(binding.favorites, contains(b.id));
        expect(binding.writes, 2);
        expect(tester.takeException(), isNull);
        await _optionalExport(tester, key, 'native-peer-$variant.png');
        await tester.pumpWidget(const SizedBox.shrink());
        await tester.pumpAndSettle();
      }, variant: TargetPlatformVariant.only(TargetPlatform.windows));
    }
  }
}
