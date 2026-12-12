//! Standalone Horizon voice process. Run with:
//! `horizon-voice --config data/horizon_world_rules.toml [--bind IP:PORT] [--enable]`
//!
//! This process never touches the game tick loop; it only owns a UDP socket.

use horizon_core::WorldRules;
use horizon_voice::VoiceServer;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::net::UdpSocket;

#[tokio::main]
async fn main() {
    let mut config = PathBuf::from("data/horizon_world_rules.toml");
    let mut bind: Option<String> = None;
    let mut enable = false;
    let mut args = std::env::args().skip(1);
    while let Some(argument) = args.next() {
        match argument.as_str() {
            "--config" => {
                config = PathBuf::from(
                    args.next()
                        .unwrap_or_else(|| usage("--config needs a path")),
                );
            }
            "--bind" => {
                bind = Some(args.next().unwrap_or_else(|| usage("--bind needs addr")));
            }
            "--enable" => enable = true,
            other => usage(&format!("unknown argument {other}")),
        }
    }

    let rules = WorldRules::load(&config).unwrap_or_else(|error| {
        eprintln!("voice config error: {error}");
        std::process::exit(2);
    });
    let mut settings = rules.phase6.voice;
    if enable {
        settings.enabled = true;
    }
    if !settings.enabled {
        eprintln!("voice is disabled by config (use --enable to override)");
        std::process::exit(2);
    }

    let addr = bind.unwrap_or_else(|| format!("{}:{}", settings.bind, settings.port));
    let socket = UdpSocket::bind(&addr).await.unwrap_or_else(|error| {
        eprintln!("voice bind {addr} failed: {error}");
        std::process::exit(2);
    });
    let local = socket.local_addr().expect("bound socket has address");
    println!("LISTENING {local}");
    use std::io::Write;
    std::io::stdout().flush().ok();

    let mut server = VoiceServer::new(settings);
    let mut buffer = [0u8; 2_048];
    let mut last_expire = now_ms();
    loop {
        let received =
            tokio::time::timeout(Duration::from_secs(1), socket.recv_from(&mut buffer)).await;
        let now = now_ms();
        if let Ok(Ok((length, from))) = received {
            for outbound in server.handle(&buffer[..length], from, now) {
                let _ = socket.send_to(&outbound.bytes, outbound.to).await;
            }
        }
        if now.saturating_sub(last_expire) >= 1_000 {
            server.expire(now);
            last_expire = now;
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_millis() as u64)
}

fn usage(message: &str) -> ! {
    eprintln!("{message}");
    std::process::exit(2);
}
