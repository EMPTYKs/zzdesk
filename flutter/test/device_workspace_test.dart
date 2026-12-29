import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:provider/provider.dart';
import 'package:visibility_detector/visibility_detector.dart';
import 'package:zzdesk/common/widgets/brand_icon.dart';
import 'package:zzdesk/common/widgets/peer_card.dart';
import 'package:zzdesk/common/widgets/peer_tab_page.dart';
import 'package:zzdesk/common/widgets/peers_view.dart';
import 'package:zzdesk/models/state_model.dart';
import 'package:zzdesk/common.dart';
import 'package:zzdesk/common/widgets/device_workspace_dialog.dart';
import 'package:zzdesk/generated_bridge.dart';
import 'package:zzdesk/models/device_workspace_model.dart';
import 'package:zzdesk/models/platform_model.dart';

class _TranslationBinding extends Fake implements ZzdeskImpl {
  @override
  String translate(
          {required String name, required String locale, dynamic hint}) =>
      name;
}

class _WorkspaceBinding extends _TranslationBinding {
  final options = <String, String>{};
  final favorites = ['864209731'];

  @override
  String mainGetLocalOption({required String key, dynamic hint}) => '';
  @override
  String getLocalFlutterOption({required String k, dynamic hint}) =>
      options[k] ?? '';
  @override
  String mainGetBuildinOption({required String key, dynamic hint}) => 'Y';
  @override
  Future<List<String>> mainGetFav({dynamic hint}) async => favorites.toList();
  @override
  Future<bool> mainPeerHasPassword({required String id, dynamic hint}) async =>
      false;
  @override
  bool mainIsOptionFixed({required String key, dynamic hint}) => false;
  @override
  Future<void> setLocalFlutterOption(
          {required String k, required String v, dynamic hint}) async =>
      options[k] = v;
  @override
  Future<bool> mainIsUsingPublicServer({dynamic hint}) async => false;
  @override
  Future<void> queryOnlines({required List<String> ids, dynamic hint}) async {}
  @override
  Future<String> mainGetPeerOption(
          {required String id, required String key, dynamic hint}) async =>
      '';
  Future<void> _load(String event) async {
    await Future<void>.delayed(Duration.zero);
    await platformFFI.tryHandle({
      'name': event,
      'peers': jsonEncode([
        {'id': '864209731', 'alias': 'Test workstation', 'platform': 'Windows'},
        {'id': '512834902', 'alias': 'Laptop', 'platform': 'Mac OS'},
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

class _MemoryWorkspace {
  String raw = '';
  bool reject = false;
  int writes = 0;
  late final store = DeviceWorkspaceStore(
      read: () => raw,
      write: (encoded) async {
        writes++;
        if (!reject) raw = encoded;
      });
}

void main() {
  test('local groups retain exact IDs and do not serialize device credentials',
      () {
    final source = DeviceWorkspace.empty()
        .create('Work', ['864 209 731', 'host@server', '864 209 731']).create(
            'Home', ['host@server']);
    final restored = DeviceWorkspace.decode(source.encode());
    expect(restored.groups['Work'], {'864 209 731', 'host@server'});
    expect(restored.groups['Home'], {'host@server'});
    expect(jsonDecode(source.encode()), {
      'version': 1,
      'groups': [
        {
          'name': 'Work',
          'ids': ['864 209 731', 'host@server']
        },
        {
          'name': 'Home',
          'ids': ['host@server']
        },
      ],
    });
    final renamed = restored.rename('Work', 'Office');
    final removed = renamed.removeMember('Home', 'host@server');
    final deleted = removed.delete('Home');
    expect(deleted.groups, {
      'Office': {'864 209 731', 'host@server'}
    });
    expect(source.groups.length, 2);
    expect(() => source.create('work', []), throwsStateError);
    expect(() => source.create(' ', []), throwsStateError);
    expect(() => source.addMembers('Work', ['...']), throwsStateError);
  });

  test('serialized concurrent edits and rejected writes preserve prior groups',
      () async {
    final memory = _MemoryWorkspace();
    await Future.wait([
      memory.store.update((data) => data.create('Work', ['a'])),
      memory.store.update((data) => data.create('Home', ['b'])),
    ]);
    expect((await memory.store.load()).groups.keys, ['Work', 'Home']);
    final prior = memory.raw;
    memory.reject = true;
    await expectLater(
        memory.store.update((data) => data.delete('Work')), throwsStateError);
    expect(memory.raw, prior);
    memory.reject = false;
    await memory.store.update((data) => data.addMembers('Home', ['c']));
    expect((await memory.store.load()).groups['Home'], {'b', 'c'});
    memory.raw = 'malformed JSON';
    final writes = memory.writes;
    await expectLater(memory.store.update((data) => data.create('new', [])),
        throwsFormatException);
    expect(memory.writes, writes);
    expect(memory.raw, 'malformed JSON');
  });

  testWidgets(
      'native device workspace assign, create, rename, and quick access',
      (tester) async {
    isTest = true;
    platformFFI.setBindingForTesting(_TranslationBinding());
    final memory = _MemoryWorkspace();
    final directory = {'864209731': 'Test workstation', '512834902': 'Laptop'};
    tester.view.devicePixelRatio = 1;
    tester.view.physicalSize = const Size(390, 844);
    addTearDown(tester.view.resetDevicePixelRatio);
    addTearDown(tester.view.resetPhysicalSize);
    DeviceWorkspaceResult? result;
    Future<void> open({Iterable<String> addIds = const []}) async {
      await tester.pumpWidget(MaterialApp(
          theme: ThemeData.light(),
          home: Builder(
              builder: (context) => Scaffold(
                    body: TextButton(
                      onPressed: () async {
                        result = await showDialog<DeviceWorkspaceResult>(
                          context: context,
                          builder: (_) => DeviceWorkspaceDialog(
                              store: memory.store,
                              directory: directory,
                              addIds: addIds),
                        );
                      },
                      child: const Text('Open'),
                    ),
                  ))));
      await tester.tap(find.text('Open'));
      await tester.pumpAndSettle();
    }

    await open(addIds: directory.keys);
    await tester.tap(find.byKey(const ValueKey('workspace-create-group')));
    await tester.pumpAndSettle();
    await tester.enterText(
        find.byKey(const ValueKey('workspace-group-name')), 'Office');
    await tester.pump();
    await tester.tap(find.byKey(const ValueKey('workspace-save-name')));
    await tester.pumpAndSettle();
    expect(
        (await memory.store.load()).groups['Office'], directory.keys.toSet());
    expect(find.byType(DeviceWorkspaceDialog), findsNothing);
    expect(result?.assigned, isTrue);
    expect(
        (await memory.store.load()).groups['Office'], directory.keys.toSet());

    await open();
    await tester.tap(find.text('Office'));
    await tester.pumpAndSettle();
    expect(find.text('Test workstation'), findsOneWidget);
    expect(find.text('Laptop'), findsOneWidget);
    await tester.tap(find.text('Rename'));
    await tester.pumpAndSettle();
    await tester.enterText(
        find.byKey(const ValueKey('workspace-group-name')), 'Work');
    await tester.pump();
    await tester.tap(find.byKey(const ValueKey('workspace-save-name')));
    await tester.pumpAndSettle();
    expect((await memory.store.load()).groups['Work'], directory.keys.toSet());
    await tester.tap(find.byKey(const ValueKey('workspace-remove-512834902')));
    await tester.pumpAndSettle();
    expect(find.text('Laptop'), findsNothing);
    await tester.tap(find.text('Add devices'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Laptop'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Add'));
    await tester.pumpAndSettle();
    expect((await memory.store.load()).groups['Work'], directory.keys.toSet());
    await tester.tap(find.byKey(const ValueKey('workspace-remove-512834902')));
    await tester.pumpAndSettle();
    expect(find.text('Laptop'), findsNothing);
    await tester.tap(find.byKey(const ValueKey('workspace-device-864209731')));
    await tester.pumpAndSettle();
    expect(result?.connectId, '864209731');
    expect(result?.assigned, isFalse);
    expect((await memory.store.load()).groups['Work'], {'864209731'});
    expect(tester.takeException(), isNull);
  },
      variant: TargetPlatformVariant({
        TargetPlatform.android,
        TargetPlatform.iOS,
        TargetPlatform.windows,
        TargetPlatform.macOS,
      }));

  testWidgets('group deletion removes only membership and can be cancelled',
      (tester) async {
    isTest = true;
    platformFFI.setBindingForTesting(_TranslationBinding());
    final memory = _MemoryWorkspace();
    await memory.store.update((data) => data.create('Work', ['a']));
    await memory.store.update((data) => data.create('Home', ['a']));
    await tester.pumpWidget(MaterialApp(
        home: Scaffold(
      body: DeviceWorkspaceDialog(
          store: memory.store, directory: const {'a': 'A'}),
    )));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Work'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Delete group'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect((await memory.store.load()).groups['Work'], {'a'});
    await tester.tap(find.text('Delete group'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Delete'));
    await tester.pumpAndSettle();
    expect((await memory.store.load()).groups, {
      'Home': {'a'}
    });
    expect(tester.takeException(), isNull);
  });

  testWidgets(
      'actual device list More and device context menu assign without changing favorites',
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
    final binding = _WorkspaceBinding();
    isTest = true;
    platformFFI.setBindingForTesting(binding);
    await initGlobalFFI();
    peerFavoriteIds.value = binding.favorites.toSet();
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
          child: const PeerTabPage(mobileHome: true, bottomSearch: true),
        ),
      ),
    ));
    await tester.pumpAndSettle();
    final header = find.byKey(const ValueKey('mobile-device-header'));
    final more = find.descendant(
        of: header,
        matching: find.byWidgetPredicate(
            (w) => w is ZZDeskIcon && w.glyph == ZZDeskGlyph.more));
    await tester.tap(more);
    await tester.pumpAndSettle();
    expect(find.text('Device groups'), findsOneWidget);
    await tester.tap(find.text('Device groups'));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const ValueKey('workspace-create-group')));
    await tester.pumpAndSettle();
    await tester.enterText(
        find.byKey(const ValueKey('workspace-group-name')), 'Office');
    await tester.pump();
    await tester.tap(find.byKey(const ValueKey('workspace-save-name')));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Close'));
    await tester.pumpAndSettle();

    final row = find.ancestor(
        of: find.text('Test workstation'),
        matching: find.byWidgetPredicate((w) => w is BasePeerCard));
    final deviceMore = find.descendant(
        of: row,
        matching: find.byWidgetPredicate(
            (w) => w is ZZDeskIcon && w.glyph == ZZDeskGlyph.more));
    await tester.tap(deviceMore);
    await tester.pumpAndSettle();
    expect(find.text('Add to device group'), findsOneWidget);
    await tester.tap(find.text('Add to device group'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Office'));
    await tester.pumpAndSettle();
    final workspace = DeviceWorkspace.decode(
        binding.options[DeviceWorkspaceStore.optionKey] ?? '');
    expect(workspace.groups['Office'], {'864209731'});
    expect(binding.favorites, ['864209731']);
    expect(find.text('Test workstation'), findsOneWidget);
    expect(find.byKey(const ValueKey('peer-filter-item-0')), findsOneWidget);
    expect(find.byKey(const ValueKey('peer-filter-item-1')), findsOneWidget);
    expect(find.byKey(const ValueKey('peer-filter-item-2')), findsOneWidget);
    expect(tester.takeException(), isNull);
    await tester.pumpWidget(const SizedBox.shrink());
    await tester.pump(const Duration(seconds: 5));
  }, variant: TargetPlatformVariant.only(TargetPlatform.android));
}
