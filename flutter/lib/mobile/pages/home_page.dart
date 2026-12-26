import 'package:flutter/material.dart';
import 'package:flutter_svg/flutter_svg.dart';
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
      title: appTitle(),
      appBarActions: current.appBarActions,
      navigationKey: navigationBarKey,
      items: _pages
          .map((page) =>
              BottomNavigationBarItem(icon: page.icon, label: page.title))
          .toList(),
      currentIndex: _selectedIndex,
      onSelect: (index) => setState(() => _selectedIndex = index),
      isSettings: current is SettingsPage,
      body: current,
    );
  }

  Widget appTitle() => MobileHomeBrandTitle(name: bind.mainGetAppNameSync());
}

/// The ordinary mobile Home shell, separate from page-specific FFI.
/// Selection ownership remains with HomePageState. Only the first tab can
/// leave Home with system Back; other tabs return to the first tab instead.
class MobileHomeShell extends StatelessWidget {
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
  });

  final Widget title;
  final List<BottomNavigationBarItem> items;
  final int currentIndex;
  final ValueChanged<int> onSelect;
  final bool isSettings;
  final Widget body;
  final List<Widget>? appBarActions;
  final Key? navigationKey;

  @override
  Widget build(BuildContext context) {
    return PopScope<Object?>(
      canPop: currentIndex == 0,
      onPopInvokedWithResult: (didPop, _) {
        if (!didPop && currentIndex != 0) onSelect(0);
      },
      child: Scaffold(
        appBar:
            mobileBrandAppBar(context, title: title, actions: appBarActions),
        bottomNavigationBar: items.length < 2
            ? null
            : MobileHomeNavigation(
                navigationKey: navigationKey,
                items: items,
                currentIndex: currentIndex,
                onTap: onSelect,
              ),
        body: LayoutBuilder(builder: (context, constraints) {
          // Keep settings readable on tablets; connection devices and sharing
          // still use the full available width, and phones stay unchanged.
          if (!isSettings || constraints.maxWidth < 768) return body;
          return Align(
            alignment: Alignment.topCenter,
            child: SizedBox(width: 720, child: body),
          );
        }),
      ),
    );
  }
}

/// Mobile-only review tokens; no effect on native desktop or remote canvas.
Color mobileBrandSurface(BuildContext context) =>
    Theme.of(context).brightness == Brightness.dark
        ? const Color(0xFF18191E)
        : Colors.white;

Color mobileBrandLine(BuildContext context) =>
    Theme.of(context).brightness == Brightness.dark
        ? const Color(0xFF363840)
        : const Color(0xFFD6D8DE);

Color mobileBrandMuted(BuildContext context) =>
    Theme.of(context).brightness == Brightness.dark
        ? const Color(0xFFB0B5BF)
        : const Color(0xFF70747D);

/// Shared mobile action/selection ink; the original light/dark values are retained.
Color mobileBrandActionColor(BuildContext context) =>
    Theme.of(context).brightness == Brightness.dark
        ? const Color(0xFF72AFFF)
        : MyTheme.brandAction;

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
      elevation: 3,
      shadowColor: Colors.black.withOpacity(0.15),
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(10),
        side: BorderSide(color: mobileBrandLine(context)),
      ),
      menuPadding: const EdgeInsets.symmetric(vertical: 4),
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
  final color = Theme.of(context).brightness == Brightness.dark
      ? const Color(0xFFFFA0A0)
      : const Color(0xFFB42318);
  return OutlinedButton.styleFrom(
    foregroundColor: color,
    side: BorderSide(color: color.withOpacity(0.40)),
    minimumSize: const Size(0, 44),
    padding: const EdgeInsets.symmetric(horizontal: 12),
    shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(8)),
  ).copyWith(overlayColor: mobileBrandOverlay(color));
}

AppBar mobileBrandAppBar(
  BuildContext context, {
  required Widget title,
  List<Widget>? actions,
}) =>
    AppBar(
      toolbarHeight: 64,
      centerTitle: false,
      titleSpacing: 20,
      backgroundColor: mobileBrandSurface(context),
      foregroundColor: Theme.of(context).colorScheme.onSurface,
      elevation: 0,
      shape: Border(bottom: BorderSide(color: mobileBrandLine(context))),
      title: title,
      actions: actions,
    );

/// Product logo and title; OS/session windows retain their own native titles.
class MobileHomeBrandTitle extends StatelessWidget {
  const MobileHomeBrandTitle({super.key, required this.name});
  final String name;

  @override
  Widget build(BuildContext context) {
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        SvgPicture.asset('assets/icon.svg', width: 32, height: 32),
        const SizedBox(width: 8),
        Flexible(
          child: Text(
            name,
            overflow: TextOverflow.ellipsis,
            style: TextStyle(
                fontSize: 19, color: Theme.of(context).colorScheme.onSurface),
          ),
        )
      ],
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
    return Container(
      foregroundDecoration: BoxDecoration(
        border: Border(top: BorderSide(color: mobileBrandLine(context))),
      ),
      child: Theme(
          data: mobileBrandInteractionTheme(context),
          child: BottomNavigationBar(
            key: navigationKey,
            items: items,
            currentIndex: currentIndex,
            type: BottomNavigationBarType.fixed,
            backgroundColor: mobileBrandSurface(context),
            selectedItemColor: mobileBrandActionColor(context),
            unselectedItemColor: mobileBrandMuted(context),
            elevation: 0,
            selectedFontSize: 11,
            unselectedFontSize: 11,
            onTap: onTap,
          )),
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
