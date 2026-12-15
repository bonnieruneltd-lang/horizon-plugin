# Session handoff — 2026-12-15 (lead developer)

State of `main` at handoff: `d075e93` (this file), pushed to origin. Gate on the
clean tree at `cbdc968`: fmt exit 0, clippy `-D warnings` exit 0,
`cargo test --workspace` 552 passed, 0 failed. Only this document changed after
that gate run.

## Merged this session

| Commit | What | Review record |
| --- | --- | --- |
| `e7329ef` | UI payload crate (view models, menus, click, chat, tab, scoreboard, pack) | `2026-12-15-merge-ui-and-adr.md` |
| `18f3160` | ADR-0001 revision (crate shape, ui boundary, I0 proof list) | same |
| `de09f4f` | UI hardening: stale-plan item loss, outside-window click, unaccepted shift target, name control chars | same (task 0003) |
| `31f81f0` | Playbook accuracy: codec in `horizon_core::wire`, play ids in `horizon-ui` | same |
| `128dd75` | Bench re-baseline: 5 runs, median/spread/machine/toolchain | `2026-12-15-bench-rebaseline.md` |
| `7f4f71d` | **I0**: server skeleton, strict config, region set, SIGTERM drain, status ping | `2026-12-15-i0-server-skeleton.md` |
| `de09f4f`..`ebc7f8f` | Play-state 763 id table (keep alive/join/chunk/disconnect/teleport) | `2026-12-15-play-id-table.md` |
| `d7fbf12` | Independent probe crate + adversarial suite | `2026-12-15-probe-asset.md` |
| `ccb4169` | **I1**: login/play, zlib with pre-allocation cap, keep-alive, fuzz corpus | `2026-12-15-i1-login-play.md` |
| `8049ba8` | **I2a**: registry, paletted sections, chunk data payload + goldens | `2026-12-15-i2a-world-codec.md` |
| `7be2085` | Bench commit stamps + `server` workload | `2026-12-15-bench-stamp-server.md` |

## What the binary does today

Status ping (JSON + pong echo), login (offline UUID, compression, Login Success),
play keep-alive with timeout disconnect, clean shutdown. It does **not** send
Join Game or chunks, so a vanilla client logs in and sees nothing. No feature
flag is enabled.

## Second pause — I2b is on a WIP branch, not on `main`

`main` stays green at `fc322f2` (552 tests). The in-flight I2b work (Join Game,
position/chunk bodies, outbound queue, Horizon -> vanilla 763 block-id mapping)
and the probe's join/stream suite are committed and pushed on
**`wip/i2b-join-streaming`** (`4090a21`), with a full checkpoint note in
`docs/reviews/2026-12-15-i2b-wip-checkpoint.md`.

State of that branch: `fmt` 0, `clippy -D warnings` 0, `cargo test --workspace`
**fails on one probe test** (`join_streams_the_fixture_column_in_order`: the join
path re-encodes the fixture with an auto palette, so section 2 is 4-bit indirect
instead of I2a's pinned 9-bit direct; both are legal 763, so the fix is a spec
decision, not a code bug). Two S2 wire bugs found in review were already fixed
there: Set Center Chunk now writes two VarInts (2-byte body) and Synchronize
Player Position is 34 bytes again (no `dismount_vehicle` byte).

Resume: `git checkout wip/i2b-join-streaming`, settle the palette-policy
question, re-run the probe + `join_state.rs` + the full gate, then review/merge
and complete task_0006.

## Next unblocked milestone: I2b (join + streaming)

1. **Id mapping.** `world::registry` ids are Horizon ids; a 763 client resolves
   palette entries against vanilla's block-state registry. Map the fixture's
   blocks to vanilla 763 state ids (and declare the fixture's biome at its
   dynamic index in Join Game), with a pinned table test. Until this exists a
   chunk is byte-correct but renders wrong blocks — the module doc and the I2a
   review both say so; do not let a PR call it vanilla-identical early.
2. **Join Game (0x28)**: registry/dimension NBT (horizon-nbt), the dynamic
   biome list, view center/distance, then position (0x3C) and the chunk (0x24).
3. **Streaming**: per-connection outbound queue drained from the region task
   (never a tick), view-area calculation, unload on leave, and the probe gets a
   join/stream suite.
4. Then I3 (inventory/containers/saves) can start; I6's server-side wiring
   follows I3.

## Known gaps to keep honest

- **No vanilla-client E2E in this environment.** Verification is golden bytes +
  an independent spec client (`crates/horizon-probe` and the lead's Python
  probes). A real client run is still required before any flag flip.
- Bench `server` numbers are in-process, not a tick budget under load; the
  `bench-*.txt` stamp says `1a167e2 + working tree` and should be re-stamped
  now that `8049ba8` is a clean commit.
- `Login Start` name-only form is accepted as "no UUID" (documented); vanilla
  always writes the flag.
- Play accepts keep-alive only; unknown play packets disconnect with a reason
  (I2 replaces that with real dispatch).

## Team/task state

Tasks 0001–0007 and 0009/0010 are complete; task 0006 (I2) is open and I2a is
done under it. The `integrator` teammate's run loop got stuck after a cancel —
use `integrator2` (same persona, same ownership) or a fresh spawn. The
optimizer and bug-tester agents are idle and reusable.
