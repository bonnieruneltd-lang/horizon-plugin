# Datapacks

1.20.1 (`pack_format = 15`) datapack support in `horizon-datapack`. Packs can be
folders or zip archives (STORE/DEFLATE). The shipped config enables loading from
`world/datapacks`; the four expected packs are minecarts, timber, tectonic and
anti-seed-crack.

## Discovery and merging

`DatapackRegistry::load(&[Datapacks])` scans each configured directory:

- a directory containing `pack.mcmeta` is a pack;
- child directories with `pack.mcmeta` are packs;
- child `.zip` files are packs.

`pack_format` must be 15. Later packs override earlier ones for duplicate
resource ids. Namespaces default to `minecraft` when omitted. Unknown resource
folders are ignored rather than failing the pack.

## Resources

- `data/<ns>/functions/*.mcfunction`
- `data/<ns>/tags/functions/*.json`
- `data/<ns>/loot_tables/**/*.json`
- `data/<ns>/advancements/**/*.json`
- `data/<ns>/worldgen/density_function/**/*.json`
- `data/<ns>/worldgen/noise_settings/**/*.json`

## Functions

`Function::parse` supports comments, blank lines, normal commands and 1.20.1
macros (`$... $(name)`). `FunctionRuntime` executes:

- `function ns:path` calls, with optional JSON argument objects
  (`function ns:path {"key":"value"}`); macro arguments are inherited by nested
  calls unless overridden;
- `function #ns:tag` and nested tags, with recursion/cycle protection;
- every other line is handed to a `CommandSink` (the server command dispatcher).

Limits: depth 64, 100,000 commands (configurable). Missing macros, unknown
functions/tags and recursive calls are errors. SNBT macro arguments in vanilla
pack files can be normalised to JSON by the command adapter; the loader keeps
function text unchanged.

## Loot tables

Parsed: chest/entity/block/fishing/gift/advancement-reward table types, pools,
weighted item/empty/alternatives/group/sequence entries, constant/uniform/
binomial number providers, `set_count`, `set_nbt`, `set_name`,
`looting_enchant`, `random_chance` and `killed_by_player` conditions.

`LootTable::roll(context, rng)` is deterministic for a given seed. Unknown
1.20.1 nodes are preserved as warnings and skipped instead of failing the whole
pack, so newer/unsupported syntax does not break loading.

## Advancements

`Advancement::parse` handles parent/display/criteria and requirement matrices
(outer AND, inner OR; default: every criterion). `AdvancementManager::trigger`
and `trigger_event` are idempotent per player/criterion and report first
completion.

## Worldgen

`WorldgenRegistry` validates and stores density functions (type present) and
noise settings (`noise`, `default_block`, `default_fluid`). Parsed JSON is kept
verbatim for the terrain generator; references remain namespaced resource ids.
Invalid worldgen resources fail pack loading with a clear error.

## Verification

`cargo test -p horizon-datapack` covers folder and deflated-zip loading, all
resource kinds, functions/tags/macros, loot tables and determinism,
advancement requirements, worldgen, format/corruption errors, override order,
unknown resources and four pack-shaped fixtures.

`cargo run --release -p horizon-bench -- datapacks` reports pack load time and
function/loot/advancement throughput.
