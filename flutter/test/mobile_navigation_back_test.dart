import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/cupertino.dart';
import 'package:flutter/material.dart';
import 'package:zzdesk/common/widgets/app_design.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:settings_ui/settings_ui.dart';
import 'package:get/get.dart';
import 'package:zzdesk/generated_bridge.dart';
import 'package:zzdesk/models/file_model.dart';
import 'package:zzdesk/models/platform_model.dart';
import 'package:zzdesk/common.dart';
import 'package:zzdesk/common/widgets/brand_icon.dart';
import 'package:zzdesk/mobile/pages/file_manager_page.dart';
import 'package:zzdesk/mobile/pages/home_page.dart';
import 'package:zzdesk/mobile/pages/settings_page.dart';

const homeItems = [
  BottomNavigationBarItem(
      icon: ZZDeskIcon(ZZDeskGlyph.connection), label: 'Connect'),
  BottomNavigationBarItem(
      icon: ZZDeskIcon(ZZDeskGlyph.share), label: 'Share screen'),
  BottomNavigationBarItem(
      icon: ZZDeskIcon(ZZDeskGlyph.settings), label: 'Settings'),
];

List<BottomNavigationBarItem> itemsFor(TargetPlatform platform) => [
      homeItems.first,
      if (platform == TargetPlatform.android) homeItems[1],
      homeItems.last,
    ];

class _FileTextBinding extends Fake implements ZzdeskImpl {
  @override
  String translate(
          {required String name, required String locale, dynamic hint}) =>
      name;
}

class _VisualFileController extends Fake implements FileController {
  static const samplePath = '/sample/long-folder-name/another-extended-folder/'
      'example-directory/long-document-storage/project-archive/subfolder';
  @override
  final bool isLocal = true;
  @override
  final directory = (FileDirectory()
        ..path = samplePath
        ..entries = [
          Entry()
            ..name = 'A long example document filename.pdf'
            ..size = 1024
        ])
      .obs;
  @override
  final options = DirectoryOptions(home: '/sample').obs;
  @override
  final selectedItems = SelectedItems(isLocal: true);
  @override
  bool sortAscending = true;
  @override
  String get shortPath => samplePath;
  @override
  final sortBy = SortBy.name.obs;
}

void main() {
  final output = Platform.environment['ZZDESK_VISUAL_QA_DIR'];
  final fontPath = Platform.environment['ZZDESK_VISUAL_QA_FONT'];
  var fontLoaded = false;

  setUpAll(() async {
    if (output != null && fontPath != null && File(fontPath).existsSync()) {
      // Windows fixtures have no San Francisco system aliases. Load the
      // caller-provided QA font only for optional capture, never production.
      final bytes = File(fontPath).readAsBytesSync();
      for (final family in [
        'VisualQA',
        'CupertinoSystemText',
        'CupertinoSystemDisplay'
      ]) {
        final loader = FontLoader(family);
        loader.addFont(Future.value(ByteData.sublistView(bytes)));
        await loader.load();
      }
      fontLoaded = true;
    }
  });

  ThemeData reviewTheme({bool dark = false}) {
    final theme = dark ? MyTheme.darkTheme : MyTheme.lightTheme;
    return fontLoaded
        ? theme.copyWith(
            textTheme: theme.textTheme.apply(fontFamily: 'VisualQA'),
            primaryTextTheme:
                theme.primaryTextTheme.apply(fontFamily: 'VisualQA'),
          )
        : theme;
  }

  Future<void> saveReview(
      WidgetTester tester, GlobalKey key, String name) async {
    if (output == null) return;
    await tester.runAsync(() async {
      final boundary =
          key.currentContext!.findRenderObject() as RenderRepaintBoundary;
      final image = await boundary.toImage(pixelRatio: 1);
      try {
        final png = await image.toByteData(format: ui.ImageByteFormat.png);
        await Directory(output).create(recursive: true);
        await File('$output/$name').writeAsBytes(png!.buffer.asUint8List());
      } finally {
        image.dispose();
      }
    });
  }

  for (final platform in [TargetPlatform.android, TargetPlatform.iOS]) {
    testWidgets(
        'Titleless connection header retains native inset, accessibility and supplied scan action',
        (tester) async {
      tester.view.devicePixelRatio = 1;
      tester.view.physicalSize = const Size(390, 844);
      final top = platform == TargetPlatform.iOS ? 44.0 : 24.0;
      tester.view.padding = FakeViewPadding(top: top);
      tester.view.viewPadding = tester.view.padding;
      addTearDown(tester.view.reset);
      final semantics = tester.ensureSemantics();
      var scans = 0;
      await tester.pumpWidget(MaterialApp(
        theme: ThemeData(platform: platform),
        home: MobileHomeShell(
          title: const MobileHomeBrandTitle(name: 'Control Remote Desktop'),
          items: itemsFor(platform),
          currentIndex: 0,
          isConnection: true,
          onSelect: (_) {},
          isSettings: false,
          appBarActions: [
            IconButton(
                key: const ValueKey('test-connection-scan'),
                tooltip: 'Scan',
                onPressed: () => scans++,
                icon: const ZZDeskIcon(ZZDeskGlyph.scan))
          ],
          body: const Text('Connection body'),
        ),
      ));
      await tester.pumpAndSettle();
      final header = find.byKey(const ValueKey('mobile-connection-header'));
      final scan = find.byKey(const ValueKey('test-connection-scan'));
      expect(find.text('Control Remote Desktop'), findsNothing);
      expect(find.bySemanticsLabel('Control Remote Desktop'), findsOneWidget);
      expect(tester.getSize(header).height, top + 48);
      expect(tester.getRect(scan).top, greaterThanOrEqualTo(top));
      expect(tester.getSize(scan).height, greaterThanOrEqualTo(44));
      await tester.tap(scan);
      await tester.pumpAndSettle();
      expect(scans, 1);
      semantics.dispose();
      expect(tester.takeException(), isNull);
    });

    testWidgets(
        'Icon-only pill slides without delaying selection, coalesces rapid taps and respects reduced motion',
        (tester) async {
      await tester.binding.setSurfaceSize(const Size(390, 844));
      addTearDown(() => tester.binding.setSurfaceSize(null));
      var index = 0;
      var reduceMotion = false;
      late StateSetter update;
      await tester.pumpWidget(MaterialApp(
        theme: ThemeData(platform: TargetPlatform.android),
        home: StatefulBuilder(builder: (context, setState) {
          update = setState;
          return MediaQuery(
            data: MediaQuery.of(context)
                .copyWith(disableAnimations: reduceMotion),
            child: Scaffold(
                body: Text('Page $index'),
                bottomNavigationBar: MobileHomeNavigation(
                  items: homeItems,
                  currentIndex: index,
                  onTap: (i) => setState(() => index = i),
                )),
          );
        }),
      ));
      await tester.pumpAndSettle();
      final pill = find.byKey(const ValueKey('mobile-home-tab-indicator'));
      Finder tab(int i) => find.byKey(ValueKey('mobile-home-tab-item-$i'));
      final left = tester.getCenter(tab(0)).dx;
      final right = tester.getCenter(tab(2)).dx;
      expect(tester.getCenter(pill).dx, left);
      await tester.tap(tab(2));
      await tester.pump();
      expect(find.text('Page 2'), findsOneWidget);
      expect(tester.getCenter(pill).dx, left);
      await tester.pump(const Duration(milliseconds: 60));
      expect(tester.getCenter(pill).dx, greaterThan(left));
      expect(tester.getCenter(pill).dx, lessThan(right));
      final middle = tester.getCenter(pill).dx;
      await tester.tap(tab(1));
      await tester.pump();
      expect(find.text('Page 1'), findsOneWidget);
      expect(tester.getCenter(pill).dx, closeTo(middle, 1));
      await tester.pumpAndSettle();
      expect(tester.getCenter(pill), tester.getCenter(tab(1)));
      expect(
          tester
              .widget<ZZDeskIcon>(find.descendant(
                  of: tab(1), matching: find.byType(ZZDeskIcon)))
              .glyph,
          ZZDeskGlyph.shareActive);
      expect(
          tester
              .widget<ZZDeskIcon>(find.descendant(
                  of: tab(0), matching: find.byType(ZZDeskIcon)))
              .glyph,
          ZZDeskGlyph.connection);
      await tester.tap(tab(0));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 60));
      await tester.tap(tab(2));
      await tester.pumpAndSettle();
      expect(tester.getCenter(pill), tester.getCenter(tab(2)));
      update(() => reduceMotion = true);
      await tester.pumpAndSettle();
      await tester.tap(tab(0));
      await tester.pump();
      expect(tester.getCenter(pill), tester.getCenter(tab(0)));
      for (var i = 0; i < 3; i++) {
        expect(find.descendant(of: tab(i), matching: find.byType(Text)),
            findsNothing);
      }
      expect(tester.takeException(), isNull);
    });

    testWidgets(
        'Floating mobile tabs expose selected semantics and keyboard activation',
        (tester) async {
      final semantics = tester.ensureSemantics();
      await tester.binding.setSurfaceSize(const Size(390, 844));
      addTearDown(() => tester.binding.setSurfaceSize(null));
      var selected = 0;
      var taps = 0;
      await tester.pumpWidget(MaterialApp(
        theme: ThemeData(platform: TargetPlatform.android),
        home: StatefulBuilder(
            builder: (context, setState) => Scaffold(
                  bottomNavigationBar: MobileHomeNavigation(
                    items: homeItems,
                    currentIndex: selected,
                    onTap: (i) => setState(() {
                      selected = i;
                      taps++;
                    }),
                  ),
                  body: const SizedBox.expand(),
                )),
      ));
      await tester.pumpAndSettle();
      final connect = find.bySemanticsLabel('Connect');
      final share = find.bySemanticsLabel('Share screen');
      expect(connect, findsOneWidget);
      expect(share, findsOneWidget);
      expect(tester.getSemantics(connect).hasFlag(ui.SemanticsFlag.isSelected),
          isTrue);
      expect(
          tester
              .getSemantics(connect)
              .getSemanticsData()
              .hasAction(ui.SemanticsAction.tap),
          isTrue);
      expect(tester.getSemantics(share).hasFlag(ui.SemanticsFlag.isSelected),
          isFalse);
      await tester.sendKeyEvent(LogicalKeyboardKey.tab);
      await tester.sendKeyEvent(LogicalKeyboardKey.tab);
      await tester.sendKeyEvent(LogicalKeyboardKey.enter);
      await tester.pumpAndSettle();
      expect(selected, 1);
      expect(taps, 1);
      expect(tester.getSemantics(share).hasFlag(ui.SemanticsFlag.isSelected),
          isTrue);
      await tester.tap(find.byKey(const ValueKey('mobile-home-tab-item-2')));
      await tester.pumpAndSettle();
      expect(selected, 2);
      expect(taps, 2);
      expect(tester.takeException(), isNull);
      semantics.dispose();
    });

    testWidgets('$platform Home Back returns to first tab before leaving route',
        (tester) async {
      await tester.binding.setSurfaceSize(const Size(390, 844));
      addTearDown(() => tester.binding.setSurfaceSize(null));
      final nav = GlobalKey<NavigatorState>();
      var index = 0;
      var selections = 0;
      await tester.pumpWidget(MaterialApp(
        theme: ThemeData(platform: platform),
        navigatorKey: nav,
        home: const Scaffold(body: Text('Previous route')),
      ));
      nav.currentState!.push(MaterialPageRoute<void>(builder: (_) {
        return StatefulBuilder(builder: (_, setState) {
          return MobileHomeShell(
            title: const MobileHomeBrandTitle(name: 'ZZDesk'),
            items: itemsFor(platform),
            currentIndex: index,
            onSelect: (value) => setState(() {
              index = value;
              selections++;
            }),
            isSettings: index == itemsFor(platform).length - 1,
            body: Text('Tab $index content'),
          );
        });
      }));
      await tester.pumpAndSettle();
      expect(find.text('Tab 0 content'), findsOneWidget);
      expect(find.byType(MobileFloatingTabBar), findsOneWidget);
      expect(
          tester
              .widget<PopScope>(
                  find.byWidgetPredicate((widget) => widget is PopScope))
              .canPop,
          isTrue);
      await tester.tap(find.byKey(
          ValueKey('mobile-home-tab-item-${itemsFor(platform).length - 1}')));
      await tester.pumpAndSettle();
      expect(find.text('Tab ${itemsFor(platform).length - 1} content'),
          findsOneWidget);
      expect(
          tester
              .widget<PopScope>(
                  find.byWidgetPredicate((widget) => widget is PopScope))
              .canPop,
          isFalse);
      expect(await nav.currentState!.maybePop(), isTrue);
      await tester.pumpAndSettle();
      expect(find.text('Tab 0 content'), findsOneWidget);
      expect(index, 0);
      expect(selections, 2);
      expect(nav.currentState!.canPop(), isTrue);
      expect(
          tester
              .widget<PopScope>(
                  find.byWidgetPredicate((widget) => widget is PopScope))
              .canPop,
          isTrue);
      expect(await nav.currentState!.maybePop(), isTrue);
      await tester.pumpAndSettle();
      expect(find.text('Previous route'), findsOneWidget);
      expect(selections, 2);
      expect(tester.takeException(), isNull);
    });
  }

  testWidgets(
      'File Back cancels selection before directory history; explicit confirmation alone exits',
      (tester) async {
    final nav = GlobalKey<NavigatorState>();
    var selected = true;
    var history = 1;
    var cancels = 0;
    var backCalls = 0;
    var approvedCloses = 0;
    await tester.pumpWidget(MaterialApp(
        navigatorKey: nav, home: const Scaffold(body: Text('Previous route'))));
    nav.currentState!.push(MaterialPageRoute<void>(builder: (context) {
      return StatefulBuilder(builder: (context, setState) {
        return FileManagerBackScope(
          hasSelection: () => selected,
          cancelSelection: () => setState(() {
            selected = false;
            cancels++;
          }),
          goBack: () => setState(() {
            backCalls++;
            if (history > 0) history--;
          }),
          child: Scaffold(
              body: Column(children: [
            Text(selected ? 'Selection active' : 'Selection cleared'),
            Text('Directory history $history'),
            TextButton(
                onPressed: () async {
                  final confirmed = await showDialog<bool>(
                      context: context,
                      builder: (dialogContext) => AlertDialog(
                            title: const Text('Confirm connection close'),
                            actions: [
                              TextButton(
                                  onPressed: () =>
                                      Navigator.pop(dialogContext, false),
                                  child: const Text('Cancel')),
                              TextButton(
                                  onPressed: () =>
                                      Navigator.pop(dialogContext, true),
                                  child: const Text('Confirm')),
                            ],
                          ));
                  if (confirmed == true && context.mounted) {
                    approvedCloses++;
                    Navigator.pop(context);
                  }
                },
                child: const Text('Close session')),
          ])),
        );
      });
    }));
    await tester.pumpAndSettle();
    expect(
        tester
            .widget<PopScope>(
                find.byWidgetPredicate((widget) => widget is PopScope))
            .canPop,
        isFalse);
    expect(await nav.currentState!.maybePop(), isTrue);
    await tester.pumpAndSettle();
    expect(cancels, 1);
    expect(backCalls, 0);
    expect(find.text('Selection cleared'), findsOneWidget);
    expect(await nav.currentState!.maybePop(), isTrue);
    await tester.pumpAndSettle();
    expect(backCalls, 1);
    expect(find.text('Directory history 0'), findsOneWidget);
    expect(await nav.currentState!.maybePop(), isTrue);
    await tester.pumpAndSettle();
    expect(backCalls, 2);
    expect(nav.currentState!.canPop(), isTrue);
    expect(approvedCloses, 0);
    await tester.tap(find.text('Close session'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(find.text('Directory history 0'), findsOneWidget);
    expect(approvedCloses, 0);
    await tester.tap(find.text('Close session'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Confirm'));
    await tester.pumpAndSettle();
    expect(find.text('Previous route'), findsOneWidget);
    expect(approvedCloses, 1);
    expect(backCalls, 2);
    expect(tester.takeException(), isNull);
  });

  for (final scale in [1.0, 2.0]) {
    testWidgets('file list and progress are readable at text scale $scale',
        (tester) async {
      platformFFI.setBindingForTesting(_FileTextBinding());
      await tester.binding.setSurfaceSize(const Size(320, 640));
      addTearDown(() => tester.binding.setSurfaceSize(null));
      var cancel = 0;
      final controller = _VisualFileController();
      final reviewKey = GlobalKey();
      await tester.pumpWidget(MaterialApp(
        theme: reviewTheme(),
        builder: (context, child) => MediaQuery(
          data: MediaQuery.of(context)
              .copyWith(textScaler: TextScaler.linear(scale)),
          child: RepaintBoundary(key: reviewKey, child: child!),
        ),
        home: Scaffold(
          body: FileManagerView(
              controller: controller, selectMode: SelectMode.none.obs),
          bottomSheet: BottomSheetBody(
            leading: const ZZDeskIcon(ZZDeskGlyph.file, size: 20),
            title: 'Selected documents',
            text: '123 items - 12.5 MB',
            actions: [
              IconButton(
                  icon: const ZZDeskIcon(ZZDeskGlyph.copy), onPressed: () {}),
              IconButton(
                  icon: const ZZDeskIcon(ZZDeskGlyph.folder), onPressed: () {}),
              IconButton(
                  icon: const ZZDeskIcon(ZZDeskGlyph.delete), onPressed: () {}),
            ],
            onCanceled: () => cancel++,
          ),
        ),
      ));
      await tester.pumpAndSettle();
      expect(find.text('A long example document filename.pdf'), findsOneWidget);
      expect(find.text(_VisualFileController.samplePath), findsOneWidget);
      expect(tester.takeException(), isNull);
      await saveReview(tester, reviewKey,
          'mobile-file-manager-320-${(scale * 100).round()}-simulated.png');
      await tester.tap(find.byWidgetPredicate(
          (w) => w is ZZDeskIcon && w.glyph == ZZDeskGlyph.close));
      expect(cancel, 1);
      expect(tester.takeException(), isNull);
    });
  }

  testWidgets(
      'Tablet fold, rotation, large text preserve active page and navigation key',
      (tester) async {
    await tester.binding.setSurfaceSize(const Size(390, 844));
    addTearDown(() => tester.binding.setSurfaceSize(null));
    final navKey = GlobalKey();
    var index = 0;
    var stateBuild = 0;
    var scale = 1.0;
    late StateSetter update;
    await tester.pumpWidget(MaterialApp(
      theme: reviewTheme().copyWith(platform: TargetPlatform.android),
      home: StatefulBuilder(builder: (context, setState) {
        update = setState;
        return MediaQuery(
            data: MediaQuery.of(context)
                .copyWith(textScaler: TextScaler.linear(scale)),
            child: MobileHomeShell(
              title: const Text('ZZDesk'),
              items: homeItems,
              currentIndex: index,
              onSelect: (i) => setState(() => index = i),
              isSettings: index == 2,
              navigationKey: navKey,
              body: StatefulBuilder(
                  key: const ValueKey('active-page-state'),
                  builder: (_, __) {
                    stateBuild++;
                    return const Text('Active page');
                  }),
            ));
      }),
    ));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const ValueKey('mobile-home-tab-item-2')));
    await tester.pumpAndSettle();
    final pageState =
        tester.state(find.byKey(const ValueKey('active-page-state')));
    await tester.binding.setSurfaceSize(const Size(1024, 768));
    await tester.pumpAndSettle();
    expect(find.byType(MobileHomeRail), findsOneWidget);
    expect(navKey.currentWidget, isA<MobileHomeRail>());
    await tester.tap(find.byKey(const ValueKey('mobile-home-rail-toggle')));
    await tester.pumpAndSettle();
    expect(tester.state(find.byKey(const ValueKey('active-page-state'))),
        same(pageState));
    update(() => scale = 2.0);
    await tester.pumpAndSettle();
    expect(find.byType(MobileHomeRail), findsNothing);
    expect(navKey.currentWidget, isA<MobileFloatingTabBar>());
    expect(index, 2);
    expect(tester.state(find.byKey(const ValueKey('active-page-state'))),
        same(pageState));
    expect(stateBuild, greaterThan(0));
    expect(tester.takeException(), isNull);
  });

  for (final platform in [TargetPlatform.iOS, TargetPlatform.android]) {
    for (final width in [320.0, 390.0]) {
      testWidgets(
          '$platform actual top-level large title, native controls and tabs $width',
          (tester) async {
        tester.view.physicalSize = Size(width, 844);
        tester.view.devicePixelRatio = 1;
        addTearDown(tester.view.reset);
        final reviewKey = GlobalKey();
        final settingsIndex = itemsFor(platform).length - 1;
        var index = settingsIndex;
        var toggle = false;
        var scans = 0;
        final scan = IconButton(
            key: const ValueKey('ios-scan'),
            tooltip: 'Scan',
            icon: const ZZDeskIcon(ZZDeskGlyph.scan),
            onPressed: () => scans++);
        await tester.pumpWidget(MaterialApp(
          theme: reviewTheme(dark: width == 320).copyWith(platform: platform),
          builder: (context, child) =>
              RepaintBoundary(key: reviewKey, child: child!),
          home: StatefulBuilder(
              builder: (context, setState) => MobileHomeShell(
                    title: const MobileHomeBrandTitle(name: 'ZZDesk'),
                    ownsIosLargeTitle: index == settingsIndex,
                    isConnection: index == 0,
                    items: itemsFor(platform),
                    currentIndex: index,
                    onSelect: (i) => setState(() => index = i),
                    isSettings: index == settingsIndex,
                    body: index == settingsIndex
                        ? MobileIosSettingsList(title: 'Settings', actions: [
                            scan
                          ], sections: [
                            BrandMobileSettingsSection(tiles: [
                              SettingsTile.switchTile(
                                  title: const Text('Enable WebRTC'),
                                  initialValue: toggle,
                                  onToggle: (v) => setState(() => toggle = v)),
                              SettingsTile(
                                  title: const Text('Relay fallback delay'),
                                  value: const Text('2.5')),
                              SettingsTile(
                                  title: const Text('Display settings'),
                                  onPressed: (_) {}),
                            ]),
                            ...List.generate(
                                6,
                                (i) => BrandMobileSettingsSection(
                                        title: Text('Settings group $i'),
                                        tiles: [
                                          SettingsTile(
                                              title: Text('Setting $i')),
                                          SettingsTile(
                                              title: Text('Option $i')),
                                        ])),
                          ])
                        : const CustomScrollView(slivers: [
                            SliverToBoxAdapter(
                                child: Padding(
                                    padding: EdgeInsets.all(16),
                                    child: Text('Connect to device'))),
                          ]),
                  )),
        ));
        await tester.pumpAndSettle();
        final title = platform == TargetPlatform.iOS
            ? find.byType(CupertinoSliverNavigationBar)
            : find.byType(SliverPersistentHeader);
        final shellContext = tester.element(find.byType(MobileHomeShell));
        expect(MediaQuery.sizeOf(shellContext).width, width);
        expect(Theme.of(shellContext).platform, platform);
        expect(mobileIosLargeTitleEnabled(shellContext), isTrue);
        expect(find.byType(AppBar), findsNothing);
        expect(title, findsOneWidget);
        if (platform == TargetPlatform.iOS) {
          expect(tester.widget<CupertinoSliverNavigationBar>(title).leading,
              isNull);
        }
        expect(find.byType(MobileFloatingTabBar), findsOneWidget);
        final tabBar = tester
            .widget<MobileFloatingTabBar>(find.byType(MobileFloatingTabBar));
        expect(tabBar.items.length, itemsFor(platform).length);
        final activeState =
            find.byKey(const ValueKey('mobile-home-tab-indicator'));
        expect(
            tester.widget<DecoratedBox>(activeState).decoration,
            isA<ShapeDecoration>().having((d) => d.color, 'neutral tint',
                AppColors.activeTint(shellContext)));
        final activeItem =
            find.byKey(ValueKey('mobile-home-tab-item-${tabBar.currentIndex}'));
        expect(tester.getSize(activeItem).height,
            greaterThanOrEqualTo(platform == TargetPlatform.iOS ? 44 : 48));
        expect(tester.getCenter(activeState), tester.getCenter(activeItem));
        expect(tester.getSize(activeState), const Size(64, 40));
        // Flutter 3.24's public Switch.adaptive uses a Cupertino paint
        // configuration rather than inserting a CupertinoSwitch widget.
        // Verify the actual rendered adaptive branch on the pinned SDK and
        // exercise the same native-sized control's callback below.
        final adaptiveSwitch = find.byType(Switch);
        expect(adaptiveSwitch, findsOneWidget);
        expect(Theme.of(tester.element(adaptiveSwitch)).platform, platform);
        final platformRenderer = find.descendant(
            of: adaptiveSwitch,
            matching: find.byWidgetPredicate(
                (w) => w.runtimeType.toString() == '_MaterialSwitch'));
        expect(platformRenderer, findsOneWidget);
        final dynamic renderedSwitch = tester.state(platformRenderer);
        expect(renderedSwitch.isCupertino, platform == TargetPlatform.iOS);
        expect(tester.getSize(adaptiveSwitch).height,
            greaterThanOrEqualTo(platform == TargetPlatform.android ? 48 : 44));
        expect(tester.getSize(find.byKey(const ValueKey('ios-scan'))).height,
            greaterThanOrEqualTo(platform == TargetPlatform.android ? 48 : 44));
        await tester.tap(find.byKey(const ValueKey('ios-scan')));
        expect(scans, 1);
        await tester.tap(adaptiveSwitch);
        await tester.pumpAndSettle();
        expect(toggle, isTrue);
        final inlineTitle =
            find.byKey(const ValueKey('mobile-ios-inline-title'));
        expect(inlineTitle, findsOneWidget);
        expect(tester.widget<Text>(inlineTitle).data, 'Settings');
        final largeTitle =
            find.byKey(const ValueKey('mobile-ios-expanded-title'));
        expect(largeTitle, findsOneWidget);
        expect(tester.widget<Text>(largeTitle).style!.fontSize,
            AppTypography.iosLargeTitle);
        expect(tester.widget<Text>(largeTitle).style!.fontWeight,
            AppTypography.medium);
        final background = AppColors.surface(shellContext).computeLuminance();
        for (final finder in [inlineTitle, largeTitle]) {
          final color = tester.widget<Text>(finder).style!.color!;
          expect(color, Theme.of(shellContext).colorScheme.onSurface);
          final foreground = color.computeLuminance();
          final ratio = foreground > background
              ? (foreground + .05) / (background + .05)
              : (background + .05) / (foreground + .05);
          expect(ratio, greaterThanOrEqualTo(4.5));
        }
        final inlineOpacity = find.ancestor(
            of: inlineTitle, matching: find.byType(AnimatedOpacity));
        expect(inlineOpacity, findsOneWidget);
        expect(tester.widget<AnimatedOpacity>(inlineOpacity).opacity, 0);
        final expanded =
            tester.renderObject<RenderSliver>(title).geometry!.paintExtent;
        await saveReview(tester, reviewKey,
            'apple-native-${platform.name}-${width.toInt()}-large-title-settings.png');
        await tester.drag(find.byType(CustomScrollView), const Offset(0, -350));
        await tester.pumpAndSettle();
        final collapsed =
            tester.renderObject<RenderSliver>(title).geometry!.paintExtent;
        expect(expanded - collapsed, greaterThanOrEqualTo(40));
        expect(collapsed, greaterThan(0));
        expect(tester.widget<AnimatedOpacity>(inlineOpacity).opacity, 1);
        expect(tester.getRect(inlineTitle).center.dx, closeTo(width / 2, 5));
        expect(find.byType(MobileFloatingTabBar), findsOneWidget);
        expect(tester.takeException(), isNull);
        await saveReview(tester, reviewKey,
            'apple-native-${platform.name}-${width.toInt()}-inline-settings.png');
        await tester.tap(find.byKey(const ValueKey('mobile-home-tab-item-0')));
        await tester.pumpAndSettle();
        expect(index, 0);
        expect(find.text('Connect to device'), findsOneWidget);
        expect(title, findsNothing);
        expect(find.byKey(const ValueKey('mobile-connection-header')),
            findsOneWidget);
        expect(tester.takeException(), isNull);
        await saveReview(tester, reviewKey,
            'apple-native-${platform.name}-${width.toInt()}-connection-title.png');
      });
    }
  }

  for (final size in [
    const Size(390, 844),
    const Size(1024, 768),
    const Size(768, 600),
    const Size(844, 390)
  ]) {
    for (final platform in [TargetPlatform.android, TargetPlatform.iOS]) {
      for (final scale in [1.0, 1.3, 1.5, 2.0]) {
        testWidgets('Home settings $platform width $size text scale $scale',
            (tester) async {
          await tester.binding.setSurfaceSize(size);
          addTearDown(() => tester.binding.setSurfaceSize(null));
          var index = 0;
          const bodyKey = ValueKey('mobile-home-content-width');
          final reviewKey = GlobalKey();
          final rail = scale <= 1.3 &&
              size.height >= 400 &&
              (size.width >= 900 ||
                  (size.width >= 720 && size.width > size.height));
          final contentWidth = size.width - (rail ? 72 : 0);
          Finder navItem(int i) => rail
              ? find.byKey(ValueKey('mobile-home-rail-item-$i'))
              : find.byKey(ValueKey('mobile-home-tab-item-$i'));
          await tester.pumpWidget(MaterialApp(
            theme: reviewTheme(dark: size.width >= 768 && scale == 1.3)
                .copyWith(platform: platform),
            builder: (context, child) => MediaQuery(
              data: MediaQuery.of(context)
                  .copyWith(textScaler: TextScaler.linear(scale)),
              child: RepaintBoundary(key: reviewKey, child: child!),
            ),
            home: StatefulBuilder(
                builder: (homeContext, setState) => MobileHomeShell(
                      title: const MobileHomeBrandTitle(name: 'ZZDesk'),
                      items: itemsFor(platform),
                      currentIndex: index,
                      onSelect: (value) => setState(() => index = value),
                      isSettings: index == itemsFor(platform).length - 1,
                      body: SizedBox.expand(
                        key: bodyKey,
                        child: index == itemsFor(platform).length - 1
                            ? SettingsList(
                                contentPadding: const EdgeInsets.fromLTRB(
                                    AppSpacing.lg,
                                    AppSpacing.md,
                                    AppSpacing.lg,
                                    AppSpacing.xl),
                                lightTheme: const SettingsThemeData(
                                    settingsListBackground:
                                        AppColors.lightWorkspace),
                                darkTheme: SettingsThemeData(
                                    settingsListBackground:
                                        AppColors.darkWorkspace),
                                sections: [
                                    BrandMobileSettingsSection(
                                      title: const Text('Settings'),
                                      tiles: [
                                        SettingsTile(
                                          title: const Text('Display settings'),
                                          leading: const ZZDeskIcon(
                                              ZZDeskGlyph.display),
                                          onPressed: (_) {},
                                        ),
                                        SettingsTile.switchTile(
                                          title: const Text(
                                              'Enable direct IP access'),
                                          leading: const ZZDeskIcon(
                                              ZZDeskGlyph.network),
                                          initialValue: true,
                                          onToggle: (_) {},
                                        ),
                                      ],
                                    ),
                                  ])
                            : const SizedBox.shrink(),
                      ),
                    )),
          ));
          await tester.pumpAndSettle();
          expect(tester.getSize(find.byKey(bodyKey)).width, contentWidth);
          expect(find.byType(MobileHomeRail),
              rail ? findsOneWidget : findsNothing);
          expect(find.byType(MobileHomeNavigation),
              rail ? findsNothing : findsOneWidget);
          if (!rail) {
            expect(find.byType(MobileFloatingTabBar), findsOneWidget);
          }
          if (platform == TargetPlatform.iOS) {
            expect(find.byKey(const ValueKey('mobile-home-rail-item-2')),
                findsNothing);
            expect(find.text('Share screen'), findsNothing);
          }
          await tester.tap(navItem(itemsFor(platform).length - 1));
          await tester.pumpAndSettle();
          final bodyRect = tester.getRect(find.byKey(bodyKey));
          expect(bodyRect.width, contentWidth >= 720 ? 720 : contentWidth);
          expect(bodyRect.center.dx,
              closeTo((size.width + (rail ? 72 : 0)) / 2, 0.1));
          expect(tester.takeException(), isNull);
          if ((size.width == 1024 || size.width == 768 || size.width == 390) &&
              (scale == 1.0 ||
                  scale == 2.0 ||
                  (size.width >= 768 && scale == 1.3))) {
            await saveReview(tester, reviewKey,
                'mobile-tablet-settings-${size.width.toInt()}-${(scale * 100).round()}-${platform.name}-simulated.png');
          }
          if (rail && size.width >= 760) {
            await tester
                .tap(find.byKey(const ValueKey('mobile-home-rail-toggle')));
            await tester.pumpAndSettle();
            final reducedWidth = size.width - 160;
            expect(tester.getSize(find.byType(MobileHomeRail)).width, 160);
            expect(tester.getSize(find.byKey(bodyKey)).width,
                reducedWidth >= 720 ? 720 : reducedWidth);
            expect(tester.takeException(), isNull);
            if (size.width == 1024 && scale == 1.0) {
              await saveReview(tester, reviewKey,
                  'mobile-tablet-settings-1024-expanded-${platform.name}-simulated.png');
            }
            await tester
                .tap(find.byKey(const ValueKey('mobile-home-rail-toggle')));
            await tester.pumpAndSettle();
          }
          await tester.tap(navItem(0));
          await tester.pumpAndSettle();
          expect(tester.getSize(find.byKey(bodyKey)).width, contentWidth);
          expect(tester.takeException(), isNull);
        });
      }
    }
  }
}
