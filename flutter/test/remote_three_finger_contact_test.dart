import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:zzdesk/common/widgets/gestures.dart';

class _Events {
  final wheel = <double>[];
  int threeStarts = 0, threeEnds = 0;
  int oneStarts = 0, oneEnds = 0, twoStarts = 0, twoEnds = 0;
  int rightClicks = 0, holds = 0, taps = 0;
  double get travel => wheel.fold(0.0, (a, b) => a + b);
}

Future<_Events> fixture(WidgetTester tester) async {
  final events = _Events();
  await tester.pumpWidget(RawGestureDetector(
    gestures: <Type, GestureRecognizerFactory>{
      TapGestureRecognizer:
          GestureRecognizerFactoryWithHandlers<TapGestureRecognizer>(
              TapGestureRecognizer.new,
              (g) => g.onTap = () {
                    events.taps++;
                  }),
      DoubleTapGestureRecognizer:
          GestureRecognizerFactoryWithHandlers<DoubleTapGestureRecognizer>(
              DoubleTapGestureRecognizer.new,
              (g) => g.onDoubleTap = () {
                    events.taps++;
                  }),
      LongPressGestureRecognizer:
          GestureRecognizerFactoryWithHandlers<LongPressGestureRecognizer>(
              LongPressGestureRecognizer.new,
              (g) => g.onLongPress = () {
                    events.holds++;
                  }),
      HoldTapMoveGestureRecognizer:
          GestureRecognizerFactoryWithHandlers<HoldTapMoveGestureRecognizer>(
              HoldTapMoveGestureRecognizer.new,
              (g) => g.onHoldDragStart = (_) {
                    events.holds++;
                  }),
      DoubleFinerTapGestureRecognizer:
          GestureRecognizerFactoryWithHandlers<DoubleFinerTapGestureRecognizer>(
              DoubleFinerTapGestureRecognizer.new,
              (g) => g.onDoubleFinerTap = (_) {
                    events.rightClicks++;
                  }),
      CustomTouchGestureRecognizer:
          GestureRecognizerFactoryWithHandlers<CustomTouchGestureRecognizer>(
              CustomTouchGestureRecognizer.new, (g) {
        g.onOneFingerPanStart = (_) {
          events.oneStarts++;
        };
        g.onOneFingerPanEnd = (_) {
          events.oneEnds++;
        };
        g.onTwoFingerScaleStart = (_) {
          events.twoStarts++;
        };
        g.onTwoFingerScaleEnd = (_) {
          events.twoEnds++;
        };
        g.onThreeFingerVerticalDragStart = (_) {
          events.threeStarts++;
        };
        g.onThreeFingerVerticalDragUpdate = (d) {
          expect(d.delta.dx, 0.0);
          events.wheel.add(d.delta.dy);
        };
        g.onThreeFingerVerticalDragEnd = (_) {
          events.threeEnds++;
        };
      }),
    },
    child: const ColoredBox(color: Colors.black),
  ));
  return events;
}

Future<List<TestGesture>> group(WidgetTester tester, {int stagger = 0}) async {
  final one = await tester.startGesture(const Offset(100, 120));
  await tester.pump(Duration(milliseconds: stagger));
  if (stagger > 0) await one.moveBy(const Offset(0, 1));
  final two = await tester.startGesture(const Offset(145, 120));
  await tester.pump(Duration(milliseconds: stagger));
  if (stagger > 0) {
    await one.moveBy(const Offset(0, 1));
    await two.moveBy(const Offset(0, 1));
  }
  final three = await tester.startGesture(const Offset(190, 120));
  return [one, two, three];
}

Future<void> move(
    WidgetTester tester, List<TestGesture> fingers, Offset delta) async {
  for (final pointer in fingers) {
    await pointer.moveBy(delta);
  }
  await tester.pump(const Duration(milliseconds: 8));
}

Future<void> lift(WidgetTester tester, List<TestGesture> fingers) async {
  for (final pointer in fingers.reversed) {
    await pointer.up();
  }
  await tester.pump(const Duration(milliseconds: 400));
}

void main() {
  for (final dpr in [1.0, 2.0, 3.0, 4.0]) {
    for (final stagger in [0, 15, 35, 80]) {
      for (final direction in [-1, 1]) {
        testWidgets('short 9dp wheel stagger=$stagger DPR=$dpr dir=$direction',
            (tester) async {
          tester.view.devicePixelRatio = dpr;
          tester.view.physicalSize = Size(420 * dpr, 600 * dpr);
          addTearDown(tester.view.reset);
          final e = await fixture(tester);
          final f = await group(tester, stagger: stagger);
          expect(e.wheel, isEmpty);
          for (var i = 0; i < 3; i++) {
            await move(tester, f, Offset(0, direction * 3.0));
          }
          expect(e.travel, closeTo(direction * 9.0, .001));
          expect(e.threeStarts, 1);
          expect(e.oneStarts, 0);
          expect(e.twoStarts, 0);
          await lift(tester, f);
          expect(e.threeEnds, 1);
          expect(e.rightClicks, 0);
          expect(e.holds, 0);
          expect(e.taps, 0);
          expect(tester.takeException(), isNull);
        });
      }
    }
  }
  testWidgets(
      'horizontal and partial release never sends wheel or accidental right click',
      (tester) async {
    final e = await fixture(tester);
    final f = await group(tester, stagger: 20);
    await move(tester, f, const Offset(9, 2));
    await move(tester, f, const Offset(18, 3));
    expect(e.wheel, isEmpty);
    await f[0].up();
    await f[1].up();
    await tester.pump(const Duration(milliseconds: 400));
    expect(e.rightClicks, 0);
    expect(e.oneStarts, 0);
    expect(e.twoStarts, 0);
    await f[2].up();
    await tester.pump(const Duration(milliseconds: 400));
    expect(e.threeStarts, 0);
    expect(e.threeEnds, 0);
    expect(tester.takeException(), isNull);
  });
  testWidgets(
      'fourth finger and partial restart remain suppressed; fresh triples recover',
      (tester) async {
    final e = await fixture(tester);
    final f = await group(tester);
    await move(tester, f, const Offset(0, 10));
    expect(e.travel, closeTo(10, .001));
    final fourth = await tester.startGesture(const Offset(230, 120));
    await move(tester, [...f, fourth], const Offset(0, 20));
    await fourth.up();
    await move(tester, f, const Offset(0, 20));
    expect(e.travel, closeTo(10, .001));
    expect(e.threeEnds, 1);
    await lift(tester, f);
    final fresh = await group(tester);
    await move(tester, fresh, const Offset(0, -10));
    expect(e.travel, closeTo(0, .001));
    await lift(tester, fresh);
    expect(e.threeStarts, 2);
    expect(e.threeEnds, 2);
    expect(e.rightClicks, 0);
  });
  testWidgets(
      'active one and two end once before third, cancellation resets next',
      (tester) async {
    final e = await fixture(tester);
    final a = await tester.startGesture(const Offset(100, 120));
    await move(tester, [a], const Offset(0, 40));
    await move(tester, [a], const Offset(0, 20));
    expect(e.oneStarts, 1);
    final b = await tester.startGesture(const Offset(145, 120));
    await move(tester, [a, b], const Offset(0, 30));
    expect(e.oneEnds, 1);
    expect(e.twoStarts, 1);
    final c = await tester.startGesture(const Offset(190, 120));
    expect(e.twoEnds, 1);
    await move(tester, [a, b, c], const Offset(0, 10));
    expect(e.threeStarts, 1);
    await c.cancel();
    expect(e.threeEnds, 1);
    await move(tester, [a, b], const Offset(0, 25));
    expect(e.travel, closeTo(10, .001));
    await lift(tester, [a, b]);
    final fresh = await group(tester);
    await move(tester, fresh, const Offset(0, -10));
    expect(e.travel, closeTo(0, .001));
    await lift(tester, fresh);
    expect(e.threeStarts, 2);
    expect(e.threeEnds, 2);
    expect(e.oneEnds, 1);
    expect(e.twoEnds, 1);
    expect(tester.takeException(), isNull);
  });
  testWidgets('rapid fresh triples have no stale gesture arena or right click',
      (tester) async {
    final e = await fixture(tester);
    for (var i = 0; i < 10; i++) {
      final direction = i.isEven ? 1.0 : -1.0;
      final before = e.travel;
      final f = await group(tester, stagger: 5);
      expect(e.travel, before);
      for (var j = 0; j < 3; j++) {
        await move(tester, f, Offset(0, direction * 3));
      }
      expect(e.travel - before, closeTo(direction * 9, .001));
      for (final pointer in f.reversed) {
        await pointer.up();
      }
      await tester.pump(const Duration(milliseconds: 8));
      expect(e.threeStarts, i + 1);
      expect(e.threeEnds, i + 1);
    }
    await tester.pump(const Duration(milliseconds: 400));
    expect(e.rightClicks, 0);
    expect(e.holds, 0);
    expect(e.taps, 0);
    expect(tester.takeException(), isNull);
  });
}
