//! ZZLink phase 1: opt-in coordination of existing authenticated transport legs.
//! No protocol, identity, network policy, or session data-path changes.
pub(crate) mod session_diagnostics;
use hbb_common::{
    log,
    tokio::{
        self,
        time::{Duration, Instant},
    },
    ResultType,
};
use std::future::Future;

#[cfg(feature="zzlink-quic-experimental")]
pub(crate) use quic_candidate::appflow_v4::session::{OwnerFlow,OwnerContext,wire_from_message as appflow_wire_from_message};
const MIXED_DEADLINE: Duration = Duration::from_secs(12);
const MAX_GRACE: Duration = Duration::from_secs(10);

mod suite_policy;
pub(crate) mod preferences;
pub(crate) use preferences::suite_enabled;

pub(crate) fn enabled() -> bool {
    preferences::controller_feature_enabled(preferences::Feature::Scheduler)
}

mod native_udp;
pub(crate) use native_udp::run as native_udp_probe;
pub(crate) fn udp_enabled() -> bool {
    // Isolated ignored integration fixture only; production always uses local settings.
    #[cfg(test)]
    if std::env::var("ZZDESK_QA_NATIVE_UDP").as_deref() == Ok("1") {
        return true;
    }
    enabled() && (crate::get_udp_punch_enabled() || crate::get_ipv6_punch_enabled())
}

/// Race exactly the same native and signed RTC attempts as the legacy entry
/// point. A native direct route wins immediately; a usable relay is held for
/// at most the configured grace, including time spent awaiting an invitation.
/// A verified RTC failure releases the relay immediately. The total RTC
/// deadline never resets. No additional peer sessions or speculative dials.
pub(crate) async fn race_mixed<T>(
    native: impl Future<Output = ResultType<T>>,
    rtc: impl Future<Output = ResultType<T>>,
    ready: tokio::sync::watch::Receiver<bool>,
    grace_ms: u64,
    is_direct: impl Fn(&T) -> bool,
) -> ResultType<T> {
    let start = Instant::now();
    let deadline = start + MIXED_DEADLINE;
    let grace = Duration::from_millis(grace_ms).min(MAX_GRACE);
    tokio::pin!(native);
    let rtc = tokio::time::timeout_at(deadline, rtc);
    tokio::pin!(rtc);
    let result = tokio::select! {
        // A ready direct native connection should never be held.
        result = &mut native => {
            match result {
                Ok(v) if is_direct(&v) => {
                    log::debug!("ZZLink: native direct selected after {}ms", start.elapsed().as_millis());
                    Ok(v)
                }
                Ok(v) => {
                    let invited = *ready.borrow();
                    let until = deadline.min(Instant::now() + grace);
                    match tokio::time::timeout_at(until, &mut rtc).await {
                        Ok(Ok(Ok(w))) if is_direct(&w) => {
                            log::info!("ZZLink: signed RTC selected after {}ms; invitation ready at relay={}", start.elapsed().as_millis(), invited);
                            Ok(w)
                        }
                        _ => {
                            log::info!("ZZLink: native fallback selected after {}ms; invitation ready at relay={}", start.elapsed().as_millis(), invited);
                            Ok(v)
                        }
                    }
                }
                Err(e) => match rtc.await {
                    Ok(Ok(w)) if is_direct(&w) => Ok(w),
                    _ => Err(e),
                },
            }
        }
        result = &mut rtc => match result {
            Ok(Ok(w)) if is_direct(&w) => {
                log::info!("ZZLink: signed RTC selected after {}ms", start.elapsed().as_millis());
                Ok(w)
            }
            _ => native.await,
        },
    };
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use hbb_common::anyhow::anyhow;
    use std::future::pending;
    use tokio::time::sleep;

    #[derive(Debug, PartialEq)]
    enum Path {
        Relay,
        Tcp,
        Rtc,
    }
    fn direct(p: &Path) -> bool {
        *p != Path::Relay
    }

    #[tokio::test(start_paused = true)]
    async fn late_invitation_can_win_within_existing_grace() {
        let (tx, rx) = tokio::sync::watch::channel(false);
        let start = Instant::now();
        let p = race_mixed(
            async {
                sleep(Duration::from_millis(50)).await;
                Ok(Path::Relay)
            },
            async move {
                sleep(Duration::from_millis(100)).await;
                tx.send_replace(true);
                sleep(Duration::from_millis(50)).await;
                Ok(Path::Rtc)
            },
            rx,
            250,
            direct,
        )
        .await
        .unwrap();
        assert_eq!(p, Path::Rtc);
        assert_eq!(start.elapsed(), Duration::from_millis(150));
    }

    #[tokio::test(start_paused = true)]
    async fn native_direct_has_no_extra_wait() {
        let (_tx, rx) = tokio::sync::watch::channel(false);
        let start = Instant::now();
        let p = race_mixed(async { Ok(Path::Tcp) }, pending(), rx, 2500, direct)
            .await
            .unwrap();
        assert_eq!(p, Path::Tcp);
        assert_eq!(start.elapsed(), Duration::ZERO);
    }

    #[tokio::test(start_paused = true)]
    async fn relay_is_released_on_failure_or_configured_deadline() {
        let (_tx, rx) = tokio::sync::watch::channel(false);
        let start = Instant::now();
        let p = race_mixed(
            async { Ok(Path::Relay) },
            async {
                sleep(Duration::from_millis(100)).await;
                Err(anyhow!("RTC unsupported"))
            },
            rx.clone(),
            2500,
            direct,
        )
        .await
        .unwrap();
        assert_eq!(p, Path::Relay);
        assert_eq!(start.elapsed(), Duration::from_millis(100));
        let start = Instant::now();
        let p = race_mixed(async { Ok(Path::Relay) }, pending(), rx, 250, direct)
            .await
            .unwrap();
        assert_eq!(p, Path::Relay);
        assert_eq!(start.elapsed(), Duration::from_millis(250));
    }

    #[tokio::test(start_paused = true)]
    async fn absolute_deadline_cannot_be_extended_by_late_relay() {
        let (_tx, rx) = tokio::sync::watch::channel(false);
        let start = Instant::now();
        let p = race_mixed(
            async {
                sleep(Duration::from_secs(11)).await;
                Ok(Path::Relay)
            },
            pending(),
            rx,
            30_000,
            direct,
        )
        .await
        .unwrap();
        assert_eq!(p, Path::Relay);
        assert_eq!(start.elapsed(), MIXED_DEADLINE);
    }

    #[tokio::test(start_paused = true)]
    async fn unauthenticated_or_relay_candidate_does_not_count_as_rtc_direct() {
        let (_tx, rx) = tokio::sync::watch::channel(false);
        let p = race_mixed(
            async { Ok(Path::Tcp) },
            async { Ok(Path::Relay) },
            rx,
            2500,
            direct,
        )
        .await
        .unwrap();
        assert_eq!(p, Path::Tcp);
    }

    #[tokio::test(start_paused = true)]
    async fn native_error_does_not_cancel_valid_rtc() {
        let (_tx, rx) = tokio::sync::watch::channel(false);
        let p = race_mixed(
            async { Err(anyhow!("native unavailable")) },
            async {
                sleep(Duration::from_millis(100)).await;
                Ok(Path::Rtc)
            },
            rx,
            2500,
            direct,
        )
        .await
        .unwrap();
        assert_eq!(p, Path::Rtc);
    }

    #[tokio::test(start_paused = true)]
    async fn paired_schedule_comparison_preserves_fast_and_unavailable_paths() {
        // Same synthetic timings through both implementations. These are
        // scheduling fixtures, not measurements of real Internet NATs.
        async fn attempt(new: bool, case: u64) -> (Path, Duration) {
            let (tx, rx) = tokio::sync::watch::channel(false);
            let start = Instant::now();
            let native = async move {
                sleep(Duration::from_millis(50)).await;
                Ok(if case < 25 { Path::Tcp } else { Path::Relay })
            };
            let rtc = async move {
                sleep(Duration::from_millis(100)).await;
                if case >= 75 {
                    return Err(anyhow!("no signed invitation"));
                }
                tx.send_replace(true);
                sleep(Duration::from_millis(25 + case)).await;
                Ok(Path::Rtc)
            };
            let result = if new {
                race_mixed(native, rtc, rx, 250, direct).await
            } else {
                crate::client::race_authenticated_rtc(native, rtc, rx, false, 250, direct).await
            }
            .unwrap();
            (result, start.elapsed())
        }
        let mut improved = 0;
        for case in 0..100 {
            let (original, before) = attempt(false, case).await;
            let (new, after) = attempt(true, case).await;
            if case < 25 {
                assert_eq!((new, after), (original, before));
            } else if case < 75 {
                assert_eq!(original, Path::Relay);
                assert_eq!(new, Path::Rtc);
                assert!(after <= before + Duration::from_millis(250));
                improved += 1;
            } else {
                assert_eq!(new, original);
                assert!(after <= before + Duration::from_millis(250));
            }
        }
        assert_eq!(improved, 50);
    }

    #[tokio::test]
    async fn selected_real_loopback_stream_delivers_data() {
        use tokio::{
            io::{AsyncReadExt, AsyncWriteExt},
            net::{TcpListener, TcpStream},
        };
        let relay = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let candidate = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let relay_addr = relay.local_addr().unwrap();
        let candidate_addr = candidate.local_addr().unwrap();
        let (tx, rx) = tokio::sync::watch::channel(false);
        let receiver = async {
            let (mut socket, _) = candidate.accept().await.unwrap();
            socket.write_all(b"actual-stream").await.unwrap();
        };
        let choose = async {
            let (mut socket, direct) = race_mixed(
                async { Ok((TcpStream::connect(relay_addr).await?, false)) },
                async move {
                    sleep(Duration::from_millis(20)).await;
                    tx.send_replace(true);
                    Ok((TcpStream::connect(candidate_addr).await?, true))
                },
                rx,
                500,
                |v| v.1,
            )
            .await
            .unwrap();
            assert!(direct);
            let mut data = [0u8; 13];
            socket.read_exact(&mut data).await.unwrap();
            assert_eq!(&data, b"actual-stream");
        };
        tokio::time::timeout(Duration::from_secs(3), async {
            tokio::join!(receiver, choose);
        })
        .await
        .unwrap();
    }
}

// Phase 2 isolated lab; do not expose it as an available transport yet.
#[cfg(test)]
mod probe;

#[cfg(test)]
mod migration_lab;

#[cfg(test)]
mod migration_protocol_lab;

#[allow(dead_code)]
pub(crate) mod virtual_stream;

#[cfg(test)]
pub(crate) use virtual_stream::start_real_rtc_fixture;

#[cfg(any(test,feature="zzlink-quic-experimental"))]
mod candidate_discovery_lab;

// Staged private candidate admission; not connected to the public listener yet.
#[allow(dead_code)]
mod attachment_registry;

pub(crate) mod bootstrap;

pub(crate) mod owner_control;

// Compile-gated independent transport; no default public dial path.
#[cfg(feature = "zzlink-quic-experimental")]
#[allow(dead_code)]
pub(crate) mod quic_candidate;

#[cfg(feature = "zzlink-quic-experimental")]
mod quic_network;
#[cfg(feature="zzlink-quic-experimental")]
mod quic_appflow_health;

#[cfg(feature="zzlink-quic-experimental")]
mod quic_quality;
