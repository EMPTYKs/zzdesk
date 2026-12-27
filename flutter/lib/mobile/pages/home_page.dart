import 'package:flutter/cupertino.dart';
import 'package:flutter/material.dart';
import 'package:zzdesk/common/widgets/app_design.dart';
import 'package:zzdesk/common/widgets/brand_icon.dart';
import 'package:zzdesk/mobile/pages/server_page.dart';
import 'package:zzdesk/mobile/pages/settings_page.dart';
import 'package:zzdesk/web/settings_page.dart';
import '../../common.dart';
import '../../models/platform_model.dart';
import '../../models/state_model.dart';
import 'connection_page.dart';

abstract class PageShape extends Widget {
  final String title = "";
  final Widget icon = Icon(null);
  final List<Widget> appBarActions = [];
}

class HomePage extends StatefulWidget {
  static final homeKey = GlobalKey<HomePageState>();

  HomePage() : super(key: homeKey);

  @override
  HomePageState createState() => HomePageState();
}

class HomePageState extends State<HomePage> {
  var _selectedIndex = 0;
  int get selectedIndex => _selectedIndex;
  final List<PageShape> _pages = [];

  void refreshPages() {
    setState(() {
      initPages();
    });
  }

  @override
  void initState() {
    super.initState();
    initPages();
  }

  void initPages() {
    _pages.clear();
    if (!bind.isIncomingOnly()) {
      _pages.add(ConnectionPage(
        appBarActions: [],
      ));
    }
    if (isAndroid && !bind.isOutgoingOnly()) {
      _pages.add(ServerPage());
    }
    _pages.add(SettingsPage());
  }

  @override
  Widget build(BuildContext context) {
    final current = _pages.elementAt(_selectedIndex);
    return MobileHomeShell(
      title: MobileHomeBrandTitle(
          name: current is ConnectionPage
              ? translate('Control Remote Desktop')
              : current.title),
      appBarActions: current.appBarActions,
      navigationKey: navigationBarKey,
      items: _pages
          .map((page) =>
              BottomNavigationBarItem(icon: page.icon, label: page.title))
          .toList(),
      currentIndex: _selectedIndex,
      onSelect: (index) => setState(() => _selectedIndex = index),
      isSettings: current is SettingsPage,
      ownsIosLargeTitle: current is SettingsPage,
      isConnection: current is ConnectionPage,
      body: current,
    );
  }
}

/// The ordinary mobile Home shell, separate from page-specific FFI.
/// Selection ownership remains with HomePageState. Only the first tab can
/// leave Home with system Back; other tabs return to the first tab instead.
class MobileHomeShell extends StatefulWidget {
  const MobileHomeShell({
    super.key,
    required this.title,
    required this.items,
    required this.currentIndex,
    required this.onSelect,
    required this.isSettings,
    required this.body,
    this.appBarActions,
    this.navigationKey,
    this.ownsIosLargeTitle = false,
    this.isConnection = false,
  });

  final Widget title;
  final List<BottomNavigationBarItem> items;
  final int currentIndex;
  final ValueChanged<int> onSelect;
  final bool isSettings;
  final bool ownsIosLargeTitle;
  final bool isConnection;
  final Widget body;
  final List<Widget>? appBarActions;
  final Key? navigationKey;

  @override
  State<MobileHomeShell> createState() => _MobileHomeShellState();
}

class _MobileHomeShellState extends State<MobileHomeShell> {
  bool expanded = false;

  @override
  Widget build(BuildContext context) {
    return LayoutBuilder(builder: (context, constraints) {
      final width = constraints.maxWidth;
      final height = constraints.maxHeight;
      final textScale = MediaQuery.textScalerOf(context).scale(14) / 14;
      // Never hide labels or compress the active page to fit a sidebar.
      final rail = widget.items.length > 1 &&
          textScale <= 1.3 &&
          height >= 400 &&
          (width >= AppBreakpoints.medium || (width >= 720 && width > height));
      final canExpand = width >= 760;
      final wideRail = rail && canExpand && expanded;
      return PopScope<Object?>(
        canPop: widget.currentIndex == 0,
        onPopInvokedWithResult: (didPop, _) {
          if (!didPop && widget.currentIndex != 0) widget.onSelect(0);
        },
        child: Scaffold(
          backgroundColor: AppColors.workspace(context),
          appBar:
              widget.ownsIosLargeTitle && mobileIosLargeTitleEnabled(context)
                  ? null
                  : widget.isConnection
                      ? mobileConnectionAppBar(context,
                          title: widget.title, actions: widget.appBarActions)
                      : mobileBrandAppBar(context,
                          title: widget.title, actions: widget.appBarActions),
          bottomNavigationBar: widget.items.length < 2 || rail
              ? null
              : MobileHomeNavigation(
                  navigationKey: widget.navigationKey,
                  items: widget.items,
                  currentIndex: widget.currentIndex,
                  onTap: widget.onSelect,
                ),
          body: Row(children: [
            rail
                ? MobileHomeRail(
                    key: widget.navigationKey,
                    items: widget.items,
                    currentIndex: widget.currentIndex,
                    onSelect: widget.onSelect,
                    expanded: wideRail,
                    onExpand: canExpand
                        ? () => setState(() => expanded = !expanded)
                        : null,
                  )
                : const SizedBox.shrink(),
            Expanded(child: LayoutBuilder(builder: (context, constraints) {
              // Keep settings readable within the content column. All device
              // and sharing views retain the full remaining layout width.
              return Align(
                alignment: Alignment.topCenter,
                child: ConstrainedBox(
                  constraints: BoxConstraints(
                      maxWidth: widget.isSettings ? 720 : constraints.maxWidth),
                  child: SizedBox(
                      width: double.infinity,
                      height: double.infinity,
                      child: MobileHomeLayout(
                          compact: !rail,
                          child: Semantics(
                            container: widget.isConnection,
                            explicitChildNodes: widget.isConnection,
                            label: widget.isConnection &&
                                    widget.title is MobileHomeBrandTitle
                                ? (widget.title as MobileHomeBrandTitle).name
                                : null,
                            child: widget.body,
                          ))),
                ),
              );
            })),
          ]),
        ),
      );
    });
  }
}

/// Keep responsive chrome decisions in one place, including where the existing
/// connection-page search is presented. The body stays in the same subtree.
class MobileHomeLayout extends InheritedWidget {
  const MobileHomeLayout(
      {super.key, required this.compact, required super.child});
  final bool compact;
  static bool isCompact(BuildContext context) =>
      context.dependOnInheritedWidgetOfExactType<MobileHomeLayout>()?.compact ??
      true;
  @override
  bool updateShouldNotify(MobileHomeLayout oldWidget) =>
      compact != oldWidget.compact;
}

/// A compact, accessible tablet sidebar without duplicating bottom navigation.
/// The same real available page items and callbacks drive both presentations.
class MobileHomeRail extends StatelessWidget {
  const MobileHomeRail(
      {super.key,
      required this.items,
      required this.currentIndex,
      required this.onSelect,
      required this.expanded,
      this.onExpand});
  final List<BottomNavigationBarItem> items;
  final int currentIndex;
  final ValueChanged<int> onSelect;
  final bool expanded;
  final VoidCallback? onExpand;

  @override
  Widget build(BuildContext context) {
    final ink = AppColors.navigationInk(context);
    final localizations = MaterialLocalizations.of(context);
    return AnimatedContainer(
      duration: AppAnimation.duration(context),
      curve: AppAnimation.curve,
      width: expanded ? 160 : 72,
      clipBehavior: Clip.hardEdge,
      decoration: BoxDecoration(
        color: AppColors.surface(context),
        border: BorderDirectional(
            end: BorderSide(color: AppColors.separator(context))),
      ),
      child: SafeArea(
        top: false,
        bottom: true,
        child: Material(
          color: Colors.transparent,
          child:
              ListView(padding: const EdgeInsets.all(AppSpacing.sm), children: [
            if (onExpand != null)
              Align(
                alignment: AlignmentDirectional.centerStart,
                child: IconButton(
                  key: const ValueKey('mobile-home-rail-toggle'),
                  onPressed: onExpand,
                  tooltip: expanded
                      ? localizations.expandedIconTapHint
                      : localizations.collapsedIconTapHint,
                  icon: AppIcons.glyph(
                    expanded ==
                            (Directionality.of(context) == TextDirection.ltr)
                        ? ZZDeskGlyph.chevronLeft
                        : ZZDeskGlyph.chevronRight,
                    size: AppIcons.regular,
                  ),
                  color: AppColors.secondaryText(context),
                ),
              ),
            for (var i = 0; i < items.length; i++)
              Padding(
                  padding: const EdgeInsets.only(top: AppSpacing.xs),
                  child: Semantics(
                    selected: i == currentIndex,
                    button: true,
                    label: items[i].label,
                    onTap: () => onSelect(i),
                    child: ExcludeSemantics(
                        child: Tooltip(
                      message: items[i].label ?? '',
                      child: InkWell(
                        key: ValueKey('mobile-home-rail-item-$i'),
                        borderRadius: BorderRadius.circular(AppRadius.control),
                        onTap: () => onSelect(i),
                        child: Ink(
                          decoration: BoxDecoration(
                            color: i == currentIndex
                                ? AppColors.activeTint(context)
                                : null,
                            borderRadius:
                                BorderRadius.circular(AppRadius.control),
                          ),
                          child: SizedBox(
                            height: AppSpacing.touchAndroid,
                            child:
                                LayoutBuilder(builder: (context, constraints) {
                              // During animation, don't lay out labels before enough room exists.
                              final showLabel =
                                  expanded && constraints.maxWidth >= 140;
                              return Row(
                                  mainAxisAlignment: showLabel
                                      ? MainAxisAlignment.start
                                      : MainAxisAlignment.center,
                                  children: [
                                    SizedBox(
                                        width: 48,
                                        child: IconTheme.merge(
                                          data: IconThemeData(
                                              size: AppIcons.large,
                                              color: i == currentIndex
                                                  ? ink
                                                  : AppColors.secondaryText(
                                                      context)),
                                          child: Center(
                                              child: i == currentIndex
                                                  ? items[i].activeIcon
                                                  : items[i].icon),
                                        )),
                                    if (showLabel)
                                      Expanded(
                                          child: Text(
                                        items[i].label ?? '',
                                        maxLines: 1,
                                        overflow: TextOverflow.ellipsis,
                                        style: TextStyle(
                                            fontSize: AppTypography.body,
                                            fontWeight: AppTypography.medium,
                                            color: i == currentIndex
                                                ? ink
                                                : AppColors.secondaryText(
                                                    context)),
                                      )),
                                  ]);
                            }),
                          ),
                        ),
                      ),
                    )),
                  )),
          ]),
        ),
      ),
    );
  }
}

/// Compact Android and iOS top-level pages use Apple's actual scroll-collapsing title.
/// Very large accessibility text uses the readable existing header and body
/// title instead of Cupertino's fixed-height large title bar.
bool mobileIosLargeTitleEnabled(BuildContext context) =>
    (Theme.of(context).platform == TargetPlatform.iOS ||
        Theme.of(context).platform == TargetPlatform.android) &&
    MediaQuery.sizeOf(context).width < AppBreakpoints.compact &&
    MediaQuery.textScalerOf(context).scale(AppTypography.iosLargeTitle) <=
        AppTypography.iosLargeTitle * 1.3;

/// A real Cupertino sliver, not a fixed oversized title. There is no second
/// navigation route or duplicate scroll view, and the original action widgets
/// stay mounted in the trailing area.
class MobileIosLargeTitle extends StatelessWidget {
  const MobileIosLargeTitle(
      {super.key, required this.title, this.actions = const []});
  final String title;
  final List<Widget> actions;

  @override
  Widget build(BuildContext context) {
    if (Theme.of(context).platform == TargetPlatform.android) {
      final top = MediaQuery.paddingOf(context).top;
      return SliverPersistentHeader(
        pinned: true,
        delegate: _AndroidLargeTitleHeader(title, actions, top),
      );
    }
    return CupertinoSliverNavigationBar(
      automaticallyImplyLeading: false,
      transitionBetweenRoutes: false,
      alwaysShowMiddle: false,
      middle: Text(title,
          key: const ValueKey('mobile-ios-inline-title'),
          style: TextStyle(
              color: Theme.of(context).colorScheme.onSurface,
              fontWeight: AppTypography.medium),
          maxLines: 1,
          overflow: TextOverflow.ellipsis),
      largeTitle: Text(title,
          key: const ValueKey('mobile-ios-expanded-title'),
          style: TextStyle(
              color: Theme.of(context).colorScheme.onSurface,
              fontSize: AppTypography.iosLargeTitle,
              fontWeight: AppTypography.medium),
          maxLines: 1,
          overflow: TextOverflow.ellipsis),
      trailing: actions.isEmpty
          ? null
          : Row(mainAxisSize: MainAxisSize.min, children: actions),
      backgroundColor: AppColors.surface(context),
      border: Border(
          bottom: BorderSide(color: AppColors.separator(context), width: .5)),
      brightness: Theme.of(context).brightness,
      stretch: false,
    );
  }
}

/// Same uncluttered large-title rhythm, with a full Android 48dp action
/// target and its own status-bar inset. No route or Back behavior is changed.
class _AndroidLargeTitleHeader extends SliverPersistentHeaderDelegate {
  const _AndroidLargeTitleHeader(this.title, this.actions, this.top);
  final String title;
  final List<Widget> actions;
  final double top;
  static const _extension = 52.0;

  @override
  double get minExtent => top + AppSpacing.touchAndroid;
  @override
  double get maxExtent => minExtent + _extension;

  @override
  Widget build(
      BuildContext context, double shrinkOffset, bool overlapsContent) {
    final collapsed = shrinkOffset >= _extension - 1;
    final ink = Theme.of(context).colorScheme.onSurface;
    final duration = AppAnimation.duration(context);
    return Material(
      color: AppColors.surface(context),
      child: ClipRect(
        child: Stack(children: [
          Positioned(
            top: actions.isEmpty ? top + AppSpacing.xl : minExtent,
            left: AppSpacing.lg,
            right: AppSpacing.lg,
            height: _extension,
            child: ExcludeSemantics(
              excluding: collapsed,
              child: AnimatedOpacity(
                opacity: collapsed ? 0 : 1,
                duration: duration,
                child: Text(
                  title,
                  key: const ValueKey('mobile-ios-expanded-title'),
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(
                    color: ink,
                    fontSize: AppTypography.iosLargeTitle,
                    fontWeight: AppTypography.medium,
                  ),
                ),
              ),
            ),
          ),
          Positioned(
            top: top,
            left: 0,
            right: 0,
            height: AppSpacing.touchAndroid,
            child: Stack(alignment: Alignment.center, children: [
              Padding(
                padding: EdgeInsets.symmetric(
                    horizontal: actions.length * AppSpacing.touchAndroid + 8),
                child: ExcludeSemantics(
                  excluding: !collapsed,
                  child: AnimatedOpacity(
                    opacity: collapsed ? 1 : 0,
                    duration: duration,
                    child: Text(
                      title,
                      key: const ValueKey('mobile-ios-inline-title'),
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(
                        color: ink,
                        fontSize: AppTypography.iosInlineTitle,
                        fontWeight: AppTypography.medium,
                      ),
                    ),
                  ),
                ),
              ),
              if (actions.isNotEmpty)
                Align(
                  alignment: AlignmentDirectional.centerEnd,
                  child: Row(mainAxisSize: MainAxisSize.min, children: actions),
                ),
            ]),
          ),
          if (collapsed || overlapsContent)
            Positioned(
                bottom: 0,
                left: 0,
                right: 0,
                child: Divider(
                    height: .5,
                    thickness: .5,
                    color: AppColors.separator(context))),
        ]),
      ),
    );
  }

  @override
  bool shouldRebuild(covariant _AndroidLargeTitleHeader oldDelegate) =>
      oldDelegate.title != title ||
      oldDelegate.top != top ||
      oldDelegate.actions != actions;
}

/// Mobile-only review tokens; no effect on native desktop or remote canvas.
Color mobileBrandSurface(BuildContext context) => AppColors.surface(context);

Color mobileBrandLine(BuildContext context) => AppColors.separator(context);

Color mobileBrandMuted(BuildContext context) =>
    AppColors.secondaryText(context);

/// Shared mobile action/selection ink, from the central design system.
Color mobileBrandActionColor(BuildContext context) =>
    AppColors.accentText(context);

/// Restrained native feedback, limited to non-session mobile controls.
ThemeData mobileBrandInteractionTheme(BuildContext context) {
  final theme = Theme.of(context);
  final ink = mobileBrandActionColor(context);
  return theme.copyWith(
    splashColor: ink.withOpacity(0.07),
    highlightColor: ink.withOpacity(0.04),
    hoverColor: ink.withOpacity(0.045),
    focusColor: ink.withOpacity(0.08),
    popupMenuTheme: theme.popupMenuTheme.copyWith(
      color: mobileBrandSurface(context),
      surfaceTintColor: Colors.transparent,
      elevation: AppElevation.overlay,
      shadowColor: AppColors.isDark(context)
          ? AppElevation.darkShadow
          : AppElevation.lightShadow,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(AppRadius.menu),
        side: BorderSide(color: mobileBrandLine(context)),
      ),
      menuPadding: const EdgeInsets.symmetric(vertical: AppSpacing.xs),
    ),
  );
}

WidgetStateProperty<Color?> mobileBrandOverlay(Color color) =>
    WidgetStateProperty.resolveWith((states) {
      if (states.contains(WidgetState.disabled)) return Colors.transparent;
      if (states.contains(WidgetState.pressed)) return color.withOpacity(0.10);
      if (states.contains(WidgetState.focused)) return color.withOpacity(0.08);
      if (states.contains(WidgetState.hovered)) return color.withOpacity(0.05);
      return Colors.transparent;
    });
ButtonStyle mobileBrandDangerButton(BuildContext context) {
  final color =
      AppColors.isDark(context) ? AppColors.darkError : AppColors.lightError;
  return OutlinedButton.styleFrom(
    foregroundColor: color,
    side: BorderSide(color: color.withOpacity(0.40)),
    minimumSize: Size(
        0,
        Theme.of(context).platform == TargetPlatform.android
            ? AppSpacing.touchAndroid
            : AppSpacing.touchIOS),
    padding: const EdgeInsets.symmetric(horizontal: AppSpacing.md),
    shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(AppRadius.control)),
  ).copyWith(overlayColor: mobileBrandOverlay(color));
}

AppBar mobileBrandAppBar(
  BuildContext context, {
  required Widget title,
  List<Widget>? actions,
}) =>
    AppBar(
      toolbarHeight: 56,
      centerTitle: false,
      titleSpacing: AppSpacing.lg,
      backgroundColor: mobileBrandSurface(context),
      foregroundColor: Theme.of(context).colorScheme.onSurface,
      elevation: AppElevation.surface,
      shape: Border(bottom: BorderSide(color: mobileBrandLine(context))),
      title: title,
      actions: actions,
    );

/// Native connection home is deliberately titleless. Without an actual
/// toolbar action, the zero-height toolbar still owns the system status inset
/// and overlay style, but reserves no empty row in the page.
AppBar mobileConnectionAppBar(BuildContext context,
        {required Widget title, List<Widget>? actions}) =>
    AppBar(
      key: const ValueKey('mobile-connection-header'),
      automaticallyImplyLeading: false,
      toolbarHeight: actions?.isNotEmpty == true ? AppSpacing.touchAndroid : 0,
      backgroundColor: AppColors.workspace(context),
      foregroundColor: Theme.of(context).colorScheme.onSurface,
      elevation: 0,
      scrolledUnderElevation: 0,
      actions: actions,
    );

/// Plain page title; OS/session windows retain their own native titles.
class MobileHomeBrandTitle extends StatelessWidget {
  const MobileHomeBrandTitle({super.key, required this.name});
  final String name;

  @override
  Widget build(BuildContext context) {
    return Text(
      name,
      overflow: TextOverflow.ellipsis,
      style: TextStyle(
          fontSize: AppTypography.title,
          fontWeight: AppTypography.medium,
          color: Theme.of(context).colorScheme.onSurface),
    );
  }
}

/// Native home navigation presentation. Page availability and selection are
/// owned by HomePageState; the existing navigationBarKey remains on the bar.
class MobileHomeNavigation extends StatelessWidget {
  const MobileHomeNavigation({
    super.key,
    required this.items,
    required this.currentIndex,
    required this.onTap,
    this.navigationKey,
  });
  final List<BottomNavigationBarItem> items;
  final int currentIndex;
  final ValueChanged<int> onTap;
  final Key? navigationKey;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final ink = AppColors.navigationInk(context);
    if (theme.platform == TargetPlatform.iOS ||
        theme.platform == TargetPlatform.android) {
      return MobileFloatingTabBar(
        key: navigationKey,
        items: items,
        currentIndex: currentIndex,
        onTap: onTap,
      );
    }
    return BottomNavigationBar(
      key: navigationKey,
      items: items,
      currentIndex: currentIndex,
      type: BottomNavigationBarType.fixed,
      backgroundColor: mobileBrandSurface(context),
      selectedItemColor: ink,
      unselectedItemColor: mobileBrandMuted(context),
      elevation: AppElevation.surface,
      selectedFontSize: AppTypography.caption,
      unselectedFontSize: AppTypography.caption,
      onTap: onTap,
    );
  }
}

/// Compact mobile tabs are icon-only, with one animated neutral selection
/// pill over the existing page surface. The labels remain in the semantics.
/// No overlay covers scrolling content or the remote canvas.
class MobileFloatingTabBar extends StatelessWidget {
  const MobileFloatingTabBar(
      {super.key,
      required this.items,
      required this.currentIndex,
      required this.onTap});

  final List<BottomNavigationBarItem> items;
  final int currentIndex;
  final ValueChanged<int> onTap;

  Widget _icon(BottomNavigationBarItem item, bool selected) {
    final icon = selected ? item.activeIcon : item.icon;
    if (icon is! ZZDeskIcon) return icon;
    final glyph = selected
        ? switch (icon.glyph) {
            ZZDeskGlyph.connection => ZZDeskGlyph.connectionActive,
            ZZDeskGlyph.share => ZZDeskGlyph.shareActive,
            ZZDeskGlyph.settings => ZZDeskGlyph.settingsActive,
            _ => icon.glyph,
          }
        : icon.glyph;
    return ZZDeskIcon(glyph, size: 24);
  }

  @override
  Widget build(BuildContext context) {
    final minimum = Theme.of(context).platform == TargetPlatform.iOS
        ? AppSpacing.touchIOS
        : AppSpacing.touchAndroid;
    final height = minimum < 48 ? 48.0 : minimum;
    final duration = AppAnimation.duration(context, standardMotion: true);
    return SafeArea(
      top: false,
      child: Padding(
        padding: const EdgeInsets.symmetric(
            horizontal: AppSpacing.lg, vertical: AppSpacing.xs),
        child: Align(
          alignment: Alignment.bottomCenter,
          heightFactor: 1,
          child: ConstrainedBox(
            constraints: BoxConstraints(maxWidth: items.length * 84.0),
            child: SizedBox(
              height: height,
              child: Material(
                key: const ValueKey('mobile-home-tab-capsule'),
                color: AppColors.workspace(context),
                child: LayoutBuilder(builder: (context, constraints) {
                  final itemWidth = constraints.maxWidth / items.length;
                  final indicatorWidth = itemWidth < 64 ? itemWidth : 64.0;
                  return Stack(
                    children: [
                      AnimatedPositionedDirectional(
                        duration: duration,
                        curve: AppAnimation.curve,
                        start: currentIndex * itemWidth +
                            (itemWidth - indicatorWidth) / 2,
                        top: (height - 40) / 2,
                        width: indicatorWidth,
                        height: 40,
                        child: IgnorePointer(
                          child: DecoratedBox(
                            key: const ValueKey('mobile-home-tab-indicator'),
                            decoration: ShapeDecoration(
                              shape: const StadiumBorder(),
                              color: AppColors.activeTint(context),
                            ),
                          ),
                        ),
                      ),
                      Row(children: [
                        for (var i = 0; i < items.length; i++)
                          Expanded(
                            child: Semantics(
                              container: true,
                              excludeSemantics: true,
                              button: true,
                              onTap: () => onTap(i),
                              selected: i == currentIndex,
                              label: items[i].label,
                              child: InkWell(
                                key: ValueKey('mobile-home-tab-item-$i'),
                                excludeFromSemantics: true,
                                customBorder: const StadiumBorder(),
                                onTap: () => onTap(i),
                                hoverColor: Colors.transparent,
                                splashFactory: NoSplash.splashFactory,
                                highlightColor: Colors.transparent,
                                child: SizedBox.expand(
                                  child: Center(
                                    child: TweenAnimationBuilder<Color?>(
                                      duration: duration,
                                      curve: AppAnimation.curve,
                                      tween: ColorTween(
                                          end: i == currentIndex
                                              ? AppColors.navigationInk(context)
                                              : AppColors.secondaryText(
                                                  context)),
                                      builder: (context, color, child) =>
                                          IconTheme(
                                        data: IconThemeData(
                                            size: AppIcons.regular,
                                            color: color),
                                        child: child!,
                                      ),
                                      child: SizedBox(
                                        key:
                                            ValueKey('mobile-home-tab-icon-$i'),
                                        height: 24,
                                        width: 24,
                                        child: Center(
                                            child: _icon(
                                                items[i], i == currentIndex)),
                                      ),
                                    ),
                                  ),
                                ),
                              ),
                            ),
                          ),
                      ]),
                    ],
                  );
                }),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

class WebHomePage extends StatelessWidget {
  final connectionPage =
      ConnectionPage(appBarActions: <Widget>[const WebSettingsPage()]);

  @override
  Widget build(BuildContext context) {
    stateGlobal.isInMainPage = true;
    handleUnilink(context);
    return Scaffold(
      // backgroundColor: MyTheme.grayBg,
      appBar: AppBar(
        centerTitle: true,
        title: Text("${bind.mainGetAppNameSync()} (Preview)"),
        actions: connectionPage.appBarActions,
      ),
      body: connectionPage,
    );
  }

  handleUnilink(BuildContext context) {
    if (webInitialLink.isEmpty) {
      return;
    }
    final link = webInitialLink;
    webInitialLink = '';
    final splitter = ["/#/", "/#", "#/", "#"];
    var fakelink = '';
    for (var s in splitter) {
      if (link.contains(s)) {
        var list = link.split(s);
        if (list.length < 2 || list[1].isEmpty) {
          return;
        }
        list.removeAt(0);
        fakelink = "zzdesk://${list.join(s)}";
        break;
      }
    }
    if (fakelink.isEmpty) {
      return;
    }
    final uri = Uri.tryParse(fakelink);
    if (uri == null) {
      return;
    }
    final args = urlLinkToCmdArgs(uri);
    if (args == null || args.isEmpty) {
      return;
    }
    bool isFileTransfer = false;
    bool isViewCamera = false;
    bool isTerminal = false;
    String? id;
    String? password;
    var loginMethod = '';
    for (int i = 0; i < args.length; i++) {
      switch (args[i]) {
        case '--connect':
        case '--play':
          id = args[i + 1];
          i++;
          break;
        case '--file-transfer':
          isFileTransfer = true;
          id = args[i + 1];
          i++;
          break;
        case '--view-camera':
          isViewCamera = true;
          id = args[i + 1];
          i++;
          break;
        case '--terminal':
          isTerminal = true;
          id = args[i + 1];
          i++;
          break;
        case '--terminal-admin':
          setEnvTerminalAdmin();
          isTerminal = true;
          id = args[i + 1];
          i++;
          break;
        case '--password':
          password = args[i + 1];
          i++;
          break;
        case '--request-approval':
          loginMethod = 'request-approval';
          break;
        default:
          break;
      }
    }
    if (id != null) {
      connect(context, id,
          isFileTransfer: isFileTransfer,
          isViewCamera: isViewCamera,
          isTerminal: isTerminal,
          loginMethod: loginMethod,
          password: password);
    }
  }
}
