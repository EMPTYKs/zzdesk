import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:zzdesk/desktop/pages/gamepad_focus_lease.dart';

void main() {
  test('exact foreground probe rejects results from before blur', () async {
    final delayed = Completer<bool>();
    var calls = 0;
    final probe = GamepadForegroundProbe(() {
      calls++;
      return calls == 1 ? delayed.future : Future.value(true);
    });
    final first = probe.refresh();
    expect(await probe.refresh(), isNull);
    probe.invalidate();
    delayed.complete(true);
    expect(await first, isNull);
    expect(probe.confirmed, isFalse);
    expect(await probe.refresh(), isTrue);
    expect(probe.confirmed, isTrue);
    probe.invalidate();
    expect(probe.confirmed, isFalse);
  });

  test('foreground query failure remains fail closed', () async {
    final probe = GamepadForegroundProbe(() async => throw StateError('unavailable'));
    expect(await probe.refresh(), isFalse);
    expect(probe.confirmed, isFalse);
  });

  test('requires every focus and permission condition', () {
    bool allowed({
      bool requested = true,
      bool windowFocused = true,
      bool minimized = false,
      bool selectedTab = true,
      bool overlayBlocked = false,
      bool canvasFocused = true,
      bool peerReady = true,
      bool keyboardAllowed = true,
      bool viewOnly = false,
    }) =>
        gamepadFocusAllowed(
          requested: requested,
          windowFocused: windowFocused,
          minimized: minimized,
          selectedTab: selectedTab,
          overlayBlocked: overlayBlocked,
          canvasFocused: canvasFocused,
          peerReady: peerReady,
          keyboardAllowed: keyboardAllowed,
          viewOnly: viewOnly,
        );
    expect(allowed(), isTrue);
    expect(allowed(requested: false), isFalse);
    expect(allowed(windowFocused: false), isFalse);
    expect(allowed(minimized: true), isFalse);
    expect(allowed(selectedTab: false), isFalse);
    expect(allowed(overlayBlocked: true), isFalse);
    expect(allowed(canvasFocused: false), isFalse);
    expect(allowed(peerReady: false), isFalse);
    expect(allowed(keyboardAllowed: false), isFalse);
    expect(allowed(viewOnly: true), isFalse);
  });

  test('coalesces pending heartbeat and prioritizes focus loss', () async {
    final sent = <bool>[];
    final first = Completer<void>();
    final publisher = GamepadFocusPublisher((active) async {
      sent.add(active);
      if (sent.length == 1) await first.future;
    });
    publisher.update(true);
    for (var i = 0; i < 100; i++) {
      publisher.update(true);
    }
    publisher.update(false);
    expect(sent, [true]);
    first.complete();
    await Future<void>.delayed(Duration.zero);
    expect(sent, [true, false]);
    publisher.close();
  });

  test('rapid blur then refocus preserves the release barrier', () async {
    final sent = <bool>[];
    final first = Completer<void>();
    final publisher = GamepadFocusPublisher((active) async {
      sent.add(active);
      if (sent.length == 1) await first.future;
    });
    publisher.update(true);
    publisher.update(false);
    publisher.update(true);
    first.complete();
    await Future<void>.delayed(Duration.zero);
    expect(sent, [true, false, true]);
    publisher.close();
  });

  test('close clears an outstanding renewal and is final', () async {
    final sent = <bool>[];
    final first = Completer<void>();
    final publisher = GamepadFocusPublisher((active) async {
      sent.add(active);
      if (sent.length == 1) await first.future;
    });
    publisher.update(true);
    publisher.close();
    publisher.update(true);
    first.complete();
    await Future<void>.delayed(Duration.zero);
    expect(sent, [true, false]);
  });

  test('focus loss attempts release despite failed renewal', () async {
    final sent = <bool>[];
    final publisher = GamepadFocusPublisher((active) async {
      sent.add(active);
      if (active) throw StateError('failed');
    });
    publisher.update(true);
    await Future<void>.delayed(Duration.zero);
    publisher.update(false);
    await Future<void>.delayed(Duration.zero);
    expect(sent, [true, false]);
    publisher.close();
  });
}
