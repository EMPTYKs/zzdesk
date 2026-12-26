import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/material.dart';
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
      final loader = FontLoader('VisualQA');
      loader.addFont(File(fontPath).readAsBytes().then(ByteData.sublistView));
      await loader.load();
      fontLoaded = true;
    }
  });

  ThemeData reviewTheme() {
    final theme = MyTheme.lightTheme;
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
    testWidgets('$platform Home Back returns to first tab before leaving route',
        (tester) async {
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
            items: homeItems,
            currentIndex: index,
            onSelect: (value) => setState(() {
              index = value;
              selections++;
            }),
            isSettings: index == 2,
            body: Text('Tab $index content'),
          );
        });
      }));
      await tester.pumpAndSettle();
      expect(find.text('Tab 0 content'), findsOneWidget);
      expect(
          tester
              .widget<PopScope>(
                  find.byWidgetPredicate((widget) => widget is PopScope))
              .canPop,
          isTrue);
      await tester.tap(find.text('Settings'));
      await tester.pumpAndSettle();
      expect(find.text('Tab 2 content'), findsOneWidget);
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

  for (final size in [
    const Size(390, 844),
    const Size(1024, 768),
    const Size(844, 390)
  ]) {
    for (final scale in [1.0, 1.3, 1.5, 2.0]) {
      testWidgets('Home settings width $size text scale $scale',
          (tester) async {
        await tester.binding.setSurfaceSize(size);
        addTearDown(() => tester.binding.setSurfaceSize(null));
        var index = 0;
        const bodyKey = ValueKey('mobile-home-content-width');
        final reviewKey = GlobalKey();
        await tester.pumpWidget(MaterialApp(
          theme: reviewTheme(),
          builder: (context, child) => MediaQuery(
            data: MediaQuery.of(context)
                .copyWith(textScaler: TextScaler.linear(scale)),
            child: RepaintBoundary(key: reviewKey, child: child!),
          ),
          home: StatefulBuilder(
              builder: (homeContext, setState) => MobileHomeShell(
                    title: const MobileHomeBrandTitle(name: 'ZZDesk'),
                    items: homeItems,
                    currentIndex: index,
                    onSelect: (value) => setState(() => index = value),
                    isSettings: index == 2,
                    body: SizedBox.expand(
                      key: bodyKey,
                      child: index == 2
                          ? SettingsList(
                              contentPadding:
                                  const EdgeInsets.fromLTRB(16, 8, 16, 20),
                              lightTheme: const SettingsThemeData(
                                  settingsListBackground: Colors.white),
                              darkTheme: SettingsThemeData(
                                  settingsListBackground: Theme.of(homeContext)
                                      .scaffoldBackgroundColor),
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
        expect(tester.getSize(find.byKey(bodyKey)).width, size.width);
        await tester.tap(find.text('Settings'));
        await tester.pumpAndSettle();
        final bodyRect = tester.getRect(find.byKey(bodyKey));
        expect(bodyRect.width, size.width >= 768 ? 720 : size.width);
        expect(bodyRect.center.dx, closeTo(size.width / 2, 0.1));
        expect(
            tester.getSize(find.byType(BottomNavigationBar)).width, size.width);
        expect(tester.takeException(), isNull);
        if (size.width == 1024 && (scale == 1.0 || scale == 2.0)) {
          await saveReview(tester, reviewKey,
              'mobile-tablet-settings-1024-${(scale * 100).round()}-simulated.png');
        }
        await tester.tap(find.text('Connect'));
        await tester.pumpAndSettle();
        expect(tester.getSize(find.byKey(bodyKey)).width, size.width);
        expect(tester.takeException(), isNull);
      });
    }
  }
}
