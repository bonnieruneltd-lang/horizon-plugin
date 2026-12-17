# Horizon completion status

All specified phases and features are implemented and merged to `main`:

| Item | PR | Code | Acceptance evidence |
| --- | --- | --- | --- |
| Phase 0 foundation | #1 | permissions, economy, NBT, block entities, text, persistence, region scheduler | 75 tests at merge; NBT all containers; SIGKILL restart; 10k BE load; permission matrix. |
| Feature B pushable storage | #2 | `horizon-storage` | Section 2.6 tests 1–10; named/locked barrel; every container kind; 100-push leak; boundary; restart. |
| Phase 1 small gameplay | #3 | `horizon-gameplay` | 34 tests; rule + headless world + two-region isolation; leaf/vein/tree/heads/roads/stacking. |
| Phase 2 progression | #4 | `horizon-progression` | 31 tests; scheduler-backed deadlock-free teleports; idempotent job payouts across restart. |
| Phase 3 custom items | #5 | `horizon-customitems` | 18 tests; atomic pack publish + live HTTP republish; custom NBT through save/chest/piston. |
| Phase 4 automation | #6 | `horizon-automation` | 26 tests; 1,000-chest network insert < 1 ms (per insertion); concurrent conservation; network restart. |
| Phase 5 ops/security | #7 | `horizon-ops` | 20 tests; cave/light parity vs reference; pregenerator fairness; combat/chat. |
| Phase 6 voice | #8 | `horizon-voice` | 17 tests; 20 speakers, routing latency < 50 ms; standalone UDP process; Opus round trip. |
| Feature A faster redstone | #9 | `horizon-redstone` | 14 tests; six 10k-tick parity scenarios; >3x on clock/instant wire/1,024 observers. |
| Datapacks | #10 | `horizon-datapack` | 23 tests; folder/deflated zip; functions/tags/macros; loot; advancements; worldgen; four pack shapes. |

Current `main` gate: `cargo fmt --check`, `cargo clippy --workspace
--all-targets -- -D warnings`, and `cargo test --workspace` (590 tests, 2
deliberately ignored: one probe diagnostic dump that prints and does not assert,
and one I2b spec-client test the lead runs explicitly with `--ignored`).

## Server integration (in progress)

The library phases above are complete and unchanged; the live server layer is
being wired on top of them. Merged so far (review records in `docs/reviews/`):

| Milestone | What works now | Evidence |
| --- | --- | --- |
| I0 | `horizon-server` binary: strict anchored config, tokio runtime, one region actor per `RegionId`, SIGTERM drain + forced second-signal exit, status ping with JSON and ping/pong echo | `docs/reviews/2026-12-15-i0-server-skeleton.md` |
| I1 | Login for protocol 763 (no Login Acknowledged — that is 764), offline UUID, zlib compression bounded before allocation, keep-alive with timeout disconnect, fuzz corpus | `docs/reviews/2026-12-15-i1-login-play.md` |
| I2a | Block registry, paletted 16³ sections (single/indirect/direct), heightmaps, light and the 0x24 Chunk Data payload with pinned goldens — socket-free | `docs/reviews/2026-12-15-i2a-world-codec.md` |
| I2b | Join Game (0x28) with registry/dimension NBT and the dynamic biome list, Set Center Chunk, Synchronize Player Position, the per-connection outbound queue and the fixture column streamed with vanilla 763 block-state ids (ADR-0002) — a protocol-763 client logs in and joins a world | `docs/reviews/2026-12-16-i2b-join-streaming.md` |

Not yet: a real chunk store, view-area streaming and unload on leave (I3),
inventory/containers/saves (I3), commands (I4), feature adapters (I5),
server-side UI wiring (I6), ops/worldgen (I7), automation/voice (I8), datapack
execution (I9), soak/rollout (I10). A client can status-ping, log in and receive
the deterministic fixture column; it cannot yet walk out of it, and no vanilla
client has been run against it. **No feature flag is enabled** and the shipped
defaults in `data/horizon_world_rules.toml` still hold every gameplay flag at
`false`.


## Configuration defaults

Foundation services and datapack loading are enabled. Gameplay/custom-item/
automation/ops/voice/redstone/storage flags remain `false` in
`data/horizon_world_rules.toml`; enabling a feature is a deployment decision,
and every component is already tested with the flag on. Do not enable a
feature before its server adapter (world/chunk/command/network layer) is
wired; the library behaviour is complete and parity-tested independently.

## Integration boundaries

Server integration is delegated to the playbooks in `AGENTS.md`
(`agents/server-integrator.md`, `agents/ui-developer.md`,
`agents/bug-tester.md`, `agents/feature-implementer.md`) with the milestone plan
in `docs/server-integration-plan.md`; `agents/lead-dev.md` is the independent
review and release gate, and `agents/persona-architect.md` is the persona
architect, who maintains the agent playbooks. The remaining work is the live
protocol/world/chunk/command/packet layer, not the feature engines.

- `horizon-storage` and `horizon-redstone` operate on explicit world traits
  (`PistonWorld`, `ChunkWorld`/`BTreeMap` world); a chunk/world adapter is the
  remaining server wiring.
- `horizon-datapack` delegates non-`function` commands to a `CommandSink`; the
  server command dispatcher plugs in there.
- `horizon-customitems` serves a real HTTP pack and validates the pack
  structurally; applying it requires a running vanilla client.
- `horizon-voice` is the standalone `horizon-voice` process and does not touch
  the game tick loop.

## Benchmarks

Phase 0–6, Feature A and datapack numbers are in `bench-phase0.txt` through
`bench-phase6.txt`, `bench-feature-a.txt` and `bench-datapacks.txt`. Run any
set with `cargo run --release -p horizon-bench -- <phase0|storage|gameplay|
progression|customitems|automation|ops|voice|redstone|datapacks>`.

## Clean-room statement

No JVM, Bukkit API, jar, decompiled source or copied asset is used. All
behaviour is implemented from the documented specification in this repository
and observable vanilla/plugin behaviour. Upstream All-Rights-Reserved projects
are not vendored; their behaviour is reproduced cleanly.
