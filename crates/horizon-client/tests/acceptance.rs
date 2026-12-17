use horizon_client::{Event, EventHandler, Session};
use horizon_probe::harness::{ServerProcess, ServerSpec};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

fn server_spec() -> ServerSpec {
    ServerSpec {
        compression_threshold: 256,
        keep_alive_secs: 1,
        keep_alive_timeout_secs: 3,
        ..ServerSpec::default()
    }
}

#[derive(Default)]
struct EventLog(Vec<Event>);

impl EventHandler for EventLog {
    fn on_event(&mut self, event: &Event) {
        self.0.push(event.clone());
    }
}

#[test]
fn real_server_status_offline_login_join_keep_alive_and_clean_disconnect() {
    let mut server = ServerProcess::spawn("client-acceptance", &server_spec());
    let status = Session::status_ping(server.addr(), "localhost", Duration::from_secs(3))
        .expect("protocol-763 status request and ping/pong");
    assert_eq!(status.version_name, "1.20.1");
    assert_eq!(status.protocol, 763);
    assert_eq!(status.online, 0);
    assert!(
        status.ping_ms < 3_000,
        "status ping took {} ms",
        status.ping_ms
    );

    let mut client = Session::login(server.addr(), "localhost", "Steve", Duration::from_secs(3))
        .expect("offline-mode login");
    assert_eq!(client.username, "Steve");
    assert_eq!(
        format_uuid(client.uuid),
        "5627dd98-e6be-3c21-b8a8-e92344183641"
    );
    assert_eq!(client.compression_threshold(), Some(256));
    let mut handler = EventLog::default();
    let columns = client
        .join(Duration::from_secs(5), &mut handler)
        .expect("join bootstrap");
    assert!(client.joined);
    assert!(handler.0.iter().any(|event| matches!(event, Event::JoinGame { entity_id, world } if *entity_id != 0 && world == "minecraft:overworld")));
    assert!(handler
        .0
        .iter()
        .any(|event| matches!(event, Event::CenterChunk { x: 0, z: 0 })));
    assert!(handler.0.iter().any(|event| matches!(event, Event::Position(position) if position.teleport_id == 1 && (position.x, position.y, position.z) == (8.5, 100.0, 8.5))));
    assert_eq!(columns.len(), 1, "fixture is exactly one column");
    let column = &columns[0];
    assert_eq!((column.x, column.z), (0, 0));
    assert_eq!((column.min_y, column.height), (-64, 384));
    assert_eq!(column.sections.len(), 24);
    assert_eq!(column.block_entities, 0);
    assert_eq!(column.sections[0].non_air, 4096);
    assert_eq!(column.sections[0].block_bits, 0);
    assert_eq!(column.sections[0].block_palette, [1]);
    assert_eq!(column.sections[1].block_bits, 4);
    assert_eq!(column.sections[1].block_palette, [125, 1, 22_450]);
    assert_eq!(column.sections[2].block_bits, 4);
    assert_eq!(
        column.sections[2].block_palette,
        [0, 1, 22_450, 125, 127, 10, 9, 79, 15, 519, 80, 535]
    );
    for (index, section) in column.sections.iter().enumerate() {
        assert_eq!(section.biome_bits, 0, "section {index} uniform biome");
        assert_eq!(section.biome_palette, [1], "section {index} plains biome");
    }
    for (index, section) in column.sections.iter().enumerate().skip(3) {
        assert_eq!(section.non_air, 0, "section {index} is empty");
        assert_eq!(section.block_bits, 0, "section {index} has one block state");
        assert_eq!(section.block_palette, [0], "section {index} is all air");
    }
    assert!(column.body_bytes > 10_000);
    assert_eq!(column.checksum_fnv1a64.len(), 16);

    // The server's 3 s unanswered-keep-alive deadline is the oracle: at least
    // one echo must arrive and the connection must survive beyond it.
    let echoed = client
        .wait_for_keep_alive(Duration::from_secs(4), &mut handler)
        .expect("echo keep-alives without a server disconnect");
    assert!(
        echoed >= 1,
        "no keep-alive arrived within the configured interval"
    );
    client
        .disconnect(Duration::from_secs(3))
        .expect("server observed the clean client socket shutdown");
    server.wait_for_line("ended=client closed", Duration::from_secs(3));
}

#[test]
fn malformed_login_compression_frame_is_a_typed_bounded_error() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind hostile test peer");
    let address = listener.local_addr().expect("listener address");
    let peer = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("client connected");
        read_frame(&mut stream).expect("handshake frame");
        read_frame(&mut stream).expect("Login Start frame");
        // Clientbound Set Compression id with its required threshold omitted.
        write_frame(&mut stream, &[0x03]).expect("malformed Set Compression frame");
    });
    let started = Instant::now();
    let result = Session::login(address, "localhost", "BadFrame", Duration::from_secs(1));
    peer.join().expect("hostile peer did not panic");
    let error = match result {
        Ok(_) => panic!("malformed threshold must not be accepted"),
        Err(error) => error,
    };
    let text = error.to_string();
    assert!(
        text.contains("Set Compression"),
        "typed error names malformed field: {text}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "malformed peer hung the client"
    );
}

#[test]
fn overlong_frame_prefix_is_a_typed_bounded_error() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind hostile test peer");
    let address = listener.local_addr().expect("listener address");
    let peer = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("client connected");
        read_frame(&mut stream).expect("handshake frame");
        read_frame(&mut stream).expect("Login Start frame");
        stream
            .write_all(&[0x80, 0x80, 0x80])
            .expect("write overlong frame length prefix");
    });
    let started = Instant::now();
    let result = Session::login(address, "localhost", "BadPrefix", Duration::from_secs(1));
    peer.join().expect("hostile peer did not panic");
    let error = match result {
        Ok(_) => panic!("overlong frame prefix must not be accepted"),
        Err(error) => error,
    };
    let text = error.to_string();
    assert!(
        text.contains("frame length VarInt"),
        "typed error names malformed frame prefix: {text}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "overlong prefix hung the client"
    );
}

#[test]
fn play_disconnect_preserves_server_reason() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind disconnect test peer");
    let address = listener.local_addr().expect("listener address");
    let peer = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("client connected");
        read_frame(&mut stream).expect("handshake frame");
        read_frame(&mut stream).expect("Login Start frame");
        let mut login_success = vec![0x02];
        login_success.extend_from_slice(&[0; 16]);
        login_success.push(10);
        login_success.extend_from_slice(b"ReasonTest");
        login_success.push(0);
        write_frame(&mut stream, &login_success).expect("write Login Success");
        let reason = r#"{"text":"maintenance window"}"#;
        let mut disconnect = vec![0x1a, reason.len() as u8];
        disconnect.extend_from_slice(reason.as_bytes());
        write_frame(&mut stream, &disconnect).expect("write play Disconnect");
    });
    let mut client = Session::login(address, "localhost", "ReasonTest", Duration::from_secs(1))
        .expect("fake Login Success");
    let mut handler = EventLog::default();
    let error = client
        .join(Duration::from_secs(1), &mut handler)
        .expect_err("server disconnect must stop join");
    peer.join().expect("disconnect peer did not panic");
    assert_eq!(
        error.to_string(),
        "server disconnected during play: maintenance window"
    );
    assert!(matches!(
        handler.0.as_slice(),
        [Event::Disconnected(reason)] if reason == "maintenance window"
    ));
}

fn read_frame(stream: &mut TcpStream) -> std::io::Result<Vec<u8>> {
    let mut prefix = Vec::new();
    loop {
        let mut byte = [0];
        stream.read_exact(&mut byte)?;
        prefix.push(byte[0]);
        if byte[0] & 0x80 == 0 {
            break;
        }
        if prefix.len() == 5 {
            return Err(std::io::Error::other("frame prefix too long"));
        }
    }
    let mut length = 0usize;
    for (index, byte) in prefix.iter().enumerate() {
        length |= usize::from(byte & 0x7f) << (index * 7);
    }
    let mut payload = vec![0; length];
    stream.read_exact(&mut payload)?;
    Ok(payload)
}

fn write_frame(stream: &mut TcpStream, payload: &[u8]) -> std::io::Result<()> {
    let mut length = payload.len() as u32;
    let mut frame = Vec::new();
    while length >= 0x80 {
        frame.push((length as u8 & 0x7f) | 0x80);
        length >>= 7;
    }
    frame.push(length as u8);
    frame.extend_from_slice(payload);
    stream.write_all(&frame)
}

fn format_uuid(bytes: [u8; 16]) -> String {
    let hex = bytes
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}
