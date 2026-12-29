import 'dart:async';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/cupertino.dart' show CupertinoButton;
import 'home_page.dart';
import 'package:zzdesk/common/widgets/brand_icon.dart';
import 'package:zzdesk/common/widgets/app_design.dart';
import 'package:flutter_breadcrumb/flutter_breadcrumb.dart';
import 'package:zzdesk/models/file_model.dart';
import 'package:get/get.dart';
import 'package:toggle_switch/toggle_switch.dart';

import '../../common.dart';
import '../../common/widgets/dialog.dart';
import '../../consts.dart';
import '../../utils/android_documents.dart';
import '../widgets/mobile_transfer_tasks.dart';

class FileManagerPage extends StatefulWidget {
  FileManagerPage(
      {Key? key,
      required this.id,
      this.loginMethod = '',
      this.password,
      this.isSharedPassword,
      this.forceRelay})
      : super(key: key);
  final String id;
  final String loginMethod;
  final String? password;
  final bool? isSharedPassword;
  final bool? forceRelay;

  @override
  State<StatefulWidget> createState() => _FileManagerPageState();
}

enum SelectMode { local, remote, none }

extension SelectModeEq on SelectMode {
  bool eq(bool? currentIsLocal) {
    if (currentIsLocal == null) {
      return false;
    }
    if (currentIsLocal) {
      return this == SelectMode.local;
    } else {
      return this == SelectMode.remote;
    }
  }
}

extension SelectModeExt on Rx<SelectMode> {
  void toggle(bool currentIsLocal) {
    switch (value) {
      case SelectMode.local:
        value = SelectMode.none;
        break;
      case SelectMode.remote:
        value = SelectMode.none;
        break;
      case SelectMode.none:
        if (currentIsLocal) {
          value = SelectMode.local;
        } else {
          value = SelectMode.remote;
        }
        break;
    }
  }
}

/// System Back belongs to the current file pane, not the connection route.
/// Explicit, confirmed session close remains the titlebar action.
class FileManagerBackScope extends StatelessWidget {
  const FileManagerBackScope({
    super.key,
    required this.hasSelection,
    required this.cancelSelection,
    required this.goBack,
    required this.child,
  });

  final bool Function() hasSelection;
  final VoidCallback cancelSelection;
  final VoidCallback goBack;
  final Widget child;

  @override
  Widget build(BuildContext context) => PopScope<Object?>(
        canPop: false,
        onPopInvokedWithResult: (didPop, _) {
          if (didPop) return;
          if (hasSelection()) {
            cancelSelection();
          } else {
            goBack();
          }
        },
        child: child,
      );
}

class _FileManagerPageState extends State<FileManagerPage> {
  final model = gFFI.fileModel;
  final selectMode = SelectMode.none.obs;

  var showLocal = true;

  FileController get currentFileController =>
      showLocal ? model.localController : model.remoteController;
  FileDirectory get currentDir => currentFileController.directory.value;
  DirectoryOptions get currentOptions => currentFileController.options.value;
  final _uniqueKey = UniqueKey();
  final _dismissedTransferPanels = <int>{}.obs;

  void _openTransferTasks() {
    showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      useSafeArea: true,
      builder: (context) => FractionallySizedBox(
        heightFactor: .88,
        child: MobileTransferTasks(controller: model.jobController),
      ),
    );
  }

  void _dismissTransferPanel(JobProgress job) {
    if (job.type == JobType.transfer) {
      // Keep job events and history available to the task center.
      _dismissedTransferPanels.add(job.id);
      _dismissedTransferPanels.addAll(model.jobController.jobTable
          .where((item) => item.type == JobType.transfer &&
              (item.state == JobState.done || item.state == JobState.error))
          .map((item) => item.id));
    } else {
      model.jobController.jobTable
          .removeWhere((item) => item.type != JobType.transfer);
    }
  }

  Future<T> _runAndroidDocumentPicker<T>(Future<T> Function() action) async {
    gFFI.ffiModel.beginAndroidDocumentPicker();
    try {
      return await action();
    } finally {
      gFFI.ffiModel.endAndroidDocumentPicker();
    }
  }

  Future<void> _importFiles() async {
    var imported = 0;
    var failed = false;
    final importController = currentFileController;
    final importDirectory = currentDir.path;
    final importIsWindows = currentOptions.isWindows;
    try {
      final selectedFiles = await _runAndroidDocumentPicker(() =>
          gFFI.invokeMethodWithResult<List<dynamic>>(
              AndroidChannel.kPickImportFiles));
      if (selectedFiles == null || selectedFiles.isEmpty) return;

      for (final selected in selectedFiles) {
        final uri = (selected as Map<dynamic, dynamic>)['uri'] as String?;
        final selectedName = selected['name'] as String?;
        final name = selectedName?.replaceAll('\\', '/').split('/').last;
        if (uri == null ||
            name == null ||
            !PathUtil.validName(name, importIsWindows)) {
          failed = true;
          continue;
        }
        final destination =
            PathUtil.join(importDirectory, name, importIsWindows);
        var overwrite = false;
        if (await File(destination).exists()) {
          final overwriteResult = await model.showFileConfirmDialog(
              translate('Overwrite'), destination, false, false);
          if (overwriteResult == false) break;
          if (overwriteResult != true) continue;
          overwrite = true;
        }
        try {
          final success = await gFFI.invokeMethod(AndroidChannel.kImportFile,
              {'uri': uri, 'path': destination, 'overwrite': overwrite});
          if (success == true) {
            imported++;
          } else {
            failed = true;
          }
        } catch (e) {
          failed = true;
          debugPrint('Failed to import $name: $e');
        }
      }
    } catch (e) {
      failed = true;
      debugPrint('Failed to select files for import: $e');
    }
    await importController.refresh();
    if (failed) {
      showToast(translate('Failed'));
    } else if (imported > 0) {
      showToast(translate('Successful'));
    }
  }

  Future<void> _changeLocalStorage({required bool workspace}) async {
    try {
      final path = workspace
          ? await AndroidDocuments.workspace()
          : (await AndroidDocuments.selectFolder())?['path'] as String?;
      if (path == null || !mounted) return;
      final previousHome = model.localController.homePath;
      model.localController.homePath = path;
      try {
        if (await model.localController.openDirectory(path, isBack: true)) {
          model.localController.history.clear();
        } else {
          model.localController.homePath = previousHome;
        }
      } catch (_) {
        model.localController.homePath = previousHome;
        rethrow;
      }
    } catch (error) {
      showToast(error.toString());
    }
  }

  Future<void> _exportFile(Entry entry) async {
    try {
      final exported = await _runAndroidDocumentPicker(() =>
          gFFI.invokeMethod(AndroidChannel.kExportFile, {'path': entry.path}));
      if (exported == true) {
        showToast(translate('Successful'));
      }
    } catch (e) {
      debugPrint('Failed to export ${entry.name}: $e');
      showToast(translate('Failed'));
    }
  }

  Future<void> _importFolder() async {
    final importController = currentFileController;
    final importDirectory = currentDir.path;
    final importIsWindows = currentOptions.isWindows;
    try {
      final picked = await _runAndroidDocumentPicker(() =>
          gFFI.invokeMethodWithResult<Map<dynamic, dynamic>>(
              AndroidChannel.kPickImportDirectory));
      if (picked == null || picked.isEmpty) return;
      final uri = picked['uri'] as String?;
      final name =
          (picked['name'] as String?)?.replaceAll('\\', '/').split('/').last;
      if (uri == null ||
          name == null ||
          name == '.' ||
          name == '..' ||
          !PathUtil.validName(name, importIsWindows)) {
        showToast(translate('Failed'));
        return;
      }
      final destination = PathUtil.join(importDirectory, name, importIsWindows);
      final destinationType = await FileSystemEntity.type(destination);
      var overwrite = false;
      if (destinationType == FileSystemEntityType.directory) {
        final overwriteResult = await model.showFileConfirmDialog(
            translate('Overwrite'), destination, false, false);
        if (overwriteResult != true) return;
        overwrite = true;
      } else if (destinationType != FileSystemEntityType.notFound) {
        showToast(translate('Failed'));
        return;
      }
      final success = await gFFI.invokeMethod(AndroidChannel.kImportDirectory,
          {'uri': uri, 'path': destination, 'overwrite': overwrite});
      if (success == true) {
        showToast(translate('Successful'));
      } else {
        showToast(translate('Failed'));
      }
    } catch (e) {
      debugPrint('Failed to import folder: $e');
      showToast(translate('Failed'));
    }
    await importController.refresh();
  }

  Future<void> _exportItems(SelectedItems items) async {
    await _exportPaths(items.items.map((e) => e.path));
  }

  Future<void> _exportLogs() async {
    final String home;
    try {
      home = await AndroidDocuments.workspace();
    } catch (error) {
      showToast(error.toString());
      return;
    }
    final appDir = PathUtil.join(home, appName, false);
    final paths = [
      PathUtil.join(appDir, 'Logs', false),
      PathUtil.join(appDir, 'ScreenRecord', false),
    ].where((p) => File(p).existsSync() || Directory(p).existsSync()).toList();
    await _exportPaths(paths, includeDocumentLogs: true);
  }

  Future<void> _exportPaths(Iterable<String> paths,
      {bool includeDocumentLogs = false}) async {
    try {
      final result = await _runAndroidDocumentPicker(() => gFFI
              .invokeMethodWithResult<Map<dynamic, dynamic>>(
                  AndroidChannel.kExportFiles, {
            'paths': paths.toList(),
            if (includeDocumentLogs) 'documentLogs': true,
          }));
      if (result == null) return;
      final exported = result['exported'] as int? ?? 0;
      final failed = result['failed'] as int? ?? 0;
      if (includeDocumentLogs && exported > 0 && failed > 0) {
        showToast('${translate('Successful')}: $exported, '
            '${translate('Failed')}: $failed');
      } else if (failed > 0 || (includeDocumentLogs && exported == 0)) {
        showToast(translate('Failed'));
      } else if (exported > 0) {
        showToast(translate('Successful'));
      }
    } catch (e) {
      debugPrint('Failed to export paths: $e');
      showToast(translate('Failed'));
    }
  }

  @override
  void initState() {
    super.initState();
    gFFI.fileModel.restoreSortStyle();
    gFFI.start(widget.id,
        isFileTransfer: true,
        loginMethod: widget.loginMethod,
        password: widget.password,
        isSharedPassword: widget.isSharedPassword,
        forceRelay: widget.forceRelay);
    WidgetsBinding.instance.addPostFrameCallback((_) {
      gFFI.dialogManager
          .showLoading(translate('Connecting...'), onCancel: closeConnection);
    });
    gFFI.ffiModel.updateEventListener(gFFI.sessionId, widget.id);
    WakelockManager.enable(_uniqueKey);
  }

  @override
  void dispose() {
    model.close().whenComplete(() {
      gFFI.close();
      gFFI.dialogManager.dismissAll();
      WakelockManager.disable(_uniqueKey);
    });
    model.jobController.clear();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => FileManagerBackScope(
      hasSelection: () => selectMode.value != SelectMode.none,
      cancelSelection: () {
        selectMode.value = SelectMode.none;
        setState(() {});
      },
      goBack: () => currentFileController.goBack(),
      child: Theme(
          data: mobileBrandInteractionTheme(context),
          child: Scaffold(
            backgroundColor: MyTheme.workspace(context),
            appBar: AppBar(
              backgroundColor: mobileBrandSurface(context),
              foregroundColor: Theme.of(context).colorScheme.onSurface,
              elevation: 0,
              shape:
                  Border(bottom: BorderSide(color: mobileBrandLine(context))),
              leading: Row(children: [
                IconButton(
                    icon: ZZDeskIcon(ZZDeskGlyph.close, size: 20),
                    onPressed: () => clientClose(gFFI.sessionId, gFFI)),
              ]),
              centerTitle: true,
              title: ToggleSwitch(
                initialLabelIndex: showLocal ? 0 : 1,
                activeBgColor: [MyTheme.surface(context)],
                activeFgColor: mobileBrandActionColor(context),
                inactiveBgColor: MyTheme.workspace(context),
                inactiveFgColor: MyTheme.secondaryText(context),
                totalSwitches: 2,
                minWidth: MediaQuery.of(context).size.width < 350 ? 78 : 100,
                fontSize: 13,
                iconSize: 18,
                labels: [translate("Local"), translate("Remote")],
                onToggle: (index) {
                  final current = showLocal ? 0 : 1;
                  if (index != current) {
                    setState(() => showLocal = !showLocal);
                  }
                },
              ),
              actions: [
                PopupMenuButton<String>(
                    elevation: 3,
                    color: mobileBrandSurface(context),
                    shape: RoundedRectangleBorder(
                        borderRadius: BorderRadius.circular(10),
                        side: BorderSide(color: mobileBrandLine(context))),
                    tooltip: "",
                    icon: ZZDeskIcon(ZZDeskGlyph.more, size: 20),
                    itemBuilder: (context) {
                      return [
                        PopupMenuItem(
                          value: 'transfer_tasks',
                          child: Row(children: [
                            ZZDeskIcon(ZZDeskGlyph.folderTransfer, size: 20),
                            SizedBox(width: 8),
                            Flexible(child: Text(translate('Transfer tasks'))),
                          ]),
                        ),
                        if (isAndroid && showLocal) ...[
                          PopupMenuItem(
                            value: 'workspace',
                            child: Row(
                              children: [
                                ZZDeskIcon(ZZDeskGlyph.folder, size: 20),
                                SizedBox(width: 8),
                                Flexible(
                                    child: Text(translate('ZZDesk storage'))),
                              ],
                            ),
                          ),
                          PopupMenuItem(
                            value: 'choose_folder',
                            child: Row(
                              children: [
                                ZZDeskIcon(ZZDeskGlyph.folder, size: 20),
                                SizedBox(width: 8),
                                Flexible(
                                    child:
                                        Text('${translate('Other folders')}…')),
                              ],
                            ),
                          ),
                          const PopupMenuDivider(),
                        ],
                        PopupMenuItem(
                          child: Row(
                            children: [
                              ZZDeskIcon(ZZDeskGlyph.refresh, size: 20),
                              SizedBox(width: 8),
                              Flexible(child: Text(translate("Refresh File")))
                            ],
                          ),
                          value: "refresh",
                        ),
                        if (isAndroid &&
                            !AndroidDocuments.isPath(currentDir.path))
                          PopupMenuItem(
                            enabled: showLocal && currentDir.path.isNotEmpty,
                            value: "import",
                            child: Row(
                              children: [
                                ZZDeskIcon(ZZDeskGlyph.plus, size: 20),
                                SizedBox(width: 8),
                                Flexible(child: Text(translate("Add")))
                              ],
                            ),
                          ),
                        if (isAndroid &&
                            !AndroidDocuments.isPath(currentDir.path))
                          PopupMenuItem(
                            enabled: showLocal && currentDir.path.isNotEmpty,
                            value: "import_folder",
                            child: Row(
                              children: [
                                ZZDeskIcon(ZZDeskGlyph.folderTransfer,
                                    size: 20),
                                SizedBox(width: 8),
                                Flexible(
                                    child: Text(translate("Import Folder")))
                              ],
                            ),
                          ),
                        if (isAndroid)
                          PopupMenuItem(
                            enabled: showLocal && currentDir.path.isNotEmpty,
                            value: "export_logs",
                            child: Row(
                              children: [
                                ZZDeskIcon(ZZDeskGlyph.file, size: 20),
                                SizedBox(width: 8),
                                Flexible(child: Text(translate("Export Logs")))
                              ],
                            ),
                          ),
                        PopupMenuItem(
                          enabled: currentDir.path != "/",
                          child: Row(
                            children: [
                              ZZDeskIcon(ZZDeskGlyph.check, size: 20),
                              SizedBox(width: 8),
                              Flexible(child: Text(translate("Multi Select")))
                            ],
                          ),
                          value: "select",
                        ),
                        PopupMenuItem(
                          enabled: currentDir.path != "/",
                          child: Row(
                            children: [
                              ZZDeskIcon(ZZDeskGlyph.folderPlus, size: 20),
                              SizedBox(width: 8),
                              Flexible(child: Text(translate("Create Folder")))
                            ],
                          ),
                          value: "folder",
                        ),
                        PopupMenuItem(
                          enabled: currentDir.path != "/",
                          child: Row(
                            children: [
                              ZZDeskIcon(
                                  currentOptions.showHidden
                                      ? ZZDeskGlyph.checkboxChecked
                                      : ZZDeskGlyph.checkbox,
                                  size: 20),
                              SizedBox(width: 8),
                              Flexible(
                                  child: Text(translate("Show Hidden Files")))
                            ],
                          ),
                          value: "hidden",
                        )
                      ];
                    },
                    onSelected: (v) {
                      if (v == 'transfer_tasks') {
                        _openTransferTasks();
                      } else if (v == 'workspace' || v == 'choose_folder') {
                        _changeLocalStorage(workspace: v == 'workspace');
                      } else if (v == "refresh") {
                        currentFileController.refresh();
                      } else if (v == "import") {
                        _importFiles();
                      } else if (v == "import_folder") {
                        _importFolder();
                      } else if (v == "export_logs") {
                        _exportLogs();
                      } else if (v == "select") {
                        model.localController.selectedItems.clear();
                        model.remoteController.selectedItems.clear();
                        selectMode.toggle(showLocal);
                        setState(() {});
                      } else if (v == "folder") {
                        final name = TextEditingController();
                        String? errorText;
                        gFFI.dialogManager.show((setState, close, context) {
                          name.addListener(() {
                            if (errorText != null) {
                              setState(() {
                                errorText = null;
                              });
                            }
                          });
                          return CustomAlertDialog(
                              title: Text(translate("Create Folder")),
                              content: Column(
                                mainAxisSize: MainAxisSize.min,
                                children: [
                                  TextFormField(
                                    decoration: InputDecoration(
                                      labelText: translate(
                                          "Please enter the folder name"),
                                      errorText: errorText,
                                    ),
                                    controller: name,
                                  ).workaroundFreezeLinuxMint(),
                                ],
                              ),
                              actions: [
                                dialogButton("Cancel",
                                    onPressed: () => close(false),
                                    isOutline: true),
                                dialogButton("OK", onPressed: () {
                                  if (name.value.text.isNotEmpty) {
                                    if (!PathUtil.validName(
                                        name.value.text,
                                        currentFileController
                                            .options.value.isWindows)) {
                                      setState(() {
                                        errorText =
                                            translate("Invalid folder name");
                                      });
                                      return;
                                    }
                                    currentFileController.createDir(
                                        PathUtil.join(
                                            currentDir.path,
                                            name.value.text,
                                            currentOptions.isWindows));
                                    close();
                                  }
                                })
                              ]);
                        });
                      } else if (v == "hidden") {
                        currentFileController.toggleShowHidden();
                      }
                    }),
              ],
            ),
            body: showLocal
                ? FileManagerView(
                    controller: model.localController,
                    selectMode: selectMode,
                  )
                : FileManagerView(
                    controller: model.remoteController,
                    selectMode: selectMode,
                  ),
            bottomSheet: bottomSheet(),
          )));

  Widget? bottomSheet() {
    return Obx(() {
      final selectedItems = getActiveSelectedItems();
      final jobTable = model.jobController.jobTable;

      final localLabel = selectedItems?.isLocal == null
          ? ""
          : " [${selectedItems!.isLocal ? translate("Local") : translate("Remote")}]";
      if (!(selectMode.value == SelectMode.none)) {
        final selectedItemsLen =
            "${selectedItems?.items.length ?? 0} ${translate("items")}";
        if (selectedItems == null ||
            selectedItems.items.isEmpty ||
            selectMode.value.eq(showLocal)) {
          return BottomSheetBody(
              leading: ZZDeskIcon(ZZDeskGlyph.check, size: 20),
              title: translate("Selected"),
              text: selectedItemsLen + localLabel,
              onCanceled: () {
                selectedItems?.items.clear();
                selectMode.value = SelectMode.none;
                setState(() {});
              },
              actions: [
                if (isAndroid &&
                    !AndroidDocuments.isPath(currentDir.path) &&
                    selectedItems?.isLocal == true &&
                    selectedItems?.items.isNotEmpty == true) ...[
                  if (selectedItems!.items.length == 1 &&
                      selectedItems!.items.single.isFile)
                    IconButton(
                      tooltip: translate("Save as"),
                      icon: ZZDeskIcon(ZZDeskGlyph.download, size: 20),
                      onPressed: () => _exportFile(selectedItems!.items.single),
                    )
                  else
                    IconButton(
                      tooltip: translate("Export"),
                      icon: ZZDeskIcon(ZZDeskGlyph.folderTransfer, size: 20),
                      onPressed: () => _exportItems(selectedItems!),
                    ),
                ],
                IconButton(
                  icon: ZZDeskIcon(ZZDeskGlyph.swap, size: 20),
                  onPressed: () => setState(() => showLocal = !showLocal),
                ),
                IconButton(
                  icon: ZZDeskIcon(ZZDeskGlyph.delete, size: 20),
                  onPressed: selectedItems != null
                      ? () async {
                          if (selectedItems.items.isNotEmpty) {
                            await currentFileController
                                .removeAction(selectedItems);
                            selectedItems.items.clear();
                            selectMode.value = SelectMode.none;
                          }
                        }
                      : null,
                )
              ]);
        } else {
          return BottomSheetBody(
              leading: ZZDeskIcon(ZZDeskGlyph.arrowRight, size: 20),
              title: translate("Paste here?"),
              text: selectedItemsLen + localLabel,
              onCanceled: () {
                selectedItems.items.clear();
                selectMode.value = SelectMode.none;
                setState(() {});
              },
              actions: [
                IconButton(
                  icon: ZZDeskIcon(ZZDeskGlyph.swap, size: 20),
                  onPressed: () => setState(() => showLocal = !showLocal),
                ),
                IconButton(
                  icon: ZZDeskIcon(ZZDeskGlyph.paste, size: 20),
                  onPressed: () {
                    selectMode.value = SelectMode.none;
                    final otherSide = showLocal
                        ? model.remoteController
                        : model.localController;
                    final thisSideData =
                        DirectoryData(currentDir, currentOptions);
                    otherSide.sendFiles(selectedItems, thisSideData);
                    selectedItems.items.clear();
                    selectMode.value = SelectMode.none;
                  },
                )
              ]);
        }
      }

      final visibleJobs = jobTable.where((job) =>
          !_dismissedTransferPanels.contains(job.id) &&
          !job.mobileCancelRequested).toList();
      if (visibleJobs.isEmpty) {
        return Offstage();
      }

      // Find the first job that is in progress (the one actually transferring data)
      // Rust backend processes jobs sequentially, so the first inProgress job is the active one
      final activeJob = visibleJobs
              .firstWhereOrNull((job) => job.state == JobState.inProgress) ??
          visibleJobs.last;

      switch (activeJob.state) {
        case JobState.inProgress:
          return BottomSheetBody(
            leading: CircularProgressIndicator(),
            title: translate("Waiting"),
            text: "${readableFileSize(activeJob.speed)}/s",
            onCanceled: () async {
              if (activeJob.type == JobType.transfer) {
                try {
                  if (await model.jobController.cancelMobileTransfer(activeJob.id)) {
                    _dismissTransferPanel(activeJob);
                  }
                } catch (_) {
                  showToast(translate('Failed'));
                }
              } else {
                model.jobController.cancelJob(activeJob.id);
                _dismissTransferPanel(activeJob);
              }
            },
          );
        case JobState.done:
          return BottomSheetBody(
            leading: ZZDeskIcon(ZZDeskGlyph.check, size: 20),
            title: "${translate("Successful")}!",
            text: activeJob.display(),
            onCanceled: () => _dismissTransferPanel(activeJob),
          );
        case JobState.error:
          return BottomSheetBody(
            leading: ZZDeskIcon(ZZDeskGlyph.warning, size: 20),
            title: "${translate("Error")}!",
            text: activeJob.err,
            onCanceled: () => _dismissTransferPanel(activeJob),
          );
        case JobState.none:
          break;
        case JobState.paused:
          // TODO: Handle this case.
          break;
      }
      return Offstage();
    });
  }

  SelectedItems? getActiveSelectedItems() {
    final localSelectedItems = model.localController.selectedItems;
    final remoteSelectedItems = model.remoteController.selectedItems;

    if (localSelectedItems.items.isNotEmpty &&
        remoteSelectedItems.items.isNotEmpty) {
      // assert unreachable
      debugPrint("Wrong SelectedItems state, reset");
      localSelectedItems.clear();
      remoteSelectedItems.clear();
    }

    if (localSelectedItems.items.isEmpty && remoteSelectedItems.items.isEmpty) {
      return null;
    }

    if (localSelectedItems.items.length > remoteSelectedItems.items.length) {
      return localSelectedItems;
    } else {
      return remoteSelectedItems;
    }
  }
}

class FileManagerView extends StatefulWidget {
  final FileController controller;
  final Rx<SelectMode> selectMode;

  FileManagerView({required this.controller, required this.selectMode});

  @override
  State<StatefulWidget> createState() => _FileManagerViewState();
}

class _FileManagerViewState extends State<FileManagerView> {
  final _listScrollController = ScrollController();
  final _breadCrumbScroller = ScrollController();
  late final ascending = Rx<bool>(controller.sortAscending);

  bool get isLocal => widget.controller.isLocal;
  FileController get controller => widget.controller;
  SelectedItems get _selectedItems => widget.controller.selectedItems;

  @override
  void initState() {
    super.initState();
    controller.directory.listen((e) => breadCrumbScrollToEnd());
  }

  @override
  Widget build(BuildContext context) {
    return Column(children: [
      headTools(),
      Expanded(child: Obx(() {
        final entries = controller.directory.value.entries;
        return ListView.builder(
          controller: _listScrollController,
          itemCount: entries.length + 1,
          itemBuilder: (context, index) {
            if (index >= entries.length) {
              return listTail();
            }
            var selected = false;
            if (widget.selectMode.value != SelectMode.none) {
              selected = _selectedItems.items.contains(entries[index]);
            }

            final sizeStr = entries[index].isFile
                ? readableFileSize(entries[index].size.toDouble())
                : "";

            final showCheckBox = () {
              return widget.selectMode.value != SelectMode.none &&
                  widget.selectMode.value.eq(controller.selectedItems.isLocal);
            }();
            return Card(
              color: MyTheme.surface(context),
              surfaceTintColor: Colors.transparent,
              elevation: 0,
              margin: const EdgeInsets.symmetric(horizontal: 12, vertical: 3),
              shape: RoundedRectangleBorder(
                borderRadius: BorderRadius.circular(AppRadius.panel),
                side: BorderSide(color: MyTheme.separator(context)),
              ),
              clipBehavior: Clip.antiAlias,
              child: ListTile(
                leading: entries[index].isDrive
                    ? Padding(
                        padding: EdgeInsets.symmetric(vertical: 8),
                        child: Image(
                            image: iconHardDrive,
                            fit: BoxFit.scaleDown,
                            color: Theme.of(context)
                                .iconTheme
                                .color
                                ?.withOpacity(0.7)))
                    : Container(
                        width: 36,
                        height: 36,
                        decoration: BoxDecoration(
                          color: MyTheme.activeTint(context),
                          borderRadius:
                              BorderRadius.circular(AppRadius.control),
                        ),
                        alignment: Alignment.center,
                        child: ZZDeskIcon(
                          entries[index].isFile
                              ? ZZDeskGlyph.file
                              : ZZDeskGlyph.folder,
                          size: 21,
                          color: mobileBrandActionColor(context),
                        ),
                      ),
                title: Text(entries[index].name),
                selected: selected,
                selectedTileColor: MyTheme.activeTint(context),
                subtitle: entries[index].isDrive
                    ? null
                    : Text(
                        "${entries[index].lastModified().toString().replaceAll(".000", "")}   $sizeStr",
                        style: TextStyle(
                            fontSize: 12,
                            color: MyTheme.secondaryText(context)),
                      ),
                trailing: entries[index].isDrive
                    ? null
                    : showCheckBox
                        ? Checkbox(
                            value: selected,
                            onChanged: (v) {
                              if (v == null) return;
                              if (v && !selected) {
                                _selectedItems.add(entries[index]);
                              } else if (!v && selected) {
                                _selectedItems.remove(entries[index]);
                              }
                              setState(() {});
                            })
                        : PopupMenuButton<String>(
                            elevation: 3,
                            color: mobileBrandSurface(context),
                            shape: RoundedRectangleBorder(
                                borderRadius: BorderRadius.circular(10),
                                side: BorderSide(
                                    color: mobileBrandLine(context))),
                            tooltip: "",
                            icon: ZZDeskIcon(ZZDeskGlyph.more, size: 20),
                            itemBuilder: (context) {
                              return [
                                PopupMenuItem(
                                  child: Text(translate("Delete")),
                                  value: "delete",
                                ),
                                PopupMenuItem(
                                  child: Text(translate("Multi Select")),
                                  value: "multi_select",
                                ),
                                PopupMenuItem(
                                  child: Text(translate("Properties")),
                                  value: "properties",
                                  enabled: false,
                                ),
                                if (!entries[index].isDrive)
                                  PopupMenuItem(
                                    child: Text(translate("Rename")),
                                    value: "rename",
                                  )
                              ];
                            },
                            onSelected: (v) {
                              if (v == "delete") {
                                final items = SelectedItems(isLocal: isLocal);
                                items.add(entries[index]);
                                controller.removeAction(items);
                              } else if (v == "multi_select") {
                                _selectedItems.clear();
                                widget.selectMode.toggle(isLocal);
                                setState(() {});
                              } else if (v == "rename") {
                                controller.renameAction(
                                    entries[index], isLocal);
                              }
                            }),
                onTap: () {
                  if (showCheckBox) {
                    if (selected) {
                      _selectedItems.remove(entries[index]);
                    } else {
                      _selectedItems.add(entries[index]);
                    }
                    setState(() {});
                    return;
                  }
                  if (entries[index].isDirectory || entries[index].isDrive) {
                    controller.openDirectory(entries[index].path);
                  } else {
                    // Perform file-related tasks.
                  }
                },
                onLongPress: entries[index].isDrive
                    ? null
                    : () {
                        _selectedItems.clear();
                        widget.selectMode.toggle(isLocal);
                        if (widget.selectMode.value != SelectMode.none) {
                          _selectedItems.add(entries[index]);
                        }
                        setState(() {});
                      },
              ),
            );
          },
        );
      }))
    ]);
  }

  void breadCrumbScrollToEnd() {
    Future.delayed(Duration(milliseconds: 200), () {
      if (_breadCrumbScroller.hasClients) {
        _breadCrumbScroller.animateTo(
            _breadCrumbScroller.position.maxScrollExtent,
            duration: Duration(milliseconds: 200),
            curve: Curves.fastLinearToSlowEaseIn);
      }
    });
  }

  Widget headTools() => Container(
          child: Row(
        children: [
          Expanded(child: Obx(() {
            final home = controller.options.value.home;
            final isWindows = controller.options.value.isWindows;
            return BreadCrumb(
              items: getPathBreadCrumbItems(controller.shortPath, isWindows,
                  () => controller.goToHomeDirectory(), (list) {
                var path = "";
                if (home.startsWith(list[0])) {
                  // absolute path
                  for (var item in list) {
                    path = PathUtil.join(path, item, isWindows);
                  }
                } else {
                  path += home;
                  for (var item in list) {
                    path = PathUtil.join(path, item, isWindows);
                  }
                }
                controller.openDirectory(path);
              }),
              divider: ZZDeskIcon(ZZDeskGlyph.chevronRight, size: 16),
              overflow: ScrollableOverflow(controller: _breadCrumbScroller),
            );
          })),
          Row(
            children: [
              IconButton(
                icon: ZZDeskIcon(ZZDeskGlyph.arrowLeft, size: 20),
                onPressed: controller.goBack,
              ),
              IconButton(
                icon: ZZDeskIcon(ZZDeskGlyph.arrowUp, size: 20),
                onPressed: controller.goToParentDirectory,
              ),
              PopupMenuButton<SortBy>(
                  elevation: 3,
                  color: mobileBrandSurface(context),
                  shape: RoundedRectangleBorder(
                      borderRadius: BorderRadius.circular(10),
                      side: BorderSide(color: mobileBrandLine(context))),
                  tooltip: "",
                  icon: ZZDeskIcon(ZZDeskGlyph.sort, size: 20),
                  itemBuilder: (context) {
                    return SortBy.values
                        .map((e) => PopupMenuItem(
                              child: Text(translate(e.toString())),
                              value: e,
                            ))
                        .toList();
                  },
                  onSelected: (sortBy) {
                    // If selecting the same sort option, flip the order
                    // If selecting a different sort option, use ascending order
                    if (controller.sortBy.value == sortBy) {
                      ascending.value = !controller.sortAscending;
                    } else {
                      ascending.value = true;
                    }
                    controller.changeSortStyle(sortBy,
                        ascending: ascending.value);
                  }),
            ],
          )
        ],
      ));

  Widget listTail() => Obx(() => Container(
        constraints: const BoxConstraints(minHeight: 100),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Padding(
              padding: EdgeInsets.fromLTRB(30, 5, 30, 0),
              child: Text(
                AndroidDocuments.displayPath(controller.directory.value.path),
                style: TextStyle(color: MyTheme.darkGray),
              ),
            ),
            Padding(
              padding: EdgeInsets.all(2),
              child: Text(
                "${translate("Total")}: ${controller.directory.value.entries.length} ${translate("items")}",
                style: TextStyle(color: MyTheme.darkGray),
              ),
            )
          ],
        ),
      ));

  List<BreadCrumbItem> getPathBreadCrumbItems(String shortPath, bool isWindows,
      void Function() onHome, void Function(List<String>) onPressed) {
    final list = PathUtil.split(shortPath, isWindows);
    final breadCrumbList = [
      BreadCrumbItem(
          content: IconButton(
        icon: const ZZDeskIcon(ZZDeskGlyph.home, size: 20),
        onPressed: onHome,
      ))
    ];
    breadCrumbList.addAll(list.asMap().entries.map((e) => BreadCrumbItem(
        content: TextButton(
            child: Text(e.value),
            style:
                ButtonStyle(minimumSize: MaterialStateProperty.all(Size(0, 0))),
            onPressed: () => onPressed(list.sublist(0, e.key + 1))))));
    return breadCrumbList;
  }
}

class BottomSheetBody extends StatelessWidget {
  BottomSheetBody(
      {required this.leading,
      required this.title,
      required this.text,
      this.onCanceled,
      this.actions});

  final Widget leading;
  final String title;
  final String text;
  final VoidCallback? onCanceled;
  final List<IconButton>? actions;

  @override
  BottomSheet build(BuildContext context) {
    // ignore: no_leading_underscores_for_local_identifiers
    final _actions = actions ?? [];
    final apple = Theme.of(context).platform == TargetPlatform.iOS;
    final panelRadius = apple ? AppRadius.iosSheet : AppRadius.panel;
    // This is an ongoing transfer/status panel, not a dismissible modal.
    // Keep the original explicit cancellation policy; no fake grab handle.
    return BottomSheet(
      backgroundColor: apple ? Colors.transparent : null,
      elevation: apple ? AppElevation.surface : null,
      builder: (BuildContext context) {
        final mediaQuery = MediaQuery.of(context);
        final view = View.maybeOf(context);
        final viewBottomPadding = view != null && view.devicePixelRatio > 0
            ? view.padding.bottom / view.devicePixelRatio
            : 0.0;
        final bottomInset = mediaQuery.padding.bottom > viewBottomPadding
            ? mediaQuery.padding.bottom
            : viewBottomPadding;
        final enlargedText = mediaQuery.textScaler.scale(14) > 18.2;
        final info = Row(
          children: [
            leading,
            const SizedBox(width: 8),
            Expanded(
              child: Column(
                mainAxisSize: MainAxisSize.min,
                mainAxisAlignment: MainAxisAlignment.center,
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(title,
                      maxLines: enlargedText ? 2 : 1,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(
                          fontSize: apple
                              ? AppTypography.iosBody
                              : AppTypography.body)),
                  Text(text,
                      maxLines: enlargedText ? 2 : 1,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(
                          fontSize: 12,
                          color:
                              Theme.of(context).colorScheme.onSurfaceVariant)),
                ],
              ),
            ),
          ],
        );
        final buttons = <Widget>[
          ..._actions,
          if (apple)
            Semantics(
              label: MaterialLocalizations.of(context).closeButtonTooltip,
              child: CupertinoButton(
                padding: EdgeInsets.zero,
                minSize: AppSpacing.touchIOS,
                onPressed: onCanceled,
                child: ZZDeskIcon(ZZDeskGlyph.close,
                    size: AppIcons.regular,
                    color: onCanceled == null
                        ? AppColors.secondaryText(context).withOpacity(0.5)
                        : AppColors.accentText(context)),
              ),
            )
          else
            IconButton(
              icon: ZZDeskIcon(ZZDeskGlyph.close, size: 20),
              onPressed: onCanceled,
            ),
        ];
        return Container(
            decoration: BoxDecoration(
                color: Theme.of(context).colorScheme.surface,
                borderRadius:
                    BorderRadius.vertical(top: Radius.circular(panelRadius))),
            foregroundDecoration: BoxDecoration(
                border:
                    Border(top: BorderSide(color: mobileBrandLine(context))),
                borderRadius:
                    BorderRadius.vertical(top: Radius.circular(panelRadius))),
            child: SafeArea(
              top: false,
              minimum: EdgeInsets.only(bottom: bottomInset),
              child: Container(
                height: enlargedText ? null : 65,
                constraints: const BoxConstraints(minHeight: 65),
                alignment: Alignment.centerLeft,
                padding: EdgeInsets.symmetric(
                    horizontal: 15, vertical: enlargedText ? 8 : 0),
                child: enlargedText
                    ? Column(
                        mainAxisSize: MainAxisSize.min,
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: [
                          info,
                          Wrap(alignment: WrapAlignment.end, children: buttons),
                        ],
                      )
                    : Row(
                        mainAxisAlignment: MainAxisAlignment.spaceBetween,
                        children: [
                          Expanded(child: info),
                          Row(
                              mainAxisSize: MainAxisSize.min,
                              children: buttons),
                        ],
                      ),
              ),
            ));
      },
      onClosing: () {},
      // backgroundColor: MyTheme.grayBg,
      enableDrag: false,
    );
  }
}
