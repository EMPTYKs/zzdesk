import 'dart:async';
import 'dart:math' as math;

import 'package:auto_size_text_field/auto_size_text_field.dart';
import 'package:flutter/material.dart';
import 'package:zzdesk/common/widgets/brand_icon.dart';
import 'package:zzdesk/common/formatter/id_formatter.dart';
import 'package:zzdesk/common/widgets/connection_page_title.dart';
import 'package:zzdesk/models/state_model.dart';
import 'package:get/get.dart';
import 'package:provider/provider.dart';
import 'package:url_launcher/url_launcher.dart';
import 'package:zzdesk/models/peer_model.dart';

import '../../common.dart';
import '../../common/widgets/peer_tab_page.dart';
import '../../common/widgets/autocomplete.dart';
import '../../consts.dart';
import '../../models/model.dart';
import '../../models/platform_model.dart';
import 'home_page.dart';

/// Connection page for connecting to a remote peer.
class ConnectionPage extends StatefulWidget implements PageShape {
  ConnectionPage({Key? key, required this.appBarActions}) : super(key: key);

  @override
  final icon = const ZZDeskIcon(ZZDeskGlyph.connection, size: 22);

  @override
  final title = translate("Connection");

  @override
  final List<Widget> appBarActions;

  @override
  State<ConnectionPage> createState() => _ConnectionPageState();
}

/// State for the connection page.
class _ConnectionPageState extends State<ConnectionPage> {
  /// Controller for the id input bar.
  final _idController = IDTextEditingController();
  final RxBool _idEmpty = true.obs;

  final FocusNode _idFocusNode = FocusNode();
  final TextEditingController _idEditingController = TextEditingController();

  final AllPeersLoader _allPeersLoader = AllPeersLoader();

  StreamSubscription? _uniLinksSubscription;

  // https://github.com/flutter/flutter/issues/157244
  Iterable<Peer> _autocompleteOpts = [];

  _ConnectionPageState() {
    if (!isWeb) _uniLinksSubscription = listenUniLinks();
    _idController.addListener(() {
      _idEmpty.value = _idController.text.isEmpty;
    });
    Get.put<IDTextEditingController>(_idController);
  }

  @override
  void initState() {
    super.initState();
    _allPeersLoader.init(setState);
    _idFocusNode.addListener(onFocusChanged);
    if (_idController.text.isEmpty) {
      WidgetsBinding.instance.addPostFrameCallback((_) async {
        final lastRemoteId = await bind.mainGetLastRemoteId();
        if (lastRemoteId != _idController.id) {
          setState(() {
            _idController.id = lastRemoteId;
          });
        }
      });
    }
    Get.put<TextEditingController>(_idEditingController);
  }

  @override
  Widget build(BuildContext context) {
    Provider.of<FfiModel>(context);
    return CustomScrollView(
      slivers: [
        SliverList(
            delegate: SliverChildListDelegate([
          if (!bind.isCustomClient() && !isIOS)
            Obx(() => _buildUpdateUI(stateGlobal.updateUrl.value)),
          _buildRemoteIDTextField(),
        ])),
        SliverFillRemaining(
          hasScrollBody: true,
          child: PeerTabPage(),
        )
      ],
    ).marginOnly(top: 2, left: 20, right: 20);
  }

  /// Callback for the connect button.
  /// Connects to the selected peer.
  void onConnect() {
    var id = _idController.id;
    connect(context, id);
  }

  void onFocusChanged() {
    _idEmpty.value = _idEditingController.text.isEmpty;
    if (_idFocusNode.hasFocus) {
      if (_allPeersLoader.needLoad) {
        _allPeersLoader.getAllPeers();
      }

      final textLength = _idEditingController.value.text.length;
      // Select all to facilitate removing text, just following the behavior of address input of chrome.
      _idEditingController.selection =
          TextSelection(baseOffset: 0, extentOffset: textLength);
    }
  }

  /// UI for software update.
  /// If _updateUrl] is not empty, shows a button to update the software.
  Widget _buildUpdateUI(String updateUrl) {
    return updateUrl.isEmpty
        ? const SizedBox(height: 0)
        : InkWell(
            onTap: () async {
              final url = '';
              // https://pub.dev/packages/url_launcher#configuration
              // https://developer.android.com/training/package-visibility/use-cases#open-urls-custom-tabs
              //
              // `await launchUrl(Uri.parse(url))` can also run if skip
              // 1. The following check
              // 2. `<action android:name="android.support.customtabs.action.CustomTabsService" />` in AndroidManifest.xml
              //
              // But it is better to add the check.
              await launchUrl(Uri.parse(url));
            },
            child: Container(
                alignment: AlignmentDirectional.center,
                width: double.infinity,
                margin: const EdgeInsets.only(top: 8),
                decoration: BoxDecoration(
                  color: MyTheme.brandAction.withOpacity(0.06),
                  border: Border.all(color: mobileBrandLine(context)),
                  borderRadius: BorderRadius.circular(8),
                ),
                padding: const EdgeInsets.symmetric(vertical: 12),
                child: Text(translate('Download new version'),
                    style: TextStyle(
                        color: mobileBrandActionColor(context),
                        fontWeight: FontWeight.bold))));
  }

  /// UI for the remote ID TextField.
  /// Search for a peer and connect to it if the id exists.
  Widget _buildRemoteIDTextField() {
    final w = MobileConnectionControls(
      androidTouchTargets: isAndroid,
      connectLabel: translate('Connect'),
      onConnect: onConnect,
      inputBuilder: (narrow) => RawAutocomplete<Peer>(
        optionsBuilder: (TextEditingValue textEditingValue) {
          if (textEditingValue.text == '') {
            _autocompleteOpts = const Iterable<Peer>.empty();
          } else if (_allPeersLoader.peers.isEmpty &&
              !_allPeersLoader.isPeersLoaded) {
            Peer emptyPeer = Peer(
              id: '',
              username: '',
              hostname: '',
              alias: '',
              platform: '',
              tags: [],
              hash: '',
              password: '',
              forceAlwaysRelay: false,
              rdpPort: '',
              rdpUsername: '',
              loginName: '',
              device_group_name: '',
              note: '',
            );
            _autocompleteOpts = [emptyPeer];
          } else {
            String textWithoutSpaces =
                textEditingValue.text.replaceAll(" ", "");
            if (int.tryParse(textWithoutSpaces) != null) {
              textEditingValue = TextEditingValue(
                text: textWithoutSpaces,
                selection: textEditingValue.selection,
              );
            }
            String textToFind = textEditingValue.text.toLowerCase();

            _autocompleteOpts = _allPeersLoader.peers
                .where((peer) =>
                    peer.id.toLowerCase().contains(textToFind) ||
                    peer.username.toLowerCase().contains(textToFind) ||
                    peer.hostname.toLowerCase().contains(textToFind) ||
                    peer.alias.toLowerCase().contains(textToFind))
                .toList();
            _allPeersLoader.queryOnlines(_autocompleteOpts);
          }
          return _autocompleteOpts;
        },
        focusNode: _idFocusNode,
        textEditingController: _idEditingController,
        fieldViewBuilder: (BuildContext context,
            TextEditingController fieldTextEditingController,
            FocusNode fieldFocusNode,
            VoidCallback onFieldSubmitted) {
          if (fieldTextEditingController.text != _idController.text) {
            updateTextAndPreserveSelection(
                fieldTextEditingController, _idController.text);
          }
          return MobileRemoteIdField(
            androidTouchTargets: isAndroid,
            controller: fieldTextEditingController,
            focusNode: fieldFocusNode,
            narrow: narrow,
            hintText: translate('Remote ID'),
            idEmpty: _idEmpty,
            clearLabel: translate('Clear'),
            onClear: () => setState(_idController.clear),
            onChanged: (text) => _idController.id = text,
            onSubmitted: (_) => onConnect(),
          );
        },
        onSelected: (option) {
          setState(() {
            _idController.id = option.id;
            FocusScope.of(context).unfocus();
          });
        },
        optionsViewBuilder: (BuildContext context,
            AutocompleteOnSelected<Peer> onSelected, Iterable<Peer> options) {
          options = _autocompleteOpts;
          double maxHeight = options.length * 50;
          if (options.length == 1) {
            maxHeight = 52;
          } else if (options.length == 3) {
            maxHeight = 146;
          } else if (options.length == 4) {
            maxHeight = 193;
          }
          maxHeight = maxHeight.clamp(0, 200);
          return Align(
              alignment: Alignment.topLeft,
              child: Container(
                  decoration: BoxDecoration(
                    boxShadow: [
                      BoxShadow(
                        color: Colors.black.withOpacity(0.10),
                        blurRadius: 16,
                        offset: const Offset(0, 5),
                      ),
                    ],
                  ),
                  child: ClipRRect(
                      borderRadius: BorderRadius.circular(10),
                      child: Material(
                          elevation: 0,
                          color: mobileBrandSurface(context),
                          shape: RoundedRectangleBorder(
                              borderRadius: BorderRadius.circular(10),
                              side:
                                  BorderSide(color: mobileBrandLine(context))),
                          child: ConstrainedBox(
                              constraints: BoxConstraints(
                                maxHeight: maxHeight,
                                maxWidth: 320,
                              ),
                              child: _allPeersLoader.peers.isEmpty &&
                                      !_allPeersLoader.isPeersLoaded
                                  ? Container(
                                      height: 80,
                                      child: Center(
                                          child: CircularProgressIndicator(
                                        strokeWidth: 2,
                                      )))
                                  : ListView(
                                      padding: EdgeInsets.only(top: 5),
                                      children: options
                                          .map((peer) => AutocompletePeerTile(
                                              onSelect: () => onSelected(peer),
                                              peer: peer))
                                          .toList(),
                                    ))))));
        },
      ),
    );
    final child =
        Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
      if (isWebDesktop)
        getConnectionPageTitle(context, true)
            .marginOnly(bottom: 10, top: 15, left: 12),
      if (!isWebDesktop)
        Text(
          translate('Control Remote Desktop'),
          style: Theme.of(context).textTheme.titleLarge,
        ).marginOnly(top: 26),
      w
    ]);
    return Align(
        alignment: Alignment.topCenter,
        child: Container(constraints: kMobilePageConstraints, child: child));
  }

  @override
  void dispose() {
    _uniLinksSubscription?.cancel();
    _idController.dispose();
    _idFocusNode.removeListener(onFocusChanged);
    _allPeersLoader.clear();
    _idFocusNode.dispose();
    _idEditingController.dispose();
    if (Get.isRegistered<IDTextEditingController>()) {
      Get.delete<IDTextEditingController>();
    }
    if (Get.isRegistered<TextEditingController>()) {
      Get.delete<TextEditingController>();
    }
    super.dispose();
  }
}

/// Keep the approved 46dp painted size at normal text scale. Larger system
/// text is never squeezed back into the normal-size controls.
double mobileConnectionScale(BuildContext context) =>
    math.max(1.0, MediaQuery.textScalerOf(context).scale(14) / 14);
double mobileConnectionVisualHeight(BuildContext context) =>
    46 + (mobileConnectionScale(context) - 1) * 24;

/// Compact mobile connection row. Android's extra 2dp hit height is outside
/// the 46dp painted control; normal layout stays in the same place.
class MobileConnectionControls extends StatelessWidget {
  const MobileConnectionControls({
    super.key,
    required this.androidTouchTargets,
    required this.connectLabel,
    required this.onConnect,
    required this.inputBuilder,
  });

  final bool androidTouchTargets;
  final String connectLabel;
  final VoidCallback onConnect;
  final Widget Function(bool narrow) inputBuilder;

  @override
  Widget build(BuildContext context) {
    return LayoutBuilder(builder: (context, constraints) {
      final narrow = constraints.maxWidth <= 330;
      final scale = mobileConnectionScale(context);
      final large = scale > 1.01;
      final fieldHeight = mobileConnectionVisualHeight(context);
      final baseWidth = narrow ? 68.0 : 80.0;
      final gap = narrow ? 6.0 : 8.0;
      final style = Theme.of(context).textTheme.labelLarge;
      final painter = TextPainter(
        text: TextSpan(text: connectLabel, style: style),
        textDirection: Directionality.of(context),
        textScaler: MediaQuery.textScalerOf(context),
      );
      var buttonWidth = baseWidth;
      var buttonHeight = fieldHeight;
      var stacked = false;
      if (large) {
        painter.layout();
        buttonWidth = math.max(baseWidth, painter.width + 16);
        // Keep room for the readable ID plus the stable internal clear slot.
        final minIdWidth = 116 * scale + (narrow ? 50 : 76);
        stacked = constraints.maxWidth - buttonWidth - gap < minIdWidth;
        if (stacked) buttonWidth = constraints.maxWidth;
        painter.layout(maxWidth: math.max(1, buttonWidth - 12));
        buttonHeight = math.max(fieldHeight, painter.height + 20);
      }
      painter.dispose();

      final tapInset =
          androidTouchTargets ? math.max(0.0, (48 - fieldHeight) / 2) : 0.0;
      final button = SizedBox(
        width: buttonWidth,
        child: FilledButton(
          style: FilledButton.styleFrom(
            backgroundColor: MyTheme.brandAction,
            foregroundColor: Colors.white,
            padding: const EdgeInsets.symmetric(horizontal: 6),
            minimumSize: Size.zero,
            fixedSize: Size(buttonWidth, buttonHeight),
            visualDensity: VisualDensity.standard,
            tapTargetSize: androidTouchTargets
                ? MaterialTapTargetSize.padded
                : MaterialTapTargetSize.shrinkWrap,
            shape: RoundedRectangleBorder(
              borderRadius: BorderRadius.circular(8),
            ),
          ).copyWith(
              overlayColor: mobileBrandOverlay(Colors.white),
              elevation: const WidgetStatePropertyAll(0)),
          onPressed: onConnect,
          child: large
              ? Text(connectLabel, textAlign: TextAlign.center)
              : FittedBox(
                  fit: BoxFit.scaleDown,
                  child: Text(connectLabel, maxLines: 1),
                ),
        ),
      );
      final field = inputBuilder(narrow);
      return Padding(
        padding: EdgeInsets.only(top: 12 - tapInset, bottom: 24 - tapInset),
        child: stacked
            ? Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [field, SizedBox(height: gap), button],
              )
            : Row(
                crossAxisAlignment: CrossAxisAlignment.center,
                children: [
                  Expanded(child: field),
                  SizedBox(width: gap),
                  button
                ],
              ),
      );
    });
  }
}

/// ID editor shared by the real autocomplete field and isolated visual tests.
/// Input formatting and frame/focus semantics stay with the original caller.
class MobileRemoteIdField extends StatelessWidget {
  const MobileRemoteIdField({
    super.key,
    required this.androidTouchTargets,
    required this.controller,
    required this.focusNode,
    required this.narrow,
    required this.hintText,
    required this.idEmpty,
    required this.clearLabel,
    required this.onClear,
    required this.onChanged,
    required this.onSubmitted,
  });

  final bool androidTouchTargets;
  final TextEditingController controller;
  final FocusNode focusNode;
  final bool narrow;
  final String hintText;
  final RxBool idEmpty;
  final String clearLabel;
  final VoidCallback onClear;
  final ValueChanged<String> onChanged;
  final ValueChanged<String> onSubmitted;

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    final visualHeight = mobileConnectionVisualHeight(context);
    final hitHeight =
        androidTouchTargets ? math.max(48.0, visualHeight) : visualHeight;
    final clearSize = androidTouchTargets ? 48.0 : 44.0;
    return SizedBox(
      height: hitHeight,
      child: Stack(
        alignment: Alignment.center,
        children: [
          Positioned.fill(
            child: Center(
              child: AnimatedBuilder(
                animation: focusNode,
                child: Row(
                  crossAxisAlignment: CrossAxisAlignment.center,
                  children: [
                    if (!narrow) ...[
                      ZZDeskIcon(ZZDeskGlyph.display,
                          size: 18, color: mobileBrandMuted(context)),
                      const SizedBox(width: 8),
                    ],
                    Expanded(
                      child: AutoSizeTextField(
                        controller: controller,
                        focusNode: focusNode,
                        minFontSize:
                            mobileConnectionScale(context) > 1.01 ? 14 : 12,
                        autocorrect: false,
                        enableSuggestions: false,
                        keyboardType: TextInputType.visiblePassword,
                        onChanged: onChanged,
                        style: TextStyle(
                          fontWeight: FontWeight.bold,
                          fontSize: 14,
                          color: colors.onSurface,
                        ),
                        textAlignVertical: TextAlignVertical.center,
                        decoration: InputDecoration(
                          hintText: hintText,
                          filled: false,
                          hintStyle: TextStyle(
                              fontSize: 13,
                              color: mobileBrandMuted(context),
                              fontWeight: FontWeight.w600),
                          isCollapsed: true,
                          contentPadding: EdgeInsets.zero,
                          border: InputBorder.none,
                          enabledBorder: InputBorder.none,
                          focusedBorder: InputBorder.none,
                          disabledBorder: InputBorder.none,
                          errorBorder: InputBorder.none,
                          focusedErrorBorder: InputBorder.none,
                        ),
                        inputFormatters: [IDTextInputFormatter()],
                        onSubmitted: onSubmitted,
                      ),
                    ),
                    const SizedBox(width: 4),
                    const SizedBox(width: 44),
                  ],
                ),
                builder: (context, child) => Container(
                  key: const ValueKey('mobile-remote-id-outline'),
                  height: visualHeight,
                  padding: const EdgeInsetsDirectional.only(start: 10, end: 1),
                  decoration: BoxDecoration(
                    color: mobileBrandSurface(context),
                    borderRadius: BorderRadius.circular(8),
                    border: Border.all(
                      color: focusNode.hasFocus
                          ? MyTheme.accent
                          : mobileBrandLine(context),
                    ),
                  ),
                  alignment: Alignment.center,
                  child: child,
                ),
              ),
            ),
          ),
          PositionedDirectional(
            end: androidTouchTargets ? 0 : 2,
            top: (hitHeight - clearSize) / 2,
            width: clearSize,
            height: clearSize,
            child: SizedBox(
              key: const ValueKey('mobile-id-clear-slot'),
              child: Obx(() => idEmpty.value
                  ? const SizedBox.shrink()
                  : TextFieldTapRegion(
                      child: IconButton(
                        key: const ValueKey('mobile-id-clear'),
                        tooltip: clearLabel,
                        icon: ZZDeskIcon(ZZDeskGlyph.close,
                            size: 18, color: mobileBrandMuted(context)),
                        constraints: BoxConstraints.tightFor(
                            width: clearSize, height: clearSize),
                        visualDensity: VisualDensity.standard,
                        padding: EdgeInsets.zero,
                        splashRadius: 20,
                        iconSize: 18,
                        onPressed: () {
                          onClear();
                          controller.clear();
                        },
                      ),
                    )),
            ),
          ),
        ],
      ),
    );
  }
}
