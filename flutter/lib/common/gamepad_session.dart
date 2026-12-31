import 'dart:async';
import 'dart:typed_data';

import 'package:flutter/services.dart';

import '../desktop/pages/gamepad_focus_lease.dart';

/// Implemented by the native GameController/InputDevice platform adapters.
/// No USB permission or background input capture is requested.
class GamepadPlatformApi {
  const GamepadPlatformApi();
  static const _channel = MethodChannel('zzdesk/gamepad');

  Future<Uint8List?> poll() => _channel.invokeMethod<Uint8List>('poll');
  Future<void> stop() async {
    await _channel.invokeMethod<void>('stop');
  }

  Future<bool> rumble(int slot, int low, int high, int durationMs) async =>
      await _channel.invokeMethod<bool>('rumble', {
        'slot': slot,
        'low': low,
        'high': high,
        'durationMs': durationMs,
      }) ??
      false;
}

/// Local authenticated-session UI gate. Native Windows input keeps its
/// existing polling; Apple/Android adapters only poll after a positive lease.
/// At most one platform poll/FFI state publication is outstanding.
class GamepadForwardingSession {
  GamepadForwardingSession({
    required Future<void> Function(bool) publishFocus,
    required Future<void> Function(String) publishState,
    GamepadPlatformApi? platform,
    bool Function()? stillFocused,
    this.pollInterval = const Duration(milliseconds: 12),
  })  : _publishFocus = publishFocus,
        _publishState = publishState,
        _platform = platform,
        _stillFocused = stillFocused {
    _focus = GamepadFocusPublisher(_sendFocus);
  }

  final Future<void> Function(bool) _publishFocus;
  final Future<void> Function(String) _publishState;
  final GamepadPlatformApi? _platform;
  final bool Function()? _stillFocused;
  final Duration pollInterval;
  late final GamepadFocusPublisher _focus;
  Timer? _pollTimer;
  Future<void>? _stopping;
  bool _active = false;
  bool _leaseReady = false;
  bool _polling = false;
  Completer<void>? _pollDone;
  bool _rumbling = false;
  bool _closed = false;
  int _generation = 0;
  int? _lastGrantedGeneration;

  bool get active => _active && _leaseReady && !_closed;

  bool _checkActualFocus() {
    if (!active) return false;
    if (_stillFocused?.call() == false) {
      update(false);
      return false;
    }
    return true;
  }

  void update(bool desired) {
    if (_closed) return;
    if (_active != desired) {
      _active = desired;
      _generation++;
      _leaseReady = false;
      if (!desired) _stopCapture();
    }
    _focus.update(desired);
  }

  Future<void> _sendFocus(bool value) async {
    final generation = _generation;
    if (!value) _leaseReady = false;
    // A new positive lease must not overtake a state FFI call from the old
    // focus generation. Withhold renewal if that call hangs; native expires.
    if (value && _lastGrantedGeneration != generation) {
      final pending = _pollDone;
      if (pending != null) {
        try {
          await pending.future.timeout(const Duration(milliseconds: 450));
        } on TimeoutException {
          _leaseReady = false;
          _stopCapture();
          return;
        }
      }
    }
    if (value && (!_active || _closed || generation != _generation)) return;
    try {
      await _publishFocus(value);
    } catch (_) {
      _leaseReady = false;
      _stopCapture();
      rethrow;
    }
    if (value && _active && !_closed && generation == _generation) {
      _lastGrantedGeneration = generation;
      _leaseReady = true;
      if (_platform != null && _pollTimer == null) {
        _pollTimer = Timer.periodic(pollInterval, (_) => _poll());
        unawaited(_poll());
      }
    }
  }

  Future<void> _stopPlatform() async {
    try {
      await _platform?.stop();
    } catch (_) {
      // The native adapter's foreground lease is also fail-closed.
    }
  }

  void _stopCapture() {
    _pollTimer?.cancel();
    _pollTimer = null;
    if (_platform == null || _stopping != null) return;
    final stop = _stopPlatform();
    _stopping = stop;
    unawaited(stop.whenComplete(() {
      if (identical(_stopping, stop)) _stopping = null;
    }));
  }

  Future<void> _poll() async {
    final platform = _platform;
    if (platform == null ||
        !_checkActualFocus() ||
        _polling ||
        _stopping != null) return;
    final generation = _generation;
    final done = Completer<void>();
    _pollDone = done;
    _polling = true;
    try {
      final snapshot = await platform.poll();
      if (!_checkActualFocus() || generation != _generation) {
        // Stop after a late native poll as well as when focus was lost.
        // No new native poll can run until this finally block completes.
        await _stopPlatform();
        return;
      }
      if (snapshot == null ||
          snapshot.length != 49 ||
          (snapshot.first & 0xf0) != 0) return;
      final hex =
          snapshot.map((b) => b.toRadixString(16).padLeft(2, '0')).join();
      if (_checkActualFocus() && generation == _generation) {
        await _publishState(hex);
      }
    } catch (_) {
      // Retry on the next UI lease heartbeat rather than creating a hot loop.
      _leaseReady = false;
      _stopCapture();
    } finally {
      _polling = false;
      if (identical(_pollDone, done)) _pollDone = null;
      done.complete();
    }
  }

  void handleRumble(Map<String, dynamic> event) {
    final platform = _platform;
    if (platform == null ||
        !_checkActualFocus() ||
        _rumbling ||
        _stopping != null) return;
    final slot = int.tryParse(event['slot'].toString());
    final low = int.tryParse(event['low'].toString());
    final high = int.tryParse(event['high'].toString());
    final duration = int.tryParse(event['durationMs'].toString());
    if (slot == null ||
        slot < 0 ||
        slot > 3 ||
        low == null ||
        low < 0 ||
        low > 65535 ||
        high == null ||
        high < 0 ||
        high > 65535 ||
        duration == null ||
        duration < 0 ||
        duration > 500) return;
    final generation = _generation;
    _rumbling = true;
    () async {
      try {
        if (_checkActualFocus() && generation == _generation) {
          await platform.rumble(slot, low, high, duration);
        }
      } catch (_) {
        // No feedback on devices lacking supported haptics.
      } finally {
        _rumbling = false;
      }
    }();
  }

  void close() {
    if (_closed) return;
    _closed = true;
    _active = false;
    _leaseReady = false;
    _generation++;
    _stopCapture();
    _focus.close();
  }
}
