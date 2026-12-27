# ZZDesk adaptive design system

This is the production Flutter client system, not a separate sample application.
It preserves the existing device identity/logo and platform icons, local color
hash, routing, settings and connection behavior. Visual language: quiet,
low-saturation grouped surfaces, platform-appropriate navigation and controls;
no decorative gradients, new network calls, extra fonts, shaders or packages.

## Foundations

Use `flutter/lib/common/widgets/app_design.dart` and `MyTheme` in
`flutter/lib/common.dart` instead of new page-local color and geometry literals.

| Token | Light | Dark |
| --- | --- | --- |
| Workspace | #F5F6F8 | #17181B |
| Content surface | #FFFFFF | #232429 |
| Text | #20242C | #F0F1F3 |
| Secondary text | #636B78 | #B5BBC5 |
| Separator | #E1E4EA | #383A40 |
| Input outline | #87919F | #747E8B |
| Accent text | #0062CC | #78B8FF |
| Selected tint | #E7F0FE | #273B53 |
| Error | #B42318 | #FFA39C |
| Warning | #9A6700 | #F2B84B |
| Success | #17643C | #A8E8C2 |

The identity brand remains #0071FF; filled action uses #0062CC with white
foreground. Favorite gold and platform/device identity colors stay original.
Choose surface or separator rather than introducing new decorative shadows.

- AppTypography: 12 caption, 14 body, 16 section, 19 title; system font,
  primarily regular/medium weights. Honor OS text size in ordinary mobile UI.
- AppSpacing: 4/8/12/16/24/32. Android touch targets 48; iOS 44.
- AppRadius: 10 control, 12 menu, 14 panel, 24 pill.
- AppElevation: flat to 3 dp overlays with a subtle neutral shadow.
- AppIcons: 16/20/24 normalized glyph sizes, existing 69 local authored SVG
  assets via ZZDeskIcon (do not tint OS/brand identity artwork).
- AppAnimation: 140ms quick, 180ms standard, ease-out; zero duration with
  system Reduce Motion. No animation delays remote input or network actions.
- AppBreakpoints.classify: compact below 600, medium 600–899, expanded
  900–1199, wide 1200+. Use LayoutBuilder's **available content** width;
  not physical screen size.

## Components and integration

| Desired system role | Production implementation |
| --- | --- |
| AppButton | AppButton in app_design.dart; dialogButton delegates to it and keeps existing translation and action callbacks. Native buttons elsewhere use MyTheme. |
| AppCard | AppCard / shared surface, in actual desktop file manager and grouped peer surfaces. |
| AppInput | AppInput.theme applies to CustomAlertDialog and existing relay delay fields; TextEditingController, password behavior, validation, explicit lines and keyboard callbacks stay at existing owner. |
| AppDialog | Existing CustomAlertDialog and dialog manager, with role-based surface and shared AppButton/AppInput; one authoritative route, not a new parallel dialog class. |
| AppBottomSheet | Existing mobile file-transfer BottomSheetBody: same operation model and cancellation, unified surface. No separate sheet route. |
| AppNavigation / AppTabBar / AppSidebar | DesktopTabPage._workspace sidebar / compact navigation; existing tab selection/page state unchanged; compact Android/iOS use MobileFloatingTabBar; wider screens retain the existing rail; accessibility long text fallback remains. |
| AppSelector | Existing ComboBox / Flutter radio, checkbox, switch and menus use MyTheme and shared tokens, preserving current options and selected value. |
| AppDatePicker | No actual date selection surface in the existing application. Use Flutter native showDatePicker under the shared Theme if a future feature requires it; no dead code or fabricated route. |
| AppChart | No existing historical data chart or chart dependency. Quality/connection statistics remain real values and existing progress displays; no fabricated chart. |
| AppLoading / AppEmptyState | Shared actual peer loading/empty state, Telegram verification and file manager status. |

## Page/route coverage and exclusions

- Main desktop connection/home and settings: responsive navigation, actual
  selected route, native original logo and window controls, lower-left status,
  service start gated as before. Windows/macOS/Linux use existing native
  OS window rules. Settings can keep category navigation and actual forms.
- Mobile connection, recent/favorites/LAN list, sharing, QR and settings:
  bottom navigation and list/group surfaces, compact clear/connect controls,
  permissions and system insets. iOS has no incoming Android screen-share
  tab. Tablet uses actual width: 72dp compact rail in sufficiently wide/landscape layout, 160dp expanded rail when space permits, and accessible bottom navigation for narrow, short or large-text layouts. The same selected route/state stays mounted.
- Device menu/alias/favorite, search, filters and sort: existing routes and
  per-ID identity colors unchanged; shared card/tint/separator/empty state.
- Security/authentication/password, existing account/2FA/API/TCP/IPv6/relay
  configuration, input/edit/confirmation/permissions: common dialog and
  keyboard/validation paths; errors stay visible.
- Remote connection/controlled manager and permissions: surface chrome and
  authorization buttons only. Device and session engine unchanged.
- Existing desktop file manager dual panel, mobile file manager/transfer sheet,
  install/update, port forward/RDP, terminal, camera and shortcut management:
  ordinary content surfaces, controls, readability and overlay treatment.
- Active remote/camera/terminal: existing canvas/remote toolbar geometry,
  mouse/keyboard/graphics and transport policy retained (except separately
  documented explicit bug fixes). Real system-native dialogs and platform
  permission prompts keep OS presentation.
- Web is inherited through shared theme where compatible, not claimed to be
  one of four separately native-verified platforms.

## Testing and maintenance

Run existing widget tests in `flutter/test` including all device/rename,
navigation, settings, dialogs, native utility, shortcut, font scale, remote
canvas, codec/transport display and keyboard regressions. This tests production
widgets under synthetic data, not a physical remote screen. For generated
screenshots use the existing opt-in defines documented in ui-regression.md.

Windows/Android Flutter build verification is local; macOS/iOS native builds
require an Apple toolchain or a runner (do not trigger paid CI). Report actual
test/build results, not platform assumptions. Do not insert arbitrary data,
new routes, native configuration, or use screenshots containing user data.

### Source page inventory

| Entry file in flutter/lib | Actual design coverage |
| --- | --- |
| desktop/pages/desktop_tab_page.dart | Main responsive navigation; original PageView and tab selection. |
| desktop/pages/desktop_home_page.dart | Ordinary home composition and original connection/service state. |
| desktop/pages/connection_page.dart | ID/password surface, input/command, existing controls. |
| desktop/pages/desktop_setting_page.dart | Responsive categories and actual General/Security/Network/Display/Printer/About forms. |
| desktop/pages/desktop_keyboard_shortcuts_page.dart | Keyboard management chrome and actual shared editor. |
| desktop/pages/server_page.dart | Existing controlled-session manager, permission states, authorize/reject and status. |
| desktop/pages/file_manager_page.dart | Two panes, real file table/path/selection/progress. |
| desktop/pages/file_manager_tab_page.dart | Existing multi-window/tab shell, shared theme. |
| desktop/pages/install_page.dart | Existing install path, options and progress UI; no install executed. |
| desktop/pages/port_forward_page.dart | Existing TCP/RDP input, forwarding list and messages. |
| desktop/pages/port_forward_tab_page.dart | Existing multi-window/tab shell, shared theme. |
| desktop/pages/remote_page.dart | Remote surface/texture and existing toolbar stay native; overlay/menu style shared. |
| desktop/pages/remote_tab_page.dart | Existing multi-window/tab shell unchanged. |
| desktop/pages/terminal_page.dart | Terminal viewport/input unchanged; shared menus/chrome. |
| desktop/pages/terminal_tab_page.dart | Ordinary outer chrome; terminal session state unchanged. |
| desktop/pages/view_camera_page.dart | Camera viewport unchanged; shared chrome/menus. |
| desktop/pages/view_camera_tab_page.dart | Existing multi-window/tab shell unchanged. |
| mobile/pages/home_page.dart | Platform navigation and ordinary adaptive shell. |
| mobile/pages/connection_page.dart | Real short connection button/clear/address/peer list. |
| mobile/pages/settings_page.dart | Real settings entries and subpage groups; platform conditions retained. |
| mobile/pages/mobile_keyboard_shortcuts_page.dart | Existing editor using shared enhanced shortcut components. |
| mobile/pages/server_page.dart | Android real sharing/permissions/status controls. |
| mobile/pages/scan_page.dart | Existing camera/ROI unchanged; normal chrome and controls. |
| mobile/pages/file_manager_page.dart | Real mobile file actions, row/paths and transfer sheet. |
| mobile/pages/remote_page.dart | Existing remote canvas & input; only existing actions/menu chrome and explicitly requested bug fixes. |
| mobile/pages/view_camera_page.dart | Existing camera surface, action menu and mobile chrome. |
| mobile/pages/terminal_page.dart | Existing terminal viewport and interaction, inherited theme. |

Desktop operating systems share the same widget sources; system title/window
controls and retained compatibility branches are not falsely described as
independently native tested. Web settings inherits the common theme, remains
outside the four-platform native build request.

Common UI mapped by role: `dialog.dart`, `custom_password.dart`,
`api_server_warning.dart` (defined but currently not mounted by production
routes), `setting_widgets.dart`, `common.dart` (CustomAlertDialog, ComboBox,
dialogButton), peer card/tab/view files, desktop popup/menu/toolbar widgets,
common shortcut editor/recording dialog, mobile permission setup and relay
fallback tile. Existing canvas painting and remote gesture handling are excluded
from broad visual transformations. Only explicit bug fixes change gesture/
reconnect display behavior, with targeted tests.

## Verification record (2026-12-27 local)

- Production Flutter widget suite: **468 passed, 4 platform-conditional skipped,
  zero failures**. The final source was built after this. A test-only
  extension subsequently added the macOS TargetPlatform peer fixture and
  local review-font utility captures: **16 focused tests passed**, including
  the added macOS simulated variant. No production changes after the full
  suite/build.
- Real synthetic widget rendering: desktop widths 300/420/650/1024/1280/
  1440/1920; phone 320/390, tablets 768/1024 with narrow/expanded rail;
  Android/iOS platform variants, 1.0/1.3/1.5/2.0 fonts, light/dark,
  keyboard focus/edit/scroll, actual existing navigation and permissions.
  Screenshot data is fictional and does not show private user sessions.
- Explicit remote input/reconnect repairs: real regression failed before
  for lost three-finger cumulative wheel movement, stale remaining contacts,
  and recreating the same reconnect overlay. After fixes **10/10 focused
  tests** passed including one/two/four-finger sequence boundaries,
  Android-peer unchanged exclusion, existing hold/tap behavior, single
  stable reconnect/waiting overlay, and coalesced orientation updates.
  Native transport, auth, codec, FPS and timeout policy unchanged.
- Windows x64 Flutter release candidate in the existing runner Release folder
  built successfully (48.2s). Native loader/required exports passed; original
  verified native DLL unchanged, 69 bundled local SVG assets.
- Android arm64 Flutter release candidate built successfully (112.4s);
  app id com.zzk.zzdesk, version 1.0.1/code2001, original signing identity
  v1/v2 verified, complete ZIP CRC passed, original native SO unchanged,
  69 SVG assets. No APK installer was promoted and no app was installed.
- macOS/iOS: Flutter platform widget simulation and shared-source verification
  only. No available Apple SDK/runner; no paid GitHub Actions usage or native
  Apple build claim. Physical mobile gestures, device performance and actual
  remote reconnect still require real-device acceptance testing.
- Existing official root installer and APK were not overwritten. No external
  deployment, repository push, native code, dependency or server changes.


## Apple-native interaction refinement (follow-up)

This is a platform-appropriate interaction pass, not copying Apple branding
or claiming pixel-perfect native equality on non-Apple systems. Official
reference: Apple HIG [Lists and tables](https://developer.apple.com/design/human-interface-guidelines/lists-and-tables),
[Tab bars](https://developer.apple.com/design/human-interface-guidelines/tab-bars),
[Sidebars](https://developer.apple.com/design/human-interface-guidelines/sidebars),
[Toolbars](https://developer.apple.com/design/human-interface-guidelines/toolbars),
[Alerts](https://developer.apple.com/design/human-interface-guidelines/alerts),
[Sheets](https://developer.apple.com/design/human-interface-guidelines/sheets).

- Compact iOS Connection/Settings use the actual Cupertino sliver navigation
  bar, with a large title within the existing scroll view and a pinned inline
  title; the original scan control, brand, selected route and two-tab native
  navigation remain. Large accessibility text uses the readable inline/header
  fallback rather than clipping. Tablet sidebar and Android M3 remain.
- iOS inset settings groups use 12pt radius, 16pt inset, 28pt section rhythm,
  and 17pt system body hierarchy with half-point separators. Existing
  values/permissions and native adaptive control callbacks remain.
- iOS/macOS peer selectors use grouped segmented visual treatment on the
  same existing reordering/selection routes; text measures actual available
  width, and the existing horizontal scroll preserves long labels. Native
  press feedback is limited to peer card gestures, not new global hover.
- Desktop main and settings sidebars use a light inset surface and shared
  navigation item with real keyboard focus and original selected routes.
  Window controls, dimensions, titlebar geometry, status/ready indicator,
  device identities and remote layout are unchanged.
- Only a non-security local device deletion opts in to a true iOS Cupertino
  alert, preserving exact confirm/cancel callbacks. Long forms, password,
  trust/2FA, recording, authorization, and connection progress keep the
  original modal policy. All shared ordinary dialogs retain their focus
  scope across rebuilds instead of recreating it on every build.
- Existing iOS persistent file operation panel uses a 44pt native cancel
  action and rounded sheet treatment. It does not imply swipe dismissal
  while ongoing operations are active; explicit cancellation is unchanged.
- No native system gesture is emulated or intercepted. Existing iOS route
  back behavior, OS status bars, system text size, reduce motion, approved
  no-overscroll behavior, Android Material and Windows native controls
  are retained. Live remote canvas/toolbar and prior three-finger/reconnect
  fixes are independent of these changes.

Verification: frozen follow-up source passed **483 widget tests, 4
platform-conditional skips, zero failures**, including actual iOS sliver
collapse/center and >=4.5:1 semantic light/dark text contrast at 320/390,
native delete actions/explicit modal blocking, persistent iOS transfer
cancellation and safe-area targets, desktop Windows/macOS/Linux simulated
keyboard focus/activation, shared peer selection, previous remote gesture
and stable reconnect regressions. Windows-host Cupertino capture uses a
provided local test-only font alias; no Apple fonts are bundled. Physical
Apple SDK/build/device validation is not available here. This follow-up
was not rebuilt, installed, packaged, committed, pushed or deployed.

### Follow-up: shared mobile visual language and focused desktop workspace

The approved mobile direction now uses the same restrained iOS-inspired
appearance on Android and iOS. The Android-specific rendering description
above is superseded for the ordinary **home navigation and top-level settings**,
not for native permissions, Back, touch processing or remote sessions.

- The compact connection and settings pages have plain page titles, no
  decorative application logo in the mobile toolbar. iOS uses Cupertino's own
  scroll-collapse navigation; Android uses a matching 48 dp pinned toolbar
  with an expanded title, native safe-area inset and a reduced-motion-aware
  transition. The actual scan action remains reachable and 48 dp on Android.
- Both mobile platforms use the same visually quiet bottom tab bar, retaining
  the actual platform-specific item list (Android has Share screen; iOS does
  not). The prior large-text/tablet rail fallback, Back behavior, settings
  callbacks, permissions and native controls are retained. Wide screens retain
  the constrained settings content column.
- Settings sections share rounded inset grouping and thin separators. System
  switch behavior is intentionally platform-adaptive, including Android row
  toggling, and all three actual device filters share the segmented appearance.
  Overflow on mobile uses equal-width wrapped labels rather than a hidden
  filter behind a conflicting reorder gesture. Existing rename, favorite,
  recent, LAN, reorder and long-press operations remain intact.
- Desktop retains the original native logo/window controls and lower-left
  status, the same two routes and adaptive width. The existing sidebar now has
  an explicit collapse/expand control (88 dp compact icon rail), with accessible
  icon labels and no visual hover decoration. The actual Home and Settings
  callbacks, the selected page and existing input widget state remain unchanged.
  Extremely narrow windows continue to use the original compact horizontal
  workspace navigation.
- No screen texture, native transport, security/authentication, frame-rate,
  server, dependency or installer changes. Review images are actual Flutter
  widget output on Windows with synthetic test data, not physical Apple or
  Android device screenshots.

### Follow-up: restrained ChatGPT-inspired visual refinement

References inspected directly: the public [ChatGPT mobile Home and More
screens](https://help.openai.com/en/articles/20001723-using-the-new-experience-in-the-chatgpt-mobile-app)
and the [desktop/mobile Appearance and Accent menus](https://help.openai.com/en/articles/11958281-updating-your-visual-experience-on-chatgpt).
They show neutral surfaces, compact single-color command icons, quiet
selection pills, simple row separators, rounded popovers and minimal
decorative hierarchy. The native Impeccable audit/craft-floor guidance was
used manually; no external engine, ChatGPT icon assets or branding are
embedded.

- The old blue-gray workspace and blue nav highlights are replaced by
  neutral grayscale workspace (light #FAFAFA/dark #202020), secondary
  sidebar (#F5F5F5/#242424), and selected surfaces (#ECECEC/#3A3A3A).
  Distinct editable boundaries remain #8A8A8A/#838383. Neutral foreground
  #202020/#EDEDED preserves readable selected state; brand blue continues
  to signify actual Connect/action/focus, not every navigation label.
  Gold favorites and original per-device platform colors, system status
  and control meanings remain unchanged.
- 66 original local functional SVG glyphs refined, standard 24 viewBox,
  rounded caps/joins and 1.85 nominal stroke, consistent optical family.
  All 69 SVG assets parse/render at 16, 20 and 24 px; the three star
  geometry files, product logo and OS icon files are unchanged. No new
  dependency, icon family, network-loaded asset or Flutter bundle format.
- Desktop sidebar and settings sub-navigation are continuous neutral
  surfaces instead of cards within cards, with actual unique navigation,
  existing collapse, refined settings separators and fewer nested
  outlines. Native 27-px window controls and bottom status remain.
- Mobile 26-pt medium page heading, real native iOS/48-dp Android
  collapse, quiet 40x28 selected icon pill and tighter settings section
  rhythm; actual item list, connection, original CTA geometry, Android
  Back, safe areas and accessibility semantics stay intact. No duplicate
  top logo. Wide and text-scale navigation remain responsive.
- Ordinary modal title glyphs use neutral ink except meaningful alerts,
  and fifteen repeated cancel/confirm decorative marks are removed where
  their existing labels already identify the action. The actual modal
  buttons, keyboard focus, text field geometry, dismiss/submit handlers
  and security prompts remain. Rounded menus and neutral light/dark
  surfaces are shared design tokens, not heavy glass or blur.
- Verification on frozen source: **488 widget tests passed, four platform
  conditional skips, zero failures (exit 0)**. The suite rendered
  before/after-comparable screens with synthetic data for the 300–1920
  desktop and 320/390 mobile/tablet variants, and revalidated both prior
  remote gesture/reconnect regressions and existing file/permission/
  connection UI. All screenshots are real Windows-host Flutter widget
  renders, not physical device or Apple SDK builds. No packaging,
  deployment, install, commit or push was performed.

### Follow-up: focused mobile connection composer

The user rejected the connection page's large heading and separate field
and button. Two layouts were compared against the public ChatGPT mobile
input presentation: a shorter title with two unchanged controls, and a
single compact header with an integrated input and action. The second
was selected because it reduces redundant boundaries and frees vertical
space for the actual device list.

- Android/iOS Home now uses an ordinary 48 dp system AppBar with the
  existing localized **Control Remote Desktop** title, no decorative
  logo, no duplicate subheading, no extra large-title band. Settings
  retains its real collapsing title; sharing and desktop/web are unchanged.
- A single quiet rounded composer contains the native editable Remote ID,
  its stable clear slot (button present only with nonempty text), and a
  compact 40 dp painted monochrome pill with a >=48 dp interactive target.
  Dark appearance reverses the action foreground/background. A brand blue
  focus outline identifies the entire editor without an additional inner
  card, and does not replace the actual keyboard/caret/focus semantics.
  Localizations are measured and, when necessary, layout stacks instead
  of making the action or remote ID unreadably small.
- Native mobile editor now uses Flutter TextField for a single OS text
  scaling pass: the legacy AutoSizeTextField 2.2.4 calculates a pre-scaled
  font size and then passes it to a TextField that scales again. This was
  visible in the old 2x screenshot where a normal nine-digit ID was too
  large. The native field's 16pt base style scales once to 32pt at 2x,
  preserving formatting, selection and horizontal caret scrolling for
  longer addresses. The original web implementation remains available.
- Actual RawAutocomplete selection, explicit Connect tap, keyboard Done,
  the unchanged clear callback, stable input geometry, typed/pasted long
  addresses, Android 48 and iOS 44+ targets, settings/Back, and actual
  device-list filtering were verified. The native connection page with
  real peer-list widgets and four fictional device records has separate
  rendered Android/iOS screenshots. No real remote connection was made.
- Frozen production source: full Flutter regression 493 passed, four
  conditional skips, zero failures (47 s, exit 0). Mobile-focused 80
  passed; after full regression, two additional populated production-page
  fixtures passed and their complete related 10-case file passed.
  Review PNGs are real Windows-host Flutter widget renders, not physical
  phone screenshots. Existing official EXE/APK hashes unchanged, no
  native/protocol/server/platform changes, packaging/install/commit/deploy.

### Follow-up: precise mobile workspace spacing

Only the native connection workspace is refined; no new visual direction,
no new feature or route. The complete populated production-page fixture
revealed small optical discrepancies between the composer, section tabs
and row actions that were not apparent in the empty-device capture.

- Outer content alignment remains 16 dp, the input text starts 16 dp
  inside the composer, and the 40 dp painted connect action is inset 8 dp
  from its outer edge. The actual touch target stays at least 48 dp, the
  normal composer height is 58 dp, and the title-to-composer gap is 8 dp.
- Composer-to-device-header spacing is 12 dp instead of 16 dp;
  filter-to-list spacing is 8 dp. The filter group has a 3 dp internal
  horizontal gutter, centered selection, and measured minimum 44/48 dp
  per-target dimensions including outer border. Header and row share a
  common 4 dp trailing inset with centered search/More/star glyphs.
  On the tested 390 logical-pixel screen, More centers are exactly
  x=346/346 (Android) and x=348/348 (iOS) in the heading/first row.
- With the explicitly tested 2x system font, the narrow home heading can
  give its real actions their own line. Segment widths/height are measured
  from the actual localized text, preserving all 3 accessible tab labels
  without truncation; device details can occupy two lines with a separate
  action row instead of squeezing the name and ID. This special layout
  activates only for very large system text, preserves complete ID/OS
  metadata and independent 44/48dp actions, and does not change the
  normal portrait card appearance, reorder, long press, rename/favorite,
  search, connection, or remote gestures. No global typography or desktop
  layout changes.
- Verification used the full production ConnectionPage and real PeerTabPage
  with four fictional devices, at 320/390/430 logical pixels (DPR 2/1/3),
  Android/iOS, light/dark, 1x/2x, simulated 24/44dp top and 24/34dp bottom
  safe areas, and the existing English/Chinese UI strings. A same-size
  English comparison fixture without simulated insets permits direct
  before/after visual comparison. No physical device or network connection
  was used. Review-only local fonts are not embedded.

### Compact mobile navigation refinement

The existing Android three-item and iOS two-item home navigation now shares
`MobileFloatingTabBar`, directly referencing the public [ChatGPT mobile
new experience](https://help.openai.com/en/articles/20001723-using-the-new-experience-in-the-chatgpt-mobile-app)
icon-only tab bar. Unlike the previous full-width capsule, the background
is seamless with the workspace and only the active item has a neutral 64x40dp
pill. Each item is centred in an up-to-84dp wide, 48dp tall hit target;
compact navigation has no visible text but retains original destination
labels, selection/button/tap semantics and keyboard activation. Three custom
filled SVG variants represent the original remote connection, share screen and
settings functions in the selected state; outlines, brand and platform SVGs
are unchanged. No external image or icon is embedded.

The single selected pill moves over 180ms using the shared ease-out curve;
the actual page selection is immediate, icon tint transitions independently,
and rapid selection retargets from the current position. Reduced-motion
settings eliminate the transition. The public reference supplies stills, not
private motion timings; the motion is a visual approximation. The bar
remains outside scrolling content and respects side/bottom safe areas. Wide
layouts keep the existing tablet rail with labels. Back, remote full-screen
controls, page availability and connection settings are unchanged.

### Device search in compact mobile home

The native connection home places the existing device search in an inset
composer immediately above the icon-only tabs, removing the duplicate header
search action while retaining device More. The search uses the original
`peerSearchText` and `peerSearchTextController`, matching the same ID, alias,
hostname, username and note rules across recent/favorites/LAN. No cloud or
new search feature is introduced. The input and clear slot keep their width
when text appears, the whole capsule can acquire keyboard focus, IME Search
closes it, and the nonempty-only Clear action resets the original query.
The composer lives in the Scaffold's resized body, not over the list or
inside the keyboard-covered navigation bar. It grows with system font size,
uses the shared surface/line tokens and preserves 44/48dp hit targets.
The actual home layout decides compact vs rail search; tablets keep the
existing header editor and retain the query during a layout change. Other
main pages and remote sessions do not include the composer.

### Icon-only device filters, all layouts

`PeerTabPage` now uses a single compact left-aligned segmented group on the
Windows, macOS, Linux, Android, iOS and tablet layouts, with existing SVG
clock, star and network glyphs for Recent, Favorites and LAN. No visible or
hover-only duplicate labels; each destination exposes its original localized
accessible name, selected/enabled/button state and keyboard activation.
The group is distinct from centered mobile main navigation: 200x52dp for
three visible filters, 64x48dp item hit regions and a neutral 56x36dp pill.
The original row-level gold favorite glyph is not changed. Existing options
can still hide/reorder filters, including mouse reorder and original mobile
long-press/desktop context menus; a single visible filter retains its identity.
The selected pill slides using the shared short motion token; color follows
selection, rapid changes retarget the current animation, and system reduced
motion removes it. During reorder or narrow overflow the marker stays on the
actual item, avoiding a detached indicator. Existing selection, keyboard,
search, visibility, data loading, real device IDs and connection logic are
unchanged. No new assets or dependencies are required.

### Titleless mobile connection home and targeted shared-style review

The normal Android/iOS connection page now shows no top page-title text or
logo. A native AppBar with zero toolbar height owns the status inset, placing
the ID composer 8dp below it when the page has no toolbar actions. If an
actual action is supplied, the action-only toolbar retains 48dp height and
original callback/tooltip. The accessible page name remains in body
semantics. Settings, sharing, keyboard shortcuts, file tools and session
routes keep their functional navigation titles.

A bounded source/fixture review followed across mobile settings, sharing,
file manager, keyboard shortcuts; desktop settings/about/security and full
home; shared modal and password components; terminal/tool controls. The
remaining old blue-grey desktop `SettingsUnlockButton` was replaced with
neutral AppColors surface/active tint/text/separator and shared radius/motion;
keyboard focus retains accent outline, no elevation/shadow, and authorization
is unchanged. The About information border and mobile shortcut header divider
now use the shared separator. Warning/danger/success colors, genuine brand
accents, QR's white scanning background, OS/device colors, remote-input
floating mouse and terminal Ctrl/Alt active-state semantics are deliberately
not erased as cosmetic differences. This was a targeted native-widget audit,
not automatic Impeccable engine output nor a physical all-platform test.

### Windows workspace caption hit testing

After moving the desktop navigation tabs to the workspace sidebar, the custom
Windows caption's remaining space contained a non-hit-testable Spacer. The
original `GestureDetector` used defer-to-child, so dragging empty caption
space did not call the native `window_manager.startDragging` method. The
ordinary branded Windows main workspace now makes its existing caption region
opaque for hit testing. It retains the original native drag and double-click
handlers, 28dp titlebar geometry, and separate 27dp system-control siblings.
Native resize edges remain outside the caption and remote/subwindow captions
retain their prior behavior. The regression tests use actual production
DesktopTabPage mouse input and instrument the native method channel, without
interacting with a user's installed window. Before the fix the blank drag
produced zero startDragging calls; after, exactly one.
