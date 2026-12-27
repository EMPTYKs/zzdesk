import 'package:flutter/material.dart';
import 'brand_icon.dart';

/// Shared design primitives for ordinary application chrome. Native window
/// controls, device identity colours and the remote canvas deliberately remain
/// independent of these tokens.
abstract final class AppColors {
  static const brand = Color(0xFF0071FF);
  static const action = Color(0xFF0062CC);
  static const lightWorkspace = Color(0xFFFAFAFA);
  static const darkWorkspace = Color(0xFF202020);
  static const lightSurface = Colors.white;
  static const darkSurface = Color(0xFF292929);
  static const lightSidebar = Color(0xFFF5F5F5);
  static const darkSidebar = Color(0xFF242424);
  static const lightLine = Color(0xFFE5E5E5);
  static const darkLine = Color(0xFF404040);
  // Form controls are more distinct than decorative section hairlines.
  static const lightInputOutline = Color(0xFF8A8A8A);
  static const darkInputOutline = Color(0xFF838383);
  static Color inputOutline(BuildContext context) =>
      isDark(context) ? darkInputOutline : lightInputOutline;

  static const lightText = Color(0xFF202020);
  static const darkText = Color(0xFFEDEDED);
  static const lightSecondary = Color(0xFF666666);
  static const darkSecondary = Color(0xFFB8B8B8);
  static const darkAccent = Color(0xFF78B8FF);
  static const lightAccent = action;
  static const lightSelected = Color(0xFFECECEC);
  static const darkSelected = Color(0xFF3A3A3A);
  static const lightError = Color(0xFFB42318);
  static const darkError = Color(0xFFFFA39C);
  static const lightWarning = Color(0xFF9A6700);
  static const darkWarning = Color(0xFFF2B84B);
  static const lightSuccess = Color(0xFF17643C);
  static const darkSuccess = Color(0xFFA8E8C2);
  static const lightMutedIndicator = Color(0xFFD8D8D8);
  static const darkMutedIndicator = Color(0xFF626262);
  static Color mutedIndicator(BuildContext context) =>
      isDark(context) ? darkMutedIndicator : lightMutedIndicator;

  static Color warning(BuildContext context) =>
      isDark(context) ? darkWarning : lightWarning;
  static Color success(BuildContext context) =>
      isDark(context) ? darkSuccess : lightSuccess;

  static bool isDark(BuildContext context) =>
      Theme.of(context).brightness == Brightness.dark;
  static Color workspace(BuildContext context) =>
      isDark(context) ? darkWorkspace : lightWorkspace;
  static Color surface(BuildContext context) =>
      isDark(context) ? darkSurface : lightSurface;
  static Color sidebar(BuildContext context) =>
      isDark(context) ? darkSidebar : lightSidebar;
  static Color separator(BuildContext context) =>
      isDark(context) ? darkLine : lightLine;
  static Color secondaryText(BuildContext context) =>
      isDark(context) ? darkSecondary : lightSecondary;
  static Color accentText(BuildContext context) =>
      isDark(context) ? darkAccent : lightAccent;
  static Color navigationInk(BuildContext context) =>
      isDark(context) ? darkText : lightText;
  static Color activeTint(BuildContext context) =>
      isDark(context) ? darkSelected : lightSelected;
}

abstract final class AppTypography {
  static const body = 14.0;
  static const caption = 12.0;
  static const title = 19.0;
  // Platform-specific system sizes are used only in ordinary Apple chrome.
  static const iosLargeTitle = 26.0;
  static const iosBody = 17.0;
  static const iosInlineTitle = 17.0;

  static const section = 16.0;
  static const lineHeight = 1.3;
  static const regular = FontWeight.w400;
  static const medium = FontWeight.w500;
}

abstract final class AppSpacing {
  static const xs = 4.0;
  static const sm = 8.0;
  static const md = 12.0;
  static const lg = 16.0;
  static const xl = 24.0;
  static const xxl = 32.0;
  static const touchAndroid = 48.0;
  static const touchIOS = 44.0;
  static const iosGroupInset = 16.0;
  static const iosSectionGap = 20.0;
}

abstract final class AppRadius {
  static const indicator = 3.0;
  static const control = 12.0;
  static const panel = 16.0;
  static const iosInsetGroup = 16.0;
  static const iosSheet = 24.0;

  static const menu = 16.0;
  static const pill = 24.0;
}

abstract final class AppElevation {
  static const surface = 0.0;
  static const overlay = 3.0;
  static const lightShadow = Color(0x1A000000);
  static const darkShadow = Color(0x33000000);
}

abstract final class AppAnimation {
  static const quick = Duration(milliseconds: 140);
  static const standard = Duration(milliseconds: 180);
  static const curve = Curves.easeOutCubic;
  static Duration duration(BuildContext context,
          {bool standardMotion = false}) =>
      MediaQuery.maybeOf(context)?.disableAnimations == true
          ? Duration.zero
          : (standardMotion ? standard : quick);
}

abstract final class AppBreakpoints {
  static const compact = 600.0;
  static const medium = 900.0;
  static const expanded = 1200.0;
  static const wide = expanded;
  static AppWindowSize classify(double width) {
    if (width < compact) return AppWindowSize.compact;
    if (width < medium) return AppWindowSize.medium;
    if (width < expanded) return AppWindowSize.expanded;
    return AppWindowSize.wide;
  }
}

enum AppWindowSize { compact, medium, expanded, wide }

/// Existing local SVG set, not the brand identity or platform logos.
abstract final class AppIcons {
  static const small = 16.0;
  static const regular = 20.0;
  static const large = 24.0;
  static Widget glyph(ZZDeskGlyph icon,
          {double size = regular, Color? color, String? semanticLabel}) =>
      ZZDeskIcon(icon, size: size, color: color, semanticLabel: semanticLabel);
}

/// Shared group surface. No layout constraints, tap handling or elevation are
/// added: the caller retains original sizing and routes.
class AppCard extends StatelessWidget {
  const AppCard(
      {super.key,
      required this.child,
      this.padding = EdgeInsets.zero,
      this.margin = EdgeInsets.zero,
      this.border = true});
  final Widget child;
  final EdgeInsetsGeometry padding, margin;
  final bool border;
  @override
  Widget build(BuildContext context) => Container(
        margin: margin,
        padding: padding,
        decoration: BoxDecoration(
          color: AppColors.surface(context),
          borderRadius: BorderRadius.circular(AppRadius.panel),
          border:
              border ? Border.all(color: AppColors.separator(context)) : null,
        ),
        child: child,
      );
}

/// Common one-line status treatment; actual status and text are owned by caller.
class AppEmptyState extends StatelessWidget {
  const AppEmptyState({super.key, required this.message, this.icon});
  final String message;
  final ZZDeskGlyph? icon;
  @override
  Widget build(BuildContext context) => Padding(
        padding: const EdgeInsets.all(AppSpacing.xl),
        child: Column(mainAxisSize: MainAxisSize.min, children: [
          if (icon != null) ...[
            AppIcons.glyph(icon!,
                size: 32, color: AppColors.secondaryText(context)),
            const SizedBox(height: AppSpacing.md),
          ],
          Text(message,
              textAlign: TextAlign.center,
              style: TextStyle(
                  color: AppColors.secondaryText(context),
                  fontSize: AppTypography.body,
                  height: AppTypography.lineHeight)),
        ]),
      );
}

class AppLoading extends StatelessWidget {
  const AppLoading({super.key, this.message});
  final String? message;
  @override
  Widget build(BuildContext context) => Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          SizedBox(
              width: AppIcons.regular,
              height: AppIcons.regular,
              child: CircularProgressIndicator(
                  strokeWidth: 2, color: AppColors.accentText(context))),
          if (message != null) ...[
            const SizedBox(width: AppSpacing.sm),
            Flexible(
                child: Text(message!,
                    style: TextStyle(color: AppColors.secondaryText(context)))),
          ],
        ],
      );
}

/// Semantically consistent command buttons. Native Material focus, disabled
/// behavior and callback timing remain authoritative.
class AppButton extends StatelessWidget {
  const AppButton(
      {super.key,
      required this.label,
      required this.onPressed,
      this.outlined = false,
      this.icon,
      this.style,
      this.minimumSize = const Size(76, 40)});
  final Widget label;
  final VoidCallback? onPressed;
  final bool outlined;
  final Widget? icon;
  final ButtonStyle? style;
  final Size minimumSize;

  @override
  Widget build(BuildContext context) {
    final shape = RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(AppRadius.control));
    if (outlined) {
      final visual = OutlinedButton.styleFrom(
              minimumSize: minimumSize,
              alignment: Alignment.center,
              padding: const EdgeInsets.symmetric(
                  horizontal: AppSpacing.md, vertical: AppSpacing.sm),
              shape: shape)
          .merge(style);
      return icon == null
          ? OutlinedButton(onPressed: onPressed, style: visual, child: label)
          : OutlinedButton.icon(
              onPressed: onPressed, style: visual, icon: icon!, label: label);
    }
    final visual = ElevatedButton.styleFrom(
      backgroundColor: AppColors.action,
      foregroundColor: Colors.white,
      minimumSize: minimumSize,
      alignment: Alignment.center,
      padding: const EdgeInsets.symmetric(
          horizontal: AppSpacing.md, vertical: AppSpacing.sm),
      shape: shape,
    )
        .copyWith(
          elevation: const WidgetStatePropertyAll(AppElevation.surface),
          shadowColor: const WidgetStatePropertyAll(Colors.transparent),
          surfaceTintColor: const WidgetStatePropertyAll(Colors.transparent),
        )
        .merge(style);
    return icon == null
        ? ElevatedButton(onPressed: onPressed, style: visual, child: label)
        : ElevatedButton.icon(
            onPressed: onPressed, style: visual, icon: icon!, label: label);
  }
}

/// Shared form decoration. Field controllers, sizing, multiline, validators,
/// and keyboard actions remain with the existing field.
abstract final class AppInput {
  static InputDecorationTheme theme(
      BuildContext context, InputDecorationTheme base) {
    OutlineInputBorder border(Color color, {double width = 1}) =>
        OutlineInputBorder(
            borderRadius: BorderRadius.circular(AppRadius.control),
            borderSide: BorderSide(color: color, width: width));
    final line = AppColors.inputOutline(context);
    final error = Theme.of(context).colorScheme.error;
    return base.copyWith(
      filled: true,
      fillColor: AppColors.surface(context),
      border: border(line),
      enabledBorder: border(line),
      focusedBorder: border(AppColors.accentText(context), width: 1.5),
      disabledBorder: border(line.withOpacity(0.45)),
      errorBorder: border(error),
      focusedErrorBorder: border(error, width: 1.5),
      contentPadding: const EdgeInsets.symmetric(
          horizontal: AppSpacing.md, vertical: AppSpacing.md),
      isDense: true,
    );
  }
}
