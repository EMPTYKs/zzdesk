import 'package:flutter/material.dart';
import 'package:zzdesk/common.dart';
import 'package:zzdesk/common/widgets/brand_icon.dart';
import 'package:zzdesk/common/widgets/app_design.dart';
import 'package:zzdesk/desktop/pages/connection_page.dart';
import 'package:zzdesk/consts.dart';
import 'package:zzdesk/desktop/pages/desktop_home_page.dart';
import 'package:zzdesk/desktop/pages/desktop_setting_page.dart';
import 'package:zzdesk/desktop/widgets/tabbar_widget.dart';
import 'package:zzdesk/models/platform_model.dart';
import 'package:zzdesk/models/state_model.dart';
import 'package:get/get.dart';
import 'package:window_manager/window_manager.dart';
// import 'package:flutter/services.dart';

import '../../common/shared_state.dart';

/// Shared desktop-only navigation row for the primary and settings sidebars.
/// System keyboard focus receives a separate outline; pointer hover remains
/// deliberately static for the fully labeled primary routes.
class DesktopNavigationItem extends StatefulWidget {
  const DesktopNavigationItem({
    super.key,
    required this.navigationKey,
    required this.label,
    required this.glyph,
    required this.selected,
    required this.onPressed,
    this.centered = false,
    this.iconSize = 18,
    this.strongerText = false,
    this.allowHover = false,
    this.iconOnly = false,
  });

  final String navigationKey;
  final String label;
  final ZZDeskGlyph glyph;
  final bool selected;
  final VoidCallback onPressed;
  final bool centered;
  final double iconSize;
  final bool strongerText;
  final bool allowHover;
  final bool iconOnly;

  @override
  State<DesktopNavigationItem> createState() => _DesktopNavigationItemState();
}

class _DesktopNavigationItemState extends State<DesktopNavigationItem> {
  bool _focused = false;
  @override
  void initState() {
    super.initState();
    FocusManager.instance.addHighlightModeListener(_highlightChanged);
  }

  void _highlightChanged(FocusHighlightMode mode) {
    if (mounted && _focused) setState(() {});
  }

  @override
  void dispose() {
    FocusManager.instance.removeHighlightModeListener(_highlightChanged);
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final accent = AppColors.accentText(context);
    final navigationInk = AppColors.navigationInk(context);
    final iconColor =
        widget.selected ? navigationInk : AppColors.secondaryText(context);
    final labelColor = widget.selected
        ? navigationInk
        : widget.strongerText
            ? Theme.of(context).colorScheme.onSurface
            : iconColor;
    final keyboardFocus = _focused &&
        FocusManager.instance.highlightMode == FocusHighlightMode.traditional;
    final radius = BorderRadius.circular(AppRadius.control);
    return Semantics(
      selected: widget.selected,
      button: true,
      label: widget.iconOnly ? widget.label : null,
      child: Material(
        color: widget.selected
            ? AppColors.activeTint(context)
            : Colors.transparent,
        borderRadius: radius,
        child: InkWell(
          key: ValueKey(widget.navigationKey),
          borderRadius: radius,
          hoverColor: widget.allowHover
              ? AppColors.activeTint(context).withOpacity(.5)
              : Colors.transparent,
          focusColor: Colors.transparent,
          onFocusChange: (focused) {
            if (mounted && focused != _focused)
              setState(() => _focused = focused);
          },
          onTap: widget.onPressed,
          child: DecoratedBox(
            key: ValueKey('focus-${widget.navigationKey}'),
            position: DecorationPosition.foreground,
            decoration: BoxDecoration(
                borderRadius: radius,
                border: keyboardFocus
                    ? Border.all(color: accent, width: 1.5)
                    : null),
            child: SizedBox(
              height: 44,
              child: Padding(
                padding: const EdgeInsets.symmetric(horizontal: AppSpacing.md),
                child: Row(
                  mainAxisAlignment: widget.centered || widget.iconOnly
                      ? MainAxisAlignment.center
                      : MainAxisAlignment.start,
                  children: [
                    AppIcons.glyph(widget.glyph,
                        size: widget.iconSize, color: iconColor),
                    if (!widget.iconOnly) const SizedBox(width: AppSpacing.sm),
                    if (!widget.iconOnly)
                      Flexible(
                          child: Text(widget.label,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: TextStyle(
                                  color: labelColor,
                                  fontSize: AppTypography.body,
                                  fontWeight: widget.selected
                                      ? AppTypography.medium
                                      : AppTypography.regular))),
                  ],
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

class DesktopTabPage extends StatefulWidget {
  const DesktopTabPage({Key? key}) : super(key: key);

  @override
  State<DesktopTabPage> createState() => _DesktopTabPageState();

  // The normal Windows main window has one persistent Settings navigation
  // tab. Other platforms and restricted incoming-only clients retain their
  // previous behavior.
  static bool get _hasPersistentSettings =>
      isWindows && !bind.isIncomingOnly() && !bind.isDisableSettings();

  static SettingsTabKey _pendingInitialSetting = SettingsTabKey.general;

  static void onAddSetting(
      {SettingsTabKey initialPage = SettingsTabKey.general}) {
    try {
      DesktopTabController tabController = Get.find<DesktopTabController>();
      if (_hasPersistentSettings &&
          tabController.state.value.tabs
              .any((tab) => tab.key == kTabLabelSettingPage)) {
        // The page is lazy: a first deep link must keep its requested
        // subpage even though the text navigation already exists.
        _pendingInitialSetting = initialPage;
        tabController.jumpToByKey(kTabLabelSettingPage);
        return;
      }
      tabController.add(TabInfo(
          key: kTabLabelSettingPage,
          label: kTabLabelSettingPage,
          page: DesktopSettingPage(
            key: const ValueKey(kTabLabelSettingPage),
            initialTabkey: initialPage,
          )));
    } catch (e) {
      debugPrintStack(label: '$e');
    }
  }
}

class _DesktopTabPageState extends State<DesktopTabPage>
    with WidgetsBindingObserver {
  final tabController = DesktopTabController(tabType: DesktopTabType.main);
  final _serviceStopped = false.obs;
  final _statusBlock = false.obs;
  bool _sidebarCollapsed = false;

  _DesktopTabPageState() {
    RemoteCountState.init();
    Get.put<DesktopTabController>(tabController);
    tabController.add(TabInfo(
        key: kTabLabelHomePage,
        label: kTabLabelHomePage,
        closable: false,
        page: DesktopHomePage(
          key: const ValueKey(kTabLabelHomePage),
          workspaceNavigation: !bind.isIncomingOnly(),
          serviceStopped: _serviceStopped,
        )));
    if (DesktopTabPage._hasPersistentSettings) {
      DesktopTabPage._pendingInitialSetting = SettingsTabKey.general;
      tabController.add(
        TabInfo(
          key: kTabLabelSettingPage,
          label: kTabLabelSettingPage,
          closable: false,
          page: Builder(
            builder: (_) => DesktopSettingPage(
              key: const ValueKey(kTabLabelSettingPage),
              initialTabkey: DesktopTabPage._pendingInitialSetting,
            ),
          ),
        ),
        select: false,
      );
    }
    if (bind.isIncomingOnly()) {
      tabController.onSelected = (key) {
        if (key == kTabLabelHomePage) {
          windowManager.setSize(getIncomingOnlyHomeSize());
          setResizable(false);
        } else {
          windowManager.setSize(getIncomingOnlySettingsSize());
          setResizable(true);
        }
      };
    }
  }

  @override
  void initState() {
    super.initState();
    if (!bind.isIncomingOnly()) WidgetsBinding.instance.addObserver(this);
    // HardwareKeyboard.instance.addHandler(_handleKeyEvent);
  }

  /*
  bool _handleKeyEvent(KeyEvent event) {
    if (!mouseIn && event is KeyDownEvent) {
      print('key down: ${event.logicalKey}');
      shouldBeBlocked(_block, canBeBlocked);
    }
    return false; // allow it to propagate
  }
  */

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.resumed && !bind.isIncomingOnly()) {
      shouldBeBlocked(_statusBlock, canBeBlocked);
    }
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    // HardwareKeyboard.instance.removeHandler(_handleKeyEvent);
    Get.delete<DesktopTabController>();

    super.dispose();
  }

  // Only the main window uses this workspace. The existing DesktopTab
  // controller/PageView still owns lazy pages, selected keys and deep links.
  Widget _workspace(Widget page) {
    return LayoutBuilder(builder: (context, constraints) {
      final compact = constraints.maxWidth < AppBreakpoints.compact;
      final railWidth = _sidebarCollapsed
          ? 88.0
          : constraints.maxWidth < AppBreakpoints.medium
              ? 144.0
              : 172.0;
      final nav = Obx(() {
        final state = tabController.state.value;
        final selected = state.tabs[state.selected].key;
        final settingsIndex =
            state.tabs.indexWhere((tab) => tab.key == kTabLabelSettingPage);
        final canSettings = !bind.isDisableSettings();
        Widget item(String key, ZZDeskGlyph glyph, VoidCallback open) =>
            DesktopNavigationItem(
              navigationKey: 'workspace-nav-$key',
              label: translate(key),
              glyph: glyph,
              selected: selected == key,
              centered: compact,
              iconOnly: !compact && _sidebarCollapsed,
              onPressed: open,
            );

        final home = item(kTabLabelHomePage, ZZDeskGlyph.home,
            () => tabController.jumpToByKey(kTabLabelHomePage));
        final settings =
            item(kTabLabelSettingPage, ZZDeskGlyph.titleSettings, () {
          if (settingsIndex >= 0) {
            tabController.jumpToByKey(kTabLabelSettingPage);
          } else {
            DesktopTabPage.onAddSetting();
          }
        });
        final closableSettings =
            settingsIndex >= 0 && state.tabs[settingsIndex].closable;
        final settingsEntry = closableSettings
            ? Flex(
                direction: !compact && _sidebarCollapsed
                    ? Axis.vertical
                    : Axis.horizontal,
                children: [
                    if (!compact && _sidebarCollapsed)
                      settings
                    else
                      Expanded(child: settings),
                    IconButton(
                      tooltip: translate('Close'),
                      icon: const ZZDeskIcon(ZZDeskGlyph.close, size: 14),
                      onPressed: () => tabController.remove(settingsIndex),
                      constraints:
                          const BoxConstraints.tightFor(width: 32, height: 44),
                      padding: EdgeInsets.zero,
                    ),
                  ])
            : settings;
        final brandInNav =
            kUseCompatibleUiMode || !stateGlobal.showTabBar.value;
        // Neutral continuous navigation surface: selection is the visual
        // boundary, not another outlined card around the entire sidebar.
        return ColoredBox(
          key: const ValueKey('desktop-workspace-navigation-surface'),
          color: AppColors.sidebar(context),
          child: Padding(
            padding: EdgeInsets.symmetric(
              horizontal: AppSpacing.lg,
              vertical: compact ? AppSpacing.sm : AppSpacing.lg,
            ),
            child: compact
                ? Row(children: [
                    if (brandInNav) ...[
                      loadIcon(22),
                      const SizedBox(width: AppSpacing.sm)
                    ],
                    Expanded(child: home),
                    if (canSettings) ...[
                      const SizedBox(width: AppSpacing.xs),
                      Expanded(child: settingsEntry),
                    ],
                  ])
                : Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      if (brandInNav) ...[
                        Align(
                            alignment: Alignment.centerLeft,
                            child: loadIcon(28)),
                        const SizedBox(height: AppSpacing.lg),
                      ],
                      Align(
                        alignment: _sidebarCollapsed
                            ? Alignment.center
                            : AlignmentDirectional.centerStart,
                        child: Semantics(
                          button: true,
                          label: _sidebarCollapsed
                              ? MaterialLocalizations.of(context)
                                  .collapsedIconTapHint
                              : MaterialLocalizations.of(context)
                                  .expandedIconTapHint,
                          child: IconButton(
                            key: const ValueKey('desktop-sidebar-toggle'),
                            tooltip: _sidebarCollapsed
                                ? MaterialLocalizations.of(context)
                                    .collapsedIconTapHint
                                : MaterialLocalizations.of(context)
                                    .expandedIconTapHint,
                            constraints: const BoxConstraints.tightFor(
                                width: 44, height: 36),
                            onPressed: () => setState(
                                () => _sidebarCollapsed = !_sidebarCollapsed),
                            style: const ButtonStyle(
                                overlayColor:
                                    WidgetStatePropertyAll(Colors.transparent)),
                            icon: AppIcons.glyph(
                                _sidebarCollapsed ==
                                        (Directionality.of(context) ==
                                            TextDirection.ltr)
                                    ? ZZDeskGlyph.chevronRight
                                    : ZZDeskGlyph.chevronLeft,
                                size: 18,
                                color: AppColors.secondaryText(context)),
                          ),
                        ),
                      ),
                      const SizedBox(height: AppSpacing.xs),
                      home,
                      if (canSettings) ...[
                        const SizedBox(height: AppSpacing.xs),
                        settingsEntry,
                      ],
                    ],
                  ),
          ),
        );
      });
      return Column(
        children: [
          Expanded(
            child: Flex(
              direction: compact ? Axis.vertical : Axis.horizontal,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                SizedBox(
                  key: const ValueKey('desktop-workspace-navigation'),
                  width: compact ? null : railWidth,
                  child: nav,
                ),
                if (compact)
                  Divider(height: 1, color: AppColors.separator(context))
                else
                  VerticalDivider(
                      width: 1, color: AppColors.separator(context)),
                Expanded(child: page),
              ],
            ),
          ),
          if (!bind.isOutgoingOnly()) ...[
            Divider(height: 1, color: AppColors.separator(context)),
            ColoredBox(
              color: AppColors.surface(context),
              // The original start-service action lived under the Home remote
              // input guard. Keep that exact guard even though status is now
              // visually anchored below the workspace and its navigation.
              child: buildRemoteBlock(
                block: _statusBlock,
                mask: true,
                use: canBeBlocked,
                child: Obx(() => OnlineStatusWidget(
                      serviceStopped: _serviceStopped,
                      showServiceAction:
                          tabController.state.value.selected == 0,
                    )),
              ),
            ),
          ],
        ],
      );
    });
  }

  @override
  Widget build(BuildContext context) {
    final mainWorkspace = !bind.isIncomingOnly();
    final tabWidget = Scaffold(
      backgroundColor: mainWorkspace
          ? AppColors.workspace(context)
          : Theme.of(context).colorScheme.background,
      body: DesktopTab(
        controller: tabController,
        showTitle: false,
        useWorkspaceNavigation: mainWorkspace,
        pageViewBuilder: mainWorkspace ? _workspace : null,
      ),
    );
    return isMacOS || kUseCompatibleUiMode
        ? tabWidget
        : Obx(
            () => DragToResizeArea(
              resizeEdgeSize: stateGlobal.resizeEdgeSize.value,
              enableResizeEdges: windowManagerEnableResizeEdges,
              child: tabWidget,
            ),
          );
  }
}
