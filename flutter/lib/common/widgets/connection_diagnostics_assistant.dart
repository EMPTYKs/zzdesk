import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:zzdesk/common/connection_diagnostics_advice.dart';
import 'package:zzdesk/common/widgets/app_design.dart';

/// Local explanations plus an explicit, reviewed clipboard export. No client
/// AI provider, network requests, screen/log capture or configuration changes.
class ConnectionDiagnosticsAssistant extends StatelessWidget {
  const ConnectionDiagnosticsAssistant({
    super.key,
    required this.report,
    this.languageCode,
    this.localize,
    this.copyText = _copyToClipboard,
  });

  final Map<String, dynamic> report;
  final String? languageCode;
  final String Function(String)? localize;

  /// Injectable for tests; production uses the platform clipboard only.
  final Future<void> Function(String) copyText;
  static Future<void> _copyToClipboard(String text) =>
      Clipboard.setData(ClipboardData(text: text));

  @override
  Widget build(BuildContext context) {
    final chinese = (languageCode ??
            WidgetsBinding.instance.platformDispatcher.locale.languageCode)
        .toLowerCase()
        .startsWith('zh');
    String l(String en, String zh) => localize?.call(en) ?? (chinese ? zh : en);
    final advice = ConnectionDiagnosticsAdvice.fromReport(report);
    final theme = Theme.of(context);
    return ExpansionTile(
      key: const ValueKey('diagnostics-assistant'),
      tilePadding: EdgeInsets.zero,
      expandedCrossAxisAlignment: CrossAxisAlignment.start,
      childrenPadding: const EdgeInsets.only(bottom: AppSpacing.md),
      title: Text(l('Local analysis & AI assistance', '本地分析与 AI 协助')),
      subtitle: Text(
        l('Local rules · no network requests', '本地规则 · 不发送网络请求'),
        style: theme.textTheme.bodySmall,
      ),
      children: [
        for (final finding in advice.findings())
          Padding(
            padding: const EdgeInsets.only(top: AppSpacing.sm),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  l(finding.titleEn, finding.titleZh),
                  style: theme.textTheme.bodyMedium?.copyWith(
                    fontWeight: AppTypography.medium,
                  ),
                ),
                const SizedBox(height: AppSpacing.xs),
                Text(l(finding.textEn, finding.textZh),
                    style: theme.textTheme.bodySmall?.copyWith(height: 1.4)),
              ],
            ),
          ),
        const SizedBox(height: AppSpacing.md),
        Align(
          alignment: AlignmentDirectional.centerStart,
          child: OutlinedButton(
            key: const ValueKey('review-ai-diagnostics'),
            onPressed: () => showDialog<void>(
              context: context,
              builder: (_) => _AiPromptReview(
                chinese: chinese,
                prompt:
                    advice.buildAiPrompt(chinese: chinese, localize: localize),
                localize: localize,
                copyText: copyText,
              ),
            ),
            child: Text(l('Review AI prompt', '预览 AI 排查提示词')),
          ),
        ),
        const SizedBox(height: AppSpacing.xs),
        Text(
          l(
              'Optionally copy to an AI tool you choose. ZZDesk does not submit '
                  'the report or call an AI model.',
              '可选：复制到你自行选择的 AI 工具。ZZDesk 不会提交报告，也不会调用 AI 模型。'),
          style: theme.textTheme.bodySmall,
        ),
      ],
    );
  }
}

class _AiPromptReview extends StatefulWidget {
  const _AiPromptReview({
    required this.chinese,
    required this.localize,
    required this.prompt,
    required this.copyText,
  });

  final bool chinese;
  final String Function(String)? localize;
  final String prompt;
  final Future<void> Function(String) copyText;

  @override
  State<_AiPromptReview> createState() => _AiPromptReviewState();
}

class _AiPromptReviewState extends State<_AiPromptReview> {
  bool _copying = false;
  bool _copied = false;
  bool _failed = false;

  String l(String en, String zh) =>
      widget.localize?.call(en) ?? (widget.chinese ? zh : en);

  Future<void> _copy() async {
    setState(() {
      _copying = true;
      _failed = false;
    });
    try {
      await widget.copyText(widget.prompt);
      if (mounted) setState(() => _copied = true);
    } catch (_) {
      if (mounted) setState(() => _failed = true);
    } finally {
      if (mounted) setState(() => _copying = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      scrollable: true,
      title: Text(l('AI prompt preview', 'AI 排查提示词预览')),
      content: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 520),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(l(
                'Review the exact text before copying. Only allowlisted metrics '
                    'and categorical values are included. ZZDesk does not upload to an AI service. '
                    'If clipboard synchronization is enabled, copied text may also be sent to the connected remote device.',
                '请在复制前审核确切内容。仅包含白名单数值与分类字段，ZZDesk 不会向 AI 服务上传数据。'
                    '如果已开启剪贴板同步，复制的文本也可能同步到已连接的远程设备。')),
            const SizedBox(height: AppSpacing.md),
            SelectableText(
              widget.prompt,
              key: const ValueKey('redacted-ai-prompt-text'),
              style: Theme.of(context).textTheme.bodySmall,
            ),
            if (_failed)
              Padding(
                padding: const EdgeInsets.only(top: AppSpacing.sm),
                child: Text(
                  l('Copy failed. Try again.', '复制失败，请重试。'),
                  style: TextStyle(color: Theme.of(context).colorScheme.error),
                ),
              ),
            if (_copied)
              Padding(
                padding: const EdgeInsets.only(top: AppSpacing.sm),
                child: Text(l('Copied to clipboard. No AI service was called.',
                    '已复制到剪贴板，未调用 AI 服务。')),
              ),
          ],
        ),
      ),
      actions: [
        TextButton(
          onPressed: _copying ? null : () => Navigator.pop(context),
          child: Text(l('Close', '关闭')),
        ),
        FilledButton(
          key: const ValueKey('copy-redacted-ai-prompt'),
          onPressed: _copying || _copied ? null : _copy,
          child: Text(l('Copy redacted prompt', '复制脱敏提示词')),
        ),
      ],
    );
  }
}
