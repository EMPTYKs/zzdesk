# ZZDesk 改造计划

## 1. Context — 背景与目标

基于 RustDesk 开源项目（v1.5.5）创建自有产品 **ZZDesk**：

- 产品名称全部由 RustDesk → ZZDesk（**完全独立**，与开源版服务/客户端互不冲突）
- Android 包名由 `com.carriez.flutter_hbb` → `com.zzk.zzdesk`
- 版权方 Purslane Tech Pte. Ltd. → ZZDesk
- 关于页面标语改为「一切皆有可能」
- 删除所有原作者（rustdesk.com / rustdesk.github / Purslane / carriez）的域名、跳转连接、跳转入口
- 版本号从 1.0.1 开始
- 默认服务器：`101.132.158.66`（rendezvous 21116，relay 21117）
- 服务器公钥：`00z6eOFdw3AxaiEM7bNaL9VhmIaY/UN+B7Rw==`
- 无 zzdesk.com 域名，涉及跳转域名的功能全部去除
- 服务端 `D:\workspace\ZZDesk\zzdesk-server` 同步改名
- 图标保留原样，后续由用户自行替换
- 方法名/函数名含 rustdesk 的同步改为 zzdesk（`RustdeskImpl` codegen 类型名除外）
- 虚拟显示驱动设备名全链路改为 `ZZDeskIddDriver`

## 运行时独立性清单（与开源版互不冲突）

| 冲突点 | 开源版 | ZZDesk |
| --- | --- | --- |
| 配置文件 | RustDesk.toml / RustDesk2.toml | ZZDesk.toml / ZZDesk2.toml |
| 配置目录 | ~/.config/RustDesk/ | ~/.config/ZZDesk/ |
| 日志目录 | ~/.config/logs/RustDesk/ | ~/.config/logs/ZZDesk/ |
| Windows 服务名 | RustDesk | ZZDesk |
| Windows 注册表 | SOFTWARE\RustDesk | SOFTWARE\ZZDesk |
| macOS 服务 | com.carriez.RustDesk | com.zzk.zzdesk |
| DBus 名 | org.rustdesk.rustdesk | org.zzdesk.zzdesk |
| IPC 通道 | \\.\pipe\RustDesk\ | \\.\pipe\ZZDesk\ |
| Android 包名 | com.carriez.flutter_hbb | com.zzk.zzdesk |
| Android scheme | rustdesk:// | zzdesk:// |
| 进程名 | rustdesk.exe | zzdesk.exe |
| 唤醒锁 | rustdesk:wakelock | zzdesk:wakelock |
| 通知渠道 | RustDesk | ZZDesk |
| 虚拟显示驱动 | RustDeskIddDriver Device | ZZDeskIddDriver Device |

> ⚠️ 端口 21116/21117 为网络协议端口，两版同时运行需使用不同端口（各自服务器可配）。

## 2. 涉及文件清单

### 2.1 核心 Rust 配置（品牌判定）

| 文件 | 改动 |
| --- | --- |
| `libs/hbb_common/src/config.rs` | `APP_NAME` → `ZZDesk`；`ORG`(macos) → `com.zzk.zzdesk`；`RENDEZVOUS_SERVERS` → 101 服务器；`LINK_DOCS_*` → 去掉官方文档链接；`RS_PUB_KEY` 待确认 |
| `src/common.rs` | `is_zzdesk()` 基准 → `ZZDesk`；`get_api_server_()` 官方 API 域名 → 101 相关；`is_public()` 域名列表 → 自有域名；`SOFTWARE_UPDATE_URL` 逻辑保留 |
| `src/lang.rs` | translate() 替换机制基准；测试 `test_translations_spell_the_app_name_as_zzdesk` 修正 |
| `src/platform/macos.rs` | `"ZZDesk"` 替换基准 → `ZZDesk` |
| `src/platform/windows.rs` | 注册表路径 `SOFTWARE\ZZDesk`、`C:\ProgramData\ZZDesk`、服务控制文案 → ZZDesk |
| `src/platform/mod.rs` | 测试用例数组中的 "ZZDesk" → ZZDesk |

### 2.2 Android（包名 + 名称）

| 文件 | 改动 |
| --- | --- |
| `flutter/android/app/build.gradle` | `namespace` / `applicationId` → `com.zzk.zzdesk` |
| `flutter/android/app/src/main/AndroidManifest.xml` | `package`、`android:label="ZZDesk"`、`com.zzk.zzdesk.DEBUG_BOOT_COMPLETED`、deep link scheme → ZZDesk |
| `flutter/android/app/src/debug|profile/AndroidManifest.xml` | `package` → `com.zzk.zzdesk` |
| `flutter/android/app/src/main/kotlin/ffi.kt` | import `com.zzk.zzdesk.RdClipboardManager` → 新包名 |
| Kotlin 包目录 | `com/carriez/flutter_hbb/` → `com/zzk/zzdesk/`（11 个 .kt 文件，保留 `ffi` 包） |
| `flutter/android/app/src/main/res/values/strings.xml` | app 名 → ZZDesk |

### 2.3 Flutter UI

| 文件 | 改动 |
| --- | --- |
| `flutter/pubspec.yaml` | `name: flutter_hbb` → 保持（Dart 包导入大量引用，改包名需同步全部 import）；description 改 |
| `flutter/lib/*` 全部 | 显示文本 ZZDesk → ZZDesk；`zzdesk://` scheme；`zzdesk.com` 链接删除 |
| `flutter/lib/desktop/pages/desktop_setting_page.dart` | About 页面标题、链接、版权、Slogan |
| `flutter/lib/mobile/pages/settings_page.dart` | About 页面标题、链接 |
| `flutter/lib/desktop/pages/desktop_home_page.dart` | 更新链接、下载链接 |
| `flutter/lib/common.dart` | `launchUrl('https://zzdesk.com')` 等 |
| `flutter/lib/consts.dart` | `zzdesk_virtual_displays`（协议字段，保留） |
| `flutter/lib/web/bridge.dart` | `is_custom_client` 基准 → ZZDesk |

### 2.4 各平台打包配置

| 文件 | 改动 |
| --- | --- |
| `flutter/windows/CMakeLists.txt` | `BINARY_NAME` → zzdesk |
| `flutter/windows/runner/Runner.rc` | CompanyName / FileDescription / ProductName → ZZDesk |
| `flutter/windows/runner/main.cpp` | 日志文案 |
| `flutter/windows/runner/flutter_window.cpp` | `org.zzdesk.zzdesk/host` 通道名 |
| `flutter/windows/runner/service_control.h` | 文案 |
| `flutter/linux/CMakeLists.txt` | `BINARY_NAME` → zzdesk；`APPLICATION_ID` → com.zzk.zzdesk |
| `flutter/linux/main.cc` | 日志文案 |
| `flutter/macos/Runner/Configs/AppInfo.xcconfig` | `PRODUCT_NAME` → ZZDesk；`PRODUCT_BUNDLE_IDENTIFIER` → com.zzk.zzdesk |
| `flutter/macos/Runner/Info.plist` | bundle id、scheme |
| `flutter/macos/Runner/MainFlutterWindow.swift` | 通道名、日志 |
| `flutter/macos/Runner.xcodeproj/project.pbxproj` | 产品名 |
| `flutter/ios/Runner/Info.plist` | 显示名、bundle id |
| `flutter/ios/Runner.xcodeproj/project.pbxproj` | bundle id |
| `flutter/ios/exportOptions.plist` | bundle id |

### 2.5 打包脚本与资源

| 文件 | 改动 |
| --- | --- |
| `build.py` | 二进制名、deb 包名、路径、homepage、maintainer |
| `res/zzdesk.desktop` | 改名/内容 → zzdesk.desktop |
| `res/zzdesk-link.desktop` | 同上 |
| `res/zzdesk.service` | 同上 |
| `res/msi/*` | 产品名、WixExt、Preprocess 等 |
| `res/rpm*.spec` | 包名、URL |
| `flatpak/com.zzdesk.ZZDesk.metainfo.xml` | app id、名称 |
| `flatpak/zzdesk.json` | app id |
| `appimage/*` | 名称 |
| `Cargo.toml` | 包名 `zzdesk` → `zzdesk`（注意：库名 `libzzdesk` 为动态库符号名，改动风险大，评估后处理） |

### 2.6 语言文件

全部 `src/lang/*.rs` 中的 "ZZDesk" → "ZZDesk"，其中：
- `Slogan_tip` 值改为「一切皆有可能」（cn.rs）/ Everything is possible（en.rs）
- `template.rs` 的 key 同步改（key 即英文文本）
- `it.rs` 由维护者人工维护，其非空翻译值中的 ZZDesk → ZZDesk（仅改品牌名，不改其他）

### 2.7 文档

README.md、docs/*.md、fastlane metadata、.github 工作流中的链接/名称清理。

## 3. 详细设计

### 3.1 默认服务器

`libs/hbb_common/src/config.rs`:
```rust
pub const RENDEZVOUS_SERVERS: &[&str] = &["101.132.158.66"];
pub const RS_PUB_KEY: &str = "00z6eOFdw3AxaiEM7bNaL9VhmIaY/UN+B7Rw==";
```

- 101 服务器为 hbbs/hbbr（rendezvous 21116 / relay 21117），已配置
- 服务端 `zzdesk-server` 的 `RS_PUB_KEY` 同步为此公钥
- `src/common.rs` 的 `get_api_server_()` 无官方默认（返回空，因 101 无 API 服务）

### 3.2 品牌判定逻辑

- `APP_NAME` 默认值：`"ZZDesk"` → `"ZZDesk"`
- `is_zzdesk()`：比较基准 → `"ZZDesk"`
- `is_custom_client()`：`get_app_name() != "ZZDesk"` → `!= "ZZDesk"`
- `lang.rs` translate() 替换逻辑：`!crate::is_zzdesk()` 判定后替换 "ZZDesk" → 改基准为 ZZDesk（品牌替换目标同样改）

### 3.3 协议字段（保留，不破坏兼容）

以下为**协议/平台契约字段**，改动会破坏与旧版本 ZZDesk 客户端的互通，按 Peer compatibility 原则保留：
- `zzdesk_virtual_displays`（虚拟显示平台字段）
- `org.zzdesk.zzdesk/host`（Flutter 平台通道，改名为内部标识，风险可控，评估后处理）

## 4. 复用组件

- `is_zzdesk()` / `is_custom_client()` / `get_app_name()` 品牌判定机制保留，仅改比较基准
- `lang.rs` 的 translate() 自动替换机制保留，未来可再换品牌

## 5. 实现完成状态

| 模块 | 状态 |
| --- | --- |
| 核心 Rust 配置（APP_NAME/ORG/服务器/公钥） | ✅ 完成 |
| 品牌判定逻辑（is_zzdesk / is_custom_client） | ✅ 完成 |
| Rust 方法名/符号（zzdesk_core_main 等） | ✅ 完成 |
| Android 包名（com.zzk.zzdesk） | ✅ 完成 |
| Kotlin 包目录迁移 | ✅ 完成 |
| Flutter UI（文案/链接/translate key） | ✅ 完成 |
| Flutter Dart 包名（flutter_hbb → zzdesk） | ✅ 完成 |
| 各平台打包（Windows/macOS/iOS/Linux） | ✅ 完成 |
| 语言文件（品牌 + Slogan 一切皆有可能） | ✅ 完成 |
| 虚拟显示驱动设备名（ZZDeskIddDriver） | ✅ 完成 |
| 默认服务器 101 + 公钥 | ✅ 完成 |
| 跳转域名去除 | ✅ 完成 |
| 服务端 zzdesk-server 同步改名（23 文件） | ✅ 完成 |
| 服务端版本号 1.0.1 | ✅ 完成 |
| 编译验证 | ✅ cargo check 通过 |
| 运行时独立性（配置/IPC/服务名/注册表） | ✅ 完成 |
| 图标 | ⏳ 用户后续自行替换 |

## 6. 验证方式

- `cargo check` 验证 Rust 侧编译（✅ 已通过）
- `flutter analyze` 验证 Dart 侧
- 运行后检查设置→关于 页面显示「一切皆有可能」与 ZZDesk 文案
- 连接 101.132.158.66 测试握手（Key: `00z6eOFdw3AxaiEM7bNaL9VhmIaY/UN+B7Rw==`）
