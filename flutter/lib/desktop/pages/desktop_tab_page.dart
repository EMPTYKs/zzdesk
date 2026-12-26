import 'package:flutter/material.dart';
import 'package:zzdesk/common.dart';
import 'package:zzdesk/common/widgets/brand_icon.dart';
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

class _DesktopTabPageState extends State<DesktopTabPage> {
  final tabController = DesktopTabController(tabType: DesktopTabType.main);

  _DesktopTabPageState() {
    RemoteCountState.init();
    Get.put<DesktopTabController>(tabController);
    tabController.add(TabInfo(
        key: kTabLabelHomePage,
        label: kTabLabelHomePage,
        closable: false,
        page: DesktopHomePage(
          key: const ValueKey(kTabLabelHomePage),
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
  void dispose() {
    // HardwareKeyboard.instance.removeHandler(_handleKeyEvent);
    Get.delete<DesktopTabController>();

    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final nativeWindows = isWindows && !kUseCompatibleUiMode;
    final tabWidget = Container(
        child: Scaffold(
            backgroundColor: bind.isIncomingOnly()
                ? Theme.of(context).colorScheme.background
                : Theme.of(context).scaffoldBackgroundColor,
            body: DesktopTab(
              controller: tabController,
              showTitle: !isWindows && !bind.isIncomingOnly(),
              tail: DesktopTabPage._hasPersistentSettings
                  ? null
                  : Offstage(
                      offstage:
                          bind.isIncomingOnly() || bind.isDisableSettings(),
                      child: Tooltip(
                        message: translate('Settings'),
                        child: Semantics(
                          button: true,
                          child: Material(
                            color: Colors.transparent,
                            child: InkWell(
                              key: const ValueKey('desktop-title-settings'),
                              borderRadius: nativeWindows
                                  ? null
                                  : BorderRadius.circular(8),
                              hoverColor: nativeWindows
                                  ? MyTheme.tabbar(context).hoverColor
                                  : MyTheme.accent.withOpacity(0.08),
                              focusColor: nativeWindows
                                  ? null
                                  : MyTheme.accent.withOpacity(0.14),
                              highlightColor: nativeWindows
                                  ? null
                                  : MyTheme.accent.withOpacity(0.14),
                              splashColor: nativeWindows
                                  ? null
                                  : MyTheme.accent.withOpacity(0.12),
                              onTap: DesktopTabPage.onAddSetting,
                              child: SizedBox(
                                width: nativeWindows
                                    ? kDesktopRemoteTabBarHeight - 1
                                    : 44,
                                height: nativeWindows
                                    ? kDesktopRemoteTabBarHeight - 1
                                    : 40,
                                child: Center(
                                  child: ZZDeskIcon(
                                    ZZDeskGlyph.titleSettings,
                                    size: nativeWindows ? 12 : 21,
                                    color: nativeWindows
                                        ? MyTheme.tabbar(context)
                                            .unSelectedIconColor
                                        : Theme.of(context)
                                            .colorScheme
                                            .onSurface
                                            .withOpacity(0.78),
                                  ),
                                ),
                              ),
                            ),
                          ),
                        ),
                      ),
                    ),
            )));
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
