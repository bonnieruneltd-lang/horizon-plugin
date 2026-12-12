# Horizon redstone and pushable-storage specification

This is the behaviour contract for Feature A (faster redstone) and Feature B
(pushable storage). It is clean-room: it describes observable vanilla behaviour
plus the optimisations Horizon is allowed to make. Both features ship behind
`redstone.faster_redstone` / `storage.pushable_storage` (default `false`) until
their acceptance suites pass.

## 1. Faster redstone

### 1.1 Update queue

- A region has one dedupe queue per tick. A position is enqueued at most once
  per tick; re-powering the same block does not grow the queue.
- Each entry carries the vanilla update order key: `updateDepth` (0..=512) and
  expansion order. Entries are dispatched by ascending `updateDepth`, then by
  insertion sequence (stable). A depth > 512 is clamped to 512.
- Neighbour expansion always uses the vanilla order: North, East, South, West,
  DOWN, UP. The relative offset applies to the block being updated.
- The queue is drained until empty or the region budget is exhausted. On
  exhaustion the remaining entries spill to the next tick in their original
  order; they are never dropped.

### 1.2 Wire networks

- Redstone dust connectivity (a wire network) is a union-find over loaded wire
  positions. `NetId` is a dense `u32` assigned per network.
- The union-find is rebuilt only when topology changes: wire place/break, or a
  block adjacent to a wire changing between conductive/non-conductive. Signal
  changes alone never rebuild the network.
- Signal propagation runs on the `NetId` graph, not per-position BFS. A
  network's signal is capped at 15. Powered wire loses 1 per block along the
  network; a network re-powered by a stronger source is re-propagated once.

### 1.3 Budget, boundary and telemetry

- Per-region per-tick budget: 131072 update steps (config
  `redstone.per_region_tick_budget`). One step = one block update dispatch.
- Region-boundary updates use `redstone.boundary_policy`:
  - `lock`: acquire the neighbour region's lock in ascending `RegionId` order
    and apply synchronously; the source waits.
  - `defer` (default): post the update to the neighbour region's next tick.
  - `deny`: drop the update and count it; only allowed for explicitly
    configured unsafe edges.
- Metrics: updates dispatched, deduped, spilled, deferred, denied, queue depth
  high-water mark, network rebuilds. `/redstone hotspot` lists the top
  positions by dispatched updates with their region and tick.

### 1.4 Parity requirement

Six parity scenarios are replayed for 10,000 ticks against the reference
engine (a straightforward vanilla-order implementation in the test harness):

1. 15-block dust line fed by a lever (signal decay and re-power).
2. Four-way dust fan-out (North/East/South/West expansion order).
3. Dust column with DOWN/UP order (vertical propagation).
4. Torch inverter loop.
5. Repeater delay chain (1..4 tick delays).
6. Observer clock / 1-tick pulse.

Block-state traces (position, block, power, tick) must be identical. The graph
engine must additionally be at least 3x cheaper (update steps) than the
reference on: a clock, a 0-tick/instant wire line, and a 1,024-observer array.

## 2. Pushable storage

### 2.1 Pipeline

`piston_move` runs, in order:

1. **Collect** the push chain (max 12 blocks). Sticky pull is denied by default.
2. **Snapshot** every block entity in the chain into `Arc` values.
3. **Validate** the destination: every destination position must be air or
   replaceable, no entity blocks the move, and both halves of a double chest
   must be present and move together.
4. **Clear** from the farthest block to the piston head first.
5. **Place** the blocks and block states at the destinations.
6. **Restore** each block entity from its snapshot (same NBT).
7. **Notify** neighbours in vanilla expansion order (section 1.1).

A move is atomic from the item-accounting point of view: before `clear`, all
snapshots are held in memory; any validation failure aborts with no change.

### 2.2 Preserved data

Items and slot indices, `CustomName`, `Lock`, plus:

- Furnace/Blast Furnace/Smoker: `BurnTime`, `CookTime`, `CookTimeTotal`,
  `RecipesUsed`.
- Hopper: `TransferCooldown`.
- Dropper/Dispenser: `Disabled` (Horizon extension kept from the source BE).
- Shulker box: full `Items` contents.

All other unknown NBT fields are preserved verbatim so a moved container is
byte-identical.

### 2.3 Refusals

- Destination occupied by a non-replaceable block: refuse the whole move (no
  merge, no item loss, no partial push).
- Double chest: require both halves. A push that would split the pair is
  refused unless `storage.allow_double_chest_half = true`.
- Destination in an unloaded chunk or another region: `cancel` or `defer` per
  `storage.cross_region_move`; `allow` is only valid when the target region is
  loaded and locked in ascending `RegionId` order.
- A block entity that cannot be snapshot/restored (unknown type id): refuse;
  never move it as an empty container.

### 2.4 Region safety

The whole chain is owned by one region per tick. For a boundary push the two
regions are locked in ascending `RegionId` order, or the move is posted to the
destination region (defer). No lock is held across `await`; the pipeline is
synchronous in the region tick.

### 2.5 Restart safety

After `place`/`restore`, the destination chunk is marked dirty and saved with
temp-file + fsync + rename. A `kill -9` immediately after a push leaves either
the pre-push or post-push container, never both and never an empty shell.

### 2.6 Acceptance tests (ten)

1. **Item-for-item equality**: chest with named, damaged, custom-data items is
   pushed; destination slots/ids/counts/NBT are byte-identical and the source
   is air.
2. **Mid-cook furnace continuity**: furnace with `BurnTime=1234`,
   `CookTime=88`, `CookTimeTotal=200` pushed; timers continue from the same
   values on the next tick.
3. **Shulker contents**: shulker with 27 filled slots pushed; contents and
   order survive.
4. **Hopper cooldown**: hopper with `TransferCooldown=7` keeps it after the
   move.
5. **Dropper disabled**: dropper with `Disabled=1b` keeps the flag.
6. **Occupied destination**: stone at the destination refuses the move; source
   chest and items are unchanged.
7. **Double chest**: both halves move together; splitting refuses; one chest
   exists throughout a region-boundary push (never zero, never two).
8. **No block-entity leak**: 100 pushes in one tick leave exactly the
   expected number of block entities; no orphan at cleared positions.
9. **Cross-region defer**: destination in another region with
   `cross_region_move = "defer"` applies on the target region's next tick; the
   source region tick does not block.
10. **Restart after push**: save immediately after a push, reopen the store,
    and every stack is byte-identical (checksummed snapshot).
