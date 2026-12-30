import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:zzdesk/common/connection_diagnostics_advice.dart';
import 'package:zzdesk/models/connection_diagnostics.dart';

Map<String, dynamic> sample({
  String state = 'connected',
  bool? direct = false,
  bool? encrypted = true,
  int? rtt = 42,
  int? age = 100,
}) =>
    {
      'schema_version': 1,
      'connection_state': state,
      'transport': 'Relay',
      'direct': direct,
      'encrypted': encrypted,
      'application_rtt_ms': rtt,
      'rtt_sample_age_ms': age,
      'direct_failure_reason': 'not_reported',
    };

Set<String> codes(ConnectionDiagnosticsAdvice advice) =>
    advice.findings().map((f) => f.code).toSet();

void main() {
  test('confirmed QUIC label survives the redacted diagnostics allowlist', () {
    final input = sample(direct: true)..['transport'] = 'QUIC';
    final advice = ConnectionDiagnosticsAdvice.fromReport(input);
    expect(advice.report['transport'], 'QUIC');
    expect(advice.report['direct'], isTrue);
  });

  test('actual diagnostics model report round-trips into AI assistance', () {
    final model = ConnectionDiagnosticsModel(monotonicNow: () => Duration.zero);
    addTearDown(model.dispose);
    model.recordConnectionReady({
      'secure': 'true',
      'direct': 'false',
      'stream_type': 'TCP Relay',
      'peer_id': 'PRIVATE-PEER-ID',
    });
    model.recordQualityStatus({
      'speed': '12.34kB/s',
      'delay': '250',
      'target_bitrate': '2400',
    });
    final advice = ConnectionDiagnosticsAdvice.fromReport(
      model.snapshot.toRedactedJson(),
    );
    expect(advice.report['transport'], 'TCP Relay');
    expect(advice.report['encrypted'], isTrue);
    expect(advice.report['receive_kib_per_second'], 12.34);
    expect(advice.report['application_rtt_ms'], 250);
    expect(codes(advice), containsAll(['relay_selected', 'rtt_elevated']));
    expect(advice.buildAiPrompt(), isNot(contains('PRIVATE-PEER-ID')));
    model.markDisconnected();
    final disconnected = ConnectionDiagnosticsAdvice.fromReport(
      model.snapshot.toRedactedJson(),
    );
    expect(disconnected.report['direct'], isNull);
    expect(disconnected.report['application_rtt_ms'], isNull);
    expect(codes(disconnected), contains('disconnected'));
  });

  test('inconsistent non-active report cannot retain old route measurements',
      () {
    final a = ConnectionDiagnosticsAdvice.fromReport(
      sample(state: 'disconnected', direct: true, rtt: 200),
    );
    expect(a.report['direct'], isNull);
    expect(a.report['transport'], 'unknown');
    expect(a.report['encrypted'], isNull);
    expect(a.report['application_rtt_ms'], isNull);
    expect(a.report['rtt_sample_age_ms'], isNull);
    final zero = ConnectionDiagnosticsAdvice.fromReport(sample(rtt: 0));
    expect(zero.report['application_rtt_ms'], isNull);
    expect(codes(zero), contains('rtt_unavailable_or_stale'));
  });

  test('relay selection alone is not diagnosed as direct failure', () {
    final a = ConnectionDiagnosticsAdvice.fromReport(sample());
    expect(codes(a), containsAll(['relay_selected', 'rtt_recent']));
    expect(codes(a), isNot(contains('native_direct_issue_reported')));
    expect(a.report['packet_loss_percent'], isNull);
    expect(codes(a), contains('loss_unmeasured'));
  });

  test('native direct failure is indicated only by the allowlisted evidence',
      () {
    final a = ConnectionDiagnosticsAdvice.fromReport({
      ...sample(),
      'direct_failure_reason': 'direct_attempt_failed',
    });
    expect(codes(a), contains('native_direct_issue_reported'));
    expect(
        a
            .findings()
            .singleWhere((f) => f.code == 'native_direct_issue_reported')
            .textEn,
        contains('specific network cause is still unknown'));
  });

  test('verified direct path is current-session only', () {
    final a = ConnectionDiagnosticsAdvice.fromReport(sample(direct: true));
    expect(codes(a), contains('direct_selected'));
    expect(codes(a), isNot(contains('relay_selected')));
    expect(a.findings().first.textEn, contains('does not guarantee'));
  });

  test('elevated RTT requires a recent, valid sample', () {
    for (final age in [null, 10001]) {
      final a = ConnectionDiagnosticsAdvice.fromReport(
        sample(rtt: 400, age: age),
      );
      expect(codes(a), contains('rtt_unavailable_or_stale'));
      expect(codes(a), isNot(contains('rtt_elevated')));
    }
    final a = ConnectionDiagnosticsAdvice.fromReport(
      sample(rtt: 400, age: 9999),
    );
    expect(codes(a), contains('rtt_elevated'));
  });

  test('authentication status is not inferred from transport', () {
    for (final encrypted in [false, null]) {
      final a = ConnectionDiagnosticsAdvice.fromReport(
        sample(direct: true, encrypted: encrypted),
      );
      expect(
          codes(a),
          contains(encrypted == null
              ? 'encryption_unknown'
              : 'session_encryption_unconfirmed'));
    }
  });

  test('disconnected and connecting do not claim an active path', () {
    for (final state in ['connecting', 'disconnected']) {
      final a = ConnectionDiagnosticsAdvice.fromReport(
        sample(state: state, direct: true),
      );
      expect(codes(a), contains(state));
      expect(codes(a), isNot(contains('direct_selected')));
      expect(codes(a), isNot(contains('rtt_recent')));
    }
  });

  test('offline and timeout evidence is separate from unknown cause', () {
    for (final e in {
      'offline': 'peer_offline_reported',
      'timeout': 'timeout_reported',
      'key_mismatch': 'identity_error_reported',
      'identity_not_found': 'identity_error_reported',
    }.entries) {
      final a = ConnectionDiagnosticsAdvice.fromReport({
        ...sample(state: 'disconnected'),
        'connection_error': e.key,
      });
      expect(codes(a), contains(e.value));
    }
  });

  test('privacy boundary drops arbitrary keys and non-whitelisted values', () {
    final a = ConnectionDiagnosticsAdvice.fromReport({
      ...sample(),
      'peer_id': 'PEER-PRIVATE',
      'user_ip': '192.0.2.77',
      'password': 'PASSWORD-PRIVATE',
      'screen': ['SCREEN-PRIVATE'],
      'logs': {'line': 'LOG-PRIVATE'},
      'transport': 'https://PRIVATE.EXAMPLE/path',
      'connection_error': 'INJECTION-ERROR',
      'direct_failure_reason': 'INJECTION-REASON',
      'application_rtt_ms': 'INJECTION-RTT',
      'direct': 'INJECTION-DIRECT',
      'receive_kib_per_second': {'text': 'INJECTION-RATE'},
    });
    for (final zh in [true, false]) {
      final text = a.buildAiPrompt(chinese: zh);
      for (final private in [
        'PEER-PRIVATE',
        '192.0.2.77',
        'PASSWORD-PRIVATE',
        'SCREEN-PRIVATE',
        'LOG-PRIVATE',
        'PRIVATE.EXAMPLE',
        'INJECTION-',
        'peer_id',
        'user_ip',
      ]) {
        expect(text, isNot(contains(private)));
      }
    }
    expect(a.report['transport'], 'unknown');
    expect(a.report['direct'], isNull);
    expect(a.report['application_rtt_ms'], isNull);
    expect(a.report['receive_kib_per_second'], isNull);
  });

  test('invalid ranges, non-finite values and unknown schema are fail closed',
      () {
    final bad = ConnectionDiagnosticsAdvice.fromReport({
      ...sample(),
      'application_rtt_ms': -1,
      'packet_loss_percent': 101,
      'receive_kib_per_second': double.infinity,
      'target_bitrate_kbps': 10000001,
      'rtt_sample_age_ms': -100,
    });
    for (final key in [
      'application_rtt_ms',
      'packet_loss_percent',
      'receive_kib_per_second',
      'target_bitrate_kbps',
      'rtt_sample_age_ms',
    ]) {
      expect(bad.report[key], isNull, reason: key);
    }
    expect(() => bad.buildAiPrompt(), returnsNormally);
    final future = ConnectionDiagnosticsAdvice.fromReport({
      ...sample(),
      'schema_version': 99,
    });
    expect(future.report['connection_state'], 'unknown');
    expect(future.report['application_rtt_ms'], isNull);
  });

  test('report and exported JSON use actual allowlisted metrics only', () {
    final a = ConnectionDiagnosticsAdvice.fromReport({
      ...sample(),
      'receive_kib_per_second': 12.34567,
      'receive_sample_age_ms': 123,
      'target_bitrate_kbps': 2000,
      'packet_loss_percent': 0,
    });
    final prompt = a.buildAiPrompt();
    final parsed =
        jsonDecode(prompt.substring(prompt.indexOf('\n\n') + 2)) as Map;
    expect(parsed['diagnostics'], a.report);
    expect(parsed['local_finding_codes'], contains('rate_not_capacity'));
    expect(parsed['local_finding_codes'], contains('loss_value_present'));
    expect(a.report['receive_kib_per_second'], 12.35);
    expect(a.report['packet_loss_percent'], 0);
    expect(() => a.report['direct'] = true, throwsUnsupportedError);
  });
}
