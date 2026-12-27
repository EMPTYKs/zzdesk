import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:get/get.dart';
import 'package:provider/provider.dart';
import 'package:zzdesk/common.dart';
import 'package:zzdesk/desktop/pages/file_manager_page.dart';
import 'package:zzdesk/desktop/pages/server_page.dart';
import 'package:zzdesk/desktop/widgets/menu_button.dart';
import 'package:zzdesk/generated_bridge.dart';
import 'package:zzdesk/models/file_model.dart';
import 'package:zzdesk/models/platform_model.dart';
import 'package:zzdesk/models/server_model.dart';

/// No session is started and no native, file-transfer, or user operation
/// may pass through this binding. All visible entries are fictional.
class _UtilityBinding extends Fake implements ZzdeskImpl {
  @override
  String translate(
          {required String name, required String locale, dynamic hint}) =>
      const {
        'Audio input': 'Choose input device',
        'Stop voice call': 'Stop this voice call',
        'Switch Sides': 'Switch the connection sides',
      }[name] ??
      name;
  @override
  String mainGetBuildinOption({required String key, dynamic hint}) => '';
  @override
  String mainSupportedPrivacyModeImpls({dynamic hint}) => '[]';
  @override
  bool cmCanElevate({dynamic hint}) => false;
  @override
  String mainGetLocalOption({required String key, dynamic hint}) => '';
  @override
  String getLocalFlutterOption({required String k, dynamic hint}) => '';
  @override
  bool isCustomClient({dynamic hint}) => false;
  @override
  int getDoubleClickTime({dynamic hint}) => 500;
  @override
  Future<String> sessionGetPlatform(
          {required SessionID sessionId,
          required bool isRemote,
          dynamic hint}) async =>
      isRemote ? 'Linux' : 'Windows';
}

FileDirectory _directory(String path) => FileDirectory()
  ..path = path
  ..entries = [
    Entry()
      ..name = 'Sample folder'
      ..path = '$path/Sample folder'
      ..entryType = 1,
    Entry()
      ..name = 'Demo-notes.txt'
      ..path = '$path/Demo-notes.txt'
      ..size = 2048
      ..modifiedTime = 1764547200,
    Entry()
      ..name = 'Sample report.pdf'
      ..path = '$path/Sample report.pdf'
      ..size = 164352
      ..modifiedTime = 1764547200,
  ];

void main() {
  setUpAll(() async {
    isTest = true;
    platformFFI.setBindingForTesting(_UtilityBinding());
    await initGlobalFFI();
  });

  testWidgets(
      'desktop file panes preserve tool hit targets, disabled actions and layout',
      (tester) async {
    final model = gFFI.fileModel;
    final local = model.localController;
    final remote = model.remoteController;
    local.directory.value = _directory('/demo/local');
    remote.directory.value = _directory('/demo/remote');
    final focus = MouseFocusScope.none.obs;

    tester.view.devicePixelRatio = 1;
    tester.view.physicalSize = const Size(1280, 800);
    addTearDown(tester.view.reset);
    final qaDir = Platform.environment['ZZDESK_VISUAL_QA_DIR'];
    final reviewPath =
        const String.fromEnvironment('ZZDESK_DESKTOP_UTILITY_REVIEW_PNG')
                .isNotEmpty
            ? const String.fromEnvironment('ZZDESK_DESKTOP_UTILITY_REVIEW_PNG')
            : qaDir == null
                ? ''
                : '$qaDir/native-file-panes-light-1280.png';
    final reviewFont =
        const String.fromEnvironment('ZZDESK_UI_REVIEW_FONT').isNotEmpty
            ? const String.fromEnvironment('ZZDESK_UI_REVIEW_FONT')
            : Platform.environment['ZZDESK_VISUAL_QA_FONT'] ?? '';
    var theme = MyTheme.lightTheme;
    if (reviewPath.isNotEmpty && reviewFont.isNotEmpty) {
      final font = File(reviewFont);
      if (font.existsSync()) {
        final loader = FontLoader('ZZDeskUtilityReviewSegoe')
          ..addFont(Future.value(ByteData.sublistView(font.readAsBytesSync())));
        await tester.runAsync(loader.load);
        theme = theme.copyWith(
          textTheme: theme.textTheme.apply(
            fontFamily: 'ZZDeskUtilityReviewSegoe',
          ),
          primaryTextTheme: theme.primaryTextTheme.apply(
            fontFamily: 'ZZDeskUtilityReviewSegoe',
          ),
        );
      }
    }

    const key = ValueKey('desktop-file-utility-review');
    Widget panes({bool dark = false}) => MaterialApp(
          debugShowCheckedModeBanner: false,
          theme: theme,
          darkTheme: MyTheme.darkTheme.copyWith(
            textTheme: MyTheme.darkTheme.textTheme
                .apply(fontFamily: theme.textTheme.bodyMedium?.fontFamily),
          ),
          themeMode: dark ? ThemeMode.dark : ThemeMode.light,
          home: RepaintBoundary(
            key: key,
            child: Scaffold(
              body: Row(
                children: [
                  Expanded(child: FileManagerView(local, gFFI, focus)),
                  Expanded(child: FileManagerView(remote, gFFI, focus)),
                ],
              ),
            ),
          ),
        );
    await tester.pumpWidget(panes());
    await tester.pumpAndSettle();
    expect(tester.takeException(), isNull);
    expect(find.text('Demo-notes.txt'), findsNWidgets(2));
    for (final message in [
      'Back',
      'Parent directory',
      'Search',
      'Refresh File',
      'Home',
      'Create Folder',
      'Delete',
      'More'
    ]) {
      final targets = find.byWidgetPredicate(
        (w) => w is MenuButton && w.tooltip == message,
      );
      expect(targets, findsNWidgets(2));
      for (final element in targets.evaluate()) {
        final button = element.widget as MenuButton;
        final size = tester.getSize(find.byWidget(button.child));
        expect(size.width, greaterThanOrEqualTo(32), reason: message);
        expect(size.height, greaterThanOrEqualTo(32), reason: message);
        if (message == 'Delete') {
          expect(button.onPressed, isNull);
        }
      }
    }
    final localFile = find.text('Demo-notes.txt').first;
    await tester.tap(localFile);
    await tester.pumpAndSettle();
    expect(local.selectedItems.items.single.name, 'Demo-notes.txt');
    expect(tester.takeException(), isNull);

    Future<void> capture(String path) async {
      if (path.isEmpty) return;
      final boundary =
          tester.renderObject<RenderRepaintBoundary>(find.byKey(key));
      await tester.runAsync(() async {
        final image = await boundary.toImage(pixelRatio: 1);
        try {
          final png = await image.toByteData(format: ui.ImageByteFormat.png);
          if (png != null) {
            await File(path).writeAsBytes(png.buffer.asUint8List(
              png.offsetInBytes,
              png.lengthInBytes,
            ));
          }
        } finally {
          image.dispose();
        }
      });
    }

    await capture(reviewPath);
    tester.view.physicalSize = const Size(1024, 640);
    await tester.pumpAndSettle();
    expect(tester.takeException(), isNull);
    expect(find.text('Demo-notes.txt'), findsNWidgets(2));
    await tester.pumpWidget(panes(dark: true));
    await tester.pumpAndSettle();
    expect(tester.takeException(), isNull);
    expect(find.text('Demo-notes.txt'), findsNWidgets(2));
    expect(local.selectedItems.items.single.name, 'Demo-notes.txt');
    if (qaDir != null) await capture('$qaDir/native-file-panes-dark-1024.png');
    await tester.pumpWidget(const SizedBox.shrink());
    await tester.pump();
  });
  testWidgets(
      'real controlled-side card fits collapsed window for long voice controls',
      (tester) async {
    tester.view.devicePixelRatio = 1;
    tester.view.physicalSize = const Size(300, 490);
    addTearDown(tester.view.reset);
    final client = Client(
        77, false, false, false, 'DEMO', '000000000', true, false, false);
    Future<void> mount({bool dark = false}) async {
      await tester.pumpWidget(MaterialApp(
        theme: dark ? MyTheme.darkTheme : MyTheme.lightTheme,
        home: ChangeNotifierProvider.value(
          value: gFFI.serverModel,
          child: Scaffold(body: buildConnectionCard(client)),
        ),
      ));
      await tester.pump();
      expect(tester.takeException(), isNull);
    }

    await mount();
    expect(find.text('Accept'), findsOneWidget);
    expect(find.text('Cancel'), findsOneWidget);
    final permission = find.byWidgetPredicate(
      (w) =>
          w is Tooltip &&
          (w.message?.startsWith('Enable keyboard/mouse:') ?? false),
    );
    expect(permission, findsOneWidget);
    final permissionInk =
        find.descendant(of: permission, matching: find.byType(InkWell));
    expect(permissionInk, findsOneWidget);
    expect(tester.widget<InkWell>(permissionInk).onTap, isNotNull);
    expect(tester.getSize(permissionInk).width, greaterThanOrEqualTo(40));
    expect(tester.getSize(permissionInk).height, greaterThanOrEqualTo(40));
    final permissionMaterial =
        find.descendant(of: permission, matching: find.byType(Material));
    expect(tester.widget<Material>(permissionMaterial).shape,
        isA<RoundedRectangleBorder>());
    await tester.pumpWidget(const SizedBox());
    await tester.pump();

    // These flags are fixture data only, never altered by a native action.
    client.authorized = true;
    client.inVoiceCall = true;
    client.fromSwitch = true;
    await mount(dark: true);
    expect(find.text('Choose input device'), findsOneWidget);
    expect(find.text('Stop this voice call'), findsOneWidget);
    expect(find.text('Switch the connection sides'), findsOneWidget);
    expect(find.text('Disconnect'), findsOneWidget);
    expect(tester.takeException(), isNull);
    await tester.pumpWidget(const SizedBox());
    await tester.pump();
  });
}
