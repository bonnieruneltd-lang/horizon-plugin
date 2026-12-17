//! Server runtime: bind, region set, accept loop, graceful shutdown
//! (ADR-0001 §2/§4).
//!
//! `main` builds the tokio multi-thread runtime **after** the config validates
//! and then calls [`Server::bind`] + [`Server::run`]. One task per accepted TCP
//! connection does socket IO only; the region set is one actor task per
//! `RegionId`. No global mutable world state: `Server` owns the listener and the
//! set, the actors own their queues.

use crate::config::ServerConfig;
use crate::logging;
use crate::net::connection::{self, ConnectionContext, ConnectionOutcome};
use crate::net::status::StatusInfo;
use crate::region::{RegionReport, RegionSet};
use crate::shutdown::{self, SignalEvent, FORCED_EXIT_CODE};
use crate::world::store::{ChunkStore, ChunkStoreError};
use horizon_persistence::{SaveReport, SaveTimer};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use thiserror::Error;
use tokio::net::TcpListener;
use tokio::sync::{watch, Semaphore};
use tokio::task::JoinSet;

#[derive(Debug, Error)]
pub enum ServerError {
    #[error("bind {addr} failed: {source}")]
    Bind {
        addr: SocketAddr,
        source: std::io::Error,
    },
    #[error("region set failed: {0}")]
    Region(String),
    #[error("task join failed: {0}")]
    Join(String),
    #[error("chunk store startup failed: {0}")]
    ChunkStore(#[from] ChunkStoreError),
    #[error("region save failed: {0}")]
    Save(String),
}

/// What a graceful shutdown accomplished. Logged by `main` and asserted by the
/// integration tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShutdownReport {
    pub connections_accepted: u64,
    pub connections_drained: usize,
    pub connections_aborted: usize,
    pub regions: Vec<RegionReport>,
    pub save_hook_runs: u32,
    pub elapsed: Duration,
}

impl ShutdownReport {
    /// Total region tasks executed during the drain.
    pub fn drained_tasks(&self) -> usize {
        self.regions.iter().map(|report| report.drained_tasks).sum()
    }

    /// One-line summary for the shutdown log. `uptime_ms` is measured from the
    /// start of `serve`, not from the signal, so it cannot be mistaken for the
    /// drain duration.
    pub fn summary(&self) -> String {
        format!(
            "shutdown complete accepted={} drained={} aborted={} regions={} drained_tasks={} \
             save_hook_runs={} uptime_ms={}",
            self.connections_accepted,
            self.connections_drained,
            self.connections_aborted,
            self.regions.len(),
            self.drained_tasks(),
            self.save_hook_runs,
            self.elapsed.as_millis()
        )
    }
}

/// A bound, not-yet-serving server. Binding is separate from serving so tests
/// can read the ephemeral port before the accept loop starts.
pub struct Server {
    config: ServerConfig,
    listener: TcpListener,
    local_addr: SocketAddr,
    world: Arc<ChunkStore>,
}

impl Server {
    /// Binds `[server].bind:port` (port 0 = ephemeral).
    pub async fn bind(config: ServerConfig) -> Result<Self, ServerError> {
        let world_root = config
            .path
            .parent()
            .unwrap_or_else(|| std::path::Path::new("."))
            .join("world/regions");
        let world = Arc::new(ChunkStore::open(
            world_root,
            config.region_ids.iter().copied(),
        )?);
        if world.recovered_temp_files() > 0 {
            logging::warn(&format!(
                "removed {} leftover region temp file(s); loaded committed state",
                world.recovered_temp_files()
            ));
        }
        let listener =
            TcpListener::bind(config.bind)
                .await
                .map_err(|source| ServerError::Bind {
                    addr: config.bind,
                    source,
                })?;
        let local_addr = listener.local_addr().map_err(|source| ServerError::Bind {
            addr: config.bind,
            source,
        })?;
        Ok(Self {
            config,
            listener,
            local_addr,
            world,
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    pub fn config(&self) -> &ServerConfig {
        &self.config
    }
}

impl Server {
    /// Serves until `shutdown` flips to `true`, then drains. Tests use this
    /// path with their own watch instead of sending signals.
    pub async fn serve(
        self,
        mut shutdown: watch::Receiver<bool>,
    ) -> Result<ShutdownReport, ServerError> {
        let started = Instant::now();
        let Server {
            config,
            listener,
            local_addr,
            world,
        } = self;
        logging::info(&format!("LISTENING {local_addr}"));

        let info = Arc::new(StatusInfo::from_config(&config));
        let context = ConnectionContext::from_config_with_world(
            &config,
            Arc::clone(&info),
            Arc::clone(&world),
        );
        let regions = RegionSet::build(
            &config.region_ids,
            config.rules.foundation.region.max_queued_tasks_per_region,
            config.shutdown_drain,
        );
        logging::info(&format!(
            "region set ready: {} actor task(s)",
            regions.len()
        ));
        let region_shutdown = shutdown.clone();
        let region_tasks = tokio::spawn(async move { regions.run(region_shutdown).await });

        let (save_shutdown_tx, save_shutdown_rx) = watch::channel(false);
        let save_timer = SaveTimer::new_payload(
            world.persistence(),
            world.dirty_tracker(),
            world.clone(),
            Duration::from_secs(30),
        );
        let latest_save_failures = Arc::new(std::sync::Mutex::new(Vec::new()));
        let failures_for_task = Arc::clone(&latest_save_failures);
        let save_task = tokio::spawn(async move {
            save_timer
                .run(save_shutdown_rx, move |report: &SaveReport| {
                    if !report.failed.is_empty() {
                        logging::error(&format!(
                            "region save cycle failed for {} region(s)",
                            report.failed.len()
                        ));
                    } else if !report.written.is_empty() {
                        logging::info(&format!(
                            "region save cycle committed {} region(s)",
                            report.written.len()
                        ));
                    }
                    match failures_for_task.lock() {
                        Ok(mut failures) => *failures = report.failed.clone(),
                        Err(_) => logging::error("save failure report lock poisoned"),
                    }
                })
                .await;
        });

        let permits = Arc::new(Semaphore::new(config.max_connections));
        let mut connections: JoinSet<()> = JoinSet::new();
        let mut accepted: u64 = 0;

        loop {
            if *shutdown.borrow_and_update() {
                break;
            }
            tokio::select! {
                biased;
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        break;
                    }
                }
                incoming = listener.accept() => {
                    match incoming {
                        Ok((stream, peer)) => {
                            let permit = match Arc::clone(&permits).try_acquire_owned() {
                                Ok(permit) => permit,
                                Err(_) => {
                                    logging::warn(&format!(
                                        "connection from {peer} refused: max_connections={} reached",
                                        config.max_connections
                                    ));
                                    continue;
                                }
                            };
                            accepted += 1;
                            let context = context.clone();
                            let connection_shutdown = shutdown.clone();
                            connections.spawn(async move {
                                let _permit = permit;
                                log_connection_result(
                                    peer,
                                    connection::serve(stream, context, connection_shutdown).await,
                                );
                            });
                        }
                        Err(error) => {
                            logging::warn(&format!("accept failed: {error}"));
                            tokio::time::sleep(Duration::from_millis(50)).await;
                        }
                    }
                }
            }
        }

        drop(listener);
        logging::info("stopped accepting connections; port released");

        let deadline = Instant::now() + config.shutdown_drain;
        let (region_result, (drained, aborted)) =
            tokio::join!(region_tasks, drain_connections(&mut connections, deadline));
        let _ = save_shutdown_tx.send(true);
        save_task
            .await
            .map_err(|error| ServerError::Join(error.to_string()))?;
        let save_failures = latest_save_failures
            .lock()
            .map_err(|_| ServerError::Save("save failure report lock poisoned".into()))?
            .clone();
        if !save_failures.is_empty() {
            return Err(ServerError::Save(
                save_failures
                    .iter()
                    .map(|(region, error)| format!("{region}: {error}"))
                    .collect::<Vec<_>>()
                    .join("; "),
            ));
        }
        let regions = match region_result {
            Ok(Ok(regions)) => regions,
            Ok(Err(error)) => return Err(ServerError::Region(error.to_string())),
            Err(error) => return Err(ServerError::Join(error.to_string())),
        };

        let save_hook_runs = save_hook(&config);
        Ok(ShutdownReport {
            connections_accepted: accepted,
            connections_drained: drained,
            connections_aborted: aborted,
            regions,
            save_hook_runs,
            elapsed: started.elapsed(),
        })
    }

    /// Binary path: installs the SIGTERM/SIGINT bridge and serves until the
    /// first signal, forcing exit 2 on any later one.
    pub async fn run(self) -> Result<ShutdownReport, ServerError> {
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let (mut events, _bridge) = shutdown::watch_signals();
        let drain_secs = self.config.shutdown_drain.as_secs();
        tokio::spawn(async move {
            while let Some(event) = events.recv().await {
                match event {
                    SignalEvent::First(name) => {
                        logging::info(&format!(
                            "{name} received: stopping accepts, draining up to {drain_secs}s"
                        ));
                        let _ = shutdown_tx.send(true);
                    }
                    SignalEvent::Repeated { count, name } => {
                        logging::error(&format!(
                            "{name} #{count} during shutdown: forcing immediate exit \
                             (code {FORCED_EXIT_CODE})"
                        ));
                        std::process::exit(FORCED_EXIT_CODE);
                    }
                }
            }
        });
        self.serve(shutdown_rx).await
    }
}

fn log_connection_result(
    peer: SocketAddr,
    result: Result<ConnectionOutcome, connection::ConnectionError>,
) {
    match result {
        Ok(outcome) => {
            // For a login this is the `session end … ended=<reason>` line; the
            // matching `login ok …` line was written by `connection::log_in` when
            // `Login Success` went on the wire, so nothing is logged twice.
            let summary = outcome.summary();
            if matches!(&outcome, ConnectionOutcome::Refused { .. }) {
                logging::warn(&format!("{peer}: {summary}"));
            } else {
                logging::info(&format!("{peer}: {summary}"));
            }
        }
        Err(error) => logging::warn(&format!("{peer}: connection closed: {error}")),
    }
}

/// Drains in-flight connection tasks up to `deadline`. Returns
/// `(drained, aborted)`; aborted tasks are cancelled at their next await, which
/// closes their socket.
async fn drain_connections(connections: &mut JoinSet<()>, deadline: Instant) -> (usize, usize) {
    let mut drained = 0usize;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        match tokio::time::timeout(remaining, connections.join_next()).await {
            Ok(Some(_)) => drained += 1,
            Ok(None) => return (drained, 0),
            Err(_) => break,
        }
    }
    let aborted = connections.len();
    connections.abort_all();
    while connections.join_next().await.is_some() {}
    (drained, aborted)
}

/// Save hook runs after region work has drained and the timer has performed its
/// final dirty-region flush.
fn save_hook(config: &ServerConfig) -> u32 {
    logging::info(&format!(
        "save hook: no-op after region flush complete (config {})",
        config.path.display()
    ));
    1
}
