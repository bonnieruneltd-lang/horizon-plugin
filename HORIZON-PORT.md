# Horizon port ledger

Horizon is a native Rust reimplementation of a Folia plugin stack for
Minecraft 1.20.1 (protocol 763, datapack `pack_format` 15). No JVM, no Bukkit
API, no jar loading. Behaviour below is written clean-room from documented
vanilla/plugin behaviour and play-testing; no upstream jar or asset is read,
decompiled or copied. Upstream projects that are All-Rights-Reserved are
reimplemented from their public behaviour only.

Status legend: `[ ]` not started, `[~]` partial, `[x]` implemented + tested.

## Cross-cutting invariants

- One write owner per region. No global mutable state; cross-region work is
  posted to the target region's queue. Locks are taken in ascending
  `RegionId` order and never held across `await`.
- No item loss. A moved, saved or restarted container has byte-identical item
  stacks (slot, id, count, NBT incl. `custom_data`).
- Container writes are temp-file + fsync + rename; `kill -9` at any moment
  leaves either the old or the new complete file.
- Every gameplay feature has a config flag in
  `data/horizon_world_rules.toml`; new features ship off.

## Phase 0 - Foundation `[x]`

| Item | Behaviour | Acceptance |
| --- | --- | --- |
| Permissions/groups | LuckPerms semantics: user/group nodes, inheritance with cycle protection, `*` and `a.b.*` wildcards, negation, temporary nodes, prefixes/suffixes, meta, group weight. | Inheritance matrix in `crates/horizon-permissions/tests/matrix.rs`. |
| Economy ledger | `i64` minor units, single-writer journal, checked transfer, no negative balance, idempotent transaction ids, crash replay. | Concurrency + restart tests in `crates/horizon-economy/tests/ledger.rs`. |
| MiniMessage | Tags, nesting, reset, named/hex colours, gradients, click and hover events, escaping. | `crates/horizon-text/tests/messages.rs`. |
| Async save timer | Per-region dirty generations, blocking atomic writes, dirty bit only cleared when the generation is unchanged. | `crates/horizon-persistence/tests/save_timer.rs`. |
| Block-entity registry | Stable numeric type ids, NBT codec for all 1.20.1 containers, unknown-field preservation. | Round-trip per container type. |
| Region scheduler | Per-region FIFO task queues, deterministic tick order, tick-delayed tasks, backpressure counters, ordered multi-region locks. | `crates/horizon-region/tests/scheduler.rs`. |

Phase 0 acceptance: NBT round-trip for every container type; save/kill/restart;
10k block entities load without a latency spike; permission inheritance matrix.

## Phase 1 - Small gameplay `[x]`

| Item | Behaviour to port |
| --- | --- |
| Leaf decay | After a log break, decay naturally-generated leaves beyond the configured distance from a remaining log; player-placed leaves persist; configurable radius and delay. |
| Vein miner | Per-block-group max block count, tool durability cost, per-player toggle, permission node, region-local search only. |
| Tree felling | Connected log chain from the broken block, auto-replant of the matching sapling, protection for player-placed logs, durability per log. |
| Player heads | Drop rate config, skin texture property copied from the victim profile, killer attribution. |
| Road speed | Mount speed multiplier while the mount stands on configured road blocks; per-block multipliers; no effect on foot by default. |
| Item stacking | Merge radius, max stack size, despawn age, merge on hopper pickup, deterministic merge order. |

Acceptance per feature: rule unit tests, one headless-world integration test,
documented config keys, and a two-region isolation test. Implementation:
`crates/horizon-gameplay`, config reference `docs/phase-1.md`. Shipped flags
remain `false` for controlled rollout.

## Phase 2 - Teleport + progression `[x]`

Homes, warps, `/tpa` with warmup/cooldown/cancel-on-move, cross-server-ready
persistence; job XP/money for mining, woodcutting, fishing, building; levels,
prestige, economy hooks. Teleport must not deadlock a region tick; job payout
must be idempotent (Phase 0 transaction ids).

Implementation: `crates/horizon-progression`, config reference
`docs/phase-2.md`. `request` never mutates the world; `complete` runs on the
target region's tick with cross-region work posted to that region. Job payouts
are idempotent by event id and use Phase 0 ledger transaction ids. Shipped flags
remain `false` for rollout.

## Phase 3 - Custom-item engine `[x]`

Resource-pack engine (model/item overrides, note-block custom blocks, armour
and emote rendering, hosted pack with SHA-1 auto-download), then activators,
abilities, cooldowns, charges, per-item variables and `custom_data`
round-trip through inventory save, chest transfer and piston move.

Implementation: `crates/horizon-customitems`, config reference
`docs/phase-3.md`. Packs are deterministic ZIPs with a SHA-1 manifest served by
a small HTTP host; publishing replaces the current pack without a restart.
Custom item state lives in `custom_data` and is preserved byte-for-byte through
saves, chest transfers and the Phase 2 piston pipeline. Shipped flags remain
`false` for rollout.

## Phase 4 - Automation `[x]`

GUI spawners producing items/XP (tiers, buffer, redstone control), configurable
auto-mines (region, timer, output containers, permissions), storage networks
(chest linking, input/sorting/misc routing, terminal). Target: 1,000 linked
chests route in under 1 ms per insertion; no duplication across concurrent
region insert/extract; restart-safe.

Implementation: `crates/horizon-automation`, config reference
`docs/phase-4.md`. The network uses item/filter indexes and a round-robin input
cursor; a versioned snapshot rebuilds everything on load. Auto-mines buffer
overflow instead of dropping items. Shipped flags remain `false` for rollout.

## Phase 5 - Ops/security `[x]`

Packet-level ore obfuscation in the chunk encoder (never mutate world blocks),
combat tagging with logout penalty, permission-driven chat formatting, chunk
pregenerator with pause/resume/progress.

Implementation: `crates/horizon-ops`, config reference `docs/phase-5.md`.
Obfuscation emits a deterministic palette/indices section for cave and light
modes; the world is read-only. Combat tags carry logout and teleport penalties;
chat prefixes/suffixes come from the permission store and user text is escaped;
the pregenerator processes a bounded slice per tick and yields to gameplay.
Shipped flags remain `false` for rollout.

## Phase 6 - Voice `[x]`

Separate process: UDP service, Opus encode/decode, proximity routing, group
chats, client-mod handshake. 20 concurrent speakers, <50 ms routing latency per
datagram (codec and UDP excluded), no tick impact.

Implementation: `crates/horizon-voice` plus the standalone `horizon-voice`
binary, config reference `docs/phase-6.md`. The service has no game-tick
dependency; Opus is loaded at runtime, and a client-side jitter buffer handles
reordering. Shipped flag remains `false` for rollout.

## Feature A - Faster redstone `[x]`

Native redstone accelerator, spec in `docs/HORIZON-REDSTONE-STORAGE.md` section 1.
Dedupe per tick, union-find wire networks, NetId propagation capped at 15,
vanilla expansion order and `updateDepth` 512, per-region budget 131072 with
spill, boundary policy, metrics and `/redstone hotspot`.

Implementation: `crates/horizon-redstone`, documentation `docs/feature-a.md`.
Reference and fast engines replay six scenarios for 10,000 ticks with identical
traces; the fast engine is >3x cheaper on the clock, instant-wire and
1,024-observer workloads. Shipped flag remains `false` for rollout.

## Feature B - Pushable storage `[x]`

Piston move pipeline for block entities, spec in
`docs/HORIZON-REDSTONE-STORAGE.md` section 2. Preserves Items, CustomName, Lock,
furnace timers, hopper cooldown, dropper disabled and shulker contents.
Refuses occupied destinations, needs both double-chest halves, defers or
cancels cross-region moves, denies sticky pull by default.

Implementation: `crates/horizon-storage`. The section 2.1 pipeline, the 2.2
preservation table and all ten section 2.6 tests pass (item equality, furnace
continuity, shulker contents, hopper cooldown, dropper flag, occupied
destination, double chest/boundary, 100-push leak, cross-region defer, restart),
plus named/locked barrel and every-kind round trips. Shipped flag remains
`false` for rollout. Non-container blocks terminate the chain and are validated
as the destination, which makes the item 6 "stone at the destination" refusal
possible.

## Datapacks `[x]`

Functions, loot tables, advancement triggers, density functions and
noise settings so the 1.20.1 packs (minecarts, timber, tectonic,
anti-seed-crack) run unchanged.

Implementation: `crates/horizon-datapack`, documentation `docs/datapacks.md`.
Folder and deflated-zip packs (pack_format 15) are loaded with namespace
overrides; functions/tags/macros, loot tables, advancement requirements and
worldgen density/noise registries are parsed. The four pack shapes load together
in tests. Command execution is delegated to the server command sink.

## Deliberately not ported

PerfoBooster, MasterOptimizer, NoLag RamFixer, LagFixer, spark, and the
GC/RAM halves of SmartOptimizer and OptimizationForLB are JVM-only and are
replaced by scheduler telemetry. TPS-reactive view/simulation distance,
mob-AI throttling, mob stacking and a redstone update limiter, if profiling
shows a need, live in the scheduler rather than as plugins.
