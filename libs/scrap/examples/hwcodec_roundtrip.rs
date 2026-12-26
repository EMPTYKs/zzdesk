#[cfg(all(windows, feature = "hwcodec"))]
fn main() {
    use hwcodec::{
        common::{DataFormat, Quality::Quality_Default, RateControl::RC_CBR},
        ffmpeg::{AVHWDeviceType::AV_HWDEVICE_TYPE_NONE, AVPixelFormat::AV_PIX_FMT_NV12},
        ffmpeg_ram::{
            decode::{DecodeContext, Decoder},
            encode::{EncodeContext, Encoder},
        },
    };
    use scrap::hwcodec::{check_available_hwcodec, HwCodecConfig};

    // Do not write ZZDesk's settings/cache and never capture the user's desktop.
    // This is the same probe used by the native app, followed by an in-memory video stream.
    let raw = check_available_hwcodec();
    println!("Native codec inventory: {}", raw);
    let config: HwCodecConfig = hbb_common::serde_json::from_str(&raw).expect("probe JSON");
    let (w, h) = (1280usize, 720usize);
    let mut passed = 0;
    for (format, name) in [(DataFormat::H264, "H264"), (DataFormat::H265, "H265")].iter() {
        let Some(e) = config.ram_encode.iter().find(|c| &c.format == format) else {
            eprintln!("{}: no usable hardware RAM encoder; not a pass", name);
            continue;
        };
        let Some(d) = config
            .ram_decode
            .iter()
            .find(|c| &c.format == format && c.hwdevice != AV_HWDEVICE_TYPE_NONE)
        else {
            eprintln!("{}: no hardware RAM decoder; not a pass", name);
            continue;
        };
        let mut encoder = Encoder::new(EncodeContext {
            name: e.name.clone(),
            mc_name: e.mc_name.clone(),
            width: w as i32,
            height: h as i32,
            pixfmt: AV_PIX_FMT_NV12,
            align: 64,
            fps: 30,
            gop: 15,
            rc: RC_CBR,
            quality: Quality_Default,
            kbs: 4000,
            q: -1,
            thread_count: 4,
        })
        .expect("hardware encoder opens");
        let mut decoder = Decoder::new(DecodeContext {
            name: d.name.clone(),
            device_type: d.hwdevice,
            thread_count: 4,
        })
        .expect("hardware decoder opens");
        let mut frame = vec![128u8; encoder.length as usize + 64];
        let stride = encoder.linesize[0] as usize;
        for y in 0..h {
            for x in 0..w {
                frame[y * stride + x] = if x < w / 2 { 40 } else { 210 };
            }
        }
        let mut verified = 0;
        let mut packets = 0;
        let mut bytes = 0;
        for i in 0..45 {
            let encoded = encoder
                .encode(&frame[..encoder.length as usize], i * 33)
                .expect("encode");
            for packet in encoded.iter() {
                packets += 1;
                bytes += packet.data.len();
                for decoded in decoder.decode(&packet.data).expect("decode").iter() {
                    assert_eq!((decoded.width, decoded.height), (w as i32, h as i32));
                    let stride = decoded.linesize[0] as usize;
                    let luma = &decoded.data[0];
                    let left = luma[h / 2 * stride + w / 4];
                    let right = luma[h / 2 * stride + w * 3 / 4];
                    assert!(
                        right.saturating_sub(left) > 120,
                        "decoded image lost expected contrast"
                    );
                    verified += 1;
                }
            }
        }
        assert!(verified >= 30, "not enough decoded frames");
        println!(
            "{} PASS: {} -> {} {:?}, packets={}, bytes={}, verified={} frames, {}x{}",
            name, e.name, d.name, d.hwdevice, packets, bytes, verified, w, h
        );
        passed += 1;
    }
    assert_eq!(
        passed, 2,
        "Both codecs must pass; unavailable hardware is not reported as success"
    );
}

#[cfg(not(all(windows, feature = "hwcodec")))]
fn main() {
    eprintln!("Requires Windows and --features hwcodec");
    std::process::exit(2);
}
