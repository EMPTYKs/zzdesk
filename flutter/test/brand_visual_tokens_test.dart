import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:zzdesk/common.dart';
import 'package:zzdesk/common/widgets/app_design.dart';

void main() {
  double contrast(Color a, Color b) {
    final al = a.computeLuminance();
    final bl = b.computeLuminance();
    return al > bl ? (al + 0.05) / (bl + 0.05) : (bl + 0.05) / (al + 0.05);
  }

  test('ordinary body, secondary, actions and field boundaries stay legible',
      () {
    expect(contrast(AppColors.lightText, AppColors.lightWorkspace),
        greaterThanOrEqualTo(4.5));
    expect(contrast(AppColors.darkText, AppColors.darkWorkspace),
        greaterThanOrEqualTo(4.5));
    expect(contrast(AppColors.lightSecondary, AppColors.lightSurface),
        greaterThanOrEqualTo(4.5));
    expect(contrast(AppColors.darkSecondary, AppColors.darkSurface),
        greaterThanOrEqualTo(4.5));
    expect(contrast(Colors.white, AppColors.action), greaterThanOrEqualTo(4.5));
    expect(contrast(AppColors.darkAccent, AppColors.darkSurface),
        greaterThanOrEqualTo(4.5));
    expect(contrast(AppColors.lightInputOutline, AppColors.lightSurface),
        greaterThanOrEqualTo(3));
    expect(contrast(AppColors.darkInputOutline, AppColors.darkSurface),
        greaterThanOrEqualTo(3));
  });

  test('neutral chrome supports selected and unselected text contrast', () {
    for (final color in [
      AppColors.lightWorkspace,
      AppColors.darkWorkspace,
      AppColors.lightLine,
      AppColors.darkLine,
      AppColors.lightSelected,
      AppColors.darkSelected,
    ]) {
      expect(color.red, color.green);
      expect(color.green, color.blue);
    }
    expect(contrast(AppColors.lightText, AppColors.lightSelected),
        greaterThanOrEqualTo(4.5));
    expect(contrast(AppColors.darkText, AppColors.darkSelected),
        greaterThanOrEqualTo(4.5));
  });

  test('adaptive breakpoint boundaries are exact', () {
    expect(AppBreakpoints.classify(599.99), AppWindowSize.compact);
    expect(AppBreakpoints.classify(600), AppWindowSize.medium);
    expect(AppBreakpoints.classify(899.99), AppWindowSize.medium);
    expect(AppBreakpoints.classify(900), AppWindowSize.expanded);
    expect(AppBreakpoints.classify(1199.99), AppWindowSize.expanded);
    expect(AppBreakpoints.classify(1200), AppWindowSize.wide);
  });

  test('theme transitions preserve status and separator identity at endpoints',
      () {
    final original = ColorThemeExtension.light;
    final target = ColorThemeExtension.dark;
    final start = original.lerp(target, 0) as ColorThemeExtension;
    final end = original.lerp(target, 1) as ColorThemeExtension;
    expect([
      start.errorBannerBg?.value,
      start.me?.value,
      start.toastBg?.value,
      start.toastText?.value,
      start.divider?.value
    ], [
      original.errorBannerBg?.value,
      original.me?.value,
      original.toastBg?.value,
      original.toastText?.value,
      original.divider?.value
    ]);
    expect([
      end.errorBannerBg?.value,
      end.me?.value,
      end.toastBg?.value,
      end.toastText?.value,
      end.divider?.value
    ], [
      target.errorBannerBg?.value,
      target.me?.value,
      target.toastBg?.value,
      target.toastText?.value,
      target.divider?.value
    ]);
  });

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
