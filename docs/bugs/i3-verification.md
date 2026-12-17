# I3a persistence verification — tip 74d5327

Independent re-verification of `74d53271b175b9a56c1d457b366325241dfbf617`
on branch `verify-i3a3` in `/home/runner/workspace/work-verify2`. Environment:
`. /home/runner/workspace/env.sh`; `CARGO_BUILD_JOBS=2`.

## Verdicts and evidence

| Claim | Verdict | Exact command | Observed output |
| --- | --- | --- | --- |
| The persistence crash suite catches an actual partial replacement write, kills the writer, and rejects partial/mixed committed state. | confirmed | `cargo test -p horizon-persistence --test crash_safety -- --nocapture --test-threads=1` (5 consecutive runs) | All five runs passed; each emitted `0 < partial_size < 50331648` and asserted the exact observed temp survived SIGKILL. Per-run result/evidence lines are below. |
| The real `horizon-server` process is killed during a region write and committed/client-visible data recover byte-for-byte. | confirmed | `cargo test -p horizon-server --test binary_write_crash -- --nocapture --test-threads=1` (5 consecutive runs) | All five runs passed; each emitted `0 < partial_size < 2359612` and `rename=not-yet`. Run 1 needed the suite's second attempt after the first interrupted temp did not survive the kill; the second attempt caught and retained a partial temp. Per-run evidence is below. |
| A stale or unrelated temp can satisfy the observed-in-flight assertion. | falsified | Same two crash-suite commands above | Persistence now checks the exact temp path it observed in a fresh temp directory. The server test requires its region temp prefix and numeric pid/counter, records the exact path, then checks that same path after kill; its planted stale marker has a nonnumeric suffix. No stale temp satisfied any run. |
| Region files above the documented maximum are refused before a file-sized allocation. | confirmed | `cargo test -p horizon-persistence --test oversized_allocation -- --nocapture --test-threads=1` | `largest_allocation_during_region_refusal=48`; the sparse 268435457-byte file was refused. Limit: `268435456` bytes (`256 MiB`). |
| `read_if_exists` refuses an oversized file with `InvalidData`, names the size/limit, and does not request file-sized memory. | confirmed | `cargo test -p horizon-persistence --test oversized_allocation -- --nocapture --test-threads=1`; `cargo test -p horizon-persistence --test store -- --nocapture --test-threads=1` | Exact observed line: `read_if_exists_error=refusing to read /tmp/.tmpQg7Mpd/oversized.json: 268435457 bytes exceeds the 268435456-byte limit`; allocator evidence: `largest_allocation_during_read_if_exists_refusal=98`. Store test: `test read_if_exists_refuses_an_oversized_file_from_metadata ... ok`; `test result: ok. 9 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.02s`. |
| Progression and storage-network JSON callers surface the typed oversized-file error instead of defaulting to empty state. | confirmed | `cargo test -p horizon-progression -p horizon-automation -p horizon-persistence` | `test oversized_progression_file_surfaces_invalid_data_instead_of_empty_defaults ... ok`; `test oversized_network_file_surfaces_invalid_data_instead_of_empty_default ... ok`. Progression asserts `StoreError::Io` with `InvalidData`; network asserts `NetworkError::Io` with `InvalidData`; both require path, observed size, and cap in the error. The command completed successfully across all three packages. |
| The actual server binary refuses startup on an oversized region file; later-region corruption also refuses startup before listening. | confirmed | `cargo test -p horizon-server --test binary_lifecycle -- --nocapture --test-threads=1` | `test refuses_to_start_when_a_region_file_exceeds_the_size_limit ... ok`; `test corrupt_later_region_refuses_binary_startup_before_listening ... ok`; `test result: ok. 11 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.24s`. |
| Unknown outer/column versions, duplicate and mismatched column coordinates, and trailing bytes are rejected. | confirmed | `cargo test -p horizon-persistence --test store -- --nocapture --test-threads=1`; `cargo test -p horizon-server --test chunk_store -- --nocapture --test-threads=1`; `cargo test -p horizon-server --test chunk_goldens -- --nocapture --test-threads=1` | `test unknown_region_file_versions_are_rejected ... ok`; `test column_payload_has_a_version_and_refuses_truncation ... ok`; `test column_payload_rejects_duplicate_mismatched_and_trailing_records ... ok`; `test hostile_chunk_payloads_are_refused ... ok`. Corresponding suite results: 9, 8, and 8 passed; 0 failures. |
| Two region owners preserve independent persisted data with bounded waits. | confirmed | `cargo test -p horizon-server --test chunk_store -- --nocapture --test-threads=1` | `test two_region_owners_persist_independent_columns_with_bounded_waits ... ok`; `test result: ok. 8 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.49s`. Mutations and reads are capped at 2 seconds; save is capped at 5 seconds. |
| Recovery checkpoint, leftover-temp discard, and the direct child kill path lose/corrupt committed data. | falsified | `cargo test -p horizon-server --test chunk_store -- --nocapture --test-threads=1`; `cargo test -p horizon-server --test binary_write_crash -- --nocapture --test-threads=1` (5 runs) | `test truncated_or_corrupt_region_refuses_start_and_leftover_temp_recovers_committed_state ... ok`; all five process-suite runs verified the prior commit and post-restart client bytes. The binary test asserts Unix `signal() == Some(9)`. No loss/corruption was reproduced. |
| The shipped save interval is 30 seconds; short intervals are controlled by config. | confirmed | `cargo test -p horizon-server --test config_strict -- --nocapture --test-threads=1` | `test shipped_config_loads_with_every_flag_off ... ok`; `test save_interval_uses_foundation_save_config ... ok`; `test result: ok. 11 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.12s`. The 30-second value is present in shipped TOML; a custom value of 2 is used when configured. The field is required by strict config parsing (accepted scope note, not a blocker), not a serde fallback. |

## Repeated crash evidence

Each evidence line below is verbatim. Each of the five commands per suite ended
with `test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered
out`; there were no failing runs.

Persistence command: `cargo test -p horizon-persistence --test crash_safety -- --nocapture --test-threads=1`

| Run | Result/duration | Observed evidence |
| --- | --- | --- |
| 1 | PASS, 2.06s | `kill -9 issued inside a replacement write: temp=/tmp/.tmptbHo1U/.region-0.dat.tmp-108438-1 partial_size=32768 full_payload=50331648` |
| 2 | PASS, 1.44s | `kill -9 issued inside a replacement write: temp=/tmp/.tmpSpl7f6/.region-0.dat.tmp-108471-1 partial_size=778240 full_payload=50331648` |
| 3 | PASS, 1.44s | `kill -9 issued inside a replacement write: temp=/tmp/.tmpYYhf5J/.region-0.dat.tmp-108481-1 partial_size=380928 full_payload=50331648` |
| 4 | PASS, 1.60s | `kill -9 issued inside a replacement write: temp=/tmp/.tmpCUm40o/.region-0.dat.tmp-108507-1 partial_size=507904 full_payload=50331648` |
| 5 | PASS, 1.71s | `kill -9 issued inside a replacement write: temp=/tmp/.tmpMYwZ76/.region-0.dat.tmp-108517-1 partial_size=118784 full_payload=50331648` |

Server command: `cargo test -p horizon-server --test binary_write_crash -- --nocapture --test-threads=1`

| Run | Result/duration | Observed evidence |
| --- | --- | --- |
| 1 | PASS, 20.39s | `SIGKILL inside the region write (attempt 1): temp=/tmp/.tmpMc6rUF/world/regions/.region-0.dat.tmp-109377-0 partial_size=442368 full_payload=2359612 rename=not-yet`<br>`SIGKILL inside the region write (attempt 2): temp=/tmp/.tmpMc6rUF/world/regions/.region-0.dat.tmp-109440-0 partial_size=4096 full_payload=2359612 rename=not-yet` |
| 2 | PASS, 15.07s | `SIGKILL inside the region write (attempt 1): temp=/tmp/.tmpXJdzqR/world/regions/.region-0.dat.tmp-109683-0 partial_size=913408 full_payload=2359612 rename=not-yet` |
| 3 | PASS, 15.47s | `SIGKILL inside the region write (attempt 1): temp=/tmp/.tmp4k1Ucj/world/regions/.region-0.dat.tmp-109756-0 partial_size=557056 full_payload=2359612 rename=not-yet` |
| 4 | PASS, 15.18s | `SIGKILL inside the region write (attempt 1): temp=/tmp/.tmpEsYwHB/world/regions/.region-0.dat.tmp-109963-0 partial_size=430080 full_payload=2359612 rename=not-yet` |
| 5 | PASS, 15.10s | `SIGKILL inside the region write (attempt 1): temp=/tmp/.tmp2OKkHj/world/regions/.region-0.dat.tmp-110269-0 partial_size=4096 full_payload=2359612 rename=not-yet` |

## Added test coverage

- `region_load_is_bounded_and_read_if_exists_refuses_before_large_allocation`
- `oversized_progression_file_surfaces_invalid_data_instead_of_empty_defaults`
- `oversized_network_file_surfaces_invalid_data_instead_of_empty_default`
- `unknown_region_file_versions_are_rejected`
- `column_payload_rejects_duplicate_mismatched_and_trailing_records`
- `two_region_owners_persist_independent_columns_with_bounded_waits`
- `corrupt_later_region_refuses_binary_startup_before_listening`

## Gate and recommendation

With `CARGO_BUILD_JOBS=2`:

- `cargo fmt --all -- --check` — passed.
- `cargo clippy --workspace --all-targets -- -D warnings` — passed.
- `cargo test --workspace` — passed; aggregate `PASSED=613 FAILED=0 IGNORED=2`.

**Final recommendation: I3a at `74d5327` can merge.** The previously
falsified generic-read cap now refuses the sparse over-limit file with the
exact `InvalidData` error above and only a 98-byte largest allocation request.
Both downstream JSON stores propagate typed errors rather than creating empty
defaults. The two process-level crash suites passed five consecutive runs each.
The required TOML save-interval field is a wording/scope note, not a blocker.
