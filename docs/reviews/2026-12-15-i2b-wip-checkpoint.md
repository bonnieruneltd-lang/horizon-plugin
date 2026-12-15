# WIP checkpoint — I2b join + streaming (NOT mergeable)

- Owner: server integrator (integrator2) + bug tester (probe suite)
- Branch: `wip/i2b-join-streaming`, forked from `main` at `fc322f2`
- Status: **work in progress, two open S2 wire bugs, do not merge to `main`**

This branch exists so a paused session loses nothing. `main` stays green at
`fc322f2` (552 tests); this branch is the in-flight I2b work plus the probe's
join/stream suite.

## What is on the branch

- `crates/horizon-server/src/net/join.rs` — Join Game (0x28) with the registry
  NBT, dimension identifiers, world name, gamemode/view/sim distance; Set Center
  Chunk, Synchronize Player Position and Chunk Data bodies; join sequence.
- `crates/horizon-server/src/net/outbound.rs` — per-connection bounded outbound
  queue (enqueue + drain on the connection select loop).
- `crates/horizon-server/src/world/vanilla.rs` — Horizon block id -> vanilla
  763 block-state id mapping (air 0, stone 1, dirt 10, grass_block 9,
  oak_planks 15, bedrock 79, water 80, iron_ore 125, coal_ore 127, glass 519,
  sandstone 535, deepslate 22450).
- `crates/horizon-server/src/net/{connection,play,mod}.rs`, `world/mod.rs`,
  `src/lib.rs` — wiring.
- `crates/horizon-server/tests/join_state.rs` — real-TCP join suite.
- `crates/horizon-probe/{src/nbt.rs,src/inflate.rs,src/play.rs,tests/join_stream.rs}`
  — the probe's independent NBT skipper, compressed-frame decoder and
  join/stream suite.

## Open items at the pause

Two S2 wire bugs were found by the lead's independent probe and **fixed on this
branch before the pause** (`join.rs`: Set Center Chunk now writes two VarInts;
Synchronize Player Position no longer appends a `dismount_vehicle` byte). The
re-run of the lead's spec client against the branch's binary shows:

```
0x28 body 1014 B (consumes exactly: entity 1, gm creative, prev -1,
     worlds=1, dim/world minecraft:overworld, view 2, sim 2, no death)
0x4e body 2 B   head 0000        (chunkX=0, chunkZ=0)   <- fixed
0x3c body 34 B  head 4021000000… (x=8.5, y=100, z=8.5)  <- fixed
0x24 body 11783 B, heightmaps NBT, declared data 4311 B,
     section 0 = single-value palette, value 1 (stone), 4096 non-air
```

**Still open: the section-2 palette.** The probe's independent decoder fails its
join/stream test with `section 2 is direct at 9 bits: left 4, right 9` — the
join path re-encodes the fixture with an automatic palette, so section 2 goes
out as 4-bit indirect, while `world::fixture` (I2a) specifies an explicit
9-bit direct section and `chunk_goldens` pins that. Both encodings are legal 763
wire; the question is which one the spec owns. Decide next session:
either the join path keeps the fixture's `PalettePolicy::Direct` (then the probe
assertion stands), or the I2a module doc and `join_state.rs` say the join path
re-encodes with the auto policy and the probe asserts that. Do not leave the two
documents disagreeing.

Because of that failure the branch gate is: `fmt` exit 0, `clippy -D warnings`
exit 0, `cargo test --workspace` **fails** (1 test: probe
`join_streams_the_fixture_column_in_order`). That is why this branch is not on
`main`.


## Resume steps for the next session

1. `git checkout wip/i2b-join-streaming`.
2. Fix the two bodies, pin their exact bytes, re-run `join_state.rs` and the
   probe's `join_stream.rs`.
3. Re-run the lead's spec client (join -> 0x4E 2 B -> 0x3C 34 B -> 0x4E/0x24 ->
   keep-alive echoed) and the full gate.
4. Then review/merge, and only then mark task_0006 complete. Keep the Horizon
   -> vanilla mapping caveat in the docs: the ids are mapped now, but the
   mapping table is small and any block outside it must be an error, not air.
