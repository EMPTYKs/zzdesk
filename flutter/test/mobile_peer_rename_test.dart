import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:provider/provider.dart';
import 'package:visibility_detector/visibility_detector.dart';
import 'package:zzdesk/common.dart';
import 'package:zzdesk/common/widgets/brand_icon.dart';
import 'package:zzdesk/common/widgets/peer_card.dart';
import 'package:zzdesk/common/widgets/peer_tab_page.dart';
import 'package:zzdesk/common/widgets/peers_view.dart';
import 'package:zzdesk/generated_bridge.dart';
import 'package:zzdesk/models/peer_model.dart';
import 'package:zzdesk/models/platform_model.dart';
import 'package:zzdesk/models/state_model.dart';

// All names and identifiers are fictional. The three loaders use the native
// event payload shape and one persistent alias map, just like the local store.
class _RenameBinding extends Fake implements ZzdeskImpl {
  static const id = '864209731';
  static const otherId = '512834902';
  final aliases = <String, String>{id: 'Test device', otherId: 'Other device'};
  final writes = <MapEntry<String, String>>[];
  final loads = <String>[];
  bool rejectWrite = false;
  bool rejectFavoriteRefresh = false;

  @override
  String mainGetLocalOption({required String key, dynamic hint}) => '';
  @override
  String getLocalFlutterOption({required String k, dynamic hint}) => '';
  @override
  String mainGetBuildinOption({required String key, dynamic hint}) => 'Y';
  @override
  String translate(
          {required String name, required String locale, dynamic hint}) =>
      name;
  @override
  Future<List<String>> mainGetFav({dynamic hint}) async => [id, otherId];
  @override
  Future<bool> mainPeerHasPassword({required String id, dynamic hint}) async =>
      false;
  @override
  bool mainIsOptionFixed({required String key, dynamic hint}) => false;
  @override
  Future<void> setLocalFlutterOption(
      {required String k, required String v, dynamic hint}) async {}
  @override
  Future<bool> mainIsUsingPublicServer({dynamic hint}) async => false;
  @override
  Future<void> queryOnlines({required List<String> ids, dynamic hint}) async {}
  @override
  Future<String> mainGetPeerOption(
          {required String id, required String key, dynamic hint}) async =>
      key == 'alias' ? aliases[id] ?? '' : '';
  @override
  Future<void> mainSetPeerAlias(
      {required String id, required String alias, dynamic hint}) async {
    writes.add(MapEntry(id, alias));
    if (!rejectWrite) aliases[id] = alias;
  }

  Future<void> _load(String event) async {
    loads.add(event);
    if (event == LoadEvent.favorite && rejectFavoriteRefresh) {
      throw StateError('Injected fixture refresh failure');
    }
    await Future<void>.delayed(Duration.zero);
    await platformFFI.tryHandle({
      'name': event,
      'peers': jsonEncode([
        {
          'id': id,
          'alias': aliases[id],
          'platform': 'Windows',
          'username': 'demo',
          'hostname': 'test-workstation'
        },
        {
          'id': otherId,
          'alias': aliases[otherId],
          'platform': 'Mac OS',
          'username': 'demo',
          'hostname': 'test-laptop'
        },
      ]),
    });
  }

  @override
  Future<void> mainLoadRecentPeers({dynamic hint}) => _load(LoadEvent.recent);
  @override
  Future<void> mainLoadFavPeers({dynamic hint}) => _load(LoadEvent.favorite);
  @override
  Future<void> mainLoadLanPeers({dynamic hint}) => _load(LoadEvent.lan);
  @override
  Future<void> mainDiscover({dynamic hint}) async {}
}

void main() {
  testWidgets(
      'mobile device More rename persists in recent, favorites, and LAN',
      (tester) async {
    final previousMobile = isMobile;
    final previousPortrait = stateGlobal.isPortrait.value;
    final previousInterval =
        VisibilityDetectorController.instance.updateInterval;
    isMobile = true;
    stateGlobal.isPortrait.value = true;
    VisibilityDetectorController.instance.updateInterval = Duration.zero;
    addTearDown(() {
      isMobile = previousMobile;
      stateGlobal.isPortrait.value = previousPortrait;
      VisibilityDetectorController.instance.updateInterval = previousInterval;
    });
    final binding = _RenameBinding();
    isTest = true;
    platformFFI.setBindingForTesting(binding);
    await initGlobalFFI();
    peerFavoriteIds.value = {_RenameBinding.id, _RenameBinding.otherId};
    tester.view.devicePixelRatio = 1;
    tester.view.physicalSize = const Size(390, 844);
    addTearDown(tester.view.resetDevicePixelRatio);
    addTearDown(tester.view.resetPhysicalSize);
    await tester.pumpWidget(MaterialApp(
      navigatorKey: globalKey,
      theme: MyTheme.lightTheme,
      home: Scaffold(
        body: ChangeNotifierProvider.value(
          value: gFFI.peerTabModel,
          child: const PeerTabPage(),
        ),
      ),
    ));
    await tester.pumpAndSettle();

    Future<void> rename(String oldName, String newName,
        {bool cancel = false, String expectedToast = 'Successful'}) async {
      final row = find.ancestor(
          of: find.text(oldName),
          matching: find.byWidgetPredicate((w) => w is BasePeerCard));
      expect(row, findsOneWidget);
      final more = find.descendant(
          of: row,
          matching: find.byWidgetPredicate(
              (w) => w is ZZDeskIcon && w.glyph == ZZDeskGlyph.more));
      expect(more, findsOneWidget);
      final moreHit =
          find.ancestor(of: more, matching: find.byType(InkWell)).first;
      final moreRect = tester.getRect(moreHit);
      expect(moreRect.size, const Size(48, 48));
      final button =
          find.descendant(of: row, matching: find.byType(IconButton));
      expect(button, findsOneWidget);
      expect(tester.getSize(button), const Size(48, 48));
      expect(tester.getRect(button).right, lessThanOrEqualTo(moreRect.left));
      // Tap the leftmost edge of the expanded More target, not its glyph.
      await tester.tapAt(Offset(moreRect.left + 1, moreRect.center.dy));
      await tester.pumpAndSettle();
      expect(find.text('Rename'), findsOneWidget);
      final favoriteMenuRow = find.ancestor(
          of: find.text('Remove from Favorites'), matching: find.byType(Row));
      final favoriteMenuGlyph = find.descendant(
          of: favoriteMenuRow,
          matching: find.byWidgetPredicate(
              (w) => w is ZZDeskIcon && w.glyph == ZZDeskGlyph.starFilled));
      expect(favoriteMenuGlyph, findsOneWidget);
      final menuStar = tester.widget<ZZDeskIcon>(favoriteMenuGlyph);
      expect(menuStar.color, const Color(0xFFF5A623));
      expect(menuStar.outlineColor, const Color(0xFFAC6800));
      expect(menuStar.size, 18);
      await tester.tap(find.text('Rename'));
      await tester.pumpAndSettle();
      final field = find.byType(TextFormField);
      expect(field, findsOneWidget);
      expect(tester.widget<TextFormField>(field).controller!.text, oldName);
      await tester.enterText(field, newName);
      await tester.tap(find.text(cancel ? 'Cancel' : 'OK'));
      await tester.pumpAndSettle();
      if (cancel) {
        expect(find.text('Successful'), findsNothing);
      } else {
        expect(find.text(expectedToast), findsOneWidget);
        if (expectedToast != 'Successful') {
          expect(find.text('Successful'), findsNothing);
        }
      }
      // Toast uses a bounded timer; clear it before switching tabs.
      await tester.pump(const Duration(seconds: 4));
      await tester.pumpAndSettle();
    }

    void checkModels(String alias) {
      for (final model in [
        gFFI.recentPeersModel,
        gFFI.favoritePeersModel,
        gFFI.lanPeersModel,
      ]) {
        final peer = model.peers.singleWhere((p) => p.id == _RenameBinding.id);
        expect(peer.alias, alias);
        expect(peer.platform, 'Windows');
        expect(
            model.peers
                .singleWhere((p) => p.id == _RenameBinding.otherId)
                .alias,
            'Other device');
      }
    }

    expect(find.text('Test device'), findsOneWidget);
    await rename('Test device', '\u8bbe\u5907\u7532');
    expect(binding.writes.single.key, _RenameBinding.id);
    expect(binding.writes.single.value, '\u8bbe\u5907\u7532');
    expect(find.text('\u8bbe\u5907\u7532'), findsOneWidget);
    checkModels('\u8bbe\u5907\u7532');

    await tester.tap(find.byKey(const ValueKey('peer-filter-item-1')));
    await tester.pumpAndSettle();
    expect(find.text('\u8bbe\u5907\u7532'), findsOneWidget);
    await rename('\u8bbe\u5907\u7532', 'Rename canceled', cancel: true);
    expect(binding.writes, hasLength(1));
    await rename('\u8bbe\u5907\u7532', 'English alias');
    expect(find.text('English alias'), findsOneWidget);
    checkModels('English alias');

    expect(find.byKey(const ValueKey('peer-filter-item-2')), findsOneWidget);
    await tester.tap(find.byKey(const ValueKey('peer-filter-item-2')));
    await tester.pumpAndSettle();
    expect(find.text('English alias'), findsOneWidget);
    await rename('English alias', 'Local LAN alias');
    checkModels('Local LAN alias');
    expect(binding.writes, hasLength(3));
    expect(binding.writes.every((w) => w.key == _RenameBinding.id), isTrue);
    expect(find.text('Local LAN alias'), findsOneWidget);
    expect(find.text('Other device'), findsOneWidget);

    // Native setter has no success return: a failed persisted read must not
    // claim success or overwrite another device.
    binding.rejectWrite = true;
    await rename('Local LAN alias', 'Rejected alias',
        expectedToast: "Couldn't rename device. Please try again.");
    checkModels('Local LAN alias');
    expect(find.text('Local LAN alias'), findsOneWidget);
    expect(find.text('Rejected alias'), findsNothing);
    binding.rejectWrite = false;
    binding.rejectFavoriteRefresh = true;
    await rename('Local LAN alias', 'Saved name',
        expectedToast: 'Name saved. Reopen the device list to refresh.');
    expect(binding.aliases[_RenameBinding.id], 'Saved name');
    binding.rejectFavoriteRefresh = false;
    await tester.tap(find.byKey(const ValueKey('peer-filter-item-1')));
    await tester.pumpAndSettle();
    expect(find.text('Saved name'), findsOneWidget);
    checkModels('Saved name');
    expect(tester.takeException(), isNull);
    await tester.pumpWidget(const SizedBox.shrink());
    await tester.pump(const Duration(seconds: 5));
  }, variant: TargetPlatformVariant.only(TargetPlatform.android));
}
