# Review: I3a — chunk store, persistence payloads, save timer

Date: 2026-12-17
Reviewer: Horizon lead developer
Merged: `main` — `7a25f83` (integration + hardening) and `3a2e49c` (bug tester tests and report)

## Scope reviewed

Server integration of the persistence layer, split out of I3 so the inventory half
(I3b) stays a separate change:

- `crates/horizon-persistence`: a region payload API (`PayloadKind::Chunks` and
  `PayloadKind::BlockEntities`), `atomic_write` (temp + fsync + rename + directory
  fsync), leftover-temp detection and explicit discard, `MAX_REGION_FILE_BYTES`
  (256 MiB) enforced from metadata, a bound on the generic `read_if_exists`, and
  `SaveTimer` driven by `[foundation.save].interval_secs`.
- `crates/horizon-server/world/store.rs`: column payload encode/decode with
  duplicate/mismatched coordinate and trailing-byte rejection, per-region dirty
  tracking, the save loop, startup recovery from a region file, and the
  deterministic fixture only when no commit exists.
- Tests: `crash_safety`, `binary_write_crash`, `store`, `save_timer`, and the
  bug tester's independent verification suite.

## Evidence reproduced by the lead developer

Gate on `main` after both merges:

```
cargo fmt --all -- --check                                  -> 0
cargo clippy --workspace --all-targets -- -D warnings       -> 0 (no warnings)
cargo test --workspace                                      -> 0, PASSED=617 FAILED=0 IGNORED=2
```

Crash evidence (real child process, SIGKILL, temp files inspected before and
after the kill):

- Library level: the probe writes 50,331,648-byte opaque payloads in a loop; the
test waits for a temp holding fewer bytes than a full payload (observed 32,768 to
1,404,928 bytes), issues SIGKILL, then asserts the temp is still on disk — which
is only possible if the write was in flight — and that the committed path holds
one complete iteration rather than a partial or mixed payload.
- Server binary level: the test places a 2,359,612-byte committed column payload,
recreates a leftover temp, starts the real binary and waits for a partial temp
(observed 4,096 to 913,408 bytes). After SIGKILL the old committed bytes were
byte-identical, the interrupted temp survived the kill, a restart discarded the
temp, the payload was byte-identical, and the client-visible column bytes matched
a clean run exactly.
- The bug tester reproduced both suites 5/5 consecutive runs with no failures and
independently confirmed that stale-marker temps cannot satisfy the observation
(the test matches the writer's own temp name and exact path).

Live end-to-end: the merged client harness joins a store-backed world and decodes
the column; the server logs `flags_enabled=0` and no flag is enabled.

## Findings

1. **The submitted crash tests did not reproduce.** They stat-ed a temp file by
name after the writer had already renamed it, and sent signals through `kill(1)`
whose fork/exec latency (milliseconds) exceeds the write window. There was no
mid-write evidence in the branch as delivered. Corrected by the lead in
`0cf19f7`: observe a provably partial temp, kill through the child handle (no
fork/exec), then assert the temp survived. Both a `bytes > 0` and a
`bytes < full payload` check are required, and a window that is never caught is a
hard failure rather than a skip.
2. **`read_if_exists` was an uncapped `std::fs::read`** (found by the bug tester).
A sparse 256 MiB + 1 file triggered a file-sized allocation request. Fixed in
`74d5327` with a metadata check and a typed `InvalidData` error naming the path,
the size and the limit. The bug tester re-confirmed with an allocation probe
(largest request 98 bytes) and confirmed both callers — progression and the
automation storage network — propagate the error instead of silently defaulting
to empty state, which would have been worse than the allocation it prevents.
3. **Encode cost: corrected by measurement.** The lead's first number (about
24 ms per 11.8 KiB column) was an unoptimized debug-profile measurement and must
not be read as the shipping cost. The optimizer measured the same path properly
(`bench-encode-cost.txt`, 5 samples per point, Intel Xeon Platinum 8581C, rustc
1.100.1): release encode is 1.17 ms per column (298 ms for 256 columns) and
debug is 20.9 ms per column; release decode is about 0.35 ms per column. Of the
release encode, the isolated block-palette pass is 79.9% and section writing
84.5% (overlapping stages). So a 256-column save costs roughly 0.3 s in release,
not minutes — the crash tests were still sized around the debug cost. Recorded as
a baseline, with the palette/second-pass hot spots named for later optimization
(`section.rs` block rescan, `palette.rs` palette discovery plus a second packed
values pass).
4. **The recovery checkpoint rewrites an unchanged payload.** It exists to clear a
leftover temp before serving that region. Safe but wasteful, and it scales with
the payload size; keep until the save path is optimized.
5. **Wording:** "`[foundation.save].interval_secs` default 30 s" means the shipped
TOML sets 30 s; the loader requires the field (no serde default) and errors when
it is absent. Accepted scope, not a defect — the whole config file has the same
shape.

## Known gaps (not merge blockers)

- No vanilla client has been run; the headless harness is an independent
  implementation, not the vanilla client of the definition of done.
- Only the configured region set is loaded; there is still no view-area
  streaming or unload on leave.
- Inventory and container wiring over the store is I3b.
- Encode/decode baseline (finding 3) and the checkpoint rewrite (finding 4).

## Decision

Merged. The gate is green, the mid-write SIGKILL evidence is reproduced
independently at both the library and server-binary level, the single falsified
claim was fixed and re-verified, ownership rules were respected, and no feature
flag was enabled. I3b (inventory, containers) and I4 are now unblocked.
