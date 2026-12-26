import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:zzdesk/common.dart';

void main() {
  for (final dark in [false, true]) {
    test('brand chrome is flat and subtle in ${dark ? 'dark' : 'light'}', () {
      final theme = dark ? MyTheme.darkTheme : MyTheme.lightTheme;
      for (final style in [
        theme.elevatedButtonTheme.style!,
        theme.outlinedButtonTheme.style!,
        theme.textButtonTheme.style!
      ]) {
        for (final state in [
          <MaterialState>{},
          {MaterialState.hovered},
          {MaterialState.pressed},
          {MaterialState.focused},
          {MaterialState.disabled}
        ]) {
          expect(style.elevation!.resolve(state), 0);
          expect(style.shadowColor!.resolve(state), Colors.transparent);
          expect(style.surfaceTintColor!.resolve(state), Colors.transparent);
          expect(style.overlayColor!.resolve(state)!.opacity,
              lessThanOrEqualTo(0.2));
        }
        expect(style.overlayColor!.resolve({MaterialState.focused})!.opacity,
            greaterThan(0.05));
        expect(style.overlayColor!.resolve({MaterialState.disabled}),
            Colors.transparent);
      }
      expect(theme.dialogTheme.elevation, 3);
      expect(theme.dialogTheme.shadowColor!.opacity, lessThanOrEqualTo(0.26));
      expect(theme.dialogTheme.surfaceTintColor, Colors.transparent);
      expect(theme.popupMenuTheme.elevation, 3);
      expect(theme.popupMenuTheme.surfaceTintColor, Colors.transparent);
      expect(
          MyTheme.brandButtonStates(const ButtonStyle(), reduceMotion: true)
              .animationDuration,
          Duration.zero);
    });
  }
}
