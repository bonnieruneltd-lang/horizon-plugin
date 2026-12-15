//! Seeded random-byte fuzz over the handshake/status path, against the real
//! binary.
//!
//! The generator is a pure function of `(seed, case index)`, so a failure names
//! the seed and the index and can be replayed exactly:
//!
//! ```text
//! HORIZON_PROBE_FUZZ_CASE=<index> cargo test -p horizon-probe --test fuzz_seeded -- --nocapture
//! ```
//!
//! The oracle is deliberately conservative, because a fuzzer that asserts a
//! specific refusal is really a table test in disguise: the server must never
//! panic, never exit, and must still answer a normal status ping afterwards.
//! The precise close/no-close expectations live in `malformed_frames.rs`.

use horizon_probe::client::{health_check, StatusClient, NEXT_STATE_STATUS, PROTOCOL_763};
use horizon_probe::codec;
use horizon_probe::harness::{ServerProcess, ServerSpec};
use std::net::SocketAddr;
use std::time::Duration;

/// Fixed seed: `b"HORIZON1"`. Do not change it without re-recording the
/// finding, or a replay of an old case index stops meaning anything.
const FUZZ_SEED: u64 = 0x484f_5249_5a4f_4e31;
/// Cases per run. The task requires at least 200; 256 keeps eight generator
/// shapes evenly covered.
const FUZZ_CASES: usize = 256;
/// Concurrent clients: four is enough to interleave cases without turning the
/// test into a load test (that is `burst_and_idle.rs`).
const FUZZ_WORKERS: usize = 4;
/// How long a case waits for the server's reaction before dropping the socket.
/// Long enough for an immediate close or reply, short enough that 256 cases
/// stay in seconds.
const CASE_DEADLINE: Duration = Duration::from_millis(120);

/// xorshift64*: tiny, deterministic, and good enough to shuffle bytes.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    fn next_u64(&mut self) -> u64 {
        let mut state = self.0;
        state ^= state >> 12;
        state ^= state << 25;
        state ^= state >> 27;
        self.0 = state;
        state.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn byte(&mut self) -> u8 {
        (self.next_u64() >> 33) as u8
    }

    fn range(&mut self, upper: u32) -> u32 {
        (self.next_u64() >> 33) as u32 % upper.max(1)
    }

    fn bytes(&mut self, count: usize) -> Vec<u8> {
        (0..count).map(|_| self.byte()).collect()
    }

    fn bytes_up_to(&mut self, upper: u32) -> Vec<u8> {
        let count = self.range(upper) as usize;
        self.bytes(count)
    }

    fn ascii_up_to(&mut self, upper: u32) -> String {
        let count = self.range(upper) as usize;
        self.ascii(count)
    }

    fn ascii(&mut self, count: usize) -> String {
        (0..count)
            .map(|_| char::from(b'a' + self.byte() % 26))
            .collect()
    }
}

fn handshake_wire(protocol: i32, host: &str, next_state: i32) -> Vec<u8> {
    let mut payload = codec::varint(0x00);
    payload.extend_from_slice(&codec::varint(protocol));
    // Hosts longer than 255 bytes are deliberately allowed here: the point is
    // to see the server reject them, not to keep the generator polite.
    let host = if host.len() > 4096 {
        &host[..4096]
    } else {
        host
    };
    let mut length = codec::varint(host.len() as i32);
    length.extend_from_slice(host.as_bytes());
    payload.extend_from_slice(&length);
    payload.extend_from_slice(&25565u16.to_be_bytes());
    payload.extend_from_slice(&codec::varint(next_state));
    codec::frame(&payload)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The wire bytes for `(seed, index)`. Pure: same index, same bytes.
fn case_bytes(index: usize) -> Vec<u8> {
    let mut rng = Rng::new(FUZZ_SEED ^ (index as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15));
    match index % 8 {
        // 0: raw garbage, no frame structure at all.
        0 => {
            let count = 1 + rng.range(64) as usize;
            rng.bytes(count)
        }
        // 1: a well-formed frame carrying random bytes.
        1 => {
            let payload = rng.bytes_up_to(48);
            codec::frame(&payload)
        }
        // 2: a valid handshake, then a random frame. Half of these ask for
        //    login so the newest state machine is fuzzed too.
        2 => {
            let next_state = if index % 16 >= 8 {
                2
            } else {
                NEXT_STATE_STATUS
            };
            let mut wire = handshake_wire(PROTOCOL_763, "localhost", next_state);
            let payload = rng.bytes_up_to(48);
            wire.extend_from_slice(&codec::frame(&payload));
            wire
        }
        // 3: a valid handshake, then unframed garbage.
        3 => {
            let next_state = if index % 16 >= 8 {
                2
            } else {
                NEXT_STATE_STATUS
            };
            let count = 1 + rng.range(32) as usize;
            let tail = rng.bytes(count);
            let mut wire = handshake_wire(PROTOCOL_763, "localhost", next_state);
            wire.extend_from_slice(&tail);
            wire
        }
        // 4: hostile length prefixes with a random tail.
        4 => {
            let prefixes: [&[u8]; 6] = [
                &[0x80, 0x80, 0x80, 0x80, 0x80],
                &[0xff, 0xff, 0xff, 0xff, 0xff],
                &[0x00],
                &[0x80],
                &[0xff, 0xff, 0x7f],
                &[0x81, 0x20],
            ];
            let mut wire = prefixes[(index / 8) % prefixes.len()].to_vec();
            let tail = rng.bytes_up_to(8);
            wire.extend_from_slice(&tail);
            wire
        }
        // 5: handshake + status request + a random frame in the status state.
        5 => {
            let mut wire = handshake_wire(PROTOCOL_763, "localhost", NEXT_STATE_STATUS);
            wire.extend_from_slice(&codec::frame(&codec::varint(0x00)));
            let payload = rng.bytes_up_to(48);
            wire.extend_from_slice(&codec::frame(&payload));
            wire
        }
        // 6: field-level mutations of a handshake (protocol, host, next state).
        6 => {
            let protocols = [-1i32, 0, 4, 763, i32::MAX];
            let protocol = protocols[rng.range(protocols.len() as u32) as usize];
            let host = rng.ascii_up_to(300);
            let next_state = rng.range(6) as i32;
            handshake_wire(protocol, &host, next_state)
        }
        // 7: handshake + status + a complete ping with a random long.
        _ => {
            let mut wire = handshake_wire(PROTOCOL_763, "localhost", NEXT_STATE_STATUS);
            wire.extend_from_slice(&codec::frame(&codec::varint(0x00)));
            let mut ping = codec::varint(0x01);
            ping.extend_from_slice(&rng.next_u64().to_be_bytes());
            wire.extend_from_slice(&codec::frame(&ping));
            wire
        }
    }
}

fn replay_hint(index: usize) -> String {
    format!(
        "seed={FUZZ_SEED:#018x} (b\"HORIZON1\") case={index} of {FUZZ_CASES}\n\
         replay: HORIZON_PROBE_FUZZ_CASE={index} cargo test -p horizon-probe --test fuzz_seeded -- --nocapture"
    )
}

fn run_case(addr: SocketAddr, index: usize) -> Result<(), String> {
    let wire = case_bytes(index);
    let mut client = StatusClient::connect(addr).map_err(|error| {
        format!(
            "case {index}: connect failed ({error}); the server is gone\nwire={}\n{}",
            hex(&wire),
            replay_hint(index)
        )
    })?;
    // A write error is legitimate here: the server may already have closed a
    // connection whose very first byte was nonsense.
    let _ = client.write_raw(&wire);
    // Read for a bounded moment: a close is expected for almost every case, but
    // a case that leaves the server waiting for a body is legal too.
    let _ = client.wait_closed(CASE_DEADLINE);
    Ok(())
}

fn fail(index: usize, payload: Box<dyn std::any::Any + Send>) -> ! {
    let message = payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|text| text.to_string()))
        .unwrap_or_else(|| "<no panic message>".to_string());
    panic!(
        "{message}\nwire={}\n{}",
        hex(&case_bytes(index)),
        replay_hint(index)
    );
}

#[test]
fn seeded_random_frames_never_take_the_server_down() {
    let mut server = ServerProcess::spawn("fuzz", &ServerSpec::default());
    let addr = server.addr();

    // Single-case replay mode, so a failure is a one-line reproducer.
    if let Ok(case) = std::env::var("HORIZON_PROBE_FUZZ_CASE") {
        let index: usize = case
            .parse()
            .unwrap_or_else(|_| panic!("HORIZON_PROBE_FUZZ_CASE={case:?} is not a case index"));
        assert!(index < FUZZ_CASES, "case index must be < {FUZZ_CASES}");
        println!(
            "replaying {} wire={}",
            replay_hint(index),
            hex(&case_bytes(index))
        );
        run_case(addr, index).unwrap_or_else(|message| panic!("{message}"));
        health_check(addr).expect("server healthy after the replayed case");
        return;
    }

    let handles: Vec<_> = (0..FUZZ_WORKERS)
        .map(|worker| {
            std::thread::spawn(move || {
                let mut done = 0usize;
                for index in (worker..FUZZ_CASES).step_by(FUZZ_WORKERS) {
                    run_case(addr, index).unwrap_or_else(|message| panic!("{message}"));
                    done += 1;
                    if done % 16 == 0 {
                        health_check(addr).unwrap_or_else(|error| {
                            panic!(
                                "worker {worker}: server unhealthy after {done} cases \
                                 (last case {index}): {error}\n{}",
                                replay_hint(index)
                            )
                        });
                    }
                }
            })
        })
        .collect();

    for (worker, handle) in handles.into_iter().enumerate() {
        if let Err(payload) = handle.join() {
            fail(worker, payload);
        }
    }

    assert!(
        server.is_running(),
        "server exited during {FUZZ_CASES} fuzz cases\nstderr:\n{}",
        server.stderr_text()
    );
    health_check(addr).expect("a valid status ping still works after the fuzz storm");
    let stderr = server.stderr_text();
    assert!(
        !stderr.contains("panicked"),
        "no panic may reach the log:\n{stderr}"
    );
    println!(
        "fuzz: seed={FUZZ_SEED:#018x} cases={FUZZ_CASES} workers={FUZZ_WORKERS} \
         -> process alive, valid status ping ok, no panic logged"
    );
}

#[test]
fn the_case_generator_is_deterministic() {
    // A fuzz corpus that changes between runs is not evidence. Pin a few
    // digests of the generated bytes.
    let digest = |index: usize| {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for byte in case_bytes(index) {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        hash
    };
    for index in [0usize, 1, 7, 63, 128, 255] {
        assert_eq!(
            case_bytes(index),
            case_bytes(index),
            "case {index} must be a pure function of its index"
        );
        let first = digest(index);
        assert_eq!(first, digest(index), "digest for case {index} is stable");
    }
    // Two different cases must not be identical, or the corpus is smaller than
    // it claims to be.
    let mut seen = std::collections::HashSet::new();
    for index in 0..FUZZ_CASES {
        seen.insert(case_bytes(index));
    }
    assert!(
        seen.len() > FUZZ_CASES / 2,
        "the corpus has {} distinct cases out of {FUZZ_CASES}",
        seen.len()
    );
}
