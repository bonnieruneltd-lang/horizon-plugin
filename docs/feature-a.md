# Feature A — faster redstone

Clean-room implementation of the redstone accelerator from
`docs/HORIZON-REDSTONE-STORAGE.md` section 1, in `horizon-redstone`. The
feature ships behind `redstone.faster_redstone = false`.

## Engines

Both engines share the same block model (`Block::{Air, Solid, Dust, Lever,
Torch, Repeater, Observer}`) and deterministic tick order:

1. process due repeater/observer events;
2. update torches/repeaters/observers from the previous tick's wire powers;
3. recompute wire powers;
4. retain changed positions for the next tick.

- **ReferenceEngine** scans every block for due events/devices/sources and
  recomputes every wire every tick. This is the straightforward vanilla-order
  reference used for parity.
- **FastEngine** keeps a device index and union-find wire networks, drains a
  deduped depth-ordered queue through the changed dust only, and recomputes only
  dirty networks. Wire power is propagated over the NetId graph and capped at
  15 (one loss per wire step).

## Update queue

`UpdateQueue` implements section 1.1:

- one entry per position per tick (duplicates counted);
- order key `(updateDepth, insertionSequence)`;
- vanilla expansion order N, E, S, W, DOWN, UP;
- depth clamped to `updateDepth` (512) with limit hits counted;
- per-tick budget; overflow is stored as spill and re-inserted next tick in
  order, never dropped;
- optional region boundaries with `lock` / `defer` / `deny`; deferred updates
  are retained for the next tick and denials counted.

## Telemetry

`EngineMetrics` exposes ticks, update steps, dispatches, dedupes, spills, max
queue depth, network rebuilds, boundary deferrals/denials and a per-position
hotspot map. `hotspots(limit)` is the `/redstone hotspot` data source.

## Parity

`crates/horizon-redstone/tests/parity.rs` replays six scenarios for 10,000 ticks
each, comparing the entire block-state map every tick:

1. 15-block dust line fed by a lever.
2. Four-way dust fan-out.
3. Vertical dust column (DOWN/UP order).
4. Torch inverter.
5. Repeater delay chain (1–4 ticks).
6. Observer pulse.

All six pass with identical traces (including internal repeater/observer
deadlines, which are absolute tick values shared by both engines).

## Performance

`tests/performance.rs` and `cargo run --release -p horizon-bench -- redstone`
compare update steps/wall time with a 12,000-wire background to expose the cost
of whole-world recomputation:

```
clock           : fast 18,000 steps, ref 48,015,000 steps, 2667x
instant wire    : fast 30,000 steps, ref 48,063,000 steps, 1602x
1024 observers  : fast 1,241,400 steps, ref 12,672,600 steps, 10.2x
```

The tests assert `reference_steps >= 3 * fast_steps` for all three accepted
workloads.

## Scope note

The modelled blocks cover the six parity scenarios and the three performance
workloads. Comparators, quasi-connectivity, pistons/observers crossing chunk
boundaries and full world integration are outside this PR; the engine operates
on an explicit `BTreeMap<BlockPos, Block>` world so the server chunk adapter can
be added without changing parity semantics. The wire network is split at region
boundaries for the boundary policy, while `ReferenceEngine` is single-region.
