import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:uuid/uuid.dart';
import 'package:zzdesk/generated_bridge.dart';
import 'package:zzdesk/mobile/widgets/mobile_transfer_tasks.dart';
import 'package:zzdesk/models/file_model.dart';
import 'package:zzdesk/models/model.dart';
import 'package:zzdesk/models/platform_model.dart';

final _session = UuidValue('00000000-0000-4000-8000-000000000001');

class _Binding extends Fake implements ZzdeskImpl {
  final adds = <(int, String, String, int, bool)>[];
  final sends = <(int, String, String, bool)>[];
  final resumes = <int>[];
  final cancels = <int>[];
  var next = 100;
  bool failAdd = false;

  @override
  String mainGetCommonSync({required String key, dynamic hint}) => '${++next}';
  @override
  String translate(
          {required String name, required String locale, dynamic hint}) =>
      name;
  @override
  Future<void> sessionAddJob(
      {required UuidValue sessionId,
      required int actId,
      required String path,
      required String to,
      required int fileNum,
      required bool includeHidden,
      required bool isRemote,
      dynamic hint}) async {
    expect(sessionId, _session);
    adds.add((actId, path, to, fileNum, isRemote));
    if (failAdd) throw StateError('dispatch failed');
  }

  @override
  Future<void> sessionResumeJob(
      {required UuidValue sessionId,
      required int actId,
      required bool isRemote,
      dynamic hint}) async {
    expect(sessionId, _session);
    resumes.add(actId);
  }

  @override
  Future<void> sessionCancelJob(
      {required UuidValue sessionId, required int actId, dynamic hint}) async {
    expect(sessionId, _session);
    cancels.add(actId);
  }

  @override
  Future<void> sessionSendFiles(
      {required UuidValue sessionId,
      required int actId,
      required String path,
      required String to,
      required int fileNum,
      required bool includeHidden,
      required bool isRemote,
      required bool isDir,
      dynamic hint}) async {
    expect(sessionId, _session);
    sends.add((actId, path, to, isRemote));
  }
}

class _FakeFFI implements FFI {
  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

Map<String, dynamic> _saved({bool auto = false, bool download = true}) => {
      'value': jsonEncode({
        'remote': r'C:\remote\task.dat',
        'to': '/local/task.dat',
        'file_num': 3,
        'show_hidden': true,
        'is_remote': download,
        if (auto) 'id': 50,
        if (auto) 'auto_start': true,
      }),
    };

void main() {
  late _Binding ffi;
  late JobController jobs;
  setUp(() {
    ffi = _Binding();
    platformFFI.setBindingForTesting(ffi);
    jobs = JobController(() => _session, () => null, mobileTransferTasks: true);
  });

  test('cold restore exposes actual pending job without auto replay', () async {
    await jobs.loadLastJob(_saved());
    final job = jobs.jobTable.single;
    expect(job.state, JobState.paused);
    expect(job.canResumeMobile, isTrue);
    expect(ffi.adds.single,
        (job.id, r'C:\remote\task.dat', '/local/task.dat', 3, true));
    expect(ffi.resumes, isEmpty);
    expect(await jobs.resumeMobileTransfer(job.id), isTrue);
    expect(ffi.resumes, [job.id]);
    expect(job.state, JobState.inProgress);
    expect(await jobs.resumeMobileTransfer(job.id), isFalse);
  });

  test('reconnect uses existing auto-start job id and upload mapping',
      () async {
    await jobs.loadLastJob(_saved(auto: true, download: false));
    expect(jobs.jobTable.single.id, 50);
    expect(jobs.jobTable.single.state, JobState.inProgress);
    expect(ffi.adds.single,
        (50, '/local/task.dat', r'C:\remote\task.dat', 3, false));
    expect(ffi.resumes, [50]);
  });

  test('FFI add failure is not a resumable successful task', () async {
    ffi.failAdd = true;
    await jobs.loadLastJob(_saved());
    expect(jobs.jobTable.single.state, JobState.error);
    expect(jobs.jobTable.single.canResumeMobile, isFalse);
    expect(ffi.resumes, isEmpty);
  });

  test('cancel dispatch is not falsely reported as a completed transfer',
      () async {
    await jobs.loadLastJob(_saved(auto: true));
    final job = jobs.jobTable.single;
    expect(await jobs.cancelMobileTransfer(job.id), isTrue);
    expect(ffi.cancels, [job.id]);
    expect(job.mobileCancelRequested, isTrue);
    expect(job.state, JobState.inProgress);
    expect(await jobs.cancelMobileTransfer(job.id), isFalse);
    await jobs.loadLastJob(_saved(auto: true));
    expect(ffi.resumes, [50]);
    expect(job.state, JobState.paused);
  });

  test('failed single-file retries through the original send path with new id',
      () async {
    final controller = FileController(
      isLocal: true,
      getSessionID: () => _session,
      rootState: WeakReference<FFI>(_FakeFFI()),
      jobController: jobs,
      fileFetcher: FileFetcher(() => _session),
      getOtherSideDirectoryData: () =>
          DirectoryData(FileDirectory(), DirectoryOptions()),
    );
    final entry = Entry()
      ..name = 'x.bin'
      ..path = '/src/x.bin'
      ..size = 512;
    final items = SelectedItems(isLocal: true)..add(entry);
    final destination =
        DirectoryData(FileDirectory()..path = '/target', DirectoryOptions());
    await controller.sendFiles(items, destination);
    final first = jobs.jobTable.single;
    expect(ffi.sends.single, (first.id, '/src/x.bin', '/target/x.bin', false));
    expect(first.canRetryMobile, isFalse);
    jobs.jobError({'id': '${first.id}', 'file_num': '-1', 'err': 'failed'});
    expect(first.canRetryMobile, isTrue);
    destination.directory.path = '/different';
    entry.path = '/changed/x.bin';
    items.clear();
    expect(await jobs.retryMobileTransfer(first.id), isTrue);
    expect(ffi.sends.length, 2);
    expect(ffi.sends.last,
        (jobs.jobTable.last.id, '/src/x.bin', '/target/x.bin', false));
    expect(jobs.jobTable.last.id, isNot(first.id));
    expect(await jobs.retryMobileTransfer(first.id), isFalse);
  });

  testWidgets(
      'task view shows real progress and excludes unrelated delete jobs',
      (tester) async {
    final id = jobs.addTransferJob(
        Entry()
          ..name = 'sample.dat'
          ..path = '/sample.dat'
          ..size = 100,
        true);
    jobs.tryUpdateJobProgress(
        {'id': '$id', 'file_num': '0', 'finished_size': '25', 'speed': '10'});
    jobs.addDeleteFileJob(
        Entry()
          ..name = 'deleted.txt'
          ..path = '/deleted.txt',
        false);
    await tester.pumpWidget(MaterialApp(
      home: Scaffold(body: MobileTransferTasks(controller: jobs)),
    ));
    expect(find.text('sample.dat'), findsOneWidget);
    expect(find.text('deleted.txt'), findsNothing);
    expect(find.text('25%'), findsOneWidget);
    final progress = tester
        .widget<LinearProgressIndicator>(find.byType(LinearProgressIndicator));
    expect(progress.value, .25);
    jobs.tryUpdateJobProgress(
        {'id': '$id', 'file_num': '0', 'finished_size': '60', 'speed': '12'});
    await tester.pump();
    expect(find.text('60%'), findsOneWidget);
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(
        find.text(
            'Cancel this transfer? Incomplete downloaded files may be removed.'),
        findsOneWidget);
    expect(ffi.cancels, isEmpty);
    await tester.tap(find.text('OK'));
    await tester.pumpAndSettle();
    expect(ffi.cancels, [id]);
    expect(find.textContaining('Cancellation requested'), findsOneWidget);
  });

  testWidgets(
      'restored pending job exposes Resume, not fake live pause; small iOS layout',
      (tester) async {
    tester.view.physicalSize = const Size(320, 640);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    await jobs.loadLastJob(_saved());
    final id = jobs.jobTable.single.id;
    await tester.pumpWidget(MaterialApp(
      theme: ThemeData(platform: TargetPlatform.iOS),
      home: MediaQuery(
        data: const MediaQueryData(textScaler: TextScaler.linear(2)),
        child: Scaffold(body: MobileTransferTasks(controller: jobs)),
      ),
    ));
    expect(find.textContaining('Ready to resume'), findsOneWidget);
    expect(find.text('Pause'), findsNothing);
    expect(find.byType(LinearProgressIndicator), findsNothing);
    await tester.tap(find.text('Resume'));
    await tester.pump();
    expect(ffi.resumes, [id]);
    expect(find.text('Resume'), findsNothing);
    expect(tester.takeException(), isNull);
    await tester.pumpWidget(const SizedBox.shrink());
  });

  testWidgets('retry confirmation can be dismissed without sending',
      (tester) async {
    final id = jobs.addTransferJob(
      Entry()
        ..name = 'failed.bin'
        ..path = '/failed.bin'
        ..size = 100,
      true,
    );
    var retries = 0;
    jobs.setMobileRetry(id, () async {
      retries++;
      return true;
    });
    jobs.jobError({'id': '$id', 'file_num': '-1', 'err': 'failed'});
    await tester.pumpWidget(MaterialApp(
      home: Scaffold(body: MobileTransferTasks(controller: jobs)),
    ));
    await tester.tap(find.text('Retry'));
    await tester.pumpAndSettle();
    expect(retries, 0);
    await tester.tap(find.descendant(
        of: find.byType(AlertDialog), matching: find.text('Cancel')));
    await tester.pumpAndSettle();
    expect(retries, 0);
    await tester.tap(find.text('Retry'));
    await tester.pumpAndSettle();
    await tester.tap(find.descendant(
        of: find.byType(AlertDialog),
        matching: find.widgetWithText(TextButton, 'Retry')));
    await tester.pumpAndSettle();
    expect(retries, 1);
    expect(jobs.jobTable.single.canRetryMobile, isFalse);
  });
}
