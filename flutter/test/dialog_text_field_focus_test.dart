import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:zzdesk/common/widgets/dialog.dart';
import 'package:zzdesk/common.dart';

void main() {
  testWidgets('a normal dialog rebuild keeps focus and editing selection',
      (tester) async {
    final controller = TextEditingController();
    final focus = FocusNode();
    final revision = ValueNotifier<int>(0);
    addTearDown(controller.dispose);
    addTearDown(focus.dispose);
    addTearDown(revision.dispose);
    await tester.pumpWidget(MaterialApp(
      theme: MyTheme.lightTheme,
      home: Scaffold(
          body: ValueListenableBuilder<int>(
        valueListenable: revision,
        builder: (context, value, child) => CustomAlertDialog(
          title: Text('Server settings $value'),
          content: DialogTextField(
              title: 'Relay Server', controller: controller, focusNode: focus),
          actions: const [],
        ),
      )),
    ));
    await tester.pumpAndSettle();
    final scopes = find.descendant(
        of: find.byType(CustomAlertDialog), matching: find.byType(FocusScope));
    final originalScope = tester.widget<FocusScope>(scopes.first).focusNode;
    await tester.enterText(find.byType(TextField), 'example.invalid:21117');
    controller.selection = const TextSelection.collapsed(offset: 7);
    await tester.pump();
    expect(focus.hasFocus, isTrue);
    revision.value++;
    await tester.pumpAndSettle();
    expect(
        tester.widget<FocusScope>(scopes.first).focusNode, same(originalScope));
    expect(focus.hasFocus, isTrue);
    expect(controller.selection, const TextSelection.collapsed(offset: 7));
  });

  // Passes trivially on Flutter 3.24; the macOS arm64 CI job runs it against
  // the 3.44-patched sources, where desktop fields select all on focus (#17143).
  testWidgets('dialog text field keeps the caret when it regains focus',
      (tester) async {
    final controller = TextEditingController();
    final focusNode = FocusNode();
    addTearDown(controller.dispose);
    addTearDown(focusNode.dispose);

    await tester.pumpWidget(MaterialApp(
      home: Scaffold(
        body: DialogTextField(
          title: '2FA code',
          controller: controller,
          focusNode: focusNode,
        ),
      ),
    ));
    await tester.enterText(find.byType(TextField), '1');
    focusNode.unfocus();
    await tester.pump();
    focusNode.requestFocus();
    await tester.pump();

    expect(controller.selection, const TextSelection.collapsed(offset: 1));
  }, variant: TargetPlatformVariant.desktop());
}
