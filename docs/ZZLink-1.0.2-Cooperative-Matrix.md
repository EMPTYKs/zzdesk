# ZZLink 协同打洞与自适应探测强化（1.0.2）

## 本次改进

1. 每次尝试随机节奏使用 nonce 的随机后缀，不再被连续重试的固定 generation 前缀锁定。ICE 快慢端互补，扩展窗口与检查数保持不变。
2. 保留首周期短 ICE → 原双套接字矩阵 → 扩展 ICE 的顺序，后续奇数周期矩阵优先，偶数周期恢复原顺序。每周期方式完整，原 WebRTC、TCP、UDP、IPv6、加密中继均未移除。
3. 精确匹配且通过 owner MAC 的入站小报文提供可信路径反馈，每条候选最多一次触发优先级提升，仍按现有节奏与 32 次上限探测；不猜测未认证端口，不新增对外扫描。
4. 局部已完成验证的 socket 在同行 socket 仍等待时继续回答认证请求，发送探测仍按原时间截止；在双方经已授权中继交换 READY/提名期间，已经证明的地址也可收到不阻塞控制面的有限回复。不会延长控制超时，不在实际 QUIC 会话接管后继续发探测。
5. Windows unconnected UDP 的 10054 ICMP port-unreachable 只表示某个数据报的路径可能不可达。单个已签名候选产生这类反馈时，不直接废弃共享 socket；最多忽略 32 次这一特定错误，其他错误仍失败。最终必须通过双向小报文、1200 字节探测、双方提名及互认证 QUIC TLS，再进行原 owner admission。

## 参考与设计原则

- [RFC 8445 ICE](https://www.rfc-editor.org/rfc/rfc8445.html)：认证连通性检查、触发式检查及双方候选提名。此实现为 ZZLink 独立矩阵，并非复刻 WebRTC 高层传输。
- [libp2p DCUtR](https://github.com/libp2p/specs/blob/master/relay/DCUtR.md)：利用现有中继进行双方同步，失败保持中继。ZZLink 保留原签名 owner、授权、认证和双端协调屏障。
- [RFC 9000 QUIC](https://www.rfc-editor.org/rfc/rfc9000.html)：真实路径确认与至少 1200 字节路径验证。本次没有降低已有验证标准。

## 验收范围

专项使用真实本地 UDP 套接字而非虚构成功状态：相同候选集的 150ms 短暂双向可达窗口、同样的 800ms 延迟认证探测、已验证 socket 在中继控制交换期间的响应、拒绝不支持 1200 字节的路径，以及固有 Windows ICMP 错误上限和新旧模式顺序。公网 NAT、运营商网络与 Pixel 实机直连率须双方安装新版本验证，不将隔离实验百分比当真实公网成功率。此次仅影响新 QUIC 引擎，不新增服务，不需更新 101；独立 QUIC 首连仍需要另行部署新版 HBBS。

## 本轮已实测结果（隔离环境）

- 四项真实 UDP 专项重复 5 次，共 20/20 通过；150ms 受限窗口旧策略 0/5，新策略 5/5；800ms 晚到认证请求（本地槽位及中继控制等待）均为旧 0/5、新 5/5。均为人工构建的受控场景，不是公网比率。
- 原生 gated 529 passed / 11 ignored / 0 failed；default 438 passed / 7 ignored / 0 failed；Android ARM64 release check 通过。真实独立 WSS Hub+ICE/QUIC TLS+原 application KX 通过。
- 隔离实际 ICE 匹配拓扑渐进策略 6/8、同时展开 2/8；四候选 restricted-pair 二者 2/2，六候选 restricted-pair 同时0/2、渐进2/2，单侧 symmetric 的四、六候选均为同时0/2、渐进1/2；两侧 symmetric 的另一个拓扑均失败，未伪造成功。部分失败虚拟拓扑 cleanup deadline，已明确记录。不同随机拓扑统计不代表公网升级幅度。
