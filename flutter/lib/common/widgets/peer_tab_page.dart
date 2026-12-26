import 'dart:ui' as ui;

import 'package:bot_toast/bot_toast.dart';
import 'package:flutter/material.dart';
import 'package:zzdesk/common/widgets/dialog.dart';
import 'package:zzdesk/common/widgets/brand_icon.dart';
import 'package:zzdesk/common/widgets/peers_view.dart';
import 'package:zzdesk/common/widgets/peer_card.dart';
import 'package:zzdesk/consts.dart';
import 'package:zzdesk/desktop/widgets/popup_menu.dart';
import 'package:zzdesk/desktop/widgets/material_mod_popup_menu.dart'
    as mod_menu;
import 'package:zzdesk/desktop/widgets/tabbar_widget.dart';
import 'package:zzdesk/models/peer_tab_model.dart';
import 'package:zzdesk/models/state_model.dart';
import 'package:get/get.dart';
import 'package:provider/provider.dart';
import 'package:pull_down_button/pull_down_button.dart';

import '../../common.dart';
import '../../models/platform_model.dart';

class PeerTabPage extends StatefulWidget {
  const PeerTabPage({Key? key}) : super(key: key);
  @override
  State<PeerTabPage> createState() => _PeerTabPageState();
}

class _TabEntry {
  final Widget widget;
  final Function({dynamic hint})? load;
  _TabEntry(this.widget, [this.load]);
}

EdgeInsets? _menuPadding() {
  return (isDesktop || isWebDesktop) ? kDesktopMenuPadding : null;
}

class _PeerTabPageState extends State<PeerTabPage>
    with SingleTickerProviderStateMixin {
  final List<_TabEntry> entries = [
    _TabEntry(RecentPeersView(
      menuPadding: _menuPadding(),
    )),
    _TabEntry(FavoritePeersView(
      menuPadding: _menuPadding(),
    )),
    _TabEntry(DiscoveredPeersView(
      menuPadding: _menuPadding(),
    )),
  ];
  RelativeRect? mobileTabContextMenuPos;

  final isOptVisiableFixed = isOptionFixed(kOptionPeerTabVisible);

  _PeerTabPageState() {
    _loadLocalOptions();
  }

  void _loadLocalOptions() {
    final uiType = bind.getLocalFlutterOption(k: kOptionPeerCardUiType);
    if (uiType != '') {
      peerCardUiType.value = int.parse(uiType) == 0
          ? PeerUiType.grid
          : int.parse(uiType) == 1
              ? PeerUiType.tile
              : PeerUiType.list;
    }
  }

  @override
  void initState() {
    super.initState();
    refreshPeerFavorites();
  }

  Future<void> handleTabSelection(int tabIndex) async {
    if (tabIndex < entries.length) {
      if (tabIndex != gFFI.peerTabModel.currentTab) {
        gFFI.peerTabModel.setCurrentTabCachedPeers([]);
      }
      gFFI.peerTabModel.setCurrentTab(tabIndex);
      entries[tabIndex].load?.call(hint: false);
      refreshPeerFavorites();
    }
  }

  @override
  Widget build(BuildContext context) {
    final model = Provider.of<PeerTabModel>(context);
    final theme = Theme.of(context);
    return Column(
      textBaseline: TextBaseline.ideographic,
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Obx(() {
          final portrait = stateGlobal.isPortrait.isTrue;
          return SizedBox(
            height: 48,
            child: model.multiSelectionMode
                ? createMultiSelectionBar(model)
                : Row(
                    crossAxisAlignment: CrossAxisAlignment.center,
                    children: [
                      Expanded(
                        child: Text(translate('Accessible devices'),
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: theme.textTheme.titleMedium
                                ?.copyWith(fontSize: 18)),
                      ),
                      if (portrait)
                        ..._portraitRightActions(context)
                      else
                        ..._landscapeRightActions(context),
                    ],
                  ),
          );
        }),
        if (!model.multiSelectionMode)
          SizedBox(
              height: 44,
              child: visibleContextMenuListener(_createSwitchBar(context))),
        if (!model.multiSelectionMode)
          Divider(
              height: 1,
              thickness: 1,
              color: theme.brightness == Brightness.dark
                  ? const Color(0xFF363840)
                  : const Color(0xFFE8E8EC)),
        _createPeersView(),
      ],
    );
  }

  Widget _createSwitchBar(BuildContext context) {
    final model = Provider.of<PeerTabModel>(context);
    final count = model.visibleEnabledOrderedIndexs.length;
    if (count == 0) return const SizedBox.shrink();
    var counter = -1;
    final compact = stateGlobal.isPortrait.isTrue;
    final noMotion = MediaQuery.maybeOf(context)?.disableAnimations ?? false;
    return LayoutBuilder(builder: (context, limits) {
      final fixedWidth = compact
          ? (limits.maxWidth / count).clamp(44.0, 240.0).toDouble()
          : (limits.maxWidth / count).clamp(96.0, 136.0).toDouble();
      return ReorderableListView(
        buildDefaultDragHandles: false,
        onReorder: model.reorder,
        scrollDirection: Axis.horizontal,
        physics: const ClampingScrollPhysics(),
        children: model.visibleEnabledOrderedIndexs.map((t) {
          final selected = model.currentTab == t;
          final activeColor = selected
              ? MyTheme.brandAction
              : Theme.of(context).textTheme.bodyMedium?.color;
          counter += 1;
          return ReorderableDragStartListener(
            key: ValueKey(t),
            index: counter,
            child: Semantics(
              selected: selected,
              button: true,
              child: InkWell(
                onTap: isOptionFixed(kOptionPeerTabIndex)
                    ? null
                    : () async {
                        await handleTabSelection(t);
                        await bind.setLocalFlutterOption(
                            k: kOptionPeerTabIndex, v: t.toString());
                      },
                onLongPress: isMobile ? mobileShowTabVisibilityMenu : null,
                hoverColor: Colors.transparent,
                splashFactory: NoSplash.splashFactory,
                focusColor: MyTheme.accent.withOpacity(0.12),
                highlightColor: MyTheme.accent.withOpacity(0.06),
                child: AnimatedContainer(
                  duration: noMotion
                      ? Duration.zero
                      : const Duration(milliseconds: 140),
                  curve: Curves.easeOut,
                  width: fixedWidth,
                  alignment: Alignment.center,
                  decoration: BoxDecoration(
                    border: Border(
                        bottom: BorderSide(
                            width: 2,
                            color: selected
                                ? MyTheme.accent
                                : Colors.transparent)),
                  ),
                  child: Padding(
                    padding: const EdgeInsets.symmetric(horizontal: 5),
                    child: Text(model.tabTooltip(t),
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(
                            color: activeColor,
                            fontSize: 13,
                            fontWeight: FontWeight.normal)),
                  ),
                ),
              ),
            ),
          );
        }).toList(),
      );
    });
  }

  Widget _createPeersView() {
    final model = Provider.of<PeerTabModel>(context);
    Widget child;
    if (model.visibleEnabledOrderedIndexs.isEmpty) {
      child = visibleContextMenuListener(Row(
        children: [Expanded(child: InkWell())],
      ));
    } else {
      if (model.visibleEnabledOrderedIndexs.contains(model.currentTab)) {
        child = entries[model.currentTab].widget;
      } else {
        debugPrint("should not happen! currentTab not in visibleIndexs");
        Future.delayed(Duration.zero, () {
          model.setCurrentTab(model.visibleEnabledOrderedIndexs[0]);
        });
        child = entries[0].widget;
      }
    }
    return Expanded(
        child: child.marginSymmetric(
            vertical: (isDesktop || isWebDesktop) ? 12.0 : 6.0));
  }

  Widget _createPeerViewTypeSwitch(BuildContext context) {
    return PeerViewDropdown();
  }

  void mobileShowTabVisibilityMenu() {
    final model = gFFI.peerTabModel;
    final items = List<PopupMenuItem>.empty(growable: true);
    for (int i = 0; i < PeerTabModel.maxTabCount; i++) {
      if (!model.isEnabled[i]) continue;
      items.add(PopupMenuItem(
        height: kMinInteractiveDimension * 0.8,
        onTap: isOptVisiableFixed
            ? null
            : () => model.setTabVisible(i, !model.isVisibleEnabled[i]),
        enabled: !isOptVisiableFixed,
        child: Row(
          children: [
            Checkbox(
                value: model.isVisibleEnabled[i],
                onChanged: isOptVisiableFixed
                    ? null
                    : (_) {
                        model.setTabVisible(i, !model.isVisibleEnabled[i]);
                        if (Navigator.canPop(context)) {
                          Navigator.pop(context);
                        }
                      }),
            Expanded(child: Text(model.tabTooltip(i))),
          ],
        ),
      ));
    }
    if (mobileTabContextMenuPos != null) {
      showMenu(
          context: context, position: mobileTabContextMenuPos!, items: items);
    }
  }

  Widget visibleContextMenuListener(Widget child) {
    if (!(isDesktop || isWebDesktop)) {
      return GestureDetector(
        onLongPressDown: (e) {
          final x = e.globalPosition.dx;
          final y = e.globalPosition.dy;
          mobileTabContextMenuPos = RelativeRect.fromLTRB(x, y, x, y);
        },
        onLongPressUp: () {
          mobileShowTabVisibilityMenu();
        },
        child: child,
      );
    } else {
      return Listener(
          onPointerDown: (e) {
            if (e.kind != ui.PointerDeviceKind.mouse) {
              return;
            }
            if (e.buttons == 2) {
              showRightMenu(
                (CancelFunc cancelFunc) {
                  return visibleContextMenu(cancelFunc);
                },
                target: e.position,
              );
            }
          },
          child: child);
    }
  }

  Widget visibleContextMenu(CancelFunc cancelFunc) {
    final model = Provider.of<PeerTabModel>(context);
    final menu = List<MenuEntrySwitchSync>.empty(growable: true);
    for (int i = 0; i < model.orders.length; i++) {
      int tabIndex = model.orders[i];
      if (tabIndex < 0 || tabIndex >= PeerTabModel.maxTabCount) continue;
      if (!model.isEnabled[tabIndex]) continue;
      menu.add(MenuEntrySwitchSync(
          switchType: SwitchType.scheckbox,
          text: model.tabTooltip(tabIndex),
          currentValue: model.isVisibleEnabled[tabIndex],
          setter: (show) async {
            model.setTabVisible(tabIndex, show);
            // Do not hide the current menu (checkbox)
            // cancelFunc();
          },
          enabled: (!isOptVisiableFixed).obs));
    }
    return mod_menu.PopupMenu(
        items: menu
            .map((entry) => entry.build(
                context,
                const MenuConfig(
                  commonColor: MyTheme.accent,
                  height: 20.0,
                  dividerHeight: 12.0,
                )))
            .expand((i) => i)
            .toList());
  }

  Widget createMultiSelectionBar(PeerTabModel model) {
    return Row(
      mainAxisAlignment: MainAxisAlignment.spaceBetween,
      children: [
        Offstage(
          offstage: model.selectedPeers.isEmpty,
          child: Row(
            children: [
              deleteSelection(),
              addSelectionToFav(),
            ],
          ),
        ),
        Row(
          children: [
            selectionCount(model.selectedPeers.length),
            selectAll(model),
            closeSelection(),
          ],
        )
      ],
    );
  }

  Widget deleteSelection() {
    final model = Provider.of<PeerTabModel>(context);
    return _hoverAction(
        context: context,
        toolTip: translate('Delete'),
        onTap: () {
          onSubmit() async {
            final peers = model.selectedPeers;
            switch (model.currentTab) {
              case 0:
                for (var p in peers) {
                  await bind.mainRemovePeer(id: p.id);
                }
                bind.mainLoadRecentPeers();
                break;
              case 1:
                final favs = (await bind.mainGetFav()).toList();
                peers.map((p) {
                  favs.remove(p.id);
                }).toList();
                await bind.mainStoreFav(favs: favs);
                bind.mainLoadFavPeers();
                await refreshPeerFavorites();
                break;
              case 2:
                for (var p in peers) {
                  await bind.mainRemoveDiscovered(id: p.id);
                }
                bind.mainLoadLanPeers();
                break;
              default:
                break;
            }
            gFFI.peerTabModel.setMultiSelectionMode(false);
            showToast(translate('Successful'));
          }

          deleteConfirmDialog(onSubmit, translate('Delete'));
        },
        child: ZZDeskIcon(ZZDeskGlyph.delete, color: Colors.red));
  }

  Widget addSelectionToFav() {
    final model = Provider.of<PeerTabModel>(context);
    return Offstage(
      offstage:
          model.currentTab != PeerTabIndex.recent.index, // show based on recent
      child: _hoverAction(
        context: context,
        toolTip: translate('Add to Favorites'),
        onTap: () async {
          final peers = model.selectedPeers;
          final favs = (await bind.mainGetFav()).toList();
          for (var p in peers) {
            if (!favs.contains(p.id)) {
              favs.add(p.id);
            }
          }
          await bind.mainStoreFav(favs: favs);
          await refreshPeerFavorites();
          model.setMultiSelectionMode(false);
          showToast(translate('Successful'));
        },
        child: const ZZDeskIcon(ZZDeskGlyph.star, size: 18),
      ).marginOnly(left: !(isDesktop || isWebDesktop) ? 11 : 6),
    );
  }

  Widget selectionCount(int count) {
    return Align(
      alignment: Alignment.center,
      child: Text('$count ${translate('Selected')}'),
    );
  }

  Widget selectAll(PeerTabModel model) {
    return Offstage(
      offstage:
          model.selectedPeers.length >= model.currentTabCachedPeers.length,
      child: _hoverAction(
        context: context,
        toolTip: translate('Select All'),
        onTap: () {
          model.selectAll();
        },
        child: const ZZDeskIcon(ZZDeskGlyph.selectAll, size: 18),
      ).marginOnly(left: 6),
    );
  }

  Widget closeSelection() {
    final model = Provider.of<PeerTabModel>(context);
    return _hoverAction(
            context: context,
            toolTip: translate('Close'),
            onTap: () {
              model.setMultiSelectionMode(false);
            },
            child: const ZZDeskIcon(ZZDeskGlyph.close, size: 18))
        .marginOnly(left: 6);
  }

  List<Widget> _landscapeRightActions(BuildContext context) => [
        const PeerSearchBar().marginOnly(right: 6),
        _createPeerViewTypeSwitch(context),
        _deviceManagementMenu(context),
      ];

  List<Widget> _portraitRightActions(BuildContext context) => [
        const PeerSearchBar(),
        _deviceManagementMenu(context),
      ];

  // The approved header has one More entry, not separate duplicated
  // selection/sort buttons. The menu exposes the same existing actions and
  // still honours the original current-tab and empty-list restrictions.
  Widget _deviceManagementMenu(BuildContext context) {
    final model = Provider.of<PeerTabModel>(context);
    final canSelect = model.currentTabCachedPeers.isNotEmpty;
    final canSort = model.currentTab != PeerTabIndex.recent.index;
    return Builder(builder: (menuContext) {
      return _hoverAction(
        context: context,
        toolTip: translate('More'),
        child: const ZZDeskIcon(ZZDeskGlyph.more, size: 18),
        onTap: () async {
          final box = menuContext.findRenderObject() as RenderBox;
          final anchor = box.localToGlobal(box.size.center(Offset.zero));
          final items = <PopupMenuEntry<String>>[
            if (canSelect)
              PopupMenuItem<String>(
                value: 'select',
                child: Row(children: [
                  const ZZDeskIcon(ZZDeskGlyph.selectAll, size: 18),
                  const SizedBox(width: 10),
                  Expanded(child: Text(translate('Select'))),
                ]),
              ),
            if (canSort) ...[
              PopupMenuItem<String>(
                enabled: false,
                child: Text(translate('Sort by')),
              ),
              ...PeerSortType.values.map((value) => PopupMenuItem<String>(
                    value: 'sort:$value',
                    child: Row(children: [
                      Expanded(child: Text(translate(value))),
                      if (peerSort.value == value)
                        const ZZDeskIcon(ZZDeskGlyph.check, size: 16),
                    ]),
                  )),
            ],
            // Same original right-click/long-press tab visibility action,
            // also reachable from the approved More menu when a tab is hidden.
            ...List.generate(PeerTabModel.maxTabCount, (i) => i)
                .where((i) => model.isEnabled[i])
                .map((i) => PopupMenuItem<String>(
                      value: 'tab:$i',
                      enabled: !isOptVisiableFixed,
                      child: Row(children: [
                        SizedBox(
                            width: 18,
                            height: 18,
                            child: model.isVisibleEnabled[i]
                                ? const ZZDeskIcon(ZZDeskGlyph.check, size: 16)
                                : null),
                        const SizedBox(width: 10),
                        Expanded(child: Text(model.tabTooltip(i))),
                      ]),
                    )),
          ];
          if (items.isEmpty) return;
          final result = await showMenu<String>(
            context: menuContext,
            position: RelativeRect.fromLTRB(
                anchor.dx, anchor.dy, anchor.dx, anchor.dy),
            items: items,
            elevation: 3,
          );
          if (result == null || !mounted) return;
          if (result == 'select') {
            model.setMultiSelectionMode(true);
          } else if (result.startsWith('sort:')) {
            final value = result.substring(5);
            if (PeerSortType.values.contains(value)) {
              peerSort.value = value;
              await bind.setLocalFlutterOption(k: kOptionPeerSorting, v: value);
            }
          } else if (result.startsWith('tab:') && !isOptVisiableFixed) {
            final i = int.tryParse(result.substring(4));
            if (i != null &&
                i >= 0 &&
                i < PeerTabModel.maxTabCount &&
                model.isEnabled[i]) {
              model.setTabVisible(i, !model.isVisibleEnabled[i]);
            }
          }
        },
      );
    });
  }
}

class PeerSearchBar extends StatefulWidget {
  const PeerSearchBar({Key? key}) : super(key: key);

  @override
  State<StatefulWidget> createState() => _PeerSearchBarState();
}

class _PeerSearchBarState extends State<PeerSearchBar> {
  var drawer = false;
  final RxBool _focused = false.obs;
  final FocusNode _focusNode = FocusNode();

  @override
  void initState() {
    super.initState();
    _focusNode.addListener(() {
      _focused.value = _focusNode.hasFocus;
      if (_focusNode.hasFocus) {
        peerSearchTextController.selection = TextSelection(
            baseOffset: 0, extentOffset: peerSearchTextController.text.length);
      }
    });
  }

  @override
  void dispose() {
    _focusNode.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return drawer
        ? _buildSearchBar()
        : _hoverAction(
            context: context,
            toolTip: translate('Search'),
            padding: const EdgeInsets.only(right: 2),
            onTap: () {
              setState(() {
                drawer = true;
              });
            },
            child: ZZDeskIcon(
              ZZDeskGlyph.search,
              color: Theme.of(context)
                  .textTheme
                  .bodyMedium
                  ?.color
                  ?.withOpacity(0.7),
            ));
  }

  Widget _buildSearchBar() {
    return Obx(() => Container(
          width: stateGlobal.isPortrait.isTrue ? 120 : 140,
          decoration: BoxDecoration(
            color: Theme.of(context).colorScheme.background,
            borderRadius: BorderRadius.circular(6),
          ),
          child: Row(
            children: [
              Expanded(
                child: Row(
                  children: [
                    ZZDeskIcon(
                      ZZDeskGlyph.search,
                      color: Theme.of(context).hintColor,
                    ).marginSymmetric(horizontal: 4),
                    Expanded(
                      child: TextField(
                        autofocus: true,
                        controller: peerSearchTextController,
                        onChanged: (searchText) {
                          peerSearchText.value = searchText;
                        },
                        focusNode: _focusNode,
                        textAlign: TextAlign.start,
                        maxLines: 1,
                        cursorColor: Theme.of(context)
                            .textTheme
                            .titleLarge
                            ?.color
                            ?.withOpacity(0.5),
                        cursorHeight: 18,
                        cursorWidth: 1,
                        style: const TextStyle(fontSize: 14),
                        decoration: InputDecoration(
                          contentPadding:
                              const EdgeInsets.symmetric(vertical: 6),
                          hintText:
                              _focused.value ? null : translate("Search ID"),
                          hintStyle: TextStyle(
                              fontSize: 14, color: Theme.of(context).hintColor),
                          border: InputBorder.none,
                          hoverColor: Colors.transparent,
                          isDense: true,
                        ),
                      ).workaroundFreezeLinuxMint(),
                    ),
                    // Icon(Icons.close),
                    IconButton(
                      alignment: Alignment.centerRight,
                      padding: const EdgeInsets.only(right: 2),
                      hoverColor: Colors.transparent,
                      splashColor: Colors.transparent,
                      focusColor: MyTheme.accent.withOpacity(0.12),
                      onPressed: () {
                        setState(() {
                          peerSearchTextController.clear();
                          peerSearchText.value = "";
                          drawer = false;
                        });
                      },
                      icon: Tooltip(
                          message: translate('Close'),
                          child: ZZDeskIcon(ZZDeskGlyph.close,
                              size: 18, color: Theme.of(context).hintColor)),
                    ),
                  ],
                ),
              )
            ],
          ),
        ));
  }
}

class PeerViewDropdown extends StatefulWidget {
  const PeerViewDropdown({super.key});

  @override
  State<PeerViewDropdown> createState() => _PeerViewDropdownState();
}

class _PeerViewDropdownState extends State<PeerViewDropdown> {
  @override
  Widget build(BuildContext context) {
    final List<PeerUiType> types = [
      PeerUiType.grid,
      PeerUiType.tile,
      PeerUiType.list
    ];
    final style = TextStyle(
        color: Theme.of(context).textTheme.titleLarge?.color,
        fontSize: MenuConfig.fontSize,
        fontWeight: FontWeight.normal);
    List<PopupMenuEntry> items = List.empty(growable: true);
    items.add(PopupMenuItem(
        height: 36,
        enabled: false,
        child: Text(translate("Change view"), style: style)));
    for (var e in PeerUiType.values) {
      items.add(PopupMenuItem(
          height: 36,
          child: Obx(() => Center(
                child: SizedBox(
                  height: 36,
                  child: getRadio<PeerUiType>(
                      Tooltip(
                          message: translate(types.indexOf(e) == 0
                              ? 'Big tiles'
                              : types.indexOf(e) == 1
                                  ? 'Small tiles'
                                  : 'List'),
                          child: ZZDeskIcon(
                            e == PeerUiType.grid
                                ? ZZDeskGlyph.grid
                                : e == PeerUiType.list
                                    ? ZZDeskGlyph.list
                                    : ZZDeskGlyph.tiles,
                            size: 18,
                          )),
                      e,
                      peerCardUiType.value,
                      dense: true,
                      isOptionFixed(kOptionPeerCardUiType)
                          ? null
                          : (PeerUiType? v) async {
                              if (v != null) {
                                peerCardUiType.value = v;
                                setState(() {});
                                await bind.setLocalFlutterOption(
                                  k: kOptionPeerCardUiType,
                                  v: peerCardUiType.value.index.toString(),
                                );
                                if (Navigator.canPop(context)) {
                                  Navigator.pop(context);
                                }
                              }
                            }),
                ),
              ))));
    }

    var menuPos = RelativeRect.fromLTRB(0, 0, 0, 0);
    return _hoverAction(
        context: context,
        toolTip: translate('Change view'),
        child: ZZDeskIcon(
          peerCardUiType.value == PeerUiType.grid
              ? ZZDeskGlyph.grid
              : peerCardUiType.value == PeerUiType.list
                  ? ZZDeskGlyph.list
                  : ZZDeskGlyph.tiles,
          size: 18,
        ),
        onTapDown: (details) {
          final x = details.globalPosition.dx;
          final y = details.globalPosition.dy;
          menuPos = RelativeRect.fromLTRB(x, y, x, y);
        },
        onTap: () => showMenu(
              context: context,
              position: menuPos,
              items: items,
              elevation: 3,
            ));
  }
}

class PeerSortDropdown extends StatefulWidget {
  const PeerSortDropdown({super.key});

  @override
  State<PeerSortDropdown> createState() => _PeerSortDropdownState();
}

class _PeerSortDropdownState extends State<PeerSortDropdown> {
  _PeerSortDropdownState() {
    if (!PeerSortType.values.contains(peerSort.value)) {
      _loadLocalOptions();
    }
  }

  void _loadLocalOptions() {
    peerSort.value = PeerSortType.remoteId;
    bind.setLocalFlutterOption(
      k: kOptionPeerSorting,
      v: peerSort.value,
    );
  }

  @override
  Widget build(BuildContext context) {
    final style = TextStyle(
        color: Theme.of(context).textTheme.titleLarge?.color,
        fontSize: MenuConfig.fontSize,
        fontWeight: FontWeight.normal);
    List<PopupMenuEntry> items = List.empty(growable: true);
    items.add(PopupMenuItem(
        height: 36,
        enabled: false,
        child: Text(translate("Sort by"), style: style)));
    for (var e in PeerSortType.values) {
      items.add(PopupMenuItem(
          height: 36,
          child: Obx(() => Center(
                child: SizedBox(
                  height: 36,
                  child: getRadio(
                      Text(translate(e), style: style), e, peerSort.value,
                      dense: true, (String? v) async {
                    if (v != null) {
                      peerSort.value = v;
                      await bind.setLocalFlutterOption(
                        k: kOptionPeerSorting,
                        v: peerSort.value,
                      );
                    }
                  }),
                ),
              ))));
    }

    var menuPos = RelativeRect.fromLTRB(0, 0, 0, 0);
    return _hoverAction(
      context: context,
      toolTip: translate('Sort by'),
      child: const ZZDeskIcon(ZZDeskGlyph.sort, size: 18),
      onTapDown: (details) {
        final x = details.globalPosition.dx;
        final y = details.globalPosition.dy;
        menuPos = RelativeRect.fromLTRB(x, y, x, y);
      },
      onTap: () => showMenu(
        context: context,
        position: menuPos,
        items: items,
        elevation: 3,
      ),
    );
  }
}

class RefreshWidget extends StatefulWidget {
  final VoidCallback onPressed;
  final Widget child;
  final RxBool? spinning;
  const RefreshWidget(
      {super.key, required this.onPressed, required this.child, this.spinning});

  @override
  State<RefreshWidget> createState() => RefreshWidgetState();
}

class RefreshWidgetState extends State<RefreshWidget> {
  double turns = 0.0;
  bool hover = false;

  @override
  void initState() {
    super.initState();
    widget.spinning?.listen((v) {
      if (v && mounted) {
        setState(() {
          turns += 1;
        });
      }
    });
  }

  @override
  Widget build(BuildContext context) {
    final deco = BoxDecoration(
      color: Theme.of(context).colorScheme.background,
      borderRadius: BorderRadius.circular(6),
    );
    return AnimatedRotation(
        turns: turns,
        duration: const Duration(milliseconds: 200),
        onEnd: () {
          if (widget.spinning?.value == true && mounted) {
            setState(() => turns += 1.0);
          }
        },
        child: Container(
          padding: EdgeInsets.all(4.0),
          margin: EdgeInsets.symmetric(horizontal: 1),
          decoration: hover ? deco : null,
          child: InkWell(
              onTap: () {
                if (mounted) setState(() => turns += 1.0);
                widget.onPressed();
              },
              onHover: (value) {
                if (mounted) {
                  setState(() {
                    hover = value;
                  });
                }
              },
              child: widget.child),
        ));
  }
}

Widget _hoverAction(
    {required BuildContext context,
    required Widget child,
    required Function() onTap,
    required String toolTip,
    GestureTapDownCallback? onTapDown,
    EdgeInsetsGeometry padding = const EdgeInsets.all(4.0)}) {
  // Home header icons remain static on mouse hover. Focus and press retain
  // visible feedback; the device card itself owns the allowed hover state.
  return Tooltip(
    message: toolTip,
    child: Container(
      margin: const EdgeInsets.symmetric(horizontal: 1),
      child: InkWell(
        borderRadius: BorderRadius.circular(8),
        splashFactory: NoSplash.splashFactory,
        hoverColor: Colors.transparent,
        focusColor: MyTheme.accent.withOpacity(0.12),
        highlightColor: MyTheme.accent.withOpacity(0.08),
        onTap: onTap,
        onTapDown: onTapDown,
        child: Container(
            constraints: BoxConstraints(
                minWidth: stateGlobal.isPortrait.isTrue ? 44 : 40,
                minHeight: stateGlobal.isPortrait.isTrue ? 44 : 40),
            alignment: Alignment.center,
            padding: padding,
            child: child),
      ),
    ),
  );
}

class PullDownMenuEntryImpl extends StatelessWidget
    implements PullDownMenuEntry {
  final Widget child;
  const PullDownMenuEntryImpl({super.key, required this.child});

  @override
  Widget build(BuildContext context) {
    return child;
  }
}
