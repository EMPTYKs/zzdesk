import 'dart:async';

import 'package:flutter/material.dart';
import 'package:zzdesk/common/widgets/app_design.dart';
import 'package:zzdesk/common/widgets/brand_icon.dart';
import 'package:flutter/services.dart';
import 'package:zzdesk/desktop/pages/desktop_home_page.dart';
import 'package:zzdesk/mobile/widgets/dialog.dart';
import 'package:get/get.dart';
import 'package:provider/provider.dart';

import '../../common.dart';
import '../../common/widgets/dialog.dart';
import '../../consts.dart';
import '../../models/platform_model.dart';
import '../../models/server_model.dart';
import '../../utils/android_documents.dart';
import 'home_page.dart';

class ServerPage extends StatefulWidget implements PageShape {
  @override
  final title = translate("Share screen");

  @override
  final icon = const ZZDeskIcon(ZZDeskGlyph.share, size: 22);

  @override
  final appBarActions = (!bind.isDisableSettings() &&
          bind.mainGetBuildinOption(key: kOptionHideSecuritySetting) != 'Y')
      ? [_DropDownAction()]
      : [];

  ServerPage({Key? key}) : super(key: key);

  @override
  State<StatefulWidget> createState() => _ServerPageState();
}

class _DropDownAction extends StatelessWidget {
  _DropDownAction();

  // should only have one action
  final actions = [
    PopupMenuButton<String>(
        tooltip: "",
        icon: const ZZDeskIcon(ZZDeskGlyph.more, size: 20),
        itemBuilder: (context) {
          listTile(String text, bool checked) {
            return ListTile(
                title: Text(translate(text)),
                trailing: ZZDeskIcon(ZZDeskGlyph.check,
                    size: 20, color: checked ? null : Colors.transparent));
          }

          final approveMode = gFFI.serverModel.approveMode;
          final verificationMethod = gFFI.serverModel.verificationMethod;
          final showPasswordOption = approveMode != 'click';
          final isApproveModeFixed = isOptionFixed(kOptionApproveMode);
          final isNumericOneTimePasswordFixed =
              isOptionFixed(kOptionAllowNumericOneTimePassword);
          final isAllowNumericOneTimePassword =
              gFFI.serverModel.allowNumericOneTimePassword;
          return [
            if (!isChangeIdDisabled())
              PopupMenuItem(
                enabled: gFFI.serverModel.connectStatus > 0,
                value: "changeID",
                child: Text(translate("Change ID")),
              ),
            if (!isChangeIdDisabled()) const PopupMenuDivider(),
            PopupMenuItem(
              value: 'AcceptSessionsViaPassword',
              child: listTile(
                  'Accept sessions via password', approveMode == 'password'),
              enabled: !isApproveModeFixed,
            ),
            PopupMenuItem(
              value: 'AcceptSessionsViaClick',
              child:
                  listTile('Accept sessions via click', approveMode == 'click'),
              enabled: !isApproveModeFixed,
            ),
            PopupMenuItem(
              value: "AcceptSessionsViaBoth",
              child: listTile("Accept sessions via both",
                  approveMode != 'password' && approveMode != 'click'),
              enabled: !isApproveModeFixed,
            ),
            if (showPasswordOption) const PopupMenuDivider(),
            if (showPasswordOption &&
                verificationMethod != kUseTemporaryPassword &&
                !isChangePermanentPasswordDisabled())
              PopupMenuItem(
                value: "setPermanentPassword",
                child: Text(translate("Set permanent password")),
              ),
            if (showPasswordOption &&
                verificationMethod != kUsePermanentPassword)
              PopupMenuItem(
                value: "setTemporaryPasswordLength",
                child: Text(translate("One-time password length")),
              ),
            if (showPasswordOption &&
                verificationMethod != kUsePermanentPassword)
              PopupMenuItem(
                value: "allowNumericOneTimePassword",
                child: listTile(translate("Numeric one-time password"),
                    isAllowNumericOneTimePassword),
                enabled: !isNumericOneTimePasswordFixed,
              ),
            if (showPasswordOption) const PopupMenuDivider(),
            if (showPasswordOption)
              PopupMenuItem(
                value: kUseTemporaryPassword,
                child: listTile('Use one-time password',
                    verificationMethod == kUseTemporaryPassword),
              ),
            if (showPasswordOption)
              PopupMenuItem(
                value: kUsePermanentPassword,
                child: listTile('Use permanent password',
                    verificationMethod == kUsePermanentPassword),
              ),
            if (showPasswordOption)
              PopupMenuItem(
                value: kUseBothPasswords,
                child: listTile(
                    'Use both passwords',
                    verificationMethod != kUseTemporaryPassword &&
                        verificationMethod != kUsePermanentPassword),
              ),
          ];
        },
        onSelected: (value) async {
          if (value == "changeID") {
            changeIdDialog();
          } else if (value == "setPermanentPassword") {
            setPasswordDialog();
          } else if (value == "setTemporaryPasswordLength") {
            setTemporaryPasswordLengthDialog(gFFI.dialogManager);
          } else if (value == "allowNumericOneTimePassword") {
            gFFI.serverModel.switchAllowNumericOneTimePassword();
            gFFI.serverModel.updatePasswordModel();
          } else if (value == kUsePermanentPassword ||
              value == kUseTemporaryPassword ||
              value == kUseBothPasswords) {
            callback() {
              bind.mainSetOption(key: kOptionVerificationMethod, value: value);
              gFFI.serverModel.updatePasswordModel();
            }

            if (value == kUsePermanentPassword &&
                (await bind.mainGetCommon(key: "permanent-password-set")) !=
                    "true") {
              if (isChangePermanentPasswordDisabled()) {
                callback();
                return;
              }
              setPasswordDialog(notEmptyCallback: callback);
            } else {
              callback();
            }
          } else if (value.startsWith("AcceptSessionsVia")) {
            value = value.substring("AcceptSessionsVia".length);
            if (value == "Password") {
              gFFI.serverModel.setApproveMode('password');
            } else if (value == "Click") {
              gFFI.serverModel.setApproveMode('click');
            } else {
              gFFI.serverModel.setApproveMode(defaultOptionApproveMode);
            }
          }
        })
  ];

  @override
  Widget build(BuildContext context) {
    return Theme(data: mobileBrandInteractionTheme(context), child: actions[0]);
  }
}

class _ServerPageState extends State<ServerPage> {
  Timer? _updateTimer;

  @override
  void initState() {
    super.initState();
    _updateTimer = periodic_immediate(const Duration(seconds: 3), () async {
      await gFFI.serverModel.fetchID();
    });
    gFFI.serverModel.checkAndroidPermission();
  }

  @override
  void dispose() {
    _updateTimer?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    checkService();
    return ChangeNotifierProvider.value(
        value: gFFI.serverModel,
        child: Consumer<ServerModel>(
            builder: (context, serverModel, child) => SingleChildScrollView(
                  controller: gFFI.serverModel.controller,
                  child: Center(
                    child: ConstrainedBox(
                      constraints: const BoxConstraints(maxWidth: 720),
                      child: Column(
                        mainAxisAlignment: MainAxisAlignment.start,
                        children: [
                          buildPresetPasswordWarningMobile(),
                          gFFI.serverModel.isStart
                              ? ServerInfo()
                              : ServiceNotRunningNotification(),
                          const ConnectionManager(),
                          const PermissionChecker(),
                          const SizedBox(height: AppSpacing.lg),
                        ],
                      ),
                    ),
                  ),
                )));
  }
}

void checkService() async {
  gFFI.invokeMethod("check_service");
}

class ServiceNotRunningNotification extends StatelessWidget {
  ServiceNotRunningNotification({Key? key}) : super(key: key);

  @override
  Widget build(BuildContext context) {
    final serverModel = Provider.of<ServerModel>(context);

    return PaddingCard(
        title: translate("Service is not running"),
        titleIcon: const ZZDeskIcon(ZZDeskGlyph.warning,
            color: Colors.redAccent, size: 20),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(translate("android_start_service_tip"),
                    style: Theme.of(context)
                        .textTheme
                        .bodySmall
                        ?.copyWith(color: AppColors.secondaryText(context)))
                .marginOnly(bottom: 8),
            FilledButton.icon(
                style: FilledButton.styleFrom(
                    minimumSize: const Size(0, AppSpacing.touchAndroid),
                    backgroundColor: AppColors.action,
                    shape: RoundedRectangleBorder(
                        borderRadius:
                            BorderRadius.circular(AppRadius.control))),
                icon:
                    const ZZDeskIcon(ZZDeskGlyph.power, size: AppIcons.regular),
                onPressed: () => serverModel.toggleService(),
                label: Text(translate("Start service")))
          ],
        ));
  }
}

class ServerInfo extends StatelessWidget {
  final model = gFFI.serverModel;
  final emptyController = TextEditingController(text: "-");

  ServerInfo({Key? key}) : super(key: key);

  @override
  Widget build(BuildContext context) {
    final serverModel = Provider.of<ServerModel>(context);

    const Color colorPositive = Colors.green;
    const Color colorNegative = Colors.red;
    const double iconMarginRight = 10;
    const double iconSize = 20;
    final TextStyle textStyleHeading = TextStyle(
        fontSize: AppTypography.body,
        fontWeight: AppTypography.medium,
        color: AppColors.secondaryText(context));
    const TextStyle textStyleValue =
        TextStyle(fontSize: 24, fontWeight: AppTypography.medium);

    void copyToClipboard(String value) {
      Clipboard.setData(ClipboardData(text: value));
      showToast(translate('Copied'));
    }

    Widget ConnectionStateNotification() {
      if (serverModel.connectStatus == -1) {
        return Row(children: [
          const ZZDeskIcon(ZZDeskGlyph.warning,
                  color: colorNegative, size: iconSize)
              .marginOnly(right: iconMarginRight),
          Expanded(child: Text(translate('not_ready_status')))
        ]);
      } else if (serverModel.connectStatus == 0) {
        return Row(children: [
          SizedBox(width: 20, height: 20, child: CircularProgressIndicator())
              .marginOnly(left: 4, right: iconMarginRight),
          Expanded(child: Text(translate('connecting_status')))
        ]);
      } else {
        return Row(children: [
          const ZZDeskIcon(ZZDeskGlyph.checkCircle,
                  color: colorPositive, size: iconSize)
              .marginOnly(right: iconMarginRight),
          Expanded(child: Text(translate('Ready')))
        ]);
      }
    }

    final showOneTime = serverModel.approveMode != 'click' &&
        serverModel.verificationMethod != kUsePermanentPassword;
    return PaddingCard(
        title: translate('Your Device'),
        child: Column(
          // ID
          children: [
            Row(children: [
              const ZZDeskIcon(ZZDeskGlyph.user, size: iconSize)
                  .marginOnly(right: iconMarginRight),
              Expanded(child: Text(translate('ID'), style: textStyleHeading))
            ]),
            MobileServerValueRow(
              value: model.serverId.value.text,
              style: textStyleValue,
              actions: [
                IconButton(
                    visualDensity: VisualDensity.standard,
                    constraints: BoxConstraints(
                        minWidth: isAndroid
                            ? AppSpacing.touchAndroid
                            : AppSpacing.touchIOS,
                        minHeight: isAndroid
                            ? AppSpacing.touchAndroid
                            : AppSpacing.touchIOS),
                    padding: const EdgeInsets.all(8),
                    tooltip: translate('Copy to clipboard'),
                    icon: ZZDeskIcon(ZZDeskGlyph.copy, size: 20),
                    onPressed: () {
                      copyToClipboard(model.serverId.value.text.trim());
                    })
              ],
            ).marginOnly(left: 30, bottom: 10),
            // Password
            Row(children: [
              const ZZDeskIcon(ZZDeskGlyph.lock, size: iconSize)
                  .marginOnly(right: iconMarginRight),
              Expanded(
                  child: Text(translate('One-time Password'),
                      style: textStyleHeading))
            ]),
            MobileServerValueRow(
              value: !showOneTime ? '-' : model.serverPasswd.value.text,
              style: textStyleValue,
              actions: [
                if (showOneTime) ...[
                  IconButton(
                      visualDensity: VisualDensity.standard,
                      constraints: BoxConstraints(
                          minWidth: isAndroid
                              ? AppSpacing.touchAndroid
                              : AppSpacing.touchIOS,
                          minHeight: isAndroid
                              ? AppSpacing.touchAndroid
                              : AppSpacing.touchIOS),
                      padding: const EdgeInsets.all(8),
                      tooltip: translate('Refresh'),
                      icon: const ZZDeskIcon(ZZDeskGlyph.refresh, size: 20),
                      onPressed: () => bind.mainUpdateTemporaryPassword()),
                  IconButton(
                      visualDensity: VisualDensity.standard,
                      constraints: BoxConstraints(
                          minWidth: isAndroid
                              ? AppSpacing.touchAndroid
                              : AppSpacing.touchIOS,
                          minHeight: isAndroid
                              ? AppSpacing.touchAndroid
                              : AppSpacing.touchIOS),
                      padding: const EdgeInsets.all(8),
                      tooltip: translate('Copy to clipboard'),
                      icon: ZZDeskIcon(ZZDeskGlyph.copy, size: 20),
                      onPressed: () {
                        copyToClipboard(model.serverPasswd.value.text.trim());
                      })
                ],
              ],
            ).marginOnly(left: 30, bottom: 15),
            ConnectionStateNotification()
          ],
        ));
  }
}

/// The real server ID/password renderer. Only large system text moves its
/// actions below the value; default alignment/function remains unchanged.
class MobileServerValueRow extends StatelessWidget {
  const MobileServerValueRow({
    super.key,
    required this.value,
    required this.style,
    required this.actions,
  });
  final String value;
  final TextStyle style;
  final List<Widget> actions;

  @override
  Widget build(BuildContext context) {
    final large = MediaQuery.textScalerOf(context).scale(14) > 14.14;
    final label = Text(value, style: style);
    if (large) {
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          label,
          if (actions.isNotEmpty)
            Wrap(
                alignment: WrapAlignment.end,
                spacing: 4,
                runSpacing: 4,
                children: actions),
        ],
      );
    }
    return Row(
      mainAxisAlignment: MainAxisAlignment.spaceBetween,
      children: [
        Expanded(
            child: FittedBox(
                fit: BoxFit.scaleDown,
                alignment: Alignment.centerLeft,
                child: label)),
        if (actions.isNotEmpty)
          Row(mainAxisSize: MainAxisSize.min, children: actions),
      ],
    );
  }
}

/// Preserve the normal Android acceptance row and let enlarged labels wrap.
class MobileServerActionRow extends StatelessWidget {
  const MobileServerActionRow({super.key, required this.actions});
  final List<Widget> actions;
  @override
  Widget build(BuildContext context) {
    final large = MediaQuery.textScalerOf(context).scale(14) > 14.14;
    return large
        ? Wrap(
            alignment: WrapAlignment.end,
            spacing: 8,
            runSpacing: 8,
            children: actions)
        : Row(mainAxisAlignment: MainAxisAlignment.end, children: actions);
  }
}

class PermissionChecker extends StatefulWidget {
  const PermissionChecker({Key? key}) : super(key: key);

  @override
  State<PermissionChecker> createState() => _PermissionCheckerState();
}

class _PermissionCheckerState extends State<PermissionChecker> {
  static const _folderOptionIndent = 16.0;

  Future<void> _selectFolder() async {
    try {
      final workspace = await gFFI.dialogManager.show<bool>(
          (_, close, __) => CustomAlertDialog(
                title: Text(translate('Change Path')),
                content: Column(mainAxisSize: MainAxisSize.min, children: [
                  ListTile(
                    title: Text(translate('ZZDesk storage')),
                    onTap: () => close(true),
                  ),
                  ListTile(
                    title: Text('${translate('Other folders')}…'),
                    onTap: () => close(false),
                  ),
                ]),
              ),
          backDismiss: true,
          clickMaskDismiss: true);
      if (workspace == null) return;
      if (workspace) {
        showToast(await AndroidDocuments.workspace(share: true));
        await bind.setLocalFlutterOption(
            k: 'android-file-transfer-folder-setup', v: 'Y');
        return;
      }
      final selected = await AndroidDocuments.selectFolder(share: true);
      if (selected != null) {
        await bind.setLocalFlutterOption(
            k: 'android-file-transfer-folder-setup', v: 'Y');
        showToast(AndroidDocuments.displayPath(selected['path'] as String));
      }
    } catch (error) {
      showToast(error.toString());
    }
  }

  @override
  Widget build(BuildContext context) {
    final serverModel = Provider.of<ServerModel>(context);
    final hasAudioPermission = androidVersion >= 30;
    final hideStopService = isAndroid &&
        bind.mainGetBuildinOption(key: kOptionHideStopService) == 'Y';
    final allowPermChangeInAcceptWindow = option2bool(
        kOptionEnablePermChangeInAcceptWindow,
        bind.mainGetBuildinOption(
          key: kOptionEnablePermChangeInAcceptWindow,
        ));
    final permissionChangeLocked = isAndroid &&
        serverModel.clients.any((c) => !c.disconnected) &&
        !allowPermChangeInAcceptWindow;
    return PaddingCard(
        title: translate("Permissions"),
        child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          serverModel.mediaOk && !hideStopService
              ? OutlinedButton.icon(
                      style: mobileBrandDangerButton(context),
                      icon: const ZZDeskIcon(ZZDeskGlyph.power, size: 20),
                      onPressed: serverModel.toggleService,
                      label: Text(translate("Stop service")))
                  .marginOnly(bottom: 8)
              : SizedBox.shrink(),
          if (!hideStopService || !serverModel.mediaOk)
            PermissionRow(translate("Screen Capture"), serverModel.mediaOk,
                serverModel.toggleService),
          PermissionRow(
            translate("Input Control"),
            serverModel.inputOk,
            serverModel.toggleInput,
          ),
          PermissionRow(
            translate("Transfer file"),
            serverModel.fileOk,
            serverModel.toggleFile,
            enabled: !permissionChangeLocked,
          ),
          if (isAndroid &&
              !bind.isDisableSettings() &&
              !bind.isOutgoingOnly() &&
              bind.mainGetBuildinOption(key: kOptionHideSecuritySetting) != 'Y')
            ListTile(
              dense: true,
              contentPadding:
                  const EdgeInsetsDirectional.only(start: _folderOptionIndent),
              title: Text(translate('Change Path')),
              trailing: const ZZDeskIcon(ZZDeskGlyph.chevronRight, size: 20),
              enabled: !permissionChangeLocked,
              onTap: _selectFolder,
            ),
          hasAudioPermission
              ? PermissionRow(translate("Audio Capture"), serverModel.audioOk,
                  serverModel.toggleAudio,
                  enabled: !permissionChangeLocked)
              : Row(children: [
                  ZZDeskIcon(ZZDeskGlyph.info, size: 18).marginOnly(right: 15),
                  Expanded(
                      child: Text(
                    translate("android_version_audio_tip"),
                    style: TextStyle(color: AppColors.secondaryText(context)),
                  ))
                ]),
          PermissionRow(
            translate("Enable clipboard"),
            serverModel.clipboardOk,
            serverModel.toggleClipboard,
            enabled: !permissionChangeLocked,
          ),
        ]));
  }
}

class PermissionRow extends StatelessWidget {
  const PermissionRow(this.name, this.isOk, this.onPressed,
      {Key? key, this.enabled = true})
      : super(key: key);

  final String name;
  final bool isOk;
  final VoidCallback onPressed;
  final bool enabled;

  @override
  Widget build(BuildContext context) {
    return SwitchListTile(
        visualDensity: VisualDensity.standard,
        contentPadding: EdgeInsets.zero,
        title: Text(name),
        value: isOk,
        onChanged: enabled
            ? (bool value) {
                onPressed();
              }
            : null);
  }
}

class ConnectionManager extends StatelessWidget {
  const ConnectionManager({Key? key}) : super(key: key);

  @override
  Widget build(BuildContext context) {
    final serverModel = Provider.of<ServerModel>(context);
    return Column(
        children: serverModel.clients
            .map((client) => PaddingCard(
                title: translate(client.isFileTransfer
                    ? "Transfer file"
                    : client.type_() == ClientType.portForward
                        ? "TCP tunneling"
                        : "Share screen"),
                titleIcon: client.isFileTransfer
                    ? ZZDeskIcon(ZZDeskGlyph.folderTransfer, size: 22)
                    : client.type_() == ClientType.portForward
                        ? ZZDeskIcon(ZZDeskGlyph.network, size: 22)
                        : ZZDeskIcon(ZZDeskGlyph.share, size: 22),
                child: Column(children: [
                  Row(
                    mainAxisAlignment: MainAxisAlignment.spaceBetween,
                    children: [
                      Expanded(child: ClientInfo(client)),
                      const SizedBox.shrink(),
                    ],
                  ),
                  client.authorized
                      ? const SizedBox.shrink()
                      : Text(
                          translate("android_new_connection_tip"),
                          style: Theme.of(context).textTheme.bodyMedium,
                        ).marginOnly(bottom: 5),
                  client.authorized
                      ? _buildDisconnectButton(context, client)
                      : _buildNewConnectionHint(serverModel, client),
                ])))
            .toList());
  }

  Widget _buildDisconnectButton(BuildContext context, Client client) {
    final disconnectButton = OutlinedButton.icon(
      style: mobileBrandDangerButton(context),
      icon: const ZZDeskIcon(ZZDeskGlyph.close, size: 20),
      onPressed: () {
        bind.cmCloseConnection(connId: client.id);
        gFFI.invokeMethod("cancel_notification", client.id);
      },
      label: Text(translate("Disconnect")),
    );
    final buttons = [disconnectButton];
    if (client.inVoiceCall) {
      buttons.insert(
        0,
        OutlinedButton.icon(
          style: mobileBrandDangerButton(context),
          icon: const ZZDeskIcon(ZZDeskGlyph.phoneOff, size: 20),
          label: Text(translate("Stop")),
          onPressed: () {
            bind.cmCloseVoiceCall(id: client.id);
            gFFI.invokeMethod("cancel_notification", client.id);
          },
        ),
      );
    }

    if (buttons.length == 1) {
      return Container(
        alignment: Alignment.centerRight,
        child: disconnectButton,
      );
    } else {
      return Wrap(
          children: buttons,
          spacing: 8,
          runSpacing: 8,
          alignment: WrapAlignment.end);
    }
  }

  Widget _buildNewConnectionHint(ServerModel serverModel, Client client) {
    return MobileServerActionRow(actions: [
      TextButton(
          child: Text(translate("Dismiss")),
          onPressed: () {
            serverModel.sendLoginResponse(client, false);
          }).marginOnly(right: 15),
      if (serverModel.approveMode != 'password')
        ElevatedButton.icon(
            icon: const ZZDeskIcon(ZZDeskGlyph.check, size: 20),
            label: Text(translate("Accept")),
            onPressed: () {
              serverModel.sendLoginResponse(client, true);
            }),
    ]);
  }

  List<Widget> _buildNewVoiceCallHint(
      BuildContext context, ServerModel serverModel, Client client) {
    return [
      Text(
        translate("android_new_voice_call_tip"),
        style: Theme.of(context).textTheme.bodyMedium,
      ).marginOnly(bottom: 5),
      MobileServerActionRow(actions: [
        TextButton(
            child: Text(translate("Dismiss")),
            onPressed: () {
              serverModel.handleVoiceCall(client, false);
            }).marginOnly(right: 15),
        if (serverModel.approveMode != 'password')
          ElevatedButton.icon(
              icon: const ZZDeskIcon(ZZDeskGlyph.check, size: 20),
              label: Text(translate("Accept")),
              onPressed: () {
                serverModel.handleVoiceCall(client, true);
              }),
      ])
    ];
  }
}

class PaddingCard extends StatelessWidget {
  const PaddingCard({Key? key, required this.child, this.title, this.titleIcon})
      : super(key: key);

  final String? title;
  final Widget? titleIcon;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    final children = [child];
    if (title != null) {
      children.insert(
          0,
          Padding(
              padding: const EdgeInsets.fromLTRB(0, 5, 0, 8),
              child: Row(
                children: [
                  titleIcon?.marginOnly(right: 10) ?? const SizedBox.shrink(),
                  Expanded(
                    child: Text(title!,
                        style: Theme.of(context)
                            .textTheme
                            .titleMedium
                            ?.copyWith(fontWeight: AppTypography.medium)),
                  )
                ],
              )));
    }
    return SizedBox(
        width: double.maxFinite,
        child: Card(
          color: mobileBrandSurface(context),
          elevation: AppElevation.surface,
          shape: RoundedRectangleBorder(
            borderRadius: BorderRadius.circular(AppRadius.panel),
            side: BorderSide(color: mobileBrandLine(context)),
          ),
          margin: const EdgeInsets.fromLTRB(
              AppSpacing.lg, AppSpacing.md, AppSpacing.lg, 0),
          child: Padding(
            padding: const EdgeInsets.all(AppSpacing.lg),
            child: Column(
              children: children,
            ),
          ),
        ));
  }
}

class ClientInfo extends StatelessWidget {
  final Client client;
  ClientInfo(this.client);

  @override
  Widget build(BuildContext context) {
    return Padding(
        padding: const EdgeInsets.symmetric(vertical: 8),
        child: Column(children: [
          Row(
            children: [
              Padding(
                  padding: const EdgeInsets.only(right: 12),
                  child: _buildAvatar(context)),
              Expanded(
                  child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                    Text(client.name, style: const TextStyle(fontSize: 18)),
                    const SizedBox(width: 8),
                    Text(client.peerId, style: const TextStyle(fontSize: 10)),
                    if (client.portForward.isNotEmpty)
                      Text(
                          "${translate('TCP tunneling')}: ${client.portForward}",
                          style: const TextStyle(fontSize: 10)),
                  ]))
            ],
          ),
        ]));
  }

  Widget _buildAvatar(BuildContext context) {
    final fallback = CircleAvatar(
      backgroundColor: str2color(client.name,
          Theme.of(context).brightness == Brightness.light ? 255 : 150),
      child: Text(client.name.isNotEmpty ? client.name[0] : '?'),
    );
    return buildAvatarWidget(
          avatar: client.avatar,
          size: 40,
          fallback: fallback,
        ) ??
        fallback;
  }
}

void androidChannelInit() {
  gFFI.setMethodCallHandler((method, arguments) {
    debugPrint("flutter got android msg,$method,$arguments");
    try {
      switch (method) {
        case "start_capture":
          {
            gFFI.dialogManager.dismissAll();
            gFFI.serverModel.updateClientState();
            break;
          }
        case "on_state_changed":
          {
            var name = arguments["name"] as String;
            var value = arguments["value"] as String == "true";
            debugPrint("from jvm:on_state_changed,$name:$value");
            gFFI.serverModel.changeStatue(name, value);
            break;
          }
        case "on_android_permission_result":
          {
            var type = arguments["type"] as String;
            var result = arguments["result"] as bool;
            AndroidPermissionManager.complete(type, result);
            break;
          }
        case "on_media_projection_canceled":
          {
            gFFI.serverModel.stopService();
            break;
          }
        case "msgbox":
          {
            var type = arguments["type"] as String;
            var title = arguments["title"] as String;
            var text = arguments["text"] as String;
            var link = (arguments["link"] ?? '') as String;
            msgBox(gFFI.sessionId, type, title, text, link, gFFI.dialogManager);
            break;
          }
        case "stop_service":
          {
            print(
                "stop_service by kotlin, isStart:${gFFI.serverModel.isStart}");
            if (gFFI.serverModel.isStart) {
              gFFI.serverModel.stopService();
            }
            break;
          }
      }
    } catch (e) {
      debugPrintStack(label: "MethodCallHandler err:$e");
    }
    return "";
  });
}
