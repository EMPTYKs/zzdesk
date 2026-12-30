import 'dart:convert';

import 'package:flutter/foundation.dart';

/// A bounded, allowlisted view of the *actual* selected native connection.
/// No peer ID, address, credentials, diagnostic log, or arbitrary error text is
/// retained. The report can safely be passed to the local support assistant.
class ConnectionDiagnosticsSnapshot {
  const ConnectionDiagnosticsSnapshot._({
    required this.connectionState,
    required this.transport,
    required this.direct,
    required this.encrypted,
    required this.applicationRttMs,
    required this.receiveKibPerSecond,
    required this.targetBitrateKbps,
    required this.receiveSampleAgeMs,
    required this.rttSampleAgeMs,
    required this.directFailureReason,
    required this.connectionError,
  });

  final String connectionState;
  final String transport;
  final bool? direct;
  final bool? encrypted;
  final int? applicationRttMs;
  final double? receiveKibPerSecond;
  final int? targetBitrateKbps;
  final int? receiveSampleAgeMs;
  final int? rttSampleAgeMs;
  final String directFailureReason;
  final String connectionError;

  /// Versioned schema: unknown values remain null instead of being guessed.
  Map<String, dynamic> toRedactedJson() => <String, dynamic>{
        'schema_version': 1,
        'connection_state': connectionState,
        'transport': transport,
        'direct': direct,
        'encrypted': encrypted,
        'application_rtt_ms': applicationRttMs,
        'receive_kib_per_second': receiveKibPerSecond,
        // Native quality status does not expose link packet loss. Reliable
        // TCP/KCP/WebRTC data-channel delivery and video FPS are not loss probes.
        'packet_loss_percent': null,
        'receive_sample_age_ms': receiveSampleAgeMs,
        'rtt_sample_age_ms': rttSampleAgeMs,
        'target_bitrate_kbps': targetBitrateKbps,
        'direct_failure_reason': directFailureReason,
        'connection_error': connectionError,
      };

  String toReport() =>
      const JsonEncoder.withIndent('  ').convert(toRedactedJson());
}

/// Maintains diagnostics per FFI session (no process-global peer cache).
/// Application data rate and remote TestDelay samples are timed independently.
/// A reconnect always invalidates old measurements and transport.
class ConnectionDiagnosticsModel extends ChangeNotifier {
  ConnectionDiagnosticsModel({Duration Function()? monotonicNow})
      : _now = monotonicNow ?? _makeClock();

  static Duration Function() _makeClock() {
    final clock = Stopwatch()..start();
    return () => clock.elapsed;
  }

  static const freshness = Duration(seconds: 10);

  final Duration Function() _now;
  String _state = 'connecting';
  String _transport = 'unknown';
  bool? _direct;
  bool? _encrypted;
  int? _rttMs;
  double? _receiveKib;
  int? _bitrateKbps;
  Duration? _receiveAt;
  Duration? _rttAt;
  Duration? _bitrateAt;
  String _failureReason = 'connection_not_established';
  String _connectionError = 'not_reported';

  static String _transportLabel(Object? value) {
    switch (value) {
      case 'TCP':
        return 'TCP';
      case 'UDP':
      case 'KCP':
      case 'UDP/KCP':
        return 'UDP/KCP';
      case 'IPv6':
        return 'IPv6';
      case 'QUIC':
        return 'QUIC';
      case 'WebRTC':
        return 'WebRTC';
      case 'WebRTC/IPv6':
        return 'WebRTC/IPv6';
      case 'WebSocket':
      case 'WSS':
        return 'WebSocket';
      case 'Relay':
        return 'Relay';
      case 'TCP Relay':
      case 'TCP relay':
        return 'TCP Relay';
      default:
        return 'unknown';
    }
  }

  static bool? _boolValue(Object? value) {
    if (value == 'true' || value == true) return true;
    if (value == 'false' || value == false) return false;
    return null;
  }

  static int? _positiveInt(Object? value) {
    if (value is! String || !RegExp(r'^[0-9]{1,9}$').hasMatch(value)) {
      return null;
    }
    final parsed = int.tryParse(value);
    // Native delay and bitrate start at zero before measurement; zero does
    // not prove an instantaneous zero-latency link or a measured bitrate.
    return parsed != null && parsed > 0 ? parsed : null;
  }

  static double? _parseRate(Object? value) {
    if (value is! String) return null;
    // Native ios/windows/mac/android quality event formats bytes/sec divided
    // by 1024 as "12.34kB/s". Preserve binary unit, not line-rate capacity.
    final match =
        RegExp(r'^([0-9]{1,9}(?:\.[0-9]{1,2})?)kB/s$').firstMatch(value);
    final parsed = match == null ? null : double.tryParse(match.group(1)!);
    return parsed != null && parsed.isFinite ? parsed : null;
  }

  void _clearSamples() {
    _rttMs = null;
    _receiveKib = null;
    _bitrateKbps = null;
    _receiveAt = null;
    _rttAt = null;
    _bitrateAt = null;
  }

  void _clearLink() {
    _transport = 'unknown';
    _direct = null;
    _encrypted = null;
    _clearSamples();
  }

  void beginConnection() {
    _state = 'connecting';
    _clearLink();
    _failureReason = 'connection_not_established';
    _connectionError = 'not_reported';
    notifyListeners();
  }

  void markDisconnected() {
    _state = 'disconnected';
    _clearLink();
    if (_failureReason == 'direct_selected' || _failureReason == 'not_reported') {
      _failureReason = 'connection_not_established';
    }
    notifyListeners();
  }

  /// Read the authoritative session event, not enabled network switches.
  /// Invalid/missing booleans stay unknown; never coerce them to false.
  void recordConnectionReady(Map<String, dynamic> event) {
    final secure = _boolValue(event['secure']);
    final direct = _boolValue(event['direct']);
    // A later selected-path event resets samples, e.g. an eventual ZZLink
    // switch, so an old relay RTT isn't labelled as a new direct RTT.
    _clearSamples();
    _state = 'connected';
    _transport = _transportLabel(event['stream_type']);
    _direct = direct;
    _encrypted = secure;
    _failureReason = direct == true ? 'direct_selected' : 'not_reported';
    _connectionError = 'not_reported';
    notifyListeners();
  }

  /// Only exact native messages are classified. Do not serialize the text.
  void recordConnectionError(Map<String, dynamic> event) {
    if (event['title'] != 'Connection Error') return;
    final type = event['type'];
    if (type != 'error' && type != 'relay-hint' && type != 'relay-hint2') {
      return;
    }
    final String failure;
    final String code;
    if (type == 'relay-hint' || type == 'relay-hint2') {
      // Native emits relay-hint only when the direct connection was
      // interrupted. This does not determine NAT type or the root cause.
      failure = 'direct_transport_interrupted';
      code = 'direct_transport_interrupted';
    } else {
      switch (event['text']) {
        case 'Failed to make direct connection to remote desktop':
        case 'Failed to make direct connection to remote desktop: Please try later':
        case 'No direct transport available':
          code = 'direct_attempt_failed';
          failure = 'direct_attempt_failed';
          break;
        case 'Remote desktop is offline':
          code = 'offline';
          failure = 'connection_not_established';
          break;
        case 'Timeout':
          code = 'timeout';
          failure = 'connection_not_established';
          break;
        case 'ID does not exist':
          code = 'identity_not_found';
          failure = 'connection_not_established';
          break;
        case 'Key mismatch':
          code = 'key_mismatch';
          failure = 'connection_not_established';
          break;
        default:
          code = 'not_reported';
          failure = 'connection_not_established';
          break;
      }
    }
    _state = 'disconnected';
    _clearLink();
    _failureReason = failure;
    _connectionError = code;
    notifyListeners();
  }

  void recordQualityStatus(Map<String, dynamic> event) {
    if (_state != 'connected') return;
    final now = _now();
    var changed = false;
    final rate = _parseRate(event['speed']);
    if (rate != null) {
      _receiveKib = rate;
      _receiveAt = now;
      changed = true;
    }
    final delay = _positiveInt(event['delay']);
    if (delay != null) {
      _rttMs = delay;
      _rttAt = now;
      changed = true;
    }
    final bitrate = _positiveInt(event['target_bitrate']);
    if (bitrate != null) {
      _bitrateKbps = bitrate;
      _bitrateAt = now;
      changed = true;
    }
    if (changed) notifyListeners();
  }

  int? _age(Duration? at, Duration now) {
    if (at == null || now < at) return null;
    return (now - at).inMilliseconds;
  }

  bool _fresh(int? age) => age != null && age <= freshness.inMilliseconds;

  ConnectionDiagnosticsSnapshot get snapshot {
    final now = _now();
    final receiveAge = _age(_receiveAt, now);
    final rttAge = _age(_rttAt, now);
    return ConnectionDiagnosticsSnapshot._(
      connectionState: _state,
      transport: _transport,
      direct: _direct,
      encrypted: _encrypted,
      applicationRttMs: _fresh(rttAge) ? _rttMs : null,
      receiveKibPerSecond: _fresh(receiveAge) ? _receiveKib : null,
      targetBitrateKbps: _fresh(_age(_bitrateAt, now)) ? _bitrateKbps : null,
      receiveSampleAgeMs: receiveAge,
      rttSampleAgeMs: rttAge,
      directFailureReason: _failureReason,
      connectionError: _connectionError,
    );
  }
}
