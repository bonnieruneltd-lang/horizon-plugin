# Phase 1 configuration keys

All six features live under `[phase1]` in `data/horizon_world_rules.toml`.
Parsing is strict (`deny_unknown_fields`); the shipped `enabled` flags are
`false` until rollout. Tests enable them explicitly.

## Leaf decay `[phase1.leaf_decay]`

| Key | Default | Meaning |
| --- | --- | --- |
| `enabled` | `false` | Enable decay after a log break. |
| `max_distance` | `7` | Leaves within this distance of a remaining log persist. |
| `decay_delay_ticks` | `1` | Delay between the log break and leaf removal. |

Player-placed leaves always persist. The search and application are region-local;
a leaf plan produced for one region can never contain another region's leaves.

## Vein miner `[phase1.vein_miner]`

| Key | Default | Meaning |
| --- | --- | --- |
| `enabled` | `false` | Enable vein mining. |
| `max_blocks` | `32` | Global fallback cap. |
| `durability_per_block` | `1` | Tool durability consumed per mined block. |
| `permission` | `horizon.veinminer` | Required permission node. |
| `groups.<name>.blocks` | - | Block ids in the group. |
| `groups.<name>.max_blocks` | group-specific | Optional group cap. |

Vein search is face-connected and stops at the player's region boundary. The
per-player toggle (`PlayerSession::vein_miner_enabled`) and tool durability are
session state, not global state.

## Tree felling `[phase1.tree_felling]`

| Key | Default | Meaning |
| --- | --- | --- |
| `enabled` | `false` | Enable tree felling. |
| `max_logs` | `64` | Maximum logs felled per break. |
| `durability_per_log` | `1` | Durability per felled log. |
| `auto_replant` | `true` | Replant the matching sapling. |
| `protect_player_placed` | `true` | Skip player-placed logs (traversal continues). |
| `permission` | `horizon.treefelling` | Required permission node. |
| `saplings.<log>` | - | Log id to sapling id mapping. |

The connected log chain is region-local. Replanting happens at the broken origin
when it was felled, otherwise at the lowest felled log.

## Player heads `[phase1.player_heads]`

| Key | Default | Meaning |
| --- | --- | --- |
| `enabled` | `false` | Enable head drops. |
| `drop_chance_percent` | `100` | Base chance, integer percent. |
| `looting_bonus_percent` | `1` | Added chance per looting level. |
| `require_killer` | `true` | No killer, no head. |
| `include_texture` | `true` | Copy the victim's skin value/signature. |

The caller supplies a 0..=99 roll, so the rule is deterministic and testable.
The head is a `minecraft:player_head` with `SkullOwner` (Name, UUID int array,
Properties/textures) and `HorizonKiller` attribution.

## Road speed `[phase1.road_speed]`

| Key | Default | Meaning |
| --- | --- | --- |
| `enabled` | `false` | Enable road speed multipliers. |
| `apply_to_foot` | `false` | Whether foot movement also benefits. |
| `max_speed_percent` | `200` | Clamp for all multipliers. |
| `blocks.<block>` | - | Block id to speed percent (100 = normal). |

The block checked is the one directly below the mount or player.

## Item stacking `[phase1.item_stacking]`

| Key | Default | Meaning |
| --- | --- | --- |
| `enabled` | `false` | Merge dropped items on spawn. |
| `merge_radius` | `0.5` | 3D merge radius in blocks. |
| `max_stack` | `64` | Maximum merged stack size (1..=127). |
| `despawn_ticks` | `6000` | Lifetime from spawn. |
| `merge_same_owner_only` | `false` | Restrict merges to the same owner. |

`ItemStacker` is per region. It merges nearest-first with entity-id tie-breaks,
never merges across regions, splits overflow into additional stacks, and removes
expired drops on `tick`.

## Verification

`cargo test -p horizon-gameplay` covers every rule, a headless `TestWorld`
integration path per feature, the section acceptance cases, and a two-region
isolation suite (including concurrent threads). `cargo run --release -p
horizon-bench -- gameplay` reports the phase numbers.
