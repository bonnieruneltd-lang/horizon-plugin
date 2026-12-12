use horizon_core::config::DEFAULT_RULES_TOML;
use horizon_voice::Packet;
use std::io::{BufRead, BufReader};
use std::net::UdpSocket;
use std::process::{Command, Stdio};
use std::time::Duration;

#[test]
fn standalone_voice_process_completes_the_client_mod_handshake() {
    let dir = tempfile::tempdir().unwrap();
    let config_path = dir.path().join("horizon.toml");
    let enabled = DEFAULT_RULES_TOML.replace(
        "[phase6.voice]\nenabled = false",
        "[phase6.voice]\nenabled = true",
    );
    std::fs::write(&config_path, enabled).unwrap();

    let binary =
        std::env::var("CARGO_BIN_EXE_horizon-voice").expect("cargo sets the voice binary env");
    let mut child = Command::new(binary)
        .arg("--config")
        .arg(&config_path)
        .arg("--bind")
        .arg("127.0.0.1:0")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn voice process");

    let stdout = child.stdout.take().unwrap();
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    reader.read_line(&mut line).expect("read listening line");
    let address = line
        .trim()
        .strip_prefix("LISTENING ")
        .unwrap_or_else(|| panic!("unexpected voice output: {line:?}"))
        .to_string();

    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let hello = Packet::Hello {
        player_id: 1,
        token: 0,
        x: 0.0,
        y: 64.0,
        z: 0.0,
        group: 3,
        capabilities: 1,
    };
    socket
        .send_to(&hello.encode(1), &address)
        .expect("send hello");
    let mut buffer = [0u8; 512];
    let (length, _) = socket.recv_from(&mut buffer).expect("welcome");
    match Packet::decode(&buffer[..length], 1).expect("decode welcome") {
        Packet::Welcome {
            session,
            sample_rate,
            frame_ms,
            bitrate,
        } => {
            assert!(session > 0);
            assert_eq!(sample_rate, 48_000);
            assert_eq!(frame_ms, 20);
            assert_eq!(bitrate, 32_000);
        }
        other => panic!("expected welcome, got {other:?}"),
    }

    let _ = socket.send_to(&Packet::Ping { nonce: 5 }.encode(1), &address);
    let (length, _) = socket.recv_from(&mut buffer).expect("pong");
    assert_eq!(
        Packet::decode(&buffer[..length], 1).unwrap(),
        Packet::Pong { nonce: 5 }
    );

    child.kill().ok();
    child.wait().ok();
}
