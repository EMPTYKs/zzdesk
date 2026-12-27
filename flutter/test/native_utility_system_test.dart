import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:zzdesk/common.dart';
import 'package:zzdesk/common/widgets/app_design.dart';
import 'package:zzdesk/desktop/pages/install_page.dart';
import 'package:zzdesk/desktop/pages/port_forward_page.dart';

Future<void> capture(WidgetTester tester, Key key, String name) async {
  final path = Platform.environment['ZZDESK_VISUAL_QA_DIR'];
  if (path == null || path.isEmpty) return;
  final boundary = tester.renderObject<RenderRepaintBoundary>(find.byKey(key));
  await tester.runAsync(() async {
    final image = await boundary.toImage();
    try {
      final png = await image.toByteData(format: ui.ImageByteFormat.png);
      if (png != null) {
        await File('$path/$name.png').writeAsBytes(
            png.buffer.asUint8List(png.offsetInBytes, png.lengthInBytes));
      }
    } finally {
      image.dispose();
    }
  });
}

void main() {
  var captureFont = false;
  setUpAll(() async {
    final path = Platform.environment['ZZDESK_VISUAL_QA_FONT'];
    if (path != null && path.isNotEmpty && File(path).existsSync()) {
      final bytes = await File(path).readAsBytes();
      final loader = FontLoader('NativeUtilityReview')
        ..addFont(Future.value(ByteData.sublistView(bytes)));
      await loader.load();
      captureFont = true;
    }
  });
  ThemeData reviewTheme(bool dark) {
    final base = dark ? MyTheme.darkTheme : MyTheme.lightTheme;
    return captureFont
        ? base.copyWith(
            textTheme: base.textTheme.apply(fontFamily: 'NativeUtilityReview'))
        : base;
  }

  for (final dark in [false, true]) {
    for (final width in [420.0, 1024.0]) {
      final mode = '${dark ? 'dark' : 'light'}-${width.round()}';
      testWidgets('native port forward surface fits $mode', (tester) async {
        tester.view.physicalSize = Size(width, 600);
        tester.view.devicePixelRatio = 1;
        addTearDown(tester.view.reset);
        const key = ValueKey('port-forward-review');
        var adds = 0;
        const prompt =
            'Keep this window open while the forwarding tunnel is listening.';
        await tester.pumpWidget(MaterialApp(
          debugShowCheckedModeBanner: false,
          theme: reviewTheme(dark),
          home: RepaintBoundary(
              key: key,
              child: Scaffold(
                body: PortForwardSurface(
                  notice: const PortForwardNotice(
                      title: 'Listening ...', message: prompt),
                  // Synthetic data/controls exercise the production visual shell only.
                  child: Column(children: [
                    Row(children: const [
                      Expanded(child: Text('Local Port')),
                      Expanded(child: Text('Remote Host')),
                      Expanded(child: Text('Remote Port')),
                      SizedBox(width: 100, child: Text('Action')),
                    ]),
                    Row(children: [
                      const Expanded(child: Text('8080')),
                      const Expanded(child: Text('localhost')),
                      const Expanded(child: Text('80')),
                      SizedBox(
                          width: 100,
                          child: FilledButton(
                              onPressed: () => adds++,
                              child: const Text('Add'))),
                    ]),
                  ]),
                ),
              )),
        ));
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
        expect(
            tester
                .renderObject<RenderParagraph>(find.text(prompt))
                .didExceedMaxLines,
            isFalse);
        final scroll = find.byType(SingleChildScrollView);
        expect(scroll, width < 600 ? findsOneWidget : findsNothing);
        await capture(tester, key, 'native-tunnel-$mode');
        if (width < 600) {
          await tester.drag(scroll, const Offset(-350, 0));
          await tester.pumpAndSettle();
        }
        await tester.tap(find.text('Add'));
        expect(adds, 1);
        expect(tester.takeException(), isNull);
      });
      testWidgets('native install path group fits $mode', (tester) async {
        tester.view.physicalSize = Size(width, 600);
        tester.view.devicePixelRatio = 1;
        addTearDown(tester.view.reset);
        final controller =
            TextEditingController(text: 'C:/Program Files/ZZDesk');
        addTearDown(controller.dispose);
        var choices = 0;
        const key = ValueKey('install-path-review');
        await tester.pumpWidget(MaterialApp(
          debugShowCheckedModeBanner: false,
          theme: reviewTheme(dark),
          home: RepaintBoundary(
              key: key,
              child: Scaffold(
                body: Padding(
                    padding: const EdgeInsets.all(AppSpacing.xl),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
                        const Text('Installation'),
                        const SizedBox(height: AppSpacing.xl),
                        InstallPathLayout(
                          label: const Text('Installation Path:'),
                          field:
                              TextField(controller: controller, readOnly: true),
                          action: OutlinedButton(
                              onPressed: () => choices++,
                              child: const Text('Change Path')),
                          warning:
                              const Text('Example installation destination.'),
                        ),
                      ],
                    )),
              )),
        ));
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
        if (width < 600) {
          expect(tester.getTopLeft(find.byType(OutlinedButton)).dy,
              greaterThan(tester.getBottomRight(find.byType(TextField)).dy));
        } else {
          expect(tester.getCenter(find.byType(OutlinedButton)).dy,
              closeTo(tester.getCenter(find.byType(TextField)).dy, 0.5));
        }
        expect(find.text('C:/Program Files/ZZDesk'), findsOneWidget);
        await capture(tester, key, 'native-install-$mode');
        await tester.tap(find.text('Change Path'));
        expect(choices, 1);
        expect(controller.text, 'C:/Program Files/ZZDesk');
        await tester.pumpWidget(const SizedBox());
      });
    }
  }
}
