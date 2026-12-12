# Phase 0 configuration keys

`data/horizon_world_rules.toml` is parsed strictly: unknown keys are an error,
and invalid values abort startup rather than silently altering behaviour.

## Foundation

| Key | Default | Meaning |
| --- | --- | --- |
| `foundation.permissions.enabled` | `true` | Enables the permission store. |
| `foundation.permissions.default_group` | `default` | Fallback group for users with no explicit membership. |
| `foundation.permissions.max_inheritance_depth` | `32` | BFS depth cap; deeper parents are ignored. |
| `foundation.economy.currency` | `horizon:coins` | Currency id. |
| `foundation.economy.minor_units_per_major` | `100` | Display scaling only; all arithmetic is `i64` minor units. |
| `foundation.economy.allow_negative_balances` | `false` | Must stay false; a true value is rejected at startup. |
| `foundation.economy.journal_fsync` | `true` | fsync the WAL before applying a transaction. |
| `foundation.save.interval_secs` | `30` | Async save interval. |
| `foundation.save.per_region_files` | `true` | Per-region files and dirty generations; must stay true. |
| `foundation.save.keep_backups` | `2` | Reserved for backup rotation. |
| `foundation.region.max_queued_tasks_per_region` | `65536` | Backpressure limit; excess posts are rejected and counted. |
| `foundation.region.tick_rate_hz` | `20` | Scheduler tick rate. |

## Gameplay and later-phase flags

`phase1.*`, `phase2.*`, `phase3.*`, `phase4.*`, `phase5.*`, `phase6.*`,
`redstone.faster_redstone` and `storage.pushable_storage` all default to
`false`. Enabling a later phase before its acceptance suite is a supported
configuration error, not a silent change: the PR that ships the phase flips
the flag and adds the tests.

## Parity-pinned values

| Key | Value | Why |
| --- | --- | --- |
| `meta.protocol` | `763` | 1.20.1 client protocol. |
| `meta.datapack_pack_format` | `15` | 1.20.1 datapacks. |
| `redstone.wire_signal_cap` | `15` | Vanilla dust signal cap. |
| `redstone.update_depth` | `512` | Vanilla update depth. |
| `redstone.per_region_tick_budget` | `131072` | Feature A budget; spill-to-next-tick. |
| `redstone.boundary_policy` | `defer` | `lock` / `defer` / `deny`. |
| `storage.max_piston_chain` | `12` | Vanilla piston limit. |
| `storage.allow_double_chest_half` | `false` | Allow moving one half of a double chest. |
| `storage.require_both_chest_halves` | `true` | Refuse a push that would split a double chest. |
| `storage.cross_region_move` | `defer` | `allow` / `defer` / `cancel`. |
| `storage.sticky_pull` | `false` | Denied by default; spec allows enabling. |

## Documented deviations

- The default group is the implicit fallback for users with no explicit group
  membership. LuckPerms also treats it as a membership, but making it explicit
  keeps inheritance-depth and cycle tests unambiguous.
- Permission resolution order is specificity, then inheritance distance, then
  denial, then key order. This matches LuckPerms' documented precedence for
  the cases in the matrix; ties are broken deterministically.
- NBT compounds are stored in a `BTreeMap`, so Horizon's own saves are
  byte-stable. Imported NBT with a different key order is re-encoded in sorted
  order; semantic content is unchanged and unknown fields are preserved.
- Empty lists are encoded with element type `TAG_End` (the vanilla spelling).
