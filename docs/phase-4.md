# Phase 4 configuration keys

Automation settings live under `[phase4]`. Parsing is strict; shipped flags are
`false` for controlled rollout.

## GUI spawners `[phase4.gui_spawners]`

| Key | Default | Meaning |
| --- | --- | --- |
| `enabled` | `false` | Enable spawners. |
| `default_tier` | `basic` | Tier used when none is specified. |
| `buffer_capacity` | `576` | Global item/XP buffer cap. |
| `tiers.<name>` | - | Tier definitions. |

Tier fields: `interval_ticks`, `items_per_cycle`, `xp_per_cycle`, `max_buffer`,
`item`, and `redstone_mode` (`ignore`, `powered`, `unpowered`).

`Spawner::tick` accumulates progress, emits whole cycles while buffer space
exists, and clamps progress at one interval when full so collection cannot cause
an unbounded burst. `gui()` returns the tier, progress percent, buffer contents,
activity and redstone mode for the spawner UI.

## Auto-mines `[phase4.auto_mines]`

| Key | Default | Meaning |
| --- | --- | --- |
| `enabled` | `false` | Enable auto-mines. |
| `default_interval_ticks` | `200` | Default timer. |
| `max_blocks_per_cycle` | `8` | Default blocks per cycle. |
| `permission` | `horizon.automine` | Required permission node. |

Instances carry `min`/`max` block bounds, a `region` id, interval and blocks per
cycle. Mining is region-local, bounded by the cuboid, and routes drops through
the linked storage network. If the network is full, the remainder is held in a
pending buffer and flushed before any further mining, so nothing is duplicated
or lost.

## Storage networks `[phase4.storage_networks]`

| Key | Default | Meaning |
| --- | --- | --- |
| `enabled` | `false` | Enable networks. |
| `chest_slots` | `27` | Slots per linked chest. |
| `max_stack` | `64` | Max stack per slot. |
| `terminal_permission` | `horizon.storage.terminal` | Terminal access node. |
| `sorting_enabled` | `true` | Honour sorting filters. |
| `misc_fallback` | `true` | Use misc chests when input is full. |
| `max_chests_per_network` | `4096` | Link limit. |

### Routing

Chests have a role (`input`, `sorting`, `misc`) and sorting chests have item
filters. `insert` tops up existing matching stacks first, then routes by mode:

- `auto`: filtering sorting chests → input chests → misc fallback;
- `input`, `sorting`, `misc`: explicit single-role routing.

The network keeps item-key, item-id and filter indexes plus a round-robin input
cursor, so the common insert path does not scan all chests. `terminal_list`
aggregates contents and `terminal_withdraw` extracts exact item NBT.

### Persistence and concurrency

`NetworkSnapshot` (versioned JSON) contains every chest, role, filter and slot.
`StorageNetwork::save` uses the phase 0 atomic writer; `load` rebuilds all
indexes. A network spanning regions must be owned by one coordinator lock (the
tests use `Arc<Mutex<StorageNetwork>>`), which makes insert/extract atomic and
conserves every item under concurrent two-region access.

## Verification

`cargo test -p horizon-automation` covers routing/roles, NBT items, terminal
access, max limits, atomic save/reload, corruption rejection, spawner timers,
buffers and redstone modes, auto-mine timers/permissions/region isolation/
pending buffering, concurrent conservation, and the 1,000-chest routing latency
target. `cargo run --release -p horizon-bench -- automation` reports the phase
numbers.
