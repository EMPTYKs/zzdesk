import 'dart:io';
import 'dart:ui' as ui;
import 'package:flutter/material.dart';
import 'package:zzdesk/common/widgets/app_design.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:get/get.dart';
import 'package:zzdesk/common.dart';
import 'package:zzdesk/common/widgets/brand_icon.dart';
import 'package:zzdesk/mobile/mobile_chrome.dart';
import 'package:zzdesk/mobile/pages/connection_page.dart';
import 'package:zzdesk/mobile/pages/file_manager_page.dart';
import 'package:zzdesk/mobile/pages/home_page.dart';
import 'package:zzdesk/mobile/pages/server_page.dart';

void main() {
  final output = Platform.environment['ZZDESK_VISUAL_QA_DIR'];
  final fontPath = Platform.environment['ZZDESK_VISUAL_QA_FONT'];
  var fontLoaded = false;

  setUpAll(() async {
    if (output != null && fontPath != null && File(fontPath).existsSync()) {
      final loader = FontLoader('VisualQA');
      loader.addFont(File(fontPath).readAsBytes().then(ByteData.sublistView));
      await loader.load();
      // Windows widget captures have no Apple system font; use the supplied
      // local review font under the Cupertino aliases for readable fixtures.
      // No production font asset or Apple font copy is involved.
      for (final family in ['CupertinoSystemText', 'CupertinoSystemDisplay']) {
        final system = FontLoader(family);
        system.addFont(File(fontPath).readAsBytes().then(ByteData.sublistView));
        await system.load();
      }
      fontLoaded = true;
    }
  });

  ThemeData actualTheme(bool dark) {
    final theme =
        mobileChromeTheme(dark ? MyTheme.darkTheme : MyTheme.lightTheme);
    return fontLoaded
        ? theme.copyWith(
            textTheme: theme.textTheme.apply(fontFamily: 'VisualQA'),
            primaryTextTheme:
                theme.primaryTextTheme.apply(fontFamily: 'VisualQA'),
          )
        : theme;
  }

  Future<void> save(WidgetTester tester, GlobalKey key, String file) async {
    if (output == null) return;
    await tester.pumpAndSettle();
    final boundary =
        key.currentContext!.findRenderObject() as RenderRepaintBoundary;
    final originalShadowFlag = debugDisableShadows;
    final capturePopup = file.startsWith('mobile-polish-menu-');
    void invalidatePaint(RenderObject node) {
      node.markNeedsPaint();
      node.visitChildren(invalidatePaint);
    }

    try {
      if (capturePopup) {
        // flutter_test renders physical shadows as a thick diagnostic outline.
        // Capture the actual production soft shadow, not that test outline.
        debugDisableShadows = false;
        invalidatePaint(boundary);
        await tester.pump();
      }
      await tester.runAsync(() async {
        final image = await boundary.toImage(pixelRatio: 1);
        final png = await image.toByteData(format: ui.ImageByteFormat.png);
        await Directory(output).create(recursive: true);
        await File('$output/$file').writeAsBytes(png!.buffer.asUint8List());
        image.dispose();
      });
    } finally {
      if (capturePopup) {
        debugDisableShadows = originalShadowFlag;
        invalidatePaint(boundary);
        await tester.pump();
      }
    }
  }

  for (final config in [
    (390.0, false, true),
    (390.0, false, false),
    (320.0, false, false),
    (390.0, true, true)
  ]) {
    final (width, dark, android) = config;
    final suffix =
        '${width.toInt()}-${dark ? 'dark' : 'light'}${!android && width == 390 ? '-ios' : ''}';
    testWidgets('actual mobile connection rendering $suffix', (tester) async {
      tester.view.physicalSize = Size(width, 844);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.reset);
      final key = GlobalKey();
      final empty = true.obs;
      final editor = TextEditingController();
      final focus = FocusNode();
      var selected = 0;
      var connects = 0;
      var clears = 0;
      final content = Padding(
        padding: const EdgeInsets.symmetric(horizontal: AppSpacing.lg),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            MobileConnectionControls(
              androidTouchTargets: android,
              connectLabel: '连接',
              composerFocusNode: focus,
              onConnect: () => connects++,
              inputBuilder: (narrow) => MobileRemoteIdField(
                androidTouchTargets: android,
                controller: editor,
                focusNode: focus,
                narrow: narrow,
                hintText: '远程 ID',
                idEmpty: empty,
                clearLabel: '清除',
                onClear: () {
                  empty.value = true;
                  clears++;
                },
                onChanged: (value) => empty.value = value.isEmpty,
                onSubmitted: (_) => connects++,
              ),
            ),
            Text('可访问的设备', style: actualTheme(dark).textTheme.titleLarge),
            const Divider(),
            const Padding(
              padding: EdgeInsets.only(top: 12),
              child: Text('设备列表由原生服务提供 · 此测试不连接设备'),
            ),
          ],
        ),
      );
      await tester.pumpWidget(MaterialApp(
        debugShowCheckedModeBanner: false,
        theme: actualTheme(dark).copyWith(
            platform: android ? TargetPlatform.android : TargetPlatform.iOS),
        scrollBehavior: mobileContentScrollBehavior,
        home: Builder(
            builder: (context) => RepaintBoundary(
                  key: key,
                  child: Scaffold(
                    backgroundColor: AppColors.workspace(context),
                    appBar: mobileConnectionAppBar(context,
                        title: const MobileHomeBrandTitle(name: '控制远程桌面')),
                    body: CustomScrollView(slivers: [
                      SliverToBoxAdapter(child: content),
                    ]),
                    bottomNavigationBar: MobileHomeNavigation(
                      currentIndex: selected,
                      onTap: (index) => selected = index,
                      items: [
                        const BottomNavigationBarItem(
                            icon: ZZDeskIcon(ZZDeskGlyph.connection, size: 22),
                            label: '连接'),
                        if (android)
                          const BottomNavigationBarItem(
                              icon: ZZDeskIcon(ZZDeskGlyph.share, size: 22),
                              label: '共享屏幕'),
                        const BottomNavigationBarItem(
                            icon: ZZDeskIcon(ZZDeskGlyph.settings, size: 22),
                            label: '设置'),
                      ],
                    ),
                  ),
                )),
      ));
      await tester.pumpAndSettle();
      final input = find.byType(MobileRemoteIdField);
      final outline = find.byKey(const ValueKey('mobile-remote-id-outline'));
      final editable = find.byType(EditableText);
      final connect = find.byType(FilledButton);
      final composer = find.byKey(const ValueKey('mobile-connection-composer'));
      expect(tester.getSize(outline).height, 46);
      expect(
          tester
              .getSize(find
                  .descendant(of: connect, matching: find.byType(Material))
                  .first)
              .height,
          40);
      expect(tester.getCenter(outline).dy,
          closeTo(tester.getCenter(connect).dy, 1.0));
      expect(tester.getCenter(editable).dy,
          closeTo(tester.getCenter(connect).dy, 0.5));
      expect(
          (tester.widget<Container>(outline).decoration as BoxDecoration)
              .border,
          isNull);
      expect(
          (tester.widget<Container>(composer).decoration as BoxDecoration)
              .border,
          isNotNull);
      expect(
          tester.getRect(composer).contains(tester.getCenter(connect)), isTrue);
      final clear = find.byKey(const ValueKey('mobile-id-clear'));
      final slot = find.byKey(const ValueKey('mobile-id-clear-slot'));
      expect(tester.getSize(connect).height,
          greaterThanOrEqualTo(android ? 48 : 44));
      expect(tester.getRect(connect).left,
          greaterThanOrEqualTo(tester.getRect(outline).right));
      expect(tester.getSize(slot), Size(android ? 48 : 44, android ? 48 : 44));
      expect(tester.getCenter(connect).dy - tester.getCenter(input).dy,
          closeTo(0, 0.5));
      expect(clear, findsNothing);
      expect(find.byTooltip('清除'), findsNothing);
      expect(find.byType(OutlinedButton), findsNothing);
      final emptyEditableRect = tester.getRect(editable);
      final emptyButtonRect = tester.getRect(connect);
      await tester.tapAt(tester.getCenter(slot));
      expect(clears, 0);
      await save(tester, key, 'mobile-connection-$suffix.png');
      await tester
          .tap(find.byKey(ValueKey('mobile-home-tab-item-${android ? 2 : 1}')));
      expect(selected, android ? 2 : 1);
      final original = tester.getRect(input);
      await tester.enterText(find.byType(TextField), '123456789');
      await tester.pumpAndSettle();
      expect(editor.text, '123 456 789');
      expect(clear, findsOneWidget);
      expect(find.byTooltip('清除'), findsOneWidget);
      expect(tester.getSize(clear), Size(android ? 48 : 44, android ? 48 : 44));
      expect(tester.getRect(outline).contains(tester.getCenter(clear)), isTrue);
      // AutoSizeTextField can use a slightly different glyph line height for
      // a filled ID than for its hint. Its horizontal editing area and the
      // visual frame/CTA must remain fixed, with centered baselines.
      final filledEditableRect = tester.getRect(editable);
      expect(filledEditableRect.left, emptyEditableRect.left);
      expect(filledEditableRect.right, emptyEditableRect.right);
      expect(filledEditableRect.center.dy,
          closeTo(emptyEditableRect.center.dy, 1));
      expect(tester.getRect(connect), emptyButtonRect);
      await save(tester, key, 'mobile-connection-inline-clear-$suffix.png');
      expect(focus.hasFocus, isTrue);
      expect(
          ((tester.widget<Container>(composer).decoration as BoxDecoration)
                  .border as Border)
              .top
              .color,
          AppColors.accentText(tester.element(composer)));
      expect(tester.getSize(outline).height, 46);
      expect(
          tester
              .getSize(find
                  .descendant(of: connect, matching: find.byType(Material))
                  .first)
              .height,
          40);
      expect(tester.getCenter(editable).dy,
          closeTo(tester.getCenter(connect).dy, 0.5));
      expect(tester.getRect(input), original);
      final buttonStyle = tester.widget<FilledButton>(connect).style!;

      expect(buttonStyle.elevation!.resolve({WidgetState.pressed}), 0);
      expect(buttonStyle.overlayColor!.resolve({WidgetState.pressed})!.opacity,
          closeTo(0.10, 0.01));
      await tester.tap(clear);
      await tester.pumpAndSettle();
      expect(clears, 1);
      expect(editor.text, isEmpty);
      expect(editor.selection.baseOffset, 0);
      expect(focus.hasFocus, isTrue);
      expect(clear, findsNothing);
      expect(find.byTooltip('清除'), findsNothing);
      expect(tester.getRect(input), original);
      expect(tester.getRect(editable), emptyEditableRect);
      final ctaRect = tester.getRect(connect);
      final press = await tester.startGesture(tester.getCenter(connect));
      await tester.pump(const Duration(milliseconds: 80));
      expect(connects, 0);
      expect(tester.getRect(connect), ctaRect);
      expect(tester.getRect(input), original);
      await press.up();
      await tester.pumpAndSettle();
      expect(connects, 1);
      expect(tester.takeException(), isNull);
      await tester.pumpWidget(const SizedBox());
      editor.dispose();
      focus.dispose();
    });

    testWidgets('actual utility widgets render $suffix', (tester) async {
      tester.view.physicalSize = Size(width, 844);
      tester.view.devicePixelRatio = 1;
      tester.view.padding = const FakeViewPadding(bottom: 24);
      tester.view.viewPadding = const FakeViewPadding(bottom: 24);
      addTearDown(tester.view.reset);
      final key = GlobalKey();
      var permissionChanges = 0;
      var canceled = 0;
      await tester.pumpWidget(MaterialApp(
        debugShowCheckedModeBanner: false,
        theme: actualTheme(dark),
        scrollBehavior: mobileContentScrollBehavior,
        home: Builder(
            builder: (context) => RepaintBoundary(
                  key: key,
                  child: Scaffold(
                    appBar: mobileBrandAppBar(context,
                        title: const MobileHomeBrandTitle(name: 'ZZDesk')),
                    body: SingleChildScrollView(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: [
                          PaddingCard(
                            title: '受控权限',
                            titleIcon: const ZZDeskIcon(ZZDeskGlyph.security,
                                size: 20),
                            child: Column(
                              children: [
                                PermissionRow(
                                    '屏幕捕获', true, () => permissionChanges++),
                                PermissionRow(
                                    '输入控制', false, () => permissionChanges++),
                                PermissionRow(
                                    '传输文件', true, () => permissionChanges++,
                                    enabled: false),
                                PermissionRow(
                                    '启用剪贴板', false, () => permissionChanges++,
                                    enabled: false),
                              ],
                            ),
                          ),
                          PaddingCard(
                            title: '文件操作样式',
                            child: Row(
                              children: [
                                const ZZDeskIcon(ZZDeskGlyph.folder, size: 20),
                                const SizedBox(width: 10),
                                const Expanded(child: Text('示例文件夹')),
                                const ZZDeskIcon(ZZDeskGlyph.chevronRight,
                                    size: 20),
                              ],
                            ),
                          ),
                        ],
                      ),
                    ),
                    bottomSheet: BottomSheetBody(
                      leading: const ZZDeskIcon(ZZDeskGlyph.check, size: 20),
                      title: '已选择',
                      text: '1 个文件 [本地]',
                      onCanceled: () => canceled++,
                      actions: [
                        IconButton(
                            icon:
                                const ZZDeskIcon(ZZDeskGlyph.upload, size: 20),
                            onPressed: () {}),
                        IconButton(
                            icon:
                                const ZZDeskIcon(ZZDeskGlyph.delete, size: 20),
                            onPressed: () {}),
                      ],
                    ),
                  ),
                )),
      ));
      await tester.pumpAndSettle();
      await save(tester, key, 'mobile-utilities-$suffix.png');
      final permission = find.byType(SwitchListTile);
      expect(permission, findsNWidgets(4));
      expect(tester.widget<SwitchListTile>(permission.at(2)).onChanged, isNull);
      await tester.tap(permission.at(2));
      expect(permissionChanges, 0);
      await tester.tap(permission.at(1));
      expect(permissionChanges, 1);
      expect(tester.getSize(find.byType(BottomSheetBody)).height, 89);
      final close = find.byWidgetPredicate((widget) =>
          widget is ZZDeskIcon && widget.glyph == ZZDeskGlyph.close);
      expect(tester.getBottomRight(close).dy, lessThanOrEqualTo(820));
      await tester.tap(close);
      expect(canceled, 1);
      expect(tester.takeException(), isNull);
    });

    testWidgets('polished native popup and danger actions $suffix',
        (tester) async {
      tester.view.physicalSize = Size(width, 844);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.reset);
      final key = GlobalKey();
      var action = '';
      var stop = 0;
      await tester.pumpWidget(RepaintBoundary(
        key: key,
        child: MaterialApp(
          debugShowCheckedModeBanner: false,
          theme: actualTheme(dark),
          scrollBehavior: mobileContentScrollBehavior,
          home: Builder(builder: (context) {
            final theme = mobileBrandInteractionTheme(context);
            return Theme(
              data: theme,
              child: Scaffold(
                appBar: mobileBrandAppBar(context,
                    title: const MobileHomeBrandTitle(name: 'ZZDesk')),
                body: Padding(
                  padding: const EdgeInsets.all(16),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      Row(children: [
                        const Expanded(child: Text('文件操作')),
                        PopupMenuButton<String>(
                          key: const ValueKey('polished-popup'),
                          icon: const ZZDeskIcon(ZZDeskGlyph.more, size: 20),
                          itemBuilder: (_) => const [
                            PopupMenuItem(
                                value: 'refresh', child: Text('刷新文件')),
                            PopupMenuItem(
                                value: 'folder', child: Text('新建文件夹')),
                            PopupMenuItem(
                                value: 'disabled',
                                enabled: false,
                                child: Text('当前不可用')),
                          ],
                          onSelected: (value) => action = value,
                        ),
                      ]),
                      const SizedBox(height: 16),
                      PaddingCard(
                        title: '受控端操作',
                        child: Wrap(
                          alignment: WrapAlignment.end,
                          spacing: 8,
                          runSpacing: 8,
                          children: [
                            OutlinedButton.icon(
                              key: const ValueKey('polished-stop'),
                              style: mobileBrandDangerButton(context),
                              icon:
                                  const ZZDeskIcon(ZZDeskGlyph.power, size: 18),
                              label: const Text('停止服务'),
                              onPressed: () => stop++,
                            ),
                            OutlinedButton.icon(
                              style: mobileBrandDangerButton(context),
                              icon:
                                  const ZZDeskIcon(ZZDeskGlyph.close, size: 18),
                              label: const Text('断开连接'),
                              onPressed: () {},
                            ),
                          ],
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            );
          }),
        ),
      ));
      await tester.pumpAndSettle();
      final danger = find.byKey(const ValueKey('polished-stop'));
      expect(tester.getSize(danger).height, greaterThanOrEqualTo(44));
      final dangerStyle = tester.widget<OutlinedButton>(danger).style!;
      expect(dangerStyle.overlayColor!.resolve({WidgetState.pressed})!.opacity,
          closeTo(0.10, 0.01));
      final rect = tester.getRect(danger);
      final hold = await tester.startGesture(tester.getCenter(danger));
      await tester.pump(const Duration(milliseconds: 80));
      expect(tester.getRect(danger), rect);
      expect(stop, 0);
      await hold.up();
      await tester.pumpAndSettle();
      expect(stop, 1);
      await tester.tap(find.byKey(const ValueKey('polished-popup')));
      await tester.pumpAndSettle();
      final menuContext = tester.element(find.text('刷新文件'));
      final menuTheme = PopupMenuTheme.of(menuContext);
      expect(menuTheme.elevation, AppElevation.overlay);
      expect((menuTheme.shape as RoundedRectangleBorder).borderRadius,
          BorderRadius.circular(AppRadius.menu));
      expect(menuTheme.color, mobileBrandSurface(menuContext));
      await save(tester, key, 'mobile-polish-menu-$suffix.png');
      await tester.tap(find.text('当前不可用'));
      await tester.pumpAndSettle();
      expect(action, isEmpty);
      await tester.tap(find.text('新建文件夹'));
      await tester.pumpAndSettle();
      expect(action, 'folder');
      expect(tester.takeException(), isNull);
    });
  }

  testWidgets('actual narrow connection at system text scale 2.0',
      (tester) async {
    tester.view.physicalSize = const Size(320, 844);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final key = GlobalKey();
    final editor = TextEditingController(text: '123 456 789');
    final focus = FocusNode();
    final empty = false.obs;
    const label = '连接到指定的远程控制设备';
    await tester.pumpWidget(MaterialApp(
      debugShowCheckedModeBanner: false,
      theme: actualTheme(false),
      builder: (context, child) => MediaQuery(
        data: MediaQuery.of(context)
            .copyWith(textScaler: const TextScaler.linear(2)),
        child: child!,
      ),
      home: Builder(
          builder: (context) => RepaintBoundary(
                key: key,
                child: Scaffold(
                  appBar: mobileConnectionAppBar(context,
                      title: const MobileHomeBrandTitle(name: '控制远程桌面')),
                  body: Padding(
                    padding: const EdgeInsets.all(AppSpacing.lg),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        MobileConnectionControls(
                          androidTouchTargets: true,
                          connectLabel: label,
                          composerFocusNode: focus,
                          onConnect: () {},
                          inputBuilder: (narrow) => MobileRemoteIdField(
                            androidTouchTargets: true,
                            controller: editor,
                            focusNode: focus,
                            narrow: narrow,
                            hintText: '输入远程设备 ID',
                            idEmpty: empty,
                            clearLabel: '清除',
                            onClear: () => empty.value = true,
                            onChanged: (value) => empty.value = value.isEmpty,
                            onSubmitted: (_) {},
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
              )),
    ));
    await tester.pumpAndSettle();
    final connect = find.byType(FilledButton);
    final outline = find.byKey(const ValueKey('mobile-remote-id-outline'));
    expect(tester.getRect(connect).top,
        greaterThan(tester.getRect(outline).bottom));
    expect(find.descendant(of: connect, matching: find.byType(FittedBox)),
        findsNothing);
    expect(
        tester
            .renderObject<RenderParagraph>(find.text(label))
            .didExceedMaxLines,
        isFalse);
    expect(tester.takeException(), isNull);
    final foreground = tester
        .renderObject<RenderParagraph>(find.text(label))
        .text
        .style!
        .color!;
    final background = tester
        .widget<Material>(
            find.descendant(of: connect, matching: find.byType(Material)).first)
        .color!;
    expect(foreground, Colors.white);
    expect(
        (foreground.computeLuminance() + .05) /
            (background.computeLuminance() + .05),
        greaterThanOrEqualTo(4.5));
    await save(tester, key, 'mobile-connection-scale2-320.png');
    await tester.pumpWidget(const SizedBox());
    editor.dispose();
    focus.dispose();
  });
}
