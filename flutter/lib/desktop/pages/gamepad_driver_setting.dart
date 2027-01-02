import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

/// Local Windows settings only. No network request, session RPC, automatic
/// installation, or modification of the existing remote gamepad permission.
class GamepadDriverSetting extends StatefulWidget {
  final bool enabled;
  final String Function(String) text;
  final MethodChannel channel;

  const GamepadDriverSetting({
    super.key,
    required this.enabled,
    required this.text,
    this.channel = const MethodChannel('org.zzdesk.zzdesk/host'),
  });

  @override
  State<GamepadDriverSetting> createState() => _GamepadDriverSettingState();
}

class _GamepadDriverSettingState extends State<GamepadDriverSetting>
    with WidgetsBindingObserver {
  String _status = 'checking';
  bool _busy = false;
  bool _confirming = false;
  Timer? _poll;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _refresh();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.resumed && mounted) {
      _refresh();
    }
  }

  @override
  void didUpdateWidget(covariant GamepadDriverSetting oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.enabled != widget.enabled) {
      _refresh();
    }
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _poll?.cancel();
    super.dispose();
  }

  Future<void> _invoke(String method) async {
    if (_busy) return;
    setState(() => _busy = true);
    _poll?.cancel();
    String status;
    try {
      status = await widget.channel.invokeMethod<String>(method) ?? 'unknown';
    } catch (_) {
      status = 'unknown';
    }
    if (!mounted) return;
    setState(() {
      _status = status;
      _busy = false;
    });
    if (status == 'installing') {
      _poll = Timer(const Duration(seconds: 2), _refresh);
    }
  }

  Future<void> _refresh() => _invoke('gamepadDriverStatus');

  Future<void> _install() async {
    if (!widget.enabled || _busy || _confirming) return;
    setState(() => _confirming = true);
    final accepted = await showDialog<bool>(
      context: context,
      barrierDismissible: false,
      builder: (context) => AlertDialog(
        title: Text(widget.text('Install gamepad driver')),
        content: Text(widget.text('Gamepad driver install confirmation')),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(context).pop(false),
            child: Text(widget.text('Cancel')),
          ),
          FilledButton(
            onPressed: () => Navigator.of(context).pop(true),
            child: Text(widget.text('Install')),
          ),
        ],
      ),
    );
    if (!mounted) return;
    setState(() => _confirming = false);
    if (widget.enabled && accepted == true) {
      await _invoke('installGamepadDriver');
    }
  }

  String get _label {
    switch (_status) {
      case 'checking':
        return 'Gamepad driver checking';
      case 'ready':
        return 'Gamepad driver running';
      case 'missing':
        return 'Gamepad driver missing';
      case 'installed':
      case 'restart_required':
        return 'Gamepad driver restart required';
      case 'installing':
        return 'Gamepad driver installing';
      case 'cancelled':
        return 'Gamepad driver installation cancelled';
      case 'failed':
        return 'Gamepad driver installation failed';
      case 'invalid_package':
        return 'Gamepad driver signature invalid';
      case 'package_missing':
        return 'Gamepad driver package missing';
      default:
        return 'Gamepad driver status unavailable';
    }
  }

  bool get _canInstall => ['missing', 'cancelled', 'failed'].contains(_status);

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.only(left: 34, right: 15, bottom: 8),
      child: Align(
        alignment: Alignment.centerLeft,
        child: Wrap(
          spacing: 8,
          runSpacing: 4,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            Text(widget.text(_label),
                style: Theme.of(context).textTheme.bodySmall),
            if (_canInstall)
              OutlinedButton(
                onPressed:
                    widget.enabled && !_busy && !_confirming ? _install : null,
                child: Text(widget.text('Install gamepad driver')),
              ),
            if (_busy || _status == 'installing')
              const SizedBox(
                width: 14,
                height: 14,
                child: CircularProgressIndicator(strokeWidth: 2),
              ),
          ],
        ),
      ),
    );
  }
}
