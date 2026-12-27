// main window right pane

import 'dart:async';
import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:zzdesk/common/widgets/brand_icon.dart';
import 'package:zzdesk/common/widgets/app_design.dart';
import 'package:zzdesk/consts.dart';
import 'package:zzdesk/desktop/widgets/popup_menu.dart';
import 'package:zzdesk/models/state_model.dart';
import 'package:get/get.dart';
import 'package:window_manager/window_manager.dart';
import 'package:zzdesk/models/peer_model.dart';

import '../../common.dart';
import '../../common/formatter/id_formatter.dart';
import '../../common/widgets/peer_tab_page.dart';
import '../../common/widgets/autocomplete.dart';
import '../../models/platform_model.dart';
import '../../desktop/widgets/material_mod_popup_menu.dart' as mod_menu;

class OnlineStatusWidget extends StatefulWidget {
  const OnlineStatusWidget(
      {Key? key,
      this.onSvcStatusChanged,
      this.serviceStopped,
      this.showServiceAction = true})
      : super(key: key);

  final VoidCallback? onSvcStatusChanged;
  final RxBool? serviceStopped;
  final bool showServiceAction;

  @override
  State<OnlineStatusWidget> createState() => _OnlineStatusWidgetState();
}

/// State for the connection page.
class _OnlineStatusWidgetState extends State<OnlineStatusWidget> {
  late final _svcStopped =
      widget.serviceStopped ?? Get.find<RxBool>(tag: 'stop-service');
  Timer? _updateTimer;

  double get em => 14.0;
  double? get height => bind.isIncomingOnly() ? null : 38;

  @override
  void initState() {
    super.initState();
    _updateTimer = periodic_immediate(Duration(seconds: 1), () async {
      updateStatus();
    });
  }

  @override
  void dispose() {
    _updateTimer?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final isIncomingOnly = bind.isIncomingOnly();
    startServiceWidget() => Offstage(
          offstage: !widget.showServiceAction || !_svcStopped.value,
          child: InkWell(
                  onTap: () async {
                    await start_service(true);
                  },
                  child: Text(translate("Start service"),
                      style: TextStyle(
                          decoration: TextDecoration.underline, fontSize: em)))
              .marginOnly(left: em),
        );

    basicWidget() => Row(
          crossAxisAlignment: CrossAxisAlignment.center,
          children: [
            Container(
              height: 8,
              width: 8,
              decoration: BoxDecoration(
                borderRadius: BorderRadius.circular(4),
                color: _svcStopped.value ||
                        stateGlobal.svcStatus.value == SvcStatus.connecting
                    ? kColorWarn
                    : (stateGlobal.svcStatus.value == SvcStatus.ready
                        ? (isIncomingOnly
                            ? Color.fromARGB(255, 50, 190, 166)
                            : const Color(0xFF3EA341))
                        : Color.fromARGB(255, 224, 79, 95)),
              ),
            ).marginOnly(
                left: isIncomingOnly ? em : 30, right: isIncomingOnly ? em : 8),
            if (isIncomingOnly)
              SizedBox(width: 226, child: _buildConnStatusMsg())
            else
              Flexible(child: _buildConnStatusMsg()),
            // stop
            if (!isIncomingOnly &&
                widget.showServiceAction &&
                _svcStopped.value)
              Flexible(child: startServiceWidget()),
          ],
        );

    return Container(
      constraints: height == null ? null : BoxConstraints(minHeight: height!),
      padding: isIncomingOnly ? null : const EdgeInsets.symmetric(vertical: 6),
      child: Obx(() => isIncomingOnly
          ? Column(
              children: [
                basicWidget(),
                Align(
                        child: startServiceWidget(),
                        alignment: Alignment.centerLeft)
                    .marginOnly(top: 2.0, left: 22.0),
              ],
            )
          : basicWidget()),
    ).paddingOnly(right: isIncomingOnly ? 8 : 0);
  }

  _buildConnStatusMsg() {
    widget.onSvcStatusChanged?.call();
    return Text(
      _svcStopped.value
          ? translate("Service is not running")
          : stateGlobal.svcStatus.value == SvcStatus.connecting
              ? translate("connecting_status")
              : stateGlobal.svcStatus.value == SvcStatus.notReady
                  ? translate("not_ready_status")
                  : translate('Ready'),
      maxLines: bind.isIncomingOnly() ? null : 2,
      overflow: bind.isIncomingOnly() ? null : TextOverflow.ellipsis,
      style: TextStyle(fontSize: em),
    );
  }

  updateStatus() async {
    final status =
        jsonDecode(await bind.mainGetConnectStatus()) as Map<String, dynamic>;
    final statusNum = status['status_num'] as int;
    if (statusNum == 0) {
      stateGlobal.svcStatus.value = SvcStatus.connecting;
    } else if (statusNum == -1) {
      stateGlobal.svcStatus.value = SvcStatus.notReady;
    } else if (statusNum == 1) {
      stateGlobal.svcStatus.value = SvcStatus.ready;
    } else {
      stateGlobal.svcStatus.value = SvcStatus.notReady;
    }
    try {
      stateGlobal.videoConnCount.value = status['video_conn_count'] as int;
    } catch (_) {}
  }
}

/// Connection page for connecting to a remote peer.
class ConnectionPage extends StatefulWidget {
  const ConnectionPage({
    Key? key,
    this.beforeConnection,
    this.localInfo,
    this.notice,
    this.showStatus = true,
  }) : super(key: key);

  final Widget? beforeConnection;
  final Widget? localInfo;
  final Widget? notice;
  final bool showStatus;

  @override
  State<ConnectionPage> createState() => _ConnectionPageState();
}

/// State for the connection page.
class _ConnectionPageState extends State<ConnectionPage>
    with SingleTickerProviderStateMixin, WindowListener {
  /// Controller for the id input bar.
  final _idController = IDTextEditingController();

  final RxBool _idInputFocused = false.obs;
  final FocusNode _idFocusNode = FocusNode();
  final TextEditingController _idEditingController = TextEditingController();

  String selectedConnectionType = 'Connect';

  bool isWindowMinimized = false;

  final AllPeersLoader _allPeersLoader = AllPeersLoader();

  // https://github.com/flutter/flutter/issues/157244
  Iterable<Peer> _autocompleteOpts = [];

  final _menuOpen = false.obs;
  final _workspaceScrollController = ScrollController();
  final _workspaceHorizontalController = ScrollController();

  @override
  void initState() {
    super.initState();
    _allPeersLoader.init(setState);
    _idFocusNode.addListener(onFocusChanged);
    if (_idController.text.isEmpty) {
      WidgetsBinding.instance.addPostFrameCallback((_) async {
        final lastRemoteId = await bind.mainGetLastRemoteId();
        if (lastRemoteId != _idController.id) {
          setState(() {
            _idController.id = lastRemoteId;
          });
        }
      });
    }
    Get.put<TextEditingController>(_idEditingController);
    Get.put<IDTextEditingController>(_idController);
    windowManager.addListener(this);
  }

  @override
  void dispose() {
    _workspaceScrollController.dispose();
    _workspaceHorizontalController.dispose();
    _idController.dispose();
    windowManager.removeListener(this);
    _allPeersLoader.clear();
    _idFocusNode.removeListener(onFocusChanged);
    _idFocusNode.dispose();
    _idEditingController.dispose();
    if (Get.isRegistered<IDTextEditingController>()) {
      Get.delete<IDTextEditingController>();
    }
    if (Get.isRegistered<TextEditingController>()) {
      Get.delete<TextEditingController>();
    }
    super.dispose();
  }

  @override
  void onWindowEvent(String eventName) {
    super.onWindowEvent(eventName);
    if (eventName == 'minimize') {
      isWindowMinimized = true;
    } else if (eventName == 'maximize' || eventName == 'restore') {
      if (isWindowMinimized && isWindows) {
        // windows can't update when minimized.
        Get.forceAppUpdate();
      }
      isWindowMinimized = false;
    }
  }

  @override
  void onWindowEnterFullScreen() {
    // Remove edge border by setting the value to zero.
    stateGlobal.resizeEdgeSize.value = 0;
  }

  @override
  void onWindowLeaveFullScreen() {
    // Restore edge border to default edge size.
    stateGlobal.resizeEdgeSize.value = stateGlobal.isMaximized.isTrue
        ? kMaximizeEdgeSize
        : windowResizeEdgeSize;
  }

  @override
  void onWindowClose() {
    super.onWindowClose();
    bind.mainOnMainWindowClose();
  }

  void onFocusChanged() {
    _idInputFocused.value = _idFocusNode.hasFocus;
    if (_idFocusNode.hasFocus) {
      if (_allPeersLoader.needLoad) {
        _allPeersLoader.getAllPeers();
      }

      final textLength = _idEditingController.value.text.length;
      // Select all to facilitate removing text, just following the behavior of address input of chrome.
      _idEditingController.selection =
          TextSelection(baseOffset: 0, extentOffset: textLength);
    }
  }

  @override
  Widget build(BuildContext context) {
    final isOutgoingOnly = bind.isOutgoingOnly();
    return Column(
      children: [
        Expanded(
          child: LayoutBuilder(builder: (context, constraints) {
            // Keep the workspace comfortably inset without a fixed
            // maximum width that wastes space on larger desktop windows.
            final width =
                constraints.maxWidth < 320 ? 320.0 : constraints.maxWidth;
            final side = width < 640
                ? (width / 32).clamp(16.0, 24.0).toDouble()
                : (width / 32).clamp(24.0, 56.0).toDouble();
            // This is a content viewport, not an OS window-size constraint.
            // The original window restore and resize logic may yield a short
            // window. Keep a complete connection row, credentials, device
            // tabs, and at least one scrollable device row instead of clipping
            // them to a percentage of that short window.
            final credentialStack =
                widget.localInfo != null && width - 2 * side < 520;
            final minimumContentHeight = credentialStack ? 560.0 : 460.0;
            final workspaceHeight = constraints.maxHeight < minimumContentHeight
                ? minimumContentHeight
                : constraints.maxHeight;
            return SingleChildScrollView(
              key: const ValueKey('desktop-home-workspace-scroll'),
              controller: _workspaceScrollController,
              primary: false,
              child: SizedBox(
                height: workspaceHeight,
                width: constraints.maxWidth,
                child: SingleChildScrollView(
                  key: const ValueKey('desktop-home-workspace-horizontal'),
                  controller: _workspaceHorizontalController,
                  primary: false,
                  scrollDirection: Axis.horizontal,
                  child: SizedBox(
                    width: width,
                    height: workspaceHeight,
                    child: Padding(
                      padding: EdgeInsets.fromLTRB(side, 0, side, 10),
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: [
                          // A long warning can still scroll within the header.
                          // The outer viewport is independently scrollable when
                          // a window is unusually short; neither truncates the
                          // connection controls nor changes their dimensions.
                          ConstrainedBox(
                            constraints: BoxConstraints(
                              maxHeight: (workspaceHeight - 150)
                                  .clamp(0.0, workspaceHeight * 0.58)
                                  .toDouble(),
                            ),
                            child: SingleChildScrollView(
                              primary: false,
                              padding: EdgeInsets.only(
                                  top: constraints.maxHeight < 500 ? 16 : 34,
                                  bottom: 16),
                              child: Column(
                                crossAxisAlignment: CrossAxisAlignment.stretch,
                                children: [
                                  if (widget.beforeConnection != null)
                                    widget.beforeConnection!,
                                  _buildRemoteIDTextField(context),
                                  if (widget.localInfo != null) ...[
                                    const SizedBox(height: 22),
                                    widget.localInfo!,
                                  ],
                                  if (widget.notice != null) widget.notice!,
                                ],
                              ),
                            ),
                          ),
                          const SizedBox(height: 10),
                          const Expanded(child: PeerTabPage()),
                        ],
                      ),
                    ),
                  ),
                ),
              ),
            );
          }),
        ),
        if (!isOutgoingOnly && widget.showStatus) const Divider(height: 1),
        if (!isOutgoingOnly && widget.showStatus) OnlineStatusWidget()
      ],
    );
  }

  /// Callback for the connect button.
  /// Connects to the selected peer.
  void onConnect(
      {bool isFileTransfer = false,
      bool isViewCamera = false,
      bool isTerminal = false,
      bool isTcpTunneling = false}) {
    var id = _idController.id;
    connect(context, id,
        isFileTransfer: isFileTransfer,
        isViewCamera: isViewCamera,
        isTerminal: isTerminal,
        isTcpTunneling: isTcpTunneling);
  }

  MenuEntrySubMenu<String> _requestApprovalMenu(BuildContext context) {
    MenuEntryButton<String> action(String title,
            {bool isFileTransfer = false,
            bool isViewCamera = false,
            bool isTerminal = false,
            bool isTcpTunneling = false}) =>
        MenuEntryButton<String>(
          childBuilder: (style) => Text(translate(title), style: style),
          proc: () => connect(context, _idController.id,
              loginMethod: 'request-approval',
              isFileTransfer: isFileTransfer,
              isViewCamera: isViewCamera,
              isTerminal: isTerminal,
              isTcpTunneling: isTcpTunneling),
          padding: EdgeInsets.symmetric(horizontal: kDesktopMenuPadding.left),
          dismissOnClicked: true,
        );

    return MenuEntrySubMenu<String>(
      text: translate('Request approval'),
      dismissParentOnCanceled: true,
      padding: EdgeInsets.symmetric(horizontal: kDesktopMenuPadding.left),
      arrowScale: MenuConfig.iconScale,
      entries: [
        action('Connect'),
        action('Transfer file', isFileTransfer: true),
        if (!isViewCameraMenuHidden())
          action('View camera', isViewCamera: true),
        if (!isTerminalMenuHidden())
          action('${translate('Terminal')} (beta)', isTerminal: true),
        if (isDesktop && !isTcpTunnelingMenuHidden())
          action('TCP tunneling', isTcpTunneling: true),
      ],
    );
  }

  /// UI for the remote ID TextField.
  /// Search for a peer.
  Widget _buildRemoteIDTextField(BuildContext context) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(
          translate('Control Remote Desktop'),
          maxLines: 2,
          overflow: TextOverflow.ellipsis,
          style: Theme.of(context).textTheme.titleLarge?.copyWith(
                fontSize: AppTypography.title,
                fontWeight: AppTypography.medium,
              ),
        ).marginOnly(bottom: AppSpacing.lg),
        LayoutBuilder(builder: (context, constraints) {
          final compact = constraints.maxWidth < 520;
          return Row(
            crossAxisAlignment: CrossAxisAlignment.center,
            children: [
              Expanded(
                  child: RawAutocomplete<Peer>(
                optionsBuilder: (TextEditingValue textEditingValue) {
                  if (textEditingValue.text == '') {
                    _autocompleteOpts = const Iterable<Peer>.empty();
                  } else if (_allPeersLoader.peers.isEmpty &&
                      !_allPeersLoader.isPeersLoaded) {
                    Peer emptyPeer = Peer(
                      id: '',
                      username: '',
                      hostname: '',
                      alias: '',
                      platform: '',
                      tags: [],
                      hash: '',
                      password: '',
                      forceAlwaysRelay: false,
                      rdpPort: '',
                      rdpUsername: '',
                      loginName: '',
                      device_group_name: '',
                      note: '',
                    );
                    _autocompleteOpts = [emptyPeer];
                  } else {
                    String textWithoutSpaces =
                        textEditingValue.text.replaceAll(" ", "");
                    if (int.tryParse(textWithoutSpaces) != null) {
                      textEditingValue = TextEditingValue(
                        text: textWithoutSpaces,
                        selection: textEditingValue.selection,
                      );
                    }
                    String textToFind = textEditingValue.text.toLowerCase();
                    _autocompleteOpts = _allPeersLoader.peers
                        .where((peer) =>
                            peer.id.toLowerCase().contains(textToFind) ||
                            peer.username.toLowerCase().contains(textToFind) ||
                            peer.hostname.toLowerCase().contains(textToFind) ||
                            peer.alias.toLowerCase().contains(textToFind))
                        .toList();
                    _allPeersLoader.queryOnlines(_autocompleteOpts);
                  }
                  return _autocompleteOpts;
                },
                focusNode: _idFocusNode,
                textEditingController: _idEditingController,
                fieldViewBuilder: (
                  BuildContext context,
                  TextEditingController fieldTextEditingController,
                  FocusNode fieldFocusNode,
                  VoidCallback onFieldSubmitted,
                ) {
                  updateTextAndPreserveSelection(
                      fieldTextEditingController, _idController.text);
                  return Obx(() => TextField(
                        autocorrect: false,
                        enableSuggestions: false,
                        keyboardType: TextInputType.visiblePassword,
                        focusNode: fieldFocusNode,
                        style: const TextStyle(
                          fontFamily: 'WorkSans',
                          fontSize: 16,
                          height: 1.35,
                        ),
                        maxLines: 1,
                        cursorColor:
                            Theme.of(context).textTheme.titleLarge?.color,
                        decoration: InputDecoration(
                            filled: true,
                            fillColor: AppColors.surface(context),
                            counterText: '',
                            hintText: _idInputFocused.value
                                ? null
                                : translate('Enter Remote ID'),
                            isDense: true,
                            prefixIcon: const Center(
                              widthFactor: 1,
                              heightFactor: 1,
                              child: ZZDeskIcon(ZZDeskGlyph.display, size: 18),
                            ),
                            prefixIconConstraints: const BoxConstraints(
                              minWidth: 44,
                              minHeight: 48,
                            ),
                            contentPadding: const EdgeInsets.symmetric(
                                horizontal: 12, vertical: 12)),
                        controller: fieldTextEditingController,
                        inputFormatters: [IDTextInputFormatter()],
                        onChanged: (v) {
                          _idController.id = v;
                        },
                        onSubmitted: (_) {
                          onConnect();
                        },
                      ).workaroundFreezeLinuxMint());
                },
                onSelected: (option) {
                  setState(() {
                    _idController.id = option.id;
                    FocusScope.of(context).unfocus();
                  });
                },
                optionsViewBuilder: (BuildContext context,
                    AutocompleteOnSelected<Peer> onSelected,
                    Iterable<Peer> options) {
                  options = _autocompleteOpts;
                  double maxHeight = options.length * 50;
                  if (options.length == 1) {
                    maxHeight = 52;
                  } else if (options.length == 3) {
                    maxHeight = 146;
                  } else if (options.length == 4) {
                    maxHeight = 193;
                  }
                  maxHeight = maxHeight.clamp(0, 200);

                  final theme = Theme.of(context);
                  final menu = theme.popupMenuTheme;
                  final peers = options.toList(growable: false);
                  return Align(
                    alignment: Alignment.topLeft,
                    child: Material(
                      color: menu.color ?? theme.colorScheme.surface,
                      shadowColor:
                          menu.shadowColor ?? Colors.black.withOpacity(0.14),
                      elevation: menu.elevation ?? 3,
                      shape: menu.shape ??
                          RoundedRectangleBorder(
                            borderRadius: BorderRadius.circular(8),
                            side: BorderSide(color: theme.dividerColor),
                          ),
                      clipBehavior: Clip.antiAlias,
                      child: ConstrainedBox(
                        constraints: BoxConstraints(
                          maxHeight: maxHeight,
                          maxWidth: 319,
                        ),
                        child: _allPeersLoader.peers.isEmpty &&
                                !_allPeersLoader.isPeersLoaded
                            ? Container(
                                height: 80,
                                child: Center(
                                  child: CircularProgressIndicator(
                                    strokeWidth: 2,
                                  ),
                                ),
                              )
                            : Padding(
                                padding: const EdgeInsets.only(top: 5),
                                child: ListView(
                                  children: [
                                    for (var index = 0;
                                        index < peers.length;
                                        index++)
                                      _DesktopAutocompleteOption(
                                        key: ValueKey(peers[index].id),
                                        index: index,
                                        child: AutocompletePeerTile(
                                          onSelect: () =>
                                              onSelected(peers[index]),
                                          peer: peers[index],
                                        ),
                                      ),
                                  ],
                                ),
                              ),
                      ),
                    ),
                  );
                },
              )),
              SizedBox(width: compact ? 8 : 10),
              SizedBox(
                width: compact ? 100 : 145,
                height: 48,
                child: ElevatedButton(
                  key: const ValueKey('desktop-home-connect'),
                  onPressed: () {
                    onConnect();
                  },
                  style: ElevatedButton.styleFrom(
                    padding: const EdgeInsets.symmetric(horizontal: 8),
                    minimumSize: Size.zero,
                  ),
                  child: Text(translate("Connect"),
                      maxLines: 1, overflow: TextOverflow.ellipsis),
                ),
              ),
              const SizedBox(width: 8),
              Container(
                key: const ValueKey('desktop-home-more'),
                height: 48,
                width: compact ? 42 : 48,
                decoration: BoxDecoration(
                  color: MyTheme.surface(context),
                  border: Border.all(color: MyTheme.separator(context)),
                  borderRadius: BorderRadius.circular(AppRadius.control),
                ),
                child: Center(
                  child: StatefulBuilder(
                    builder: (context, setState) {
                      Offset? offset;
                      return Tooltip(
                        message: translate('More'),
                        child: Obx(() => InkWell(
                              borderRadius:
                                  BorderRadius.circular(AppRadius.control),
                              hoverColor: Colors.transparent,
                              focusColor: MyTheme.accent.withOpacity(0.12),
                              highlightColor: MyTheme.accent.withOpacity(0.10),
                              splashColor: MyTheme.accent.withOpacity(0.10),
                              child: SizedBox.expand(
                                child: Center(
                                  child: ZZDeskIcon(
                                    ZZDeskGlyph.more,
                                    size: 19,
                                    color:
                                        _menuOpen.value ? MyTheme.accent : null,
                                  ),
                                ),
                              ),
                              onTapDown: (e) {
                                offset = e.globalPosition;
                              },
                              onTap: () async {
                                _menuOpen.value = true;
                                final box =
                                    context.findRenderObject() as RenderBox?;
                                final anchor = offset ??
                                    (box?.localToGlobal(
                                            Offset(0, box.size.height)) ??
                                        Offset.zero);
                                offset = null;
                                final x = anchor.dx;
                                final y = anchor.dy;
                                await mod_menu
                                    .showMenu(
                                  context: context,
                                  position: RelativeRect.fromLTRB(x, y, x, y),
                                  items: [
                                    (
                                      'Transfer file',
                                      () => onConnect(isFileTransfer: true)
                                    ),
                                    if (!isViewCameraMenuHidden())
                                      (
                                        'View camera',
                                        () => onConnect(isViewCamera: true)
                                      ),
                                    if (!isTerminalMenuHidden())
                                      (
                                        '${translate('Terminal')} (beta)',
                                        () => onConnect(isTerminal: true)
                                      ),
                                    // `connect` routes this through the
                                    // desktop path only; the peer card gates
                                    // it the same way.
                                    if (isDesktop &&
                                        !isTcpTunnelingMenuHidden())
                                      (
                                        'TCP tunneling',
                                        () => onConnect(isTcpTunneling: true)
                                      ),
                                  ]
                                      .map<MenuEntryBase<String>>((e) =>
                                          MenuEntryButton<String>(
                                            childBuilder: (TextStyle? style) =>
                                                Text(
                                              translate(e.$1),
                                              style: style,
                                            ),
                                            proc: () => e.$2(),
                                            padding: EdgeInsets.symmetric(
                                                horizontal:
                                                    kDesktopMenuPadding.left),
                                            dismissOnClicked: true,
                                          ))
                                      .followedBy([
                                        MenuEntryDivider<String>(),
                                        _requestApprovalMenu(context),
                                      ])
                                      .map((e) => e.build(
                                          context,
                                          const MenuConfig(
                                              commonColor: CustomPopupMenuTheme
                                                  .commonColor,
                                              height:
                                                  CustomPopupMenuTheme.height,
                                              dividerHeight:
                                                  CustomPopupMenuTheme
                                                      .dividerHeight)))
                                      .expand((i) => i)
                                      .toList(),
                                  elevation: 3,
                                )
                                    .then((_) {
                                  _menuOpen.value = false;
                                });
                              },
                            )),
                      );
                    },
                  ),
                ),
              ),
            ],
          );
        }),
      ],
    );
  }
}

// Desktop-only feedback around the original selectable autocomplete tile.
// The overlay never consumes gestures, changes measured size or intercepts
// RawAutocomplete keyboard selection.
class _DesktopAutocompleteOption extends StatelessWidget {
  const _DesktopAutocompleteOption({
    super.key,
    required this.index,
    required this.child,
  });

  final int index;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    final highlighted = AutocompleteHighlightedOption.of(context) == index;
    final noMotion = MediaQuery.maybeOf(context)?.disableAnimations ?? false;
    return MouseRegion(
      cursor: SystemMouseCursors.click,
      child: Stack(
        children: [
          child,
          Positioned.fill(
            left: 5,
            right: 5,
            bottom: 5,
            child: IgnorePointer(
              child: AnimatedContainer(
                duration: noMotion
                    ? Duration.zero
                    : const Duration(milliseconds: 120),
                curve: Curves.easeOut,
                decoration: BoxDecoration(
                  color: highlighted
                      ? MyTheme.accent.withOpacity(0.06)
                      : Colors.transparent,
                  border: Border.all(
                    color: highlighted
                        ? MyTheme.accent.withOpacity(0.46)
                        : Colors.transparent,
                  ),
                  borderRadius: BorderRadius.circular(5),
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }
}
