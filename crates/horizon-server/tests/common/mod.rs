#![allow(dead_code)]

//! Shared helpers for the I0 integration tests: committed byte fixtures, a
//! blocking protocol-763 status client, a config writer, an in-process server
//! launcher, and a binary process harness that reads stdout/stderr and sends
//! SIGTERM.

use horizon_core::wire::VarInt;
use horizon_core::WorldRules;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The `long` used by the golden ping/pong exchange.
pub const PING_LONG: i64 = 0x0102_0304_0506_0708;

pub fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crates/horizon-server has a parent")
        .to_path_buf()
}

pub fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

pub fn fixture_text(name: &str) -> String {
    let path = fixture_dir().join(name);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("read {}: {error}", path.display()))
        .trim()
        .to_string()
}

pub fn fixture_hex(name: &str) -> Vec<u8> {
    decode_hex(&fixture_text(&format!("{name}.hex")))
}

pub fn decode_hex(hex: &str) -> Vec<u8> {
    assert!(hex.len() % 2 == 0, "odd hex length: {hex}");
    (0..hex.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&hex[index..index + 2], 16).expect("valid hex"))
        .collect()
}

pub fn encode_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Byte-for-byte comparison that names the first differing offset; a 160-byte
/// payload diff is unreadable as two long hex strings.
pub fn assert_bytes_eq(actual: &[u8], expected: &[u8], context: &str) {
    if actual == expected {
        return;
    }
    let first = actual
        .iter()
        .zip(expected)
        .position(|(actual, expected)| actual != expected);
    panic!(
        "{context}: first difference at {first:?} (actual {} bytes, expected {} bytes)\n actual: {}\nexpected: {}",
        actual.len(),
        expected.len(),
        encode_hex(actual),
        encode_hex(expected)
    );
}

/// Decodes a clientbound status response payload the way a vanilla client does:
/// a `VarInt` packet id, then a `String (32767)` — a `VarInt` byte length
/// followed by UTF-8 bytes — and the payload must be fully consumed.
///
/// The whole-payload check is the point: the original bug wrote `0x00` followed
/// by raw JSON, so the first body byte `'{'` (0x7b = 123) was read as the string
/// length and the body was silently truncated 123 bytes in.
pub fn decode_status_response(payload: &[u8]) -> Result<(i32, String), String> {
    let (id, offset) =
        horizon_core::wire::VarInt::read_from(payload).map_err(|error| error.to_string())?;
    let (json, used) =
        horizon_core::wire::read_string(&payload[offset..]).map_err(|error| error.to_string())?;
    let consumed = offset + used;
    if consumed != payload.len() {
        return Err(format!(
            "{} trailing bytes after the JSON string: length prefix and body disagree",
            payload.len() - consumed
        ));
    }
    Ok((id.value(), json))
}

/// Writes a config file built from the shipped rules with `mutate` applied.
pub fn write_config(dir: &Path, mutate: impl FnOnce(&mut WorldRules)) -> PathBuf {
    let mut rules = WorldRules::shipped().expect("shipped world rules parse");
    mutate(&mut rules);
    let path = dir.join("horizon_world_rules.toml");
    std::fs::write(&path, rules.to_toml()).expect("write config");
    path
}

/// Loads a config written by [`write_config`].
pub fn load_config(
    dir: &Path,
    mutate: impl FnOnce(&mut WorldRules),
) -> horizon_server::ServerConfig {
    let path = write_config(dir, mutate);
    horizon_server::config::load_path(&path).expect("config loads")
}

/// A blocking status client. Exists so the capture test drives the same bytes a
/// vanilla client would, without pulling a client library in.
pub struct StatusClient {
    pub stream: TcpStream,
}

impl StatusClient {
    pub fn connect(addr: SocketAddr) -> std::io::Result<Self> {
        let stream = TcpStream::connect(addr)?;
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        stream.set_write_timeout(Some(Duration::from_secs(5)))?;
        stream.set_nodelay(true)?;
        Ok(Self { stream })
    }

    pub fn send_raw(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        self.stream.write_all(bytes)?;
        self.stream.flush()
    }

    /// Reads one frame and returns `(prefix bytes, payload bytes)`.
    pub fn read_frame(&mut self) -> std::io::Result<(Vec<u8>, Vec<u8>)> {
        let mut prefix = Vec::new();
        loop {
            let mut byte = [0u8; 1];
            self.stream.read_exact(&mut byte)?;
            prefix.push(byte[0]);
            if byte[0] & 0x80 == 0 {
                break;
            }
            if prefix.len() >= 3 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "length prefix longer than 3 bytes",
                ));
            }
        }
        let (length, _) = VarInt::read_from(&prefix).map_err(|error| {
            std::io::Error::new(std::io::ErrorKind::InvalidData, error.to_string())
        })?;
        let length = length.value();
        assert!(length >= 0, "negative frame length on the wire");
        let mut payload = vec![0u8; length as usize];
        self.stream.read_exact(&mut payload)?;
        Ok((prefix, payload))
    }

    /// True when the peer closed the connection (EOF or a reset, which is what a
    /// server sends when it closes with unread bytes in the socket).
    pub fn closed(&mut self) -> bool {
        let mut probe = [0u8; 1];
        match self.stream.read(&mut probe) {
            Ok(0) => true,
            Ok(_) => false,
            Err(error) => matches!(
                error.kind(),
                std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::ConnectionAborted
                    | std::io::ErrorKind::BrokenPipe
                    | std::io::ErrorKind::UnexpectedEof
            ),
        }
    }

    pub fn handshake(
        &mut self,
        protocol: i32,
        host: &str,
        port: u16,
        next_state: i32,
    ) -> std::io::Result<()> {
        let handshake = horizon_server::net::handshake::Handshake {
            protocol,
            server_address: host.to_string(),
            server_port: port,
            next_state: if next_state == 1 {
                horizon_server::net::handshake::NextState::Status
            } else {
                horizon_server::net::handshake::NextState::Login
            },
        };
        let payload = handshake.encode().expect("handshake encodes");
        self.send_raw(&horizon_server::net::frame::encode_frame(&payload).expect("frame"))
    }

    pub fn status_request(&mut self) -> std::io::Result<()> {
        let payload = horizon_server::net::status::encode_status_request();
        self.send_raw(&horizon_server::net::frame::encode_frame(&payload).expect("frame"))
    }

    pub fn ping(&mut self, payload: i64) -> std::io::Result<()> {
        let bytes = horizon_server::net::status::encode_ping(payload);
        self.send_raw(&horizon_server::net::frame::encode_frame(&bytes).expect("frame"))
    }
}

/// An in-process server bound to an ephemeral port, driven by a watch instead of
/// signals. Proves the runtime/accept/drain path without spawning a process.
pub struct InProcessServer {
    addr: SocketAddr,
    shutdown: tokio::sync::watch::Sender<bool>,
    handle: tokio::task::JoinHandle<
        Result<horizon_server::ShutdownReport, horizon_server::ServerError>,
    >,
}

impl InProcessServer {
    pub async fn start(config: horizon_server::ServerConfig) -> Self {
        let server = horizon_server::Server::bind(config)
            .await
            .expect("bind ephemeral port");
        let addr = server.local_addr();
        let (shutdown, receiver) = tokio::sync::watch::channel(false);
        let handle = tokio::spawn(async move { server.serve(receiver).await });
        Self {
            addr,
            shutdown,
            handle,
        }
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub async fn shutdown(
        self,
    ) -> Result<horizon_server::ShutdownReport, horizon_server::ServerError> {
        let _ = self.shutdown.send(true);
        self.handle.await.expect("server task joins")
    }
}

/// A spawned `horizon-server` binary with pumped stdout/stderr.
pub struct ServerProcess {
    child: Child,
    pid: u32,
    stdout: Arc<Mutex<Vec<String>>>,
    stderr: Arc<Mutex<Vec<String>>>,
    stdout_pump: Option<std::thread::JoinHandle<()>>,
    stderr_pump: Option<std::thread::JoinHandle<()>>,
}

impl ServerProcess {
    /// Spawns with `args`, optionally in `dir`.
    pub fn spawn(dir: Option<&Path>, args: &[&str]) -> Self {
        let mut command = Command::new(env!("CARGO_BIN_EXE_horizon-server"));
        command
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .stdin(Stdio::null());
        if let Some(dir) = dir {
            command.current_dir(dir);
        }
        let mut child = command.spawn().expect("spawn horizon-server");
        let stdout = Arc::new(Mutex::new(Vec::new()));
        let stderr = Arc::new(Mutex::new(Vec::new()));
        let stdout_pump = pump(
            child.stdout.take().expect("stdout piped"),
            Arc::clone(&stdout),
        );
        let stderr_pump = pump(
            child.stderr.take().expect("stderr piped"),
            Arc::clone(&stderr),
        );
        let pid = child.id();
        Self {
            child,
            pid,
            stdout,
            stderr,
            stdout_pump: Some(stdout_pump),
            stderr_pump: Some(stderr_pump),
        }
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// Sends SIGKILL directly through the child handle. Unlike [`Self::signal`]
    /// this needs no `kill(1)` fork/exec, so a crash test can land inside a
    /// write window that lasts only a few hundred milliseconds.
    pub fn kill_now(&mut self) -> std::io::Result<()> {
        self.child.kill()
    }

    pub fn stdout_lines(&self) -> Vec<String> {
        self.stdout.lock().expect("stdout lock").clone()
    }

    pub fn stderr_lines(&self) -> Vec<String> {
        self.stderr.lock().expect("stderr lock").clone()
    }

    pub fn stdout_text(&self) -> String {
        self.stdout_lines().join("\n")
    }

    pub fn stderr_text(&self) -> String {
        self.stderr_lines().join("\n")
    }

    /// Waits for a stdout line containing `needle`, panicking with the captured
    /// output on timeout.
    pub fn wait_for_line(&self, needle: &str, timeout: Duration) -> String {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(line) = self
                .stdout_lines()
                .into_iter()
                .find(|line| line.contains(needle))
            {
                return line;
            }
            assert!(
                Instant::now() < deadline,
                "timeout waiting for {needle:?}\n--- stdout ---\n{}\n--- stderr ---\n{}",
                self.stdout_text(),
                self.stderr_text()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Parses the `LISTENING <addr>` line the server prints once bound.
    pub fn listen_addr(&self) -> SocketAddr {
        let line = self.wait_for_line("LISTENING ", Duration::from_secs(20));
        let addr = line
            .split_once("LISTENING ")
            .expect("LISTENING line")
            .1
            .trim();
        addr.parse()
            .unwrap_or_else(|error| panic!("parse {addr:?} from {line:?}: {error}"))
    }

    /// Sends SIGTERM (or another signal) through `kill(1)`.
    pub fn signal(&self, signal: &str) -> bool {
        Command::new("kill")
            .arg(format!("-{signal}"))
            .arg(self.pid.to_string())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    }

    /// Waits for exit up to `timeout`, killing the child on timeout.
    pub fn wait_exit(&mut self, timeout: Duration) -> ExitStatus {
        let deadline = Instant::now() + timeout;
        loop {
            match self.child.try_wait() {
                Ok(Some(status)) => {
                    self.join_output_pumps();
                    return status;
                }
                Ok(None) => {
                    assert!(
                        Instant::now() < deadline,
                        "server did not exit within {timeout:?}\n--- stdout ---\n{}\n--- stderr ---\n{}",
                        self.stdout_text(),
                        self.stderr_text()
                    );
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(error) => panic!("try_wait failed: {error}"),
            }
        }
    }

    /// Counts stdout lines containing `needle`.
    pub fn count_lines(&self, needle: &str) -> usize {
        self.stdout_lines()
            .iter()
            .filter(|line| line.contains(needle))
            .count()
    }

    /// Joins both pipe readers after the child exits, so text read after
    /// `wait_exit` includes every line written before the pipes closed.
    fn join_output_pumps(&mut self) {
        if let Some(pump) = self.stdout_pump.take() {
            pump.join().expect("stdout pump joins");
        }
        if let Some(pump) = self.stderr_pump.take() {
            pump.join().expect("stderr pump joins");
        }
    }
}

impl Drop for ServerProcess {
    fn drop(&mut self) {
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
        self.join_output_pumps();
    }
}

fn pump(
    stream: impl Read + Send + 'static,
    sink: Arc<Mutex<Vec<String>>>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        for line in BufReader::new(stream).lines() {
            match line {
                Ok(line) => sink.lock().expect("sink lock").push(line),
                Err(_) => return,
            }
        }
    })
}

// ---------------------------------------------------------------------------
// I1: a state-aware, compression-aware protocol client.
//
// The codec below is written **independently** of `horizon_server::net`: the
// test client builds and reads the wire format itself (length prefix, inner
// `VarInt(uncompressed_length)`, zlib), so a bug that cancels out on the server
// side still fails here.
// ---------------------------------------------------------------------------

use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use flate2::Compression as FlateLevel;

/// One client connection whose frame format follows the negotiated compression.
pub struct ProtocolClient {
    pub stream: TcpStream,
    /// `None` before `Set Compression`; `Some(threshold)` afterwards.
    pub compression: Option<i32>,
}

impl ProtocolClient {
    pub fn connect(addr: SocketAddr) -> std::io::Result<Self> {
        let stream = TcpStream::connect(addr)?;
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        stream.set_write_timeout(Some(Duration::from_secs(5)))?;
        stream.set_nodelay(true)?;
        Ok(Self {
            stream,
            compression: None,
        })
    }

    /// Writes one frame payload in the current wire format.
    pub fn send_frame(&mut self, payload: &[u8]) -> std::io::Result<()> {
        let encoded = encode_payload(payload, self.compression);
        let framed = horizon_server::net::frame::encode_frame(&encoded).map_err(map_err)?;
        self.stream.write_all(&framed)?;
        self.stream.flush()
    }

    /// Reads one frame payload in the current wire format.
    pub fn read_frame(&mut self) -> std::io::Result<Vec<u8>> {
        let (_, payload) = self.read_frame_raw()?;
        decode_payload(&payload, self.compression).map_err(map_err)
    }

    /// Reads the next frame, or `None` when the peer closed first.
    pub fn read_frame_or_eof(&mut self) -> std::io::Result<Option<Vec<u8>>> {
        match self.read_frame() {
            Ok(payload) => Ok(Some(payload)),
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::UnexpectedEof
                        | std::io::ErrorKind::ConnectionReset
                        | std::io::ErrorKind::ConnectionAborted
                ) =>
            {
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    /// Reads one raw frame, returning `(prefix, payload)`.
    pub fn read_frame_raw(&mut self) -> std::io::Result<(Vec<u8>, Vec<u8>)> {
        let mut prefix = Vec::new();
        loop {
            let mut byte = [0u8; 1];
            self.stream.read_exact(&mut byte)?;
            prefix.push(byte[0]);
            if byte[0] & 0x80 == 0 {
                break;
            }
            assert!(prefix.len() < 5, "length prefix longer than 5 bytes");
        }
        let (length, _) = VarInt::read_from(&prefix).map_err(map_err)?;
        let length = length.value();
        assert!(length >= 0, "negative frame length on the wire");
        let mut payload = vec![0u8; length as usize];
        self.stream.read_exact(&mut payload)?;
        Ok((prefix, payload))
    }

    /// Switches the client to the compressed wire format after `Set Compression`.
    pub fn enable_compression(&mut self, threshold: i32) {
        self.compression = Some(threshold);
    }

    /// Writes raw bytes, bypassing the frame codec (abuse cases).
    pub fn send_raw(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        self.stream.write_all(bytes)?;
        self.stream.flush()
    }

    /// True when the peer closed the connection.
    pub fn closed(&mut self) -> bool {
        let mut probe = [0u8; 1];
        match self.stream.read(&mut probe) {
            Ok(0) => true,
            Ok(_) => false,
            Err(error) => matches!(
                error.kind(),
                std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::ConnectionAborted
                    | std::io::ErrorKind::BrokenPipe
                    | std::io::ErrorKind::UnexpectedEof
                    | std::io::ErrorKind::WouldBlock
            ),
        }
    }
}

fn map_err<E: std::fmt::Display>(error: E) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, error.to_string())
}

/// Test-side encoder for the compressed frame format.
pub fn encode_payload(payload: &[u8], compression: Option<i32>) -> Vec<u8> {
    let threshold = match compression {
        None => return payload.to_vec(),
        Some(threshold) => threshold,
    };
    if payload.is_empty() || payload.len() < threshold as usize {
        let mut out = VarInt::new(0).to_bytes();
        out.extend_from_slice(payload);
        return out;
    }
    let mut encoder = ZlibEncoder::new(Vec::new(), FlateLevel::default());
    encoder.write_all(payload).expect("zlib write");
    let compressed = encoder.finish().expect("zlib finish");
    let mut out = VarInt::new(payload.len() as i32).to_bytes();
    out.extend_from_slice(&compressed);
    out
}

/// Test-side decoder for the compressed frame format.
pub fn decode_payload(payload: &[u8], compression: Option<i32>) -> Result<Vec<u8>, String> {
    let Some(threshold) = compression else {
        return Ok(payload.to_vec());
    };
    let (declared, used) = VarInt::read_from(payload).map_err(|error| error.to_string())?;
    let declared = declared.value();
    if declared < 0 {
        return Err(format!("negative uncompressed length {declared}"));
    }
    if declared == 0 {
        return Ok(payload[used..].to_vec());
    }
    if (declared as usize) < threshold as usize {
        return Err(format!(
            "declared {declared} is below the {threshold} threshold"
        ));
    }
    let mut out = Vec::with_capacity(declared as usize);
    let mut decoder = ZlibDecoder::new(&payload[used..]);
    decoder
        .read_to_end(&mut out)
        .map_err(|error| error.to_string())?;
    if out.len() != declared as usize {
        return Err(format!("declared {declared} bytes, inflated {}", out.len()));
    }
    Ok(out)
}

/// Decodes a disconnect payload: `VarInt(id) || String(reason JSON)`.
pub fn decode_disconnect(payload: &[u8]) -> (i32, String) {
    let (id, offset) = VarInt::read_from(payload).expect("disconnect id");
    let (reason, used) = horizon_core::wire::read_string(&payload[offset..]).expect("reason");
    assert_eq!(offset + used, payload.len(), "no trailing bytes");
    (id.value(), reason)
}
