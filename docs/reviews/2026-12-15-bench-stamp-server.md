# Review — bench commit stamp + `server` workload

- Reviewer: lead developer
- Author: optimizer
- Files: `bench-*.txt` headers, `bench-server.txt` (new), `crates/horizon-bench`,
  `docs/benchmarks.md`

## Decision

```
Decision: APPROVE with one follow-up (re-stamp after the I2a merge).
Scope: measurement only, additive workload. No production code, no flags.
Evidence verified (commands + result, run by the reviewer):
       cargo fmt --all -- --check                            -> exit 0
       cargo clippy --workspace --all-targets -- -D warnings -> exit 0
       cargo test --workspace                                -> 552 passed, 0 failed
       bench-server.txt: 5 serial runs, median + spread, CPU/container quota,
       RAM, kernel, rustc/cargo, loadavg, and `# commit : 1a167e2 + uncommitted
       working tree (14 changed paths)` — the stamp is honest about the tree,
       not a clean commit
Blocking issues: none
Non-blocking notes:
       - The server numbers are in-process only: region tick 0.152 us/tick over
         8 empty region queues, status JSON 0.527 us/build, plus handshake decode
         and keep-alive encode. They are NOT a tick budget under load and NOT
         end-to-end latency; the file and docs/benchmarks.md say so.
       - "zero regions: not measured" is recorded as a named gap rather than a
         zero, which is the right shape.
       - Follow-up: once I2a is committed the tree is clean, so the header can be
         re-stamped with that commit instead of "working tree".
Risk / rollback: documentation + bench harness; revert is safe.
```
