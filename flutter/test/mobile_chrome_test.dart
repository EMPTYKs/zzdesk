import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:zzdesk/mobile/mobile_chrome.dart';

void main() {
  for (final platform in [TargetPlatform.android, TargetPlatform.iOS]) {
    for (final brightness in Brightness.values) {
      testWidgets('$platform $brightness system bar and scroll bounds',
          (tester) async {
        tester.view.physicalSize = const Size(390, 844);
        tester.view.devicePixelRatio = 1;
        tester.view.padding = const FakeViewPadding(top: 28, bottom: 20);
        addTearDown(tester.view.resetPhysicalSize);
        addTearDown(tester.view.resetDevicePixelRatio);
        addTearDown(tester.view.resetPadding);
        final controller = ScrollController();
        addTearDown(controller.dispose);
        var refreshCount = 0;
        await tester.pumpWidget(MaterialApp(
          theme: mobileChromeTheme(ThemeData(
            platform: platform,
            brightness: brightness,
          )),
          scrollBehavior: mobileContentScrollBehavior,
          home: Scaffold(
            appBar: AppBar(title: const Text('Normal page')),
            body: SafeArea(
              child: RefreshIndicator(
                onRefresh: () async => refreshCount++,
                child: ListView.builder(
                  controller: controller,
                  itemCount: 50,
                  itemExtent: 48,
                  itemBuilder: (_, i) => Text('Item $i'),
                ),
              ),
            ),
          ),
        ));
        await tester.pumpAndSettle();
        final bar = tester.widget<AnnotatedRegion<SystemUiOverlayStyle>>(
          find.descendant(
            of: find.byType(AppBar),
            matching: find.byType(AnnotatedRegion<SystemUiOverlayStyle>),
          ),
        );
        expect(bar.value.statusBarColor, Colors.transparent);
        expect(
          bar.value.statusBarIconBrightness,
          brightness == Brightness.dark ? Brightness.light : Brightness.dark,
        );
        expect(bar.value.statusBarBrightness, brightness);
        expect(bar.value.systemNavigationBarColor, isNull);
        expect(tester.getTopLeft(find.text('Normal page')).dy, greaterThan(28));
        expect(tester.getRect(find.byType(ListView)).bottom,
            lessThanOrEqualTo(824));
        expect(find.byType(GlowingOverscrollIndicator), findsNothing);
        expect(find.byType(StretchingOverscrollIndicator), findsNothing);

        final list = find.byType(ListView);
        // No bounce even mid-gesture at either edge; normal refresh survives.
        final topDrag = await tester.startGesture(tester.getCenter(list));
        await topDrag.moveBy(const Offset(0, 330));
        await tester.pump(const Duration(milliseconds: 100));
        expect(controller.offset, 0);
        await topDrag.up();
        await tester.pumpAndSettle();
        expect(refreshCount, 1);
        await tester.drag(list, const Offset(0, -200));
        await tester.pumpAndSettle();
        expect(controller.offset, greaterThan(0));
        controller.jumpTo(controller.position.maxScrollExtent);
        await tester.pumpAndSettle();
        final bottomDrag = await tester.startGesture(tester.getCenter(list));
        await bottomDrag.moveBy(const Offset(0, -180));
        await tester.pump(const Duration(milliseconds: 100));
        expect(controller.offset, controller.position.maxScrollExtent);
        await bottomDrag.up();
        await tester.pumpAndSettle();
        expect(find.text('Item 49'), findsOneWidget);
        expect(tester.takeException(), isNull);
      });
    }
  }

  testWidgets('normal system bar restoration preserves platform modes',
      (tester) async {
    final calls = <MethodCall>[];
    final messenger =
        TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
    messenger.setMockMethodCallHandler(SystemChannels.platform, (call) async {
      calls.add(call);
      return null;
    });
    addTearDown(
      () => messenger.setMockMethodCallHandler(SystemChannels.platform, null),
    );
    await restoreMobileSystemBars(android: true);
    await restoreMobileSystemBars(android: false);
    final modeCalls = calls.where(
      (call) => call.method == 'SystemChrome.setEnabledSystemUIMode',
    );
    expect(modeCalls.single.arguments, 'SystemUiMode.edgeToEdge');
    final overlayCalls = calls.where(
      (call) => call.method == 'SystemChrome.setEnabledSystemUIOverlays',
    );
    expect(overlayCalls.single.arguments,
        ['SystemUiOverlay.top', 'SystemUiOverlay.bottom']);
  });
}
