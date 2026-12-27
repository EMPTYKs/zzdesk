import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:zzdesk/common.dart' show isMobile;
import 'package:zzdesk/common/widgets/gestures.dart';
import 'package:zzdesk/common/widgets/remote_input.dart';
import 'package:zzdesk/models/input_model.dart';
import 'package:zzdesk/models/model.dart';

class _WheelInput extends Fake implements InputModel {
  final wheel = <int>[];
  @override
  Future<void> scroll(int y) async => wheel.add(y);
  @override
  bool get keyboardPerm => true;
  @override
  bool get isViewCamera => false;
  @override
  Future<void> sendMouse(String type, MouseButtons button) async {}
}

class _Peer extends Fake implements FfiModel {
  _Peer(this.isPeerAndroid);
  @override
  final bool isPeerAndroid;
  @override
  bool get touchMode => true;
  @override
  bool get isPeerMobile => isPeerAndroid;
}

class _WheelCursor extends Fake implements CursorModel {
  @override
  bool isInRemoteRect(Offset offset) => false;
  @override
  Future<bool> move(double x, double y) async => false;
}

class _WheelFfi extends Fake implements FFI {
  _WheelFfi(bool android) : ffiModel = _Peer(android);
  @override
  final _Peer ffiModel;
  @override
  final _WheelInput inputModel = _WheelInput();
  @override
  final cursorModel = _WheelCursor();
}

Future<List<TestGesture>> fingers(WidgetTester tester) async => [
      await tester.startGesture(const Offset(110, 130), pointer: 11),
      await tester.startGesture(const Offset(150, 130), pointer: 12),
      await tester.startGesture(const Offset(190, 130), pointer: 13),
    ];
Future<void> moveAll(
    WidgetTester tester, List<TestGesture> fingers, double dy) async {
  for (final g in fingers) {
    await g.moveBy(Offset(0, dy));
  }
  await tester.pump(const Duration(milliseconds: 16));
}

void main() {
  testWidgets('real remote touch wheel preserves fast down and up travel',
      (tester) async {
    final wasMobile = isMobile;
    isMobile = true;
    addTearDown(() => isMobile = wasMobile);
    final ffi = _WheelFfi(false);
    await tester.pumpWidget(RawTouchGestureDetectorRegion(
        ffi: ffi, child: const ColoredBox(color: Colors.black)));
    final down = await fingers(tester);
    for (var i = 0; i < 4; i++) {
      await moveAll(tester, down, 24);
    }
    final downNotches = ffi.inputModel.wheel.fold<int>(0, (a, b) => a + b);
    // Less than 24 notches is expected for the recognizer's initial touch slop;
    // one-notch-per-update truncation must not discard most of a fast swipe.
    expect(downNotches, greaterThan(15));
    expect(ffi.inputModel.wheel.every((v) => v > 0), isTrue);
    for (final f in down) {
      await f.up();
    }
    ffi.inputModel.wheel.clear();
    final up = await fingers(tester);
    for (var i = 0; i < 4; i++) {
      await moveAll(tester, up, -24);
    }
    expect(ffi.inputModel.wheel.fold<int>(0, (a, b) => a + b), lessThan(-15));
    expect(ffi.inputModel.wheel.every((v) => v < 0), isTrue);
    for (final f in up) {
      await f.up();
    }
    await tester.pump(const Duration(milliseconds: 400));
    expect(tester.takeException(), isNull);
  });
  testWidgets(
      'three finger release suppresses remaining contacts, fresh drag recovers',
      (tester) async {
    final wheel = <double>[];
    var one = 0, two = 0;
    await tester.pumpWidget(RawGestureDetector(
      gestures: <Type, GestureRecognizerFactory>{
        CustomTouchGestureRecognizer:
            GestureRecognizerFactoryWithHandlers<CustomTouchGestureRecognizer>(
          CustomTouchGestureRecognizer.new,
          (g) {
            g.onThreeFingerVerticalDragUpdate = (d) => wheel.add(d.delta.dy);
            g.onOneFingerPanUpdate = (_) {
              one++;
            };
            g.onTwoFingerScaleUpdate = (_) {
              two++;
            };
          },
        ),
      },
      child: const ColoredBox(color: Colors.black),
    ));
    final group = await fingers(tester);
    for (var i = 0; i < 3; i++) {
      await moveAll(tester, group, 20);
    }
    expect(wheel, isNotEmpty);
    await group[2].up();
    final before = wheel.length;
    for (var i = 0; i < 3; i++) {
      await moveAll(tester, group.take(2).toList(), 20);
    }
    expect(wheel.length, before,
        reason: 'partial release must not produce wheel jumps');
    expect(one, 0);
    expect(two, 0);
    await group[0].up();
    await group[1].up();
    final fresh = await tester.startGesture(const Offset(150, 250));
    await fresh.moveBy(const Offset(0, -50));
    await fresh.moveBy(const Offset(0, -20));
    expect(one, greaterThan(0),
        reason:
            'a new one-finger drag must no longer inherit three-finger debounce');
    await fresh.up();
    await tester.pump(const Duration(milliseconds: 400));
    expect(tester.takeException(), isNull);
  });
  testWidgets('Android peer remains excluded from desktop wheel gesture',
      (tester) async {
    final old = isMobile;
    isMobile = true;
    addTearDown(() => isMobile = old);
    final ffi = _WheelFfi(true);
    await tester.pumpWidget(RawTouchGestureDetectorRegion(
        ffi: ffi, child: const ColoredBox(color: Colors.black)));
    final group = await fingers(tester);
    for (var i = 0; i < 3; i++) {
      await moveAll(tester, group, 20);
    }
    for (final f in group) {
      await f.up();
    }
    await tester.pump(const Duration(milliseconds: 400));
    expect(ffi.inputModel.wheel, isEmpty);
    expect(tester.takeException(), isNull);
  });

  testWidgets('orientation refresh coalesces re-entries and cancels on close',
      (tester) async {
    final updates = <Orientation>[];
    final change = RemoteOrientationChange();
    for (var i = 0; i < 10; i++) {
      change.update(
          Orientation.portrait, () => updates.add(Orientation.portrait));
    }
    await tester.pump(const Duration(milliseconds: 199));
    expect(updates, isEmpty);
    await tester.pump(const Duration(milliseconds: 1));
    expect(updates, [Orientation.portrait]);
    change.update(
        Orientation.landscape, () => updates.add(Orientation.landscape));
    await tester.pump(const Duration(milliseconds: 100));
    change.update(
        Orientation.portrait, () => updates.add(Orientation.portrait));
    await tester.pump(const Duration(milliseconds: 200));
    expect(updates, [Orientation.portrait, Orientation.portrait]);
    change.update(
        Orientation.landscape, () => updates.add(Orientation.landscape));
    change.dispose();
    await tester.pump(const Duration(milliseconds: 250));
    expect(updates, [Orientation.portrait, Orientation.portrait]);
  });

  testWidgets(
      'existing one and two-finger end callbacks survive third contact; fourth never wheels',
      (tester) async {
    var startOne = 0, endOne = 0, startTwo = 0, endTwo = 0, wheel = 0;
    await tester.pumpWidget(RawGestureDetector(
      gestures: <Type, GestureRecognizerFactory>{
        CustomTouchGestureRecognizer:
            GestureRecognizerFactoryWithHandlers<CustomTouchGestureRecognizer>(
                CustomTouchGestureRecognizer.new, (g) {
          g.onOneFingerPanStart = (_) {
            startOne++;
          };
          g.onOneFingerPanEnd = (_) {
            endOne++;
          };
          g.onTwoFingerScaleStart = (_) {
            startTwo++;
          };
          g.onTwoFingerScaleEnd = (_) {
            endTwo++;
          };
          g.onThreeFingerVerticalDragUpdate = (_) {
            wheel++;
          };
        }),
      },
      child: const ColoredBox(color: Colors.black),
    ));
    final one = await tester.startGesture(const Offset(100, 100), pointer: 21);
    await one.moveBy(const Offset(0, 60));
    await one.moveBy(const Offset(0, 20));
    expect(startOne, 1);
    final two = await tester.startGesture(const Offset(150, 120), pointer: 22);
    await moveAll(tester, [one, two], 40);
    expect(endOne, 1);
    expect(startTwo, 1);
    final three =
        await tester.startGesture(const Offset(200, 150), pointer: 23);
    await moveAll(tester, [one, two, three], 24);
    expect(endTwo, 1);
    expect(wheel, greaterThan(0));
    final four = await tester.startGesture(const Offset(240, 170), pointer: 24);
    final before = wheel;
    await moveAll(tester, [one, two, three, four], 24);
    expect(wheel, before);
    await four.up();
    await three.up();
    await two.up();
    await one.up();
    final a = await tester.startGesture(const Offset(100, 100), pointer: 31);
    final b = await tester.startGesture(const Offset(150, 100), pointer: 32);
    await moveAll(tester, [a, b], 30);
    await moveAll(tester, [a, b], 30);
    expect(startTwo, 2);
    await b.up();
    await a.up();
    await tester.pump(const Duration(milliseconds: 400));
    expect(tester.takeException(), isNull);
  });
}
