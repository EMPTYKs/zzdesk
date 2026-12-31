# ZZDesk

> **项目来源 / Upstream attribution**
>
> ZZDesk 是基于 [RustDesk](https://github.com/rustdesk/rustdesk) 开发并独立维护的开源衍生项目，并非 RustDesk 官方版本，也不代表原项目的认可或支持。感谢 RustDesk 项目及其所有贡献者。上游代码版权归原权利人所有，第三方组件遵循各自的许可证和版权声明。
>
> 本项目已对上游代码进行修改，包括品牌与跨平台界面、网络连接与 ZZLink 传输策略等。版本 1.0.3（2026-12-30）的修改记录见 [CHANGELOG-1.0.3](docs/CHANGELOG-1.0.3.md)；1.0.4 的更新说明见 [CHANGELOG-1.0.4](docs/CHANGELOG-1.0.4.md)。ZZDesk 依照 [GNU AGPL-3.0](LICENCE) 分发；对应服务端源码见 [ZZDesk Server](https://github.com/EMPTYKs/zzdesk-server)。
>
> ZZDesk is an independently maintained fork of RustDesk, not an official RustDesk release or an endorsed product. We thank the upstream authors and contributors. Upstream copyrights and applicable third-party licenses remain in effect. See the linked changelog and license for modification history and distribution terms.

ZZDesk 是一款独立的开源远程桌面软件，适用于远程办公、设备维护和在线技术支持。你可以通过设备 ID 连接远程电脑，也可以在局域网内直接输入 IP 地址。连接后，可按对方授予的权限查看屏幕、操作键盘和鼠标、同步剪贴板或传输文件。

[下载与安装](#下载与安装) · [首次连接](#首次连接) · [文件传输](#文件传输) · [连接方式](#连接方式) · [常见问题](#常见问题) · [源码构建](#源码构建) · [项目结构](#项目结构)

## 下载与安装

在 [ZZDesk 发布页](https://github.com/EMPTYKs/zzdesk/releases) 选择与你的操作系统和处理器架构匹配的版本。两台设备都需要运行 ZZDesk。

| 平台 | 使用前的准备 |
| --- | --- |
| Windows | 启动 ZZDesk。需要远程操作管理员权限窗口时，在被控电脑上按提示完成提权。 |
| macOS | 在「系统设置 → 隐私与安全性」中为 ZZDesk 授予屏幕录制权限。需要远程操作时，再授予辅助功能权限。 |
| Linux | 在图形桌面中启动 ZZDesk。使用 Wayland 时，按系统提示选择要共享的屏幕。 |
| Android | 安装对应架构的 APK。共享本机屏幕时，启动服务并允许屏幕捕获。需要远程触控时，按提示启用辅助功能服务。 |
| iOS | 可作为控制端连接其他设备。 |

## 首次连接

以从笔记本电脑访问办公室电脑为例。发起连接的笔记本是**控制端**，提供屏幕和操作权限的办公室电脑是**被控端**。

1. 在办公室电脑上打开 ZZDesk，确认服务已启动，记下首页显示的本机 ID。
2. 在笔记本上打开 ZZDesk，在「远程 ID」中输入办公室电脑的 ID，点击「连接」。
3. 按被控端的验证方式完成授权。需要密码时，输入办公室电脑上显示的「一次性密码」。需要人工确认时，由办公室电脑前的用户核对请求后点击「接受」。
4. 连接成功后，先确认看到的是目标电脑的桌面。需要操作时，检查被控端是否允许键盘和鼠标输入。
5. 使用完毕后，关闭远程会话窗口或在被控端断开连接。

### 选择访问权限

- **演示或指导**时，选择「仅共享屏幕」，由对方在本机完成操作。
- **远程协助**时，按任务需要开放键盘、鼠标、剪贴板、声音和文件传输权限。
- **无人值守访问**时，在被控电脑的「设置 → 安全」中配置固定密码和验证方式，并确认重启后服务能自动启动。离开现场前，先用另一台设备测试连接。

临时协助时，只向可信的协助者提供本机 ID 和一次性密码。协助结束后，可在被控端点击「刷新密码」更新一次性密码。

## 文件传输

1. 在控制端输入对方的 ID，选择「传输文件」，按提示完成验证。
2. 在文件管理窗口中确认本地和远程目录。发送文件时，先在远程侧打开目标目录，再在本地侧选中要发送的文件。
3. 点击发送按钮，等待任务完成。接收文件时，交换源目录和目标目录。
4. 如果目标目录已有同名文件，先核对文件名和路径，再决定是否覆盖。

如果能看到远程桌面却无法传输文件，请检查被控端的文件传输权限，以及当前系统账户对目标目录的写入权限。

## 连接方式

| 方式 | 适用场景 | 控制端填写的地址 |
| --- | --- | --- |
| 默认服务器 | 两台设备位于不同网络，希望直接使用默认配置 | 对方的设备 ID |
| 局域网直连 | 两台设备之间可以直接访问 IP 地址 | 被控端 IP 或 IP 加端口 |
| 自建服务器 | 团队希望自行管理设备注册和中继服务 | 对方的设备 ID |

通过 ID 连接时，ID 服务器负责设备注册和连接协调。两端会尝试建立直接连接，无法直连时可通过中继服务器转发会话流量。

### 局域网直连

1. 在被控端打开「设置 → 安全」，解锁安全设置，勾选「允许 IP 直接访问」。
2. 确认监听端口。默认使用 TCP `31118`。如有防火墙限制，允许可信局域网内的控制端访问该端口。
3. 在控制端的「远程 ID」输入框中填写被控端的局域网地址，例如 `192.168.1.25:31118`，点击「连接」并完成验证。

请将示例地址替换为被控端的实际地址。使用默认端口时，可只填写 IP。临时使用完毕后，可在被控端关闭「允许 IP 直接访问」。

### 自建服务器

本仓库提供 ZZDesk 客户端。部署好 ID 服务和中继服务后，在两台设备上分别打开「设置 → 网络 → ID/中继服务器」。如果设置已锁定，先点击「解锁网络设置」。

| 配置项 | 填写内容 | 示例 |
| --- | --- | --- |
| ID 服务器 | 设备注册和连接协调服务的地址 | `id.example.com:31116` |
| 中继服务器 | 转发会话流量的服务地址 | `relay.example.com:31117` |
| Key | 部署时生成的服务器公钥 | 从管理员处获取完整公钥 |

示例使用 ZZDesk 的默认端口。请替换为实际域名或 IP 和部署端口，公钥也要与该部署匹配。保存后，确认两端均已就绪，再通过设备 ID 测试连接。恢复默认服务时，清空自建服务器地址和对应的 Key 并保存。

## 常见问题

| 现象 | 排查步骤 |
| --- | --- |
| 找不到设备或显示离线 | 确认被控端已启动服务，核对 ID，并检查两端是否使用同一套 ID 服务器。 |
| 连接超时 | 使用 ID 时检查服务器地址和网络连通性。使用 IP 时检查被控端的监听端口和防火墙规则。 |
| 提示密码错误 | 确认使用的是被控端当前的连接密码。若对方已刷新一次性密码，请重新获取。 |
| 能看到画面，无法操作 | 检查是否启用了「仅共享屏幕」。在 macOS 上检查辅助功能权限，在 Android 上检查辅助功能服务。 |
| 黑屏或没有画面 | 检查屏幕录制或捕获授权。使用 Wayland 时，在被控端确认已选中正确的屏幕。 |
| 画面卡顿 | 降低画质或分辨率，暂停大文件传输，再观察画面是否恢复流畅。 |

## 源码构建

ZZDesk 使用 Rust 实现连接、屏幕捕获、输入和文件传输，使用 Flutter 构建桌面和移动界面。原生客户端通过桥接文件调用 Rust。Web 客户端使用独立的 JavaScript 运行时，通过 [Web 桥接层](flutter/lib/web/bridge.dart) 与 Flutter 通信。

### 获取源码

```sh
git clone --recurse-submodules https://github.com/EMPTYKs/zzdesk.git
cd zzdesk
```

已有工作副本时，可在仓库根目录执行 `git submodule update --init --recursive` 补齐子模块。

### Windows x64 构建示例

以下步骤以 PowerShell 为例。准备 Git、Python 3、Rust MSVC 工具链、Flutter SDK 和 Visual Studio 的「使用 C++ 的桌面开发」工作负载。先运行 `flutter doctor -v` 检查 Windows 桌面开发环境。

1. **核对版本。** 当前 [构建工作流](.github/workflows/flutter-build.yml) 的 Windows x64 配置使用 Rust 1.75 和 Flutter 3.24.5。切换分支后，以对应分支的工作流为准。
2. **准备桥接文件。** 从同一提交的 [桥接工作流](.github/workflows/bridge.yml) 获取 `bridge-artifact`，按仓库相对路径还原文件。确认 `src/` 下有 `bridge_generated.rs` 和 `bridge_generated.io.rs`，`flutter/lib/` 下有 `generated_bridge.dart` 和 `generated_bridge.freezed.dart`。这些文件由 CI 生成，常规克隆后需要单独准备。
3. **安装原生依赖。** 在仓库根目录运行以下命令。示例将 vcpkg 安装在仓库的同级目录，依赖清单见 [vcpkg.json](vcpkg.json)。

   ```powershell
   git clone https://github.com/microsoft/vcpkg.git ../vcpkg
   $env:VCPKG_ROOT = (Resolve-Path ../vcpkg).Path
   git -C $env:VCPKG_ROOT checkout 9e593bb18ea69cc5095e012465dcd675a822ed0d
   & "$env:VCPKG_ROOT\bootstrap-vcpkg.bat"
   $env:VCPKG_DEFAULT_HOST_TRIPLET = "x64-windows-static"
   & "$env:VCPKG_ROOT\vcpkg.exe" install --triplet x64-windows-static --x-install-root="$env:VCPKG_ROOT\installed"
   ```

4. **构建并启动。** 在同一个 PowerShell 窗口中运行以下命令，保留上一步设置的环境变量。

   ```powershell
   Push-Location flutter
   flutter pub get --enforce-lockfile
   Pop-Location
   python build.py --portable --flutter --skip-portable-pack --hwcodec
   .\flutter\build\windows\x64\runner\Release\zzdesk.exe
   ```

   这组参数生成可直接运行的 Release 目录。复制到其他电脑时，请一并复制整个 `Release` 目录，保留动态库和资源文件。

### 其他平台与测试

Linux、macOS、Android 和 iOS 的工具链、目标架构和打包步骤见[多平台构建工作流](.github/workflows/flutter-build.yml)。桌面端构建入口为 [build.py](build.py)，移动端还需准备对应的 Android SDK、NDK 或 Xcode。

完成依赖准备后，可在仓库根目录运行 Rust 测试，再进入 Flutter 目录运行界面测试。各平台的特性组合见 [CI 配置](.github/workflows/ci.yml)。

```sh
cargo test --workspace
cd flutter
flutter test
```

## 项目结构

| 路径 | 职责 |
| --- | --- |
| [src/](src/) | 客户端入口、会话管理、连接协调和原生桥接 |
| [src/server/](src/server/) | 被控端的视频、音频、输入、剪贴板和网络服务 |
| [src/platform/](src/platform/) | 各操作系统的集成代码 |
| [flutter/lib/](flutter/lib/) | 桌面端、移动端界面及共享组件和数据模型 |
| [libs/base/](libs/base/) | 客户端配置键、消息协议和文件传输 |
| [libs/hbb_common/](libs/hbb_common/) | 客户端与服务器共用的配置、网络和连接协调协议 |
| [libs/scrap/](libs/scrap/) | 屏幕捕获和视频编解码 |
| [libs/enigo/](libs/enigo/) | 键盘和鼠标输入模拟 |
| [libs/clipboard/](libs/clipboard/) | 跨平台剪贴板支持 |
| [res/](res/) | 应用资源和打包文件 |

## 反馈与许可

遇到问题或有功能建议时，请在 [GitHub Issues](https://github.com/EMPTYKs/zzdesk/issues) 提交反馈。建议附上两端的系统版本、ZZDesk 版本、连接方式、复现步骤和错误提示。公开日志或截图前，请遮盖设备 ID、密码和私人信息。

ZZDesk 采用 GNU Affero General Public License v3.0（AGPL-3.0），详见 [LICENCE](LICENCE)。
