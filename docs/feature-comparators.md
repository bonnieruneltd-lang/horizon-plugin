# Feature C - Vanilla comparators

Clean-room comparator semantics inside `horizon-redstone`, the largest
remaining vanilla redstone parity hole after Feature A. Library-only: no
server, chunk, protocol or container code is touched, and nothing is enabled
by default.

- User value: comparators, the block that gates almost every vanilla circuit
  (item sorters, signal-strength buses, clocks), stop being inert.
- Risk: comparator behaviour is analogue and timing-sensitive. It ships behind
  `redstone.comparators_enabled = false`; with the flag off the new block is
  byte-identically inert (blocks *and* metrics) and every existing trace is
  unchanged.
- Evidence: output/fullness golden tables, chain and side-input integration
  tests, a disabled no-op test, two-region tests, and three new differential
  scenarios that hold for 10,000 ticks between `ReferenceEngine` and
  `FastEngine`.

## Block model

```rust
Block::Comparator {
    facing: Direction,          // front / output side
    mode: ComparatorMode,       // Compare | Subtract
    powered: bool,              // latched "output is on"
    pending: Option<(u64, bool)>,
}
```

`facing` is the output side, so the rear (input) side is `facing.opposite()`
and the two sides are perpendicular to `facing` (`comparator::sides`). `pending`
follows the existing `Repeater` pattern: an absolute engine tick plus the value
to latch. `Block::comparator(facing, mode, powered)` is the constructor.

`Block::power()` reports `15` for a powered comparator (the strongest signal the
variant can carry). The analogue value is *not* stored in the block state; it is
computed from live inputs when the comparator is dispatched into adjacent dust
(see below).

## Semantics

From the documented vanilla rules (Minecraft Wiki, Redstone Comparator; the same
rule set the Java `ComparatorBlock` follows):

- Rear input is the strength behind the comparator (`facing.opposite()`).
- Side inputs are the two signals on the comparator's left and right; only the
  *strongest* of the two is used.
- If the rear input is `0`, the output is `0`.
- If the strongest side input is *greater* than the rear input, the output is
  `0`.
- **Compare mode**: output the rear input, i.e. pass it through.
- **Subtract mode**: output `rear - strongest side`, saturating at `0`.

Which collapses to the two documented rules implemented in
`comparator::output`:

```rust
Compare  => if rear >= side_max { rear } else { 0 }   // 0 when rear == 0
Subtract => rear.saturating_sub(side_max)             // 0 when rear == 0
```

The difference only shows when a side input is present and weaker than the
rear: `(rear 12, side 5)` gives `12` in compare mode and `7` in subtract mode.

Inputs that this crate can read: adjacent dust (its current strength), an
adjacent lever (`15` when on) and another comparator (its live output, read
recursively up to `comparator::MAX_READ_DEPTH` hops so feedback loops terminate
deterministically instead of overflowing the stack).

## Tick unit

One engine tick is one **redstone tick** (two game ticks at 20 TPS). This is the
unit the crate already uses for `Repeater::delay` (a vanilla repeater delay of
1-4 redstone ticks), and `ComparatorSettings` does not change it.

`comparator::DELAY_TICKS = 1`, so a comparator latches its output one engine
tick after it observes a change. Combined with the engine's fixed per-tick
order (process due events, update devices from the previous tick's wire powers,
recompute dust) a lever that switches on is visible on the comparator's output
after two engine ticks: one tick for the rear dust to reach the comparator, one
tick for the comparator to latch and drive its front dust. The test
`one_engine_tick_latch_delays_the_output` pins tick 2 = still off, tick 3 = on.

Consequence for the server adapter (integrator): the region tick loop must drive
`horizon-redstone` once per **redstone tick**, i.e. once every two game ticks.
Driving it once per game tick would halve every delay in this crate relative to
vanilla. That wiring decision belongs to the integrator and is not made here.

Documented deviation: the *off* transition is not latched. Because the analogue
value is derivable from live inputs but not stored on the block, a rear input
that drops (12 -> 0) makes the comparator emit `0` in the same tick the rear dust
drops; only the `powered` flag waits for `pending`. Vanilla is symmetric (2 game
ticks each way). Fixing it needs an `output: u8` field on the variant, which the
brief fixed as `powered: bool`; it is listed under known gaps instead of being
papered over.

## Output path

Comparators never mutate neighbours directly. `State::emitted_dust` returns
`(position, strength)` pairs and `recompute_dust` seeds the network with that
strength:

1. a latched comparator emits its live strength into `pos.offset(facing)`;
2. the existing queue expands that position through connected dust in vanilla
   order (N, E, S, W, DOWN, UP) with one loss per wire step;
3. `FastEngine` only recomputes nets touched by the dispatch. Because a
   comparator's emitted strength can change without its latch changing, the
   fast engine walks comparator adjacency from every dispatched position and
   marks the downstream nets dirty too, so both engines see the same value on
   the same tick.

## Container signal

Containers are **not** read here. The crate exposes:

```rust
pub trait ContainerSignal {
    /// `None` when the adapter is not looking at a container; `Some(0)` for an
    /// empty container.
    fn full_signal(&self) -> Option<u8>;
}
```

and the reference implementation of the documented formula, which the integrator
adapts to `horizon-blockentity` containers:

> `signal = floor( (sum of count / min(container_max_stack, item_max_stack)) / slots * 14 ) + (1 if the container is not empty else 0)`

That is the documented vanilla container formula (one term per occupied slot; an
empty container outputs `0`). For a non-empty container the result is always in
`1..=15`, and `container_signal` clamps to that range. The adapter passes
`(count, effective_max_stack)` per slot, so unstackable items (`max_stack = 1`)
weigh correctly.

Golden table (asserted in `container_fullness_golden_table`):

| Container | Contents | Signal |
| --- | --- | --- |
| 27 slots, empty | - | 0 |
| 27 slots | 1 item (`max 64`) | 1 |
| 27 slots | every slot 32/64 | 8 |
| 27 slots | every slot 64/64 | 15 |
| 27 slots | 26 full + one slot 32/64 | 14 |
| 54 slots | every slot 32/64 | 8 |
| 5 slots | every slot 64/64 | 15 |
| 1 slot | 1 item (`max 64`) | 1 |
| 27 slots | 2 unstackables (`max 1`) | 2 |

## Config flag

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ComparatorSettings {
    pub enabled: bool, // Default::default() == disabled
}
```

`Default` is disabled, unknown keys are rejected, and an engine only treats
comparators as devices when the flag is on. Disabled, a comparator block is inert
and behaves exactly like `Block::Solid`: same blocks, same metrics. The flag is
**not** enabled in this PR.

### TOML handoff (integrator owns these files)

```toml
[redstone]
comparators_enabled = false
```

## Tests

`crates/horizon-redstone/tests/comparators.rs`:

- `output_table_matches_vanilla_compare_and_subtract` - golden
  `(rear, sides, mode)` table.
- `container_fullness_golden_table` - empty / one item / half / full and the
  per-slot max-stack cases above.
- `three_comparator_chain_passes_analogue_strength` - rear strength 13 survives
  three comparators (`13`, not `15`).
- `side_input_overrides_compare_and_subtract` - rear 12 side 5 = 12 (compare) /
  7 (subtract); rear 5 side 15 = 0 in both.
- `unpowered_comparator_stays_inert` - no rear input, no output, no latch.
- `one_engine_tick_latch_delays_the_output` - off at tick 2, on at tick 3.
- `disabled_flag_is_a_no_op` - blocks unchanged and metrics identical to a
  solid-block world; enabling the flag changes behaviour (the test is not
  vacuous).
- `comparator_ladder_parity_10k_ticks`, `subtract_pair_parity_10k_ticks`,
  `container_source_parity_10k_ticks` - the three differential scenarios.
- `comparator_output_respects_the_region_boundary` and
  `two_regions_tick_comparator_chains_independently` - two-region tests.

Builders for the differential scenarios live in the new file
`crates/horizon-redstone/tests/common/comparators.rs`; the only edit to an
existing test file is the `pub mod comparators;` line in
`tests/common/mod.rs`.

## Bench numbers (unverified)

Local, this machine, `cargo test --release -p horizon-redstone --test
comparators -- --nocapture comparator_ladder_cost_is_below_the_reference`
(12,000-wire background, 200 ticks, three-comparator ladder):

```
comparator ladder: fast 16200 steps, reference 9609600 steps, ratio 593.2x
```

Marked **unverified**: `crates/horizon-bench` is owned by the optimizer. The
workload is handed over in the PR and must be re-measured behind their
median-of-five methodology before anyone quotes it.

## Known gaps (named, not "some")

Not implemented in this PR:

- **Comparator locking** - a repeater or comparator pointing into a comparator's
  side freezes (locks) its output in vanilla; here any side input is only a
  subtract/compare term.
- **Solid-block powering** - strong/weak block power: a solid block next to a
  comparator carries no power, so rear/side reads only see dust, levers and
  comparators.
- **Device-to-device reads** - repeaters, torches, observers, redstone blocks,
  daylight detectors, weighted pressure plates, target blocks, buttons,
  tripwire hooks, sculk sensors and note blocks as *direct* rear/side inputs.
- **Containers as a source** - chests, trapped chests, barrels, shulker boxes,
  furnaces, blast furnaces, smokers, dispensers, droppers, hoppers, brewing
  stands, crafters: only the `ContainerSignal` trait plus formula exist; the
  adapter to `horizon-blockentity` is the integrator's.
- **Container-like block states** - composter, cauldron (water/lava/powder
  snow), cake, beehive/bee nest honey level, respawn anchor charge, end portal
  frame eye.
- **Jukebox** (music disc) and **lectern** (book page).
- **Entity containers** - chest/hopper minecart above the comparator.
- **Command block** last-output signal.
- **Analogue output into devices** - only dust consumes the strength; torches
  and repeaters only test `> 0`, which is the pre-existing block-model limit.
- **Off-transition latency** - see the tick-unit section.

`horizon-bench` and `data/horizon_world_rules.toml` are deliberately untouched;
enabling the flag needs a server end-to-end test that does not exist yet.


