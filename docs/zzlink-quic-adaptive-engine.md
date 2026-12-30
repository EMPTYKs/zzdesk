# ZZLink 独立 QUIC：第三阶段自适应传输增强

本次是第二阶段经过 441 项实验原生、438 项默认原生和 33 项 Flutter 诊断回归之后的独立新增。第二阶段源文件已另外保留，旧安装包与 GitHub 稳定提交未被覆盖。最终二进制须在后续实际包测试后再验收。

## 参考原理（原始实现）

- [frp NAT discovery](https://github.com/fatedier/frp/tree/dev/pkg/nathole)：真实 STUN 映射观测与行为差异，不把 STUN 当直接可达保证。
- [libp2p DCUtR](https://github.com/libp2p/specs/blob/master/relay/DCUtR.md)：在现有认证信令中协调双方启动，RTT 时序。
- [Tailscale endpoint.go](https://github.com/tailscale/tailscale/blob/main/wgengine/magicsock/endpoint.go)：区分候选发现、路径信任有效性、时延选择和滞回；保留中继。
- [Pion ICE selection tests](https://github.com/pion/ice/blob/main/selection_test.go)：只有已验证候选才可参与选路，避免微小延迟差触发切换。
- [Iroh endpoint](https://github.com/n0-computer/iroh/blob/main/iroh/src/endpoint.rs)：明确区分端点、传输与路径选择，不把多路径状态混成单个 TCP 地址。
- [Nebula punchy](https://github.com/slackhq/nebula/blob/master/punchy.go)：对已知路径做受控保活，保留失败回退。
- [ZeroTier 协调报文](https://github.com/zerotier/ZeroTierOne/blob/dev/node/Packet.hpp)、[EasyTier 讨论](https://github.com/EasyTier/EasyTier/issues/2165)：采用认证对端协调；避免广泛猜测/枚举端口。
- [Android Network](https://developer.android.com/reference/android/net/Network)、[RFC 9000](https://www.rfc-editor.org/rfc/rfc9000.html)：每 socket 网络绑定，QUIC Initial 最小报文及路径认证。

没有导入这些项目的源代码或增加其外部公共中继；在 ZZDesk 已有签名、原 Owner、应用会话迁移和旧协议基础上实现。

## 与阶段二的区别

1. **两套真实 socket 的候选多样性。** 在同一所选网络上，独立绑定最多两个实际 UDP socket；每个最多四个真实、去重的 STUN 映射。优先重复观测，同一 socket 从 STUN 到打洞到 QUIC 全程保留。每组独立认证密钥，本阶段配对为 slot0↔slot0 与 slot1↔slot1，暂未做四组全交叉；无猜测端口和随机扫描。
2. **共同提名。** 实际双向探测按候选地址记录，不混合不同 socket 或不同源的证据。每组用独立随机 nonce、带节奏变化与小幅抖动的有界检查。双方交换本次 owner 认证的 READY 样本，控制端只在相交的已验证组中选路，再由被控端 ACK 本次提名。TLS exporter 另外绑定所选 slot。
3. **双尺寸验证。** 初始使用小型同 socket 认证报文开映射；随后只向已证明的小包路径发送完整 1200 字节认证挑战，响应保持同样大小、精确认证；每路径最多四次大包请求。小包可通而完整双向大包不能通的候选不提名，符合 QUIC Initial 的报文要求。每 socket 至多 32 主动挑战、128 接收；两组总主动挑战至多 64，仍有绝对截止。
4. **Android 网络身份。** API 23+ 将本次候选 socket 和 DNS 绑定到当时的系统 active Network（保留系统 VPN/路由选择），不使用 bindProcessToNetwork，不碰旧 WebRTC、TCP 和中继 socket。通过应用上下文读取网络及 LinkProperties 摘要，只在本机使用；对实际 fd 使用 fromFd 复制描述符后绑定，不转移原描述符所有权。网络 epoch 改变时取消未经确认的候选，已连接 QUIC 关闭并经原桥安全回退。API 22 或无法绑定时保留原路径。
5. **质量选择与保活。** 候选提名使用双方确实采样的 RTT；已确认 QUIC 使用已认证编号的 direct/relay roundtrip，比较新鲜样本，不使用假造丢包指标。稳定时保活 2→4 秒，抖动或错过回包时 1 秒；原 8 秒失活截止保留。连续三次直连 RTT 明显劣于可测的中继时，经现有屏障回退。无法测出中继质量时不因一次高延迟放弃直连。这是保守的活性自适应，**不是声称测出了运营商精确 NAT TTL**。
6. **不重新登录的恢复。** QUIC 实验 owner 成功切换且安全回退至已确认中继后，重新发现实际 socket/网络和候选，最多两轮新 QUIC 尝试，等待三秒冷却，新的 owner attempt/候选证明与逻辑 epoch；候选阶段明确检测到 Android 网络变化也允许下一轮尝试。旧 RTC 的连续后台重试仍保留，但仅当 WebRTC 原设置允许。旧会话的延迟控制帧按本次 attempt、session、kind 过滤，接收和截止有界。
7. **独立于 WebRTC 开关。** 实验包有单独 QUIC 开关（默认关闭），必须明确允许现有中继转直连及 QUIC。可关闭 WebRTC 而单独测试 QUIC；不因此额外启动 RTC listener。现有旧设备、代理、强制中继、权限受限及非普通远程会话策略保留。真正的 QUIC 数据承载只有已登录 owner 准入及切换屏障完成后才标记。

## 验收边界

- 保留阶段一 120/120 Windows、24/24 Pixel8 实际本机夹具结果。
- 阶段二全量 Windows：实验 441 通过、默认 438 通过，均 7 显式忽略；Flutter 33 通过；已保存阶段二源文件回退快照。
- 阶段三专项分步骤实跑：两 socket/共同提名 60/60、质量与重复迁移 63/63，完整 1200 字节报文及小包只能通的反例 64/64。实际原应用会话使用两轮 QUIC/TCP 转换、原 cipher 和 owner，真实键盘/延迟/剪贴板帧传输。最新旧信令隔离与独立开关加入后的结果见最终回归日志。
- 正式公网效果仍需两端实验包启动并打开明确设置。必须实测同网正向基线和相同目标的 Wi-Fi/蜂窝对照，记录采样映射、每组实际小包/1200 字节、共同提名、TLS/owner、最终确认协议和应用 RTT。不能把隔离样本推成百分之百直连。严格双侧目的地址相关 NAT/网络过滤、没有可用 IPv6 时可能无法直连。
- 只新增受控 IPv4 QUIC 实验，不替换现有 IPv6 直连、WebRTC、KCP 或中继；本次不修改 101、不改 ID、公钥及服务器配置。Apple 实验构建暂未验证，不动免费 CI。

