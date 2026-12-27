import 'package:flutter/material.dart';
import 'package:zzdesk/common.dart';
import 'package:zzdesk/consts.dart';
import 'package:zzdesk/generated_bridge.dart';
import 'package:zzdesk/models/platform_model.dart';
import 'package:flutter_test/flutter_test.dart';

class _Binding extends Fake implements ZzdeskImpl {
  int reconnectCalls = 0;
  int waitNotifications = 0;
  int passwordCalls = 0;
  @override
  Future<void> sessionSendMouse(
      {required SessionID sessionId,
      required String msg,
      dynamic hint}) async {}
  @override
  Future<void> sessionReconnect(
      {required SessionID sessionId,
      required bool forceRelay,
      dynamic hint}) async {
    reconnectCalls++;
  }

  @override
  String translate(
          {required String name, required String locale, dynamic hint}) =>
      name;

  @override
  String mainGetLocalOption({required String key, dynamic hint}) => '';

  @override
  String getLocalFlutterOption({required String k, dynamic hint}) => '';

  @override
  Future<void> sessionOnWaitingForImageDialogShow(
      {required SessionID sessionId, dynamic hint}) async {
    waitNotifications++;
  }

  @override
  Future<void> sessionInputOsPassword(
      {required SessionID sessionId,
      required String value,
      dynamic hint}) async {
    passwordCalls++;
  }
}

void main() {
  final binding = _Binding();
  setUpAll(() async {
    isTest = true;
    platformFFI.setBindingForTesting(binding);
    await initGlobalFFI();
  });

  // A reconnect to an already selected Windows session reports the wait twice.
  testWidgets('no waiting dialog is left after a repeated wait is dismissed',
      (tester) async {
    await tester.pumpWidget(MaterialApp(
      navigatorKey: globalKey,
      home: const Scaffold(),
    ));
    final model = gFFI.ffiModel;
    model.waitForFirstImage.value = true;
    for (var i = 0; i < 2; i++) {
      model.showConnectedWaitingForImage(gFFI.dialogManager, gFFI.sessionId,
          'success', 'Successful', kMsgboxTextWaitingForImage);
    }
    await tester.pump();
    expect(find.text(kMsgboxTextWaitingForImage), findsWidgets);

    // Both the first frame and leaving the remote page end in dismissAll().
    gFFI.dialogManager.dismissAll();
    await tester.pump(const Duration(seconds: 2));
    expect(find.text(kMsgboxTextWaitingForImage), findsNothing);
  });

  testWidgets('mobile reconnect progress is stable and never double masks',
      (tester) async {
    final old = isMobile;
    isMobile = true;
    addTearDown(() => isMobile = old);
    await tester.pumpWidget(
        MaterialApp(navigatorKey: globalKey, home: const Scaffold()));
    final model = gFFI.ffiModel;
    final manager = gFFI.dialogManager;
    final id = gFFI.sessionId;
    model.waitForFirstImage.value = true;
    final before = binding.reconnectCalls;
    model.reconnect(manager, id, false);
    await tester.pump();
    final first = tester.element(find.byType(CustomAlertDialog));
    model.reconnect(manager, id, false);
    await tester.pump();
    expect(binding.reconnectCalls, before + 2);
    expect(tester.element(find.byType(CustomAlertDialog)), same(first));
    final waitBefore = binding.waitNotifications;
    final passwordBefore = binding.passwordCalls;
    model.showConnectedWaitingForImage(
        manager, id, 'success', 'Successful', kMsgboxTextWaitingForImage);
    await tester.pump();
    expect(find.byType(CustomAlertDialog), findsOneWidget);
    final waiting = tester.element(find.byType(CustomAlertDialog));
    await tester.pump(const Duration(milliseconds: 1000));
    model.showConnectedWaitingForImage(
        manager, id, 'success', 'Successful', kMsgboxTextWaitingForImage);
    await tester.pump();
    expect(tester.element(find.byType(CustomAlertDialog)), same(waiting));
    expect(binding.waitNotifications, waitBefore + 2);
    await tester.pump(const Duration(milliseconds: 501));
    expect(binding.passwordCalls, passwordBefore + 1);
    manager.dismissAll();
    await tester.pump(const Duration(seconds: 2));
    expect(find.byType(CustomAlertDialog), findsNothing);
  });
}
