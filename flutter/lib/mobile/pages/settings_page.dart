import 'dart:async';
import 'dart:convert';
import 'dart:typed_data';

import 'package:flutter/material.dart';
import 'package:zzdesk/common/widgets/app_design.dart';
import 'package:zzdesk/common/zzlink_appflow_option.dart';
import 'package:zzdesk/common/widgets/default_server_override.dart';
import 'package:zzdesk/common/widgets/setting_widgets.dart';
import 'package:zzdesk/common/widgets/brand_icon.dart';
import 'package:zzdesk/desktop/pages/desktop_setting_page.dart';
import 'package:get/get.dart';
import 'package:provider/provider.dart';
import 'package:settings_ui/settings_ui.dart';

import '../../common.dart';
import '../../common/widgets/dialog.dart';
import '../../consts.dart';
import '../../models/model.dart';
import '../../models/platform_model.dart';
import '../../models/shortcut_model.dart';
import '../widgets/dialog.dart';
import '../widgets/relay_fallback_delay_tile.dart';
import 'home_page.dart';
import 'mobile_keyboard_shortcuts_page.dart';
import 'scan_page.dart';

class SettingsPage extends StatefulWidget implements PageShape {
  @override
  final title = translate("Settings");

  @override
  final icon = const ZZDeskIcon(ZZDeskGlyph.settings);

  @override
  final appBarActions = bind.isDisableSettings() ? [] : [ScanButton()];

  @override
  State<SettingsPage> createState() => _SettingsState();
}

const url = '';

enum KeepScreenOn {
  never,
  duringControlled,
  serviceOn,
}

String _keepScreenOnToOption(KeepScreenOn value) {
  switch (value) {
    case KeepScreenOn.never:
      return 'never';
    case KeepScreenOn.duringControlled:
      return 'during-controlled';
    case KeepScreenOn.serviceOn:
      return 'service-on';
  }
}

KeepScreenOn optionToKeepScreenOn(String value) {
  switch (value) {
    case 'never':
      return KeepScreenOn.never;
    case 'service-on':
      return KeepScreenOn.serviceOn;
    default:
      return KeepScreenOn.duringControlled;
  }
}

class _SettingsState extends State<SettingsPage> with WidgetsBindingObserver {
  final _hasIgnoreBattery =
      false; //androidVersion >= 26; // remove because not work on every device
  var _ignoreBatteryOpt = false;
  var _enableStartOnBoot = false;
  var _checkUpdateOnStartup = false;
  var _showTerminalExtraKeys = false;
  var _floatingWindowDisabled = false;
  var _keepScreenOn = KeepScreenOn.duringControlled; // relay on floating window
  var _enableAbr = false;
  var _denyLANDiscovery = false;
  final _hasIpListEntries = {
    for (final option in [kOptionIpBlacklist, kOptionWhitelist])
      option: ipListNotEmpty(option),
  };
  var _onlyIdWhiteList = false;
  var _enableDirectIPAccess = false;
  var _enableRecordSession = false;
  var _enableHardwareCodec = false;
  var _allowWebSocket = false;
  var _autoRecordIncomingSession = false;
  var _autoRecordOutgoingSession = false;
  var _allowAutoDisconnect = false;
  var _localIP = "";
  var _directAccessPort = "";
  var _fingerprint = "";
  var _buildDate = "";
  var _myId = "";
  var _autoDisconnectTimeout = "";
  var _hideServer = false;
  var _hideProxy = false;
  var _hideNetwork = false;
  var _hideWebSocket = false;
  var _enableTrustedDevices = false;
  var _enableTcpPunch = false;
  var _enableUdpPunch = false;
  var _allowInsecureTlsFallback = false;
  var _disableUdp = false;
  var _enableIpv6Punch = false;
  var _enableWebrtc = false;
  var _isUsingPublicServer = false;
  var _preventSleepWhileConnected = true;

  _SettingsState() {
    _enableAbr = option2bool(
        kOptionEnableAbr, bind.mainGetOptionSync(key: kOptionEnableAbr));
    _denyLANDiscovery = !option2bool(kOptionEnableLanDiscovery,
        bind.mainGetOptionSync(key: kOptionEnableLanDiscovery));
    _onlyIdWhiteList = idWhitelistNotEmpty();
    _enableDirectIPAccess = option2bool(
        kOptionDirectServer, bind.mainGetOptionSync(key: kOptionDirectServer));
    _enableRecordSession = option2bool(kOptionEnableRecordSession,
        bind.mainGetOptionSync(key: kOptionEnableRecordSession));
    _enableHardwareCodec = option2bool(kOptionEnableHwcodec,
        bind.mainGetOptionSync(key: kOptionEnableHwcodec));
    _allowWebSocket = mainGetBoolOptionSync(kOptionAllowWebSocket);
    _allowInsecureTlsFallback =
        mainGetBoolOptionSync(kOptionAllowInsecureTLSFallback);
    _disableUdp = bind.mainGetOptionSync(key: kOptionDisableUdp) == 'Y';
    _autoRecordIncomingSession = option2bool(kOptionAllowAutoRecordIncoming,
        bind.mainGetOptionSync(key: kOptionAllowAutoRecordIncoming));
    _autoRecordOutgoingSession = option2bool(kOptionAllowAutoRecordOutgoing,
        bind.mainGetLocalOption(key: kOptionAllowAutoRecordOutgoing));
    _localIP = bind.mainGetOptionSync(key: 'local-ip-addr');
    _directAccessPort = bind.mainGetOptionSync(key: kOptionDirectAccessPort);
    _allowAutoDisconnect = option2bool(kOptionAllowAutoDisconnect,
        bind.mainGetOptionSync(key: kOptionAllowAutoDisconnect));
    _autoDisconnectTimeout =
        bind.mainGetOptionSync(key: kOptionAutoDisconnectTimeout);
    _hideServer =
        bind.mainGetBuildinOption(key: kOptionHideServerSetting) == 'Y';
    _hideProxy = bind.mainGetBuildinOption(key: kOptionHideProxySetting) == 'Y';
    _hideNetwork =
        bind.mainGetBuildinOption(key: kOptionHideNetworkSetting) == 'Y';
    _hideWebSocket =
        bind.mainGetBuildinOption(key: kOptionHideWebSocketSetting) == 'Y' ||
            isWeb;
    _enableTrustedDevices = mainGetBoolOptionSync(kOptionEnableTrustedDevices);
    _enableTcpPunch = mainGetLocalBoolOptionSync(kOptionEnableTcpPunch);
    _enableUdpPunch = mainGetLocalBoolOptionSync(kOptionEnableUdpPunch);
    _enableIpv6Punch = mainGetLocalBoolOptionSync(kOptionEnableIpv6Punch);
    _enableWebrtc = mainGetLocalBoolOptionSync(kOptionEnableWebrtc);
    _preventSleepWhileConnected =
        mainGetLocalBoolOptionSync(kOptionKeepAwakeDuringOutgoingSessions);
    _showTerminalExtraKeys =
        mainGetLocalBoolOptionSync(kOptionEnableShowTerminalExtraKeys);
  }

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);

    WidgetsBinding.instance.addPostFrameCallback((_) async {
      var update = false;

      if (_hasIgnoreBattery) {
        if (await checkAndUpdateIgnoreBatteryStatus()) {
          update = true;
        }
      }

      if (await checkAndUpdateStartOnBoot()) {
        update = true;
      }

      // start on boot depends on ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS and SYSTEM_ALERT_WINDOW
      var enableStartOnBoot =
          await gFFI.invokeMethod(AndroidChannel.kGetStartOnBootOpt);
      if (enableStartOnBoot) {
        if (!await canStartOnBoot()) {
          enableStartOnBoot = false;
          gFFI.invokeMethod(AndroidChannel.kSetStartOnBootOpt, false);
        }
      }

      if (enableStartOnBoot != _enableStartOnBoot) {
        update = true;
        _enableStartOnBoot = enableStartOnBoot;
      }

      var checkUpdateOnStartup =
          mainGetLocalBoolOptionSync(kOptionEnableCheckUpdate);
      if (checkUpdateOnStartup != _checkUpdateOnStartup) {
        update = true;
        _checkUpdateOnStartup = checkUpdateOnStartup;
      }

      var floatingWindowDisabled =
          bind.mainGetLocalOption(key: kOptionDisableFloatingWindow) == "Y" ||
              !await AndroidPermissionManager.check(kSystemAlertWindow);
      if (floatingWindowDisabled != _floatingWindowDisabled) {
        update = true;
        _floatingWindowDisabled = floatingWindowDisabled;
      }

      final keepScreenOn = _floatingWindowDisabled
          ? KeepScreenOn.never
          : optionToKeepScreenOn(
              bind.mainGetLocalOption(key: kOptionKeepScreenOn));
      if (keepScreenOn != _keepScreenOn) {
        update = true;
        _keepScreenOn = keepScreenOn;
      }

      final fingerprint = await bind.mainGetFingerprint();
      if (_fingerprint != fingerprint) {
        update = true;
        _fingerprint = fingerprint;
      }

      final buildDate = await bind.mainGetBuildDate();
      if (_buildDate != buildDate) {
        update = true;
        _buildDate = buildDate;
      }

      final myId = await bind.mainGetMyId();
      if (_myId != myId) {
        update = true;
        _myId = myId;
      }

      final isUsingPublicServer = await bind.mainIsUsingPublicServer();
      if (_isUsingPublicServer != isUsingPublicServer) {
        update = true;
        _isUsingPublicServer = isUsingPublicServer;
      }

      if (update) {
        setState(() {});
      }
    });
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    super.dispose();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.resumed) {
      () async {
        final ibs = await checkAndUpdateIgnoreBatteryStatus();
        final sob = await checkAndUpdateStartOnBoot();
        if (ibs || sob) {
          setState(() {});
        }
      }();
    }
  }

  Future<bool> checkAndUpdateIgnoreBatteryStatus() async {
    final res = await AndroidPermissionManager.check(
        kRequestIgnoreBatteryOptimizations);
    if (_ignoreBatteryOpt != res) {
      _ignoreBatteryOpt = res;
      return true;
    } else {
      return false;
    }
  }

  Future<bool> checkAndUpdateStartOnBoot() async {
    if (!await canStartOnBoot() && _enableStartOnBoot) {
      _enableStartOnBoot = false;
      debugPrint(
          "checkAndUpdateStartOnBoot and set _enableStartOnBoot -> false");
      gFFI.invokeMethod(AndroidChannel.kSetStartOnBootOpt, false);
      return true;
    } else {
      return false;
    }
  }

  @override
  Widget build(BuildContext context) {
    Provider.of<FfiModel>(context);
    final outgoingOnly = bind.isOutgoingOnly();
    final incomingOnly = bind.isIncomingOnly();
    final customClientSection = CustomSettingsSection(
        child: Column(
      children: [
        if (bind.isCustomClient())
          Align(
            alignment: Alignment.center,
            child: loadPowered(context),
          ),
        Align(
          alignment: Alignment.center,
          child: loadLogo(),
        )
      ],
    ));
    final List<AbstractSettingsTile> enhancementsTiles = [];
    final enable2fa = bind.mainHasValid2FaSync();
    final List<AbstractSettingsTile> tfaTiles = [
      SettingsTile.switchTile(
        title: Text(translate('enable-2fa-title')),
        initialValue: enable2fa,
        onToggle: (v) async {
          update() async {
            setState(() {});
          }

          if (v == false) {
            CommonConfirmDialog(
                gFFI.dialogManager, translate('cancel-2fa-confirm-tip'), () {
              change2fa(callback: update);
            });
          } else {
            change2fa(callback: update);
          }
        },
      ),
      if (enable2fa)
        SettingsTile.switchTile(
          title: Text(translate('Telegram bot')),
          initialValue: bind.mainHasValidBotSync(),
          onToggle: (v) async {
            update() async {
              setState(() {});
            }

            if (v == false) {
              CommonConfirmDialog(
                  gFFI.dialogManager, translate('cancel-bot-confirm-tip'), () {
                changeBot(callback: update);
              });
            } else {
              changeBot(callback: update);
            }
          },
        ),
      if (enable2fa)
        SettingsTile.switchTile(
          title: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(translate('Enable trusted devices')),
              Text('* ${translate('enable-trusted-devices-tip')}',
                  style: Theme.of(context).textTheme.bodySmall),
            ],
          ),
          initialValue: _enableTrustedDevices,
          onToggle: isOptionFixed(kOptionEnableTrustedDevices)
              ? null
              : (v) async {
                  try {
                    await mainSetBoolOption(kOptionEnableTrustedDevices, v);
                    if (!mounted) return;
                    setState(() {
                      _enableTrustedDevices = v;
                    });
                  } catch (error) {
                    showToast(error.toString());
                  }
                },
        ),
      if (enable2fa && _enableTrustedDevices)
        SettingsTile(
          title: Text(translate('Trust duration (days)')),
          trailing: trustedDeviceExpiration(
            enabled: true,
            showLabel: false,
            onChanged: () {
              if (mounted) setState(() {});
            },
          ),
        ),
      if (enable2fa && _enableTrustedDevices)
        SettingsTile(
            title: Text(translate('Manage trusted devices')),
            trailing: const ZZDeskIcon(ZZDeskGlyph.chevronRight, size: 18),
            onPressed: (context) {
              Navigator.push(context, MaterialPageRoute(builder: (context) {
                return _ManageTrustedDevices();
              }));
            })
    ];
    final List<AbstractSettingsTile> shareScreenTiles = [
      SettingsTile.switchTile(
        title: Text(translate('Deny LAN discovery')),
        initialValue: _denyLANDiscovery,
        onToggle: isOptionFixed(kOptionEnableLanDiscovery)
            ? null
            : (v) async {
                await bind.mainSetOption(
                    key: kOptionEnableLanDiscovery,
                    value: bool2option(kOptionEnableLanDiscovery, !v));
                final newValue = !option2bool(kOptionEnableLanDiscovery,
                    await bind.mainGetOption(key: kOptionEnableLanDiscovery));
                setState(() {
                  _denyLANDiscovery = newValue;
                });
              },
      ),
      for (final entry in _hasIpListEntries.entries)
        SettingsTile.switchTile(
          title: Row(children: [
            Expanded(
                child: Text(translate(entry.key == kOptionIpBlacklist
                    ? 'Use IP blacklisting'
                    : 'Use IP Whitelisting'))),
            Offstage(
                    offstage: !entry.value,
                    child: ZZDeskIcon(ZZDeskGlyph.warning,
                        size: 19,
                        color: Theme.of(context).brightness == Brightness.dark
                            ? const Color(0xFFF2B84B)
                            : const Color(0xFF9A6700)))
                .marginOnly(left: 5)
          ]),
          initialValue: entry.value,
          onToggle: (_) => changeIpList(entry.key, callback: () {
            if (mounted) {
              setState(() =>
                  _hasIpListEntries[entry.key] = ipListNotEmpty(entry.key));
            }
          }),
        ),
      SettingsTile.switchTile(
        title: Row(children: [
          Expanded(child: Text(translate('Use ID whitelisting'))),
          Offstage(
                  offstage: !_onlyIdWhiteList,
                  child: ZZDeskIcon(ZZDeskGlyph.warning,
                      size: 19,
                      color: Theme.of(context).brightness == Brightness.dark
                          ? const Color(0xFFF2B84B)
                          : const Color(0xFF9A6700)))
              .marginOnly(left: 5)
        ]),
        initialValue: _onlyIdWhiteList,
        onToggle: (_) async {
          update() async {
            final onlyIdWhiteList = idWhitelistNotEmpty();
            if (onlyIdWhiteList != _onlyIdWhiteList) {
              setState(() {
                _onlyIdWhiteList = onlyIdWhiteList;
              });
            }
          }

          changeIdWhiteList(callback: update);
        },
      ),
      SettingsTile.switchTile(
        title: Text(translate('Adaptive bitrate')),
        initialValue: _enableAbr,
        onToggle: isOptionFixed(kOptionEnableAbr)
            ? null
            : (v) async {
                await mainSetBoolOption(kOptionEnableAbr, v);
                final newValue = await mainGetBoolOption(kOptionEnableAbr);
                setState(() {
                  _enableAbr = newValue;
                });
              },
      ),
      SettingsTile.switchTile(
        title: Text(translate('Enable recording session')),
        initialValue: _enableRecordSession,
        onToggle: isOptionFixed(kOptionEnableRecordSession)
            ? null
            : (v) async {
                await mainSetBoolOption(kOptionEnableRecordSession, v);
                final newValue =
                    await mainGetBoolOption(kOptionEnableRecordSession);
                setState(() {
                  _enableRecordSession = newValue;
                });
              },
      ),
      SettingsTile.switchTile(
        title: Row(
            mainAxisAlignment: MainAxisAlignment.spaceBetween,
            crossAxisAlignment: CrossAxisAlignment.center,
            children: [
              Expanded(
                  child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                    Text(translate("Direct IP Access")),
                    Offstage(
                        offstage: !_enableDirectIPAccess,
                        child: Text(
                          '${translate("Local Address")}: $_localIP${_directAccessPort.isEmpty ? "" : ":$_directAccessPort"}',
                          style: Theme.of(context).textTheme.bodySmall,
                        )),
                  ])),
              Offstage(
                  offstage: !_enableDirectIPAccess,
                  child: IconButton(
                      padding: EdgeInsets.zero,
                      icon: const ZZDeskIcon(ZZDeskGlyph.edit, size: 20),
                      onPressed: isOptionFixed(kOptionDirectAccessPort)
                          ? null
                          : () async {
                              final port = await changeDirectAccessPort(
                                  _localIP, _directAccessPort);
                              setState(() {
                                _directAccessPort = port;
                              });
                            }))
            ]),
        initialValue: _enableDirectIPAccess,
        onToggle: isOptionFixed(kOptionDirectServer)
            ? null
            : (_) async {
                _enableDirectIPAccess = !_enableDirectIPAccess;
                String value =
                    bool2option(kOptionDirectServer, _enableDirectIPAccess);
                await bind.mainSetOption(
                    key: kOptionDirectServer, value: value);
                setState(() {});
              },
      ),
      SettingsTile.switchTile(
        title: Row(
            mainAxisAlignment: MainAxisAlignment.spaceBetween,
            crossAxisAlignment: CrossAxisAlignment.center,
            children: [
              Expanded(
                  child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                    Text(translate("auto_disconnect_option_tip")),
                    Offstage(
                        offstage: !_allowAutoDisconnect,
                        child: Text(
                          '${_autoDisconnectTimeout.isEmpty ? '10' : _autoDisconnectTimeout} min',
                          style: Theme.of(context).textTheme.bodySmall,
                        )),
                  ])),
              Offstage(
                  offstage: !_allowAutoDisconnect,
                  child: IconButton(
                      padding: EdgeInsets.zero,
                      icon: const ZZDeskIcon(ZZDeskGlyph.edit, size: 20),
                      onPressed: isOptionFixed(kOptionAutoDisconnectTimeout)
                          ? null
                          : () async {
                              final timeout = await changeAutoDisconnectTimeout(
                                  _autoDisconnectTimeout);
                              setState(() {
                                _autoDisconnectTimeout = timeout;
                              });
                            }))
            ]),
        initialValue: _allowAutoDisconnect,
        onToggle: isOptionFixed(kOptionAllowAutoDisconnect)
            ? null
            : (_) async {
                _allowAutoDisconnect = !_allowAutoDisconnect;
                String value = bool2option(
                    kOptionAllowAutoDisconnect, _allowAutoDisconnect);
                await bind.mainSetOption(
                    key: kOptionAllowAutoDisconnect, value: value);
                setState(() {});
              },
      )
    ];
    if (_hasIgnoreBattery) {
      enhancementsTiles.insert(
          0,
          SettingsTile.switchTile(
              initialValue: _ignoreBatteryOpt,
              title: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(translate('Keep ZZDesk background service')),
                    Text('* ${translate('Ignore Battery Optimizations')}',
                        style: Theme.of(context).textTheme.bodySmall),
                  ]),
              onToggle: (v) async {
                if (v) {
                  await AndroidPermissionManager.request(
                      kRequestIgnoreBatteryOptimizations);
                } else {
                  final res = await gFFI.dialogManager.show<bool>(
                      (setState, close, context) => CustomAlertDialog(
                            title: Text(translate("Open System Setting")),
                            content: Text(translate(
                                "android_open_battery_optimizations_tip")),
                            actions: [
                              dialogButton("Cancel",
                                  onPressed: () => close(), isOutline: true),
                              dialogButton(
                                "Open System Setting",
                                onPressed: () => close(true),
                              ),
                            ],
                          ));
                  if (res == true) {
                    AndroidPermissionManager.startAction(
                        kActionApplicationDetailsSettings);
                  }
                }
              }));
    }
    enhancementsTiles.add(SettingsTile.switchTile(
        initialValue: _enableStartOnBoot,
        title: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Text(translate('Start on boot')),
          Text(
              '* ${translate('Start the screen sharing service on boot, requires special permissions')}',
              style: Theme.of(context).textTheme.bodySmall),
        ]),
        onToggle: (toValue) async {
          if (toValue) {
            // 1. request kIgnoreBatteryOptimizations
            if (!await AndroidPermissionManager.check(
                kRequestIgnoreBatteryOptimizations)) {
              if (!await AndroidPermissionManager.request(
                  kRequestIgnoreBatteryOptimizations)) {
                return;
              }
            }

            // 2. request kSystemAlertWindow
            if (!await AndroidPermissionManager.check(kSystemAlertWindow)) {
              if (!await AndroidPermissionManager.request(kSystemAlertWindow)) {
                return;
              }
            }

            // (Optional) 3. request input permission
          }
          setState(() => _enableStartOnBoot = toValue);

          gFFI.invokeMethod(AndroidChannel.kSetStartOnBootOpt, toValue);
        }));

    if (softwareUpdatesEnabled && !bind.isCustomClient()) {
      enhancementsTiles.add(
        SettingsTile.switchTile(
          initialValue: _checkUpdateOnStartup,
          title:
              Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            Text(translate('Check for software update on startup')),
          ]),
          onToggle: (bool toValue) async {
            await mainSetLocalBoolOption(kOptionEnableCheckUpdate, toValue);
            setState(() => _checkUpdateOnStartup = toValue);
          },
        ),
      );
    }

    enhancementsTiles.add(
      SettingsTile.switchTile(
        initialValue: _showTerminalExtraKeys,
        title: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Text(translate('Show terminal extra keys')),
        ]),
        onToggle: (bool v) async {
          await mainSetLocalBoolOption(kOptionEnableShowTerminalExtraKeys, v);
          final newValue =
              mainGetLocalBoolOptionSync(kOptionEnableShowTerminalExtraKeys);
          setState(() {
            _showTerminalExtraKeys = newValue;
          });
        },
      ),
    );

    onFloatingWindowChanged(bool toValue) async {
      if (toValue) {
        if (!await AndroidPermissionManager.check(kSystemAlertWindow)) {
          if (!await AndroidPermissionManager.request(kSystemAlertWindow)) {
            return;
          }
        }
      }
      final disable = !toValue;
      bind.mainSetLocalOption(
          key: kOptionDisableFloatingWindow,
          value: disable ? 'Y' : defaultOptionNo);
      setState(() => _floatingWindowDisabled = disable);
      gFFI.serverModel.androidUpdatekeepScreenOn();
    }

    enhancementsTiles.add(SettingsTile.switchTile(
        initialValue: !_floatingWindowDisabled,
        title: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Text(translate('Floating window')),
          Text('* ${translate('floating_window_tip')}',
              style: Theme.of(context).textTheme.bodySmall),
        ]),
        onToggle: bind.mainIsOptionFixed(key: kOptionDisableFloatingWindow)
            ? null
            : onFloatingWindowChanged));

    enhancementsTiles.add(_getPopupDialogRadioEntry(
      title: 'Keep screen on',
      list: [
        _RadioEntry('Never', _keepScreenOnToOption(KeepScreenOn.never)),
        _RadioEntry('During controlled',
            _keepScreenOnToOption(KeepScreenOn.duringControlled)),
        _RadioEntry('During service is on',
            _keepScreenOnToOption(KeepScreenOn.serviceOn)),
      ],
      getter: () => _keepScreenOnToOption(_floatingWindowDisabled
          ? KeepScreenOn.never
          : optionToKeepScreenOn(
              bind.mainGetLocalOption(key: kOptionKeepScreenOn))),
      asyncSetter: isOptionFixed(kOptionKeepScreenOn) || _floatingWindowDisabled
          ? null
          : (value) async {
              await bind.mainSetLocalOption(
                  key: kOptionKeepScreenOn, value: value);
              setState(() => _keepScreenOn = optionToKeepScreenOn(value));
              gFFI.serverModel.androidUpdatekeepScreenOn();
            },
    ));

    final disabledSettings = bind.isDisableSettings();
    final hideSecuritySettings =
        bind.mainGetBuildinOption(key: kOptionHideSecuritySetting) == 'Y';
    // Preserve the original controlled-host security visibility for QoS and
    // outgoing/local visibility for the other native options.
    final zzlinkTiles = <AbstractSettingsTile>[
      if (!incomingOnly &&
          (_enableUdpPunch ||
              _enableIpv6Punch ||
              (_enableWebrtc && _enableTcpPunch)))
        SettingsTile.switchTile(
          title: Text(translate(zzlinkSchedulerLabel)),
          initialValue: mainGetLocalBoolOptionSync(kOptionAllowZzlink),
          onToggle: isOptionFixed(kOptionAllowZzlink)
              ? null
              : (v) async {
                  await mainSetLocalBoolOption(kOptionAllowZzlink, v);
                  if (mounted) setState(() {});
                },
        ),
      if (!incomingOnly &&
          bind.mainGetBuildinOption(key: 'zzlink-quic-build-capability') == 'Y' &&
          mainGetBoolOptionSync(kOptionAllowZzlinkMigration))
        SettingsTile.switchTile(
          title: Text(translate('QUIC direct (experimental)')),
          initialValue: mainGetBoolOptionSync(kOptionAllowZzlinkQuic),
          onToggle: isOptionFixed(kOptionAllowZzlinkQuic)
              ? null
              : (v) async {
                  await mainSetBoolOption(kOptionAllowZzlinkQuic, v);
                  if (mounted) setState(() {});
                },
        ),
      if (!incomingOnly &&
          canShowZzlinkAppflow(
            nativeCapability: bind.mainGetBuildinOption(
                key: 'zzlink-appflow-build-capability'),
            migration: mainGetBoolOptionSync(kOptionAllowZzlinkMigration),
            quic: mainGetBoolOptionSync(kOptionAllowZzlinkQuic),
          ))
        SettingsTile.switchTile(
          title: Text(translate(zzlinkAppflowLabel)),
          initialValue: mainGetBoolOptionSync(kOptionAllowZzlinkAppflow),
          onToggle: isOptionFixed(kOptionAllowZzlinkAppflow)
              ? null
              : (v) async {
                  await mainSetBoolOption(kOptionAllowZzlinkAppflow, v);
                  if (mounted) setState(() {});
                },
        ),
      if (isAndroid && !disabledSettings && !outgoingOnly && !hideSecuritySettings)
        SettingsTile.switchTile(
          title: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(translate('Responsive weak-network mode (Experimental)')),
              Text(
                translate('Responsive weak-network mode tip'),
                style: Theme.of(context).textTheme.bodySmall,
              ),
            ],
          ),
          initialValue: mainGetBoolOptionSync(kOptionAllowZzlinkResponsiveQos),
          onToggle: isOptionFixed(kOptionAllowZzlinkResponsiveQos)
              ? null
              : (v) async {
                  await mainSetBoolOption(kOptionAllowZzlinkResponsiveQos, v);
                  if (mounted) setState(() {});
                },
        ),
    ];
    final nativeTitle = mobileIosLargeTitleEnabled(context);
    final settings = SettingsList(
      contentPadding: const EdgeInsets.fromLTRB(
          AppSpacing.lg, AppSpacing.md, AppSpacing.lg, AppSpacing.xl),
      lightTheme: const SettingsThemeData(
          settingsListBackground: AppColors.lightWorkspace),
      darkTheme:
          SettingsThemeData(settingsListBackground: AppColors.darkWorkspace),
      sections: [
        customClientSection,
        BrandMobileSettingsSection(
            title: nativeTitle ? null : Text(translate("Settings")),
            tiles: [
              if (!disabledSettings && !_hideNetwork && !_hideServer)
                SettingsTile(
                    title: Text(translate('ID/Relay Server')),
                    leading: const ZZDeskIcon(ZZDeskGlyph.network, size: 19),
                    onPressed: (context) {
                      showServerSettings(gFFI.dialogManager, (callback) async {
                        _isUsingPublicServer =
                            await bind.mainIsUsingPublicServer();
                        setState(callback);
                      });
                    }),
              if (!_hideNetwork && !_hideProxy)
                SettingsTile(
                    title: Text(translate('Socks5/Http(s) Proxy')),
                    leading: const ZZDeskIcon(ZZDeskGlyph.network, size: 19),
                    onPressed: (context) {
                      changeSocks5Proxy();
                    }),
              if (!disabledSettings && !_hideNetwork && !_hideWebSocket)
                SettingsTile.switchTile(
                  title: Text(translate('Use WebSocket')),
                  initialValue: _allowWebSocket,
                  onToggle: isOptionFixed(kOptionAllowWebSocket)
                      ? null
                      : (v) async {
                          await mainSetBoolOption(kOptionAllowWebSocket, v);
                          final newValue =
                              await mainGetBoolOption(kOptionAllowWebSocket);
                          setState(() {
                            _allowWebSocket = newValue;
                          });
                        },
                ),
              if (!_isUsingPublicServer)
                SettingsTile.switchTile(
                  title: Text(translate('Allow insecure TLS fallback')),
                  initialValue: _allowInsecureTlsFallback,
                  onToggle: isOptionFixed(kOptionAllowInsecureTLSFallback)
                      ? null
                      : (v) async {
                          await mainSetBoolOption(
                              kOptionAllowInsecureTLSFallback, v);
                          final newValue = mainGetBoolOptionSync(
                              kOptionAllowInsecureTLSFallback);
                          setState(() {
                            _allowInsecureTlsFallback = newValue;
                          });
                        },
                ),
              if (isAndroid && !outgoingOnly && !_isUsingPublicServer)
                SettingsTile.switchTile(
                  title: Text(translate('Disable UDP')),
                  initialValue: _disableUdp,
                  onToggle: isOptionFixed(kOptionDisableUdp)
                      ? null
                      : (v) async {
                          await bind.mainSetOption(
                              key: kOptionDisableUdp, value: v ? 'Y' : 'N');
                          final newValue =
                              bind.mainGetOptionSync(key: kOptionDisableUdp) ==
                                  'Y';
                          setState(() {
                            _disableUdp = newValue;
                          });
                        },
                ),
              if (!incomingOnly)
                SettingsTile.switchTile(
                  title: Text(translate('Enable TCP hole punching')),
                  initialValue: _enableTcpPunch,
                  onToggle: isOptionFixed(kOptionEnableTcpPunch)
                      ? null
                      : (v) async {
                          await mainSetLocalBoolOption(
                              kOptionEnableTcpPunch, v);
                          final newValue =
                              mainGetLocalBoolOptionSync(kOptionEnableTcpPunch);
                          setState(() {
                            _enableTcpPunch = newValue;
                          });
                        },
                ),
              if (!incomingOnly)
                SettingsTile.switchTile(
                  title: Text(translate('Enable UDP hole punching')),
                  initialValue: _enableUdpPunch,
                  onToggle: isOptionFixed(kOptionEnableUdpPunch)
                      ? null
                      : (v) async {
                          await mainSetLocalBoolOption(
                              kOptionEnableUdpPunch, v);
                          final newValue =
                              mainGetLocalBoolOptionSync(kOptionEnableUdpPunch);
                          setState(() {
                            _enableUdpPunch = newValue;
                          });
                        },
                ),
              if (!incomingOnly)
                SettingsTile.switchTile(
                  title: Text(translate('Enable IPv6 P2P connection')),
                  initialValue: _enableIpv6Punch,
                  onToggle: isOptionFixed(kOptionEnableIpv6Punch)
                      ? null
                      : (v) async {
                          await mainSetLocalBoolOption(
                              kOptionEnableIpv6Punch, v);
                          final newValue = mainGetLocalBoolOptionSync(
                              kOptionEnableIpv6Punch);
                          setState(() {
                            _enableIpv6Punch = newValue;
                          });
                        },
                ),
              if (!incomingOnly)
                SettingsTile.switchTile(
                  title: Text(translate('Enable WebRTC P2P connection')),
                  initialValue: _enableWebrtc,
                  onToggle: isOptionFixed(kOptionEnableWebrtc)
                      ? null
                      : (v) async {
                          await mainSetLocalBoolOption(kOptionEnableWebrtc, v);
                          final newValue =
                              mainGetLocalBoolOptionSync(kOptionEnableWebrtc);
                          setState(() {
                            _enableWebrtc = newValue;
                          });
                        },
                ),
              if (!incomingOnly &&
                  (_enableWebrtc ||
                      bind.mainGetBuildinOption(key: 'zzlink-quic-build-capability') == 'Y'))
                SettingsTile.switchTile(
                  title: Text(translate('Relay to direct handover (experimental)')),
                  initialValue: mainGetBoolOptionSync(kOptionAllowZzlinkMigration),
                  onToggle: isOptionFixed(kOptionAllowZzlinkMigration)
                      ? null
                      : (v) async {
                          await mainSetBoolOption(kOptionAllowZzlinkMigration, v);
                          if (mounted) setState(() {});
                        },
                ),
              if (!incomingOnly &&
                  (_enableUdpPunch || _enableIpv6Punch || _enableWebrtc))
                relayFallbackDelayTile(
                  title: translate('Relay fallback delay in seconds'),
                  applyLabel: translate('Apply'),
                  cancelLabel: translate('Cancel'),
                  stored:
                      bind.mainGetLocalOption(key: kOptionRelayFallbackDelay),
                  fixed: isOptionFixed(kOptionRelayFallbackDelay),
                  save: (value) async {
                    if (isOptionFixed(kOptionRelayFallbackDelay)) return;
                    await bind.mainSetLocalOption(
                        key: kOptionRelayFallbackDelay, value: value);
                    if (mounted) setState(() {});
                  },
                ),
              SettingsTile(
                  title: Text(translate('Language')),
                  leading: const ZZDeskIcon(ZZDeskGlyph.language, size: 19),
                  onPressed: (context) {
                    showLanguageSettings(gFFI.dialogManager);
                  }),
              SettingsTile(
                title: Text(translate(
                    Theme.of(context).brightness == Brightness.light
                        ? 'Light Theme'
                        : 'Dark Theme')),
                leading: ZZDeskIcon(
                    Theme.of(context).brightness == Brightness.light
                        ? ZZDeskGlyph.moon
                        : ZZDeskGlyph.sun,
                    size: 19),
                onPressed: (context) {
                  showThemeSettings(gFFI.dialogManager);
                },
              ),
              if (!disabledSettings)
                SettingsTile.navigation(
                  leading: const ZZDeskIcon(ZZDeskGlyph.keyboard, size: 19),
                  title: Text(translate('Keyboard shortcuts')),
                  description: Text(ShortcutModel.isEnabled()
                      ? translate('On')
                      : translate('Off')),
                  trailing:
                      const ZZDeskIcon(ZZDeskGlyph.chevronRight, size: 18),
                  onPressed: (context) {
                    Navigator.push(
                        context,
                        MaterialPageRoute(
                          builder: (_) => const MobileKeyboardShortcutsPage(),
                        )).then((_) {
                      if (mounted) setState(() {});
                    });
                  },
                ),
              if (!incomingOnly)
                SettingsTile.switchTile(
                  title: Text(
                      translate('keep-awake-during-outgoing-sessions-label')),
                  initialValue: _preventSleepWhileConnected,
                  onToggle: (v) async {
                    await mainSetLocalBoolOption(
                        kOptionKeepAwakeDuringOutgoingSessions, v);
                    setState(() {
                      _preventSleepWhileConnected = v;
                    });
                  },
                ),
            ]),
        if (zzlinkTiles.isNotEmpty)
          BrandMobileSettingsSection(
              title: Text(translate(zzlinkSettingsTitle)),
              tiles: zzlinkTiles),
        if (isAndroid)
          BrandMobileSettingsSection(
              title: Text(translate('Hardware Codec')),
              tiles: [
                SettingsTile.switchTile(
                  title: Text(translate('Enable hardware codec')),
                  initialValue: _enableHardwareCodec,
                  onToggle: isOptionFixed(kOptionEnableHwcodec)
                      ? null
                      : (v) async {
                          await mainSetBoolOption(kOptionEnableHwcodec, v);
                          final newValue =
                              await mainGetBoolOption(kOptionEnableHwcodec);
                          setState(() {
                            _enableHardwareCodec = newValue;
                          });
                        },
                ),
              ]),
        if (isAndroid)
          BrandMobileSettingsSection(
            title: Text(translate("Recording")),
            tiles: [
              if (!outgoingOnly)
                SettingsTile.switchTile(
                  title:
                      Text(translate('Automatically record incoming sessions')),
                  initialValue: _autoRecordIncomingSession,
                  onToggle: isOptionFixed(kOptionAllowAutoRecordIncoming)
                      ? null
                      : (v) async {
                          await bind.mainSetOption(
                              key: kOptionAllowAutoRecordIncoming,
                              value: bool2option(
                                  kOptionAllowAutoRecordIncoming, v));
                          final newValue = option2bool(
                              kOptionAllowAutoRecordIncoming,
                              await bind.mainGetOption(
                                  key: kOptionAllowAutoRecordIncoming));
                          setState(() {
                            _autoRecordIncomingSession = newValue;
                          });
                        },
                ),
              if (!incomingOnly)
                SettingsTile.switchTile(
                  title:
                      Text(translate('Automatically record outgoing sessions')),
                  initialValue: _autoRecordOutgoingSession,
                  onToggle: isOptionFixed(kOptionAllowAutoRecordOutgoing)
                      ? null
                      : (v) async {
                          await bind.mainSetLocalOption(
                              key: kOptionAllowAutoRecordOutgoing,
                              value: bool2option(
                                  kOptionAllowAutoRecordOutgoing, v));
                          final newValue = option2bool(
                              kOptionAllowAutoRecordOutgoing,
                              bind.mainGetLocalOption(
                                  key: kOptionAllowAutoRecordOutgoing));
                          setState(() {
                            _autoRecordOutgoingSession = newValue;
                          });
                        },
                ),
              SettingsTile(
                title: Text(translate("Directory")),
                description: Text(bind.mainVideoSaveDirectory(root: false)),
              ),
            ],
          ),
        if (isAndroid &&
            !disabledSettings &&
            !outgoingOnly &&
            !hideSecuritySettings)
          BrandMobileSettingsSection(title: Text('2FA'), tiles: tfaTiles),
        if (isAndroid &&
            !disabledSettings &&
            !outgoingOnly &&
            !hideSecuritySettings)
          BrandMobileSettingsSection(
            title: Text(translate("Share screen")),
            tiles: shareScreenTiles,
          ),
        if (!bind.isIncomingOnly()) defaultDisplaySection(),
        if (isAndroid &&
            !disabledSettings &&
            !outgoingOnly &&
            !hideSecuritySettings)
          BrandMobileSettingsSection(
            title: Text(translate("Enhancements")),
            tiles: enhancementsTiles,
          ),
        BrandMobileSettingsSection(
          title: Text(translate("About")),
          tiles: [
            defaultServerVersionTile(
                version: version, enabled: !isWeb && !disabledSettings),
            SettingsTile(
                title: Text(translate("Build Date")),
                value: Padding(
                  padding: EdgeInsets.symmetric(vertical: 8),
                  child: Text(_buildDate),
                ),
                leading: const ZZDeskIcon(ZZDeskGlyph.clock, size: 19)),
            if (isAndroid)
              SettingsTile(
                  onPressed: (context) => onCopyFingerprint(_fingerprint),
                  title: Text(translate("Fingerprint")),
                  value: Padding(
                    padding: EdgeInsets.symmetric(vertical: 8),
                    child: Text(_fingerprint),
                  ),
                  leading: const ZZDeskIcon(ZZDeskGlyph.fingerprint, size: 19)),
            SettingsTile(
                onPressed: (context) => onCopyId(_myId),
                title: Text(translate("ID")),
                value: Padding(
                  padding: EdgeInsets.symmetric(vertical: 8),
                  child: Text(_myId),
                ),
                leading: const ZZDeskIcon(ZZDeskGlyph.user, size: 19))
          ],
        ),
      ],
    );
    if (nativeTitle) {
      return MobileIosSettingsList(
          title: widget.title,
          sections: settings.sections,
          actions: widget.appBarActions);
    }
    return settings;
  }

  Future<bool> canStartOnBoot() async {
    // start on boot depends on ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS and SYSTEM_ALERT_WINDOW
    if (_hasIgnoreBattery && !_ignoreBatteryOpt) {
      return false;
    }
    if (!await AndroidPermissionManager.check(kSystemAlertWindow)) {
      return false;
    }
    return true;
  }

  defaultDisplaySection() {
    return BrandMobileSettingsSection(
      title: Text(translate("Display Settings")),
      tiles: [
        SettingsTile(
            title: Text(translate('Display Settings')),
            leading: const ZZDeskIcon(ZZDeskGlyph.display, size: 19),
            trailing: const ZZDeskIcon(ZZDeskGlyph.chevronRight, size: 18),
            onPressed: (context) {
              Navigator.push(context, MaterialPageRoute(builder: (context) {
                return _DisplayPage();
              }));
            })
      ],
    );
  }
}

void showLanguageSettings(OverlayDialogManager dialogManager) async {
  try {
    final langs = json.decode(await bind.mainGetLangs()) as List<dynamic>;
    var lang = bind.mainGetLocalOption(key: kCommConfKeyLang);
    dialogManager.show((setState, close, context) {
      setLang(v) async {
        if (lang != v) {
          setState(() {
            lang = v;
          });
          await bind.mainSetLocalOption(key: kCommConfKeyLang, value: v);
          HomePage.homeKey.currentState?.refreshPages();
          Future.delayed(Duration(milliseconds: 200), close);
        }
      }

      final isOptFixed = isOptionFixed(kCommConfKeyLang);
      return CustomAlertDialog(
        content: Column(
          children: [
                getRadio(Text(translate('Default')), defaultOptionLang, lang,
                    isOptFixed ? null : setLang),
                Divider(color: MyTheme.border),
              ] +
              langs.map((e) {
                final key = e[0] as String;
                final name = e[1] as String;
                return getRadio(Text(translate(name)), key, lang,
                    isOptFixed ? null : setLang);
              }).toList(),
        ),
      );
    }, backDismiss: true, clickMaskDismiss: true);
  } catch (e) {
    //
  }
}

void showThemeSettings(OverlayDialogManager dialogManager) async {
  var themeMode = MyTheme.getThemeModePreference();

  dialogManager.show((setState, close, context) {
    setTheme(v) {
      if (themeMode != v) {
        setState(() {
          themeMode = v;
        });
        MyTheme.changeDarkMode(themeMode);
        Future.delayed(Duration(milliseconds: 200), close);
      }
    }

    final isOptFixed = isOptionFixed(kCommConfKeyTheme);
    return CustomAlertDialog(
      content: Column(children: [
        getRadio(Text(translate('Light')), ThemeMode.light, themeMode,
            isOptFixed ? null : setTheme),
        getRadio(Text(translate('Dark')), ThemeMode.dark, themeMode,
            isOptFixed ? null : setTheme),
        getRadio(Text(translate('Follow System')), ThemeMode.system, themeMode,
            isOptFixed ? null : setTheme)
      ]),
    );
  }, backDismiss: true, clickMaskDismiss: true);
}

/// Same production version row used by native Android/iOS settings; the
/// hidden interaction is inside the original text, not a visible tile action.
SettingsTile defaultServerVersionTile({
  required String version,
  required bool enabled,
}) =>
    SettingsTile(
      title: DefaultServerVersionTapTarget(
        key: const ValueKey('default-server-version-trigger'),
        enabled: enabled,
        child: Text('${translate('Version')}: $version'),
      ),
      value: const Padding(
        padding: EdgeInsets.symmetric(vertical: 8),
        child: Text(''),
      ),
      leading: const ZZDeskIcon(ZZDeskGlyph.info, size: 19),
    );

void showAbout(OverlayDialogManager dialogManager) {
  dialogManager.show((setState, close, context) {
    return CustomAlertDialog(
      title: Text(translate('About ZZDesk')),
      content: Wrap(direction: Axis.vertical, spacing: 12, children: [
        DefaultServerVersionTapTarget(
          key: const ValueKey('default-server-version-trigger'),
          enabled: !isWeb && !bind.isDisableSettings(),
          child: Text('Version: $version'),
        ),
      ]),
      actions: [],
    );
  }, clickMaskDismiss: true, backDismiss: true);
}

class ScanButton extends StatelessWidget {
  @override
  Widget build(BuildContext context) {
    return IconButton(
      tooltip: translate('Scan QR'),
      visualDensity: VisualDensity.standard,
      constraints: const BoxConstraints(
          minWidth: AppSpacing.touchAndroid,
          minHeight: AppSpacing.touchAndroid),
      icon: const ZZDeskIcon(ZZDeskGlyph.scan, size: 22),
      onPressed: () {
        Navigator.push(
          context,
          MaterialPageRoute(
            builder: (BuildContext context) => ScanPage(),
          ),
        );
      },
    );
  }
}

/// The two ordinary settings subpages share their existing AppBar styling.
AppBar brandMobileSettingsAppBar(BuildContext context, String title,
    {Widget? leading, List<Widget>? actions}) {
  final theme = Theme.of(context);
  final media = MediaQuery.of(context);
  final titleStyle = theme.textTheme.titleLarge!;
  final scale = media.textScaler;
  var toolbarHeight = kToolbarHeight;
  final scaled =
      scale.scale(titleStyle.fontSize ?? 20) > (titleStyle.fontSize ?? 20);
  if (scaled) {
    // Flutter's title box is measured without a height limit and clipped by
    // the toolbar. Reserve enough vertical space for the wrapped title,
    // accounting for the normal back button, actions, and horizontal gaps.
    final painter = TextPainter(
      text: TextSpan(text: title, style: titleStyle),
      textDirection: Directionality.of(context),
      textScaler: scale,
    )..layout(
        maxWidth: (media.size.width -
                media.padding.horizontal -
                56 -
                ((actions?.length ?? 0) * 48) -
                32)
            .clamp(64.0, double.infinity)
            .toDouble());
    toolbarHeight =
        (painter.height + 16).clamp(kToolbarHeight, double.infinity).toDouble();
    painter.dispose();
  }
  return AppBar(
    backgroundColor: mobileBrandSurface(context),
    foregroundColor: theme.colorScheme.onSurface,
    elevation: 0,
    titleTextStyle: titleStyle,
    toolbarHeight: toolbarHeight,
    bottom: PreferredSize(
      preferredSize: const Size.fromHeight(1),
      child: Divider(
        height: 1,
        thickness: 1,
        color: mobileBrandLine(context),
      ),
    ),
    leading: leading,
    title: Text(title,
        softWrap: scaled ? true : null,
        maxLines: scaled ? 100 : null,
        overflow: scaled ? TextOverflow.visible : null),
    centerTitle: theme.platform == TargetPlatform.iOS,
    actions: actions,
  );
}

class _DisplayPage extends StatefulWidget {
  const _DisplayPage();

  @override
  State<_DisplayPage> createState() => __DisplayPageState();
}

class __DisplayPageState extends State<_DisplayPage> {
  @override
  Widget build(BuildContext context) {
    final Map codecsJson = jsonDecode(bind.mainSupportedHwdecodings());
    final h264 = codecsJson['h264'] ?? false;
    final h265 = codecsJson['h265'] ?? false;
    var codecList = [
      _RadioEntry('Auto', 'auto'),
      _RadioEntry('VP8', 'vp8'),
      _RadioEntry('VP9', 'vp9'),
      _RadioEntry('AV1', 'av1'),
      if (h264) _RadioEntry('H264', 'h264'),
      if (h265) _RadioEntry('H265', 'h265')
    ];
    RxBool showCustomImageQuality = false.obs;
    return Scaffold(
      appBar: brandMobileSettingsAppBar(
        context,
        translate('Display Settings'),
        leading: IconButton(
            onPressed: () => Navigator.pop(context),
            icon: const ZZDeskIcon(ZZDeskGlyph.chevronLeft, size: 20)),
      ),
      body: SettingsList(
          contentPadding: const EdgeInsets.fromLTRB(
              AppSpacing.lg, AppSpacing.md, AppSpacing.lg, AppSpacing.xl),
          lightTheme: const SettingsThemeData(
              settingsListBackground: AppColors.lightWorkspace),
          darkTheme: SettingsThemeData(
              settingsListBackground: AppColors.darkWorkspace),
          sections: [
            BrandMobileSettingsSection(
              tiles: [
                _getPopupDialogRadioEntry(
                  title: 'Default View Style',
                  list: [
                    _RadioEntry('Scale original', kRemoteViewStyleOriginal),
                    _RadioEntry('Scale adaptive', kRemoteViewStyleAdaptive)
                  ],
                  getter: () =>
                      bind.mainGetUserDefaultOption(key: kOptionViewStyle),
                  asyncSetter: isOptionFixed(kOptionViewStyle)
                      ? null
                      : (value) async {
                          await bind.mainSetUserDefaultOption(
                              key: kOptionViewStyle, value: value);
                        },
                ),
                _getPopupDialogRadioEntry(
                  title: 'Default Image Quality',
                  list: [
                    _RadioEntry('Good image quality', kRemoteImageQualityBest),
                    _RadioEntry('Balanced', kRemoteImageQualityBalanced),
                    _RadioEntry(
                        'Optimize reaction time', kRemoteImageQualityLow),
                    _RadioEntry('Custom', kRemoteImageQualityCustom),
                  ],
                  getter: () {
                    final v =
                        bind.mainGetUserDefaultOption(key: kOptionImageQuality);
                    showCustomImageQuality.value =
                        v == kRemoteImageQualityCustom;
                    return v;
                  },
                  asyncSetter: isOptionFixed(kOptionImageQuality)
                      ? null
                      : (value) async {
                          await bind.mainSetUserDefaultOption(
                              key: kOptionImageQuality, value: value);
                          showCustomImageQuality.value =
                              value == kRemoteImageQualityCustom;
                        },
                  tail: customImageQualitySetting(),
                  showTail: showCustomImageQuality,
                  notCloseValue: kRemoteImageQualityCustom,
                ),
                _getPopupDialogRadioEntry(
                  title: 'Default Codec',
                  list: codecList,
                  getter: () => bind.mainGetUserDefaultOption(
                      key: kOptionCodecPreference),
                  asyncSetter: isOptionFixed(kOptionCodecPreference)
                      ? null
                      : (value) async {
                          await bind.mainSetUserDefaultOption(
                              key: kOptionCodecPreference, value: value);
                        },
                ),
              ],
            ),
            BrandMobileSettingsSection(
              title: Text(translate('Other Default Options')),
              tiles: otherDefaultSettings()
                  .map((e) => otherRow(e.$1, e.$2))
                  .toList(),
            ),
          ]),
    );
  }

  SettingsTile otherRow(String label, String key) {
    final value = getOtherDefaultSettingOption(key) == 'Y';
    final isOptFixed = isOtherDefaultSettingReadOnly(key);
    return SettingsTile.switchTile(
      initialValue: value,
      title: Text(translate(label)),
      onToggle: isOptFixed
          ? null
          : (b) async {
              await setOtherDefaultSettingOption(
                key,
                b ? 'Y' : defaultOptionNo,
              );
              setState(() {});
            },
    );
  }
}

class _ManageTrustedDevices extends StatefulWidget {
  const _ManageTrustedDevices();

  @override
  State<_ManageTrustedDevices> createState() => __ManageTrustedDevicesState();
}

class __ManageTrustedDevicesState extends State<_ManageTrustedDevices> {
  RxList<TrustedDevice> trustedDevices = RxList.empty(growable: true);
  RxList<Uint8List> selectedDevices = RxList.empty();

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: brandMobileSettingsAppBar(
        context,
        translate('Manage trusted devices'),
        actions: [
          Obx(() => IconButton(
              icon: const ZZDeskIcon(ZZDeskGlyph.trash, size: 22),
              onPressed: selectedDevices.isEmpty
                  ? null
                  : () {
                      confrimDeleteTrustedDevicesDialog(
                          trustedDevices, selectedDevices);
                    }))
        ],
      ),
      body: FutureBuilder(
          future: TrustedDevice.get(),
          builder: (context, snapshot) {
            if (snapshot.connectionState == ConnectionState.waiting) {
              return Center(child: CircularProgressIndicator());
            }
            if (snapshot.hasError) {
              return Center(child: Text('Error: ${snapshot.error}'));
            }
            final devices = snapshot.data as List<TrustedDevice>;
            trustedDevices = devices.obs;
            return BrandTrustedDevicesList(
                devices: trustedDevices, selectedDevices: selectedDevices);
          }),
    );
  }
}

class _RadioEntry {
  final String label;
  final String value;
  _RadioEntry(this.label, this.value);
}

typedef _RadioEntryGetter = String Function();
typedef _RadioEntrySetter = Future<void> Function(String);

SettingsTile _getPopupDialogRadioEntry({
  required String title,
  required List<_RadioEntry> list,
  required _RadioEntryGetter getter,
  required _RadioEntrySetter? asyncSetter,
  Widget? tail,
  RxBool? showTail,
  String? notCloseValue,
}) {
  RxString groupValue = ''.obs;
  RxString valueText = ''.obs;

  init() {
    groupValue.value = getter();
    final e = list.firstWhereOrNull((e) => e.value == groupValue.value);
    if (e != null) {
      valueText.value = e.label;
    }
  }

  init();

  void showDialog() async {
    gFFI.dialogManager.show((setState, close, context) {
      final onChanged = asyncSetter == null
          ? null
          : (String? value) async {
              if (value == null) return;
              await asyncSetter(value);
              init();
              if (value != notCloseValue) {
                close();
              }
            };

      return CustomAlertDialog(
          title: Text(translate(title)),
          content: Obx(
            () => Column(children: [
              ...list
                  .map((e) => getRadio(Text(translate(e.label)), e.value,
                      groupValue.value, onChanged))
                  .toList(),
              Offstage(
                offstage: !(tail != null &&
                    showTail != null &&
                    showTail.value == true),
                child: tail,
              ),
            ]),
          ));
    }, backDismiss: true, clickMaskDismiss: true);
  }

  return SettingsTile(
    title: Text(translate(title)),
    onPressed: asyncSetter == null ? null : (context) => showDialog(),
    value: Padding(
      padding: EdgeInsets.symmetric(vertical: 8),
      child: Obx(() => Text(translate(valueText.value))),
    ),
  );
}

/// Native top-level iOS settings keep the real sections in one scrolling
/// surface, so the navigation title collapses without nested scroll physics.
class MobileIosSettingsList extends StatelessWidget {
  const MobileIosSettingsList(
      {super.key,
      required this.title,
      required this.sections,
      this.actions = const []});
  final String title;
  final List<AbstractSettingsSection> sections;
  final List<Widget> actions;
  @override
  Widget build(BuildContext context) => CustomScrollView(slivers: [
        MobileIosLargeTitle(title: title, actions: actions),
        SliverPadding(
          padding: const EdgeInsets.fromLTRB(AppSpacing.iosGroupInset,
              AppSpacing.lg, AppSpacing.iosGroupInset, AppSpacing.xl),
          sliver: SliverList(delegate: SliverChildListDelegate(sections)),
        )
      ]);
}

/// Presentation-only surface for the existing SettingsTile model. It keeps
/// native switch behavior, existing callbacks, visibility and policy gates;
/// only spacing, typography and grouping differ from the package renderer.
class BrandMobileSettingsSection extends AbstractSettingsSection {
  const BrandMobileSettingsSection(
      {super.key, this.title, required this.tiles});
  final Widget? title;
  final List<AbstractSettingsTile> tiles;

  @override
  Widget build(BuildContext context) {
    if (tiles.isEmpty) return const SizedBox.shrink();
    final theme = Theme.of(context);
    final ios = theme.platform == TargetPlatform.iOS ||
        theme.platform == TargetPlatform.android;
    return Padding(
      padding: EdgeInsets.only(
          bottom: ios ? AppSpacing.iosSectionGap : AppSpacing.xl),
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        if (title != null)
          Padding(
            padding: const EdgeInsets.fromLTRB(
                AppSpacing.sm, 0, AppSpacing.sm, AppSpacing.sm),
            child: DefaultTextStyle(
              style: theme.textTheme.titleSmall!.copyWith(
                color: AppColors.secondaryText(context),
                fontWeight: AppTypography.medium,
                fontSize: ios ? 13 : null,
              ),
              child: title!,
            ),
          ),
        Material(
          color: AppColors.surface(context),
          shape: RoundedRectangleBorder(
            borderRadius: BorderRadius.circular(
                ios ? AppRadius.iosInsetGroup : AppRadius.panel),
            side: ios
                ? BorderSide.none
                : BorderSide(color: AppColors.separator(context)),
          ),
          clipBehavior: Clip.antiAlias,
          child: Column(children: [
            for (var i = 0; i < tiles.length; i++) ...[
              if (i > 0)
                Divider(
                    height: 1,
                    thickness: ios ? .5 : 1,
                    indent: ios &&
                            tiles[i] is SettingsTile &&
                            (tiles[i] as SettingsTile).leading != null
                        ? 45
                        : AppSpacing.lg,
                    endIndent: ios ? 0 : AppSpacing.lg,
                    color: AppColors.separator(context)),
              if (tiles[i] is SettingsTile)
                _BrandMobileSettingsRow(
                    key: tiles[i].key, tile: tiles[i] as SettingsTile)
              else
                tiles[i],
            ],
          ]),
        ),
      ]),
    );
  }
}

class _BrandMobileSettingsRow extends StatelessWidget {
  const _BrandMobileSettingsRow({super.key, required this.tile});
  final SettingsTile tile;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final colors = theme.colorScheme;
    final switchTheme = SwitchTheme.of(context);
    final isSwitch = tile.tileType == SettingsTileType.switchTile;
    final ios = theme.platform == TargetPlatform.iOS;
    final toggle = tile.enabled ? tile.onToggle : null;
    final press = tile.enabled ? tile.onPressed : null;
    VoidCallback? onTap;
    // Match the old package: Android switch rows can toggle; on iOS the
    // switch itself controls the value (unless a row handler was supplied).
    if (isSwitch && !ios) {
      if (toggle != null) {
        onTap = () => toggle(!(tile.initialValue ?? false));
      }
    } else if (press != null) {
      onTap = () => press(context);
    }
    final active = tile.enabled && (!isSwitch || toggle != null);
    final textColor = active ? colors.onSurface : theme.disabledColor;
    final mutedColor =
        active ? AppColors.secondaryText(context) : theme.disabledColor;

    final value = tile.value;
    final description = tile.description;
    final stackValue =
        value != null && MediaQuery.textScalerOf(context).scale(15) > 15 * 1.25;
    return IgnorePointer(
      ignoring: !tile.enabled,
      child: InkWell(
        onTap: onTap,
        child: ConstrainedBox(
          constraints: const BoxConstraints(minHeight: 52),
          child: Padding(
            padding: const EdgeInsets.symmetric(
                horizontal: AppSpacing.lg, vertical: AppSpacing.sm),
            child:
                Row(crossAxisAlignment: CrossAxisAlignment.center, children: [
              if (tile.leading != null) ...[
                IconTheme.merge(
                  data: IconThemeData(
                      color: active
                          ? AppColors.navigationInk(context)
                          : mutedColor,
                      size: AppIcons.regular),
                  child: tile.leading!,
                ),
                const SizedBox(width: 10),
              ],
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    DefaultTextStyle(
                      style: theme.textTheme.bodyMedium!.copyWith(
                        color: textColor,
                        fontSize: AppTypography.iosBody,
                        height: AppTypography.lineHeight,
                        fontWeight: AppTypography.regular,
                      ),
                      child: tile.title,
                    ),
                    if (stackValue) ...[
                      const SizedBox(height: 4),
                      DefaultTextStyle(
                        style: theme.textTheme.bodySmall!
                            .copyWith(color: mutedColor, height: 1.3),
                        child: value!,
                      ),
                    ],
                    if (description != null) ...[
                      const SizedBox(height: 4),
                      DefaultTextStyle(
                        style: theme.textTheme.bodySmall!.copyWith(
                          color: mutedColor,
                          height: 1.30,
                        ),
                        child: description,
                      ),
                    ],
                  ],
                ),
              ),
              if (value != null && !stackValue) ...[
                const SizedBox(width: 8),
                ConstrainedBox(
                  constraints: BoxConstraints(
                    maxWidth: (MediaQuery.sizeOf(context).width * .36)
                        .clamp(72.0, 180.0)
                        .toDouble(),
                  ),
                  child: DefaultTextStyle(
                    style:
                        theme.textTheme.bodySmall!.copyWith(color: mutedColor),
                    textAlign: TextAlign.end,
                    child: value,
                  ),
                ),
              ],
              if (tile.trailing != null) ...[
                const SizedBox(width: 8),
                IconTheme.merge(
                  data: IconThemeData(color: mutedColor, size: 18),
                  child: tile.trailing!,
                ),
              ] else if (isSwitch) ...[
                const SizedBox(width: 6),
                Switch.adaptive(
                  value: tile.initialValue ?? false,
                  onChanged: toggle,
                  // Adaptive iOS/macOS switches otherwise drop the Material
                  // SwitchTheme. Forward the common brand state properties,
                  // while honoring any future explicit per-tile color.
                  activeColor: tile.activeSwitchColor,
                  thumbColor: tile.activeSwitchColor != null && !ios
                      ? null
                      : switchTheme.thumbColor,
                  trackColor: tile.activeSwitchColor != null && ios
                      ? null
                      : switchTheme.trackColor,
                  trackOutlineColor: switchTheme.trackOutlineColor,
                  trackOutlineWidth: switchTheme.trackOutlineWidth,
                  overlayColor: switchTheme.overlayColor,
                  thumbIcon: switchTheme.thumbIcon,
                  splashRadius: switchTheme.splashRadius,
                  materialTapTargetSize: MaterialTapTargetSize.padded,
                ),
              ] else if (press != null) ...[
                const SizedBox(width: 8),
                ZZDeskIcon(ZZDeskGlyph.chevronRight,
                    size: 17, color: mutedColor),
              ],
            ]),
          ),
        ),
      ),
    );
  }
}

/// Mobile version of the existing trusted-devices table. It presents the same
/// fields and selection semantics without scaling a desktop table to tiny text.
class BrandTrustedDevicesList extends StatelessWidget {
  const BrandTrustedDevicesList({
    super.key,
    required this.devices,
    required this.selectedDevices,
  });
  final RxList<TrustedDevice> devices;
  final RxList<Uint8List> selectedDevices;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final colors = theme.colorScheme;
    final line = AppColors.separator(context);
    final largeText = MediaQuery.textScalerOf(context).scale(15) > 15 * 1.25;
    final buttonTarget = theme.platform == TargetPlatform.android
        ? AppSpacing.touchAndroid
        : AppSpacing.touchIOS;
    return Obx(() {
      final all =
          devices.isNotEmpty && selectedDevices.length == devices.length;
      return ListView(
        padding: const EdgeInsets.all(16),
        children: [
          Material(
            color: AppColors.surface(context),
            shape: RoundedRectangleBorder(
              borderRadius: BorderRadius.circular(AppRadius.panel),
              side: BorderSide(color: line),
            ),
            clipBehavior: Clip.antiAlias,
            child: Column(children: [
              Row(children: [
                Checkbox(
                  value: all,
                  onChanged: devices.isEmpty
                      ? null
                      : (value) {
                          if (value == true) {
                            selectedDevices.clear();
                            selectedDevices.addAll(
                                devices.map((device) => device.recordId));
                          } else {
                            selectedDevices.clear();
                          }
                        },
                ),
                if (largeText)
                  Expanded(
                    child: Padding(
                      padding: const EdgeInsets.fromLTRB(0, 6, 12, 6),
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: [
                          Text(translate('Select All'),
                              style: theme.textTheme.bodyMedium),
                          const SizedBox(height: 4),
                          Text(translate('Days remaining'),
                              textAlign: TextAlign.end,
                              style: theme.textTheme.bodySmall
                                  ?.copyWith(color: colors.onSurfaceVariant)),
                        ],
                      ),
                    ),
                  )
                else ...[
                  Expanded(
                      child: Text(translate('Select All'),
                          style: theme.textTheme.bodyMedium)),
                  Padding(
                    padding: const EdgeInsets.only(right: 12),
                    child: Text(translate('Days remaining'),
                        style: theme.textTheme.bodySmall
                            ?.copyWith(color: colors.onSurfaceVariant)),
                  ),
                ],
              ]),
              for (final device in devices) ...[
                Divider(height: 1, thickness: 1, color: line),
                Padding(
                  padding: const EdgeInsets.fromLTRB(0, 10, 8, 10),
                  child: Row(
                      crossAxisAlignment: CrossAxisAlignment.center,
                      children: [
                        Checkbox(
                          value: selectedDevices.contains(device.recordId),
                          onChanged: (value) {
                            if (value == null) return;
                            if (value) {
                              selectedDevices.remove(device.recordId);
                              selectedDevices.add(device.recordId);
                            } else {
                              selectedDevices.remove(device.recordId);
                            }
                          },
                        ),
                        Expanded(
                            child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Text(device.platform,
                                style: theme.textTheme.bodyMedium),
                            const SizedBox(height: 3),
                            Text('${translate('ID')}: ${device.id}',
                                style: theme.textTheme.bodySmall
                                    ?.copyWith(color: colors.onSurfaceVariant)),
                            Text(device.name,
                                style: theme.textTheme.bodySmall
                                    ?.copyWith(color: colors.onSurfaceVariant)),
                          ],
                        )),
                        const SizedBox(width: 8),
                        ConstrainedBox(
                          constraints: const BoxConstraints(maxWidth: 100),
                          child: Text(device.daysRemaining(),
                              textAlign: TextAlign.end,
                              style: theme.textTheme.bodySmall),
                        ),
                        if (device.expiresAt != 0)
                          IconButton(
                            tooltip: translate('Renew trust'),
                            onPressed: () => renewTrustedDevice(
                                device, devices, selectedDevices),
                            constraints: BoxConstraints(
                                minWidth: buttonTarget,
                                minHeight: buttonTarget),
                            icon:
                                const ZZDeskIcon(ZZDeskGlyph.refresh, size: 18),
                          ),
                      ]),
                ),
              ],
            ]),
          ),
        ],
      );
    });
  }
}
