<p align="center">
  <strong>ZZDesk — 独立、安全、开源的远程桌面</strong><br>
  <em>您的数据，完全由您掌控</em><br>
  <a href="#快速开始">快速开始</a> •
  <a href="#功能特性">功能特性</a> •
  <a href="#构建指南">构建指南</a> •
  <a href="#项目结构">项目结构</a>
</p>

**ZZDesk** 是一款使用 Rust 编写的高性能远程桌面软件，开箱即用，无需繁琐配置。您完全掌控自己的数据，无需担忧安全问题——可以选择官方 rendezvous / relay 服务器、自建服务器，甚至编写自己的服务器。

ZZDesk 基于开源生态深度定制，完全独立于上游项目运行：独立的品牌标识、独立的默认服务器、独立的配置文件与系统集成。安装后与任何开源版本互不冲突。

## 功能特性

- 🚀 **高性能**：基于 Rust 与 WebRTC，低延迟、高帧率，流畅的远程控制体验
- 🔒 **端到端安全**：默认使用配置的公钥（`RS_PUB_KEY`）进行密钥交换与加密传输，数据全程加密
- 🌐 **灵活组网**：支持官方服务器、自建 rendezvous / relay 服务器，或直连（TCP 打洞 / 中继）
- 🖥️ **全平台**：Windows / macOS / Linux / Android / iOS
- 🎮 **双向控制**：远程键盘、鼠标、剪贴板、音视频流传输
- 📁 **文件传输**：基于自研协议的安全文件传输
- 🎨 **现代化界面**：桌面与移动端均采用 Flutter 构建的现代 UI

## 快速开始

### 准备 Rust 与 C++ 构建环境

- 安装 [Rust](https://www.rust-lang.org/tools/install)
- 安装 [vcpkg](https://github.com/microsoft/vcpkg)，并正确设置 `VCPKG_ROOT` 环境变量：

  - Windows: `vcpkg install libvpx:x64-windows-static libyuv:x64-windows-static opus:x64-windows-static aom:x64-windows-static`
  - Linux/macOS: `vcpkg install libvpx libyuv opus aom`

- 克隆并运行：

```sh
git clone https://github.com/EMPTYKs/zzdesk.git
cd zzdesk
cargo run
```

## 构建指南

### Linux

#### Ubuntu / Debian

```sh
sudo apt install -y zip g++ gcc git curl wget nasm yasm libgtk-3-dev clang libxcb-randr0-dev libxdo-dev \
        libxfixes-dev libxcb-shape0-dev libxcb-xfixes0-dev libasound2-dev libpulse-dev cmake make \
        libclang-dev ninja-build libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev
```

#### openSUSE Tumbleweed

```sh
sudo zypper install gcc-c++ git curl wget nasm yasm gcc gtk3-devel clang libxcb-devel libXfixes-devel cmake alsa-lib-devel gstreamer-devel gstreamer-plugins-base-devel xdotool-devel
```

#### Fedora

```sh
sudo yum -y install gcc-c++ git curl wget nasm yasm gcc gtk3-devel clang libxcb-devel libxdo-devel libXfixes-devel pulseaudio-libs-devel cmake alsa-lib-devel gstreamer1-devel gstreamer1-plugins-base-devel
```

#### Arch (Manjaro)

```sh
sudo pacman -Syu --needed unzip git cmake gcc curl wget yasm nasm zip make pkg-config clang gtk3 xdotool libxcb libxfixes alsa-lib pipewire
```

#### 安装 vcpkg

```sh
git clone https://github.com/microsoft/vcpkg
cd vcpkg
git checkout 2023.04.15
cd ..
vcpkg/bootstrap-vcpkg.sh
export VCPKG_ROOT=$HOME/vcpkg
vcpkg/vcpkg install libvpx libyuv opus aom
```

#### 编译

```sh
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
source $HOME/.cargo/env
git clone --recurse-submodules https://github.com/EMPTYKs/zzdesk
cd zzdesk
mkdir -p target/debug
wget https://raw.githubusercontent.com/c-smile/sciter-sdk/master/bin.lnx/x64/libsciter-gtk.so
mv libsciter-gtk.so target/debug
VCPKG_ROOT=$HOME/vcpkg cargo run
```

### Docker 构建

克隆仓库并构建 Docker 容器：

```sh
git clone https://github.com/EMPTYKs/zzdesk
cd zzdesk
docker build -t "zzdesk-builder" .
```

每次需要构建应用时，运行以下命令：

```sh
docker run --rm -it -v $PWD:/home/user/zzdesk -v zzdesk-cargo-git:/home/user/.cargo/git -v zzdesk-cargo-registry:/home/user/.cargo/registry -e PUID="$(id -u)" -e PGID="$(id -g)" zzdesk-builder
```

> **说明**：首次构建可能需要较长时间（依赖缓存），之后会更快。如需指定不同参数，可在命令末尾追加，例如构建优化版 release：

```sh
# 生成的程序位于 target 目录下
target/debug/zzdesk
# 或 release 版
target/release/zzdesk
```

请确保在 ZZDesk 仓库根目录运行上述命令，否则程序可能无法找到所需资源。

## 自建服务器

ZZDesk 完全支持自建 rendezvous / relay 服务器，实现数据的完全自控。服务器端代码（`zzdesk-server`）与客户端分离，两者独立演进、互不干扰。

### 配置项

在客户端配置文件（`ZZDesk.toml`）中可设置：

- `rendezvous`：默认 rendezvous 服务器地址（默认 `101.132.158.66:31116`）
- `relay`：默认 relay 服务器地址（默认 `101.132.158.66:31117`）
- `RS_PUB_KEY`：服务器公钥，用于密钥交换与通信加密

## 项目结构

```
zzdesk/
├── src/                      # Rust 客户端主代码
│   ├── server/               # 音频 / 剪贴板 / 输入 / 视频 / 网络
│   ├── platform/             # 平台相关代码
│   └── ui/                   # 遗留 Sciter UI（已弃用）
├── flutter/                  # 现代 Flutter UI
│   ├── lib/desktop/          # 桌面端
│   ├── lib/mobile/           # 移动端
│   └── lib/common/           # 共享代码
├── libs/
│   ├── hbb_common/           # 与服务器共享的基础库（普通工作区成员）
│   ├── base/                 # 客户端专用：协议、文件传输、键盘、平台代码
│   ├── scrap/                # 屏幕捕获与视频编解码
│   ├── enigo/                # 跨平台键盘 / 鼠标控制
│   └── clipboard/            # 剪贴板
├── docs/                     # 文档
└── res/                      # 资源
```

## 许可

本项目基于开源生态定制，保留上游开源许可。详情见 [LICENCE](./LICENCE)。

## 联系我们

- 问题反馈 / 功能建议：请在 [GitHub Issues](https://github.com/EMPTYKs/zzdesk/issues) 提交
