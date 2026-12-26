import 'dart:io';
import 'dart:ui' as ui;
import 'package:flutter/material.dart';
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
import 'package:zzdesk/models/platform_model.dart';
import 'package:zzdesk/models/state_model.dart';

class _PeerBinding extends Fake implements ZzdeskImpl {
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
      name;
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
  });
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
    final theme = _exportReview && Platform.isWindows
        ? MyTheme.lightTheme.copyWith(
            textTheme:
                MyTheme.lightTheme.textTheme.apply(fontFamily: 'ReviewSegoe'))
        : MyTheme.lightTheme;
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
    expect(tester.takeException(), isNull);
    await _optionalExport(tester, key, 'native-peer-tabs-desktop.png');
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
    final favoritesTab = find.text('Favorites');
    final normalColor = tester.widget<Text>(favoritesTab).style?.color;
    final mouse = await tester.createGesture(kind: PointerDeviceKind.mouse);
    await mouse.addPointer(location: tester.getCenter(favoritesTab));
    await tester.pump(const Duration(seconds: 2));
    expect(find.text('Favorites'), findsOneWidget);
    expect(tester.widget<Text>(favoritesTab).style?.color, normalColor);
    final redundantHint =
        find.ancestor(of: favoritesTab, matching: find.byType(Tooltip));
    expect(redundantHint, findsNothing);
    await mouse.removePointer();
    await tester.tap(favoritesTab);
    await tester.pumpAndSettle();
    expect(find.text('MacBook'), findsOneWidget);
    expect(find.text('Home-PC'), findsNothing);
    await tester.tap(find.byTooltip('More'));
    await tester.pumpAndSettle();
    expect(find.text('Sort by'), findsOneWidget);
    await tester.tap(find.text('Remote Host'));
    await tester.pumpAndSettle();
    expect(peerSort.value, PeerSortType.remoteHost);
    await tester.tap(find.text('Recent sessions'));
    await tester.pumpAndSettle();
    expect(find.text('Home-PC'), findsOneWidget);
    for (final width in [390.0, 320.0]) {
      stateGlobal.isPortrait.value = true;
      tester.view.physicalSize = Size(width, 640);
      await tester.pumpAndSettle();
      expect(find.text('Home-PC'), findsOneWidget);
      expect(tester.takeException(), isNull);
      if (width == 390)
        await _optionalExport(tester, key, 'native-peer-tabs-mobile.png');
    }
    await tester.pumpWidget(const SizedBox.shrink());
    await tester.pump(const Duration(milliseconds: 500));
    await tester.pumpAndSettle();
  }, variant: TargetPlatformVariant.only(TargetPlatform.windows));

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
            dark ? const Color(0xFFA8AFBD) : const Color(0xFF687384));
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
          final contrast =
              (theme.scaffoldBackgroundColor.computeLuminance() + 0.05) /
                  (selectedStar.outlineColor!.computeLuminance() + 0.05);
          expect(contrast, greaterThanOrEqualTo(3));
          expect(contrast, closeTo(4.44, 0.15));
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
