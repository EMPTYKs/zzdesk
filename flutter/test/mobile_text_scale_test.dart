import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:zzdesk/mobile/mobile_chrome.dart';

void main() {
  for (final platform in [TargetPlatform.android, TargetPlatform.iOS]) {
    testWidgets(
        'ordinary ${platform.name} scales and session layout stays fixed',
        (tester) async {
      tester.view.physicalSize = const Size(390, 844);
      tester.view.devicePixelRatio = 1;
      tester.view.padding = const FakeViewPadding(top: 28, bottom: 20);
      tester.platformDispatcher.textScaleFactorTestValue = 1;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      addTearDown(tester.view.resetPadding);
      addTearDown(tester.platformDispatcher.clearTextScaleFactorTestValue);
      double ordinary = 0;
      double session = 0;
      MediaQueryData? ordinaryMedia, sessionMedia;
      await tester.pumpWidget(MaterialApp(
        theme: mobileChromeTheme(ThemeData(platform: platform)),
        scrollBehavior: mobileContentScrollBehavior,
        home: Builder(builder: (context) {
          ordinaryMedia = MediaQuery.of(context);
          ordinary = ordinaryMedia!.textScaler.scale(14);
          return Scaffold(
            appBar: AppBar(title: const Text('Application settings')),
            body: Center(
              child: TextButton(
                child: const Text('Open sample session'),
                onPressed: () => Navigator.of(context).push(MaterialPageRoute(
                  builder: (routeContext) => mobileSessionTextScale(
                    routeContext,
                    Builder(builder: (context) {
                      sessionMedia = MediaQuery.of(context);
                      session = sessionMedia!.textScaler.scale(14);
                      return Scaffold(
                        body: Center(
                          child: TextButton(
                            onPressed: () => Navigator.of(context).pop(),
                            child: const Text('Close sample session'),
                          ),
                        ),
                      );
                    }),
                  ),
                )),
              ),
            ),
          );
        }),
      ));
      await tester.pumpAndSettle();
      expect(ordinary, 14);
      for (final scale in [1.3, 1.5, 2.0]) {
        tester.platformDispatcher.textScaleFactorTestValue = scale;
        await tester.pumpAndSettle();
        expect(ordinary, closeTo(14 * scale, 0.001));
        await tester.tap(find.text('Open sample session'));
        await tester.pumpAndSettle();
        expect(session, 14);
        expect(sessionMedia!.padding, ordinaryMedia!.padding);
        expect(sessionMedia!.viewInsets, ordinaryMedia!.viewInsets);
        expect(sessionMedia!.devicePixelRatio, ordinaryMedia!.devicePixelRatio);
        await tester.tap(find.text('Close sample session'));
        await tester.pumpAndSettle();
        expect(ordinary, closeTo(14 * scale, 0.001));
        expect(tester.takeException(), isNull);
      }
    });
  }

  for (final sample in [
    (const Size(320, 584), 'Scan QR', 3),
    (const Size(390, 844), 'Scan QR', 3),
    (const Size(320, 584), 'Keyboard shortcuts', 1),
    (const Size(844, 390), 'Keyboard shortcuts', 1),
  ]) {
    final (size, title, actionCount) = sample;
    testWidgets('scaled detail app bar $title $size', (tester) async {
      tester.view.physicalSize = size;
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      addTearDown(tester.platformDispatcher.clearTextScaleFactorTestValue);
      for (final scale in [1.0, 1.3, 1.5, 2.0]) {
        tester.platformDispatcher.textScaleFactorTestValue = scale;
        await tester.pumpWidget(MaterialApp(
          theme: mobileChromeTheme(ThemeData(platform: TargetPlatform.android)),
          home: Builder(builder: (context) {
            return Scaffold(
              appBar: AppBar(
                toolbarHeight: mobileToolbarHeight(context),
                title: mobileToolbarTitle(context, title),
                leading: IconButton(
                  icon: const Icon(Icons.arrow_back),
                  onPressed: () {},
                ),
                actions: List.generate(actionCount, (i) {
                  return IconButton(
                    icon: const Icon(Icons.more_horiz),
                    onPressed: () {},
                    tooltip: 'Action $i',
                  );
                }),
              ),
              body: const ColoredBox(color: Colors.black),
            );
          }),
        ));
        await tester.pumpAndSettle();
        final bar = tester.getRect(find.byType(AppBar));
        expect(bar.height,
            scale == 1 ? kToolbarHeight : greaterThan(kToolbarHeight));
        // The full screen is never consumed by a resized toolbar in landscape.
        expect(bar.height, lessThanOrEqualTo(size.height * 0.32 + 1));
        final label = tester.getRect(find.text(title));
        expect(label.top, greaterThanOrEqualTo(bar.top));
        expect(label.bottom, lessThanOrEqualTo(bar.bottom + 0.01));
        for (final button in find.byType(IconButton).evaluate()) {
          final rect = tester.getRect(find.byWidget(button.widget));
          expect(rect.left, greaterThanOrEqualTo(0));
          expect(rect.right, lessThanOrEqualTo(size.width));
        }
        expect(tester.takeException(), isNull);
      }
    });
  }
}
