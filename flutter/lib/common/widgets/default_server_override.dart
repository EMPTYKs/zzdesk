import 'dart:async';

import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:zzdesk/common.dart';
import 'package:zzdesk/common/widgets/app_design.dart';
import 'package:zzdesk/models/platform_model.dart';

const defaultServerOverrideOption = 'zzdesk-default-server-override';
const defaultServerBuiltinOption = 'zzdesk-default-server-builtin';
const _addressError = 'Enter a domain or IP address (no port or URL).';
const _saveError = 'Could not save the default server. Please try again.';
const _versionMismatchError =
    'The app and service versions do not match. Close and reopen or reinstall the app, then try again.';
const _serviceUnavailable = '!zzdesk-default-service-unavailable';
const _serviceReadError =
    'Could not read the default server from the service. Close and reopen the app, then try again.';

// The old native DLL may not know the new default-server keys. Only
// fall back for them when its existing Settings translation identifies the
// app's selected Chinese language; never infer from the OS/device locale.
const _defaultServerCn = <String, String>{
  'Default server': '默认服务器',
  'Current default server': '当前默认服务器',
  'Built-in server': '内置服务器',
  'Explicit server settings take precedence.': '已配置的自建服务器优先。',
  _addressError: '请输入域名或 IP 地址（不含端口或 URL）。',
  _saveError: '默认服务器保存失败，请重试。',
  _versionMismatchError: '应用与服务版本不一致，请关闭后重新打开或重新安装，再重试。',
  _serviceReadError: '无法从服务读取默认服务器配置，请关闭后重新打开应用，再重试。',
};
const _defaultServerTw = <String, String>{
  'Default server': '預設伺服器',
  'Current default server': '目前的預設伺服器',
  'Built-in server': '內建伺服器',
  'Explicit server settings take precedence.': '自訂伺服器設定優先。',
  _addressError: '請輸入網域或 IP 位址（不含連接埠或 URL）。',
  _saveError: '無法儲存預設伺服器設定，請重試。',
  _versionMismatchError: '應用程式與服務版本不一致，請關閉後重新開啟或重新安裝，再重試。',
  _serviceReadError: '無法從服務讀取預設伺服器設定，請關閉後重新開啟應用程式，再重試。',
};

String _defaultServerTranslate(String key) {
  final translated = translate(key);
  if (translated != key || !_defaultServerCn.containsKey(key))
    return translated;
  final settingsLabel = translate('Settings');
  if (settingsLabel == '设置') return _defaultServerCn[key]!;
  if (settingsLabel == '設定') return _defaultServerTw[key]!;
  return translated;
}

/// A deliberately hidden version-number affordance. Listen to a complete
/// primary-pointer click without consuming the original text-selection gesture
/// or adding a chevron, tooltip, focus stop or visible button.
class DefaultServerVersionTapTarget extends StatefulWidget {
  const DefaultServerVersionTapTarget({
    super.key,
    required this.child,
    required this.enabled,
  });

  final Widget child;
  final bool enabled;

  @override
  State<DefaultServerVersionTapTarget> createState() =>
      _DefaultServerVersionTapTargetState();
}

class _DefaultServerVersionTapTargetState
    extends State<DefaultServerVersionTapTarget> {
  int _taps = 0;
  int? _pointer;
  Offset? _origin;
  bool _open = false;
  Timer? _tapExpiry;

  @override
  void didUpdateWidget(DefaultServerVersionTapTarget oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (!widget.enabled) {
      _resetTaps();
      _pointer = null;
      _origin = null;
    }
  }

  void _resetTaps() {
    _tapExpiry?.cancel();
    _tapExpiry = null;
    _taps = 0;
  }

  @override
  void dispose() {
    _resetTaps();
    super.dispose();
  }

  void _down(PointerDownEvent event) {
    if (!widget.enabled || _open || event.buttons != kPrimaryButton) return;
    if (_pointer != null) {
      // Do not count a multi-finger gesture as a series of clicks.
      _pointer = null;
      _origin = null;
      return;
    }
    _pointer = event.pointer;
    _origin = event.position;
  }

  void _move(PointerMoveEvent event) {
    if (event.pointer == _pointer &&
        (event.position - _origin!).distance > kTouchSlop) {
      _pointer = null;
      _origin = null;
    }
  }

  void _cancel(PointerEvent event) {
    if (event.pointer == _pointer) {
      _pointer = null;
      _origin = null;
    }
  }

  void _up(PointerUpEvent event) {
    if (_pointer != event.pointer || _origin == null) return;
    final isTap = (event.position - _origin!).distance <= kTouchSlop;
    _pointer = null;
    _origin = null;
    if (!isTap || !widget.enabled || _open) return;
    _taps++;
    _tapExpiry?.cancel();
    if (_taps == 20) {
      _show();
    } else {
      // Desktop can retain the About page while another tab is open. A
      // generous gap resets an abandoned sequence without changing 20 taps.
      _tapExpiry = Timer(const Duration(seconds: 8), _resetTaps);
    }
  }

  Future<void> _show() async {
    _resetTaps();
    _open = true;
    try {
      await showDialog<void>(
        context: context,
        barrierDismissible: false,
        builder: (_) => const DefaultServerOverrideDialog(),
      );
    } finally {
      // Saving, explicit cancelling and route disposal start a fresh
      // sequence. Additional taps, system Back and Escape cannot dismiss.
      _resetTaps();
      _open = false;
    }
  }

  @override
  Widget build(BuildContext context) {
    if (!widget.enabled) return widget.child;
    return Listener(
      behavior: HitTestBehavior.opaque,
      onPointerDown: _down,
      onPointerMove: _move,
      onPointerCancel: _cancel,
      onPointerUp: _up,
      child: widget.child,
    );
  }
}

/// Edits only the dedicated default-override option. Explicit/custom servers
/// and their keys, connection settings and credentials are not read or changed.
class DefaultServerOverrideDialog extends StatefulWidget {
  const DefaultServerOverrideDialog({super.key});

  @override
  State<DefaultServerOverrideDialog> createState() =>
      _DefaultServerOverrideDialogState();
}

class _DefaultServerOverrideDialogState
    extends State<DefaultServerOverrideDialog> {
  final _controller = TextEditingController();
  String _builtin = '';
  String _override = '';
  bool _loading = true;
  bool _loadFailed = false;
  bool _versionMismatch = false;
  bool _serviceReadFailed = false;
  bool _saving = false;
  String? _error;

  String get _current => _override.isEmpty ? _builtin : _override;

  @override
  void initState() {
    super.initState();
    _load();
  }

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  Future<void> _load() async {
    if (!_loading) {
      setState(() {
        _loading = true;
        _loadFailed = false;
        _versionMismatch = false;
        _serviceReadFailed = false;
      });
    }
    try {
      final values = await Future.wait([
        bind.mainGetOption(key: defaultServerBuiltinOption),
        bind.mainGetOption(key: defaultServerOverrideOption),
      ]);
      if (!mounted) return;
      if (values.first.trim().isEmpty) {
        setState(() {
          _versionMismatch = true;
          _loadFailed = true;
          _loading = false;
        });
        return;
      }
      if (values[1] == _serviceUnavailable) {
        setState(() {
          _serviceReadFailed = true;
          _loadFailed = true;
          _loading = false;
        });
        return;
      }
      setState(() {
        _builtin = values[0];
        _override = values[1];
        _controller.text = _current;
        _loading = false;
      });
    } catch (_) {
      if (mounted) {
        setState(() {
          _loadFailed = true;
          _loading = false;
        });
      }
    }
  }

  void _cancel() {
    if (!_saving && mounted) Navigator.of(context).pop();
  }

  void _restoreDraft() {
    setState(() {
      _controller.text = _builtin;
      _error = null;
    });
  }

  Future<void> _save() async {
    if (_saving || _loading || _loadFailed) return;
    final input = _controller.text.trim();
    // Reject obvious non-host input locally. The authoritative native
    // validator still checks DNS labels, numeric hosts and IPv6 syntax.
    final obviousInvalid = input.isEmpty ||
        input.length > 255 ||
        input.codeUnits.any((value) => value > 127) ||
        RegExp(r'[\s/\\?#@%]').hasMatch(input) ||
        (input.contains(':') && input.indexOf(':') == input.lastIndexOf(':')) ||
        ((input.contains('[') || input.contains(']')) &&
            !(input.startsWith('[') && input.endsWith(']')));
    if (obviousInvalid) {
      setState(() => _error = _defaultServerTranslate(_addressError));
      return;
    }
    // The native option is authoritative for validation and canonicalization.
    // Clearing is explicit: a draft equal to the built-in uses empty override.
    final value = input == _builtin ? '' : input;
    if (value == _override) {
      _cancel();
      return;
    }
    setState(() {
      _saving = true;
      _error = null;
    });
    try {
      await bind.mainSetOption(key: defaultServerOverrideOption, value: value);
      // Native ACK means the canonical default is persisted. Do not require
      // an exact raw input match (domains/IPv6 may be normalized natively).
      if (mounted) Navigator.of(context).pop();
    } catch (error) {
      if (mounted) {
        // Only a known validation message is classified as an address
        // error. Never expose raw service/storage/IPC errors in the UI.
        final message = error.toString().contains(_addressError)
            ? _addressError
            : _saveError;
        setState(() {
          _saving = false;
          _error = _defaultServerTranslate(message);
        });
      }
    }
  }

  Widget _summary(BuildContext context, String label, String value) => Padding(
        padding: const EdgeInsets.only(bottom: AppSpacing.md),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(_defaultServerTranslate(label),
                style: TextStyle(
                  color: AppColors.secondaryText(context),
                  fontSize: AppTypography.caption,
                )),
            const SizedBox(height: AppSpacing.xs),
            SelectableText(value),
          ],
        ),
      );

  @override
  Widget build(BuildContext context) {
    return PopScope(
      // Only the explicit Cancel button or a successful save may pop.
      // Rapid taps outside the newly opened dialog, hardware Back and
      // keyboard Escape must not close it.
      canPop: false,
      child: CustomAlertDialog(
        title: Text(_defaultServerTranslate('Default server')),
        contentBoxConstraints: const BoxConstraints(maxWidth: 460),
        content: SizedBox(
          width: 460,
          child: _loading
              ? AppLoading(message: translate('Loading...'))
              : _loadFailed
                  ? Column(mainAxisSize: MainAxisSize.min, children: [
                      Text(_defaultServerTranslate(_versionMismatch
                          ? _versionMismatchError
                          : _serviceReadFailed
                              ? _serviceReadError
                              : 'Failed')),
                      TextButton(
                        onPressed: _load,
                        child: Text(translate('Retry')),
                      ),
                    ])
                  : Column(
                      mainAxisSize: MainAxisSize.min,
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        _summary(context, 'Current default server', _current),
                        _summary(context, 'Built-in server', _builtin),
                        Padding(
                          padding: const EdgeInsets.only(bottom: AppSpacing.lg),
                          child: Text(
                            _defaultServerTranslate(
                                'Explicit server settings take precedence.'),
                            style: TextStyle(
                              color: AppColors.secondaryText(context),
                              fontSize: AppTypography.body,
                            ),
                          ),
                        ),
                        TextField(
                          key: const ValueKey('default-server-input'),
                          controller: _controller,
                          enabled: !_saving,
                          autocorrect: false,
                          enableSuggestions: false,
                          keyboardType: TextInputType.visiblePassword,
                          textCapitalization: TextCapitalization.none,
                          smartDashesType: SmartDashesType.disabled,
                          smartQuotesType: SmartQuotesType.disabled,
                          enableIMEPersonalizedLearning: false,
                          spellCheckConfiguration:
                              const SpellCheckConfiguration.disabled(),
                          decoration: InputDecoration(
                            labelText:
                                _defaultServerTranslate('Default server'),
                            errorText: _error,
                            errorMaxLines: 4,
                          ),
                          onChanged: (_) {
                            if (_error != null) setState(() => _error = null);
                          },
                        ).workaroundFreezeLinuxMint(),
                        const SizedBox(height: AppSpacing.sm),
                        Text(
                          _defaultServerTranslate(_addressError),
                          style: TextStyle(
                            color: AppColors.secondaryText(context),
                            fontSize: AppTypography.caption,
                          ),
                        ),
                        const SizedBox(height: AppSpacing.sm),
                        Align(
                          alignment: AlignmentDirectional.centerStart,
                          child: TextButton(
                            key: const ValueKey('default-server-restore'),
                            onPressed: _saving ? null : _restoreDraft,
                            child: Text(translate('Reset to defaults')),
                          ),
                        ),
                        if (_saving)
                          AppLoading(message: translate('Loading...')),
                      ],
                    ),
        ),
        actions: [
          AppButton(
            key: const ValueKey('default-server-cancel'),
            label: Text(translate('Cancel')),
            outlined: true,
            onPressed: _saving ? null : _cancel,
          ),
          AppButton(
            key: const ValueKey('default-server-save'),
            label: Text(translate('Save')),
            onPressed: _loading || _loadFailed || _saving ? null : _save,
          ),
        ],
        // CustomAlertDialog consumes Escape even when no onCancel is set.
        onSubmit: _loading || _loadFailed || _saving ? null : _save,
      ),
    );
  }
}
