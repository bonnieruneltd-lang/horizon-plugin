use horizon_voice::{OpusCodec, OpusError};

#[test]
fn opus_round_trips_a_20ms_voip_frame() {
    if !OpusCodec::available() {
        eprintln!("libopus unavailable; skipping codec round trip");
        return;
    }
    let mut codec = OpusCodec::new(48_000, 20).expect("codec");
    assert_eq!(codec.frame_size(), 960);
    let pcm: Vec<i16> = (0..960)
        .map(|index| {
            let angle = 2.0 * std::f32::consts::PI * 440.0 * index as f32 / 48_000.0;
            (angle.sin() * 8_000.0) as i16
        })
        .collect();
    let packet = codec.encode(&pcm).expect("encode");
    assert!(!packet.is_empty());
    assert!(packet.len() < 4_000);
    let decoded = codec.decode(&packet).expect("decode");
    assert_eq!(decoded.len(), 960);
    assert!(decoded.iter().any(|sample| *sample != 0));
}

#[test]
fn opus_rejects_wrong_frame_sizes() {
    if !OpusCodec::available() {
        return;
    }
    let mut codec = OpusCodec::new(48_000, 20).unwrap();
    assert!(matches!(
        codec.encode(&[0i16; 480]),
        Err(OpusError::InvalidFrame {
            expected: 960,
            got: 480
        })
    ));
}
