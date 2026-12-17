//! Per-connection state machine (I1 + I2b): `handshaking` → `status` or
//! `login` → `play` → world bootstrap → keep-alive.
//!
//! One task per accepted connection (ADR-0001 §2). The task owns the socket for
//! its whole life, so nothing else can write to it and no lock is taken anywhere
//! in this module: the only shared values are `Arc<StatusInfo>` (immutable) and,
//! once a region adapter exists, a bounded `mpsc` sender into the play loop.
//!
//! Sequence:
//!
//! 1. `handshaking`: read the handshake. A protocol other than 763 on the login
//!    path is answered with a login `Disconnect` that names both versions and
//!    the connection closes — no panic, no half-open state.
//! 2. `status`: delegated to [`crate::net::status`] (I0, unchanged).
//! 3. `login`: `Login Start` → `Set Compression` (when enabled) → `Login
//!    Success`, then straight into play — protocol 763 has no login
//!    acknowledgement.
//! 4. `play` **bootstrap** (I2b): `Join Game`, `Set Center Chunk`,
//!    `Synchronize Player Position` and one `Chunk Data and Update Light` for the
//!    deterministic fixture column are enqueued into the connection's
//!    [`OutboundQueue`] and then drained — enqueue-then-drain, so I2b streams
//!    through the same path a future region adapter will use instead of doing a
//!    one-shot write. The chunk is encoded with the vanilla 763 block-state ids
//!    ([`crate::world::vanilla`]).
//! 5. `play` loop: keep-alive stays exactly as I1 built it (at most one
//!    outstanding, deadline = sent + timeout, a silent client is disconnected
//!    `keep_alive_timeout` after the first unanswered keep-alive) and the client's
//!    `Confirm Teleportation` is accepted. Any other serverbound id is an
//!    unknown play packet and the disconnect reason names it.
//!
//! Play-state packet ids are read from the UI crate's table ([`PlayIds`]);
//! login-state ids come from [`crate::net::state::login`]. Control packets
//! (keep-alive, disconnect) are written directly, so a full data queue can never
//! silence the liveness check; world/data packets go through the queue, whose
//! depth is bounded and whose overflow ends the session with a reason
//! ([`SessionEnd::OutboundOverflow`]).
//!
//! A successful login writes **two** log lines, at the two moments they
//! describe: `login ok …` goes out as soon as `Login Success` is on the wire,
//! and `session end … ended=<reason>` when the play loop returns. They are
//! separate on purpose — a play session can outlive any timeout, so a login
//! line that only appears at session end is unusable both for operators and for
//! a test that wants to prove the server noticed a close rather than a timer
//! (`tests/binary_login.rs`).

use crate::config::ServerConfig;
use crate::inventory::{self, ItemRegistry, OpenContainer, PlayerInventory};
use crate::logging;
use crate::net::compression;
use crate::net::disconnect;
use crate::net::frame::{self, FrameError};
use crate::net::handshake::{Handshake, HandshakeError, NextState, MAX_HANDSHAKE_FRAME};
use crate::net::join;
use crate::net::login::{self, LoginError, LoginStart, LOGIN_IDLE_TIMEOUT, MAX_LOGIN_FRAME};
use crate::net::outbound::{Outbound, OutboundError, OutboundQueue};
use crate::net::play::{self, PlayError, ServerboundPlay, MAX_PLAY_FRAME};
use crate::net::state::{ClientboundId, ConnectionState, ServerboundId};
use crate::net::status::{self, StatusError, StatusInfo, StatusOutcome};
use crate::net::uuid::format_uuid;
use crate::world::store::{ChunkStore, ChunkStoreError};
use crate::world::{fixture, palette::PalettePolicy, vanilla, WorldError};
use horizon_core::wire::{VarInt, WireError};
use horizon_core::BlockPos;
use horizon_ui::{clientbound, serverbound, ClickOutcome, ClickWindow, ContainerPacket};
use std::sync::Arc;
use std::time::Duration;
use thiserror::Error;
use tokio::net::TcpStream;
use tokio::sync::{mpsc, watch};

/// Idle timeout for the very first frame (the handshake).
pub const HANDSHAKE_IDLE_TIMEOUT: Duration = Duration::from_secs(5);

/// Play-state packet ids the connection layer uses, read from the UI crate's
/// single id table (ADR-0001 §2). No numeric id is written down here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayIds {
    pub keep_alive: ClientboundId,
    pub keep_alive_response: ServerboundId,
    pub disconnect: ClientboundId,
    /// First play packet: the registry/dimension codec and the player identity.
    pub join_game: ClientboundId,
    /// Which chunk the client's view is centred on.
    pub center_chunk: ClientboundId,
    /// The spawn teleport, completed by [`Self::confirm_teleportation`].
    pub player_position: ClientboundId,
    /// `Chunk Data and Update Light` for the fixture column.
    pub chunk_data: ClientboundId,
    /// The client's echo of [`Self::player_position`].
    pub confirm_teleportation: ServerboundId,
}

impl PlayIds {
    pub fn protocol_763() -> Self {
        Self {
            keep_alive: ClientboundId(clientbound::KEEP_ALIVE),
            keep_alive_response: ServerboundId(serverbound::KEEP_ALIVE),
            disconnect: ClientboundId(clientbound::DISCONNECT),
            join_game: ClientboundId(clientbound::JOIN_GAME),
            center_chunk: ClientboundId(clientbound::SET_CENTER_CHUNK),
            player_position: ClientboundId(clientbound::PLAYER_POSITION),
            chunk_data: ClientboundId(clientbound::CHUNK_DATA),
            confirm_teleportation: ServerboundId(serverbound::CONFIRM_TELEPORTATION),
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
    /// `[server].max_players`, announced in Join Game.
    max_players: i32,
    /// Depth of this connection's outbound queue.
    outbound_depth: usize,
    /// Owned world adapter; production joins always read the persisted store.
    world: Arc<ChunkStore>,
}

impl ConnectionContext {
    pub fn from_config(config: &ServerConfig, status: Arc<StatusInfo>) -> Self {
        Self::from_config_with_world(config, status, Arc::new(ChunkStore::fixture_in_memory()))
    }

    pub fn from_config_with_world(
        config: &ServerConfig,
        status: Arc<StatusInfo>,
        world: Arc<ChunkStore>,
    ) -> Self {
        Self {
            status,
            compression: compression::mode(config.compression_threshold),
            keep_alive_interval: config.keep_alive_interval,
            keep_alive_timeout: config.keep_alive_timeout,
            ids: PlayIds::protocol_763(),
            max_players: i32::try_from(config.max_players).unwrap_or(i32::MAX),
            outbound_depth: OutboundQueue::DEFAULT_DEPTH,
            world,
        }
    }

    /// Overrides the outbound queue depth.
    ///
    /// Production always uses [`OutboundQueue::DEFAULT_DEPTH`]; tests use a tiny
    /// depth to prove that a full queue ends the session instead of growing.
    pub fn with_outbound_depth(mut self, depth: usize) -> Self {
        self.outbound_depth = depth;
        self
    }

    /// The outbound queue depth this context was built with.
    pub fn outbound_depth(&self) -> usize {
        self.outbound_depth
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
    /// The client confirmed a teleport id the server did not send next.
    TeleportMismatch { expected: i32, got: i32 },
    /// A teleport confirmation arrived with no teleport outstanding.
    TeleportUnexpected { id: i32 },
    /// The outbound queue refused a packet: the session closes instead of
    /// buffering without bound.
    OutboundOverflow { id: i32 },
    /// A packet arrived that play does not accept.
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
            Self::TeleportMismatch { .. } => "teleport id mismatch",
            Self::TeleportUnexpected { .. } => "unexpected teleport confirmation",
            Self::OutboundOverflow { .. } => "outbound queue overflow",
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
    #[error("world payload failed: {0}")]
    World(#[from] WorldError),
    #[error("chunk store failed: {0}")]
    ChunkStore(#[from] ChunkStoreError),
    #[error("container handling failed: {0}")]
    Container(String),
    #[error("outbound queue refused a container packet: {0}")]
    Outbound(#[from] OutboundError),
    #[error("chunk column {x}/{z} is not present in region {region}")]
    MissingChunkColumn {
        region: horizon_core::RegionId,
        x: i32,
        z: i32,
    },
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
    let end = play_session(&mut stream, &context, compression, &mut shutdown, None).await?;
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
    /// A packet arrived on the connection's ingress channel (a region adapter).
    Outbound(Outbound),
    /// Every ingress sender is gone; stop selecting on the channel.
    IngressClosed,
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

/// Waits for one ingress packet; never resolves when no adapter sender was
/// handed to this session, so the select arm stays quiet.
async fn receive(ingress: &mut Option<mpsc::Receiver<Outbound>>) -> Option<Outbound> {
    match ingress {
        Some(receiver) => receiver.recv().await,
        None => std::future::pending().await,
    }
}

/// The packets the I2b play handshake enqueues, in wire order: Join Game, the
/// centre chunk, the spawn teleport, then the fixture column.
///
/// Built **before** anything is queued so a registry/mapping/encode failure is a
/// `Disconnect` carrying a reason rather than a half-sent world.
fn bootstrap_packets(context: &ConnectionContext) -> Result<Vec<Outbound>, ConnectionError> {
    let ids = context.ids;
    let join = join::JoinGame::server(context.max_players);
    let join_body = join::encode_join_game_body(&join)?;
    // Client-facing copy only: the world keeps Horizon ids (I2a goldens), while
    // this stream uses the smallest legal containers for translated vanilla ids.
    let policies = vec![PalettePolicy::Auto; fixture::layout().section_count()];
    let column = context
        .world
        .get(
            horizon_core::RegionId(0),
            fixture::TEST_CHUNK_X,
            fixture::TEST_CHUNK_Z,
        )?
        .ok_or(ConnectionError::MissingChunkColumn {
            region: horizon_core::RegionId(0),
            x: fixture::TEST_CHUNK_X,
            z: fixture::TEST_CHUNK_Z,
        })?;
    let chunk_body = vanilla::encode_client_chunk_body(&column, &policies)?;
    Ok(vec![
        Outbound::new(ids.join_game, join_body),
        Outbound::new(
            ids.center_chunk,
            join::encode_set_center_chunk_body(fixture::TEST_CHUNK_X, fixture::TEST_CHUNK_Z),
        ),
        Outbound::new(
            ids.player_position,
            join::encode_player_position_body(&join::PlayerPosition::spawn()),
        ),
        Outbound::new(ids.chunk_data, chunk_body),
    ])
}

/// Writes every queued packet, oldest first.
///
/// Called from the loop's top level only, never from inside a `select!` arm: the
/// read future borrows the stream, and this task is the queue's only owner.
async fn drain_outbound(
    queue: &mut OutboundQueue,
    stream: &mut TcpStream,
    compression: Option<i32>,
) -> Result<(), ConnectionError> {
    while let Some(packet) = queue.pop() {
        let payload = packet.encode();
        frame::write_frame_compressed(stream, &payload, compression).await?;
    }
    Ok(())
}

/// The id of the packet a refusal named, for the session-end record.
fn refused_packet_id(error: OutboundError) -> i32 {
    match error {
        OutboundError::Full { id, .. } | OutboundError::TooLarge { id, .. } => id,
        OutboundError::Closed => 0,
    }
}

/// The play loop: world bootstrap, keep-alive, teleport confirmation and the
/// per-connection outbound queue.
///
/// `ingress` is the receiving half of a channel a region adapter (I3+) holds the
/// sender of; `serve` passes `None` until an adapter owns one, and the tests pass
/// a channel to prove the path. Control packets (keep-alive, disconnect) are
/// written directly; world/data packets go through the queue.
///
/// At most one keep-alive is outstanding: `Wake::Tick` sends a new one only when
/// `pending` is `None`, so the deadline (`sent + timeout`) is the hard bound on a
/// silent client and cannot slide forward on every tick.
pub async fn play_session(
    stream: &mut TcpStream,
    context: &ConnectionContext,
    compression: Option<i32>,
    shutdown: &mut watch::Receiver<bool>,
    ingress: Option<mpsc::Receiver<Outbound>>,
) -> Result<SessionEnd, ConnectionError> {
    let interval = context.keep_alive_interval;
    let timeout = context.keep_alive_timeout;
    let ids = context.ids;
    // First tick after one interval, not immediately.
    let mut ticker = tokio::time::interval_at(tokio::time::Instant::now() + interval, interval);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut next_keep_alive: i64 = 1;
    let mut pending: Option<(i64, tokio::time::Instant)> = None;
    // The bootstrap teleport is outstanding until the client confirms it.
    let mut outstanding_teleport: Option<i32> = Some(join::TELEPORT_ID);
    let mut queue = OutboundQueue::with_capacity(context.outbound_depth);
    let mut ingress = ingress;
    let mut ingress_open = ingress.is_some();
    // Player state is owned by this connection task; no other connection can
    // observe or mutate it.
    let mut inventory = PlayerInventory::empty();
    let mut open_container: Option<OpenContainer> = None;
    let mut next_window_id = 1i32;

    // I2b handshake: enqueue the whole bootstrap, then drain. The socket write
    // order is the queue order, and the same path carries every later update.
    let bootstrap = match bootstrap_packets(context) {
        Ok(packets) => packets,
        Err(error) => {
            let reason = format!("Server could not build the world payload: {error}");
            send_play_disconnect(stream, ids.disconnect, &reason, compression).await;
            return Ok(SessionEnd::Protocol { reason });
        }
    };
    for packet in bootstrap {
        if let Err(error) = queue.push(packet) {
            // Flush what still fits, then say why; the queue never grows.
            drain_outbound(&mut queue, stream, compression).await?;
            let reason = format!("Outbound queue refused a packet: {error}");
            send_play_disconnect(stream, ids.disconnect, &reason, compression).await;
            return Ok(SessionEnd::OutboundOverflow {
                id: refused_packet_id(error),
            });
        }
    }
    drain_outbound(&mut queue, stream, compression).await?;

    loop {
        // Anything queued since the last wake goes out here, at the loop's top
        // level: no select arm writes while the read future holds the stream.
        drain_outbound(&mut queue, stream, compression).await?;

        let deadline = pending.map(|(_, sent)| sent + timeout);
        let wake = tokio::select! {
            biased;
            _ = shutdown.changed() => Wake::Shutdown,
            frame = frame::read_frame_compressed(stream, MAX_PLAY_FRAME, compression) => Wake::Frame(frame),
            packet = receive(&mut ingress), if ingress_open => match packet {
                Some(packet) => Wake::Outbound(packet),
                None => Wake::IngressClosed,
            },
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
            Wake::Outbound(packet) => {
                if let Err(error) = queue.push(packet) {
                    drain_outbound(&mut queue, stream, compression).await?;
                    let reason = format!("Outbound queue refused a packet: {error}");
                    send_play_disconnect(stream, ids.disconnect, &reason, compression).await;
                    return Ok(SessionEnd::OutboundOverflow {
                        id: refused_packet_id(error),
                    });
                }
            }
            Wake::IngressClosed => ingress_open = false,
            Wake::Frame(Ok(payload)) => {
                let (packet, id_len) = match VarInt::read_from(&payload) {
                    Ok((packet, used)) => (packet.value(), used),
                    Err(error) => {
                        let reason = format!("Protocol error: {error}");
                        send_play_disconnect(stream, ids.disconnect, &reason, compression).await;
                        return Ok(SessionEnd::Protocol { reason });
                    }
                };
                if packet == serverbound::USE_ITEM_ON {
                    match decode_use_item_on(&payload[id_len..]) {
                        Ok(position) => {
                            if let Some(container) =
                                open_container_at(context, position, &inventory, next_window_id, 0)?
                            {
                                next_window_id = if next_window_id >= 100 {
                                    1
                                } else {
                                    next_window_id + 1
                                };
                                let open = container.title_packet();
                                queue.push(Outbound::new(ClientboundId(open.id), open.body))?;
                                let contents = container.contents_packet();
                                queue.push(Outbound::new(
                                    ClientboundId(contents.id),
                                    contents.body,
                                ))?;
                                open_container = Some(container);
                            }
                        }
                        Err(error) => {
                            let reason = format!("Malformed Use Item On: {error}");
                            send_play_disconnect(stream, ids.disconnect, &reason, compression)
                                .await;
                            return Ok(SessionEnd::Protocol { reason });
                        }
                    }
                    continue;
                }
                if packet == serverbound::CLICK_CONTAINER {
                    let click = match ClickWindow::decode_payload(&payload[id_len..], &ItemRegistry)
                    {
                        Ok(click) => click,
                        Err(error) => {
                            let reason = format!("Malformed Click Container: {error}");
                            send_play_disconnect(stream, ids.disconnect, &reason, compression)
                                .await;
                            return Ok(SessionEnd::Protocol { reason });
                        }
                    };
                    let mut close_window = false;
                    if let Some(window) = open_container.as_mut() {
                        let mut candidate_window = window.clone();
                        let mut candidate_inventory = inventory.clone();
                        let result = candidate_window.click(&click, &mut candidate_inventory);
                        match result {
                            Ok(update) => {
                                let outcome = update.outcome;
                                if let ClickOutcome::Rejected(reason) = &outcome {
                                    logging::info(&format!("container click rejected: {reason:?}"));
                                }
                                if update.container_changed {
                                    let expected = window.persisted_data.clone();
                                    let entity =
                                        inventory::to_chunk_entity(&candidate_window.entity)
                                            .map_err(ConnectionError::Container)?;
                                    match context.world.set_block_entity(
                                        candidate_window.region,
                                        candidate_window.chunk,
                                        expected,
                                        entity,
                                    ) {
                                        Ok(()) => {
                                            candidate_window.persisted_data =
                                                candidate_window.entity.to_nbt().tag;
                                        }
                                        Err(ChunkStoreError::EntityConflict) => {
                                            let next_state_id =
                                                window.session.state_id.saturating_add(1);
                                            let mut refreshed = open_container_at(
                                                context,
                                                window.position(),
                                                &inventory,
                                                window.session.window_id,
                                                next_state_id,
                                            )?
                                            .ok_or_else(|| {
                                                ConnectionError::Container(
                                                    "container disappeared during click".into(),
                                                )
                                            })?;
                                            refreshed.cursor = window.cursor.clone();
                                            let resync = ClickOutcome::Resync {
                                                new_state_id: next_state_id,
                                            };
                                            let refresh_update = refreshed
                                                .menu
                                                .apply_click(
                                                    &resync,
                                                    &ItemRegistry,
                                                    refreshed.cursor.as_ref(),
                                                )
                                                .map_err(|error| {
                                                    ConnectionError::Container(error.to_string())
                                                })?;
                                            refreshed.menu = refresh_update.window;
                                            refreshed.session.state_id = next_state_id;
                                            *window = refreshed;
                                            queue_container_packets(
                                                &mut queue,
                                                refresh_update.packets,
                                            )?;
                                            continue;
                                        }
                                        Err(error) => return Err(error.into()),
                                    }
                                    *window = candidate_window;
                                    inventory = candidate_inventory;
                                } else if matches!(outcome, ClickOutcome::Resync { .. }) {
                                    *window = candidate_window;
                                } else if matches!(outcome, ClickOutcome::Closed) {
                                    close_window = true;
                                }
                                if matches!(outcome, ClickOutcome::Rejected(_))
                                    && !update.packets.is_empty()
                                {
                                    return Err(ConnectionError::Container(
                                        "rejected click produced client-visible updates".into(),
                                    ));
                                }
                                queue_container_packets(&mut queue, update.packets)?;
                            }
                            Err(reason) => {
                                let reason = format!("Container click rejected safely: {reason}");
                                send_play_disconnect(stream, ids.disconnect, &reason, compression)
                                    .await;
                                return Ok(SessionEnd::Protocol { reason });
                            }
                        }
                    }
                    if close_window {
                        open_container = None;
                    }
                    continue;
                }
                if packet == serverbound::CLOSE_CONTAINER {
                    if payload.len() != id_len + 1 {
                        let reason =
                            "Malformed Close Container: expected one window id byte".to_string();
                        send_play_disconnect(stream, ids.disconnect, &reason, compression).await;
                        return Ok(SessionEnd::Protocol { reason });
                    }
                    if open_container
                        .as_ref()
                        .is_some_and(|window| payload[id_len] == window.session.window_id as u8)
                    {
                        // Every accepted container mutation has already been
                        // committed to the region owner; close drops only the
                        // connection-local snapshot.
                        open_container = None;
                    }
                    continue;
                }
                match play::decode_serverbound(
                    ids.keep_alive_response,
                    ids.confirm_teleportation,
                    &payload,
                ) {
                    Ok(ServerboundPlay::KeepAlive(got)) => match pending {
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
                    Ok(ServerboundPlay::ConfirmTeleportation(got)) => match outstanding_teleport {
                        None => {
                            let reason =
                                format!("Unexpected teleport confirmation {got}: none outstanding");
                            send_play_disconnect(stream, ids.disconnect, &reason, compression)
                                .await;
                            return Ok(SessionEnd::TeleportUnexpected { id: got });
                        }
                        Some(expected) if expected != got => {
                            let reason =
                                format!("Teleport id mismatch: expected {expected}, got {got}");
                            send_play_disconnect(stream, ids.disconnect, &reason, compression)
                                .await;
                            return Ok(SessionEnd::TeleportMismatch { expected, got });
                        }
                        Some(_) => outstanding_teleport = None,
                    },
                    Err(PlayError::UnknownPacketId { id, .. }) => {
                        let reason = format!(
                            "Unexpected packet {id} in play (accepting keep-alive and confirm \
                             teleportation only)"
                        );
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

fn decode_use_item_on(body: &[u8]) -> Result<BlockPos, String> {
    let (hand, hand_len) = VarInt::read_from(body).map_err(|error| error.to_string())?;
    if !(0..=1).contains(&hand.value()) {
        return Err(format!("invalid hand {}", hand.value()));
    }
    let pos_end = hand_len
        .checked_add(8)
        .ok_or_else(|| "position length overflow".to_string())?;
    let pos_bytes = body
        .get(hand_len..pos_end)
        .ok_or_else(|| "truncated block position".to_string())?;
    let packed = i64::from_be_bytes(
        pos_bytes
            .try_into()
            .map_err(|_| "truncated block position".to_string())?,
    );
    let x = (packed >> 38) as i32;
    let y_raw = (packed & 0x0fff) as i32;
    let y = if y_raw & 0x0800 != 0 {
        y_raw - 0x1000
    } else {
        y_raw
    };
    let z = ((packed << 26) >> 38) as i32;
    let (face, face_len) =
        VarInt::read_from(&body[pos_end..]).map_err(|error| error.to_string())?;
    if !(0..=5).contains(&face.value()) {
        return Err(format!("invalid block face {}", face.value()));
    }
    let cursor_start = pos_end + face_len;
    let fixed_end = cursor_start
        .checked_add(13)
        .ok_or_else(|| "cursor length overflow".to_string())?;
    let fixed = body
        .get(cursor_start..fixed_end)
        .ok_or_else(|| "truncated block cursor fields".to_string())?;
    if fixed[12] > 1 {
        return Err("inside-block is not a boolean".into());
    }
    let sequence_start = fixed_end;
    let (_, sequence_len) =
        VarInt::read_from(&body[sequence_start..]).map_err(|error| error.to_string())?;
    if sequence_start + sequence_len != body.len() {
        return Err("trailing bytes after Use Item On".into());
    }
    Ok(BlockPos::new(x, y, z))
}

fn open_container_at(
    context: &ConnectionContext,
    position: BlockPos,
    inventory: &PlayerInventory,
    window_id: i32,
    state_id: i32,
) -> Result<Option<OpenContainer>, ConnectionError> {
    let chunk = (position.x.div_euclid(16), position.z.div_euclid(16));
    let column = match context
        .world
        .get(horizon_core::RegionId(0), chunk.0, chunk.1)
    {
        Ok(Some(column)) => column,
        Ok(None) | Err(ChunkStoreError::MissingRegion(_)) => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let Some(raw) = column.block_entities().iter().find(|entity| {
        entity.x() == position.x.rem_euclid(16) as u8
            && entity.z() == position.z.rem_euclid(16) as u8
            && i32::from(entity.y) == position.y
    }) else {
        return Ok(None);
    };
    let entity = inventory::from_chunk_entity(raw).map_err(ConnectionError::Container)?;
    if !OpenContainer::can_open(&entity) {
        return Ok(None);
    }
    let mut opened = OpenContainer::new(
        entity,
        horizon_core::RegionId(0),
        inventory,
        window_id,
        state_id,
    )
    .map_err(ConnectionError::Container)?;
    opened.persisted_data = raw.data.clone();
    opened.chunk = chunk;
    Ok(Some(opened))
}

fn queue_container_packets(
    queue: &mut OutboundQueue,
    packets: Vec<ContainerPacket>,
) -> Result<(), ConnectionError> {
    for packet in packets {
        queue.push(Outbound::new(ClientboundId(packet.id), packet.body))?;
    }
    Ok(())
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
        assert_eq!(ids.join_game, ClientboundId(clientbound::JOIN_GAME));
        assert_eq!(
            ids.center_chunk,
            ClientboundId(clientbound::SET_CENTER_CHUNK)
        );
        assert_eq!(
            ids.player_position,
            ClientboundId(clientbound::PLAYER_POSITION)
        );
        assert_eq!(ids.chunk_data, ClientboundId(clientbound::CHUNK_DATA));
        assert_eq!(
            ids.confirm_teleportation,
            ServerboundId(serverbound::CONFIRM_TELEPORTATION)
        );
        // The two directions must not share a number, and the play disconnect
        // must not be the login disconnect (763 keeps them in different states).
        assert_ne!(ids.keep_alive.0, ids.keep_alive_response.0);
        assert_ne!(
            ids.disconnect.0,
            crate::net::state::login::DISCONNECT.0,
            "play and login disconnect ids are state-scoped"
        );
    }

    /// A context built without a config file: unit tests of the play loop and of
    /// the bootstrap do not need a loaded ruleset.
    fn test_context(outbound_depth: usize) -> ConnectionContext {
        ConnectionContext {
            status: Arc::new(StatusInfo {
                version_name: "1.20.1".to_string(),
                protocol: horizon_ui::PROTOCOL_VERSION,
                max_players: 20,
                online: 0,
                motd: "Horizon unit test".to_string(),
            }),
            compression: None,
            keep_alive_interval: Duration::from_secs(1),
            keep_alive_timeout: Duration::from_secs(2),
            ids: PlayIds::protocol_763(),
            max_players: 20,
            outbound_depth,
            world: Arc::new(ChunkStore::fixture_in_memory()),
        }
    }

    #[test]
    fn the_bootstrap_is_join_center_position_chunk_in_wire_order() {
        let context = test_context(OutboundQueue::DEFAULT_DEPTH);
        let packets = bootstrap_packets(&context).expect("the fixture column encodes for a client");
        let ids: Vec<i32> = packets.iter().map(|packet| packet.id).collect();
        assert_eq!(
            ids,
            vec![
                clientbound::JOIN_GAME,
                clientbound::SET_CENTER_CHUNK,
                clientbound::PLAYER_POSITION,
                clientbound::CHUNK_DATA,
            ],
            "Join Game first, then the centre chunk, the teleport and the column"
        );
        // The chunk body is the mapped fixture column, not an empty world: 24
        // sections (three populated), heightmaps NBT and the light arrays.
        assert_eq!(
            packets[3].body.len(),
            11_783,
            "the fixture column's Chunk Data body (11 784 with its one-byte id)"
        );
    }

    #[test]
    fn a_queue_too_small_for_the_bootstrap_refuses_instead_of_growing() {
        let context = test_context(2);
        let packets = bootstrap_packets(&context).expect("the fixture column encodes for a client");
        let mut queue = OutboundQueue::with_capacity(context.outbound_depth());
        let mut refused = None;
        for packet in packets {
            if let Err(error) = queue.push(packet) {
                refused = Some(error);
                break;
            }
        }
        assert_eq!(
            refused,
            Some(OutboundError::Full {
                id: clientbound::PLAYER_POSITION,
                depth: 2
            }),
            "the third bootstrap packet is refused"
        );
        assert_eq!(queue.len(), 2, "the queue stopped at its depth");
        assert_eq!(context.outbound_depth(), 2);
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
