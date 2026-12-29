import 'package:flutter/foundation.dart' show defaultTargetPlatform;
import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:zzdesk/common/widgets/dialog.dart';
import 'package:zzdesk/common/widgets/brand_icon.dart';
import 'package:zzdesk/common/widgets/app_design.dart';
import 'package:zzdesk/consts.dart';
import 'package:zzdesk/models/peer_tab_model.dart';
import 'package:zzdesk/models/state_model.dart';
import 'package:get/get.dart';
import 'package:provider/provider.dart';

import '../../common.dart';
import '../../common/formatter/id_formatter.dart';
import '../../models/peer_model.dart';
import '../../models/platform_model.dart';
import '../../desktop/widgets/material_mod_popup_menu.dart' as mod_menu;
import '../../desktop/widgets/popup_menu.dart';
import 'device_workspace_dialog.dart';

typedef PopupMenuEntryBuilder = Future<List<mod_menu.PopupMenuEntry<String>>>
    Function(BuildContext);

enum PeerUiType { grid, tile, list }

final peerCardUiType = PeerUiType.grid.obs;

bool? hideUsernameOnCard;

// The shortcut and the existing context menu use the same persisted
// favourite list. A single cached read drives the icon, not a request per card.
final Rx<Set<String>?> peerFavoriteIds = Rx<Set<String>?>(null);
Future<void>? _favoriteMutation;
int _favoriteReadGeneration = 0;

Future<void> refreshPeerFavorites() async {
  final generation = ++_favoriteReadGeneration;
  try {
    final favs = await bind.mainGetFav();
    if (generation == _favoriteReadGeneration) {
      peerFavoriteIds.value = Set<String>.from(favs);
    }
  } catch (_) {
    // The original context menu remains available if the optional
    // visual shortcut cannot determine the current favourite state.
  }
}

Future<void> _changePeerFavorite(String id,
    {bool? favorite, Future<void> Function()? reload}) {
  final next = (_favoriteMutation ?? Future<void>.value()).then((_) async {
    try {
      final favs = (await bind.mainGetFav()).toList();
      final add = favorite ?? !favs.contains(id);
      final changed = add ? !favs.contains(id) : favs.contains(id);
      if (changed) {
        if (add) {
          favs.add(id);
        } else {
          favs.remove(id);
        }
        await bind.mainStoreFav(favs: favs);
        if (!add) await reload?.call();
      }
      ++_favoriteReadGeneration;
      peerFavoriteIds.value = Set<String>.from(favs);
      showToast(translate('Successful'));
    } catch (_) {
      showToast(translate('Failed'));
      await refreshPeerFavorites();
    }
  });
  _favoriteMutation = next;
  next.whenComplete(() {
    if (identical(_favoriteMutation, next)) _favoriteMutation = null;
  });
  return next;
}

class _PeerCard extends StatefulWidget {
  final Peer peer;
  final PeerTabIndex tab;
  final Function(BuildContext, String) connect;
  final PopupMenuEntryBuilder popupMenuEntryBuilder;

  const _PeerCard(
      {required this.peer,
      required this.tab,
      required this.connect,
      required this.popupMenuEntryBuilder,
      Key? key})
      : super(key: key);

  @override
  _PeerCardState createState() => _PeerCardState();
}

/// State for the connection page.
class _PeerCardState extends State<_PeerCard>
    with AutomaticKeepAliveClientMixin {
  var _menuPos = RelativeRect.fill;
  bool _hovered = false;
  bool _pressed = false;
  bool _favoritePending = false;
  static const double _radius = AppRadius.panel;
  static const double _platformRadius = AppRadius.control;

  @override
  Widget build(BuildContext context) {
    super.build(context);
    return Obx(() =>
        stateGlobal.isPortrait.isTrue ? _buildPortrait() : _buildLandscape());
  }

  bool get _usesAppleFeedback =>
      defaultTargetPlatform == TargetPlatform.iOS ||
      defaultTargetPlatform == TargetPlatform.macOS;

  void _showPressed(bool value) {
    if (mounted && _pressed != value) setState(() => _pressed = value);
  }

  Widget gestureDetector({required Widget child}) {
    final PeerTabModel peerTabModel = Provider.of(context);
    final peer = super.widget.peer;
    return GestureDetector(
        // Web card actions have their own semantics; preserve pointer double-clicks.
        excludeFromSemantics: isWebDesktop,
        // Visual feedback only: keep all existing single/double/long-tap
        // callbacks and nested Favorite/More gesture-arena behavior intact.
        onTapDown: _usesAppleFeedback ? (_) => _showPressed(true) : null,
        onTapUp: _usesAppleFeedback ? (_) => _showPressed(false) : null,
        onTapCancel: _usesAppleFeedback ? () => _showPressed(false) : null,
        onDoubleTap: peerTabModel.multiSelectionMode
            ? null
            : () => widget.connect(context, peer.id),
        onTap: () {
          if (peerTabModel.multiSelectionMode) {
            peerTabModel.select(peer);
          } else {
            if (isMobile) {
              widget.connect(context, peer.id);
            } else {
              peerTabModel.select(peer);
            }
          }
        },
        onLongPress: () => peerTabModel.select(peer),
        child: child);
  }

  Widget _buildPortrait() =>
      gestureDetector(child: _peerSurface(widget.peer, portrait: true));

  Widget _buildLandscape() => MouseRegion(
        onEnter: (_) => setState(() => _hovered = true),
        onExit: (_) => setState(() => _hovered = false),
        child: gestureDetector(
            child: Obx(() => _peerSurface(widget.peer,
                portrait: false,
                big: peerCardUiType.value == PeerUiType.grid))),
      );

  Widget _peerSurface(Peer peer, {required bool portrait, bool big = false}) {
    hideUsernameOnCard ??=
        bind.mainGetBuildinOption(key: kHideUsernameOnCard) == 'Y';
    final name = hideUsernameOnCard == true
        ? peer.hostname
        : '${peer.username}${peer.username.isNotEmpty && peer.hostname.isNotEmpty ? '@' : ''}${peer.hostname}';
    final label = peer.alias.isNotEmpty
        ? peer.alias
        : (name.isNotEmpty ? name : formatID(peer.id));
    final theme = Theme.of(context);
    final peerTab = Provider.of<PeerTabModel>(context);
    final selected =
        peerTab.multiSelectionMode && peerTab.isPeerSelected(peer.id);
    final line = MyTheme.separator(context);
    final lineColor = selected
        ? MyTheme.accent
        : (_hovered ? AppColors.inputOutline(context) : line);
    final tileWidth = portrait ? 52.0 : (big ? 76.0 : 52.0);
    final tileHeight = portrait ? 52.0 : double.infinity;
    final meta = '${formatID(peer.id)} \u00B7 ${peer.platform}';
    final accessiblePortrait = portrait &&
        isMobile &&
        !isWeb &&
        MediaQuery.textScalerOf(context).scale(14) > 14 * 1.5;
    // On narrow phones with very large system text, devote the first row
    // to actual device name/ID; independent 44/48dp actions stay in a
    // separate right-aligned row instead of squeezing the text.
    final platformTile = Container(
      decoration: BoxDecoration(
        color: str2color('${peer.id}${peer.platform}', 0x7f),
        borderRadius: portrait
            ? BorderRadius.circular(_platformRadius)
            : const BorderRadius.horizontal(left: Radius.circular(_radius - 1)),
      ),
      alignment: Alignment.center,
      width: tileWidth,
      height: tileHeight,
      child: getPlatformImage(peer.platform,
          size: portrait ? 32 : (big ? 38 : 30)),
    );
    final details = Padding(
      padding: const EdgeInsets.symmetric(
          horizontal: AppSpacing.md, vertical: AppSpacing.xs),
      child: Tooltip(
        message: [label, if (name.isNotEmpty && name != label) name, meta]
            .join('\n'),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          mainAxisAlignment: MainAxisAlignment.center,
          mainAxisSize: MainAxisSize.min,
          children: [
            Text(label,
                maxLines: accessiblePortrait ? 2 : 1,
                overflow: TextOverflow.ellipsis,
                style: theme.textTheme.titleSmall?.copyWith(
                    fontWeight: portrait && isMobile && !isWeb
                        ? AppTypography.medium
                        : FontWeight.w600)),
            const SizedBox(height: AppSpacing.xs),
            Row(children: [
              getOnline(5, peer.online),
              Expanded(
                  child: Text(meta,
                      maxLines: accessiblePortrait ? 2 : 1,
                      overflow: TextOverflow.ellipsis,
                      style: theme.textTheme.bodySmall
                          ?.copyWith(color: MyTheme.secondaryText(context)))),
            ]),
          ],
        ),
      ),
    );
    final actions = <Widget>[
      if (!peerTab.multiSelectionMode) _quickFavorite(peer, portrait),
      portrait
          ? checkBoxOrActionMorePortrait(peer)
          : checkBoxOrActionMoreLandscape(peer, isTile: !big),
    ];
    return AnimatedContainer(
      duration: AppAnimation.duration(context),
      curve: AppAnimation.curve,
      decoration: BoxDecoration(
        color: selected || _pressed
            ? MyTheme.activeTint(context)
            : (_hovered
                ? Color.lerp(
                    MyTheme.surface(context), MyTheme.workspace(context), 0.55)
                : MyTheme.surface(context)),
        borderRadius: portrait ? null : BorderRadius.circular(_radius),
        border: portrait
            ? Border(bottom: BorderSide(color: lineColor))
            : Border.all(color: lineColor),
      ),
      padding: EdgeInsets.only(
          top: portrait ? AppSpacing.sm : 0,
          bottom: portrait ? AppSpacing.sm : 0,
          left: portrait ? AppSpacing.sm : 0,
          right: AppSpacing.xs),
      clipBehavior: portrait ? Clip.none : Clip.antiAlias,
      child: accessiblePortrait
          ? Column(children: [
              Row(children: [platformTile, Expanded(child: details)]),
              Row(mainAxisAlignment: MainAxisAlignment.end, children: actions),
            ])
          : Row(children: [platformTile, Expanded(child: details), ...actions]),
    );
  }

  Future<void> _toggleFavorite(Peer peer) async {
    if (_favoritePending || peerFavoriteIds.value == null) return;
    setState(() => _favoritePending = true);
    await _changePeerFavorite(peer.id, reload: () async {
      if (widget.tab == PeerTabIndex.fav) await bind.mainLoadFavPeers();
    });
    if (mounted) setState(() => _favoritePending = false);
  }

  bool get _androidTouchTarget =>
      isMobile && defaultTargetPlatform == TargetPlatform.android;

  double _actionExtent(bool portrait) => _androidTouchTarget
      ? AppSpacing.touchAndroid
      : (portrait ? AppSpacing.touchIOS : 40);

  // Grow the two hit boxes toward the text, but keep the painted glyphs at
  // their original coordinates. Alignments use the free space beside the
  // 18/20px art, not a transform that would also move hit testing.
  double _favoriteAlignment(bool portrait) =>
      _androidTouchTarget && !portrait ? 0.8 : 0;

  Widget _quickFavorite(Peer peer, bool portrait) => Obx(() {
        final ids = peerFavoriteIds.value;
        final isFavorite =
            ids?.contains(peer.id) ?? (widget.tab == PeerTabIndex.fav);
        final enabled = ids != null && !_favoritePending;
        final button = IconButton(
          padding: EdgeInsets.zero,
          alignment: Alignment(_favoriteAlignment(portrait), 0),
          constraints: _androidTouchTarget
              ? const BoxConstraints.tightFor(width: 48, height: 48)
              : null,
          visualDensity: _androidTouchTarget ? VisualDensity.standard : null,
          hoverColor: Colors.transparent,
          focusColor: MyTheme.accent.withOpacity(0.12),
          highlightColor: MyTheme.accent.withOpacity(0.08),
          splashColor: Colors.transparent,
          tooltip: translate(
              isFavorite ? 'Remove from Favorites' : 'Add to Favorites'),
          onPressed: enabled ? () => _toggleFavorite(peer) : null,
          icon: ZZDeskIcon(
            isFavorite ? ZZDeskGlyph.starFilled : ZZDeskGlyph.star,
            size: 18,
            color: _favoriteVisualColor(context, isFavorite, enabled: enabled),
            outlineColor:
                _favoriteOutlineColor(context, isFavorite, enabled: enabled),
          ),
        );
        return SizedBox(
          width: _actionExtent(portrait),
          height: _actionExtent(portrait),
          child: enabled
              // Like the existing More shortcut, a primary pointer tap wins
              // immediately instead of waiting for the card's double-tap to
              // connect. Keyboard/semantics still belong to IconButton.
              ? RawGestureDetector(
                  excludeFromSemantics: true,
                  gestures: {
                    SerialTapGestureRecognizer:
                        GestureRecognizerFactoryWithHandlers<
                                SerialTapGestureRecognizer>(
                            () => SerialTapGestureRecognizer(
                                allowedButtonsFilter: (buttons) =>
                                    buttons == kPrimaryButton),
                            (recognizer) => recognizer.onSerialTapUp =
                                (_) => _toggleFavorite(peer)),
                  },
                  child: button,
                )
              : button,
        );
      });

  Widget checkBoxOrActionMorePortrait(Peer peer) {
    final PeerTabModel peerTabModel = Provider.of(context);
    final selected = peerTabModel.isPeerSelected(peer.id);
    if (peerTabModel.multiSelectionMode) {
      final checkbox = Padding(
        padding: const EdgeInsets.all(12),
        child: SizedBox.square(
            dimension: 24,
            child: Center(
                child: ZZDeskIcon(
                    selected
                        ? ZZDeskGlyph.checkboxChecked
                        : ZZDeskGlyph.checkbox,
                    size: 20,
                    color: selected ? MyTheme.brandAction : null))),
      );
      return isWebDesktop
          ? Semantics(
              container: true,
              label: formatID(peer.id),
              checked: selected,
              onTap: () => peerTabModel.select(peer),
              child: checkbox)
          : checkbox;
    } else {
      if (isWebDesktop) return _actionMoreWeb(peer);
      return _actionMoreTouch(peer, portrait: true);
    }
  }

  Widget _actionMoreTouch(Peer peer, {required bool portrait}) =>
      Builder(builder: (buttonContext) {
        final extent = _actionExtent(portrait);
        final glyphSize = portrait ? 20.0 : 18.0;
        final paintOffset = _androidTouchTarget && !portrait ? 4.0 : 0.0;
        void showMenu() {
          final box = buttonContext.findRenderObject() as RenderBox?;
          if (box == null || !box.hasSize) return;
          final point =
              box.localToGlobal(box.size.center(Offset(paintOffset, 0)));
          _menuPos =
              RelativeRect.fromLTRB(point.dx, point.dy, point.dx, point.dy);
          _showPeerMenu(peer.id);
        }

        // Like the favorite shortcut, consume a primary tap on More before
        // the enclosing card's double-tap recognizer can delay or capture it.
        // Keep the InkWell for keyboard and accessibility activation.
        return Semantics(
            button: true,
            label: translate('More'),
            child: RawGestureDetector(
              excludeFromSemantics: true,
              gestures: {
                SerialTapGestureRecognizer:
                    GestureRecognizerFactoryWithHandlers<
                            SerialTapGestureRecognizer>(
                        () => SerialTapGestureRecognizer(
                            allowedButtonsFilter: (buttons) =>
                                buttons == kPrimaryButton),
                        (recognizer) =>
                            recognizer.onSerialTapUp = (_) => showMenu()),
              },
              child: InkWell(
                borderRadius: BorderRadius.circular(8),
                hoverColor: Colors.transparent,
                focusColor: MyTheme.accent.withOpacity(0.12),
                highlightColor: MyTheme.accent.withOpacity(0.08),
                splashFactory: NoSplash.splashFactory,
                onTap: showMenu,
                child: SizedBox.square(
                    dimension: extent,
                    child: Align(
                        alignment: Alignment(
                            2 * paintOffset / (extent - glyphSize), 0),
                        child: ZZDeskIcon(ZZDeskGlyph.more, size: glyphSize))),
              ),
            ));
      });

  Widget checkBoxOrActionMoreLandscape(Peer peer, {required bool isTile}) {
    final PeerTabModel peerTabModel = Provider.of(context);
    final selected = peerTabModel.isPeerSelected(peer.id);
    if (peerTabModel.multiSelectionMode) {
      final icon = SizedBox.square(
          dimension: 24,
          child: Center(
              child: ZZDeskIcon(
                  selected ? ZZDeskGlyph.checkboxChecked : ZZDeskGlyph.checkbox,
                  size: 20,
                  color: selected ? MyTheme.brandAction : null)));
      final checkbox = isWebDesktop
          ? Semantics(
              container: true,
              label: formatID(peer.id),
              checked: selected,
              onTap: () => peerTabModel.select(peer),
              child: icon)
          : icon;
      bool last = peerTabModel.isShiftDown && peer.id == peerTabModel.lastId;
      double right = isTile ? 4 : 0;
      if (last) {
        return Container(
          decoration: BoxDecoration(
              border: Border.all(color: MyTheme.accent, width: 1)),
          child: checkbox,
        ).marginOnly(right: right);
      } else {
        return checkbox.marginOnly(right: right);
      }
    } else {
      if (isWebDesktop) return _actionMoreWeb(peer);
      return _androidTouchTarget
          ? _actionMoreTouch(peer, portrait: false)
          : _actionMore(peer);
    }
  }

  Widget _actionMore(Peer peer) => Listener(
      onPointerDown: (e) {
        final x = e.position.dx;
        final y = e.position.dy;
        _menuPos = RelativeRect.fromLTRB(x, y, x, y);
      },
      onPointerUp: (_) => _showPeerMenu(peer.id),
      child: build_more(context));

  Widget _actionMoreWeb(Peer peer) => Semantics(
      container: true,
      button: true,
      label: translate('More'),
      child: Builder(
          builder: (context) => build_more(context, onTap: () {
                final box = context.findRenderObject() as RenderBox;
                final position =
                    box.localToGlobal(box.size.center(Offset.zero));
                _menuPos = RelativeRect.fromLTRB(
                    position.dx, position.dy, position.dx, position.dy);
                _showPeerMenu(peer.id);
              })));

  /// Show the peer menu and handle user's choice.
  /// User might remove the peer or send a file to the peer.
  void _showPeerMenu(String id) async {
    await mod_menu.showMenu(
      context: context,
      position: _menuPos,
      items: await super.widget.popupMenuEntryBuilder(context),
      elevation: 3,
    );
  }

  @override
  bool get wantKeepAlive => true;
}

Color _favoriteVisualColor(BuildContext context, bool selected,
    {bool enabled = true}) {
  final dark = Theme.of(context).brightness == Brightness.dark;
  final color = selected
      ? (dark ? const Color(0xFFFFC451) : const Color(0xFFF5A623))
      : (dark ? const Color(0xFFAAAAAA) : const Color(0xFF737373));
  return enabled ? color : color.withOpacity(0.55);
}

// The bright filled light-theme gold itself has only ~2:1 contrast on
// white. Trace its precise silhouette with a deeper gold for a visible
// boundary while retaining the approved bright fill. The dark theme already
// has sufficient contrast and uses the original unchanged icon.
Color? _favoriteOutlineColor(BuildContext context, bool selected,
    {bool enabled = true}) {
  if (!selected || Theme.of(context).brightness == Brightness.dark) return null;
  const outline = Color(0xFFAC6800);
  return enabled ? outline : outline.withOpacity(0.55);
}

abstract class BasePeerCard extends StatelessWidget {
  final Peer peer;
  final PeerTabIndex tab;
  final EdgeInsets? menuPadding;

  BasePeerCard(
      {required this.peer, required this.tab, this.menuPadding, Key? key})
      : super(key: key);

  @override
  Widget build(BuildContext context) {
    return _PeerCard(
      peer: peer,
      tab: tab,
      connect: (BuildContext context, String id) =>
          connectInPeerTab(context, peer, tab),
      popupMenuEntryBuilder: _buildPopupMenuEntry,
    );
  }

  Future<List<mod_menu.PopupMenuEntry<String>>> _buildPopupMenuEntry(
          BuildContext context) async =>
      (await _buildMenuItems(context))
          .map((e) => e.build(
              context,
              const MenuConfig(
                  commonColor: CustomPopupMenuTheme.commonColor,
                  height: CustomPopupMenuTheme.height,
                  dividerHeight: CustomPopupMenuTheme.dividerHeight)))
          .expand((i) => i)
          .toList();

  @protected
  Future<List<MenuEntryBase<String>>> _buildMenuItems(BuildContext context);

  @protected
  Future<List<MenuEntryBase<String>>> _buildConnectionMenuItems(
      BuildContext context) async {
    final List<MenuEntryBase<String>> menuItems = [
      _connectAction(context),
      _transferFileAction(context),
      if (!isViewCameraMenuHidden()) _viewCameraAction(context),
      if (!isTerminalMenuHidden()) _terminalAction(context),
    ];

    if (peer.platform == kPeerPlatformWindows && !isTerminalMenuHidden()) {
      menuItems.add(_terminalRunAsAdminAction(context));
    }

    if (isDesktop &&
        peer.platform != kPeerPlatformAndroid &&
        !isTcpTunnelingMenuHidden()) {
      menuItems.add(_tcpTunnelingAction(context));
    }
    if (isWindows &&
        peer.platform == kPeerPlatformWindows &&
        !isTcpTunnelingMenuHidden()) {
      menuItems.add(_rdpAction(context, peer.id));
    }
    menuItems.add(MenuEntryDivider<String>());
    menuItems.add(_requestApprovalAction(context));
    // menuItems.add(await _openNewConnInOptAction(peer.id));
    if (!isWeb) {
      menuItems.add(MenuEntryButton<String>(
        childBuilder: (style) => Text(translate('Add to device group'), style: style),
        proc: () async {
          if (context.mounted) await showDeviceWorkspace(context, addIds: [peer.id]);
        },
        padding: menuPadding,
        dismissOnClicked: true,
      ));
    }
    if (!isWeb) {
      menuItems.add(await _forceAlwaysRelayAction(peer.id));
    }
    return menuItems;
  }

  MenuEntryButton<String> _connectCommonAction(
    BuildContext context,
    String title, {
    bool isFileTransfer = false,
    bool isViewCamera = false,
    bool isTcpTunneling = false,
    bool isRDP = false,
    bool isTerminal = false,
    bool isTerminalRunAsAdmin = false,
    String loginMethod = '',
  }) {
    return MenuEntryButton<String>(
      childBuilder: (TextStyle? style) => Text(title, style: style),
      proc: () {
        if (isTerminalRunAsAdmin) {
          setEnvTerminalAdmin();
        }
        connectInPeerTab(
          context,
          peer,
          tab,
          isFileTransfer: isFileTransfer,
          isViewCamera: isViewCamera,
          isTcpTunneling: isTcpTunneling,
          isRDP: isRDP,
          isTerminal: isTerminal || isTerminalRunAsAdmin,
          loginMethod: loginMethod,
        );
      },
      padding: menuPadding,
      dismissOnClicked: true,
    );
  }

  MenuEntryBase<String> _requestApprovalAction(BuildContext context) {
    MenuEntryButton<String> action(String title,
            {bool isFileTransfer = false,
            bool isViewCamera = false,
            bool isTcpTunneling = false,
            bool isRDP = false,
            bool isTerminal = false,
            bool isTerminalRunAsAdmin = false}) =>
        _connectCommonAction(
          context,
          isTerminal || isTerminalRunAsAdmin
              ? '${translate(title)} (beta)'
              : translate(title),
          isFileTransfer: isFileTransfer,
          isViewCamera: isViewCamera,
          isTcpTunneling: isTcpTunneling,
          isRDP: isRDP,
          isTerminal: isTerminal,
          isTerminalRunAsAdmin: isTerminalRunAsAdmin,
          loginMethod: 'request-approval',
        );

    return MenuEntrySubMenu<String>(
      text: translate('Request approval'),
      dismissParentOnCanceled: true,
      arrowScale: 1.0,
      padding: menuPadding,
      entries: [
        action('Connect'),
        action('Transfer file', isFileTransfer: true),
        if (!isViewCameraMenuHidden())
          action('View camera', isViewCamera: true),
        if (!isTerminalMenuHidden()) action('Terminal', isTerminal: true),
        if (peer.platform == kPeerPlatformWindows && !isTerminalMenuHidden())
          action('Terminal (Run as administrator)', isTerminalRunAsAdmin: true),
        if (isDesktop &&
            peer.platform != kPeerPlatformAndroid &&
            !isTcpTunnelingMenuHidden())
          action('TCP tunneling', isTcpTunneling: true),
        if (isWindows &&
            peer.platform == kPeerPlatformWindows &&
            !isTcpTunnelingMenuHidden())
          action('RDP', isRDP: true),
      ],
    );
  }

  @protected
  MenuEntryBase<String> _connectAction(BuildContext context) {
    return _connectCommonAction(
      context,
      peer.alias.isEmpty
          ? translate('Connect')
          : '${translate('Connect')} ${peer.id}',
    );
  }

  @protected
  MenuEntryBase<String> _transferFileAction(BuildContext context) {
    return _connectCommonAction(
      context,
      translate('Transfer file'),
      isFileTransfer: true,
    );
  }

  @protected
  MenuEntryBase<String> _viewCameraAction(BuildContext context) {
    return _connectCommonAction(
      context,
      translate('View camera'),
      isViewCamera: true,
    );
  }

  @protected
  MenuEntryBase<String> _terminalAction(BuildContext context) {
    return _connectCommonAction(
      context,
      '${translate('Terminal')} (beta)',
      isTerminal: true,
    );
  }

  @protected
  MenuEntryBase<String> _terminalRunAsAdminAction(BuildContext context) {
    return _connectCommonAction(
      context,
      '${translate('Terminal (Run as administrator)')} (beta)',
      isTerminalRunAsAdmin: true,
    );
  }

  @protected
  MenuEntryBase<String> _tcpTunnelingAction(BuildContext context) {
    return _connectCommonAction(
      context,
      translate('TCP tunneling'),
      isTcpTunneling: true,
    );
  }

  @protected
  MenuEntryBase<String> _rdpAction(BuildContext context, String id) {
    return MenuEntryButton<String>(
      childBuilder: (TextStyle? style) => Container(
          alignment: AlignmentDirectional.center,
          height: CustomPopupMenuTheme.height,
          child: Row(
            children: [
              Text(
                translate('RDP'),
                style: style,
              ),
              Expanded(
                  child: Align(
                alignment: Alignment.centerRight,
                child: Transform.scale(
                    scale: 0.8,
                    child: IconButton(
                      icon: const ZZDeskIcon(ZZDeskGlyph.edit, size: 22),
                      padding: EdgeInsets.zero,
                      constraints: const BoxConstraints(
                        minWidth: kMinInteractiveDimension - 8,
                        minHeight: kMinInteractiveDimension,
                      ),
                      onPressed: () {
                        if (Navigator.canPop(context)) {
                          Navigator.pop(context);
                        }
                        _rdpDialog(id);
                      },
                    )),
              ))
            ],
          )),
      proc: () {
        connectInPeerTab(context, peer, tab, isRDP: true);
      },
      padding: menuPadding,
      dismissOnClicked: true,
    );
  }

  @protected
  MenuEntryBase<String> _wolAction(String id) {
    return MenuEntryButton<String>(
      childBuilder: (TextStyle? style) => Text(
        translate('WOL'),
        style: style,
      ),
      proc: () {
        bind.mainWol(id: id);
      },
      padding: menuPadding,
      dismissOnClicked: true,
    );
  }

  /// Only available on Windows.
  @protected
  MenuEntryBase<String> _createShortCutAction(String id) {
    return MenuEntryButton<String>(
      childBuilder: (TextStyle? style) => Text(
        translate('Create desktop shortcut'),
        style: style,
      ),
      proc: () {
        bind.mainCreateShortcut(id: id);
        showToast(translate('Successful'));
      },
      padding: menuPadding,
      dismissOnClicked: true,
    );
  }

  Future<MenuEntryBase<String>> _openNewConnInAction(
      String id, String label, String key) async {
    return MenuEntrySwitch<String>(
      switchType: SwitchType.scheckbox,
      text: translate(label),
      getter: () async => mainGetPeerBoolOptionSync(id, key),
      setter: (bool v) async {
        await bind.mainSetPeerOption(
            id: id, key: key, value: bool2option(key, v));
        showToast(translate('Successful'));
      },
      padding: menuPadding,
      dismissOnClicked: true,
    );
  }

  _openInTabsAction(String id) async =>
      await _openNewConnInAction(id, 'Open in New Tab', kOptionOpenInTabs);

  _openInWindowsAction(String id) async => await _openNewConnInAction(
      id, 'Open in new window', kOptionOpenInWindows);

  // ignore: unused_element
  _openNewConnInOptAction(String id) async =>
      mainGetLocalBoolOptionSync(kOptionOpenNewConnInTabs)
          ? await _openInWindowsAction(id)
          : await _openInTabsAction(id);

  @protected
  Future<bool> _isForceAlwaysRelay(String id) async {
    return option2bool(kOptionForceAlwaysRelay,
        (await bind.mainGetPeerOption(id: id, key: kOptionForceAlwaysRelay)));
  }

  @protected
  Future<MenuEntryBase<String>> _forceAlwaysRelayAction(String id) async {
    return MenuEntrySwitch<String>(
      switchType: SwitchType.scheckbox,
      text: translate('Always connect via relay'),
      getter: () async {
        return await _isForceAlwaysRelay(id);
      },
      setter: (bool v) async {
        await bind.mainSetPeerOption(
            id: id,
            key: kOptionForceAlwaysRelay,
            value: bool2option(kOptionForceAlwaysRelay, v));
        showToast(translate('Successful'));
      },
      padding: menuPadding,
      dismissOnClicked: true,
    );
  }

  @protected
  MenuEntryBase<String> _renameAction(String id) {
    return MenuEntryButton<String>(
      childBuilder: (TextStyle? style) => Text(
        translate('Rename'),
        style: style,
      ),
      proc: () async {
        final String oldName;
        try {
          oldName = await _getAlias(id);
        } catch (_) {
          showToast(translate("Couldn't rename device. Please try again."));
          return;
        }
        renameDialog(
            oldName: oldName,
            onSubmit: (String newName) async {
              if (newName == oldName) return;
              try {
                // The alias belongs to the local config for this ID, not
                // to a particular tab or to the remote device itself.
                await bind.mainSetPeerAlias(id: id, alias: newName);
                if (await _getAlias(id) != newName) {
                  showToast(
                      translate("Couldn't rename device. Please try again."));
                  return;
                }
              } catch (_) {
                showToast(
                    translate("Couldn't rename device. Please try again."));
                return;
              }
              try {
                // One peer can be visible in all three lists. The native
                // loaders refresh their models from the same persisted alias.
                await Future.wait<void>([
                  bind.mainLoadRecentPeers(),
                  bind.mainLoadFavPeers(),
                  if (!isWeb) bind.mainLoadLanPeers(),
                ]);
                showToast(translate('Successful'));
              } catch (_) {
                // The persisted name was verified; only refreshing failed.
                showToast(translate(
                    'Name saved. Reopen the device list to refresh.'));
              }
            });
      },
      padding: menuPadding,
      dismissOnClicked: true,
    );
  }

  @protected
  MenuEntryBase<String> _removeAction(String id) {
    return MenuEntryButton<String>(
      childBuilder: (TextStyle? style) => Row(
        children: [
          Text(
            translate('Delete'),
            style: style?.copyWith(color: Colors.red),
          ),
          Expanded(
              child: Align(
            alignment: Alignment.centerRight,
            child: Transform.scale(
              scale: 0.8,
              child: const ZZDeskIcon(ZZDeskGlyph.delete,
                  size: 22, color: Colors.red),
            ),
          ).marginOnly(right: 4)),
        ],
      ),
      proc: () {
        onSubmit() async {
          switch (tab) {
            case PeerTabIndex.recent:
              await bind.mainRemovePeer(id: id);
              bind.mainLoadRecentPeers();
              break;
            case PeerTabIndex.fav:
              final favs = (await bind.mainGetFav()).toList();
              if (favs.remove(id)) {
                await bind.mainStoreFav(favs: favs);
                bind.mainLoadFavPeers();
              }
              break;
            case PeerTabIndex.lan:
              await bind.mainRemoveDiscovered(id: id);
              bind.mainLoadLanPeers();
              break;
          }
          showToast(translate('Successful'));
        }

        deleteConfirmDialog(onSubmit,
            '${translate('Delete')} "${peer.alias.isEmpty ? formatID(peer.id) : peer.alias}"?');
      },
      padding: menuPadding,
      dismissOnClicked: true,
    );
  }

  @protected
  MenuEntryBase<String> _unrememberPasswordAction(String id) {
    return MenuEntryButton<String>(
      childBuilder: (TextStyle? style) => Text(
        translate('Forget Password'),
        style: style,
      ),
      proc: () async {
        await bind.mainForgetPassword(id: id);
        showToast(translate('Successful'));
      },
      padding: menuPadding,
      dismissOnClicked: true,
    );
  }

  @protected
  MenuEntryBase<String> _addFavAction(String id) {
    return MenuEntryButton<String>(
      childBuilder: (TextStyle? style) => Row(
        children: [
          Text(
            translate('Add to Favorites'),
            style: style,
          ),
          Expanded(
              child: Align(
            alignment: Alignment.centerRight,
            child: Builder(
                builder: (context) => ZZDeskIcon(ZZDeskGlyph.star,
                    size: 18, color: _favoriteVisualColor(context, false))),
          ).marginOnly(right: 4)),
        ],
      ),
      proc: () {
        _changePeerFavorite(id, favorite: true);
      },
      padding: menuPadding,
      dismissOnClicked: true,
    );
  }

  @protected
  MenuEntryBase<String> _rmFavAction(
      String id, Future<void> Function() reloadFunc) {
    return MenuEntryButton<String>(
      childBuilder: (TextStyle? style) => Row(
        children: [
          Text(
            translate('Remove from Favorites'),
            style: style,
          ),
          Expanded(
              child: Align(
            alignment: Alignment.centerRight,
            child: Builder(
                builder: (context) => ZZDeskIcon(ZZDeskGlyph.starFilled,
                    size: 18,
                    color: _favoriteVisualColor(context, true),
                    outlineColor: _favoriteOutlineColor(context, true))),
          ).marginOnly(right: 4)),
        ],
      ),
      proc: () {
        _changePeerFavorite(id, favorite: false, reload: reloadFunc);
      },
      padding: menuPadding,
      dismissOnClicked: true,
    );
  }

  @protected
  Future<String> _getAlias(String id) async =>
      await bind.mainGetPeerOption(id: id, key: 'alias');
}

class RecentPeerCard extends BasePeerCard {
  RecentPeerCard({required Peer peer, EdgeInsets? menuPadding, Key? key})
      : super(
            peer: peer,
            tab: PeerTabIndex.recent,
            menuPadding: menuPadding,
            key: key);

  @override
  Future<List<MenuEntryBase<String>>> _buildMenuItems(
      BuildContext context) async {
    final List favs = (await bind.mainGetFav()).toList();

    final menuItems = await _buildConnectionMenuItems(context);
    menuItems.add(MenuEntryDivider());
    if (isWindows) {
      menuItems.add(_createShortCutAction(peer.id));
    }
    if (isMobile || isDesktop || isWebDesktop) {
      menuItems.add(_renameAction(peer.id));
    }
    if (await bind.mainPeerHasPassword(id: peer.id)) {
      menuItems.add(_unrememberPasswordAction(peer.id));
    }

    if (!favs.contains(peer.id)) {
      menuItems.add(_addFavAction(peer.id));
    } else {
      menuItems.add(_rmFavAction(peer.id, () async {}));
    }

    menuItems.add(MenuEntryDivider());
    menuItems.add(_removeAction(peer.id));
    return menuItems;
  }
}

class FavoritePeerCard extends BasePeerCard {
  FavoritePeerCard({required Peer peer, EdgeInsets? menuPadding, Key? key})
      : super(
            peer: peer,
            tab: PeerTabIndex.fav,
            menuPadding: menuPadding,
            key: key);

  @override
  Future<List<MenuEntryBase<String>>> _buildMenuItems(
      BuildContext context) async {
    final menuItems = await _buildConnectionMenuItems(context);
    menuItems.add(MenuEntryDivider());
    if (isWindows) {
      menuItems.add(_createShortCutAction(peer.id));
    }
    if (isMobile || isDesktop || isWebDesktop) {
      menuItems.add(_renameAction(peer.id));
    }
    if (await bind.mainPeerHasPassword(id: peer.id)) {
      menuItems.add(_unrememberPasswordAction(peer.id));
    }
    menuItems.add(_rmFavAction(peer.id, () async {
      await bind.mainLoadFavPeers();
    }));

    menuItems.add(MenuEntryDivider());
    menuItems.add(_removeAction(peer.id));
    return menuItems;
  }
}

class DiscoveredPeerCard extends BasePeerCard {
  DiscoveredPeerCard({required Peer peer, EdgeInsets? menuPadding, Key? key})
      : super(
            peer: peer,
            tab: PeerTabIndex.lan,
            menuPadding: menuPadding,
            key: key);

  @override
  Future<List<MenuEntryBase<String>>> _buildMenuItems(
      BuildContext context) async {
    final List favs = (await bind.mainGetFav()).toList();

    final menuItems = await _buildConnectionMenuItems(context);
    menuItems.add(MenuEntryDivider());
    menuItems.add(_wolAction(peer.id));
    if (isWindows) {
      menuItems.add(_createShortCutAction(peer.id));
    }
    if (isMobile || isDesktop || isWebDesktop) {
      menuItems.add(_renameAction(peer.id));
    }

    if (!favs.contains(peer.id)) {
      menuItems.add(_addFavAction(peer.id));
    } else {
      menuItems.add(_rmFavAction(peer.id, () async {}));
    }

    menuItems.add(MenuEntryDivider());
    menuItems.add(_removeAction(peer.id));
    return menuItems;
  }
}

void _rdpDialog(String id) async {
  final maxLength = bind.mainMaxEncryptLen();
  final port = await bind.mainGetPeerOption(id: id, key: 'rdp_port');
  final username = await bind.mainGetPeerOption(id: id, key: 'rdp_username');
  final portController = TextEditingController(text: port);
  final userController = TextEditingController(text: username);
  final passwordController = TextEditingController(
      text: await bind.mainGetPeerOption(id: id, key: 'rdp_password'));
  RxBool secure = true.obs;

  gFFI.dialogManager.show((setState, close, context) {
    submit() async {
      String port = portController.text.trim();
      String username = userController.text;
      String password = passwordController.text;
      await bind.mainSetPeerOption(id: id, key: 'rdp_port', value: port);
      await bind.mainSetPeerOption(
          id: id, key: 'rdp_username', value: username);
      await bind.mainSetPeerOption(
          id: id, key: 'rdp_password', value: password);
      showToast(translate('Successful'));
      close();
    }

    final inlineLabels =
        (isDesktop || isWebDesktop) && MediaQuery.sizeOf(context).width >= 560;
    return CustomAlertDialog(
      title: Text(translate('RDP Settings')),
      contentBoxConstraints: const BoxConstraints(maxWidth: 520),
      content: SizedBox(
        width: 520,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                inlineLabels
                    ? ConstrainedBox(
                        constraints: const BoxConstraints(minWidth: 140),
                        child: Text(
                          "${translate('Port')}:",
                          textAlign: TextAlign.right,
                        ).marginOnly(right: 10))
                    : SizedBox.shrink(),
                Expanded(
                  child: TextField(
                    inputFormatters: [
                      FilteringTextInputFormatter.allow(RegExp(
                          r'^([0-9]|[1-9]\d|[1-9]\d{2}|[1-9]\d{3}|[1-5]\d{4}|6[0-4]\d{3}|65[0-4]\d{2}|655[0-2]\d|6553[0-5])$'))
                    ],
                    decoration: InputDecoration(
                        labelText: inlineLabels ? null : translate('Port'),
                        hintText: '3389'),
                    controller: portController,
                    autofocus: true,
                  ).workaroundFreezeLinuxMint(),
                ),
              ],
            ).marginOnly(bottom: isDesktop ? 8 : 0),
            Obx(() => Row(
                  children: [
                    inlineLabels
                        ? ConstrainedBox(
                            constraints: const BoxConstraints(minWidth: 140),
                            child: Text(
                              "${translate('Username')}:",
                              textAlign: TextAlign.right,
                            ).marginOnly(right: 10))
                        : SizedBox.shrink(),
                    Expanded(
                      child: TextField(
                        decoration: InputDecoration(
                            labelText:
                                inlineLabels ? null : translate('Username')),
                        controller: userController,
                      ).workaroundFreezeLinuxMint(),
                    ),
                  ],
                ).marginOnly(bottom: stateGlobal.isPortrait.isFalse ? 8 : 0)),
            Obx(() => Row(
                  children: [
                    inlineLabels
                        ? ConstrainedBox(
                            constraints: const BoxConstraints(minWidth: 140),
                            child: Text(
                              "${translate('Password')}:",
                              textAlign: TextAlign.right,
                            ).marginOnly(right: 10))
                        : SizedBox.shrink(),
                    Expanded(
                      child: Obx(() => TextField(
                            obscureText: secure.value,
                            maxLength: maxLength,
                            decoration: InputDecoration(
                                labelText:
                                    inlineLabels ? null : translate('Password'),
                                suffixIcon: IconButton(
                                    onPressed: () =>
                                        secure.value = !secure.value,
                                    icon: ZZDeskIcon(
                                        secure.value
                                            ? ZZDeskGlyph.visibilityOff
                                            : ZZDeskGlyph.visibility,
                                        size: 18))),
                            controller: passwordController,
                          ).workaroundFreezeLinuxMint()),
                    ),
                  ],
                ))
          ],
        ),
      ),
      actions: [
        dialogButton("Cancel", onPressed: close, isOutline: true),
        dialogButton("OK", onPressed: submit),
      ],
      onSubmit: submit,
      onCancel: close,
    );
  });
}

Widget getOnline(double rightPadding, bool online) {
  return Tooltip(
      message: translate(online ? 'Online' : 'Offline'),
      waitDuration: const Duration(seconds: 1),
      child: Padding(
          padding: EdgeInsets.fromLTRB(0, 4, rightPadding, 4),
          child: CircleAvatar(
              radius: 3, backgroundColor: online ? Colors.green : kColorWarn)));
}

Widget build_more(BuildContext context,
    {bool invert = false, VoidCallback? onTap}) {
  final button = InkWell(
      borderRadius: BorderRadius.circular(8),
      splashFactory: NoSplash.splashFactory,
      hoverColor: Colors.transparent,
      focusColor: MyTheme.accent.withOpacity(0.12),
      highlightColor: MyTheme.accent.withOpacity(0.08),
      onTap: onTap ?? () {},
      child: Container(
          width: 40,
          height: 40,
          alignment: Alignment.center,
          decoration: BoxDecoration(
              borderRadius: BorderRadius.circular(8),
              color: invert
                  ? Theme.of(context).scaffoldBackgroundColor
                  : Colors.transparent),
          child: ZZDeskIcon(ZZDeskGlyph.more,
              size: 18,
              color: Theme.of(context)
                  .textTheme
                  .titleLarge
                  ?.color
                  ?.withOpacity(0.65))));
  if (onTap == null) return button;
  // Serial taps preserve cancellation without waiting for the card's double tap.
  return RawGestureDetector(
      excludeFromSemantics: true,
      gestures: {
        SerialTapGestureRecognizer:
            GestureRecognizerFactoryWithHandlers<SerialTapGestureRecognizer>(
                () => SerialTapGestureRecognizer(
                    allowedButtonsFilter: (buttons) =>
                        buttons == kPrimaryButton),
                (recognizer) => recognizer.onSerialTapUp = (_) => onTap()),
      },
      child: button);
}

void connectInPeerTab(BuildContext context, Peer peer, PeerTabIndex tab,
    {bool isFileTransfer = false,
    bool isViewCamera = false,
    bool isTcpTunneling = false,
    bool isRDP = false,
    bool isTerminal = false,
    String loginMethod = ''}) async {
  connect(context, peer.id,
      loginMethod: loginMethod,
      password: '',
      isSharedPassword: false,
      isFileTransfer: isFileTransfer,
      isTerminal: isTerminal,
      isViewCamera: isViewCamera,
      isTcpTunneling: isTcpTunneling,
      isRDP: isRDP);
}
