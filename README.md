# Horizon

Native Rust reimplementation of a Folia plugin stack for Minecraft 1.20.1
(protocol 763, datapack `pack_format` 15). No JVM, no Bukkit API, no jar
loading: behaviour is clean-room reimplemented from documented behaviour and
play-testing.

This repository currently contains **Phase 0 - Foundation**, **Milestone 1 -
Pushable storage**, **Phase 1 - Small gameplay**, **Phase 2 - Teleport +
progression**, **Phase 3 - Custom-item engine**, **Phase 4 - Automation**,
**Phase 5 - Ops/security**, **Phase 6 - Voice**, **Feature A - Faster
redstone** and **Datapacks**. All specified items are implemented; see
`STATUS.md` for the per-phase acceptance matrix. Agent playbooks for the
remaining server integration are in `AGENTS.md` and `agents/`.

## Layout

| Crate | Contents |
| --- | --- |
| `horizon-core` | Region ids, block positions, vanilla direction order, typed world rules. |
| `horizon-nbt` | 1.20.1 binary NBT codec (Java modified UTF-8, deterministic compounds, gzip). |
| `horizon-blockentity` | Stable block-entity type ids and byte-stable NBT for every 1.20.1 container. |
| `horizon-permissions` | LuckPerms-compatible users/groups, inheritance, prefixes, meta, weight. |
| `horizon-economy` | Transactional `i64` ledger with WAL, fsync and idempotent transaction ids. |
| `horizon-text` | MiniMessage parser and 1.20.1 chat-component JSON serialiser. |
| `horizon-persistence` | Atomic writes, per-region dirty generations, checksummed region store, async save timer. |
| `horizon-region` | Per-region FIFO/priority queues, deterministic ticks, backpressure, ordered locks. |
| `horizon-storage` | Pushable-storage snapshots and the piston move pipeline (section 2). |
| `horizon-gameplay` | Leaf decay, vein miner, tree felling, player heads, road speed and item stacking. |
| `horizon-progression` | Homes, warps, TPA, jobs/levels/prestige and atomic cross-server data. |
| `horizon-customitems` | Deterministic resource packs/host and custom item state/abilities. |
| `horizon-automation` | GUI spawners, auto-mines and indexed linked-chest storage networks. |
| `horizon-ops` | Ore obfuscation, combat tags, chat formatting and the pregenerator. |
| `horizon-voice` | Standalone UDP voice service, Opus codec and jitter buffer. |
| `horizon-redstone` | Deduped update queue, union-find wire networks and reference/fast engines. |
| `horizon-datapack` | Folder/zip packs, functions/tags/macros, loot, advancements and worldgen. |
| `horizon-server` | Protocol-763 server binary: config, region runtime, status ping, login/compression/keep-alive (I0–I1). |
| `horizon-ui` | Presentation crate: view models plus protocol-763 payload encoders and the play-state id table (I6). |
| `horizon-probe` | Test-only independent protocol-763 client and adversarial suite against the real binary. |
| `horizon-bench` | Phase 0-6 + Feature A + datapack benchmark harness. |

`data/horizon_world_rules.toml` is the shipped default config. Parsing is strict
(`deny_unknown_fields`) and values that would break vanilla parity (signal cap
15, update depth 512, piston chain <= 12) are validated at startup.

## Invariants

- One write owner per region. There is no global mutable queue; cross-region
  work is posted into the target region's queue and runs on that region's next
  tick.
- Multi-region locks are acquired in ascending `RegionId` order
  (`RegionLocks::with_two` enforces this). No lock is held across `await`.
- No item loss: saved, moved and restarted containers keep byte-identical item
  stacks, including slot, id, count and item NBT (`custom_data`, damage,
  unknown fields).
- Save files are written temp-file + `fsync` + `rename` + directory `fsync`;
  each file carries a length and FNV-1a checksum. A `kill -9` leaves the old or
  the new complete file.
- Every gameplay feature is behind a config flag; shipped gameplay flags are
  off until their acceptance tests are green.

## Build and test

```bash
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings

# the server binary (status ping + login/keep-alive today; no world yet)
cargo run -p horizon-server -- --config data/horizon_world_rules.toml

cargo run --release -p horizon-bench
cargo run --release -p horizon-bench -- storage
cargo run --release -p horizon-bench -- gameplay
cargo run --release -p horizon-bench -- progression
cargo run --release -p horizon-bench -- customitems
cargo run --release -p horizon-bench -- automation
cargo run --release -p horizon-bench -- ops
cargo run --release -p horizon-bench -- voice
cargo run --release -p horizon-bench -- redstone
cargo run --release -p horizon-bench -- datapacks
```

The crash test spawns `save_probe`, saves a 500-container region in a loop,
SIGKILLs it at a random point and verifies checksum, uniform snapshot marker
and byte-identical restart.

## Phase 0 acceptance evidence

- NBT round trip for all 15 block-entity kinds and all tag types.
- `kill -9` during save/restart test (`crates/horizon-persistence/tests/crash_safety.rs`).
- 10k block entities load with median 34.7 us, p99 58.4 us, max 216.5 us
  (`cargo test -p horizon-blockentity -- --nocapture`, release numbers in
  `bench-phase0.txt`).
- Permission inheritance matrix: wildcards, negation, cycles, temporary nodes,
  default group, prefix/meta/weight ordering.

Milestone 1 adds 28 tests: the section 2.6 suite (items 1-10), every supported
container kind, config strictness, chain limits, sticky pull, refusals,
notification order, a 100-push leak test and a scheduler-backed deferred
cross-region move.

Phase 1 adds 34 tests across `horizon-gameplay`: every rule, a headless-world
integration path per feature, strict config validation, hopper pickup merging,
and a two-region isolation suite that also runs two regions on separate
threads.

Phase 2 adds 31 tests across `horizon-progression`: warmups/cooldowns,
scheduler-backed cross-region teleports without deadlock, homes/warps/TPA rules,
job leveling/prestige/idempotent payouts, atomic persistence reloads and a
two-region isolation suite.

Phase 3 adds 18 tests across `horizon-customitems`: SHA-1/ZIP integrity,
generated pack contents, atomic publish/live HTTP republish, activation and
cooldown/charge rules, variables, ability failures, and custom NBT through
inventory saves, chest transfer and piston moves.

Phase 4 adds 26 tests across `horizon-automation`: spawner timers/buffers/
redstone modes, auto-mine regions/timers/permissions/overflow buffering, network
routing/terminal/NBT/limits, 1,000-chest latency, atomic restart, and concurrent
insert/extract conservation across two regions.

Phase 5 adds 20 tests across `horizon-ops`: cave/light obfuscation parity against
a reference encoder, deterministic packet bytes/world immutability, combat
expiry/logout penalties/teleport blocking, permission chat with escaping, and
pregenerator budget/pause/progress plus scheduler fairness.

Phase 6 adds 17 tests across `horizon-voice`: protocol/handshake/limits,
proximity+group routing, session expiry, 20-speaker routing latency, jitter
reordering, Opus encode/decode, config validation and a real subprocess UDP
handshake.

Feature A adds 15 tests across `horizon-redstone`: queue dedupe/order/depth/
budget/boundary, six 10,000-tick parity scenarios, and the 3x step-cost
assertions for clock, instant wire and 1,024 observers.

Datapacks add 23 tests across `horizon-datapack`: folder/deflated-zip loading,
functions/tags/macros, loot tables, advancements, worldgen, format/corruption
errors, overrides and the four pack-shaped fixtures.

See `bench-phase0.txt` … `bench-phase6.txt`, `bench-feature-a.txt` and
`bench-datapacks.txt` for the benchmark output.
