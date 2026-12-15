# Review — benchmark re-baseline under the median/spread protocol

- Reviewer: lead developer
- Author: optimizer
- Files: `bench-*.txt` (all ten), `crates/horizon-bench/{main.rs,aggregate.rs}`,
  `docs/benchmarks.md`

## Decision

```
Decision: APPROVE
Scope: measurement only. No workload semantics changed, no crate outside
       crates/horizon-bench touched, no flag enabled.
Evidence verified (commands + result, run by the reviewer):
       cargo fmt --all -- --check                            -> exit 0
       cargo clippy --workspace --all-targets -- -D warnings -> exit 0
       cargo test --workspace                                -> 463 passed, 0 failed
       bench-*.txt headers: workload, 5 serial runs, CPU (AMD EPYC 7B12),
       4-vCPU container quota, 8 GiB cap, kernel, rustc/cargo versions, loadavg
       each metric line has a `spread/5` min–max line where a token moved, and
       the 2026-12-12 single-run numbers are kept verbatim under an explicit
       HISTORICAL DIAGNOSTIC banner that forbids quoting them
Blocking issues: none
Non-blocking notes:
       - The new headers do not record the measured commit. Measurements were
         taken on main@7f4f71d plus the uncommitted I1 working tree; none of the
         ten workloads touches horizon-server, so the numbers stand, but the
         next re-baseline should stamp the commit and this note closes the gap.
       - Feature A's 2667x/1602x/10.21x ratios remain counter ratios, now with a
         measured spread; they are still not wall-clock claims and the files say
         so (audit Class B item 2).
Risk / rollback: documentation and an additive harness option; revert is safe.
```

## What changed in the harness

`crates/horizon-bench/src/aggregate.rs` adds `--repeat N` (re-exec the selected
workload as N independent child processes and fold the printed numbers) and
`--aggregate <files…>` (fold saved output). The folder keys lines on a
number-free skeleton so a workload that prints `859.94ms` in one run and `1.01s`
in another is still the same metric, marks a token whose unit moved with `*`,
and refuses to average a token whose unit changed. Nine unit tests cover the
folding rules. This is additive: the default run still prints one run.

## Evidence I did not accept as claims

The old single-run ratios in `bench-feature-a.txt` and the 1,000-chest derived
per-link cost are *not* re-quoted as medians anywhere in this change; they stay
in the diagnostic block. `docs/benchmarks.md` now says only protocol-compliant
numbers may be quoted, which makes the audit's Class B finding closed for the
ten committed files.
