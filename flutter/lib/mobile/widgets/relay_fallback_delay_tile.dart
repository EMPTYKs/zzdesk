import 'package:flutter/material.dart';
import 'package:settings_ui/settings_ui.dart';

import '../../common.dart' show MyTheme;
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
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final media = MediaQuery.of(context);
    final duration = media.disableAnimations
        ? Duration.zero
        : const Duration(milliseconds: 140);
    ButtonStyle actionStyle({required bool primary}) {
      final foreground = primary ? Colors.white : theme.colorScheme.onSurface;
      return TextButton.styleFrom(
        minimumSize: const Size(64, 44),
        padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 8),
        alignment: Alignment.center,
        textStyle: theme.textTheme.labelLarge?.copyWith(fontSize: 14),
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(8)),
        backgroundColor: primary ? MyTheme.brandAction : Colors.transparent,
        foregroundColor: foreground,
        side: primary ? null : BorderSide(color: theme.dividerColor),
        disabledBackgroundColor: primary
            ? theme.colorScheme.onSurface.withOpacity(0.08)
            : Colors.transparent,
        disabledForegroundColor: theme.colorScheme.onSurface.withOpacity(0.38),
      ).copyWith(
        animationDuration: duration,
        overlayColor: WidgetStateProperty.resolveWith<Color?>((states) {
          if (states.contains(WidgetState.disabled)) {
            return Colors.transparent;
          }
          if (states.contains(WidgetState.pressed)) {
            return foreground.withOpacity(0.10);
          }
          if (states.contains(WidgetState.focused)) {
            return foreground.withOpacity(0.08);
          }
          if (states.contains(WidgetState.hovered)) {
            return foreground.withOpacity(0.045);
          }
          return Colors.transparent;
        }),
      );
    }

    return AlertDialog(
      title: Text(widget.title),
      scrollable: true,
      titlePadding: MyTheme.dialogTitlePadding(),
      contentPadding: MyTheme.dialogContentPadding(),
      actionsPadding: MyTheme.dialogActionsPadding(),
      buttonPadding: MyTheme.dialogButtonPadding,
      content: TextField(
        controller: controller,
        autofocus: true,
        minLines: 1,
        maxLines: 1,
        textAlignVertical: TextAlignVertical.center,
        keyboardType: const TextInputType.numberWithOptions(decimal: true),
        inputFormatters: [relayFallbackDelayFormatter],
        onChanged: (_) => setState(() {}),
        decoration: InputDecoration(
          hintText: relayFallbackDelayDefault,
          isDense: true,
          constraints: const BoxConstraints(minHeight: 44),
          contentPadding:
              const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
          border: OutlineInputBorder(borderRadius: BorderRadius.circular(7)),
          enabledBorder: OutlineInputBorder(
            borderRadius: BorderRadius.circular(7),
            borderSide: BorderSide(color: Theme.of(context).dividerColor),
          ),
          focusedBorder: OutlineInputBorder(
            borderRadius: BorderRadius.circular(7),
            borderSide: const BorderSide(color: MyTheme.accent, width: 1.5),
          ),
        ),
      ),
      actions: [
        TextButton(
          style: actionStyle(primary: false),
          onPressed: () => Navigator.pop(context),
          child: Text(widget.cancelLabel, textAlign: TextAlign.center),
        ),
        TextButton(
          style: actionStyle(primary: true),
          onPressed: isValidRelayFallbackDelay(controller.text)
              ? () => Navigator.pop(context, controller.text)
              : null,
          child: Text(widget.applyLabel, textAlign: TextAlign.center),
        ),
      ],
    );
  }
}
