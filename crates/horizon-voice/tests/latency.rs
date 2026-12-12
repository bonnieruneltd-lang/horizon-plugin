mod common;

use common::*;
use horizon_voice::{Packet, VoiceServer};
use std::time::{Duration, Instant};

#[test]
fn twenty_concurrent_speakers_route_under_fifty_ms() {
    let mut settings = settings();
    settings.max_speakers = 64;
    settings.proximity_radius = 64.0;
    let mut server = VoiceServer::new(settings);
    let mut speakers = Vec::new();
    for index in 0..20u16 {
        let address = addr(100 + index);
        let session = join(&mut server, address, u64::from(index), index as f32, 0);
        speakers.push((address, session));
    }
    assert_eq!(server.client_count(), 20);

    let mut latencies = Vec::new();
    let mut routed = 0usize;
    for frame in 0..100u32 {
        for (address, session) in &speakers {
            let packet = Packet::Voice {
                session: *session,
                sequence: frame,
                timestamp_ms: frame * 20,
                group: 0,
                payload: vec![0x5A; 160],
            };
            let start = Instant::now();
            let outputs = server.handle(
                &packet.encode(server.settings().protocol_version),
                *address,
                u64::from(frame),
            );
            latencies.push(start.elapsed());
            routed += outputs.len();
        }
    }
    assert_eq!(routed, 100 * 20 * 19, "each frame reaches 19 peers");
    latencies.sort();
    let p99 = latencies[latencies.len() * 99 / 100];
    let max = *latencies.last().unwrap();
    eprintln!("voice routing p99={p99:?} max={max:?}");
    assert!(
        max < Duration::from_millis(50),
        "routing latency {max:?} exceeded 50 ms"
    );
    assert_eq!(server.metrics().routed_frames, routed as u64);
}

#[test]
fn group_chat_reaches_far_members_without_proximity() {
    let mut settings = settings();
    settings.proximity_radius = 1.0;
    let mut server = VoiceServer::new(settings);
    let a = addr(1);
    let b = addr(2);
    let c = addr(3);
    let sa = join(&mut server, a, 1, 0.0, 7);
    join(&mut server, b, 2, 1_000.0, 7);
    join(&mut server, c, 3, 1_000.0, 8);

    let packet = Packet::Voice {
        session: sa,
        sequence: 0,
        timestamp_ms: 0,
        group: 0,
        payload: vec![1, 2, 3],
    };
    let outputs = server.handle(&packet.encode(server.settings().protocol_version), a, 0);
    assert_eq!(outputs.len(), 1);
    assert_eq!(outputs[0].to, b);
}
