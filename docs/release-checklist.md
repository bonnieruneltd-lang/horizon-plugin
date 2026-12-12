# Release checklist

This is the operational gate for Horizon. It is deliberately boring: every line
is a command or a signature, not an intention. The architecture is
`docs/adr/ADR-0001-server-architecture.md`; the flag order below comes from it
and must not be re-invented per release.

## 1. Pre-merge gate

Run from a clean tree on the PR commit, not on the author's working copy:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Paste the real output in the PR body: the test totals (`N passed; 0 failed`),
the clippy `Finished` line and the fmt exit status. A screenshot, a summary
sentence or "CI is green" is not evidence. The reviewer re-runs the gate on the
commit; if the toolchain is unavailable, the review is **NEEDS EVIDENCE**, not
approved.

Docs-only PRs still run the gate on `main` (the compiled state is unchanged);
state that explicitly instead of skipping it silently.

## 2. Review sign-offs by change class

| Change | Required sign-offs before merge |
| --- | --- |
| Docs / ADR / roster | Lead developer; the consumer role (integrator for ADR-0001) acks |
| Protocol, region, chunk, save | Lead developer + server integrator + bug tester |
| Crash safety, item loss, duplication | Lead developer + bug tester; S1/S2 blocks everything else |
| UI packets, resource pack, presentation | Lead developer + UI developer; click/desync tests |
| New feature, flag, config | Lead developer + feature implementer; optimizer if a perf claim |
| Any performance number | Optimizer median/spread co-sign before the lead developer accepts it |
| Flag enablement | Lead developer + integrator E2E evidence + rollback rehearsal |

No author merges their own PR. No reviewer approves their own authorship; when
the author and reviewer are the same human, a second role must sign.

## 3. Flag-enable ceremony (one flag at a time)

Order (from ADR-0001 §6): foundation (already on) → storage → gameplay rules →
teleport/jobs → automation → custom items → redstone → ops → datapacks-command
→ voice.

For each flag:

1. **Preconditions:** flag is `false` on `main`; its library acceptance suite is
   green; the server adapter is merged; the flag is documented in the phase doc.
2. **E2E (flag on, staging):** vanilla 1.20.1 client joins, exercises the
   feature, disconnects cleanly; the server stays up for at least 10 minutes.
   Automated vanilla-client control is a **prerequisite of the first flip**, not
   something to invent during it; the integrator/bug tester own it and it lands
   before I10. I0–I3 flip nothing, so this does not block them.
3. **Crash matrix:** run the `kill -9` rows below that apply to the feature.
4. **Rollback rehearsal:** set the flag `false`, restart, verify the server
   loads, the feature is inert and no data was lost. Do this **before** enabling
   in production, not after.
5. **Sign-off:** paste the evidence (commands, output, client log, save file
   hashes) and get the lead developer's explicit approval.
6. **Post-enable watch:** 30 minutes of tick times, error log and save sizes;
   roll back on an S1/S2 or a tick budget breach.

A flag with no rollback path does not ship.

## 4. `kill -9` matrix

The test kills the **server binary** (not the library) at the injection point;
after restart the state must be the old complete version or the new complete
version, never mixed or truncated. Item bytes (slot, id, count, NBT incl.
`custom_data`) must be identical.

**Injection mechanism:** a labelled crash point compiled into debug/test builds
only, e.g. `HORIZON_CRASH_POINT=<label>` aborts at that label. Timing cannot hit
"between fsync and rename" reliably; the label must. The crash point must not
exist in release builds. The server integrator owns the mechanism; the bug
tester owns the matrix.

| Injection point | Expected after restart |
| --- | --- |
| Idle, between ticks | Clean load, no partial file |
| Mid-tick with queued region work | No duplicate task execution, no item duplication |
| During save encode | Previous save intact |
| During temp-file write | Previous save intact, temp file cleaned or ignored |
| During `fsync(file)` | Previous save intact |
| Between fsync and rename | Previous save intact |
| After rename, before dirty bit clears | New save intact and reloads |
| During startup recovery | Recovery is idempotent; a second kill does not corrupt |
| During teleport hand-off between regions | Player is in exactly one region, no item loss |
| Voice process kill (standalone) | Game tick unaffected; clients reconnect |

## 5. Rollback steps

1. Set the feature flag to `false` in `data/horizon_world_rules.toml` (or the
   deployment override); do not delete the section.
2. Restart the server; confirm the config loads and the feature is inert.
3. Verify the save: hashes/round-trip for the affected containers; no mixed
   regions; no duplicate transaction ids.
4. If a schema or file-format change is involved, restore the last pre-release
   backup rather than downgrading in place; record the restore in the incident
   note.
5. Keep the flag off until the failing E2E is green again; a rollback is not a
   fix.

## 6. Who signs what

| Artefact | Owner | Sign-off |
| --- | --- | --- |
| Pre-merge gate output | author | reviewer re-runs |
| Protocol/region/save invariants | server integrator | lead developer |
| Crash/item-loss evidence | bug tester | lead developer |
| UI/packet presentation | UI developer | lead developer |
| Benchmark median/spread | optimizer | lead developer |
| Feature flag defaults | feature implementer | lead developer |
| ADRs, checklist, rollout order | lead developer | consumer role acks |
| Personas/roster | persona architect | lead developer (technical accuracy) |

## 7. Release artifacts

- PR links, changed files, acceptance evidence, known gaps.
- `cargo test --workspace` total and the delta from the previous release.
- Benchmark block with median, spread, machine, rustc and the optimizer co-sign.
- Save-format version and the backup location.
- Rollback rehearsal result.
- The next unblocked milestone.

## 8. CI vs manual gate — what is verified

- **Verified here:** the manual gate above (`fmt`, `clippy`, `test`) was run in
  this environment on merged `main`: fmt exit 0, clippy exit 0, 286 tests
  passed, 0 failed.
- **Not installed:** the GitHub App that authored this PR lacks the `workflows`
  permission, so `.github/workflows/gate.yml` **cannot be pushed from this
  environment** (`remote rejected … refusing to allow a GitHub App to create or
  update workflow … without workflows permission`). The workflow text is
  therefore shipped at `docs/ci/gate.yml` for a human with `workflows`
  permission to copy to `.github/workflows/gate.yml` and commit.
- **Not verified:** the workflow has not been executed — there is no Actions
  runner or history in this environment. Until a real run is observed, the
  **manual gate is the gate** and the workflow is not evidence.
- **Toolchain contract:** the workflow uses `stable`; the workspace's
  `rust-version = "1.80"` is the MSRV floor, not the CI pin. A future stable that
  breaks clippy is a gate failure to fix (or pin explicitly), not to ignore.

## 9. S1/S2 stop rule

On item loss, duplication, negative balance, region race, deadlock, protocol
memory exhaustion or permission bypass: stop the rollout, keep the flag off,
file the reproducer with seed/checksum, and do not merge anything else until the
bug tester has a failing test on the parent commit and a passing one on the fix.
