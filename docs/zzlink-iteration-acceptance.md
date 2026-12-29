# ZZLink P0 / P1 / P2 iteration acceptance record (2026-12-28)

> Historical checkpoints below describe their own date and build, not the latest source. See [1.0.2 consolidated change log](CHANGELOG-1.0.2.md) for the complete 2026-12-29 state.

## Scope and feature status

Base client master: 967c6efd2302b94135097aa7658ddabf328d5c37.
Server base master: 0307a7b7b7ed8511770cd53cb178ad18be602179, unchanged.
No source commit, push, 101 deployment, installed-client replacement, or
private release upload was performed during this iteration.

| Work | Actual status | Verification |
| --- | --- | --- |
| P0 opt-in mixed route scheduler | integrated; default off | new timing and existing path tests |
| P0 opt-in compatible native UDP probe | integrated; default off | real verified rendezvous/KCP loopback with original server and new adapter |
| P0 independent signed candidate discovery | isolated test-only prototype | two real local UDP sockets, signature, source and expiry checks |
| P0 live relay-to-direct / network migration | isolated encrypted protocol and ordering prototypes only | actual local encrypted paths, synthetic modifier/drag/file ordering, failure rollback, replay protection, SHA-256 digest |
| P1 connection diagnostics | integrated | actual UI event-driven route/RTT/throughput, strict redacted report; unavailable metrics remain unknown |
| P1 responsive QoS and file pacing | integrated; host default off | 34 Rust tests, paired modeled congestion traces and real local TCP byte integrity |
| P1 QUIC | independent experiment only | 20/20 localhost rounds; stream isolation, same QUIC connection port rebind, invalid CA rejection; Rust MSRV/release integration remains |
| P2 mobile file tasks | integrated | restore/pending/resume/cancel/retry and durable mobile checkpoint; no invented pause or iOS continuous background transfer |
| P2 device groups | integrated | persisted group membership and existing authenticated connection entry path |
| P2 troubleshooting and AI-assistance | integrated offline analysis + explicit reviewed prompt export | no configured external model, no API call, no automatic private data upload |

No existing tracked file was deleted. The original transports, policy gates,
device ID, encryption, default settings, UI actions and original installation
implementation remain. Existing mobile result panel blocks were adjusted to
retain task history instead of clearing it; previous behavior and the original
file protocol remain exercised in regression tests. Root Cargo.toml, Cargo.lock
and hbb_common submodule are unchanged. The QUIC experiment has an isolated
manifest/lock; it is not a production dependency.

## Final regression

- Flutter: 622 passed, 4 conditionally skipped, 0 failed; full suite on Windows,
  including TargetPlatform simulations of Android/iOS/Windows/macOS. Not physical
  phone or Apple computer validation.
- Rust: 390 passed, 6 explicitly ignored integration fixtures, 0 failed.
  All six ignored fixtures subsequently exercised: original verified KCP,
  original TCP direct, 4 strict TLS/signed WebRTC data-channel cases. In
  addition, the verified KCP fixture ran again with the new UDP adapter:
  seven local end-to-end runs, seven passed. Fresh local HBBS from unchanged
  server source, synthetic devices, test database, temporary process-only
  CA trust, loopback only. Test processes and generated certificate/database
  directory removed. No 101 traffic or production keys were used.
- Full suite initially exposed four stale package test fixture hashes/sizes
  from the original RustDesk name (hash of eight bytes vs six bytes "zzdesk"),
  corrected the test expectations only. A fifth installer ACL test assumed
  Temp would allow removing an empty protected directory. The security
  AccessCheck assertion is still performed and passed; explicit isolated QA
  reports cleanup permission denial separately. Production installer/security
  code and real installer state were not changed.
- QUIC standalone lab: 20 repeated local passes (not a live user session).
- Review: no tracked files deleted, no root dependency changes, diff check clean.

## Remaining acceptance gates

The entire P0 target is NOT complete: no production live migration exists.
Prioritize negotiated authenticated transport capability, binding the new
transport to the *same* live authorized connection, and integrating a bounded
ordered session ledger that tolerates a lost commit ACK. Do not start a second
normal login or relabel a relay as direct. See zzlink-migration-review.md.

Then require side-by-side old/new real runs over different NAT/network
conditions, first visible frame classified as initially direct / relay then
same-session direct / relay only / failure, with cold and warm cohorts. Verify
held keyboard/drag, permissions, file digest, frame gaps and fallback on an
actual remote desktop; keep actual unknown metrics unknown. No production
migration or QUIC switch until comparable evidence and cross-version tests.

Apple platform native builds/physical tests require a suitable Mac runner;
do not trigger paid CI or present Flutter target simulations as native builds.
Neither external model credentials nor a physical four-platform acceptance
session has been configured by this work.

## 中文验收摘要

- 已接入：默认关闭的 ZZLink 混合连接调度、兼容旧报文的 UDP 探测；连接诊断中心；被控端可选弱网响应及独立文件传输限速；移动文件任务中心与元数据检查点；设备分组、常用设备入口；本地规则诊断与脱敏 AI 提示词导出。
- 仍是实验：独立签名候选探测、QUIC、新旧链路间的同一会话迁移。隔离测试通过不等于生产端已经支持；不能将普通重连或第二次登录冒充无感直连升级。
- 全应用 Flutter 622 项通过，4 条条件跳过，0 失败。完整静态分析无 error；17 条 warning 与其他 info 属原有代码，新增独立文件没有警告。
- 全量 Rust 390 项通过，6 项默认忽略；后续单独运行原6项及新增UDP适配器一轮，共7轮真实本地服务器端到端均通过。测试包含严格 WSS TLS、签名邀请、实际 DTLS/应用加密、KCP 数据及旧客户端时长兼容性。
- 安装相关4个旧测试样例在品牌重命名后仍使用 RustDesk 八字节的 SHA256/长度，实际数据为 ZZDesk 六字节；仅修正样例。受限 Windows QA 进程无法删除已保护的空目录，生产 DACL 安全断言依旧执行并通过。未更改生产覆盖安装或更新逻辑。
- 未提交、未推送、未安装、未更新 101。各端实际公网首帧直连率、真正会话切换、Android/iOS实体设备及 Mac 实机仍待验证。
## Review pass and local platform builds
- Independent review found a possible queued pre-connect UDP datagram from the rendezvous endpoint and ambiguous clipboard privacy wording with existing remote clipboard sync. Added exact `recv_from` peer address guard, real three-socket regression, bilingual clipboard warning. No default policy or permissions changed.
- Repeated complete suites: Flutter 622 passed / 4 skipped / 0 failed; Rust 391 passed / 6 isolated fixtures / 0 failed. All migration protocol labs passed; still not integrated into live production sessions.
- Initial Windows x64 release library with hwcodec,vram,flutter and actual Flutter Release build succeeded. Native loader and required exports verified, runner DLL exactly matched newly compiled DLL, AOT rebuilt. Initial Android ARM64 cross-target check, native release build, signed Gradle release APK, native hash and ZIP integrity passed (signature v1 and v2 verified). Both products left uninstalled; original user APK and original JNI input were preserved. Rebuilds underway after review changes; do not distribute the earlier candidate as the final reviewed source.

## Reviewed platform build results (local QA, not release)
- Windows: release hwcodec/vram/flutter native library and loader checker PASS.
  Flutter Windows Release build PASS, AOT rebuilt at 16:19:23 CST and runner
  native DLL exactly matches target/release SHA256
  CA7FF46846835F451297F35F8D9FCC15E9E88A0EBCBB702121BABFD6E60C8775.
  No installer/run or existing install directory touched.
- Android: ARM64 Rust release native build PASS, offline Gradle release APK
  build PASS; verified native library hash inside ZIP, ZIP integrity and APK
  signature scheme v2, exactly the existing release signer's identity.
  Reviewed QA APK target/tmp/zzlink-platform-validation/reviewed/zzdesk-1.0.1-arm64-reviewed-validation.apk
  28,738,673 bytes, SHA256
  0115DD987DDD156AE3165507FFEE249F55C45BA1D878AE4402A86974D8A7AAD3.
  Generated JNI input restored and original root APK hash unchanged.
- Further isolated source-check KCP fixture passed after the reviewed UDP
  source verification. Both server processes and the temporary TLS/database
  fixtures were closed and removed. No production server touched.
- No macOS or iOS native build in this update; only four-platform Flutter
  simulations. No paid build, release upload or installation.
- Candidate artifacts are for this validated incremental source snapshot,
  not the complete P0 target; later test-only prototype files have no impact
  on the reviewed production build.

## P0 isolated transport prototypes (16:29 CST)
- Final targeted `zzlink::` suite: 34 passed, 0 failed (including the 8 candidate-discovery and 5 virtual-stream tests). See `target/tmp/zzlink-next-labs-final.log`.
- The existing logical Stream carries application messages across two separately encrypted local physical lanes with ordered replay, duplicate suppression, rollback, bounded buffering, and invalid-permit rejection. Local STUN fixtures validate source/transaction and bounded retries.
- These are test-only prototypes, not a deployed seamless migration implementation. Next work: production capability negotiation, authorized session binding, candidate routing, end-to-end cross-network validation. No release or installation until that integration and regression are done.

## P0 candidate ownership/admission stage (17:15 CST)
- Added private `src/zzlink/attachment_registry.rs`: bounded live owner registry, exact eligibility gate, per-owner random session and HMAC key, signed candidate proof, independent verified physical transcript comparison, one pending epoch, 15-second reservation limit, one-shot Stream delivery to the original owner, cancel/drop revocation, and no ordinary login path or network listener.
- Combined `zzlink::` regression 39/39; strengthened review tests 5/5 on real encrypted loopback Stream pairs, actual decoded application Message equality, independent fixture KX binding, wrong path/identity/MAC/plaintext/expiry/replay rejection, owner isolation and capacity.
- The module is intentionally private and not called by production session entry points yet. It cannot promise direct connections or accept remote traffic. Existing transport, security, IDs, installer, and server remain unchanged. Do not distribute prior build as full P0.

## P0 signed migration purpose (17:29 CST)
- Client and server now implement a separate optional RTC handover capability (CAP_HANDOVER=4 alongside CAP_DURATION), signed `ZZL1` payload containing bounded duration and opaque 32-byte nonzero route hint. Hint is not an authentication secret. The server requires both authenticated peers to advertise the capability and does not allocate or send a normal INVITE on failure. Old HELLO/OPEN/INVITE payloads and timing remain unchanged. Client ordinary `Session::invite` rejects the migration payload; staged dedicated `open_handover` and `invite_handover` require exact purpose. Current production client entry points **still request only existing capabilities**, no handover advertised or listener dispatch active.
- Client complete Rust regression: 410 passed, 7 isolated fixtures ignored, 0 failed. RTC targeted 11 passed, 4 then-existing isolated fixtures ignored. Server complete library regression: 35 passed, 0 failed, including real signed two-peer WebSocket handshakes using isolated DB and explicit capability along with ordinary existing tests. Server binary local build passed.
- Real local strict WSS TLS + signed RTC/ICE/DTLS/app encryption tests: 3/3 passed (new handover-purpose candidate channel, ordinary RTC, requested 20 s with legacy target negotiating 10 s). Test first failed TLS because Git OpenSSL's default CA config plus addext duplicated Basic Constraints, independently reproduced by openssl verify; regenerated using explicit minimal CA config and verified IP SAN before client run. No validation downgrade, OS trust-store change, production account/peer/101 connection or install. Temporary CA, leaf, SQLite, identities and processes removed; retained reproducible fixture script under ignored target/tmp and test log.
- Remaining critical deliverable: one actual already-authorized application Connection/Remote session must own the physical lane registry and a production-grade logical bridge; negotiate wrapping without losing framing/cipher counters or pending application data, prove candidate attachment using independently derived verified candidate transcript, then coordinated cutover/fallback and live route display. Currently no live migration. Do not promise a direct rate or package as complete P0. Client/server changes uncommitted, not deployed.

18:09 China time: isolated same logical TCP -> actual signed RTC -> TCP fallback via candidate owner registry, actual encrypted app protobuf data, input and clipboard, replay suppression; strict TLS including legacy 3/3 and prior bridge 5/5. This still uses fixture login/authorization and cutover permits. Production active Connection/Remote, WAN A/B and final fresh packaging remain pending. No user installation, Git push or service deployment.
18:11: full native client Rust regression rerun after real-owner bridge: 410 passed, 0 failed, 7 isolated tests ignored (three strict RTC fixtures above were individually run). Log: target/tmp/zzlink-real-owner-bridge-full.log. The actual app path remains unchanged.

## 19:29–19:39 integrated runtime handover and opt-in (local QA)

- Implemented actual native controller and controlled connection entry hooks: relay origin is marked only by `create_relay_connection_`; signed host IdPk advertises a separate ZZLink application framing capability only if local migration preference is explicitly Y, the real controlled RTC listener has authenticated signed handover capability from the server, and ordinary route policy permits it. Old server, disabled, old peer or unsupported versions do not send any additional framing bytes. Controller echoes only the signed supported capability over existing KX; a bounded encrypted three-message bootstrap generates independent logical keys before any app message. Original physical Stream and its cipher/codec remain owned by the queued bridge. Host unauthorized 128KiB original limit remains only on the host; controller preserves original decoder allowance for larger video/clipboard frames, with explicit 512KiB regression added.
- Candidate admission is distinct from login. Actual Remote after successful PeerInfo and actual already-authorized Connection exchange an ephemeral signing key + one-time owner session credentials over their existing logical encrypted Stream. Host lease and per-owner bounded request worker live with that Connection, revoke on close or switch sides; controlled RTC signed handover invitation looks up that exact opaque route hint and runs separate identity KX. Candidate proof is bound to independently derived signed RTC session + ordered channel IDs + both DTLS fingerprints; controller never creates a second remote login. Dispatcher accepts only the live owner and never routes handover through normal create_tcp_connection. Credentials not sent to rendezvous or logs.
- Physical lane actors use bounded independent queues; one blocked or failed direct send does not block the original relay worker. Old relay stays live for coordinated controls. Both endpoints attach before leader prepare / follower prepared / commit / committed. Application sequence + cumulative ACK dedupe preserve ordering across replay, and one-sided failure/authorization revoke coordinates retained relay fallback. Direct probes and relay keepalive are lightweight. Flutter route_changed is separate from connection_ready; display changes only after confirmed actual route, distinguishes IPv6. Separate server-config preference `allow-zzlink-migration` (default off) is independent of prior initial-route ZZLink experiment; Windows service uses existing server-config sync and authenticated RTC listener preference. Android/iOS controller, Windows/macOS host/controller use native paths where supported; iOS host is not available. Local feature is reachable when both ends and supporting server opt in, not shipped or switched on for user yet.
- Latest complete local run prior to final larger-frame/locale additions: 417 Rust client pass/0 fail, 35 server pass, 622 Flutter pass/4 platform-conditional skip, isolated real strict TLS / signed RTC / production owner dispatcher and automatic TCP->RTC->TCP with old peers 3/3 pass. Fixture now starts logical relay and host owner **before** signed candidate OPEN; signed hint equals actual owner hint, real input/clipboard and duplicate replay covered. 46 focused native cases. Test-only synthetic login policy facts are still used in the full real RTC fixture; actual logged-in remote screen on two physical networks and public WAN A/B not yet validated. Static role gates and actual app handler integration compile; no claims of 100% direct rate or real WAN improvement. Fixed-size bounded logical windows mean high RTT throughput still needs physical benchmarks; feature remains separately experimental and off by default. Relay is held for tiny control/heartbeat traffic; after confirmed direct route screen/data payload follows RTC, no promise of zero server traffic.
- Windows x64 hwcodec/vram/flutter Release compiled and runner DLL hash matched on first QA build. Final rerun after additional controller large-frame limit and locale keys is underway. Android build initially encountered missing Perl/Make and incomplete Git Perl module; located already-installed complete vcpkg MSYS2 Perl and Make, verified Locale::Maketext::Simple loads, retry using existing tools and same target paths. No new tool installation or paid builds. Existing signed release APK in repository root and installed apps remain unchanged; local QA stages only. Mac/iOS no native build in this iteration (no Mac, avoid paid quota). No Git commit/push, no 101 deployment.

## Final source checks, 19:41 CST

- Client Rust 417 passed/0 failed, 7 excluded isolated fixtures; actual strict local TLS RTC three selected fixtures passed again after the final controller large-frame fix and localization. The signed bootstrap fixture exchanges a full 512KiB frame to the controller. Server library 35 passed/0 failed. Flutter 622 passed/0 failed/4 platform-dependent skips on final localized source. Runtime route event does not reset reconnect dialog state. Git diff --check passed (line-ending notices only). Two-device WAN and actual screen-login verification are the remaining acceptance, not an inferred local result.
- Build logs: `target/tmp/zzlink-final-large-frame-regression.log`, `target/tmp/zzlink-handover-real-rtc.log`, `target/tmp/zzlink-final-server-regression.log`, `target/tmp/zzlink-final-reviewed-flutter-tests.log`. Windows final native/Flutter builds running against final source. Android uses existing MSYS Perl with complete Locale::Maketext module and Make plus existing NDK clang path; prior failures were toolchain path, not code. Current attempt in `target/tmp/zzlink-platform-validation/final/native-complete-toolchain.log`. First Windows build passed prior to final controller frame-limit correction; do not identify it as the final QA artifact.

## Physical WAN acceptance plan (requires authorization before any production update)

1. Preserve existing ID, keys, Docker data, TLS certificate, live relay, default and custom server configuration, and original Windows installation workflow. Snapshot current server/container revision and previous client package hashes. Prefer a separately isolated reachable test service if available; otherwise explicitly confirm an approved short maintenance/test window on 101 and a reversible two-client update. No paid CI, no automatic migration of keys, no user data reset. The current 101 has not been modified in this iteration.
2. On two authorized devices using actual non-LAN paths, test cold start after idle and warm reconnect with legacy mode vs new independent migration opt-in, same IDs, networks and encoder settings. Do not reinterpret TCP relay as direct. Record initial first-frame latency, initial direct protocol, candidate attempt result, measured cutover delay, confirmed route and relay media-byte reduction; compare at least 100 paired attempts if practical, and report achieved sample size instead of promising 100% NAT traversal.
3. With an actual ongoing screen session, verify video continuity, keyboard modifiers, dragging, clipboard and file integrity, permission changes and reconnect state. Simulate failure of only direct lane (controlled network switch), ensure the same session retains the authenticated relay and never logs in again; verify original mode unchanged without the opt-in, and new/old endpoint combinations and old server still work. Do not tamper with government/corporate network restrictions or open unauthorized ports.
4. Keep the independent setting experimental/default-off until physical smoke tests and throughput comparisons are satisfactory. On a confirmed regression, disable only this new feature, retain the original paths, and use saved service/client rollback artifacts if approved. No force push or live deployment before confirmation. Windows/Android local builds are QA artifacts; macOS/iOS native rebuild requires separately approved available free mac runner.

19:50 packaging checkpoint: final Windows Release compiled 19:40; runner DLL matches native build SHA256 A524B8ECF2615D67EE3CD8ACA3F683D210455B282E4A8596F64703C9A0495116. Official loader and required exports pass; independent installer explicitly requested by user 19:47. Original signed printer/privacy payloads pass preflight. Standard libs/portable/generate.py is running in session 48791; `target/tmp/zzlink-platform-validation/final/windows-installer-pack.log`. It verifies every decompressed file against Release before backing up old root EXE and copying new exact `zzdesk-1.0.1-install.exe` into project root. Do not deliver old root package until final embedded payload verification succeeds. Android first build held by dependency OpenSSL compile after host linker error (wrong target sodium for host); queued retries were canceled while waiting for lock to prioritize Windows installer, not user work. Correct script `target/tmp/zzlink-platform-validation/final/build-local-android.ps1` now follows packaging.md NDK26.3/API21/flutter,hwcodec, full existing MSYS2 toolchain, shared dual-architecture libsodium cache, bindgen Windows sysroot, split arm64; run it after installer completes. Previous Android native attempt did not modify JNI. No deployment or installation of user devices.

19:59 independent Windows installer delivered: `zzdesk-1.0.1-install.exe`, size 26,134,528 bytes, SHA-256 B0DAFE5BF746FE40D34D9D9F1ABD3869436AC8EECD60EE035D4711F1563C2637. Generated by original packer with `data.bin`; all 172 decompressed embedded files match final Release bytes, including native DLL A524B8ECF2615D67EE3CD8ACA3F683D210455B282E4A8596F64703C9A0495116 and Flutter AOT 60EF7F4A66CC8BADAC67FB8D6C7AEBaa7c0cc012dea05ec446e048315e7d3e52. Original signed printer and privacy payload preflight passed, native DLL loader/exports passed. Prior installer saved in the local validation stage. Company copy at `<local-user-directory>/Desktop\claude\zzdesk-1.0.1-install.exe` has exact same SHA-256; verified receipt; user also received private download attachment. No installer execution or live desktop replacement. Android final build uses documented NDK26.3/API21 flutter,hwcodec dual sodium and is compiling native dependencies (stage native-official-flags.log); user root APK unchanged. No server deployment or public release.

## 20:28 CST production HBBS deployment and localization follow-up

- User authorized deployment to server 101 at 20:11 CST, with timestamped rollback images. New HBBS image: zzdesk/zzdesk-server:1.0.2-zzlink-20261228-202515 (sha256:469dbf731b146b4d133e44ac664517670ad6b6cd6eebaeea79bf71cda7f3a027); Linux x86_64 static HBBS SHA256 61a31aafd06408bd78f52551a1ea44732791e45948fa6c5ed30c0a02021c1b7a. Built from the existing local source and cache. New image derived from the exact prior production image, replacing only /usr/bin/hbbs.
- Rollback tags: zzdesk/zzdesk-server:rollback-hbbs-20261228-201719 and zzdesk/zzdesk-server:rollback-hbbr-20261228-201719. Root-only backup /opt/zzdesk/backup-zzlink-20261228-201719 includes original Compose, identity files and consistent SQLite online backup (integrity_check OK). No key, certificate, database, ID, port or unrelated service change.
- Initial deployment was automatically rolled back on a configuration comparison; separate isolated startup passed. Second deployment compared environment independent of ordering, command, entrypoint, mounts, port mapping, network membership, original identity bytes and HBBR/Nginx container identity, all PASS. Native listener ports, legacy TCP response, unknown peer handling, unauthorized UDP silence and strict TLS /ws/id, /ws/relay, /ws/rtc HTTP 101 all PASS. HBBR and Nginx kept their existing images/containers.
- Roll back HBBS: Restore the backed-up Compose, then docker compose -f /opt/zzdesk/compose.yml up -d --no-deps hbbs; verify the restored exact image ID, TLS/WSS and existing client registration. Do not restore database or keys as part of a normal image rollback. Keep all timestamped tags; no prune.
- Localization: 101 added keys, all 54 non-English language tables have matching keys, Simplified/Traditional Chinese complete; Japanese/Korean/German/French/Spanish main entries translated, untranslated values intentionally fall back to English. AI diagnostics follows current app locale; report machine fields remain canonical. Windows native + Flutter rebuild PASS. Updated independent installer and Android APK building; no installation/push/release. Actual WAN app session migration requires two upgraded endpoints, not implied by server health alone.

20:34 internationalization rebuild complete. Windows independent installer 26,174,976 bytes SHA256 31D90EB3B1F4C87D54FB2E1930A9A8E81817C5885405EBC88BF8EA559B190058, embedded exact 172 Release files verified, previous installer retained. Android ARM64 APK 28,850,869 bytes SHA256 D70C2FCCCC83DB15135C4A1660ABDD5B1FB772291E6A1EB635EDAB2BFF8A7AF3, Gradle release successful, ZIP integrity and exact new Rust library 37,877,784 bytes verified, signature v1/v2 existing release signer matches, original JNI restored SHA256 F580AEDB4D1D11F656A21AE67671165C34F400AD095294A89EDA6DC2E11D66A8. Targeted Flutter internationalization regression 48/48 passed. 101 public WSS from home /ws/id, /ws/relay, /ws/rtc status101 TLS verify=0; HBBS restart count zero. No install or Git push.
## 21:01 WAN feedback and bounded pre-admission retries

- Company PC clean reinstall after reboot, 20:55:34: installed native SHA256 F4D7D1A4481C0CC6601A35CCB0E56AE18AD4B514D568FF66BDBF000CC69B0E81, service running, migration and listener preferences Y. Home PC installed native A524B8ECF2615D67EE3CD8ACA3F683D210455B282E4A8596F64703C9A0495116 supports migration. No forced service stop after verification.
- 20:55–21:01 client logs: ten observed initial attempts, two verified direct RTC winners at 880ms and 848ms, eight native/relay-first outcomes; the two winners were ordinary initial direct paths, not a confirmed in-session handover. Multiple failed initial ICE attempts exchanged signed SDP and candidates but never achieved verified_direct. No evidence of a confirmed in-session route cutover; user reported more retries than before. This is a small observational sample, not same-conditions A/B proof of regression.
- Added a bounded pre-admission candidate budget (three independent attempts, delays 0/2/5 seconds) on an already authorized logical owner; no retries after potentially partial owner admission/attach, no retry after owner close or explicit policy change. The connection's initial direct/relay race, trust boundary, key proof, original relay and coordinated fallback remain unchanged. Added explicit non-secret capability/bridge/owner/candidate and route-confirmation diagnostics. Do not describe candidate attachment as successful migration before both sides confirm route.
- New deterministic retry tests: third attempt wins after two failures, total budget exhausted, owner revocation discards candidate. Full Rust suite under established isolated QA invocation 423/0/7 ignored; first normal invocation 422 pass, 1 unrelated restricted-token cleanup failure in protected directory test (ACL assertion unchanged, existing opt-in isolated cleanup exception); 3 existing real signed local TLS/RTC fixtures passed. No production deploy, service installation or Git push for this refinement. Windows QA native release building. Actual WAN no-relogin handover still requires two updated endpoints and logs proving confirmed route; keep previous package and feature opt-out available.
21:18:39 Windows QA independent installer complete: 26,172,928 bytes, SHA256 F91C472D7B80CD89C6E32D014AC165F74FD94F52677D8FFB1B472E0F6A9617C3; all 172 embedded files byte-equivalent to final Flutter Release. Native DLL SHA256 44FE4B4EB15DF382E4A5A01CDC6033F4B6AC71341A6EEF0913FDFD507689C006, native loader and exports PASS, Flutter release PASS. Previous installer retained under target/tmp/zzlink-handover-refinement-20261228-2106/previous-zzdesk-1.0.1-install.exe. This candidate is not installed on live endpoints; the next actual test should use both new endpoints with same IDs and configuration, compare the stable initial-route switch separately from migration opt-in, and require explicit route confirmation in the logs. No server update needed for these backward-compatible client-only changes.## 2026-12-28 22:13 CST — owner initialization during transient signaling recovery

- Physical WAN sample on identical Windows QA DLLs: 21:30 and 21:34 initial direct RTC (4.372s, 3.606s, 0.911s); 21:31 relay first then same-session verified direct cutover 3.35s after first frame. 21:36 and 21:39 relay first, bridge negotiated and owner hello sent, but no owner welcome or background candidates. Observed 4/6 eventually direct; not controlled A/B.
- Confirmed code defect: initial encrypted bridge negotiation correctly requires a positively negotiated listener capability, but the application owner hello repeated the volatile listener-ready check. A momentary signaling outage could therefore drop the only hello. Decouple that second check from listener readiness while checking current explicit host policy and all existing authorization, remote-session, encryption and prohibited-route conditions. Candidate admission still requires fresh signed RTC, proof, owner lease and coordinated attachment; first-route selection, server protocol, fallback and installer logic are unchanged. Throttled reason logs distinguish policy denial from transient readiness.
- The actual cause of the two live owner-welcome misses has not been proven: protected host service log unavailable, 101 signaling container running with zero restarts and no matching recent logs. Do not label the WAN issue fully fixed until an updated double endpoint test.
- Complete client Rust regression on Windows with flutter/hwcodec/vram: 423 pass, 0 fail, 7 ignored. Three selected isolated real signed RTC / strict TLS fixtures passed, including actual existing logical relay to RTC owner admission. Explicit opt-out, unauthenticated, missing bridge, plaintext, prohibited and non-ordinary paths rejected. No installed client updated or server change.
- 22:25 Windows native Release and Flutter Release completed, required native loader exports pass, stock privacy/printer payload verified, 172 entries in the original standalone packer blob individually match the Runner Release SHA-256 and the blob is present in the actual PE. Installer size 26,156,544 bytes SHA256 940E3911659E9B2A35A19DF13B40E18A8CC74683A25DEEA739BB750CD076A4AD; Release native DLL SHA256 8F6A3BA1465D698604B5DC063443D9A6F8A869110327513D298E3AA474C98972. Root installer and company Desktop\claude installer both verified identical; previous package preserved. Neither installed client nor server changed, no Git push. Real WAN validation pending approval to install updated package on both PCs.
