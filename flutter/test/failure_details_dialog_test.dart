import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:zzdesk/common.dart';
import 'package:zzdesk/common/widgets/failure_details.dart';
import 'package:zzdesk/desktop/pages/install_page.dart';
import 'package:zzdesk/generated_bridge.dart';
import 'package:zzdesk/models/platform_model.dart';

class _Binding extends Fake implements ZzdeskImpl {
  int installCalls = 0;
  String? installOptions;
  String? installPath;
  @override
  String installInstallPath({dynamic hint}) => r'Z:\ZZDesk-test-nonexistent-install-path';
  @override
  String installInstallOptions({dynamic hint}) => '{}';
  @override
  bool installShowRunWithoutInstall({dynamic hint}) => true;
  @override
  bool mainIsInstalled({dynamic hint}) => false;
  @override
  String mainGetAppNameSync({dynamic hint}) => 'ZZDesk';
  @override
  Future<void> installInstallMe({required String options, required String path, dynamic hint}) async {
    installCalls++;
    installOptions = options;
    installPath = path;
  }

  @override
  String translate({required String name, required String locale, dynamic hint}) =>
      const <String,String>{
    "Failure reason": "失败原因",
    "Impact": "影响",
    "Next steps": "处理建议",
    "Error code": "错误代码",
    "The remote privacy state is not confirmed. Do not assume the remote screen is hidden or restored.": "远程隐私状态尚未确认，请勿认为对方屏幕已被遮挡或恢复。",
    "Check the actual remote display state and supported privacy mode, then retry only if permitted.": "请检查远程显示的实际状态和支持的隐私模式，确认有权限后再重试。",
    "The requested privacy mode is not active. The remote screen may remain visible.": "本次请求的隐私模式未生效，远程屏幕可能仍然可见。",
    "Check which privacy modes the remote device supports before choosing a supported mode.": "请确认远程设备支持哪些隐私模式，再选择受支持的模式。",
    "Ask the remote operator to authorize privacy mode. Do not bypass their permission.": "请让远程设备操作人员授权隐私模式，不要绕过对方权限。",
    "Privacy mode is no longer active. The remote screen may be visible.": "隐私模式已不再生效，远程屏幕可能可见。",
    "Pause sensitive work and confirm privacy mode is active again before continuing.": "请暂停敏感操作，确认隐私模式重新生效后再继续。",
    "Ask the remote operator to check the screen, then retry turning privacy mode off.": "请让远程设备操作人员检查屏幕实际状态，再重试关闭隐私模式。",
    "Privacy mode": "隐私模式",
    "Peer denied": "被控端拒绝",
    "OK": "确定",
    "Unsupported": "不支持",
    "Enter privacy mode": "进入隐私模式",
    "Cancel": "取消",
    "Failed": "失败",
      }[name] ?? name;
  @override
  String mainGetLocalOption({required String key, dynamic hint}) => '';
  @override
  String getLocalFlutterOption({required String k, dynamic hint}) => '';
}
void main() {
  final binding = _Binding();
  setUpAll(() async {
    isTest = true;
    platformFFI.setBindingForTesting(binding);
    await initGlobalFFI();
  });

  testWidgets('privacy denial uses the existing delayed message and OK dismisses only it', (tester) async {
    await tester.pumpWidget(MaterialApp(navigatorKey: globalKey, home: const Scaffold()));
    final manager = gFFI.dialogManager;
    gFFI.ffiModel.showPrivacyFailedDialog(
      gFFI.sessionId, 'custom-error', 'Privacy mode', 'Peer denied',
      '', false, manager);
    await tester.pump(const Duration(milliseconds: 2999));
    expect(find.byType(CustomAlertDialog), findsNothing);
    await tester.pump(const Duration(milliseconds: 1));
    await tester.pumpAndSettle();
    expect(find.byType(CustomAlertDialog), findsOneWidget);
    expect(find.text('被控端拒绝'), findsOneWidget);
    expect(find.text('本次请求的隐私模式未生效，远程屏幕可能仍然可见。'), findsOneWidget);
    expect(find.text('请让远程设备操作人员授权隐私模式，不要绕过对方权限。'), findsOneWidget);
    await tester.tap(find.text('确定'));
    await tester.pumpAndSettle();
    expect(find.byType(CustomAlertDialog), findsNothing);
    expect(tester.takeException(), isNull);
  });

  testWidgets('privacy success retains original dialog presentation and action', (tester) async {
    await tester.pumpWidget(MaterialApp(navigatorKey: globalKey, home: const Scaffold()));
    final manager = gFFI.dialogManager;
    gFFI.ffiModel.showPrivacyFailedDialog(
      gFFI.sessionId, 'custom-nocancel', 'Privacy mode', 'Enter privacy mode',
      '', false, manager);
    await tester.pump(const Duration(seconds: 3));
    await tester.pumpAndSettle();
    expect(find.byType(FailureDetailsContent), findsNothing);
    expect(find.text('进入隐私模式'), findsOneWidget);
    await tester.tap(find.text('确定'));
    await tester.pumpAndSettle();
    expect(find.byType(CustomAlertDialog), findsNothing);
  });

  testWidgets('original installer dispatches once and keeps native-owned progress', (tester) async {
    await tester.pumpWidget(MaterialApp(
      navigatorKey: globalKey,
      home: const InstallPageBody(),
    ));
    await tester.pumpAndSettle();
    final install = find.text('Accept and Install');
    final before = binding.installCalls;
    await tester.tap(install);
    await tester.pump();
    await tester.runAsync(() async {
      await Future<void>.delayed(const Duration(milliseconds: 100));
    });
    await tester.pump();
    expect(binding.installCalls, before + 1);
    expect(binding.installOptions, ' startmenu desktopicon');
    expect(binding.installPath, binding.installInstallPath());
    expect(tester.widget<LinearProgressIndicator>(
      find.byType(LinearProgressIndicator)).value, isNull);
    await tester.tap(install, warnIfMissed: false);
    await tester.pump();
    expect(binding.installCalls, before + 1);
    expect(await platformFFI.tryHandle({
      'name': 'install-result', 'status': 'failed', 'code': 'LOCK',
    }), false);
    expect(await platformFFI.tryHandle({
      'name': 'install-progress', 'stage': 'checking',
    }), false);
    await tester.pump();
    expect(find.byType(CustomAlertDialog), findsNothing);
    expect(find.byType(LinearProgressIndicator), findsOneWidget);
    await tester.pumpWidget(const SizedBox.shrink());
    await tester.pump();
  });

  test('unknown privacy failure preserves exact long reason and does not assume private screen', () {
    const reason = 'Detailed driver response from the actual remote operation';
    final info = FailureDetailsContent.privacy(reason);
    expect(info.reason, reason);
    expect(info.impact, 'The remote privacy state is not confirmed. Do not assume the remote screen is hidden or restored.');
  });
}
