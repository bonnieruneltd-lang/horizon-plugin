# ADR-0001 — Server architecture

- Status: Proposed (blocks I0; do not merge I0 before this is accepted)
- Date: 2026-12-12
- Deciders: lead developer (owner), server integrator (consumer), UI developer
  (payload/codec boundary), bug tester (crash/concurrency evidence)
- Supersedes: none. Amends `docs/server-integration-plan.md` where the plan is
  silent; the plan stays the milestone list. This PR enables no feature flag and
  changes no code.

## Context

Horizon's engines are merged libraries over explicit traits (`PistonWorld`,
`ChunkWorld`, `TestWorld`, `CommandSink`): permissions, economy, text, NBT, block
entities, persistence, region scheduler, storage, gameplay, progression, custom
items, automation, ops, voice, redstone and datapacks. Nothing serves protocol
763 yet; `crates/horizon-server` does not exist and no root member builds a
server binary.

The integrator is about to start I0. Without a written contract the likely
failure modes are the ones ten PRs have spent avoiding: a global mutable world
state, locks held across `await`, a UI surface that grows a socket, a duplicate
codec that drifts, and a save path that is atomic in a test but not from the
binary. This ADR pins the crate shape, runtime shape, scheduler ownership,
shutdown sequence, codec boundary, status-handshake ownership and config
surface before code exists, so review points at a decision instead of an
opinion. It is a docs-only PR and enables no feature flag.

## Decision

The seven decisions below are the contract for I0. Each is numbered so the
`Rejected alternatives` and `Consequences` sections below can answer "what was
rejected" and "what follows" for the same decision.

### 1. Crate and module layout

`crates/horizon-server` is a **lib + bin** crate: `src/lib.rs` exposes the
modules for integration tests, and `src/main.rs` is the `horizon-server` binary.
Module names track the plan's architecture; `ui` is realised as the separate
`crates/horizon-ui` (UI developer owns it), **not** as a server module.

```
horizon-server
├── main         entry: parse --config, load, build runtime, bind, run
├── config       config path resolution and validation (decision 7)
├── runtime      tokio runtime construction (decision 2)
├── region       single scheduler set + per-region tasks (decision 3)
├── shutdown     signal -> drain -> save-hook -> exit (decision 4)
├── net/frame    length prefix, max frame, socket read
├── net/state    connection state enum (Handshaking, Status; Login/Play = I1)
├── net/handshake  handshake packet (I0)
├── net/status     status request/JSON + ping/pong long echo (I0)
├── world        placeholder module, no I0 code
├── adapters     placeholder module, no I0 code
└── ops          placeholder module, no I0 code
```

**Exists with logic in I0:** `main`, `config`, `runtime`, `region` (scheduler
set only — no tick loop/save timer yet), `shutdown`, and
`net::{frame, state, handshake, status}`. **Empty placeholders in I0:**
`world`, `adapters`, `ops` (declared, documented, no behaviour). `ui` is not a
Horizon-server module: presentation lives in `crates/horizon-ui`, which I0 does
not yet consume (no UI surface is needed for status).

### 2. Tokio runtime shape

The process uses one `tokio` multi-thread runtime. Worker count comes from
config: `[server].worker_threads` (usize, default = `std::thread::available_parallelism()`
clamped to `>= 1`). Config is parsed and validated **before** the runtime is
built — `Runtime::builder().worker_threads(n).enable_all().build()` runs only
after a successful load, so an invalid config exits before any socket or task
exists. Connection handling is **one task per accepted TCP connection** (socket
IO only); regions are **actor tasks** (one per `RegionId`, decision 3) spawned
onto the same runtime. No `current_thread` runtime, no `spawn_blocking` for
region ticks.

### 3. Region scheduler ownership

There is exactly **one** `horizon_region::Scheduler` set per process, built by
`region` from the configured region-id list and owned by `main` (no `static`/
`lazy_static`, no global). Each `RegionHandle` owns its own queue behind its own
mutex — `horizon-region` already guarantees one write owner per region, and only
that region's task drains it via `run_tick`. Worker mapping is **one region task
per `RegionId` (1:1)**; cross-region work is posted to the target handle and
never executed inline. Shutdown is signalled with a single `tokio::sync::watch`
or `Notify` broadcast to every region task: on signal each task stops scheduling
ticks, drains in-flight work up to the deadline, then returns. Locks spanning
regions stay ascending-`RegionId` via `RegionLocks` and are never held across
`await`.

### 4. Graceful shutdown

Sequence: **SIGTERM/SIGINT → stop accepting** (close the `TcpListener`) **→
broadcast the shutdown signal → drain** in-flight connections and region queues
up to `[server].shutdown_drain_secs` (default 5 s) **→ run the save hook (no-op
in I0) → exit 0**. A second signal during the drain forces immediate exit (code
2) without panic, double-save or a task running after the signal; a config or
start failure exits non-zero (code 1) before binding. "Graceful" is testable in
I0 as: after the first signal no new connection is accepted, an in-flight status
ping completes and closes cleanly, the process exits 0 and releases the port,
and a second signal during a slow drain exits promptly without panic.

### 5. Packet codec boundary

Framing and payload codec are two separated seams.

- **Framing** (length prefix, max size, socket read buffers) is owned by
  `horizon_server::net::frame`; it enforces a VarInt length prefix and a
  `MAX_FRAME_LEN` cap before any allocation, and is private to the server.
- **Payload codec** (VarInt/VarLong; bounded `String`; NBT bound helpers) is the
  **public** seam. It lives in `horizon_core::wire` as a single source of truth,
  re-exported by `horizon_server::net` for the plan's "net has VarInt" reading,
  and consumed later by `horizon_ui::proto`. VarInt (≤5 bytes), VarLong (≤10
  bytes), `String` length-validated to a 32767-byte cap before allocation, NBT
  reuse `horizon_nbt` limits (depth 512, elements 16 777 216, string ≤ u16::MAX).
- **Public types for the UI developer to build on later:** `horizon_core::wire::{VarInt,
  VarLong, read_string, write_string}` and the `WireError` type. The concrete
  frame cap and the packet-id table are owned by the codec goldens; ids are
  state-scoped and are not duplicated in prose.
- Compression and keep-alive are **I1** and are excluded from this boundary.

### 6. Status handshake ownership

**I0 owns handshake + status.** The I0 milestone is "server skeleton + status
ping", and its acceptance requires a status response, so handshake, status
request/JSON and the ping/pong `long` echo belong to I0. **I1 owns login/play,
compression, keep-alive and disconnect**, and does not reopen status. This
resolves the conflict where the integrator playbook assigned "handshake + status
JSON" to I1 while the plan requires the status response in I0's acceptance.

Exact follow-up edit (not made in this PR): in `agents/server-integrator.md`,
the I1 milestone's continuation line that reads "handshake, status request/JSON
and the ping/pong `long` echo" — the line identified as
`agents/server-integrator.md:52` — must have that phrase removed from I1 and
added to the I0 milestone bullet, leaving I1 as login/play + compression +
keep-alive + disconnect.

### 7. Config

One config source in I0: **`data/horizon_world_rules.toml`** (TOML), parsed by
`horizon_core::WorldRules` with `deny_unknown_fields` on every table. Server-only
keys live in a new `[server]` table in the same file (no separate `server.toml`).
The default path is resolved against a fixed anchor — not the process cwd — and
`--config <path>` overrides it for tests and alternative installs. There is no
merge, no environment-variable overlay and no second config file, so precedence
is: **CLI `--config` replaces the anchored default; otherwise the single file is
itself the server config**. The `[server]` table addition is an integrator I0-PR
edit, not this ADR PR. I0 reads config and **writes nothing under `data/**`**
(the save hook is a no-op; no generated/save files exist in I0).

## Interface contracts

- **Codec seam:** `horizon_core::wire` exposes the public types above and must
  not depend on `tokio`, `std::net`, `TcpStream` or `UdpSocket`; framing and
  socket reads stay inside `horizon_server::net::frame`.
- **Presentation direction (later):** the only legal edge is
  `horizon-server → horizon-ui`; `horizon-ui` receives data-only view models and
  returns `(packet_id, Vec<u8>)`, never frames, compresses, keeps-alive or opens
  a socket, and never depends on `horizon-server` (directly or transitively).
- **Config:** `WorldRules` stays readable with `deny_unknown_fields`; an unknown
  field, missing required section or bad type is a non-zero exit naming the file
  and field, no panic. Read-only in I0.
- **Region:** `horizon_region::{Scheduler, RegionHandle, RegionLocks}` are the
  only scheduler surface; one write owner per region, ascending `RegionId` lock
  order, no lock across `await`, no global mutable world state.

## Rejected alternatives

1. **Bin-only crate / `ui` as a server module.** Rejected: a bin-only crate hides
   codec and config types from integration tests, and a server `ui` module lets
   presentation grow a socket across an owner boundary. Lib+bin and the separate
   `horizon-ui` keep each seam testable and single-owned.
2. **Hardcoding worker count, a `current_thread` runtime, or building the runtime
   before config.** Rejected: the count must be configurable; the actor/task
   layout needs multi-thread; and building before validation would start the
   runtime on a bad config.
3. **One global world lock / multiple scheduler sets / inline cross-region work.**
   Rejected: a global lock serialises regions and breaks the tick budget; multiple
   sets duplicate ownership; inline work would bypass the target queue and its
   backpressure.
4. **Abort-on-signal or `exit(0)` without draining.** Rejected: the first signal
   must drain and release the port deterministically, and a second signal must
   force-exit without panic, so "graceful" means something a test can assert.
5. **UI owning framing/socket, or duplicating the codec in server and UI.**
   Rejected: framing couples presentation to socket limits and OOM risk, and two
   codecs drift. One public `horizon_core::wire` keeps the ids/payloads single.
6. **Assigning handshake + status JSON to I1.** Rejected: I0's acceptance itself
   requires the status response, so it cannot live in I1; keeping status in I0
   avoids a duplicated or order-dependent state machine.
7. **A separate `server.toml` plus overlay/precedence, or a cwd-relative default.**
   Rejected: a second file introduces merge precedence for no benefit in I0, and
   a cwd-relative path makes the same command behave differently by directory.

## Consequences

- I0 must satisfy the **ADR-0001 I0 proof list** (the plan's acceptance points
  here). The list, in order:
  1. Config load: start/bind/log from `--config`, identical from a different cwd;
     an invalid config exits non-zero naming file and field, no panic.
  2. Graceful shutdown: first SIGTERM stops accepting, drains, exits 0, releases
     the port; a second SIGTERM during drain exits promptly without panic,
     double-save or a task after the signal.
  3. Status ping: handshake → status request → status response (JSON) → ping →
     pong echoing the client's `long`. Ids are state-scoped; the codec goldens
     below are the authoritative numeric table.
  4. Codec goldens: VarInt/VarLong edge cases (0, 127, 128, 2^31−1, negative),
     truncation, and an oversized length; malformed input never panics and never
     allocates unbounded memory.
  5. Region scheduler set: one `Scheduler`, per-region queue ownership, a
     cross-region post lands in the target queue, and the shutdown signal drains
     it — no global mutable world state, no lock across `await`.
  6. `ui_boundary` (I0 form): the payload codec exposes no `tokio`/`std::net`;
     framing/socket reads are confined to `net::frame`; and no menu/chat/
     scoreboard/resource-pack code or view model exists in `horizon-server`. When
     `crates/horizon-ui` lands (the UI developer's PR, before I1 world wiring),
     that same PR adds the reverse-edge assertion (`horizon-server → horizon-ui`;
     `horizon-ui` has no `horizon-server`, `tokio`, `std::net`, `TcpStream` or
     `UdpSocket`).
  7. Clean gate: `cargo fmt --all -- --check`, `cargo clippy --workspace
     --all-targets -- -D warnings`, `cargo test --workspace` pass on the I0
     commit, with the new tests counted.
  8. No feature flag is flipped in I0; every feature flag stays `false`.
- **This PR enables no feature flag.** It is docs-only and records the contract;
  it adds no crate, no config and no code.
- If I0 later needs a shared world lock, a UI socket, or a feature crate that
  imports `horizon-server`, this ADR must be superseded, not bypassed.

## I0 scope table

Every I0 bullet from `docs/server-integration-plan.md` maps to the file(s) that
implement it:

| I0 bullet | Implementing file(s) |
| --- | --- |
| `horizon-server` binary, config load, tokio runtime, region scheduler set, graceful shutdown | `crates/horizon-server/src/main.rs`, `src/config.rs`, `src/runtime.rs`, `src/region.rs`, `src/shutdown.rs`; root `Cargo.toml` member entry (integrator's granted edit, not this PR) |
| Status ping: handshake, status request/JSON, ping/pong `long` echo (ids state-scoped) | `crates/horizon-server/src/net/handshake.rs`, `src/net/status.rs`, `src/net/state.rs` |
| Codec primitives (VarInt/VarLong, frame length, bounds); malformed must not panic | `crates/horizon-core/src/wire/*` (public primitives), `crates/horizon-server/src/net/frame.rs` (length prefix + max size), `crates/horizon-server/tests/codec_goldens.rs` (authoritative id/value table) |

## I0 exclusions

Explicitly out of I0 (each is a later milestone; nothing here is implemented in
this PR or in the I0 milestone):

- **Login/play state machine** — I1.
- **Compression** — I1.
- **Keep-alive** — I1.
- **Chunk streaming / block registry / world join** — I2.
- **Commands and command dispatch** — I4.
- **UI** (menus, chat/tab/scoreboard, resource-pack, custom-item presentation) —
  the UI developer's `crates/horizon-ui`, starting I1.
- **Feature flags** — none are created or flipped here; all stay `false`.

## Open questions

- Whether the I0 scheduler set is emitted empty (N = 0 regions) or pre-populated
  from a configured region-id list: decided by the integrator at I0, bounded by
  the one-scheduler / one-owner rule above.
- The concrete `MAX_FRAME_LEN` value and the state-scoped id table: owned by the
  I0 codec goldens, revisited with compression and keep-alive at I1.
- The final `[server]` table keys (bind address, port, worker count, drain
  seconds): finalised in the integrator's I0 wiring PR, all default-safe and
  `deny_unknown_fields`.
