# 移除聊天消息功能（保留语音通话）

## 1. Context — 背景与目标

基于当前 `feat/remove-account-audit-cm-fix` 分支，移除**全部平台**（Windows/Linux/macOS/Android/iOS/Web）的文字聊天消息功能：

- 移除：文字聊天 UI、聊天模型收发逻辑、聊天入口（按钮/菜单/快捷键）、聊天未读计数、聊天 FFI、聊天侧边栏
- **保留：语音通话功能**（VoiceCall），包括语音状态管理、语音入口按钮、语音 FFI
- 保留：连接管理器（CM）窗口本身、文件传输功能、其他远程控制功能

### 关键约束
- `ChatModel` 同时承载聊天消息与语音通话状态，需**拆分**而非整体删除
- 语音通话独立于聊天消息（独立 FFI：`session_request_voice_call` 等），不依赖 `dash_chat_2`
- Rust 协议层 `ChatMessage`（protobuf）为既有协议字段，移除发送功能，**接收端需兼容旧版 peer**（收到后忽略，不崩溃）
- `dash_chat_2` 仅被聊天 UI 使用，可移除依赖

## 2. 涉及文件清单

### 2.1 Flutter — 删除文件
| 文件 | 说明 |
| --- | --- |
| `flutter/lib/common/widgets/chat_page.dart` | 聊天消息 UI 页面（182 行，整文件删除） |

### 2.2 Flutter — 精简 `ChatModel`
| 文件 | 改动 |
| --- | --- |
| `flutter/lib/models/chat_model.dart` | 移除消息收发/聊天窗口/未读逻辑；**保留** VoiceCall 状态与语音方法 |

`ChatModel` 精简内容：
- 删除：`MessageKey`、`MessageBody` 类、`_messages`/`messages` map、`ChatMessage` 消息插入、`insertMessage`、`updateConnIdOfKey`、`receive`、`send`、`checkSend`、`close`（聊天相关）、`resetClientMode`
- 删除：`chatIconOverlayEntry`、`chatWindowOverlayEntry`、`toggleChatOverlay`、`hideChatOverlay`、`showChatPage`、`toggleCMChatPage`、`toggleCMFilePage`、`toggleCMSidePage`、`hideChatIconOverlay`、`showChatIconOverlay`、`showChatWindowOverlay`、`DraggableChatWindow` 相关
- 删除：`textController`、`inputNode`、`_softKeyboardRequested`、`_updateChatInputControl`、`_restoreChatInputControl`、`mobileUnreadSum`、`mobileUpdateUnreadSum`、`mobileClearClientUnread`、`latestReceivedKey`
- 保留：`VoiceCallStatus` 枚举、`voiceCallStatus` Rx、`onVoiceCallWaiting`、`onVoiceCallStarted`、`onVoiceCallClosed`、`onVoiceCallIncoming`、`closeVoiceCall`
- 保留：`clientModeID` 常量（语音/其他逻辑可能用）→ 视调用点决定

### 2.3 Flutter — 移除 UI 入口
| 文件 | 改动 |
| --- | --- |
| `flutter/lib/desktop/widgets/remote_toolbar.dart` | `_ChatMenu` 移除 `textChat()`/`buildTextChatButton`/`_textChatOnPressed`，仅保留 `voiceCall()`；`toolbarItems` 改为直接加 `_VoiceCallMenu` |
| `flutter/lib/mobile/pages/remote_page.dart` | 移除 Text chat 按钮/menu 项、`onPressedTextChat`、`_registerMobileChatShortcut`（聊天部分），保留 Voice call |
| `flutter/lib/mobile/pages/view_camera_page.dart` | 同上 |
| `flutter/lib/mobile/pages/home_page.dart` | 移除 `ChatPage` 底部导航 tab、`_chatPageTabIndex`、`isChatPageCurrentTab`、聊天 overlay 关闭逻辑、`appTitle` 聊天部分 |
| `flutter/lib/mobile/pages/server_page.dart` | 移除每客户端聊天 IconButton（保留文件传输/语音） |
| `flutter/lib/desktop/pages/server_page.dart` | `buildSidePage` 移除 `ChatPage(type: desktopCM)`；`toggleCMChatPage`/`toggleCMFilePage` 的聊天部分调整；移除聊天按钮（`assets/chat2.svg`）；保留语音按钮与文件传输 |

### 2.4 Flutter — 移除未读计数
| 文件 | 改动 |
| --- | --- |
| `flutter/lib/common/shared_state.dart` | 移除 `UnreadChatCountState` 类及其 `init`/`delete` |
| `flutter/lib/desktop/pages/remote_tab_page.dart` | 移除 `UnreadChatCountState` 使用 |
| `flutter/lib/desktop/pages/view_camera_tab_page.dart` | 同上 |
| `flutter/lib/models/server_model.dart` | 移除 `unreadChatMessageCount` 字段；`updateConnIdOfKey` 调用 |
| `flutter/lib/models/cm_file_model.dart` | 移除 unread 抑制逻辑 |
| `flutter/lib/common.dart` | `unreadMessageCountBuilder`/`unreadTopRightBuilder` 聊天部分；`closeConnection` 的 `hideChatOverlay` |

### 2.5 Flutter — 事件分发与 FFI
| 文件 | 改动 |
| --- | --- |
| `flutter/lib/models/model.dart` | 移除 `chat_client_mode`/`chat_server_mode` 事件分发；保留 `on_voice_call_*`、`update_voice_call_state`；`handlePeerInfo` 的 `voiceCallStatus` 重置保留 |
| `flutter/lib/web/bridge.dart` | 移除 `sessionSendChat`、`cmSendChat` |
| `flutter/lib/generated_bridge.dart` | gitignored，本地改（`sessionSendChat`、`cmSendChat`） |

### 2.6 Flutter — 快捷键
| 文件 | 改动 |
| --- | --- |
| `flutter/lib/common/widgets/keyboard_shortcuts/shortcut_actions.dart` | 移除 `kShortcutActionToggleChat` 项，保留 `kShortcutActionToggleVoiceCall` |
| `flutter/lib/common/widgets/keyboard_shortcuts/shortcut_constants.dart` | 移除 `kShortcutActionToggleChat` |
| `flutter/lib/common/widgets/keyboard_shortcuts/shortcut_utils.dart` | 移除聊天相关能力判断，保留 voice call |
| `flutter/lib/models/shortcut_model.dart` | 移除聊天快捷键注册，保留 voice call |
| `flutter/test/fixtures/default_keyboard_shortcuts.json` | 移除 `toggle_chat` |
| `flutter/test/fixtures/key_up_shortcut_actions.json` | 移除 `toggle_chat` |

### 2.7 Flutter — 常量与依赖
| 文件 | 改动 |
| --- | --- |
| `flutter/lib/consts.dart` | `kConnectionManagerWindowSizeOpenChat` 移除（若 CM 侧边栏不再用），`kConnectionManagerWindowSizeClosedChat` 保留 |
| `flutter/pubspec.yaml` | 移除 `dash_chat_2` 依赖 |
| `flutter/pubspec.lock` | 移除 `dash_chat_2` lock 条目 |

### 2.8 Rust — FFI 与协议
| 文件 | 改动 |
| --- | --- |
| `src/flutter_ffi.rs` | 移除 `session_send_chat`、`cm_send_chat`；**保留**语音 FFI（`session_request_voice_call` 等） |
| `src/ui_session_interface.rs` | 移除 `Session::send_chat` 方法、`new_message` trait 方法 |
| `src/ui_cm_interface.rs` | 移除 `send_chat`、`new_message` 的聊天转发；**保留** `handle_incoming_voice_call`、`close_voice_call` |
| `src/client/io_loop.rs` | 接收 `ChatMessage` → 改为忽略（不调用 `handler.new_message`） |
| `src/server/connection.rs` | 移除 CM `ipc::Data::ChatMessage` → peer 转发；接收 `ChatMessage` → 不再 `send_to_cm`，`chat_unanswered` 逻辑调整 |
| `src/flutter.rs` | 移除 `new_message` → `chat_client_mode`/`chat_server_mode` 事件推送 |
| `src/bridge_generated.rs` / `src/bridge_generated.io.rs` | gitignored，本地改（`wire_session_send_chat`、`wire_cm_send_chat`） |
| `flutter/macos/Runner/bridge_generated.h` | gitignored？确认后处理 |
| `src/ui/cm.rs`、`src/ui/remote.rs`、`src/ui/header.tis` | Sciter 遗留 UI，确认后处理（deprecated） |

### 2.9 Flutter — 测试
| 文件 | 改动 |
| --- | --- |
| `flutter/test/shortcut_model_test.dart` | 移除聊天快捷键测试、`_ChatBinding`/`_Chat` |
| `flutter/test/local_flutter_shortcuts_test.dart` | 移除聊天相关 |
| `flutter/test/cm_demo.dart` | `kConnectionManagerWindowSizeClosedChat` 视情况保留 |

## 3. 详细设计

### 3.1 ChatModel 精简后结构
保留语音通话相关的状态与方法，其余删除：
```dart
class ChatModel with ChangeNotifier {
  final WeakReference<FFI> parent;
  final Rx<VoiceCallStatus> _voiceCallStatus = Rx(VoiceCallStatus.notStarted);
  Rx<VoiceCallStatus> get voiceCallStatus => _voiceCallStatus;

  void onVoiceCallWaiting() { _voiceCallStatus.value = VoiceCallStatus.waitingForResponse; }
  void onVoiceCallStarted() { /* 保留 Android invokeMethod */ }
  void onVoiceCallClosed(String reason) { /* 保留 Android invokeMethod */ }
  void onVoiceCallIncoming() { if (isConnManager) ... }
  void closeVoiceCall() { bind.sessionCloseVoiceCall(sessionId: sessionId); }
}
```
`clientModeID` 若仅聊天用则一并删除。

### 3.2 CM 窗口布局调整
- `buildSidePage()`：移除 `ChatPage` 分支，仅保留文件传输日志页（`_FileTransferLogPage`）
- CM 窗口尺寸常量：`kConnectionManagerWindowSizeClosedChat` 保留（CM 窗口基础宽），`kConnectionManagerWindowSizeOpenChat` 移除

### 3.3 Rust 协议层处理（Peer 兼容）
- **发送**：移除 CM `send_chat` → `Misc.ChatMessage` 打包；移除 `Session::send_chat`
- **接收**：
  - `connection.rs` 收到 `misc::Union::ChatMessage` → **忽略**，不再 `send_to_cm`；`chat_unanswered` 不再设置（自动断线逻辑不触发）
  - `io_loop.rs` 收到 `ChatMessage` → 忽略
  - `is_terminal_scoped_misc` / `is_view_camera_scoped_misc` / `misc_message_family` 中的 ChatMessage 分支处理
- **旧版 peer 兼容**：旧版发来 ChatMessage 仅被忽略，不崩溃、不断线

### 3.4 语音通话保留项
- `VoiceCallStatus` 枚举、`voiceCallStatus` Rx
- 语音入口：`remote_toolbar.dart` 的 `voiceCall()`/`_VoiceCallMenu`、`remote_page.dart` 的 Voice call 菜单、`view_camera_page.dart` 的 Voice call
- 语音 FFI：`sessionRequestVoiceCall`、`sessionCloseVoiceCall`、`getVoiceCallInputDevice`、`setVoiceCallInputDevice`、`cmHandleIncomingVoiceCall` 等
- 快捷键：`kShortcutActionToggleVoiceCall` 保留
- `model.dart`：`on_voice_call_*`、`update_voice_call_state` 保留

## 4. 复用组件
- 保留：`overlay.dart` 的通用 `Draggable`/`IOSDraggable`（删 `DraggableChatWindow` 及 chatModel 参数）
- 保留：`server_page.dart` 的 `_FileTransferLogPage`（文件传输日志）
- 保留：语音通话的 `AudioInput` 组件、`voice_call.svg` 资源

## 5. 实现完成状态

| 文件 | 状态 |
| --- | --- |
| `flutter/lib/common/widgets/chat_page.dart` | ✅ 删除 |
| `flutter/lib/models/chat_model.dart` | ✅ 精简为语音通话专用（VoiceCallStatus、voiceCallStatus、onVoiceCall*、closeVoiceCall、CM 侧边栏 toggle） |
| `flutter/lib/desktop/widgets/remote_toolbar.dart` | ✅ 删除 `_ChatMenu`，保留 `_VoiceCallMenu` |
| `flutter/lib/mobile/pages/remote_page.dart` | ✅ 移除 Text chat 入口，保留 Voice call |
| `flutter/lib/mobile/pages/view_camera_page.dart` | ✅ 同上 |
| `flutter/lib/mobile/pages/home_page.dart` | ✅ 移除 ChatPage 底部导航、聊天 overlay 关闭、appTitle 聊天部分 |
| `flutter/lib/mobile/pages/server_page.dart` | ✅ 移除客户端聊天按钮 |
| `flutter/lib/desktop/pages/server_page.dart` | ✅ 移除 ChatPage 侧边栏、聊天按钮；保留文件日志侧边栏 |
| `flutter/lib/common.dart` | ✅ 移除 hideChatOverlay 调用 |
| `flutter/lib/common/widgets/overlay.dart` | ✅ 删除 DraggableChatWindow、chatWindow 位置、Draggable/IOSDraggable 的 chatModel 参数 |
| `flutter/lib/common/shared_state.dart` | ✅ 移除 UnreadChatCountState |
| `flutter/lib/models/model.dart` | ✅ 移除 chat_client_mode/chat_server_mode 事件、resetClientMode、chatModel.close |
| `flutter/lib/models/server_model.dart` | ✅ 移除 unreadChatMessageCount、updateConnIdOfKey 调用 |
| `flutter/lib/models/cm_file_model.dart` | ✅ 移除 unread 计数逻辑 |
| `flutter/lib/models/shortcut_model.dart` | ✅ 移除聊天快捷键，保留语音快捷键 |
| `flutter/lib/common/widgets/keyboard_shortcuts/*` | ✅ 移除 kShortcutActionToggleChat |
| `flutter/lib/web/bridge.dart` | ✅ 移除 sessionSendChat、cmSendChat |
| `flutter/pubspec.yaml` | ✅ 移除 dash_chat_2、draggable_float_widget |
| `src/flutter_ffi.rs` | ✅ 移除 session_send_chat、cm_send_chat |
| `src/ui_session_interface.rs` | ✅ 移除 send_chat、new_message |
| `src/ui_cm_interface.rs` | ✅ 移除 send_chat、new_message；ChatMessage 接收忽略 |
| `src/client/io_loop.rs` | ✅ ChatMessage 接收忽略 |
| `src/server/connection.rs` | ✅ 移除 CM ChatMessage 转发、chat_unanswered 字段；接收忽略 |
| `src/flutter.rs` | ✅ 移除 new_message 事件推送 |
| `src/ui/cm.rs`、`src/ui/remote.rs`、`src/ui/header.tis` | ✅ 移除 Sciter 聊天 |
| bridge 生成文件 | ✅ 重新 codegen（移除聊天绑定） |
| 测试/fixtures | ✅ 更新 |

## 6. 验证方式
1. ✅ `cargo check --lib --release --features flutter`：通过
2. ✅ `cargo check --lib --release --features inline`：通过
3. ✅ `flutter analyze`：0 error
4. ✅ `flutter test`：240+ 测试通过
5. 语音通话入口保留：`_VoiceCallMenu`、`kShortcutActionToggleVoiceCall`、`showChatOptions`（仅语音）
6. peer 兼容：旧版 ChatMessage 接收后忽略，不崩溃、不断线
