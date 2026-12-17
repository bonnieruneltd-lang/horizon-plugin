//! Spawn the **real** `horizon-server` binary and talk to it over TCP.
//!
//! The probe never links the server crate: the binary is the system under test,
//! so the harness only needs its path, a config file and its stdout. The
//! ephemeral port comes from the documented `LISTENING <addr>` log line, and
//! shutdown is a real `SIGTERM` (`kill -TERM`), which is what an operator sends.
//!
//! A server that a test panics on is killed in `Drop`, so a failing assertion
//! never leaves a process behind in the workspace.

use std::io::{BufRead, BufReader};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Knobs a test sets on the generated config. Every field is a documented
/// `[server]` key; the shipped world rules are reused so the test never
/// hand-maintains the rest of the schema.
#[derive(Debug, Clone)]
pub struct ServerSpec {
    pub motd: String,
    pub max_players: u32,
    pub max_connections: u32,
    pub shutdown_drain_secs: u64,
    pub worker_threads: usize,
    pub region_ids: Vec<u32>,
    /// `Set Compression` threshold in payload bytes (`-1` disables it).
    pub compression_threshold: i32,
    /// Seconds between clientbound play keep-alives.
    pub keep_alive_secs: u64,
    /// Deadline for an unanswered keep-alive.
    pub keep_alive_timeout_secs: u64,
}

impl Default for ServerSpec {
    fn default() -> Self {
        Self {
            motd: "Horizon probe".to_string(),
            max_players: 20,
            max_connections: 64,
            shutdown_drain_secs: 5,
            worker_threads: 2,
            region_ids: vec![0],
            compression_threshold: 256,
            keep_alive_secs: 15,
            keep_alive_timeout_secs: 30,
        }
    }
}

static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

/// Workspace root, derived from this crate's manifest directory.
pub fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crates/horizon-probe has a workspace parent")
        .to_path_buf()
}

/// Path to the server binary under test.
///
/// Precedence: `HORIZON_SERVER_BIN`, then `CARGO_TARGET_DIR`, then the workspace
/// `target/`. The gate builds every workspace member's binary, so `cargo test
/// --workspace` always has it; a missing binary is a hard failure with the
/// command that fixes it, never a silent skip.
pub fn server_binary() -> PathBuf {
    if let Ok(path) = std::env::var("HORIZON_SERVER_BIN") {
        return PathBuf::from(path);
    }
    let candidates = match std::env::var("CARGO_TARGET_DIR") {
        Ok(target) => vec![PathBuf::from(target)],
        Err(_) => vec![workspace_root().join("target")],
    };
    for target in candidates {
        for profile in ["debug", "release"] {
            let path = target.join(profile).join("horizon-server");
            if path.is_file() {
                return path;
            }
        }
    }
    panic!(
        "horizon-server binary not found under {}/{{debug,release}}; build it with \
         `cargo build -p horizon-server` or set HORIZON_SERVER_BIN",
        workspace_root().join("target").display()
    );
}

/// A temp directory for the generated config, removed when the server drops.
struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let unique = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "horizon-probe-{}-{}-{unique}-{tag}",
            std::process::id(),
            Instant::now().elapsed().as_nanos()
        ));
        std::fs::create_dir_all(&path)
            .unwrap_or_else(|error| panic!("create {}: {error}", path.display()));
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// Quotes a string for TOML, escaping control characters as `\uXXXX`.
pub fn toml_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for character in text.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\u{:04X}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Renders a full world-rules config: the shipped file with its `[server]`
/// table replaced by the spec's.
///
/// Reusing the shipped file keeps this harness from re-declaring the whole
/// schema; replacing the `[server]` table keeps every knob a test needs in one
/// place. Only documented keys are written, so the same config loads on any
/// milestone of the server.
pub fn render_config(spec: &ServerSpec) -> String {
    let shipped_path = workspace_root().join("data/horizon_world_rules.toml");
    let shipped = std::fs::read_to_string(&shipped_path)
        .unwrap_or_else(|error| panic!("read {}: {error}", shipped_path.display()));
    let mut kept = String::with_capacity(shipped.len());
    let mut in_server = false;
    for line in shipped.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with('[') {
            in_server = trimmed.starts_with("[server]");
        }
        if !in_server {
            kept.push_str(line);
            kept.push('\n');
        }
    }
    assert!(
        kept.contains("[meta]") && !kept.contains("[server]"),
        "the shipped config must keep its other tables and lose only [server]"
    );
    let region_ids = spec
        .region_ids
        .iter()
        .map(|id| id.to_string())
        .collect::<Vec<_>>()
        .join(", ");
    kept.push_str(&format!(
        "\n[server]\n\
         bind = \"127.0.0.1\"\n\
         port = 0\n\
         worker_threads = {}\n\
         shutdown_drain_secs = {}\n\
         max_connections = {}\n\
         motd = {}\n\
         max_players = {}\n\
         region_ids = [{}]\n\
         compression_threshold = {}\n\
         keep_alive_secs = {}\n\
         keep_alive_timeout_secs = {}\n",
        spec.worker_threads,
        spec.shutdown_drain_secs,
        spec.max_connections,
        toml_string(&spec.motd),
        spec.max_players,
        region_ids,
        spec.compression_threshold,
        spec.keep_alive_secs,
        spec.keep_alive_timeout_secs
    ));
    kept
}

/// A spawned `horizon-server` with its port, logs and lifetime.
pub struct ServerProcess {
    child: Child,
    binary: PathBuf,
    addr: SocketAddr,
    temp: TempDir,
    stdout: Arc<Mutex<Vec<String>>>,
    stderr: Arc<Mutex<Vec<String>>>,
    exit: Option<ExitStatus>,
}

impl ServerProcess {
    /// Writes a config, spawns the binary and waits for `LISTENING`.
    pub fn spawn(tag: &str, spec: &ServerSpec) -> Self {
        let binary = server_binary();
        let temp = TempDir::new(tag);
        let config_path = temp.path().join("horizon_world_rules.toml");
        std::fs::write(&config_path, render_config(spec))
            .unwrap_or_else(|error| panic!("write {}: {error}", config_path.display()));

        let mut child = Command::new(&binary)
            .arg("--config")
            .arg(&config_path)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap_or_else(|error| panic!("spawn {}: {error}", binary.display()));

        let stdout = Arc::new(Mutex::new(Vec::new()));
        let stderr = Arc::new(Mutex::new(Vec::new()));
        let out_pipe = child.stdout.take().expect("stdout piped");
        let err_pipe = child.stderr.take().expect("stderr piped");
        spawn_line_reader(out_pipe, Arc::clone(&stdout));
        spawn_line_reader(err_pipe, Arc::clone(&stderr));

        let mut server = Self {
            child,
            binary,
            addr: "127.0.0.1:0".parse().expect("placeholder parses"),
            temp,
            stdout,
            stderr,
            exit: None,
        };
        let line = server.wait_for_line("LISTENING ", Duration::from_secs(30));
        let address = line
            .split_once("LISTENING ")
            .map(|(_, rest)| rest.trim())
            .unwrap_or_else(|| panic!("LISTENING line has no address: {line:?}"));
        server.addr = address
            .parse()
            .unwrap_or_else(|error| panic!("parse {address:?}: {error}"));
        server
    }

    pub fn binary(&self) -> &Path {
        &self.binary
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn config_path(&self) -> PathBuf {
        self.temp.path().join("horizon_world_rules.toml")
    }

    /// All stdout lines seen so far.
    pub fn stdout_lines(&self) -> Vec<String> {
        self.stdout.lock().expect("stdout lock").clone()
    }

    /// All stderr lines seen so far.
    pub fn stderr_lines(&self) -> Vec<String> {
        self.stderr.lock().expect("stderr lock").clone()
    }

    pub fn stderr_text(&self) -> String {
        self.stderr_lines().join("\n")
    }

    pub fn count_lines(&self, needle: &str) -> usize {
        self.stdout_lines()
            .iter()
            .filter(|line| line.contains(needle))
            .count()
    }

    /// Waits for a stdout line containing `needle`, panicking with the full log
    /// (and stderr) if it never appears.
    pub fn wait_for_line(&mut self, needle: &str, timeout: Duration) -> String {
        let sink = Arc::clone(&self.stdout);
        self.wait_for_line_in(sink, needle, timeout)
    }

    /// The same for a stderr line: WARN/ERROR are written there by the server,
    /// and a refusal (`max_connections` reached) is a WARN.
    pub fn wait_for_stderr_line(&mut self, needle: &str, timeout: Duration) -> String {
        let sink = Arc::clone(&self.stderr);
        self.wait_for_line_in(sink, needle, timeout)
    }

    fn wait_for_line_in(
        &mut self,
        sink: Arc<Mutex<Vec<String>>>,
        needle: &str,
        timeout: Duration,
    ) -> String {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(line) = sink
                .lock()
                .expect("log lock")
                .iter()
                .find(|line| line.contains(needle))
                .cloned()
            {
                return line;
            }
            if let Some(status) = self.exited() {
                panic!(
                    "server exited ({status}) before logging {needle:?}\nstdout:\n{}\nstderr:\n{}",
                    self.stdout_lines().join("\n"),
                    self.stderr_text()
                );
            }
            if Instant::now() >= deadline {
                panic!(
                    "timed out waiting for {needle:?}\nstdout:\n{}\nstderr:\n{}",
                    self.stdout_lines().join("\n"),
                    self.stderr_text()
                );
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Non-blocking exit check; caches the status once reaped.
    pub fn exited(&mut self) -> Option<ExitStatus> {
        if let Some(status) = self.exit {
            return Some(status);
        }
        match self.child.try_wait() {
            Ok(Some(status)) => {
                self.exit = Some(status);
                Some(status)
            }
            Ok(None) => None,
            Err(error) => panic!("try_wait failed: {error}"),
        }
    }

    pub fn is_running(&mut self) -> bool {
        self.exited().is_none()
    }

    /// Sends `sig` (`TERM`, `INT`, `KILL`) to the server process.
    ///
    /// `std::process` has no `kill(2)`, and the probe may not grow a `libc`
    /// dependency, so this uses the system `kill` utility, exactly like an
    /// operator would.
    pub fn signal(&self, sig: &str) -> bool {
        let status = Command::new("kill")
            .arg(format!("-{sig}"))
            .arg(self.child.id().to_string())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap_or_else(|error| panic!("run kill -{sig}: {error}"));
        status.success()
    }

    /// Waits for the exit status, `None` on timeout.
    pub fn wait_exit(&mut self, timeout: Duration) -> Option<ExitStatus> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(status) = self.exited() {
                return Some(status);
            }
            if Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for ServerProcess {
    fn drop(&mut self) {
        if self.exit.is_none() && self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
    }
}

fn spawn_line_reader<R: std::io::Read + Send + 'static>(pipe: R, sink: Arc<Mutex<Vec<String>>>) {
    std::thread::spawn(move || {
        for line in BufReader::new(pipe).lines() {
            match line {
                Ok(line) => sink.lock().expect("log lock").push(line),
                Err(_) => return,
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rendered_config_has_one_server_table_with_the_spec_values() {
        let spec = ServerSpec {
            motd: "quote \" and \\ and \u{4e16}".to_string(),
            max_players: 7,
            max_connections: 8,
            shutdown_drain_secs: 1,
            worker_threads: 2,
            region_ids: vec![0, 1],
            compression_threshold: 64,
            keep_alive_secs: 1,
            keep_alive_timeout_secs: 3,
        };
        let text = render_config(&spec);
        assert_eq!(
            text.matches("[server]").count(),
            1,
            "exactly one [server] table"
        );
        assert!(text.contains("port = 0"));
        assert!(text.contains("max_connections = 8"));
        assert!(text.contains("region_ids = [0, 1]"));
        assert!(text.contains("max_players = 7"));
        assert!(text.contains("compression_threshold = 64"));
        assert!(text.contains("keep_alive_secs = 1"));
        assert!(text.contains("keep_alive_timeout_secs = 3"));
        assert!(text.contains("motd = \"quote \\\" and \\\\ and \u{4e16}\""));
        assert!(text.contains("[meta]"));
        assert!(text.contains("[foundation]"));
    }

    #[test]
    fn toml_string_escapes_control_characters() {
        assert_eq!(toml_string("a\nb\tc\u{1}"), "\"a\\nb\\tc\\u0001\"");
    }
}
