import 'package:flutter/material.dart';
import 'package:flutter/cupertino.dart' show CupertinoButton;
import 'package:zzdesk/common/widgets/app_design.dart';
import 'package:zzdesk/common/widgets/brand_icon.dart';
import 'package:zzdesk/mobile/pages/file_manager_page.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  testWidgets(
      'iOS transfer panel retains explicit cancellation and safe native target',
      (tester) async {
    tester.view.physicalSize = const Size(320, 640);
    tester.view.devicePixelRatio = 1;
    tester.view.padding = const FakeViewPadding(bottom: 34);
    tester.view.viewPadding = const FakeViewPadding(bottom: 34);
    addTearDown(tester.view.reset);
    var cancelCount = 0;
    await tester.pumpWidget(MaterialApp(
      theme: ThemeData(platform: TargetPlatform.iOS),
      home: Scaffold(
          bottomSheet: BottomSheetBody(
        leading: const Icon(Icons.check),
        title: 'Selected',
        text: '1 file',
        onCanceled: () => cancelCount++,
      )),
    ));
    await tester.pumpAndSettle();
    final button = find.byType(CupertinoButton);
    expect(button, findsOneWidget);
    expect(tester.getSize(button).height,
        greaterThanOrEqualTo(AppSpacing.touchIOS));
    expect(tester.getSize(button).width,
        greaterThanOrEqualTo(AppSpacing.touchIOS));
    expect(tester.getBottomRight(button).dy, lessThanOrEqualTo(606));
    final panel = find.descendant(
        of: find.byType(BottomSheetBody), matching: find.byType(BottomSheet));
    expect(panel, findsOneWidget);
    expect(tester.widget<BottomSheet>(panel).enableDrag, isFalse);
    await tester.drag(panel, const Offset(0, 80));
    await tester.pumpAndSettle();
    expect(cancelCount, 0);
    await tester.tap(button);
    await tester.pumpAndSettle();
    expect(cancelCount, 1);
    expect(tester.takeException(), isNull);
  });

  Widget buildSubject({
    VoidCallback? onCanceled,
    List<IconButton>? actions,
  }) {
    return MaterialApp(
      home: Scaffold(
        bottomSheet: BottomSheetBody(
          leading: const Icon(Icons.check),
          title: 'Wybrano',
          text: '1 elementów [Lokalny]',
          onCanceled: onCanceled,
          actions: actions,
        ),
      ),
    );
  }

  testWidgets('keeps action buttons above bottom system navigation bar',
      (tester) async {
    tester.view.physicalSize = const Size(360, 800);
    tester.view.devicePixelRatio = 1.0;
    tester.view.padding = const FakeViewPadding(bottom: 48);
    tester.view.viewPadding = const FakeViewPadding(bottom: 48);
    addTearDown(tester.view.reset);

    var canceled = false;
    await tester.pumpWidget(buildSubject(
      onCanceled: () => canceled = true,
      actions: [
        IconButton(icon: const Icon(Icons.save_alt), onPressed: () {}),
        IconButton(icon: const Icon(Icons.compare_arrows), onPressed: () {}),
        IconButton(icon: const Icon(Icons.delete_forever), onPressed: () {}),
      ],
    ));

    expect(tester.takeException(), isNull);
    expect(tester.getSize(find.byType(BottomSheetBody)).height, 113.0);
    for (final icon in const [
      Icons.save_alt,
      Icons.compare_arrows,
      Icons.delete_forever,
    ]) {
      expect(tester.getBottomRight(find.byIcon(icon)).dy,
          lessThanOrEqualTo(752.0));
    }

    final cancel = find.byWidgetPredicate(
        (widget) => widget is ZZDeskIcon && widget.glyph == ZZDeskGlyph.close);
    expect(tester.getBottomRight(cancel).dy, lessThanOrEqualTo(752.0));
    await tester.tap(cancel);
    await tester.pump();
    expect(canceled, isTrue);
  });

  testWidgets('preserves default height when bottom inset is zero',
      (tester) async {
    tester.view.physicalSize = const Size(360, 800);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.reset);

    await tester.pumpWidget(buildSubject());

    expect(tester.takeException(), isNull);
    expect(tester.getSize(find.byType(BottomSheetBody)).height, 65.0);
  });
}
