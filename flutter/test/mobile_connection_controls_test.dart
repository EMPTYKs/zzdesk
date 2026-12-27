import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:get/get.dart';
import 'package:zzdesk/mobile/pages/connection_page.dart';

void main() {
  for (final width in [320.0, 390.0, 430.0]) {
    for (final dark in [false, true]) {
      for (final android in [false, true]) {
        testWidgets('inline ID clear $width dark=$dark android=$android',
            (tester) async {
          final semantics = tester.ensureSemantics();

          final empty = true.obs;
          final editor = TextEditingController();
          final focus = FocusNode();
          var connects = 0;
          var clears = 0;
          final layout = MobileConnectionControls(
            androidTouchTargets: android,
            connectLabel: 'Connect',
            composerFocusNode: focus,
            onConnect: () => connects++,
            inputBuilder: (narrow) => MobileRemoteIdField(
              androidTouchTargets: android,
              controller: editor,
              focusNode: focus,
              narrow: narrow,
              hintText: 'Remote ID',
              idEmpty: empty,
              clearLabel: 'Clear',
              onClear: () {
                clears++;
                empty.value = true;
              },
              onChanged: (value) => empty.value = value.isEmpty,
              onSubmitted: (_) => connects++,
            ),
          );
          await tester.pumpWidget(MaterialApp(
            theme: dark ? ThemeData.dark() : ThemeData.light(),
            home: Scaffold(
              body: Center(
                child: SizedBox(width: width - 40, child: layout),
              ),
            ),
          ));
          final clear = find.byKey(const ValueKey('mobile-id-clear'));
          final slot = find.byKey(const ValueKey('mobile-id-clear-slot'));
          final outline =
              find.byKey(const ValueKey('mobile-remote-id-outline'));
          final connect = find.byType(FilledButton);
          final paint = find
              .descendant(of: connect, matching: find.byType(Material))
              .first;
          final input = find.byType(TextField);
          final target = android ? 48.0 : 44.0;
          final composer =
              find.byKey(const ValueKey('mobile-connection-composer'));
          expect(composer, findsOneWidget);
          expect(tester.getSize(connect).height, greaterThanOrEqualTo(target));
          expect(tester.getSize(paint).height, 40);
          expect(tester.getRect(composer).contains(tester.getCenter(connect)),
              isTrue);
          expect(tester.getRect(composer).contains(tester.getCenter(outline)),
              isTrue);
          expect(
              (tester.widget<Container>(outline).decoration as BoxDecoration)
                  .border,
              isNull);
          expect(tester.getRect(connect).left,
              greaterThanOrEqualTo(tester.getRect(outline).right));
          expect(tester.getSize(outline).height, 46);
          expect(tester.getSize(slot), Size(target, target));
          expect(tester.getCenter(paint).dy, tester.getCenter(outline).dy);
          expect(tester.getSemantics(connect).rect.height,
              greaterThanOrEqualTo(android ? 48 : 44));
          expect(clear, findsNothing);
          expect(find.byTooltip('Clear'), findsNothing);
          expect(find.byType(OutlinedButton), findsNothing);
          expect(tester.takeException(), isNull);
          final startRect = tester.getRect(input);
          final outlineRect = tester.getRect(outline);
          final connectRect = tester.getRect(connect);
          await tester.tapAt(tester.getCenter(slot));
          expect(clears, 0);
          await tester.enterText(input, '123456789');
          await tester.pumpAndSettle();
          expect(editor.text, '123 456 789');
          expect(clear, findsOneWidget);
          expect(find.byTooltip('Clear'), findsOneWidget);
          expect(tester.getSize(clear), Size(target, target));
          expect(tester.getSemantics(clear).rect.height,
              greaterThanOrEqualTo(target));
          expect(tester.getRect(input).left, startRect.left);
          expect(tester.getRect(input).width, startRect.width);
          expect(tester.getCenter(input).dy, closeTo(startRect.center.dy, 0.5));
          expect(tester.getRect(outline), outlineRect);
          expect(tester.getRect(connect), connectRect);
          expect(outlineRect.contains(tester.getCenter(clear)), isTrue);
          expect(focus.hasFocus, isTrue);
          // Tap in the extra Android hit band, outside the painted field.
          final clearRect = tester.getRect(clear);
          final clearTap = android
              ? Offset(clearRect.center.dx, clearRect.top + 0.25)
              : clearRect.center;
          if (android) expect(outlineRect.contains(clearTap), isFalse);
          await tester.tapAt(clearTap);
          await tester.pumpAndSettle();
          expect(clears, 1);
          expect(editor.text, isEmpty);
          expect(editor.selection.baseOffset, 0);
          expect(focus.hasFocus, isTrue);
          expect(clear, findsNothing);
          expect(find.byTooltip('Clear'), findsNothing);
          expect(tester.getRect(input).left, startRect.left);
          expect(tester.getRect(input).width, startRect.width);
          expect(tester.getCenter(input).dy, closeTo(startRect.center.dy, 0.5));
          expect(tester.getRect(outline), outlineRect);
          expect(tester.getRect(connect), connectRect);
          final connectTap = android
              ? Offset(connectRect.center.dx, connectRect.top + 0.25)
              : connectRect.center;
          if (android)
            expect(tester.getRect(paint).contains(connectTap), isFalse);
          await tester.tapAt(connectTap);
          expect(connects, 1);
          expect(tester.takeException(), isNull);
          await tester.pumpWidget(const SizedBox());
          editor.dispose();
          focus.dispose();
          semantics.dispose();
        });
      }
    }
  }

  testWidgets(
      'composer preserves actual RawAutocomplete, long remote address and keyboard submit',
      (tester) async {
    tester.view.physicalSize = const Size(320, 844);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final editor = TextEditingController();
    final focus = FocusNode();
    final empty = true.obs;
    String submitted = '';
    var selected = '';
    await tester.pumpWidget(MaterialApp(
      home: Scaffold(
        body: Padding(
          padding: const EdgeInsets.all(16),
          child: MobileConnectionControls(
            androidTouchTargets: true,
            composerFocusNode: focus,
            connectLabel: 'Connect',
            onConnect: () => submitted = editor.text,
            inputBuilder: (narrow) => RawAutocomplete<String>(
              focusNode: focus,
              textEditingController: editor,
              optionsBuilder: (value) =>
                  value.text.startsWith('123') ? ['123 456 789'] : const [],
              fieldViewBuilder: (context, controller, node, onSubmit) =>
                  MobileRemoteIdField(
                androidTouchTargets: true,
                controller: controller,
                focusNode: node,
                narrow: narrow,
                hintText: 'Remote ID',
                idEmpty: empty,
                clearLabel: 'Clear',
                onClear: () => empty.value = true,
                onChanged: (value) => empty.value = value.isEmpty,
                onSubmitted: (value) => submitted = value,
              ),
              onSelected: (value) {
                selected = value;
                empty.value = value.isEmpty;
                focus.unfocus();
              },
              optionsViewBuilder: (context, onSelected, options) => Align(
                alignment: Alignment.topLeft,
                child: Material(
                  child: Column(mainAxisSize: MainAxisSize.min, children: [
                    for (final option in options)
                      TextButton(
                          onPressed: () => onSelected(option),
                          child: Text('Suggested device: $option')),
                  ]),
                ),
              ),
            ),
          ),
        ),
      ),
    ));
    final field = find.byType(TextField);
    final button = find.byType(FilledButton);
    final initialBounds = tester.getRect(button);
    await tester.enterText(field, '123');
    await tester.pumpAndSettle();
    final option = find.text('Suggested device: 123 456 789');
    expect(option, findsOneWidget);
    await tester.tap(option);
    await tester.pumpAndSettle();
    expect(selected, '123 456 789');
    expect(editor.text, selected);
    expect(find.byKey(const ValueKey('mobile-id-clear')), findsOneWidget);
    await tester.tap(button);
    expect(submitted, selected);
    const longAddress = '[2001:db8:1234:5678::1234]:31118';
    await tester.enterText(field, longAddress);
    await tester.pumpAndSettle();
    expect(editor.text, longAddress);
    expect(editor.selection.baseOffset, longAddress.length);
    expect(tester.getRect(button), initialBounds);
    await tester.testTextInput.receiveAction(TextInputAction.done);
    await tester.pumpAndSettle();
    expect(submitted, longAddress);
    expect(tester.takeException(), isNull);
    await tester.pumpWidget(const SizedBox());
    editor.dispose();
    focus.dispose();
  });

  for (final width in [320.0, 390.0]) {
    for (final scale in [1.3, 1.5, 2.0]) {
      for (final label in [
        '连接到指定的远程控制设备',
        'Connect to remote device securely'
      ]) {
        testWidgets('system text scale $scale width=$width $label',
            (tester) async {
          final empty = true.obs;
          final editor = TextEditingController();
          final focus = FocusNode();
          var clears = 0;
          var connects = 0;
          await tester.pumpWidget(MaterialApp(
            theme: ThemeData.light().copyWith(
              textTheme: ThemeData.light().textTheme.copyWith(
                    labelLarge:
                        ThemeData.light().textTheme.labelLarge!.copyWith(
                              color: const Color(0xFF0071FF),
                            ),
                  ),
            ),
            builder: (context, child) => MediaQuery(
              data: MediaQuery.of(context)
                  .copyWith(textScaler: TextScaler.linear(scale)),
              child: child!,
            ),
            home: Scaffold(
              body: Center(
                child: SizedBox(
                  width: width - 40,
                  child: MobileConnectionControls(
                    androidTouchTargets: true,
                    connectLabel: label,
                    composerFocusNode: focus,
                    onConnect: () => connects++,
                    inputBuilder: (narrow) => MobileRemoteIdField(
                      androidTouchTargets: true,
                      controller: editor,
                      focusNode: focus,
                      narrow: narrow,
                      hintText: '输入远程设备 ID',
                      idEmpty: empty,
                      clearLabel: 'Clear',
                      onClear: () {
                        clears++;
                        empty.value = true;
                      },
                      onChanged: (value) => empty.value = value.isEmpty,
                      onSubmitted: (_) => connects++,
                    ),
                  ),
                ),
              ),
            ),
          ));
          final connect = find.byType(FilledButton);
          final paint = find
              .descendant(of: connect, matching: find.byType(Material))
              .first;
          final outline =
              find.byKey(const ValueKey('mobile-remote-id-outline'));
          final input = find.byType(TextField);
          final labelFinder = find.text(label);
          final clear = find.byKey(const ValueKey('mobile-id-clear'));
          final editable =
              tester.widget<EditableText>(find.byType(EditableText));
          expect(editable.style.fontSize, 16);
          expect(
              MediaQuery.textScalerOf(tester.element(find.byType(EditableText)))
                  .scale(16),
              16 * scale);
          expect(tester.getSize(outline).height, greaterThan(46));
          expect(tester.getSize(paint).height, greaterThan(46));
          expect(tester.getSize(connect).height, greaterThanOrEqualTo(48));
          expect(tester.getSize(connect).width, lessThanOrEqualTo(width - 40));
          expect(find.descendant(of: connect, matching: find.byType(FittedBox)),
              findsNothing);
          expect(
              tester
                  .renderObject<RenderParagraph>(labelFinder)
                  .didExceedMaxLines,
              isFalse);
          final foreground = tester
              .renderObject<RenderParagraph>(labelFinder)
              .text
              .style!
              .color!;
          final background = tester.widget<Material>(paint).color!;
          expect(foreground, Colors.white);
          expect(
              (foreground.computeLuminance() + .05) /
                  (background.computeLuminance() + .05),
              greaterThanOrEqualTo(4.5));
          expect(tester.getSize(labelFinder).height,
              lessThanOrEqualTo(tester.getSize(paint).height));
          expect(tester.takeException(), isNull);
          final outlineRect = tester.getRect(outline);
          await tester.enterText(input, '123456789');
          await tester.pumpAndSettle();
          expect(editor.text, '123 456 789');
          expect(tester.getSize(clear), const Size(48, 48));
          expect(tester.getRect(outline), outlineRect);
          expect(focus.hasFocus, isTrue);
          await tester.tap(clear);
          await tester.pumpAndSettle();
          expect(clears, 1);
          expect(editor.text, isEmpty);
          expect(focus.hasFocus, isTrue);
          await tester.tap(connect);
          expect(connects, 1);
          expect(tester.takeException(), isNull);
          await tester.pumpWidget(const SizedBox());
          editor.dispose();
          focus.dispose();
        });
      }
    }
  }
}
