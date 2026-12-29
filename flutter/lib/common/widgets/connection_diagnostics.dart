import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:zzdesk/common.dart';
import 'package:zzdesk/common/widgets/app_design.dart';
import 'package:zzdesk/common/widgets/connection_diagnostics_assistant.dart';
import 'package:zzdesk/models/connection_diagnostics.dart';
import 'package:zzdesk/consts.dart';
import 'package:zzdesk/models/platform_model.dart';

const _diagnosticsTag = 'connection-diagnostics';

/// Open from the existing shared remote-control actions menu. Uses the
/// session's dialog manager so closing/reconnecting the session removes it.
Future<void> showConnectionDiagnostics(
  OverlayDialogManager manager,
  ConnectionDiagnosticsModel model,
) async {
  if (manager.hasDialogTag(_diagnosticsTag)) return;
  final configuredLanguage = bind.mainGetLocalOption(key: kCommConfKeyLang);
  final assistantLanguage =
      configuredLanguage.isEmpty || configuredLanguage == 'default'
          ? null
          : configuredLanguage;
  await manager.show<void>(
    (_, close, context) => CustomAlertDialog(
      title: Text(translate('Connection diagnostics')),
      contentBoxConstraints: const BoxConstraints.tightFor(width: 450),
      content: ConnectionDiagnosticsBody(
        model: model,
        assistantLanguageCode: assistantLanguage,
      ),
      actions: [
        TextButton(onPressed: close, child: Text(translate('Close'))),
      ],
      onCancel: close,
    ),
    tag: _diagnosticsTag,
    backDismiss: true,
  );
}

/// Read-only presentation. Never reconnects, starts a probe, changes settings,
/// or sends a report to a third party. The system clipboard is used only on an
/// explicit copy action.
class ConnectionDiagnosticsBody extends StatefulWidget {
  const ConnectionDiagnosticsBody({
    super.key,
    required this.model,
    this.localize = translate,
    this.copyToClipboard,
    this.showAssistant = true,
    this.assistantLanguageCode,
  });

  final ConnectionDiagnosticsModel model;
  final String Function(String) localize;
  final Future<void> Function(String)? copyToClipboard;
  final bool showAssistant;
  final String? assistantLanguageCode;

  @override
  State<ConnectionDiagnosticsBody> createState() =>
      _ConnectionDiagnosticsBodyState();
}

class _ConnectionDiagnosticsBodyState extends State<ConnectionDiagnosticsBody> {
  Timer? _timer;
  String? _copyResult;

  @override
  void initState() {
    super.initState();
    // Age out measurements even if the native stream stops emitting events.
    // This timer exists only while the diagnostic panel is visible.
    _timer = Timer.periodic(const Duration(seconds: 1), (_) {
      if (mounted) setState(() {});
    });
  }

  @override
  void dispose() {
    _timer?.cancel();
    super.dispose();
  }

  String tr(String key) => widget.localize(key);

  String _stateLabel(String state) {
    switch (state) {
      case 'connected':
        return tr('Transport established');
      case 'disconnected':
        return tr('Disconnected');
      default:
        return tr('Connecting...');
    }
  }

  String _reasonLabel(String reason) {
    switch (reason) {
      case 'direct_attempt_failed':
        return tr('Native direct connection attempt failed');
      case 'direct_transport_interrupted':
        return tr('Native direct connection was interrupted');
      case 'direct_selected':
        return tr('Direct route selected');
      case 'connection_not_established':
        return tr('Transport not established');
      default:
        return tr('No direct failure reason reported');
    }
  }

  String _errorLabel(String error) {
    switch (error) {
      case 'offline':
        return tr('Remote desktop is offline');
      case 'timeout':
        return tr('Timeout');
      case 'identity_not_found':
        return tr('ID does not exist');
      case 'key_mismatch':
        return tr('Key mismatch');
      default:
        return _reasonLabel(error);
    }
  }

  Widget _row(BuildContext context, String label, String value) {
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: AppSpacing.sm),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Expanded(
            flex: 5,
            child: Text(
              tr(label),
              style: TextStyle(color: AppColors.secondaryText(context)),
            ),
          ),
          const SizedBox(width: AppSpacing.md),
          Expanded(flex: 5, child: Text(value, textAlign: TextAlign.end)),
        ],
      ),
    );
  }

  String _missing(int? age) =>
      age == null ? tr('Not measured') : tr('Sample expired');

  Future<void> _copy() async {
    final report = widget.model.snapshot.toReport();
    try {
      if (widget.copyToClipboard == null) {
        await Clipboard.setData(ClipboardData(text: report));
      } else {
        await widget.copyToClipboard!(report);
      }
      if (mounted) {
        setState(() => _copyResult = 'Diagnostic report copied');
      }
    } catch (_) {
      if (mounted) setState(() => _copyResult = 'Copy failed');
    }
  }

  @override
  Widget build(BuildContext context) => AnimatedBuilder(
        animation: widget.model,
        builder: (context, child) {
          final data = widget.model.snapshot;
          final route = data.direct == null
              ? tr('Unknown')
              : tr(data.direct! ? 'Direct connection' : 'Relay connection');
          final encryption = data.encrypted == null
              ? tr('Unknown')
              : tr(data.encrypted! ? 'Encrypted' : 'Not encrypted');
          final delay = data.applicationRttMs == null
              ? _missing(data.rttSampleAgeMs)
              : '${data.applicationRttMs} ms';
          final receiveRate = data.receiveKibPerSecond == null
              ? _missing(data.receiveSampleAgeMs)
              : '${data.receiveKibPerSecond!.toStringAsFixed(2)} KiB/s';
          return Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              _row(context, 'Status', _stateLabel(data.connectionState)),
              _row(
                  context,
                  'Selected transport',
                  data.transport == 'unknown'
                      ? tr('Unknown')
                      : tr(data.transport)),
              _row(context, 'Connection route', route),
              _row(context, 'Application encryption', encryption),
              Divider(color: AppColors.separator(context)),
              _row(context, 'Application RTT', delay),
              _row(context, 'Receive data rate', receiveRate),
              _row(
                context,
                'Target video bitrate',
                data.targetBitrateKbps == null
                    ? tr('Not measured')
                    : '${data.targetBitrateKbps} kbps',
              ),
              _row(context, 'Packet loss', tr('Not measured')),
              Text(
                tr('RTT is the application round trip; receive data rate is not maximum network bandwidth. Link packet loss is not reported.'),
                style: Theme.of(context)
                    .textTheme
                    .bodySmall
                    ?.copyWith(color: AppColors.secondaryText(context)),
              ),
              Divider(color: AppColors.separator(context)),
              _row(context, 'Direct route evidence',
                  _reasonLabel(data.directFailureReason)),
              if (data.connectionError != 'not_reported')
                _row(context, 'Connection Error',
                    _errorLabel(data.connectionError)),
              if (data.direct == false)
                Text(
                  tr('A relay route does not by itself explain why direct connection was unavailable.'),
                  style: Theme.of(context)
                      .textTheme
                      .bodySmall
                      ?.copyWith(color: AppColors.secondaryText(context)),
                ),
              const SizedBox(height: AppSpacing.md),
              Text(
                tr('Clipboard synchronization may also copy this report to the connected device if enabled.'),
                style: Theme.of(context)
                    .textTheme
                    .bodySmall
                    ?.copyWith(color: AppColors.secondaryText(context)),
              ),
              const SizedBox(height: AppSpacing.sm),
              OutlinedButton(
                key: const ValueKey('copy-diagnostic-report'),
                onPressed: _copy,
                child: Text(tr('Copy redacted diagnostic report')),
              ),
              if (_copyResult != null)
                Semantics(
                  liveRegion: true,
                  child: Text(tr(_copyResult!)),
                ),
              const SizedBox(height: AppSpacing.sm),
              Text(
                tr('Only connection measurements and known status codes are copied. No device ID, network address, credentials, or logs are included.'),
                style: Theme.of(context)
                    .textTheme
                    .bodySmall
                    ?.copyWith(color: AppColors.secondaryText(context)),
              ),
              if (widget.showAssistant) ...[
                const SizedBox(height: AppSpacing.md),
                ConnectionDiagnosticsAssistant(
                  report: data.toRedactedJson(),
                  languageCode: widget.assistantLanguageCode,
                  localize: widget.localize,
                ),
              ],
            ],
          );
        },
      );
}
