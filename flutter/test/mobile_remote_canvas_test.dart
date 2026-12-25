import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:zzdesk/common.dart';
import 'package:zzdesk/generated_bridge.dart';
import 'package:zzdesk/mobile/pages/remote_page.dart';
import 'package:zzdesk/models/platform_model.dart';

class _Binding extends Fake implements ZzdeskImpl {
  @override
  String translate({required String name, required String locale, dynamic hint}) =>
      name;

  @override
  String getLocalFlutterOption({required String k, dynamic hint}) => '';

  @override
  String mainGetLocalOption({required String key, dynamic hint}) => '';
}

void main() {
  testWidgets('the remote canvas receives taps with the keyboard hidden',
      (tester) async {
    isTest = true;
    platformFFI.setBindingForTesting(_Binding());
    await initGlobalFFI();
    gFFI.ffiModel.pi.platform = 'Windows';
    gFFI.inputModel.relativeMouseMode.value = true;
    final dynamic page = RemotePage(id: '123456789').createState();
    var tapped = false;
    final Widget canvas = page.withKeyHelpTools(GestureDetector(
      behavior: HitTestBehavior.opaque,
      onTap: () => tapped = true,
    ));
    await tester.pumpWidget(MaterialApp(home: canvas));
    await tester.tapAt(const Offset(400, 300));
    expect(tapped, isTrue);
  });
}
