import 'dart:convert';

import 'package:file_picker/file_picker.dart';
import 'package:flutter/material.dart';
import 'package:zzdesk/common/widgets/brand_icon.dart';
import 'package:zzdesk/common/widgets/app_design.dart';
import 'package:zzdesk/common.dart';
import 'package:zzdesk/desktop/widgets/install_directory_confirmation.dart';
import 'package:zzdesk/desktop/widgets/tabbar_widget.dart';
import 'package:zzdesk/models/platform_model.dart';
import 'package:zzdesk/models/state_model.dart';
import 'package:get/get.dart';
import 'package:path/path.dart';
import 'package:url_launcher/url_launcher_string.dart';
import 'package:window_manager/window_manager.dart';

class InstallPage extends StatefulWidget {
  const InstallPage({Key? key}) : super(key: key);

  @override
  State<InstallPage> createState() => _InstallPageState();
}

class _InstallPageState extends State<InstallPage> {
  final tabController = DesktopTabController(tabType: DesktopTabType.main);

  _InstallPageState() {
    Get.put<DesktopTabController>(tabController);
    const label = "install";
    tabController.add(TabInfo(
        key: label,
        label: label,
        closable: false,
        page: InstallPageBody(
          key: const ValueKey(label),
        )));
  }

  @override
  void dispose() {
    super.dispose();
    Get.delete<DesktopTabController>();
  }

  @override
  Widget build(BuildContext context) {
    return DragToResizeArea(
      resizeEdgeSize: stateGlobal.resizeEdgeSize.value,
      enableResizeEdges: windowManagerEnableResizeEdges,
      child: Container(
        child: Scaffold(
            backgroundColor: Theme.of(context).colorScheme.background,
            body: DesktopTab(controller: tabController)),
      ),
    );
  }
}

class InstallPageBody extends StatefulWidget {
  const InstallPageBody({Key? key}) : super(key: key);

  @override
  State<InstallPageBody> createState() => _InstallPageBodyState();
}

class _InstallPageBodyState extends State<InstallPageBody>
    with WindowListener {
  static const _printerStatusTimeout = Duration(seconds: 5);

  late final TextEditingController controller;
  final RxBool startmenu = true.obs;
  final RxBool desktopicon = true.obs;
  final RxBool printer = false.obs;
  final RxBool showProgress = false.obs;
  final RxBool btnEnabled = true.obs;
  final RxBool cancelEnabled = true.obs;
  // todo move to theme.
  final buttonStyle = OutlinedButton.styleFrom(
    textStyle: TextStyle(fontSize: 14, fontWeight: FontWeight.normal),
    padding: const EdgeInsets.symmetric(vertical: 10, horizontal: 12),
    shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(AppRadius.control)),
  );

  _InstallPageBodyState() {
    controller = TextEditingController(text: bind.installInstallPath());
    final installOptions = jsonDecode(bind.installInstallOptions());
    startmenu.value = installOptions['STARTMENUSHORTCUTS'] != '0';
    desktopicon.value = installOptions['DESKTOPSHORTCUTS'] != '0';
    printer.value = installOptions['PRINTER'] == '1';
  }

  Future<void> _loadPrinterStatus() async {
    btnEnabled.value = false;
    showProgress.value = true;
    try {
      final status = await bind
          .mainGetCommon(key: 'is-printer-installed')
          .timeout(_printerStatusTimeout);
      printer.value = status == 'true';
      if (status != 'true' && status != 'false') {
        debugPrint('Failed to check printer installation status: $status');
      }
    } catch (e) {
      printer.value = false;
      debugPrint('Failed to check printer installation status: $e');
    } finally {
      showProgress.value = false;
      btnEnabled.value = true;
    }
  }

  @override
  void initState() {
    windowManager.addListener(this);
    super.initState();
    if (printer.value) {
      _loadPrinterStatus();
    }
  }

  @override
  void dispose() {
    windowManager.removeListener(this);
    controller.dispose();
    super.dispose();
  }

  @override
  void onWindowClose() {
    gFFI.close();
    super.onWindowClose();
    windowManager.setPreventClose(false);
    windowManager.close();
  }

  Widget Option(BuildContext context, RxBool option, {String label = ''}) {
    return Obx(() {
      final enabled = btnEnabled.value;
      return InkWell(
        borderRadius: BorderRadius.circular(AppRadius.control),
        onTap: enabled ? () => option.value = !option.value : null,
        child: Row(
          children: [
            Checkbox(
              visualDensity: VisualDensity(horizontal: -4, vertical: -4),
              value: option.value,
              onChanged: enabled ? (v) => option.value = !option.value : null,
            ).marginOnly(right: 8),
            Expanded(
              child: Text(
                translate(label),
                style: TextStyle(
                  color: enabled ? null : Theme.of(context).disabledColor,
                ),
              ),
            ),
          ],
        ),
      );
    });
  }

  @override
  Widget build(BuildContext context) {
    final double em = 13;
    final colors = Theme.of(context).colorScheme;
    return Scaffold(
        backgroundColor: MyTheme.workspace(context),
        body: SingleChildScrollView(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(translate('Installation'),
                  style: Theme.of(context)
                      .textTheme
                      .headlineSmall
                      ?.copyWith(fontWeight: FontWeight.normal)),
              InstallPathLayout(
                label: Text('${translate('Installation Path')}:'),
                field: TextField(
                  controller: controller,
                  readOnly: true,
                  decoration: InputDecoration(
                    contentPadding: EdgeInsets.all(0.75 * em),
                  ),
                ).workaroundFreezeLinuxMint(),
                action: Obx(
                  () => OutlinedButton.icon(
                    icon: const ZZDeskIcon(ZZDeskGlyph.folder, size: 18),
                    onPressed: btnEnabled.value ? selectInstallPath : null,
                    style: buttonStyle,
                    label: Text(translate('Change Path')),
                  ),
                ),
                warning: ValueListenableBuilder<TextEditingValue>(
                  valueListenable: controller,
                  builder: (context, value, child) =>
                      InstallDirectoryWarning(directoryPath: value.text),
                ),
              ).marginSymmetric(vertical: 2 * em),
              Option(context, startmenu, label: 'Create start menu shortcuts')
                  .marginOnly(bottom: 7),
              Option(context, desktopicon, label: 'Create desktop icon')
                  .marginOnly(bottom: 7),
              Option(context, printer, label: 'Install {$appName} Printer'),
              Container(
                  padding: EdgeInsets.all(12),
                  decoration: BoxDecoration(
                    color: MyTheme.activeTint(context),
                    borderRadius: BorderRadius.circular(AppRadius.control),
                    border: Border.all(color: MyTheme.separator(context)),
                  ),
                  child: Row(
                    children: [
                      ZZDeskIcon(ZZDeskGlyph.info,
                              size: 24, color: colors.primary)
                          .marginOnly(right: 12),
                      Expanded(
                        child: Text(translate('agreement_tip')),
                      ),
                    ],
                  )).marginSymmetric(vertical: 2 * em),
              Obx(() => showProgress.value
                  ? const Padding(
                      padding: EdgeInsets.only(bottom: 12),
                      child: LinearProgressIndicator(minHeight: 8),
                    )
                  : const SizedBox.shrink()),
              Align(
                alignment: Alignment.centerRight,
                child: Wrap(
                  alignment: WrapAlignment.end,
                  spacing: 10,
                  runSpacing: 10,
                  children: [
                    Obx(
                      () => OutlinedButton.icon(
                        icon: const ZZDeskIcon(ZZDeskGlyph.close, size: 18),
                        label: Text(translate('Cancel')),
                        onPressed: cancelEnabled.value
                            ? () => windowManager.close()
                            : null,
                        style: buttonStyle,
                      ),
                    ),
                    Obx(
                      () => ElevatedButton.icon(
                        icon: const ZZDeskIcon(ZZDeskGlyph.check, size: 18),
                        label: Text(translate('Accept and Install')),
                        onPressed: btnEnabled.value ? install : null,
                        style: buttonStyle,
                      ),
                    ),
                    Offstage(
                      offstage: bind.installShowRunWithoutInstall(),
                      child: Obx(
                        () => OutlinedButton.icon(
                          icon: const ZZDeskIcon(ZZDeskGlyph.display, size: 18),
                          label: Text(translate('Run without install')),
                          onPressed: btnEnabled.value
                              ? () => bind.installRunWithoutInstall()
                              : null,
                          style: buttonStyle,
                        ),
                      ),
                    ),
                  ],
                ),
              )
            ],
          ).paddingSymmetric(horizontal: 3 * em, vertical: 2 * em),
        ));
  }

  Future<void> install() async {
    if (!btnEnabled.value) return;
    final installPath = controller.text;
    do_install() {
      btnEnabled.value = false;
      cancelEnabled.value = false;
      showProgress.value = true;
      String args = '';
      if (startmenu.value) args += ' startmenu';
      if (desktopicon.value) args += ' desktopicon';
      if (printer.value) args += ' printer';
      bind.installInstallMe(options: args, path: installPath);
    }

    btnEnabled.value = false;
    try {
      final confirmed =
          await confirmInstallDirectory(this.context, targetPath: installPath);
      if (!mounted || !confirmed) return;
      do_install();
    } finally {
      if (mounted && !showProgress.value) btnEnabled.value = true;
    }
  }

  void selectInstallPath() async {
    String? install_path = await FilePicker.platform
        .getDirectoryPath(initialDirectory: controller.text);
    if (install_path != null) {
      controller.text = join(install_path, await bind.mainGetAppName());
    }
  }
}

/// Keep path editing and its warning in one visual group. Compact windows
/// stack the same controls, without changing the folder picker or install logic.
class InstallPathLayout extends StatelessWidget {
  const InstallPathLayout(
      {super.key,
      required this.label,
      required this.field,
      required this.action,
      required this.warning});
  final Widget label, field, action, warning;

  @override
  Widget build(BuildContext context) => LayoutBuilder(
        builder: (context, constraints) {
          if (constraints.maxWidth < AppBreakpoints.compact) {
            return Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  label,
                  const SizedBox(height: AppSpacing.sm),
                  field,
                  warning,
                  const SizedBox(height: AppSpacing.sm),
                  Align(alignment: Alignment.centerRight, child: action),
                ]);
          }
          return Table(
            columnWidths: const {
              0: IntrinsicColumnWidth(),
              2: IntrinsicColumnWidth()
            },
            defaultVerticalAlignment: TableCellVerticalAlignment.middle,
            children: [
              TableRow(children: [
                label.marginOnly(right: 10),
                field.marginOnly(right: 10),
                action
              ]),
              TableRow(children: [
                const SizedBox.shrink(),
                warning.marginOnly(right: 10),
                const SizedBox.shrink()
              ]),
            ],
          );
        },
      );
}
