# Server integration plan

## Decision

The remaining work is delegated to a dedicated **server integrator** agent,
with the **UI developer** owning presentation, a **bug tester** gating
correctness, a **feature implementer** handling post-roadmap features, and a
**lead developer** independently reviewing every PR and signing off merges.
Playbooks are in `AGENTS.md` and `agents/`. This is a multi-phase project; do
not pretend a library milestone is an end-to-end server.

## Baseline

All roadmap engines are merged and green, and the server integration layer has
started: I0 (skeleton, config, region set, graceful shutdown, status ping), I1
(login/play state machine, compression, keep-alive, fuzz corpus), I2a (block
registry, paletted sections, chunk data payload) and I2b (Join Game, position,
the per-connection outbound queue and the fixture column streamed with vanilla
763 ids) are merged, plus the headless client harness (`crates/horizon-client`),
so `cargo test --workspace` passes 625 tests with clippy/fmt clean and the
`horizon-server` binary serves a real 1.20.1 login **and join**, persists its
loaded region through the temp+fsync+rename store (I3a) and opens container
windows and applies clicks with an item-conservation guard (I3b1). The
engines still operate on explicit worlds/traits and need live adapters for chunks,
players, commands and packets; § Milestone status records exactly what is proven
and what is not.

## Target architecture

```
horizon-server (binary)
├── net        packet framing, VarInt, states, compression, keep-alive
├── world      block registry, chunk sections, block entities, inventory
├── region     region tick loop over horizon-region, save timer
├── adapters   PistonWorld, redstone world, gameplay world, teleport world,
│              automation world, datapack CommandSink
├── ui         menus/window packets, chat/tab/scoreboard, resource-pack offer
└── ops        anti-xray in the real chunk encoder, pregenerator, combat/chat
```

No global mutable world state; each region owns its queue. Adapters call the
tested libraries; parity semantics are not rewritten.

## Milestones

### I0 — Server skeleton + status ping

- `horizon-server` binary, config load, tokio runtime, region scheduler set,
  graceful shutdown.
- Status ping: handshake, status request/JSON and the ping/pong `long` echo. Ids
  are **state-scoped**; do not copy them into prose. ADR-0001 I0 item 3 is the
  contract and the codec goldens are the authoritative id table. Also the codec
  primitives it needs (VarInt/VarLong, frame length, bounds); malformed input
  must not panic.
- Acceptance: the **full ADR-0001 I0 proof list** — status ping including the
  echo, invalid-config exit, double SIGTERM, different cwd, codec goldens with
  malformed no-panic, `ui_boundary`, clean gate, no flag flipped. Do not accept
  I0 against a subset of this section.

### I1 — Login/play state machine

- Login/play states, compression, keep-alive, disconnect. Status is **not**
  duplicated here; I0 owns handshake + status.
- Extended bounds and a fuzz corpus beyond the I0 goldens: malformed
  VarInts/packets, oversized lengths, no panic/OOM.
- Acceptance: fuzz corpus beyond the I0 goldens, no panic/OOM, and replays of
  the I0 golden byte traces (I1 does not recreate them).

### I2 — World + chunk streaming

- Block registry, 16³ palette sections, chunk load/unload, block entities.
- Player join/leave, chunk view streaming, basic movement.
- Acceptance: vanilla 1.20.1 client connects, sees a deterministic test chunk,
  disconnect is clean; chunk unload/reload byte-stable.

### I3 — Inventory, containers and saves

- Player inventory, container open/save, container block-entity adapters.
- Wire `horizon-persistence` with per-region dirty tracking and save timer.
- Acceptance: item byte-identity through inventory/container/save/restart;
  kill -9 server test.

### I4 — Commands and permissions

- Command tree/dispatcher, permission checks through `horizon-permissions`,
  `/help`, `/tp`, `/say`, plus datapack `CommandSink`.
- Acceptance: permission matrix through the server; function command execution;
  no command bypass.

### I5 — Feature adapters

- Storage `PistonWorld`/region locks, redstone chunk world, gameplay world,
  teleport service, economy/job event hooks, automation worlds.
- Acceptance: existing section 2.6/parity/feature tests rerun through live
  adapters; two-region isolation; deferred teleports do not block ticks.

### I6 — UI surfaces

- Menus/window items/click handling, chat/tab/scoreboard, resource-pack offer
  and download, spawner/terminal views, custom-item overrides.
- Acceptance: packet golden tests, click-desync and duplication tests,
  vanilla-client pack application without restart.

### I7 — Ops and worldgen

- Anti-xray in the real chunk encoder (cave/light parity, no world mutation),
  pregenerator over real chunk generation, combat tagging/chat formatting.
- Acceptance: byte-level chunk parity for the six test scenes; pregenerator
  tick fairness; combat logout penalty end-to-end.

### I8 — Automation and voice integration

- Spawner GUI/terminal, auto-mine world + output routing, storage network
  terminal access; voice offer/handshake metadata and client-mod documentation.
- Acceptance: automation tests through the live world; voice process independent
  of tick, 20-speaker latency; no item duplication.

### I9 — Datapack execution

- Full command subset needed by the four packs, loot integration, advancement
  triggers, density/noise evaluation for worldgen.
- Acceptance: four pack fixtures run end-to-end; unsupported syntax reported
  without breaking join; restart-safe.

### I10 — Soak, security and rollout

- 24h soak with players, region hops, saves, kill -9 injections.
- Packet fuzz, datapack zip-bomb/traversal, permission bypass, rate limits.
- Enable flags one at a time behind end-to-end tests, in this order: foundation
  services (already on), storage, gameplay rules, teleport/jobs, automation,
  custom items, redstone, ops, datapacks-command, voice.
- Acceptance: no S1/S2 bugs, tick budget benchmarks, restart matrix, runbook.

## Milestone status

Updated by the lead developer at each merge; evidence is the review record, not
a prose claim. "Merged" means the gate and the listed acceptance evidence are
on `main`; nothing here enables a feature flag.

| Milestone | State | Evidence (review record) | Known gap |
| --- | --- | --- | --- |
| I0 skeleton, config, region set, shutdown, status ping | **merged** (`7f4f71d`) | `docs/reviews/2026-12-15-i0-server-skeleton.md`: ADR-0001 I0 proof list, independent spec client, invalid-config matrix, double SIGTERM | — |
| I1 login/play, compression, keep-alive, fuzz | **merged** (`ccb4169`) | `docs/reviews/2026-12-15-i1-login-play.md`: real-socket login with offline UUID, 2 GiB compression bomb refused, timeout disconnect, 256-case seeded fuzz via the independent probe | play accepts keep-alive only; no world |
| I2 world model + chunk codec (I2a) | **merged** (`8049ba8`) | `docs/reviews/2026-12-15-i2a-world-codec.md`: paletted container in all three modes, chunk payload goldens, byte-stable reload, hostile input refused | block/biome ids are Horizon ids, not vanilla's yet; join + streaming (I2b) |
| I2b join + streaming | **merged** (region tip `d9a454b`) | `docs/reviews/2026-12-16-i2b-join-streaming.md`: Join Game 0x28 with registry/dimension NBT and the dynamic biome list, Set Center Chunk, Synchronize Player Position, per-connection outbound queue, Horizon→vanilla id mapping with an explicit palette policy (ADR-0002), translated-client golden, spec client joins and sees the column, probe rewrite, process-harness drain race fixed (1/10 → 0/20 measured) | only the fixture column is streamed, once at join: no chunk store, no view-area streaming, no unload on leave (I3); no vanilla client run yet |
| I3 inventory/containers/saves | **I3a + I3b1 merged** (`e412625`) | `docs/reviews/2026-12-17-i3a-chunk-store.md`, `docs/reviews/2026-12-17-i3b1-container-windows.md`: region payload API, dirty tracking, config-driven save timer, metadata-bounded reads, mid-write SIGKILL evidence, and connection-owned inventory plus container windows/clicks with a conservation guard and stale-contents compare-and-set | I3b2 (container persistence through the store and restart byte-identity) not started; item registry covers `minecraft:stone` only; the test chest is a synthetic block entity because the block-state registry has no chest mapping; no vanilla client run |
| I4 commands/permissions | not started | — | needs I2 |
| I5 feature adapters | not started | — | needs I2–I4 |
| I6 UI surfaces | **partly merged**: payload crate, menus, pack, tab list, id table | `docs/reviews/2026-12-15-merge-ui-and-adr.md`, `...-play-id-table.md` | no server-side wiring yet (I3/I6) |
| I7 ops/worldgen | not started | — | needs I2 |
| I8 automation/voice wiring | not started | — | needs I5 |
| I9 datapack execution | not started | — | needs I4 |
| I10 soak/security/rollout | not started | — | no flag may flip before it |

A protocol-763 client can status-ping, log in and now **join**: it receives Join
Game, a position and the deterministic fixture column, and its disconnect is
clean. What it cannot do is leave that column — there is no chunk store or
view-area streaming yet, and no real vanilla client has been run against it in
this environment. A headless protocol-763 client harness (`crates/horizon-client`)
is now merged and drives the real server binary in acceptance tests: it status-pings,
logs in, joins, decodes the fixture column (11,783-byte body), answers keep-alives
and closes cleanly. It is an independent implementation, not a vanilla client, so it
does not close the definition-of-done gap by itself. That gap is why no gameplay
flag is enabled.

## Parallel tracks

| Track | Owner | Starts at | Notes |
| --- | --- | --- | --- |
| Integration milestones I0–I10 | Server integrator | now | Reviewed by lead developer before each merge. |
| UI packet/view models | UI developer | I1 | Golden packet codecs and view snapshots before world wiring. |
| Headless client harness | Bug tester | merged | `crates/horizon-client/**` (protocol-763 client + `horizon-client` binary) is the acceptance vehicle for every later milestone; it is not a vanilla client. |
| Bug harness/fuzzing | Bug tester | now | NBT, containers, economy, scheduler, datapack zip, voice packets. |
| World/chunk | Server integrator | I0 | Integrator only; UI consumes world APIs. |
| Feature implementation | Feature implementer | I5 | New features wait for live adapters and a feature flag rollout. |
| Baselines and measurement protocol | Optimizer | now | `bench-encode-cost.txt` baselines the region encode/decode path (release: 1.17 ms/column encode); re-baseline the grandfathered single-run numbers; median/spread co-sign on every perf claim. |
| Voice client-mod docs | Server integrator | I8 | Standalone process already complete. |

## File ownership

- Integrator: `crates/horizon-server/**`, `Cargo.toml` server entry, world/chunk
  modules, command tree, server config defaults.
- UI: `crates/horizon-text/**`, `crates/horizon-ui/**` (view models and
  protocol-763 payload encoders; no socket, no framing), resource-pack offer/UI.
- Bug tester: `crates/*/tests/**`, root `tests/**`, fuzz harnesses, the headless
  client harness (`crates/horizon-client/**`); bug reports.
- Feature implementer: new feature crate/module + its tests/docs, plus a
  proposed workload; the optimizer owns the `crates/horizon-bench/**` harness
  entry and the co-signed number.
- Lead developer: `AGENTS.md`, `docs/server-integration-plan.md`, `docs/adr/**`,
  review notes; no feature code.
- Persona architect: `agents/**` (all playbooks), `prompts/**` (brief/prompt
  templates and versioning), and the persona matrix in `AGENTS.md`.
- Optimizer: `bench-*.txt`, benchmark harness numbers and the measurement
  protocol.

A feature crate cannot claim a perf win without the optimizer's median/spread
co-sign.

One owner per artefact: exactly one role owns `agents/**` and `prompts/**`
(persona architect), `AGENTS.md` and this plan (lead developer), `bench-*.txt`
(optimizer), and `crates/horizon-ui/**` (UI developer). A
second claim on an owned glob is a roster bug, not a shared courtesy.

Cross-ownership changes are split into a library API PR + an adapter PR.

## Definition of done (“all plugins”)

A vanilla 1.20.1 client can join a running server and exercise every feature:
containers and pistons, gameplay rules, homes/warps/TPA/jobs, custom items and
resource pack, spawners/auto-mines/network terminal, ore obfuscation/combat/chat/
pregeneration, voice, and the four datapacks — with:
- no item loss or duplication under concurrency and restart;
- region isolation with no deadlocks;
- kill -9 safety;
- permission enforcement;
- four pack fixtures loading and executing;
- benchmark numbers meeting the protocol-compliant baselines (median/spread/
  machine, optimizer co-sign); until the re-baseline lands, only labelled
  diagnostics count.

## Risks

- Protocol/world implementation dwarfs the library work; split PRs by I-milestone.
- Chunk streaming and palette encoding are correctness-critical; golden traces.
- Region adapters can accidentally hold locks across awaits; enforced review.
- Datapack commands are a large surface; implement only what the four packs use
  first, warn otherwise.
- Vanilla-client testing needs a headless/client harness; UI golden tests and a
  manual smoke checklist must both pass.

## First ten tasks

1. `horizon-server` skeleton + status ping (I0).
2. Packet codec + fuzz tests (I1).
3. Login/play join and test chunk (I2).
4. Block registry/palette codec golden tests (I2).
5. Inventory + container open/save adapter (I3).
6. Save timer/kill -9 server test (I3).
7. Command dispatcher + permission checks (I4).
8. Storage/redstone adapters with region locks (I5).
9. UI window/click contract + desync tests (I6).
10. Anti-xray in real chunk encoder + pregenerator fairness (I7).

