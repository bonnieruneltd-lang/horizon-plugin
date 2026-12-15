# Review — I2a world model and chunk wire format

- Reviewer: lead developer
- Author: server integrator (integrator2)
- Files: `crates/horizon-server/src/world/{mod,registry,palette,section,
  heightmap,light,chunk,reader,fixture}.rs`, `src/world.rs` removed,
  `tests/chunk_goldens.rs`, `tests/spec/**`, `tests/fixtures/chunk/**`,
  `horizon-nbt` dependency

## Decision

```
Decision: APPROVE as I2a (a socket-free codec + world model), NOT as "a client
          now sees terrain" — see the id caveat below.
Scope: world model and chunk bytes only. No join, no streaming, no region
       wiring, no sockets, no flag.
Evidence verified (commands + result, run by the reviewer):
       cargo fmt --all -- --check                            -> exit 0
       cargo clippy --workspace --all-targets -- -D warnings -> exit 0
       cargo test --workspace                                -> 552 passed, 0 failed
       (518 before this slice; +34, chunk_goldens and the unit tests included)
Blocking issues: none for the slice
Non-blocking notes:
       - **Ids are Horizon's, not vanilla's.** `registry::BlockState` ids are a
         stable Horizon table; a 763 client resolves palette entries against
         its own block-state registry, so the bytes are structurally correct and
         the blocks render wrong until the Horizon -> vanilla 763 state map
         lands (I2b/I3). The module doc says this explicitly; do not let a later
         PR describe a chunk as "vanilla-identical" before that map exists.
       - Biome ids are indices into the dynamic registry that Join Game
         declares; the fixture pins `TEST_BIOME` and I2b must declare it.
       - The chunk payload covers heightmaps, sections, block entities, trust
         edges and the light masks/arrays; chunk streaming order is I2b.
Risk / rollback: additive module, no persisted state, no flag.
```

## What is proven here

- The paletted container in all three modes (single 0-bit, indirect 4–8,
  direct 9–15) with long packing that never crosses a long boundary, canonical
  empty-section encoding and byte-stable decode/encode round trips.
- A deterministic test chunk whose section bytes and full chunk payload are
  pinned as fixtures, so a codec change is a reviewed byte diff rather than a
  silent drift.
- Hostile bits-per-entry, palette lengths, data lengths and light masks are
  refused with an error, never a panic and never an unbounded allocation.

## What is deliberately not here

Join Game, position, chunk streaming, movement, region ownership of a live
chunk — all I2b. Until I2b lands the binary still stops after keep-alive, which
is why the milestone status in `docs/server-integration-plan.md` says a vanilla
client cannot join a world yet.
