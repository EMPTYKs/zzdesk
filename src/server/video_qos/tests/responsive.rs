use super::*;

const DISPLAY: &str = "responsive-test";

fn configured(enabled: bool) -> VideoQoS {
    let mut qos = stable_qos();
    qos.responsive_qos = enabled;
    qos.responsive_policy_override = Some(true);
    qos.new_display(DISPLAY.to_owned());
    qos.set_support_changing_quality(DISPLAY, true);
    qos.store_bitrate(4000);
    qos.adjust_ratio_instant = qos.now();
    qos
}

fn reply(qos: &mut VideoQoS, ms: u32) {
    qos.advance_ms(1000);
    qos.user_network_delay(1, ms);
}

#[test]
fn confirmed_growing_severe_delay_can_cut_one_second_earlier() {
    let mut old = configured(false);
    let mut responsive = configured(true);
    let initial = old.ratio();
    reply(&mut old, 710);
    reply(&mut responsive, 710);
    assert_eq!(old.ratio(), initial);
    assert_eq!(responsive.ratio(), initial);
    reply(&mut old, 910);
    reply(&mut responsive, 910);
    assert_eq!(old.ratio(), initial, "old three-second cooldown stays intact");
    assert!(responsive.ratio() < initial);
    assert!(responsive.users[&1].delay.responsive_cut_used);
    assert_eq!(responsive.since(responsive.adjust_ratio_instant), Duration::ZERO);
    assert_eq!(old.fps(), responsive.fps(), "cut does not rewrite FPS");
    reply(&mut old, 910);
    assert!(old.ratio() < initial, "legacy cut is still available");
}

#[test]
fn plateau_and_isolated_jitter_keep_original_timing() {
    for samples in [[710, 710], [910, 710], [910, 10], [10, 910], [310, 710]] {
        let mut old = configured(false);
        let mut responsive = configured(true);
        for delay in samples {
            reply(&mut old, delay);
            reply(&mut responsive, delay);
            assert_eq!(old.ratio(), responsive.ratio(), "{samples:?}");
            assert_eq!(old.fps(), responsive.fps());
        }
        assert!(!responsive.users[&1].delay.responsive_cut_used);
    }
}

#[test]
fn two_viewers_do_not_confirm_each_others_spikes() {
    let mut qos = configured(true);
    let initial = qos.ratio();
    qos.users.insert(2, UserData::default());
    qos.user_network_delay(2, 10);
    qos.advance_ms(1000);
    qos.user_network_delay(1, 710);
    qos.advance_ms(1000);
    qos.user_network_delay(2, 910);
    assert_eq!(qos.ratio(), initial);
}

#[test]
fn disabled_abr_unsupported_encoder_and_ratio_floor_stay_unchanged() {
    for mode in ["disabled", "unsupported", "floor"] {
        let mut qos = configured(true);
        match mode {
            "disabled" => qos.abr_config = false,
            "unsupported" => qos.set_support_changing_quality(DISPLAY, false),
            "floor" => {
                qos.ratio = qos.min_ratio();
                // Model the encoder having applied the new ratio. The floor is
                // computed from the currently observed bitrate, not the old one.
                qos.store_bitrate(1000);
            }
            _ => unreachable!(),
        }
        let initial = qos.ratio();
        reply(&mut qos, 710);
        reply(&mut qos, 910);
        assert_eq!(qos.ratio(), initial, "{mode}");
        assert!(!qos.users[&1].delay.responsive_cut_used);
    }
}

#[test]
fn responsive_mode_accelerates_only_once_per_episode_and_can_rearm() {
    let mut qos = configured(true);
    reply(&mut qos, 710);
    reply(&mut qos, 910);
    let ratio = qos.ratio();
    assert!(qos.users[&1].delay.responsive_cut_used);
    reply(&mut qos, 1110);
    reply(&mut qos, 1310);
    assert_eq!(qos.ratio(), ratio, "no second accelerated cut");
    qos.user_network_delay(1, 10);
    assert!(!qos.users[&1].delay.responsive_cut_used);
}

#[test]
fn stalled_probe_accelerates_once_and_late_reply_is_not_fresh_evidence() {
    let mut qos = configured(true);
    let initial = qos.ratio();
    qos.advance_ms(1000);
    qos.user_delay_response_elapsed(1, 2001);
    assert_eq!(qos.ratio(), initial);
    qos.advance_ms(1000);
    qos.user_delay_response_elapsed(1, 3001);
    assert!(qos.ratio() < initial);
    let cut = qos.ratio();
    qos.advance_ms(1000);
    qos.user_delay_response_elapsed(1, 4001);
    qos.advance_ms(1000);
    qos.user_delay_response_elapsed(1, 5001);
    assert_eq!(qos.ratio(), cut);
    qos.user_network_delay(1, 5100);
    assert!(qos.users[&1].delay.responsive_previous_excess.is_none());
}

#[test]
fn clean_connection_and_no_abr_simulations_are_unchanged() {
    for scenario in super::sim::scenarios().into_iter().filter(|s| {
        s.name.starts_with("city_relay_") || !s.abr
    }) {
        for seed in 1..=4 {
            let scenario = super::sim::Scenario { seed, ..scenario.clone() };
            let old = super::sim::run(&scenario);
            let new = super::sim::run_with_profile(&scenario, true);
            assert_eq!(old.trace, new.trace, "{} seed {seed}", scenario.name);
        }
    }
}

#[test]
fn paired_weak_network_simulation() {
    // Modelled shared FIFO and encoder, never actual ISP/network loss statistics.
    println!("| simulated scenario | queue p95 mean (old -> new ms) | age p95 mean (old -> new ms) | delivered fps mean (old -> new) |");
    for mut scenario in super::sim::scenarios().into_iter().filter(|s| {
        s.abr && !s.name.starts_with("city_relay_")
    }) {
        let mut old_totals = [0.0; 3];
        let mut new_totals = [0.0; 3];
        let mut samples = 0.0;
        for seed in super::sim::SEEDS {
            scenario.seed = seed;
            let old = super::sim::run(&scenario);
            let new = super::sim::run_with_profile(&scenario, true);
            for (i, (before, after)) in [
                (old.queue_p95_ms as f64, new.queue_p95_ms as f64),
                (old.frame_age_p95_ms as f64, new.frame_age_p95_ms as f64),
                (old.delivered_fps, new.delivered_fps),
            ].into_iter().enumerate() {
                old_totals[i] += before;
                new_totals[i] += after;
            }
            samples += 1.0;
            assert!(new.trace.iter().all(|(_, fps, _, ratio)| *fps <= scenario.limit && *fps >= MIN_FPS && *ratio >= BR_MIN_HIGH_RESOLUTION));
        }
        println!("| {} | {:.1} -> {:.1} | {:.1} -> {:.1} | {:.2} -> {:.2} |", scenario.name, old_totals[0]/samples, new_totals[0]/samples, old_totals[1]/samples, new_totals[1]/samples, old_totals[2]/samples, new_totals[2]/samples);
    }
}


#[test]
fn responsive_file_pacing_is_opt_in_bounded_and_released_after_queue_clears() {
    let mut old = configured(false);
    let mut qos = configured(true);
    assert_eq!(qos.responsive_bulk_payload_pause(128 * 1024), Duration::ZERO);
    reply(&mut old, 810);
    reply(&mut qos, 810);
    assert_eq!(qos.responsive_bulk_payload_pause(128 * 1024), Duration::ZERO);
    reply(&mut old, 910);
    reply(&mut qos, 910);
    assert_eq!(old.responsive_bulk_payload_pause(128 * 1024), Duration::ZERO);
    assert_eq!(qos.responsive_bulk_payload_pause(128 * 1024), Duration::from_millis(500));
    assert_eq!(qos.responsive_bulk_payload_pause(64 * 1024), Duration::from_millis(250));
    assert_eq!(qos.responsive_bulk_payload_pause(usize::MAX), Duration::from_millis(500));
    assert_eq!(qos.responsive_bulk_payload_pause(0), Duration::ZERO);
    qos.abr_config = false;
    assert_eq!(qos.responsive_bulk_payload_pause(128 * 1024), Duration::ZERO);
    qos.abr_config = true;
    reply(&mut qos, 10);
    assert_eq!(qos.responsive_bulk_payload_pause(128 * 1024), Duration::ZERO);
    qos.user_network_delay(1, 900);
    qos.user_network_delay(1, 1000);
    qos.on_connection_close(1);
    assert_eq!(qos.responsive_bulk_payload_pause(128 * 1024), Duration::ZERO);
}

#[test]
fn file_pacing_uses_only_confirmed_viewer_evidence() {
    let mut qos = configured(true);
    qos.users.insert(2, UserData::default());
    qos.user_network_delay(2, 10);
    qos.user_network_delay(1, 810);
    qos.user_network_delay(2, 910);
    assert_eq!(qos.responsive_bulk_payload_pause(128 * 1024), Duration::ZERO);
    qos.user_network_delay(2, 1010);
    assert_eq!(qos.responsive_bulk_payload_pause(128 * 1024), Duration::from_millis(500));
    qos.remove_display(DISPLAY);
    assert_eq!(qos.responsive_bulk_payload_pause(128 * 1024), Duration::ZERO);
}

#[hbb_common::tokio::test]
async fn paced_payload_is_preserved_and_independent_control_can_progress() {
    use hbb_common::tokio::{
        self,
        io::{AsyncReadExt, AsyncWriteExt},
        net::{TcpListener, TcpStream},
    };
    use std::sync::atomic::{AtomicBool, Ordering};

    async fn pair() -> (TcpStream, TcpStream) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (dial, accept) = tokio::join!(
            TcpStream::connect(listener.local_addr().unwrap()),
            listener.accept(),
        );
        (dial.unwrap(), accept.unwrap().0)
    }

    let mut qos = configured(true);
    reply(&mut qos, 810);
    reply(&mut qos, 910);
    let payload = vec![0x6b; 128 * 1024];
    let pause = qos.responsive_bulk_payload_pause(payload.len());
    assert_eq!(pause, Duration::from_millis(500));

    let (mut bulk_tx, mut bulk_rx) = pair().await;
    let (mut control_tx, mut control_rx) = pair().await;
    let done = AtomicBool::new(false);

    // Exercise the real QoS delay with separate loopback connections, matching
    // the production design (only dedicated authorized file channel waits).
    // This is a local isolation fixture, not a physical bottleneck test.
    tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(
            async {
                tokio::time::sleep(pause).await;
                bulk_tx.write_all(&payload).await.unwrap();
                done.store(true, Ordering::Release);
            },
            async {
                let mut data = vec![0; payload.len()];
                bulk_rx.read_exact(&mut data).await.unwrap();
                assert_eq!(data, payload);
            },
            async {
                control_tx.write_all(b"control").await.unwrap();
                let mut input = [0; 7];
                control_rx.read_exact(&mut input).await.unwrap();
                assert_eq!(&input, b"control");
                assert!(!done.load(Ordering::Acquire));
            },
        );
    }).await.unwrap();
}
