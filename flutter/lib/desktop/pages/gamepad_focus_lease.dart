// Gamepad input is independent of the keyboard-grab implementation.
bool gamepadFocusAllowed({
  required bool requested,
  required bool windowFocused,
  required bool minimized,
  required bool selectedTab,
  required bool overlayBlocked,
  required bool canvasFocused,
  required bool peerReady,
  required bool keyboardAllowed,
  required bool viewOnly,
}) =>
    requested &&
    windowFocused &&
    !minimized &&
    selectedTab &&
    !overlayBlocked &&
    canvasFocused &&
    peerReady &&
    keyboardAllowed &&
    !viewOnly;

/// A fresh, strictly window-specific observation. An in-flight result from
/// before a blur/minimize/toggle cannot grant a new foreground lease.
class GamepadForegroundProbe {
  GamepadForegroundProbe(this._read);
  final Future<bool> Function() _read;
  final Stopwatch _clock = Stopwatch()..start();
  int _generation = 0;
  int? _confirmedMs;
  bool _busy = false;

  bool get confirmed => _confirmedMs != null &&
      _clock.elapsedMilliseconds - _confirmedMs! < 200;

  void invalidate() {
    _generation++;
    _confirmedMs = null;
  }

  // Null means coalesced or invalidated by a newer local event.
  Future<bool?> refresh() async {
    if (_busy) return null;
    _busy = true;
    final generation = _generation;
    try {
      final value = await _read();
      if (generation != _generation) return null;
      _confirmedMs = value ? _clock.elapsedMilliseconds : null;
      return value;
    } catch (_) {
      if (generation != _generation) return null;
      _confirmedMs = null;
      return false;
    } finally {
      _busy = false;
    }
  }
}

/// Renews a short-lived native lease without ever accumulating async FFI calls.
/// A close/focus loss behind an in-flight renewal is always sent next.
class GamepadFocusPublisher {
  GamepadFocusPublisher(this._send);
  final Future<void> Function(bool active) _send;
  bool _desired = false;
  bool _attempted = false;
  bool _renew = false;
  bool _releasePending = false;
  bool _busy = false;
  bool _closed = false;

  void update(bool active) {
    if (_closed) return;
    if (!active && (_desired || _attempted)) _releasePending = true;
    _desired = active;
    _renew = active;
    _drain();
  }

  void close() {
    _closed = true;
    if (_desired || _attempted) _releasePending = true;
    _desired = false;
    _renew = false;
    _drain();
  }

  Future<void> _drain() async {
    if (_busy) return;
    _busy = true;
    try {
      while (
          _releasePending || _desired != _attempted || (_desired && _renew)) {
        // Keep a neutral/release boundary even if focus returns before a
        // previous positive renewal completes.
        final active = !_releasePending && _desired;
        _releasePending = false;
        _attempted = active;
        if (active) _renew = false;
        // Even a failed send is treated as an attempt: next focus loss sends
        // false. A native expiry also guarantees release if the UI is frozen.
        try {
          await _send(active);
        } catch (_) {
          // A failed release must not be followed by reactivation in the
          // same drain. The next heartbeat retries, or native expiry wins.
          if (!active) {
            _releasePending = true;
            return;
          }
          // Native receiver's watchdog is the final fail-closed guard.
        }
      }
    } finally {
      _busy = false;
    }
  }
}
