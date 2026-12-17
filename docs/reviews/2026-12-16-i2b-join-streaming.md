# Lead developer review — I2b (join + streaming)

- Decision: **APPROVE** (merge to `main`; no feature flag changes)
- Date: 2026-12-16
- Milestone: I2b — Join Game, position, chunk streaming (plan § I2, second half)
- Branch: `wip/i2b-join-streaming` from `fc322f2`; merged commits
  `4090a21`, `c5d80a3`, `bc52232`, `f72efaf`, `d9a454b`
- Authors: server integrator (server + client golden), bug tester (probe suite and
  the process-harness fix), lead developer (ADR-0002)

## Scope

One milestone: a protocol-763 client can log in **and join**. Specifically:

- `net/join.rs` — Join Game (`0x28`) with registry/dimension NBT, the dynamic
  biome list, world name, gamemode/view/sim distance; Set Center Chunk (`0x4e`);
  Synchronize Player Position (`0x3c`); the join sequence.
- `net/outbound.rs` — per-connection bounded outbound queue, drained from the
  connection select loop, never from a region tick.
- `world/vanilla.rs` — Horizon → vanilla 763 block-state id mapping, with an
  explicit caller-supplied palette policy set (ADR-0002).
- `crates/horizon-probe/tests/join_stream.rs` — independent join/stream suite.
- `crates/horizon-server/tests/common/mod.rs` — process output drain fix.
- ADR-0002 (`docs/adr/ADR-0002-client-chunk-bytes.md`).

No crate outside `horizon-server` production code, `horizon-probe` tests and the
ADR changed. No flag flipped: `data/horizon_world_rules.toml` still ships every
gameplay flag `false`, and the binary still logs `flags_enabled=0`.

## Evidence verified (commands I ran on this tree, not pasted)

On `main` at `20c230f` before the merge, as the baseline:

```
cargo fmt --all -- --check                      exit 0
cargo clippy --workspace --all-targets -- -D warnings   exit 0
cargo test --workspace                          552 passed, 0 failed
```

On `d9a454b` (branch tip):

```
cargo fmt --all -- --check                      exit 0
cargo clippy --workspace --all-targets -- -D warnings   exit 0
cargo test --workspace                          590 passed, 0 failed, 2 ignored (140 suites)
cargo test -p horizon-probe --test join_stream -- --ignored join_game_must_be_present_after_login
                                                1 passed, 0 failed
```

The last command is the decisive one: it is the probe's *spec* client driving a
real TCP login and join, asserting Join Game is **present** (absence is a
failure, not a skip), then checking the chunk sections and light. It passes.

## What I checked, and what the review found

1. **The checkpoint's two S2 wire bugs are fixed and pinned**: Set Center Chunk
   writes two VarInts (2-byte body) and Synchronize Player Position is 34 bytes
   with no `dismount_vehicle` byte. Both are asserted on decoded bodies.
2. **The palette question is settled by ADR-0002 and the code matches it.**
   Revision 1 of that ADR said the client path should reuse
   `fixture::policies()`. The integrator found that impossible before writing
   code — a 9-bit direct container holds values `0..=511` and the mapped vanilla
   ids do not (glass `519`, sandstone `535`, deepslate `22450`) — and the ADR was
   rewritten. The client stream is its own contract: translated ids, `Auto`
   policies spelled at the join call site, its own pinned golden
   (`tests/fixtures/chunk/client_column_0_0.hex`, an 11 783-byte body), while the
   I2a world-model golden over Horizon ids is untouched. Two artifacts, two
   contracts, no document disagreeing.
3. **The probe rewrite is a spec correction, not weakened evidence.** It asserts
   the shapes from the ADR (section 0 single-value vanilla stone; section 1
   indirect 4-bit with `[125, 1, 22450]`; section 2 indirect 4-bit with all 12
   mapped ids; sections 3–23 empty at 0 bits), the mapped heightmaps, the light
   masks, full frame consumption, a byte-identical second join, and a keep-alive
   after the chunk. It is an independent decoder and does not read the server's
   fixture files, so its agreement with the golden is meaningful. The old
   assertions it dropped described the world-model spec (Horizon ids, forced
   9-bit direct), which no client ever receives.
4. **The gate itself was broken, and I blocked on it.** My first full run on
   `f72efaf` came back red in `binary_lifecycle`: captured stderr was empty.
   Root cause was a real harness defect — `ServerProcess::wait_exit` returned as
   soon as the child was reaped while `pump()`'s detached reader threads were
   still draining the pipes, so any test reading output after exit raced the
   victim's last writes. The bug tester fixed it by keeping and joining both pump
   handles. Measured evidence (probabilistic, not deterministic, as reported):
   1 of 10 suite runs failed before the fix, 0 of 20 after. I re-ran the full gate
   myself after the fix; it is green.
5. **Region/lock and data invariants**: no global mutable world state was added;
   the outbound queue is per connection and drained on the connection select
   loop, not from a tick; no lock is held across `await`; nothing in this
   milestone persists, so no save-path change is in scope.
6. **Failure test genuinely failed on the parent**: the rewrite's predecessor
   failed for the documented reason (section 2 arrived indirect at 4 bits, the
   old assertion demanded direct at 9), and the new suite passes on the fix.

## Non-blocking notes

- The client golden is a blessed snapshot; its value comes from the independent
  probe decoder asserting the same contract. A future change that alters the
  stream quietly now fails a test.
- The mapping table holds 12 registry states and a missing mapping is
  `NoVanillaMapping` (an error, never air) — deliberately strict, and it will
  have to grow with the world model in I3+.
- `join_stream.rs` keeps a diagnostic `wire_dump_of_the_play_bootstrap` test
  `#[ignore]`d on purpose; it prints, it does not assert.

## Known gaps carried out of this milestone

- Only the **fixture column** is streamed, once, at join. There is no chunk
  store, no view-area computation and no unload on leave; those belong with the
  real world (I3).
- **No vanilla-client run happened in this environment.** The evidence is golden
  bytes plus the independent spec client. A real 1.20.1 client remains required
  before any flag flips (I10), and this record does not claim otherwise.
- This sandbox has 1 CPU / ~1.5 GB RAM; long workspace runs are slow and the
  process-spawning tests are load-sensitive (the race fixed here was one symptom).

## Risk / rollback

The change is additive: a join sequence, an outbound queue and one mapping module
in `horizon-server`, plus tests. No persistence, no flags, no public library API
change outside the server crate (ADR-0002 decision 5 explicitly kept the change
out of `ChunkColumn`). Rollback is `git revert` of the merge commit; nothing on
disk is affected because nothing in this milestone writes state.
