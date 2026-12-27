import 'package:flutter/material.dart';
import 'package:zzdesk/common.dart';
import 'package:zzdesk/common/widgets/app_design.dart';
import 'package:zzdesk/common/widgets/brand_icon.dart';

/// Presentation only. The native result and existing dialog actions are the
/// authority; these explanations never start, stop or retry an operation.
class FailureDetailsContent extends StatelessWidget {
  const FailureDetailsContent({
    super.key,
    required this.title,
    required this.reason,
    required this.impact,
    required this.nextStep,
    this.code,
  });

  final String title, reason, impact, nextStep;
  final String? code;

  factory FailureDetailsContent.privacy(String reason) {
    String impact = 'The remote privacy state is not confirmed. Do not assume the remote screen is hidden or restored.';
    String next = 'Check the actual remote display state and supported privacy mode, then retry only if permitted.';
    switch (reason) {
      case 'Unsupported':
      case 'Unsupported privacy mode.':
        impact = 'The requested privacy mode is not active. The remote screen may remain visible.';
        next = 'Check which privacy modes the remote device supports before choosing a supported mode.';
        break;
      case 'Peer denied':
        impact = 'The requested privacy mode is not active. The remote screen may remain visible.';
        next = 'Ask the remote operator to authorize privacy mode. Do not bypass their permission.';
        break;
      case 'Peer exit':
      case 'Turned off':
        impact = 'Privacy mode is no longer active. The remote screen may be visible.';
        next = 'Pause sensitive work and confirm privacy mode is active again before continuing.';
        break;
      case 'Failed to turn off':
        impact = 'The remote privacy state is not confirmed. Do not assume the remote screen is hidden or restored.';
        next = 'Ask the remote operator to check the screen, then retry turning privacy mode off.';
        break;
    }
    return FailureDetailsContent(
      title: 'Privacy mode',
      reason: reason.isEmpty ? 'Failed' : reason,
      impact: impact,
      nextStep: next,
    );
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final error = theme.colorScheme.error;
    Widget section(String label, String body) => Padding(
      padding: const EdgeInsets.only(top: AppSpacing.md),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(translate(label), style: theme.textTheme.bodyMedium?.copyWith(fontWeight: FontWeight.w600)),
          const SizedBox(height: AppSpacing.xs),
          Text(translate(body), softWrap: true, style: theme.textTheme.bodyMedium?.copyWith(height: 1.4)),
        ],
      ),
    );
    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Container(
              width: 28, height: 28,
              decoration: BoxDecoration(
                color: error.withOpacity(0.08),
                borderRadius: BorderRadius.circular(AppRadius.control),
              ),
              child: Center(child: ZZDeskIcon(ZZDeskGlyph.warning, size: 18, color: error)),
            ),
            const SizedBox(width: AppSpacing.sm),
            Expanded(child: Text(translate(title), softWrap: true,
              style: theme.textTheme.titleMedium?.copyWith(fontWeight: FontWeight.w600))),
          ],
        ),
        section('Failure reason', reason),
        section('Impact', impact),
        section('Next steps', nextStep),
        if (code != null)
          section('Error code', code!),
      ],
    );
  }
}
