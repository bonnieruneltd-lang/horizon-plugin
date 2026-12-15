//! Per-connection state machine (I1): `handshaking` → `status` or
//! `login` → `play`.
//!
//! One task per accepted connection (ADR-0001 §2). The task owns the socket for
//! its whole life, so nothing else can write to it and no lock is taken anywhere
//! in this module: the only shared value is `Arc<StatusInfo>`, which is
//! immutable.
//!
//! Sequence:
//!
//! 1. `handshaking`: read the handshake. A protocol other than 763 on the login
//!    path is answered with a login `Disconnect` that names both versions and
//!    the connection closes — no panic, no half-open state.
//! 2. `status`: delegated to [`crate::net::status`] (I0, unchanged).
//! 3. `login`: `Login Start` → `Set Compression` (when enabled) → `Login
//!    Success`, then straight into play — protocol 763 has no login
//!    acknowledgement. A malformed `Login Start`, a login-state frame over the
//!    cap and an idle login all end in a `Disconnect` carrying a reason
//!    component.
//! 4. `play`: keep-alive. At most **one** keep-alive is outstanding; the next is
//!    sent only after the previous one is answered, so a silent client is
//!    disconnected `keep_alive_timeout` after the first unanswered keep-alive.
//!    A graceful shutdown sends a play `Disconnect` and returns, so the drain
//!    never waits on a blocked read.
//!
//! Play-state packet ids are read from the UI crate's table ([`PlayIds`]);
//! login-state ids come from [`crate::net::state::login`].
//!
//! **I1 carries no world payload.** After `Login Success` a client receives
//! keep-alives and disconnects only; Join Game and chunks are I2. That is a
//! documented gap, not a half-sent world.
//!
//! A successful login writes **two** log lines, at the two moments they
//! describe: `login ok …` goes out as soon as `Login Success` is on the wire,
//! and `session end … ended=<reason>` when the play loop returns. They are
//! separate on purpose — a play session can outlive any timeout, so a login
//! line that only appears at session end is unusable both for operators and for
//! a test that wants to prove the server noticed a close rather than a timer
//! (`tests/binary_login.rs`).

use crate::config::ServerConfig;
use crate::logging;
use crate::net::compression;
use crate::net::disconnect;
use crate::net::frame::{self, FrameError};
use crate::net::handshake::{Handshake, HandshakeError, NextState, MAX_HANDSHAKE_FRAME};
use crate::net::login::{self, LoginError, LoginStart, LOGIN_IDLE_TIMEOUT, MAX_LOGIN_FRAME};
use crate::net::play::{self, PlayError, MAX_PLAY_FRAME};
use crate::net::state::{ClientboundId, ConnectionState, ServerboundId};
use crate::net::status::{self, StatusError, StatusInfo, StatusOutcome};
use crate::net::uuid::format_uuid;
use horizon_core::wire::WireError;
use horizon_ui::{clientbound, serverbound};
use std::sync::Arc;
use std::time::Duration;
use thiserror::Error;
use tokio::net::TcpStream;
use tokio::sync::watch;

/// Idle timeout for the very first frame (the handshake).
pub const HANDSHAKE_IDLE_TIMEOUT: Duration = Duration::from_secs(5);

/// Play-state packet ids the connection layer uses, read from the UI crate's
/// single id table (ADR-0001 §2). No numeric id is written down here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayIds {
    pub keep_alive: ClientboundId,
    pub keep_alive_response: ServerboundId,
    pub disconnect: ClientboundId,
}

impl PlayIds {
    pub fn protocol_763() -> Self {
        Self {
            keep_alive: ClientboundId(clientbound::KEEP_ALIVE),
            keep_alive_response: ServerboundId(serverbound::KEEP_ALIVE),
            disconnect: ClientboundId(clientbound::DISCONNECT),
        }
    }
}

/// Everything one connection needs, resolved once at startup and cloned per
/// connection (an `Arc` plus a few `Copy` fields).
#[derive(Debug, Clone)]
pub struct ConnectionContext {
    status: Arc<StatusInfo>,
    compression: Option<i32>,
    keep_alive_interval: Duration,
    keep_alive_timeout: Duration,
    ids: PlayIds,
}

impl ConnectionContext {
    pub fn from_config(config: &ServerConfig, status: Arc<StatusInfo>) -> Self {
        Self {
            status,
            compression: compression::mode(config.compression_threshold),
            keep_alive_interval: config.keep_alive_interval,
            keep_alive_timeout: config.keep_alive_timeout,
            ids: PlayIds::protocol_763(),
        }
    }
}

/// How a play session ended. Logged by `runtime` and asserted by the tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionEnd {
    /// The peer closed the socket (the normal client disconnect).
    ClientClosed,
    /// No answer to the outstanding keep-alive within the timeout.
    KeepAliveTimeout { id: i64 },
    /// An answer carried an id that is not the outstanding one.
    KeepAliveMismatch { expected: i64, got: i64 },
    /// A keep-alive answer arrived with no keep-alive outstanding.
    KeepAliveUnexpected { id: i64 },
    /// A packet arrived that I1 does not accept in play.
    UnknownPacket { id: i32 },
    /// A frame could not be decoded; the connection is closed with a reason.
    Protocol { reason: String },
    /// The server is shutting down.
    Shutdown,
}

impl SessionEnd {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::ClientClosed => "client closed",
            Self::KeepAliveTimeout { .. } => "keep-alive timeout",
            Self::KeepAliveMismatch { .. } => "keep-alive mismatch",
            Self::KeepAliveUnexpected { .. } => "unexpected keep-alive",
            Self::UnknownPacket { .. } => "unknown packet",
            Self::Protocol { .. } => "protocol error",
            Self::Shutdown => "server shutting down",
        }
    }
}

/// What one connection did before it returned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionOutcome {
    /// A status conversation (I0). `LoginNotSupported` is unreachable here.
    Status(StatusOutcome),
    /// The login succeeded; the play session ended with `end`.
    ///
    /// The `login ok …` line for this connection was already logged when
    /// `Login Success` was written; [`Self::summary`] reports the end only.
    Login {
        name: String,
        uuid: [u8; 16],
        end: SessionEnd,
    },
    /// The connection was refused with a `Disconnect` carrying `reason`.
    Refused {
        state: ConnectionState,
        reason: String,
    },
    /// The peer closed before completing the current state.
    Closed(ConnectionState),
}

/// The line written the instant `Login Success` is on the wire.
///
/// Kept apart from the session-end line so a long session still has a login
/// line, and so a test can wait for the login without waiting for the session
/// to end (see the module docs).
pub fn login_ok_line(name: &str, uuid: &[u8; 16]) -> String {
    format!("login ok name={name} uuid={}", format_uuid(uuid))
}

impl ConnectionOutcome {
    /// One log line. Names the identity for a login and the reason otherwise.
    ///
    /// For [`Self::Login`] this is the **session-end** line only: the login line
    /// was already written by [`log_in`] when `Login Success` went out.
    pub fn summary(&self) -> String {
        match self {
            Self::Status(StatusOutcome::Pinged { payload }) => {
                format!("status ping: pong {payload}")
            }
            Self::Status(StatusOutcome::ClosedWithoutPing) => {
                "status query: closed after the response".to_string()
            }
            Self::Status(StatusOutcome::LoginNotSupported) => {
                "status query: login requested (served on the login path)".to_string()
            }
            Self::Login { name, end, .. } => {
                format!("session end name={name} ended={}", end.as_str())
            }
            Self::Refused { state, reason } => format!("refused in {state}: {reason}"),
            Self::Closed(state) => format!("client closed in {state}"),
        }
    }
}

/// A protocol or IO failure that closes the connection. None of these panic;
/// the caller logs the error and the task ends.
#[derive(Debug, Error)]
pub enum ConnectionError {
    #[error("handshake failed: {0}")]
    Handshake(#[from] HandshakeError),
    #[error("status exchange failed: {0}")]
    Status(#[from] StatusError),
    #[error("login failed: {0}")]
    Login(#[from] LoginError),
    #[error("play packet failed: {0}")]
    Play(#[from] PlayError),
    #[error("frame failed: {0}")]
    Frame(#[from] FrameError),
    #[error("wire failed: {0}")]
    Wire(#[from] WireError),
    #[error("disconnect payload failed: {0}")]
    Disconnect(#[from] disconnect::DisconnectError),
    #[error("io failed: {0}")]
    Io(#[from] std::io::Error),
    #[error("no handshake within {0:?}")]
    HandshakeIdle(Duration),
}

/// One read in a stage that is not play. `Idle` and `Eof` are normal endings,
/// not errors.
enum Stage {
    Frame(Vec<u8>),
    Eof,
    Idle,
    Shutdown,
}

/// Reads one frame with an idle timeout and the shutdown watch.
///
/// The `select!` returns a value, so the read future's `&mut TcpStream` borrow
/// ends before the caller writes anything back.
async fn read_stage(
    stream: &mut TcpStream,
    cap: usize,
    compression: Option<i32>,
    idle: Duration,
    shutdown: &mut watch::Receiver<bool>,
) -> Result<Stage, ConnectionError> {
    let read = tokio::time::timeout(idle, frame::read_frame_compressed(stream, cap, compression));
    tokio::select! {
        biased;
        _ = shutdown.changed() => Ok(Stage::Shutdown),
        result = read => match result {
            Err(_) => Ok(Stage::Idle),
            Ok(Ok(payload)) => Ok(Stage::Frame(payload)),
            Ok(Err(FrameError::Truncated)) => Ok(Stage::Eof),
            Ok(Err(error)) => Err(ConnectionError::Frame(error)),
        }
    }
}

/// Serves one connection for its whole lifetime.
///
/// The stream is owned by this task; the outcome describes how it ended. A login
/// writes its `login ok` line here (at the moment `Login Success` goes out) and
/// its `session end` line through [`ConnectionOutcome::summary`] in the caller,
/// so no state is shared between the two.
pub async fn serve(
    mut stream: TcpStream,
    context: ConnectionContext,
    shutdown: watch::Receiver<bool>,
) -> Result<ConnectionOutcome, ConnectionError> {
    stream.set_nodelay(true).ok();

    // The handshake read deliberately does **not** watch the shutdown signal:
    // I0's drain contract keeps accepted-but-silent connections up to
    // `HANDSHAKE_IDLE_TIMEOUT`, which is what makes "a second SIGTERM during a
    // drain exits 2" deterministic (tests/binary_lifecycle.rs). Play and login
    // connections do watch it, so an established session is closed with a
    // `Disconnect` promptly instead of holding the drain.
    //
    // It *is* read with the handshake's own 4 KiB cap, not the 2 MiB frame cap:
    // a peer that announces a 2 MiB body is refused before the buffer is
    // allocated instead of reserving address space for the whole idle timeout
    // (PROBE-0001).
    let handshake = match tokio::time::timeout(
        HANDSHAKE_IDLE_TIMEOUT,
        frame::read_frame_compressed(&mut stream, MAX_HANDSHAKE_FRAME, None),
    )
    .await
    {
        Err(_) => return Err(ConnectionError::HandshakeIdle(HANDSHAKE_IDLE_TIMEOUT)),
        Ok(Err(FrameError::Truncated)) => {
            return Ok(ConnectionOutcome::Closed(ConnectionState::Handshaking))
        }
        Ok(Err(error)) => return Err(ConnectionError::Frame(error)),
        Ok(Ok(payload)) => Handshake::decode(&payload)?,
    };

    match handshake.next_state {
        NextState::Status => {
            let outcome =
                status::serve_after_handshake(stream, &handshake, Arc::clone(&context.status))
                    .await?;
            Ok(ConnectionOutcome::Status(outcome))
        }
        NextState::Login => log_in(stream, context, handshake, shutdown).await,
    }
}

/// The login exchange. Returns once the connection has entered play or been
/// refused with a reason.
async fn log_in(
    mut stream: TcpStream,
    context: ConnectionContext,
    handshake: Handshake,
    mut shutdown: watch::Receiver<bool>,
) -> Result<ConnectionOutcome, ConnectionError> {
    // The peer is used for the login line below only; a missing address must
    // not fail an otherwise healthy connection.
    let peer = stream
        .peer_addr()
        .map(|addr| addr.to_string())
        .unwrap_or_else(|_| "unknown peer".to_string());

    // Offline mode: no encryption, so a mismatched protocol is answered
    // immediately, before any login state is entered.
    if handshake.protocol != horizon_ui::PROTOCOL_VERSION {
        let reason = incompatible_reason(handshake.protocol);
        return Ok(refuse_login(&mut stream, reason).await);
    }

    let start = match read_stage(
        &mut stream,
        MAX_LOGIN_FRAME,
        None,
        LOGIN_IDLE_TIMEOUT,
        &mut shutdown,
    )
    .await?
    {
        Stage::Frame(payload) => match LoginStart::decode(&payload) {
            Ok(start) => start,
            Err(error) => {
                let reason = format!("Login failed: {error}");
                return Ok(refuse_login(&mut stream, reason).await);
            }
        },
        Stage::Eof => return Ok(ConnectionOutcome::Closed(ConnectionState::Login)),
        Stage::Shutdown => return Ok(ConnectionOutcome::Closed(ConnectionState::Login)),
        Stage::Idle => {
            let reason = format!("Login timed out after {LOGIN_IDLE_TIMEOUT:?}");
            return Ok(refuse_login(&mut stream, reason).await);
        }
    };

    // `Set Compression` is the last uncompressed packet; everything after it
    // (including play) uses the compressed wire format.
    let compression = context.compression;
    if let Some(threshold) = compression {
        frame::write_frame(&mut stream, &login::encode_set_compression(threshold)).await?;
    }
    let uuid = start.resolved_uuid();
    let success = login::encode_login_success(&uuid, &start.name)?;
    frame::write_frame_compressed(&mut stream, &success, compression).await?;

    // The login line is written now, with `Login Success` on the wire and before
    // the play loop starts. A play session can outlive any timeout, so logging
    // the login only at session end would hide every live session from the
    // operator log — and would make "the server noticed the close" indistinguishable
    // from "the keep-alive timer fired".
    logging::info(&format!("{peer}: {}", login_ok_line(&start.name, &uuid)));

    // Protocol 763: no `Login Acknowledged`. The client is in play as soon as it
    // has read `Login Success`, so the server enters play without reading
    // anything else in login. (764 added an ack with the configuration state;
    // waiting for it here would time out every 1.20.1 client.)
    let end = play_session(&mut stream, &context, compression, &mut shutdown).await?;
    Ok(ConnectionOutcome::Login {
        name: start.name,
        uuid,
        end,
    })
}

/// What woke the play loop.
#[derive(Debug)]
enum Wake {
    Frame(Result<Vec<u8>, FrameError>),
    Tick,
    Deadline,
    Shutdown,
}

/// Waits for `deadline`, or forever when nothing is outstanding.
async fn wait_until(deadline: Option<tokio::time::Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}

/// The play loop: keep-alive and disconnect only (I2 adds the world).
///
/// At most one keep-alive is outstanding: `Wake::Tick` sends a new one only when
/// `pending` is `None`, so the deadline (`sent + timeout`) is the hard bound on a
/// silent client and cannot slide forward on every tick.
async fn play_session(
    stream: &mut TcpStream,
    context: &ConnectionContext,
    compression: Option<i32>,
    shutdown: &mut watch::Receiver<bool>,
) -> Result<SessionEnd, ConnectionError> {
    let interval = context.keep_alive_interval;
    let timeout = context.keep_alive_timeout;
    let ids = context.ids;
    // First tick after one interval, not immediately.
    let mut ticker = tokio::time::interval_at(tokio::time::Instant::now() + interval, interval);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut next_keep_alive: i64 = 1;
    let mut pending: Option<(i64, tokio::time::Instant)> = None;

    loop {
        let deadline = pending.map(|(_, sent)| sent + timeout);
        let wake = tokio::select! {
            biased;
            _ = shutdown.changed() => Wake::Shutdown,
            frame = frame::read_frame_compressed(stream, MAX_PLAY_FRAME, compression) => Wake::Frame(frame),
            _ = ticker.tick() => Wake::Tick,
            _ = wait_until(deadline), if deadline.is_some() => Wake::Deadline,
        };

        match wake {
            Wake::Shutdown => {
                send_play_disconnect(stream, ids.disconnect, "Server shutting down", compression)
                    .await;
                return Ok(SessionEnd::Shutdown);
            }
            Wake::Deadline => {
                let id = pending.map(|(id, _)| id).unwrap_or_default();
                let reason = format!("Timed out: no keep-alive reply within {timeout:?}");
                send_play_disconnect(stream, ids.disconnect, &reason, compression).await;
                return Ok(SessionEnd::KeepAliveTimeout { id });
            }
            Wake::Tick => {
                if pending.is_none() {
                    let id = next_keep_alive;
                    next_keep_alive = next_keep_alive.saturating_add(1);
                    let payload = play::encode_keep_alive(ids.keep_alive, id);
                    frame::write_frame_compressed(stream, &payload, compression).await?;
                    pending = Some((id, tokio::time::Instant::now()));
                }
            }
            Wake::Frame(Ok(payload)) => {
                match play::decode_keep_alive(ids.keep_alive_response, &payload) {
                    Ok(got) => match pending {
                        None => {
                            let reason = format!("Unexpected keep-alive {got}: none outstanding");
                            send_play_disconnect(stream, ids.disconnect, &reason, compression)
                                .await;
                            return Ok(SessionEnd::KeepAliveUnexpected { id: got });
                        }
                        Some((expected, _)) if expected != got => {
                            let reason =
                                format!("Keep-alive mismatch: expected {expected}, got {got}");
                            send_play_disconnect(stream, ids.disconnect, &reason, compression)
                                .await;
                            return Ok(SessionEnd::KeepAliveMismatch { expected, got });
                        }
                        Some(_) => pending = None,
                    },
                    Err(PlayError::UnknownPacketId { id, .. }) => {
                        let reason =
                            format!("Unexpected packet {id} in play (I1 accepts keep-alive only)");
                        send_play_disconnect(stream, ids.disconnect, &reason, compression).await;
                        return Ok(SessionEnd::UnknownPacket { id });
                    }
                    Err(error) => {
                        let reason = format!("Protocol error: {error}");
                        send_play_disconnect(stream, ids.disconnect, &reason, compression).await;
                        return Ok(SessionEnd::Protocol { reason });
                    }
                }
            }
            Wake::Frame(Err(FrameError::Truncated)) => return Ok(SessionEnd::ClientClosed),
            Wake::Frame(Err(error)) => {
                let reason = format!("Protocol error: {error}");
                send_play_disconnect(stream, ids.disconnect, &reason, compression).await;
                return Ok(SessionEnd::Protocol { reason });
            }
        }
    }
}

/// The reason a client with the wrong protocol version is shown.
fn incompatible_reason(protocol: i32) -> String {
    format!(
        "Incompatible client: this server runs Minecraft 1.20.1 (protocol {}); you sent protocol {protocol}",
        horizon_ui::PROTOCOL_VERSION
    )
}

/// Sends a login `Disconnect` with `reason` (best effort) and reports the
/// refusal. A write error means the peer is already gone, which is fine.
async fn refuse_login(stream: &mut TcpStream, reason: String) -> ConnectionOutcome {
    if let Ok(payload) = login::encode_disconnect(&reason) {
        let _ = frame::write_frame(stream, &payload).await;
    }
    ConnectionOutcome::Refused {
        state: ConnectionState::Login,
        reason,
    }
}

/// Sends a play `Disconnect` with `reason` (best effort).
async fn send_play_disconnect(
    stream: &mut TcpStream,
    id: ClientboundId,
    reason: &str,
    compression: Option<i32>,
) {
    if let Ok(payload) = disconnect::encode(id, reason) {
        let _ = frame::write_frame_compressed(stream, &payload, compression).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn play_ids_come_from_the_ui_table() {
        let ids = PlayIds::protocol_763();
        assert_eq!(ids.keep_alive, ClientboundId(clientbound::KEEP_ALIVE));
        assert_eq!(
            ids.keep_alive_response,
            ServerboundId(serverbound::KEEP_ALIVE)
        );
        assert_eq!(ids.disconnect, ClientboundId(clientbound::DISCONNECT));
        // The two directions must not share a number, and the play disconnect
        // must not be the login disconnect (763 keeps them in different states).
        assert_ne!(ids.keep_alive.0, ids.keep_alive_response.0);
        assert_ne!(
            ids.disconnect.0,
            crate::net::state::login::DISCONNECT.0,
            "play and login disconnect ids are state-scoped"
        );
    }

    #[test]
    fn the_protocol_mismatch_reason_names_both_versions() {
        let reason = incompatible_reason(762);
        assert!(reason.contains("763"), "{reason}");
        assert!(reason.contains("762"), "{reason}");
        assert!(reason.contains("1.20.1"), "{reason}");
    }

    #[test]
    fn a_login_logs_its_login_line_and_its_end_line_separately() {
        let uuid = [0x56; 16];
        let login = login_ok_line("Steve", &uuid);
        assert_eq!(
            login,
            "login ok name=Steve uuid=56565656-5656-5656-5656-565656565656"
        );
        assert!(
            !login.contains("ended="),
            "the login line carries no end reason: {login}"
        );

        // The end line must not repeat the login, and the login must not wait for
        // the end: that split is what lets a test distinguish EOF from a timer.
        let outcome = ConnectionOutcome::Login {
            name: "Steve".to_string(),
            uuid,
            end: SessionEnd::KeepAliveTimeout { id: 3 },
        };
        let end = outcome.summary();
        assert!(end.starts_with("session end name=Steve"), "{end}");
        assert!(end.ends_with("ended=keep-alive timeout"), "{end}");
        assert!(
            !end.contains("login ok") && !end.contains("uuid="),
            "the login line belongs to the moment `Login Success` is written: {end}"
        );

        let refused = ConnectionOutcome::Refused {
            state: ConnectionState::Login,
            reason: "Login failed: name".to_string(),
        };
        assert!(refused.summary().starts_with("refused in login:"));

        assert_eq!(
            SessionEnd::ClientClosed.as_str(),
            "client closed",
            "clean close is not an error"
        );
        assert_eq!(SessionEnd::Shutdown.as_str(), "server shutting down");
    }
}
