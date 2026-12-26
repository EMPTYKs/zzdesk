import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:zzdesk/common.dart';
import 'package:zzdesk/common/widgets/brand_icon.dart';

void main() {
  for (final width in [320.0, 1280.0]) {
    for (final dark in [false, true]) {
      testWidgets('native combobox geometry ${width.toInt()} dark=$dark',
          (tester) async {
        tester.view.physicalSize = Size(width, 640);
        tester.view.devicePixelRatio = 1;
        addTearDown(tester.view.resetPhysicalSize);
        addTearDown(tester.view.resetDevicePixelRatio);
        var value = '';
        await tester.pumpWidget(MaterialApp(
          theme: dark ? MyTheme.darkTheme : MyTheme.lightTheme,
          home: Scaffold(
            body: Center(
              child: SizedBox(
                width: width == 320 ? 240 : 500,
                child: ComboBox(
                  keys: const ['auto', 'custom'],
                  values: const [
                    'Automatic',
                    '2001:db8:0000:0000:0000:0000:0000:1234 very long option',
                  ],
                  initialKey: 'auto',
                  onChanged: (id) => value = id,
                ),
              ),
            ),
          ),
        ));
        await tester.pumpAndSettle();
        final dropdown = find.byType(DropdownButton<String>);
        expect(tester.getSize(dropdown).height, inInclusiveRange(36, 42));
        final icon = find.descendant(
          of: dropdown,
          matching: find.byType(ZZDeskIcon),
        );
        expect(icon, findsOneWidget);
        expect(tester.getCenter(icon).dy,
            closeTo(tester.getCenter(dropdown).dy, 1));
        await tester.tap(dropdown);
        await tester.pumpAndSettle();
        await tester.tap(find.textContaining('2001:db8').last);
        await tester.pumpAndSettle();
        expect(value, 'custom');
        expect(tester.takeException(), isNull);
      });
    }
  }
}
