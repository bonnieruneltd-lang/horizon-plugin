# ADR-0001 — Server architecture

- Status: Proposed (blocks I0)
- Date: 2026-12-12
- Deciders: lead developer (owner), server integrator (consumer), UI developer
  (payload boundary), bug tester (crash/concurrency evidence)
- Supersedes: none. Amends `docs/server-integration-plan.md` where the plan is
  silent; the plan stays the milestone list.

## Context

Horizon has merged its engines (PRs #1–#10): permissions, economy, text, NBT,
block entities, persistence, region scheduler, storage, gameplay, progression,
custom items, automation, ops, voice, redstone and datapacks. They are libraries
over explicit traits (`PistonWorld`, `ChunkWorld`, `TestWorld`, `CommandSink`).
Nothing serves protocol 763 yet; `crates/horizon-server` does not exist.

The integrator is about to start I0. Without a written contract, the likely
failure modes are the ones this repository has spent ten PRs avoiding: shared
mutable world state, locks held across `await`, a UI module that grows a socket,
a feature crate that reaches into the server, and a save path that is atomic in
a test but not from the binary. This ADR pins those boundaries before code
exists so review can point at a decision instead of an opinion.

## Decision

### 1. Crate and module layout

`crates/horizon-server` is a binary crate (plus a thin lib target for tests):

```
horizon-server
├── main        config load, tokio runtime, region set, signal handling
├── net         VarInt/VarLong, framing, handshake/log-in, compression, keep-alive
├── world       block registry, 16³ palette sections, chunk load/unload, block entities
├── region      one task per RegionId over horizon-region; tick loop; save timer
├── adapters    PistonWorld, redstone ChunkWorld, gameplay/teleport/automation
│              worlds, datapack CommandSink, economy/job event hooks
└── ops         anti-xray in the chunk encoder, pregenerator, combat/chat
```

Presentation is a **separate library crate**, `crates/horizon-ui`, owned by the
UI developer and depended on by `horizon-server`:

```
horizon-ui
├── proto       protocol-763 packet id tables, payload writer/reader
├── item        slot/stack wire shapes
├── chat        chat, action bar, markup escaping, event-injection refusal
├── display     tab list, scoreboard, title, boss bar
├── menu        menu types, windows, slot payloads
├── click       click/window decode and container view validation
├── pack        resource-pack prompt and republish payloads
└── panel       spawner and terminal views
```

The original draft of this ADR made `ui` a module of `horizon-server` for
I0–I6. Before I0 existed, the UI surface reached eight modules, ~2.3k source
lines and 47 tested payload encoders (PR #13), and the integrator showed that
the module-boundary test was unimplementable in that shape. This ADR is amended
**before merge** to promote the crate: the promotion is recorded here, with the
UI developer as owner and the server integrator as the only consumer. Future
boundary changes (a second presentation crate, merging it back into the server,
or moving it out of process) are ADR amendments, not decisions a feature PR
makes for itself.

### 2. Dependency direction: server → ui, never ui → server

The only allowed arrow is:

```
horizon-server (net) ──► horizon-ui          (server asks for id + payload)
horizon-ui ──► horizon-core, horizon-text, horizon-nbt,
               horizon-blockentity, horizon-customitems,
               horizon-automation, horizon-ops     (data-only presentation deps)
region/world/adapters ──► horizon-* libraries
```

- `horizon-ui` receives **data-only view models** (already-resolved names, slots,
  item bytes, scores, pack URL and hash) and returns a `(packet_id, Vec<u8>)`
  payload pair. It never borrows world state and never holds a lock or a region
  handle.
- `horizon-ui` owns the protocol-763 packet **id tables** (`proto::clientbound`
  and `proto::serverbound`). `horizon-server` reads the ids from there; it must
  not duplicate them. Divergent id tables are a protocol bug by construction.
- `horizon-server`'s `net` module owns the length prefix, compression threshold,
  zlib framing, VarInt framing and the connection's write half. `horizon-ui`
  never frames, never compresses, never writes to a socket, and must not depend
  on `tokio`, `std::net`, `TcpStream` or `UdpSocket`.
- `horizon-ui` must **not** depend on `horizon-server`, directly or transitively.
  That is what lets payload goldens be tested without a server and what the UI
  playbook promised.
- **Enforcement:** I0 adds `crates/horizon-server/tests/ui_boundary.rs`, which
  (a) asserts `horizon-server` depends on `horizon-ui` (the legal edge) and that
  `horizon-ui` has no `horizon-server` dependency, by reading the workspace
  manifests/`cargo metadata`; and (b) scans `crates/horizon-ui/src/**` for
  `tokio`, `std::net`, `TcpStream` and `UdpSocket`, failing on any hit. Review
  also rejects any diff that adds the reverse edge. If I0 cannot pass this
  without an exception, the ADR is wrong and must be superseded, not silently
  bypassed.

### 3. Shared-file ownership

One writer per file. The shared files are the ones every feature wants and none
should own:

| File | Sole writer | Everyone else |
| --- | --- | --- |
| `crates/horizon-core/src/config.rs` | server integrator (wiring), with lead-developer approval for any structural/API change | feature crates never edit it |
| `data/horizon_world_rules.toml` | server integrator | feature crates never edit it; they ship a snippet in their PR |
| root `Cargo.toml` | server integrator | **no exception**: a crate PR proposes the exact member/dependency lines in its body; the integrator applies them in a wiring commit |
| `crates/horizon-ui/**` | UI developer | server integrator consumes the API; no net/region/world code in it |
| `docs/adr/**` | lead developer | consumers review |
| `agents/**`, `prompts/**` | persona architect | lead developer approves technical content |
| `bench-*.txt`, `crates/horizon-bench/**` | optimizer | feature owner proposes the workload |

`config.rs` is the integration seam, not a feature surface. The integrator may
add a field and the matching TOML section when wiring a merged library; the lead
developer approves changes to the public shape (`WorldRules` and its sub-types).

**How a feature crate exposes settings without editing shared files:** it
defines a self-contained, validated settings type in its own crate:

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FooSettings { pub enabled: bool /* … */ }

impl Default for FooSettings {
    fn default() -> Self { Self { enabled: false /* … */ } }
}

impl FooSettings {
    pub fn validate(&self) -> Result<(), FooConfigError> { /* … */ }
}
```

The crate owns a config test that parses its own TOML snippet and rejects
unknown fields. The **integrator wiring PR** then (a) adds one field to
`WorldRules`, (b) adds the `[foo]` section to `data/horizon_world_rules.toml`
with `enabled = false`, and (c) proves the server binary loads it. Two PRs, two
owners, no shared-file edit by the feature author.

### 4. Region ownership, lock order, target-region queue

- One task per `RegionId`; the task is the **only** writer of that region's
  blocks, block entities and player state. No `Arc<Mutex<World>>`, no global
  registry behind a lock, no `static mut`.
- Locks that span regions are acquired in **ascending `RegionId`** order, in one
  scope, and **never held across `await`**. The region task is synchronous; IO
  is handed to a blocking pool and awaited *after* the lock scope ends.
- Cross-region work is **posted to the target region's queue** (`mpsc`/
  `horizon-region` task), never executed inline by the caller and never by
  blocking on the target. Teleports follow request-on-source /
  complete-on-target; the source tick never waits.
- A region tick has a **server policy** time budget around the queue drain
  (`horizon-region` supplies ordered queues, due-tick spill and `remaining`; the
  wall-clock budget lives in `horizon-server`, not in the library). Over-budget
  work spills to the next tick and is counted. Packet fan-out for a region is
  done from the region task or from a queue drained by `net`, never by reaching
  into another region.

### 5. Save boundary

- Dirty tracking is **per region and generation-based** (as in
  `horizon-persistence`): mark on write, snapshot the generation, encode, write,
  and clear the dirty bit only if the generation is unchanged.
- The save timer is a region task, not a global thread. A save encodes one
  region's state to a per-region file; it never writes two regions into one
  file and never renames across regions.
- Write path: temp file in the same directory → write all → `fsync(file)` →
  `rename(temp, final)` → `fsync(dir)`. No `write`-in-place, no truncate of the
  live file.
- **Crash test must cover** `kill -9` at: during encode, during temp write,
  during file fsync, between fsync and rename, after rename but before the dirty
  bit clears, and during startup recovery. Assertions: the file is either the
  previous complete version or the new complete version, never mixed regions,
  never truncated; restart loads and item bytes are identical (slot, id, count,
  NBT incl. `custom_data`). The test runs against the **server binary**, not only
  the library.

### 6. Flag rollout order

Foundation services and datapack loading stay on (they are not feature flags).
Feature flags ship `false` and flip one at a time, only after an end-to-end test
through the server binary:

```
storage → gameplay rules → teleport/jobs → automation → custom items →
redstone → ops → datapacks-command → voice
```

Each flip requires: flag-off and flag-on E2E through `horizon-server`, the
kill -9 matrix where the feature persists, a rollback rehearsal (set `false`,
restart, verify clean state), and the lead developer's sign-off. **No flag flips
before its server E2E test exists.** A flag that cannot be rolled back without
data loss does not ship.

## Rejected alternatives

1. **One global world lock (`Arc<RwLock<World>>`).** Rejected: it serialises all
   regions, makes the tick budget meaningless, and turns every cross-region
   teleport into a lock-order accident. It also makes `kill -9` recovery a
   whole-world problem instead of a per-region one. The repository's region
   scheduler exists precisely to avoid this.
2. **UI owning packet framing and the socket.** Rejected: it couples
   presentation to the protocol state machine, makes packet goldens need a live
   connection, and hands compression/OOM limits to the module least equipped to
   enforce them. It also inverts the arrow: `ui` would need `net`'s state, and
   `net` would need `ui`'s socket. Payload bytes keep both testable.
3. **Feature crates depending on `horizon-server`.** Rejected: it makes the
   binary the bottom of the dependency graph, so a feature cannot be tested
   without a server and the server cannot be rebuilt without feature churn.
   Features stay libraries over traits; the server adapts them (library API PR +
   adapter PR).
4. **One task per connection, blocking IO.** Rejected: a slow client would stall
   a region or a thread, and backpressure would be implicit. Tokio's runtime
   plus per-region queues keeps the tick loop isolated from socket latency.
5. **One process per region.** Rejected for now: it would make cross-region
   queues and saves a network protocol, which is more work than I0–I10 and not
   needed to prove correctness. Revisit only if a single process cannot hold the
   tick budget.

## Consequences

### What I0 must prove for this ADR to stand

I0 is accepted only with all of the following, reproduced by the reviewer:

1. `cargo run -p horizon-server -- --config data/horizon_world_rules.toml`
   starts, binds, logs the loaded config; the same command from a different
   working directory resolves the config the same way (no cwd dependence).
   An **invalid config** (unknown field, missing required section, bad type)
   exits non-zero naming the file and the field, with no panic.
2. **SIGTERM handling:** the first signal stops accepting, drains and saves
   queued region work, exits 0 and releases the port; a second signal during
   shutdown does not panic, double-save or run a task after the signal.
3. A **status ping**: handshake (`0x00`, handshaking state); status request
   (`0x00`, status state) -> Status Response (`0x00`, JSON); ping request
   (`0x01`) -> pong (`0x01`) echoing the client's `long`. Ids are **state-scoped**
   (two states legitimately use `0x00`); the codec goldens in item 4 are the
   authoritative table. The captured exchange is in the PR, not described.
4. **Packet codec goldens**: VarInt/VarLong edge cases (0, 127, 128, 2^31−1,
   negative), truncation, and an oversized-length packet; malformed VarInts do
   not panic and do not allocate unbounded memory.
5. `crates/horizon-server/tests/ui_boundary.rs` passes: `horizon-server` depends
   on `horizon-ui`; `horizon-ui` has no `horizon-server` dependency and no
   `tokio`/`std::net`/`TcpStream`/`UdpSocket` in its sources.
6. No global mutable world state and no lock held across `await` in the new
   code; review confirms the region task owns its state.
7. `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --
   -D warnings`, `cargo test --workspace` are clean on the I0 commit, with the
   new tests counted.
8. **No flag is flipped in I0.** The config is loaded; every feature flag stays
   `false`.

If I0 needs a shared world lock, a UI socket, or a feature crate that imports
`horizon-server`, stop and supersede this ADR. If I0 meets the list, I1 may
proceed to the packet state machine against the same boundaries.

### Follow-ups this ADR creates

- `crates/horizon-server/tests/ui_boundary.rs` is I0 work, not optional: it
  asserts the crate edge (`server → horizon-ui`) and the absence of the reverse
  edge, `tokio` and sockets in `horizon-ui`.
- The save crash matrix in §5 extends `horizon-persistence`'s library test to
  the binary; the bug tester co-signs it.
- The flag-rollout order is the release checklist's source of truth; the release
  checklist must not invent a different order.
- Performance claims from I0 (tick budget) go to the optimizer for the
  median/spread co-sign before the lead developer accepts them. `horizon-bench`
  has no `server`/`tick` selector today; adding one is an optimizer-owned
  harness PR. Until it exists, I0 may report tick numbers only as labelled
  diagnostics, never as a co-signed claim.
