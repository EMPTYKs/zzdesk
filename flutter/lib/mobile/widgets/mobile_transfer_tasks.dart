import 'package:flutter/material.dart';
import 'package:get/get.dart';

import '../../common.dart';
import '../../models/file_model.dart';

/// A per-peer view of backend transfer jobs. It neither creates a new durable
/// queue nor changes the native resume protocol. Pending jobs restored by Rust
/// can be resumed; completed/failed items stay visible for this session.
class MobileTransferTasks extends StatelessWidget {
  const MobileTransferTasks({super.key, required this.controller});

  final JobController controller;

  Future<bool> _confirm(
      BuildContext context, String title, String message, String action) async {
    return await showDialog<bool>(
          context: context,
          builder: (dialogContext) => AlertDialog(
            title: Text(translate(title)),
            content: Text(translate(message)),
            actions: [
              TextButton(
                onPressed: () => Navigator.of(dialogContext).pop(false),
                child: Text(translate('Cancel')),
              ),
              TextButton(
                onPressed: () => Navigator.of(dialogContext).pop(true),
                child: Text(translate(action)),
              ),
            ],
          ),
        ) ??
        false;
  }

  Future<void> _run(
      BuildContext context, Future<bool> Function() action) async {
    bool ok = false;
    try {
      ok = await action();
    } catch (_) {
      // An FFI dispatch failure is not a successful action.
    }
    if (!ok && context.mounted) {
      ScaffoldMessenger.of(context)
          .showSnackBar(SnackBar(content: Text(translate('Failed'))));
    }
  }

  @override
  Widget build(BuildContext context) {
    return SafeArea(
      top: false,
      child: Column(
        children: [
          const SizedBox(height: 8),
          Row(
            children: [
              const SizedBox(width: 16),
              Expanded(
                child: Text(translate('Transfer tasks'),
                    style: Theme.of(context).textTheme.titleLarge),
              ),
              IconButton(
                tooltip: translate('Close'),
                icon: const Icon(Icons.close),
                onPressed: () => Navigator.of(context).pop(),
              ),
            ],
          ),
          const Divider(height: 1),
          Expanded(
            child: Obx(() {
              final jobs = controller.jobTable
                  .where((job) => job.type == JobType.transfer)
                  .toList(growable: false)
                  .reversed
                  .toList(growable: false);
              if (jobs.isEmpty) {
                return Center(child: Text(translate('No transfer tasks')));
              }
              return ListView.separated(
                padding: const EdgeInsets.all(16),
                itemCount: jobs.length,
                separatorBuilder: (_, __) => const SizedBox(height: 12),
                itemBuilder: (context, index) {
                  final job = jobs[index];
                  return MobileTransferTaskCard(
                    key: ValueKey('transfer-task-${job.id}'),
                    job: job,
                    onResume: job.canResumeMobile
                        ? () => _run(context,
                            () => controller.resumeMobileTransfer(job.id))
                        : null,
                    onRetry: job.canRetryMobile
                        ? () async {
                            final confirmed = await _confirm(
                                context,
                                'Retry',
                                'Retry starts a new transfer using the original destination. Existing file conflict checks still apply.',
                                'Retry');
                            if (confirmed && context.mounted) {
                              await _run(context,
                                  () => controller.retryMobileTransfer(job.id));
                            }
                          }
                        : null,
                    onCancel: job.canCancelMobile
                        ? () async {
                            final confirmed = await _confirm(
                                context,
                                'Cancel',
                                'Cancel this transfer? Incomplete downloaded files may be removed.',
                                'OK');
                            if (confirmed && context.mounted) {
                              await _run(
                                  context,
                                  () =>
                                      controller.cancelMobileTransfer(job.id));
                            }
                          }
                        : null,
                  );
                },
              );
            }),
          ),
        ],
      ),
    );
  }
}

class MobileTransferTaskCard extends StatelessWidget {
  const MobileTransferTaskCard({
    super.key,
    required this.job,
    this.onResume,
    this.onRetry,
    this.onCancel,
  });

  final JobProgress job;
  final VoidCallback? onResume;
  final VoidCallback? onRetry;
  final VoidCallback? onCancel;

  String get _state {
    if (job.mobileCancelRequested &&
        (job.state == JobState.inProgress || job.state == JobState.paused)) {
      return translate('Cancellation requested');
    }
    if (job.state == JobState.paused) return translate('Ready to resume');
    if (job.state == JobState.inProgress && !job.recvJobRes) {
      return translate('Waiting');
    }
    return job.display();
  }

  double? get _progress {
    if (job.state == JobState.done && job.err.isEmpty) return 1;
    if (job.recvJobRes && job.totalSize > 0) {
      return (job.finishedSize / job.totalSize).clamp(0.0, 1.0).toDouble();
    }
    return null;
  }

  bool get _moving =>
      job.state == JobState.inProgress &&
      !job.mobileCancelRequested &&
      job.recvJobRes &&
      job.speed.isFinite &&
      job.speed > 0;

  String? get _eta {
    if (!_moving || job.totalSize <= 0 || job.finishedSize > job.totalSize) {
      return null;
    }
    final seconds = (job.totalSize - job.finishedSize) / job.speed;
    // Avoid overflow and meaningless extrapolation from very low samples.
    if (!seconds.isFinite || seconds > 86400 || seconds < 0) return null;
    final duration = Duration(seconds: seconds.ceil());
    return '${translate('Time remaining')}: '
        '${duration.inHours.toString().padLeft(2, '0')}:'
        '${(duration.inMinutes % 60).toString().padLeft(2, '0')}:'
        '${(duration.inSeconds % 60).toString().padLeft(2, '0')}';
  }

  @override
  Widget build(BuildContext context) {
    final progress = _progress;
    final eta = _eta;
    final name = job.fileName.replaceAll('\\', '/').split('/').last;
    final active =
        job.state == JobState.inProgress && !job.mobileCancelRequested;
    final displayedBytes = job.state == JobState.done && job.err.isEmpty
        ? job.totalSize
        : job.finishedSize;
    final size = job.totalSize > 0
        ? '${readableFileSize(displayedBytes.clamp(0, job.totalSize).toDouble())}'
            ' / ${readableFileSize(job.totalSize.toDouble())}'
        : null;
    return Card(
      margin: EdgeInsets.zero,
      child: Padding(
        padding: const EdgeInsets.all(14),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                Icon(job.isRemoteToLocal
                    ? Icons.download_outlined
                    : Icons.upload_outlined),
                const SizedBox(width: 10),
                Expanded(
                  child: Text(name.isEmpty ? job.jobName : name,
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                      style: Theme.of(context).textTheme.titleMedium),
                ),
              ],
            ),
            const SizedBox(height: 8),
            Text(
              '${translate(job.isRemoteToLocal ? 'Remote' : 'Local')} → '
              '${translate(job.isRemoteToLocal ? 'Local' : 'Remote')} · $_state',
              style: Theme.of(context).textTheme.bodySmall,
            ),
            if (active || progress != null) ...[
              const SizedBox(height: 12),
              LinearProgressIndicator(
                value: progress,
                semanticsLabel: translate('Transfer file'),
              ),
            ],
            if (size != null || _moving || eta != null) ...[
              const SizedBox(height: 8),
              Wrap(
                spacing: 12,
                runSpacing: 4,
                children: [
                  if (size != null) Text(size),
                  if (progress != null)
                    Text('${(progress * 100).toStringAsFixed(0)}%'),
                  if (_moving) Text('${readableFileSize(job.speed)}/s'),
                  if (eta != null) Text(eta),
                ],
              ),
            ],
            if (job.state == JobState.error && job.err.isNotEmpty) ...[
              const SizedBox(height: 8),
              Text(job.err,
                  maxLines: 4,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(color: Theme.of(context).colorScheme.error)),
            ],
            if (onResume != null || onRetry != null || onCancel != null) ...[
              const SizedBox(height: 6),
              Wrap(
                spacing: 8,
                children: [
                  if (onResume != null)
                    TextButton(
                        onPressed: onResume, child: Text(translate('Resume'))),
                  if (onRetry != null)
                    TextButton(
                        onPressed: onRetry, child: Text(translate('Retry'))),
                  if (onCancel != null)
                    TextButton(
                        onPressed: onCancel, child: Text(translate('Cancel'))),
                ],
              ),
            ],
          ],
        ),
      ),
    );
  }
}
