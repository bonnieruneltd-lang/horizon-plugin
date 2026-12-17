use horizon_client::{Event, EventHandler, Session, PROTOCOL_763};
use serde_json::json;
use std::net::{SocketAddr, ToSocketAddrs};
use std::time::Duration;

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut host = None;
    let mut port = None;
    let mut scenario = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--host" => host = args.next(),
            "--port" => port = args.next().and_then(|value| value.parse::<u16>().ok()),
            "--scenario" => scenario = args.next(),
            "--help" | "-h" => {
                println!("Usage: horizon-client --host <host> --port <port> --scenario join");
                return Ok(());
            }
            other => return Err(format!("unknown argument {other:?}").into()),
        }
    }
    let host = host.ok_or("--host is required")?;
    let port = port.ok_or("--port must be a valid u16")?;
    if scenario.as_deref() != Some("join") {
        return Err("--scenario must be join".into());
    }
    let addr: SocketAddr = (host.as_str(), port)
        .to_socket_addrs()?
        .next()
        .ok_or("host resolved to no socket addresses")?;
    let timeout = Duration::from_secs(10);
    let status = Session::status_ping(addr, &host, timeout)?;
    if status.protocol != PROTOCOL_763 as i64 {
        return Err(format!("server advertised protocol {}", status.protocol).into());
    }
    let mut session = Session::login(addr, &host, "HorizonClient", timeout)?;
    let mut handler = TraceHandler::default();
    let columns = session.join(Duration::from_secs(20), &mut handler)?;
    if columns.len() != 1 {
        return Err(format!("expected one fixture column, received {}", columns.len()).into());
    }
    if (
        columns[0].x,
        columns[0].z,
        columns[0].min_y,
        columns[0].height,
    ) != (0, 0, -64, 384)
    {
        return Err(format!(
            "unexpected fixture column coordinates/layout: {:?}",
            columns[0]
        )
        .into());
    }
    // The default server interval is 15 seconds; a three-second margin keeps
    // this acceptance command bounded while proving an actual keep-alive echo.
    let _ = session.wait_for_keep_alive(Duration::from_secs(18), &mut handler)?;
    if session.keep_alives_answered == 0 {
        return Err("no keep-alive was answered before its deadline".into());
    }
    session.disconnect(Duration::from_secs(3))?;
    let chunks = columns
        .iter()
        .map(|column| {
            json!({
                "x": column.x,
                "z": column.z,
                "min_y": column.min_y,
                "height": column.height,
                "sections": column.sections.len(),
                "block_entities": column.block_entities,
                "body_bytes": column.body_bytes,
                "checksum_fnv1a64": column.checksum_fnv1a64,
            })
        })
        .collect::<Vec<_>>();
    let center = handler.0.iter().find_map(|event| match event {
        Event::CenterChunk { x, z } => Some(json!({"x": x, "z": z})),
        _ => None,
    });
    let position = handler.0.iter().find_map(|event| match event {
        Event::Position(position) => Some(json!({
            "x": position.x,
            "y": position.y,
            "z": position.z,
            "teleport_id": position.teleport_id,
        })),
        _ => None,
    });
    if center.is_none() || position.is_none() {
        return Err("joined without decoded center-chunk and player-position events".into());
    }
    println!(
        "{}",
        json!({
            "scenario": "join",
            "status": {
                "version_name": status.version_name,
                "protocol": status.protocol,
                "online": status.online,
                "max": status.max,
                "description": status.description,
                "ping_ms": status.ping_ms,
            },
            "login": {
                "username": session.username,
                "uuid": format_uuid(session.uuid),
            },
            "joined": session.joined,
            "center_chunk": center,
            "spawn_position": position,
            "chunks_received": chunks.len(),
            "chunks": chunks,
            "keep_alives_answered": session.keep_alives_answered,
            "disconnect_clean": true,
            "disconnect_reason": session.disconnect_reason,
        })
    );
    Ok(())
}

#[derive(Default)]
struct TraceHandler(Vec<Event>);

impl EventHandler for TraceHandler {
    fn on_event(&mut self, event: &Event) {
        self.0.push(event.clone());
    }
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
