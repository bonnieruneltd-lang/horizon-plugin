# Phase 5 configuration keys

Ops/security settings live under `[phase5]`. Parsing is strict; shipped flags
are `false` for controlled rollout.

## Ore obfuscation `[phase5.ore_obfuscation]`

| Key | Default | Meaning |
| --- | --- | --- |
| `enabled` | `false` | Enable packet-level obfuscation. |
| `mode` | `cave` | `cave` or `light`. |
| `hidden_blocks` | ore list | Block ids that may be hidden. |
| `replacements` | stone/deepslate/... | Fake block palette. |
| `cave_radius` | `1` | Air-exposure cube radius for cave mode. |
| `light_threshold` | `8` | Minimum light for light mode. |
| `seed` | `1337` | Deterministic fake-palette seed. |

`encode_section` builds a packet-like section (palette + 4096 indices) from an
immutable `ChunkWorld`; world blocks are never mutated. Cave mode hides ores
without air in the configured radius, light mode hides ores below the light
threshold. Fakes are chosen deterministically from `replacements` by a position
hash, so identical inputs produce identical packet bytes. Other vanilla blocks
are untouched.

## Combat tagging `[phase5.combat_tagging]`

| Key | Default | Meaning |
| --- | --- | --- |
| `enabled` | `false` | Enable combat tags. |
| `tag_duration_ticks` | `300` | Tag duration. |
| `logout_penalty` | `drop_and_kill` | `none`, `drop_items`, `kill`, `drop_and_kill`. |
| `prevent_teleport` | `true` | Block teleports while tagged. |
| `xp_loss_percent` | `50` | XP penalty on combat logout. |

Combat tags both attacker and victim, extend rather than shorten on retag, and
`on_logout` returns the drop/kill/XP penalty and clears the tag.

## Chat formatting `[phase5.chat_formatting]`

| Key | Default | Meaning |
| --- | --- | --- |
| `enabled` | `false` | Enable formatted chat. |
| `format` | `{prefix}{name}{suffix}: {message}` | MiniMessage template. |
| `max_length` | `256` | Maximum message length in characters. |

`ChatIdentity::from_permissions` uses the best group prefix and suffix from the
Phase 0 permission store. Player names and messages are escaped before
MiniMessage parsing, so chat content cannot inject click/hover/format tags.
Invalid templates and over-length messages are rejected.

## Chunk pregenerator `[phase5.chunk_pregenerator]`

| Key | Default | Meaning |
| --- | --- | --- |
| `enabled` | `false` | Enable pregeneration. |
| `chunks_per_tick` | `4` | Maximum chunks generated per tick. |
| `radius_chunks` | `8` | Planned radius (caller builds the chunk list). |
| `pause_when_players_online` | `true` | Caller-controlled pause hint. |

`Pregenerator` deduplicates and sorts its chunk list, processes a bounded budget
per `tick`, tracks progress, and supports pause/resume. The scheduler fairness
test runs pregeneration and high-priority gameplay tasks in the same region for
15 ticks: gameplay runs every tick while the pregenerator advances at most four
chunks per tick.

## Verification

`cargo test -p horizon-ops` covers cave/light rule parity against a reference
encoder, deterministic packet bytes, world immutability, combat expiry/logout
penalties/teleport blocking, permission chat/prefix/suffix/injection/length, and
pregenerator budget/pause/progress/scheduler fairness. `cargo run --release -p
horizon-bench -- ops` reports the phase numbers.
