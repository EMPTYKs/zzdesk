import 'package:flutter/material.dart';
import 'package:settings_ui/settings_ui.dart';

import '../../common/relay_fallback_delay.dart';

SettingsTile relayFallbackDelayTile({
  required String title,
  required String applyLabel,
  required String cancelLabel,
  required String stored,
  required bool fixed,
  required Future<void> Function(String) save,
}) {
  return SettingsTile(
    key: const ValueKey('relay-fallback-delay-tile'),
    title: Text(title),
    value: Text(stored.isEmpty ? relayFallbackDelayDefault : stored),
    enabled: !fixed,
    onPressed: fixed
        ? null
        : (context) async {
            final value = await showDialog<String>(
              context: context,
              builder: (_) => _RelayFallbackDelayDialog(
                title: title,
                applyLabel: applyLabel,
                cancelLabel: cancelLabel,
                stored: stored,
              ),
            );
            if (value != null && value != stored) {
              await save(value);
            }
          },
  );
}

class _RelayFallbackDelayDialog extends StatefulWidget {
  const _RelayFallbackDelayDialog({
    required this.title,
    required this.applyLabel,
    required this.cancelLabel,
    required this.stored,
  });

  final String title;
  final String applyLabel;
  final String cancelLabel;
  final String stored;

  @override
  State<_RelayFallbackDelayDialog> createState() =>
      _RelayFallbackDelayDialogState();
}

class _RelayFallbackDelayDialogState extends State<_RelayFallbackDelayDialog> {
  late final TextEditingController controller =
      TextEditingController(text: widget.stored);

  @override
  void dispose() {
    controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => AlertDialog(
        title: Text(widget.title),
        content: TextField(
          controller: controller,
          autofocus: true,
          keyboardType: const TextInputType.numberWithOptions(decimal: true),
          inputFormatters: [relayFallbackDelayFormatter],
          onChanged: (_) => setState(() {}),
          decoration: const InputDecoration(
            hintText: relayFallbackDelayDefault,
          ),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context),
            child: Text(widget.cancelLabel),
          ),
          TextButton(
            onPressed: isValidRelayFallbackDelay(controller.text)
                ? () => Navigator.pop(context, controller.text)
                : null,
            child: Text(widget.applyLabel),
          ),
        ],
      );
}
