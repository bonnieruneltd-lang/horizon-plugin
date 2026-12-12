# Phase 2 configuration keys

All teleport/progression settings live under `[phase2]`. Parsing is strict
(`deny_unknown_fields`); shipped `enabled` flags are `false` for controlled
rollout.

## Homes `[phase2.homes]`

| Key | Default | Meaning |
| --- | --- | --- |
| `enabled` | `false` | Enable homes. |
| `max_homes` | `5` | Maximum homes per player. |
| `warmup_ticks` | `60` | Delay before the teleport completes. |
| `cooldown_ticks` | `100` | Cooldown after a completed teleport. |
| `default_name` | `home` | Default home name used by commands. |

Homes are stored per player UUID and serialised by `ProgressionStore`.

## Warps `[phase2.warps]`

| Key | Default | Meaning |
| --- | --- | --- |
| `enabled` | `false` | Enable warps. |
| `warmup_ticks` | `60` | Teleport warmup. |
| `cooldown_ticks` | `100` | Cooldown. |
| `permission` | `horizon.warps` | Global permission required for every warp. |

A warp may also carry its own permission; both must pass.

## TPA `[phase2.tpa]`

| Key | Default | Meaning |
| --- | --- | --- |
| `enabled` | `false` | Enable `/tpa`. |
| `warmup_ticks` | `60` | Warmup after the target accepts. |
| `cooldown_ticks` | `100` | Cooldown between requests. |
| `request_timeout_ticks` | `1200` | Pending request lifetime. |
| `permission` | `horizon.tpa` | Requester permission. |

Acceptance uses the target's current location, not the stale request snapshot.

## Jobs `[phase2.jobs]`

| Key | Default | Meaning |
| --- | --- | --- |
| `enabled` | `false` | Enable job payouts. |
| `max_level` | `100` | Level cap before prestige. |
| `base_level_xp` | `100` | XP for level 1 -> 2. |
| `level_growth_percent` | `110` | Per-level XP growth. |
| `max_prestige` | `5` | Prestige cap. |
| `prestige_xp_required` | `1000000` | Total XP per prestige step. |
| `xp_multiplier_percent_per_prestige` | `10` | XP bonus per prestige. |
| `money_multiplier_percent_per_prestige` | `10` | Money bonus per prestige. |
| `event_history` | `4096` | Retained payout ids per player/job. |

Per-job rates:

```toml
[phase2.jobs.mining]
xp_per_action = 5
money_minor_per_action = 2
```

The same table exists for `woodcutting`, `fishing` and `building`.

### Idempotency

`JobService::award` takes a caller-supplied event id. The receipt is stored in
the job profile and the money deposit uses
`job:<player>:<job>:<event-id>` as the ledger transaction id. A retry with the
same body returns the original receipt with `duplicate = true` and pays
neither XP nor money twice; the same id with a different body is rejected.

### Teleport lifecycle

`TeleportService::request` validates warmup/cooldown, player existence and the
target region, then returns a request without touching the world. `complete`
must run on `request.target_region` (post cross-region work there), re-checks
readiness and that the player has not moved from `request.origin`, performs the
teleport synchronously, and starts the cooldown. Moving cancels the teleport.

### Persistence

`ProgressionData` (`version = 1`) stores homes, warps and job profiles in one
atomic JSON file:
- player and warp keys are stable UUID/name strings;
- no runtime pointers or server-local ids;
- writes use temp file + fsync + rename from the phase 0 persistence layer;
- unknown data versions are rejected.

## Verification

`cargo test -p horizon-progression` covers teleport warmup/cooldown/cross-region
completion, a scheduler-backed no-deadlock test, homes/warps/TPA rules, job
levels/prestige/idempotency, persistence reloads and a two-region isolation
suite. `cargo run --release -p horizon-bench -- progression` produces the phase
numbers.
