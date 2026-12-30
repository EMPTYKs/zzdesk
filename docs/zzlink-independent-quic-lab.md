# ZZLink 独立 UDP / QUIC 实验引擎（阶段一）

## 状态

本次只增加独立 Rust 实验 `examples/zzlink-quic-lab/src/bin/same_socket_punch.rs`，不是正式客户端的新增可选传输。它使用真实 Windows UDP socket、真实 Quinn QUIC 和双向 TLS；全部地址均为 127.0.0.1。原来客户端、服务器、WebRTC、TCP/UDP/IPv6、中继迁移、默认配置、用户 ID、权限及主工作区 Cargo.lock 都没有变动。实验 Cargo.lock 仅增加对已有 ring 0.17.14 的直接引用。原 `cargo run` 仍默认运行此前的 QUIC 实验。

## 开源方案研究及取舍

| 参考 | 值得吸收 | 本阶段实现或限制 |
|---|---|---|
| [frp XTCP](https://github.com/fatedier/frp/tree/dev/pkg/nathole) | 分开做公网映射观测、NAT 行为归类及连接验证 | 现有 ZZLink 同 socket STUN 实验可复用；本实验用已知的隔离映射地址，不将 STUN 结果当成必然可达 |
| [libp2p DCUtR](https://github.com/libp2p/specs/blob/master/relay/DCUtR.md) | 基于现有信令/中继 RTT 协调双方发包 | 本机控制消息往返实测 RTT、分别安排启动；就绪屏障在本机模拟，未接线上签名信令 |
| [Tailscale magicsock](https://github.com/tailscale/tailscale/blob/main/wgengine/magicsock/magicsock.go) | 稳定 socket、端点发现、路径跟踪 | 不关闭已建立映射的 socket，直接将所有权交给 QUIC；重绑定负例 |
| [Nebula punchy](https://github.com/slackhq/nebula/blob/master/punchy.go) | 双方主动发包、限速与合适的路径保活 | 本机双方有限节奏探测；不增加后台无限心跳 |
| [Iroh](https://github.com/n0-computer/iroh) | QUIC 连接身份、发现和直连/中继路径分离 | 双向 TLS 证书校验，独立实验；不依赖其公共中继 |
| [ZeroTier Packet](https://github.com/zerotier/ZeroTierOne/blob/dev/node/Packet.hpp) | 协调端点和直连通知 | 仅响应本次授权对端；不复制协议/扫描能力 |
| [EasyTier](https://github.com/EasyTier/EasyTier) | 困难 NAT 需要独立路径策略 | 实现有限的真实源端口修正，不使用随机端口扫描；其[异常流量报告](https://github.com/EasyTier/EasyTier/issues/2165)说明必须限制探测范围 |
| [RFC 8445](https://www.rfc-editor.org/rfc/rfc8445.html), [RFC 9000](https://www.rfc-editor.org/rfc/rfc9000.html) | 可达性验证、peer-reflexive 概念、QUIC 路径与 TLS | 认证后的真实源地址、双向挑战、QUIC真实应用回包；小包成功不是 QUIC 可用的证明 |

以上是原理对照而非把各项目代码拼接；未引入其任何实现代码或新增公网服务。

## 二进制和安全边界

- 本机实验的 74 字节定长帧：8 字节域分隔、1 字节角色、1 字节类型、32 字节随机挑战、32 字节 HMAC-SHA256。每次发送有独立的 CSPRNG nonce；本次实验密钥只在两端内存中共享。校验精确长度、角色、类型、MAC、源地址、对应当前未应答挑战。不使用自制加密算法。
- 观察到经过认证、同一允许 IP 的新源端口时最多修正一次。仅合法挑战可触发修正，不能根据未知 UDP 数据或仅收到旧 ACK 切地址。清掉旧候选的证明和 RTT 样本；新路径必须完成新的双向证明。无端口枚举、无预测扫描。
- 每端 560ms 硬截止、最多 14 个主动挑战、128 个接收包预算；受控的逐包回应。已就绪仍回复直至双方都确认，再早交接；本机就绪通过共享标记模拟，未来必须绑定现有认证会话。真实、非重传挑战的 RTT 样本用于实验 QUIC 初始 RTT（50–500ms 保守限制）；没有把中继 RTT 当成直连 RTT。
- 经过探测的本地 socket 原样交给 Quinn Endpoint::new，验证前后地址一致，检查 QUIC 双方实际远端地址等于证明结果。生成一次性双向信任的 TLS 证书，固定 ALPN，验证实际 32 字节应用挑战回包才记录 direct=true。探测成功、未完成 TLS、路径地址不符或应用数据失败，均不能显示直连成功。
- 本机测试使用预先分配的地址/密钥，**不是生产密钥分配设计**。正式接入须采用已有签名设备身份、会话 ID/角色/随机挑战/时效/网络 epoch 绑定、双端明确授权，不信任任意公网源地址；客户端正式开关、兼容协商、权限规则、默认中继不改变。

## 24 次实际 UDP/QUIC 路径试验

使用两个实际内部 socket 与三个实际模拟外部映射 socket；本机数据报通过可控逐包转发夹具，分别模拟过滤、单侧映射变化、短时阻断与可重复的丢包相位、包长限制。夹具是 NAT 行为模型，不是物理路由器、ISP 或真实 Android 网络。

| 测试 | 预期/实测 |
|---|---|
| 普通无过滤 QUIC | 1/1 加密应用回包 |
| 双侧出站过滤，只用单向 QUIC | 0/1（预期失败） |
| 双侧出站过滤，协调同 socket | 5/5 加密应用回包 |
| 210ms 短时阻断 + 每第7个包丢失，改变相位 | 5/5 |
| 单侧映射变化、对侧可接收，固定映射 | 0/1（预期失败） |
| 同上，认证后修正真实源端口 | 5/5 |
| 双侧严格过滤、映射变化且无入站证明 | 0/1（预期失败） |
| 已打洞但换 socket | 0/1（预期失败） |
| 小包双向证明成功，超过1000字节被阻断 | 0/1 QUIC 成功（预期失败；RFC 9000 客户端 Initial 至少1200字节） |
| 永久封锁 | 0/1（预期失败） |
| 错误本次密钥 | 0/1（预期失败） |
| 错误 TLS 客户端证书 | 0/1（收到双向 UDP 证明但 TLS 拒绝） |

2026-12-29 实跑：早交接优化后受限测试约 172–176ms（初版固定窗口约 650ms），单侧映射修正约 170–175ms，弱网不同丢包相位约 341–637ms。普通无过滤基础 QUIC 约 55ms；早交接不意味着应让正常首选路径额外等待。结果仅针对本机隔离夹具。初次早交接未使用测得 RTT 时，弱网一例失败；随后修复并重新执行全部案例。原 QUIC 例程同时保留：控制/批量流隔离、1MiB 精确内容、正常端口迁移、错误信任根拒绝。未声明相较当前 WebRTC 公网实际成功率有任何定量提升。

## 运行

在 `examples/zzlink-quic-lab` 目录，使用已有 stable Rust（Quinn 0.11.9 要求至少 Rust 1.85，不能随意升级主项目兼容工具链）：

```powershell
$env:CARGO_NET_OFFLINE='true'
cargo +stable run --locked --offline --bin same_socket_punch
cargo +stable run --locked --offline
```

## 下一阶段（正式接入前的准入）

1. 将现有 same-socket STUN/签名挑战模块与独立 transport 适配器连接，按照实际候选 socket 的网络地址和 epoch 记录观测，保留现有签名票据与设备验证；不要照搬实验共享密钥或固定 localhost 信任根。
2. 先把独立协议协商和 transport 适配单独隔离、默认关闭，旧客户端仍原路径，不改主工程 Rust 版本直到 Win/Android/iOS/macOS 编译兼容已核实。
3. 真实 Pixel 8 使用绑定候选 socket 的 Android Network，在 LAN 正向控制后，分别在 Wi-Fi/蜂窝网络与同一家庭电脑做配对 A/B。观察真实 STUN 映射、每个方向是否收到、1200 字节报文能否过、双端 TLS 和应用数据是否完成。现有 WebRTC、中继不变，不擅改路由器/运营商网络。
4. 若两侧没有可验证路径（包括严格双侧目的地址相关映射/过滤），不承诺 100% 穿透，也不尝试广泛扫描。原中继必须继续承载画面和操作。任何中继→QUIC 切换必须经过原会话一致性屏障和真实数据验证，并能回滚；按直连成功率、首帧耗时、输入 RTT、画面中断、开销和回退率对同网络 A/B。实验成功不作为正式发布依据。

## 实机和重复回归补充

最终算法在 Windows 运行 4 轮，每轮 24 项，96/96 符合预期（正向成功和预期失败都计作测试通过），其中三轮日志留存于忽略的 target 实验目录。追加回归中受限建连约 171–221ms，端口修正约 170–177ms，短时阻断及丢包约 335–637ms。原 `cargo run` QUIC 流控/重绑定/证书验证示例通过。

使用现有 Android NDK 26.3.11579264、stable Rust 和离线锁定依赖，生成 aarch64 Linux Android ELF 可执行程序（4,455,320 字节，SHA256 7D6AE93D5479621143A369633FE81698C82576C18FF0B6D0FFF2911F511CF632）。在指定的 USB Pixel 8 上核验同一 SHA256 后，以 adb shell 临时运行；**24/24 项通过**，受限过滤 5/5（182–201ms）、模拟端口变化 5/5（191–202ms）、弱网 5/5（390–652ms），其余负例符合预期。结束后只清理临时可执行程序，保留测试日志。没有修改或替换已安装的 ZZDesk 客户端，也没有使用 Wi-Fi/蜂窝对家庭电脑进行实际传输；这是 Android 真机上的本机 UDP/QUIC 隔离实验。

增加独立自动化入口：`cargo +stable test --locked --offline --manifest-path examples/zzlink-quic-lab/Cargo.toml --bin same_socket_punch -- --nocapture`，最终再次执行全套 24 项，1 个 Rust 集成测试通过。因此 Windows 共 5 轮 120 项符合预期，Pixel 8 24 项；不是 144 个公网连接。测试和生产编译相互隔离。