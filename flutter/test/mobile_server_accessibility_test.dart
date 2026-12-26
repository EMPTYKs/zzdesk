import 'dart:io';
import 'dart:ui' as ui;
import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:zzdesk/common.dart';
import 'package:zzdesk/common/widgets/brand_icon.dart';
import 'package:zzdesk/mobile/pages/home_page.dart';
import 'package:zzdesk/mobile/pages/server_page.dart';
import 'package:zzdesk/models/server_model.dart';

void main() {
  final output = Platform.environment['ZZDESK_VISUAL_QA_DIR'];
  final fontPath = Platform.environment['ZZDESK_VISUAL_QA_FONT'];
  var fontLoaded = false;
  setUpAll(() async {
    if (output != null && fontPath != null && File(fontPath).existsSync()) {
      final loader = FontLoader('ServerVisualQA');
      loader.addFont(File(fontPath).readAsBytes().then(ByteData.sublistView));
      await loader.load();
      fontLoaded = true;
    }
  });

  for (final width in [320.0, 390.0]) {
    for (final scale in [1.0, 1.3, 1.5, 2.0]) {
      testWidgets('real server widgets width=$width scale=$scale',
          (tester) async {
        tester.view.physicalSize = Size(width, 844);
        tester.view.devicePixelRatio = 1;
        addTearDown(tester.view.reset);
        final key = GlobalKey();
        final theme = MyTheme.lightTheme.copyWith(
          platform: TargetPlatform.android,
          visualDensity: VisualDensity.standard,
          materialTapTargetSize: MaterialTapTargetSize.padded,
          textTheme: fontLoaded
              ? MyTheme.lightTheme.textTheme.apply(fontFamily: 'ServerVisualQA')
              : MyTheme.lightTheme.textTheme,
        );
        var copy = 0;
        var refresh = 0;
        var accept = 0;
        var dismiss = 0;
        var stop = 0;
        var permission = 0;
        const id = '123 456 789 012';
        const password = 'LongPass12345678';
        const clientName =
            '示例共享连接设备名称 Example remote control device with a long name';
        const clientId = '987654321012345';
        const style = TextStyle(fontSize: 25, fontWeight: FontWeight.bold);
        final client = Client(
            1, true, false, false, clientName, clientId, true, false, false);
        await tester.pumpWidget(MaterialApp(
          debugShowCheckedModeBanner: false,
          theme: theme,
          builder: (context, child) => MediaQuery(
            data: MediaQuery.of(context)
                .copyWith(textScaler: TextScaler.linear(scale)),
            child: child!,
          ),
          home: Builder(builder: (context) {
            Widget action(ZZDeskGlyph glyph, String label, VoidCallback onTap,
                    Key key) =>
                IconButton(
                    key: key,
                    tooltip: label,
                    constraints:
                        const BoxConstraints(minWidth: 48, minHeight: 48),
                    visualDensity: VisualDensity.standard,
                    padding: const EdgeInsets.all(8),
                    icon: ZZDeskIcon(glyph, size: 20),
                    onPressed: onTap);
            return RepaintBoundary(
              key: key,
              child: Scaffold(
                appBar: mobileBrandAppBar(context,
                    title: const MobileHomeBrandTitle(name: 'ZZDesk')),
                body: SingleChildScrollView(
                  child: Column(children: [
                    PaddingCard(
                        title: '您的设备',
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            const Text('ID'),
                            MobileServerValueRow(
                                value: id,
                                style: style,
                                actions: [
                                  action(ZZDeskGlyph.copy, 'Copy ID',
                                      () => copy++, const ValueKey('copy-id')),
                                ]),
                            const Text('一次性密码'),
                            MobileServerValueRow(
                                value: password,
                                style: style,
                                actions: [
                                  action(
                                      ZZDeskGlyph.refresh,
                                      'Refresh',
                                      () => refresh++,
                                      const ValueKey('refresh-password')),
                                  action(
                                      ZZDeskGlyph.copy,
                                      'Copy password',
                                      () => copy++,
                                      const ValueKey('copy-password')),
                                ]),
                          ],
                        )),
                    PaddingCard(
                        title: '共享屏幕',
                        child: Column(children: [
                          ClientInfo(client),
                          MobileServerActionRow(actions: [
                            TextButton(
                              onPressed: () => dismiss++,
                              key: const ValueKey('server-dismiss'),
                              child: Text(scale == 1 ? '拒绝' : '不接受此远程设备连接请求'),
                            ),
                            ElevatedButton.icon(
                              key: const ValueKey('server-accept'),
                              onPressed: () => accept++,
                              icon:
                                  const ZZDeskIcon(ZZDeskGlyph.check, size: 20),
                              label: Text(scale == 1
                                  ? '接受'
                                  : 'Accept this remote connection request'),
                            ),
                          ]),
                          OutlinedButton.icon(
                            key: const ValueKey('server-stop'),
                            style: mobileBrandDangerButton(context),
                            onPressed: () => stop++,
                            icon: const ZZDeskIcon(ZZDeskGlyph.power, size: 20),
                            label: Text(scale == 1 ? '停止服务' : '停止屏幕共享及远程控制服务'),
                          ),
                          PermissionRow('启用剪贴板共享', false, () => permission++),
                        ])),
                  ]),
                ),
              ),
            );
          }),
        ));
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
        for (final value in [id, password, clientName, clientId]) {
          final paragraph =
              tester.renderObject<RenderParagraph>(find.text(value));
          expect(paragraph.didExceedMaxLines, isFalse);
        }
        for (final value in [id, password]) {
          final fit = find.ancestor(
              of: find.text(value), matching: find.byType(FittedBox));
          expect(fit, scale == 1 ? findsOneWidget : findsNothing);
          expect(tester.widget<Text>(find.text(value)).style!.fontSize, 25);
        }
        for (final target in ['copy-id', 'refresh-password', 'copy-password']) {
          final hit = find.byKey(ValueKey(target));
          expect(tester.getSize(hit).width, greaterThanOrEqualTo(48));
          expect(tester.getSize(hit).height, greaterThanOrEqualTo(48));
        }
        await tester.tapAt(
            tester.getRect(find.byKey(const ValueKey('copy-id'))).topLeft +
                const Offset(1, 1));
        expect(copy, 1);
        await tester.tapAt(tester
                .getRect(find.byKey(const ValueKey('refresh-password')))
                .topLeft +
            const Offset(1, 1));
        expect(refresh, 1);
        if (output != null && scale == 2.0) {
          await tester.runAsync(() async {
            final boundary =
                key.currentContext!.findRenderObject() as RenderRepaintBoundary;
            final image = await boundary.toImage(pixelRatio: 1);
            final data = await image.toByteData(format: ui.ImageByteFormat.png);
            await Directory(output).create(recursive: true);
            await File('$output/mobile-server-scale2-${width.toInt()}.png')
                .writeAsBytes(data!.buffer.asUint8List());
            image.dispose();
          });
        }
        for (final actionKey in [
          'server-dismiss',
          'server-accept',
          'server-stop'
        ]) {
          final finder = find.byKey(ValueKey(actionKey));
          await tester.ensureVisible(finder);
          await tester.pumpAndSettle();
          expect(tester.getSize(finder).height, greaterThanOrEqualTo(48));
          await tester.tap(finder);
          await tester.pumpAndSettle();
        }
        expect(dismiss, 1);
        expect(accept, 1);
        expect(stop, 1);
        final tile = find.byType(SwitchListTile);
        await tester.ensureVisible(tile);
        await tester.pumpAndSettle();
        expect(tester.getSize(tile).height, greaterThanOrEqualTo(48));
        await tester.tap(tile);
        await tester.pumpAndSettle();
        expect(permission, 1);
        expect(tester.takeException(), isNull);
      });
    }
  }
}
