import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

/// Normal mobile pages keep their system status information visible and
/// integrate the status bar with the existing AppBar surface.
ThemeData mobileChromeTheme(ThemeData base) {
  final dark = base.brightness == Brightness.dark;
  return base.copyWith(
    appBarTheme: base.appBarTheme.copyWith(
      systemOverlayStyle: SystemUiOverlayStyle(
        statusBarColor: Colors.transparent,
        statusBarIconBrightness: dark ? Brightness.light : Brightness.dark,
        statusBarBrightness: dark ? Brightness.dark : Brightness.light,
      ),
    ),
  );
}

/// Retain normal scrolling, keyboard/trackpad input and scrollbars while
/// removing the decorative glow, stretch and bounce at the two bounds.
final ScrollBehavior mobileContentScrollBehavior =
    const MaterialScrollBehavior().copyWith(
  overscroll: false,
  physics: const ClampingScrollPhysics(
    parent: RangeMaintainingScrollPhysics(),
  ),
);

/// Restore normal system chrome only when leaving an active remote session.
/// Active remote full-screen and keyboard modes retain their existing policy.
Future<void> restoreMobileSystemBars({required bool android}) =>
    SystemChrome.setEnabledSystemUIMode(
      android ? SystemUiMode.edgeToEdge : SystemUiMode.manual,
      overlays: android ? null : SystemUiOverlay.values,
    );

/// Interactive remote canvas, camera and terminal keep their original text
/// coordinate/layout policy. Ordinary navigation and settings use the system
/// reading size, so an accessible size is not silently lost globally.
Widget mobileSessionTextScale(BuildContext context, Widget child) => MediaQuery(
      data: MediaQuery.of(context).copyWith(
        textScaler: TextScaler.linear(1.0),
      ),
      child: child,
    );

/// Keep the normal toolbar exactly as before at default reading size. For
/// larger system text, give detail-page titles room for two lines without
/// consuming the entire preview on short landscape windows.
double mobileToolbarHeight(BuildContext context) {
  final media = MediaQuery.of(context);
  final fontSize = Theme.of(context).textTheme.titleLarge?.fontSize ?? 20;
  final scaled = media.textScaler.scale(fontSize);
  if (scaled <= fontSize * 1.2) return kToolbarHeight;
  final desired = scaled * 2.4 + 8;
  return desired
      .clamp(kToolbarHeight,
          (media.size.height * 0.32).clamp(kToolbarHeight, 160.0))
      .toDouble();
}

Widget mobileToolbarTitle(BuildContext context, String title) =>
    mobileToolbarHeight(context) > kToolbarHeight
        ? Text(title, maxLines: 2, overflow: TextOverflow.ellipsis)
        : Text(title);
