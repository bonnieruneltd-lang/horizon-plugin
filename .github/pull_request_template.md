<!--
Horizon PR template. Keep the sections; delete the prompts that do not apply.
The gate that reviews this PR is docs/release-checklist.md and
docs/adr/ADR-0001-server-architecture.md.
-->

## Summary

What changed and why, in two or three sentences. Name the milestone or feature
phase (I0–I10, Phase N, Feature A/B).

## Scope

- Milestone/phase:
- Crates/files owned by this PR:
- Explicitly out of scope:
- Ownership crossings (library API PR + adapter PR split?):

## Invariants touched

Tick only what this PR can actually affect; an unticked box is an assertion that
the invariant was not touched.

- [ ] Item bytes / no item loss or duplication
- [ ] Region ownership, lock order (ascending `RegionId`), no lock across `await`
- [ ] Save atomicity (temp + fsync + rename) and crash safety
- [ ] Protocol bounds (packet size, string length, NBT depth)
- [ ] Permissions / no bypass
- [ ] Clean-room (no JVM/Bukkit/jar/decompiled/copied asset)
- [ ] Performance numbers (optimizer co-sign required)
- [ ] None of the above (explain why)

## Flags

Every new feature flag must ship `false`. Enabling a flag is a separate,
reviewed deployment decision; it is not part of a feature PR.

| Flag | Section | Default in this PR | Server E2E exists? | Rollback rehearsed? |
| --- | --- | --- | --- | --- |
|  |  | false |  |  |

- [ ] No flag is set `true` in `data/horizon_world_rules.toml` by this PR
- [ ] `cargo test` covers both flag states where the feature persists data

## Evidence (commands + pasted output)

Paste the actual output, not a summary. Reviewer will re-run on the commit.

```
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

- Test totals (`N passed; 0 failed`):
- New tests and the test that fails on the parent commit:
- Crash / `kill -9` evidence (if applicable):
- Packet golden / protocol trace (if applicable):
- UI packet or client screenshots (if applicable):

## Benchmarks (if any number is claimed)

No co-sign, no claim. Fill the optimizer's block from `agents/optimizer.md`.

```
Perf co-sign: optimizer
Workload:   <selector> @ <commit>
Command:    cargo run --release -p horizon-bench -- <selector>
Runs:       <n> (>=5)
Before:     median <v>, min <v>, max <v>, spread <v>
After:      median <v>, min <v>, max <v>, spread <v>
Delta:      <x.y%> (median vs median, same machine, same session)
Machine:    <CPU model>, <cores> cores, <RAM>, <OS/kernel>
Toolchain:  rustc <version>, --release, <target triple>
Scope:      measured <what>; NOT <what>
Verdict:    CO-SIGNED | NOT CO-SIGNED (<reason>)
```

## Rollback plan

- Flag(s) to set `false`:
- Restart/verification steps:
- Data or schema impact and backup location:
- Rollback rehearsal evidence:

## Known gaps

Deferred work, untested environments (e.g. no vanilla client, no Actions
runner), and the next unblocked milestone. Write "none" only if true.

## Reviewer gate

- [ ] Scope is one milestone/feature; no drive-by refactor
- [ ] Ownership respected (`AGENTS.md`, `docs/server-integration-plan.md`)
- [ ] Gate re-run by the reviewer on this commit
- [ ] ADR-0001 boundaries respected (server→ui, region queue, save path)
- [ ] No flag enabled; rollback path exists
- [ ] Performance claim has the optimizer co-sign
- [ ] Author is not the merger

## Author attestations

- [ ] I ran the gate on this commit and pasted the real output.
- [ ] I did not weaken a test or delete an assertion to make this pass.
- [ ] Any failure test fails on the parent commit and passes here.
- [ ] I did not copy code or assets from a JVM/Bukkit/All-Rights-Reserved source.
