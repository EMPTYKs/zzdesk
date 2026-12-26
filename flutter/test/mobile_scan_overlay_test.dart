import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:qr_code_scanner/qr_code_scanner.dart';
import 'package:zzdesk/mobile/pages/scan_page.dart';

void main() {
  test('scan region scales on compact, normal, landscape and tablet views', () {
    for (final sample in [
      (const Size(320, 584), 240.0),
      (const Size(360, 700), 270.0),
      (const Size(390, 780), 292.5),
      (const Size(430, 820), 320.0),
      (const Size(844, 308), 231.0),
      (const Size(1024, 768), 320.0),
    ]) {
      final overlay = scanQrOverlay(sample.$1);
      expect(overlay.cutOutWidth, sample.$2);
      expect(overlay.cutOutHeight, sample.$2);
      expect(overlay.cutOutBottomOffset, 0);
      expect(overlay.cutOutWidth, lessThanOrEqualTo(sample.$1.shortestSide));
      expect(overlay.borderColor, Colors.white);
    }
  });

  // Render the SDK's real ShapeDecoration over a synthetic uniform preview.
  // This is deliberately not a camera/platform view or a permission request.
  for (final size in [const Size(320, 584), const Size(390, 780)]) {
    testWidgets('simulated preview guide is visually centered at ${size.width}',
        (tester) async {
      await tester.binding.setSurfaceSize(size);
      addTearDown(() => tester.binding.setSurfaceSize(null));
      final overlay = scanQrOverlay(size);
      final boundaryKey = GlobalKey();
      const previewColor = Color(0xffa4afb6);
      await tester.pumpWidget(Directionality(
        textDirection: TextDirection.ltr,
        child: RepaintBoundary(
          key: boundaryKey,
          child: ColoredBox(
            color: previewColor,
            child: DecoratedBox(decoration: ShapeDecoration(shape: overlay)),
          ),
        ),
      ));
      final boundary = boundaryKey.currentContext!.findRenderObject()
          as RenderRepaintBoundary;
      expect(boundary.size, size);
      await tester.runAsync(() async {
        final image = await boundary.toImage(pixelRatio: 1);
        try {
          final data =
              await image.toByteData(format: ui.ImageByteFormat.rawRgba);
          final rgba = data!.buffer.asUint8List();
          final width = image.width;
          final height = image.height;
          bool isPreviewPixel(int x, int y) {
            final i = (y * width + x) * 4;
            return (rgba[i] - 0xa4).abs() <= 4 &&
                (rgba[i + 1] - 0xaf).abs() <= 4 &&
                (rgba[i + 2] - 0xb6).abs() <= 4;
          }

          final cx = width ~/ 2;
          final cy = height ~/ 2;
          expect(isPreviewPixel(cx, cy), isTrue);
          expect(isPreviewPixel(0, cy), isFalse);
          expect(isPreviewPixel(cx, 0), isFalse);
          final xs = List.generate(width, (x) => x)
              .where((x) => isPreviewPixel(x, cy))
              .toList();
          final ys = List.generate(height, (y) => y)
              .where((y) => isPreviewPixel(cx, y))
              .toList();
          expect(xs, isNotEmpty);
          expect(ys, isNotEmpty);
          // The SDK strokes inside the cutout by its border width. Allow the
          // edge antialiasing, but require the guide to be centered and square.
          final expected = overlay.cutOutWidth - overlay.borderWidth;
          expect(xs.last - xs.first + 1, closeTo(expected, 4));
          expect(ys.last - ys.first + 1, closeTo(expected, 4));
          expect((xs.first + xs.last + 1) / 2, closeTo(width / 2, 1));
          expect((ys.first + ys.last + 1) / 2, closeTo(height / 2, 1));
          final output = Platform.environment['ZZDESK_VISUAL_QA_DIR'];
          if (output != null) {
            final png = await image.toByteData(format: ui.ImageByteFormat.png);
            await Directory(output).create(recursive: true);
            await File('$output/mobile-scan-overlay-${width}-simulated.png')
                .writeAsBytes(png!.buffer.asUint8List());
          }
        } finally {
          image.dispose();
        }
      });
      expect(tester.takeException(), isNull);
    });
  }

  for (final platform in [TargetPlatform.android, TargetPlatform.iOS]) {
    testWidgets('${platform.name} SDK uses the rendered guide dimensions',
        (tester) async {
      await tester.binding.setSurfaceSize(const Size(390, 780));
      addTearDown(() => tester.binding.setSurfaceSize(null));
      const channel = MethodChannel('zzdesk-test/scan-dimensions');
      final messenger =
          TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
      final calls = <MethodCall>[];
      messenger.setMockMethodCallHandler(channel, (call) async {
        calls.add(call);
        return true;
      });
      addTearDown(() => messenger.setMockMethodCallHandler(channel, null));
      final key = GlobalKey();
      final overlay = scanQrOverlay(const Size(390, 780));
      await tester.pumpWidget(Directionality(
        textDirection: TextDirection.ltr,
        child: Center(
            child: SizedBox(
          width: 390,
          height: 780,
          child: DecoratedBox(
              key: key, decoration: ShapeDecoration(shape: overlay)),
        )),
      ));
      // Only the SDK's static sizing call is exercised; no camera view is created.
      final future =
          QRViewController.updateDimensions(key, channel, overlay: overlay);
      await tester.pump(const Duration(milliseconds: 301));
      expect(await future, isTrue);
      expect(calls, hasLength(1));
      final call = calls.single;
      expect(
          call.method,
          platform == TargetPlatform.android
              ? 'changeScanArea'
              : 'setDimensions');
      final args = call.arguments as Map;
      expect(args['scanAreaWidth'], overlay.cutOutWidth);
      expect(args['scanAreaHeight'], overlay.cutOutHeight);
      if (platform == TargetPlatform.iOS) {
        expect(args['width'], 390);
        expect(args['height'], 780);
      }
      expect(
          args[platform == TargetPlatform.android
              ? 'cutOutBottomOffset'
              : 'scanAreaOffset'],
          0);
      expect(tester.takeException(), isNull);
    }, variant: TargetPlatformVariant.only(platform));
  }
}
