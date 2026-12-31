import 'dart:async';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:zzdesk/common/gamepad_session.dart';

class _Platform extends GamepadPlatformApi {
  int polls = 0;
  int stops = 0;
  final rumbleCalls = <List<int>>[];
  Completer<Uint8List?>? pending;
  Uint8List? result = Uint8List(49);

  @override
  Future<Uint8List?> poll() async {
    polls++;
    final wait = pending;
    if (wait != null) {
      pending = null;
      return wait.future;
    }
    return result;
  }

  @override
  Future<void> stop() async {
    stops++;
  }

  @override
  Future<bool> rumble(int slot, int low, int high, int durationMs) async {
    rumbleCalls.add([slot, low, high, durationMs]);
    return true;
  }
}

void main() {
  testWidgets('foreground lease limits platform polling to one flight',
      (tester) async {
    final platform = _Platform();
    final wire = <String>[];
    final focus = <bool>[];
    final blocked = Completer<Uint8List?>();
    platform.pending = blocked;
    final session = GamepadForwardingSession(
      publishFocus: (value) async => focus.add(value),
      publishState: (value) async => wire.add(value),
      platform: platform,
    );
    await tester.pump(const Duration(milliseconds: 120));
    expect(platform.polls, 0);
    session.update(true);
    await tester.pump();
    expect(focus, [true]);
    expect(platform.polls, 1);
    await tester.pump(const Duration(milliseconds: 120));
    expect(platform.polls, 1);
    session.update(false);
    await tester.pump();
    expect(focus, [true, false]);
    expect(platform.stops, greaterThanOrEqualTo(1));
    blocked.complete(Uint8List(49));
    await tester.pump();
    expect(wire, isEmpty, reason: 'late poll must never send stale input');
    expect(platform.stops, greaterThanOrEqualTo(2));

    // A fresh opt-in sends only a validated fixed-size state.
    session.update(true);
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 24));
    expect(wire, isNotEmpty);
    expect(wire.every((entry) => entry.length == 98), isTrue);
    session.close();
    await tester.pump();
    final closedPolls = platform.polls;
    session.update(true);
    await tester.pump(const Duration(milliseconds: 120));
    expect(platform.polls, closedPolls);
    expect(focus.last, false);
  });

  testWidgets('an in-flight local lease must finish before capture starts',
      (tester) async {
    final platform = _Platform();
    final pendingFocus = Completer<void>();
    final statuses = <bool>[];
    final session = GamepadForwardingSession(
      publishFocus: (active) async {
        statuses.add(active);
        if (statuses.length == 1) await pendingFocus.future;
      },
      publishState: (_) async => fail('stale input forwarded'),
      platform: platform,
    );
    session.update(true);
    await tester.pump(const Duration(milliseconds: 24));
    expect(platform.polls, 0);
    session.update(false);
    pendingFocus.complete();
    await tester.pump();
    expect(platform.polls, 0);
    expect(statuses, [true, false]);
    session.close();
    await tester.pump();
  });

  testWidgets('refocus cannot overtake a pending previous state FFI',
      (tester) async {
    final platform = _Platform();
    final pendingState = Completer<void>();
    final statuses = <bool>[];
    var calls = 0;
    final session = GamepadForwardingSession(
      publishFocus: (active) async => statuses.add(active),
      publishState: (_) async {
        calls++;
        if (calls == 1) await pendingState.future;
      },
      platform: platform,
    );
    session.update(true);
    await tester.pump();
    expect(calls, 1);
    session.update(false);
    session.update(true);
    await tester.pump();
    expect(statuses, [true, false]);
    pendingState.complete();
    await tester.pump();
    expect(statuses, [true, false, true]);
    session.close();
    await tester.pump();
  });

  testWidgets('rechecks the real UI focus after an awaited native poll',
      (tester) async {
    final platform = _Platform();
    final blockingPoll = Completer<Uint8List?>();
    platform.pending = blockingPoll;
    var focused = true;
    final focus = <bool>[];
    final session = GamepadForwardingSession(
      publishFocus: (active) async => focus.add(active),
      publishState: (_) async =>
          fail('input published after dialog took focus'),
      platform: platform,
      stillFocused: () => focused,
    );
    session.update(true);
    await tester.pump();
    expect(platform.polls, 1);
    // The UI state changed between 100ms lease heartbeats.
    focused = false;
    blockingPoll.complete(Uint8List(49));
    await tester.pump();
    expect(focus, [true, false]);
    expect(platform.stops, greaterThanOrEqualTo(1));
    session.close();
    await tester.pump();
  });

  testWidgets('rejects malformed native states and nonforeground vibration',
      (tester) async {
    final platform = _Platform()..result = Uint8List(48);
    final wire = <String>[];
    final session = GamepadForwardingSession(
      publishFocus: (_) async {},
      publishState: (value) async => wire.add(value),
      platform: platform,
    );
    final valid = {
      'slot': '3',
      'low': '100',
      'high': '65535',
      'durationMs': '500',
    };
    session.handleRumble(valid);
    expect(platform.rumbleCalls, isEmpty);
    session.update(true);
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 24));
    expect(wire, isEmpty);
    platform.result = Uint8List(49)..[0] = 0x80;
    await tester.pump(const Duration(milliseconds: 24));
    expect(wire, isEmpty);
    session.handleRumble({...valid, 'slot': '4'});
    session.handleRumble({...valid, 'durationMs': '501'});
    session.handleRumble({...valid, 'low': '-1'});
    session.handleRumble({...valid, 'high': '65536'});
    expect(platform.rumbleCalls, isEmpty);
    session.handleRumble(valid);
    await tester.pump();
    expect(platform.rumbleCalls, [
      [3, 100, 65535, 500]
    ]);
    session.update(false);
    session.handleRumble(valid);
    await tester.pump();
    expect(platform.rumbleCalls, hasLength(1));
    session.close();
    await tester.pump();
  });
}
