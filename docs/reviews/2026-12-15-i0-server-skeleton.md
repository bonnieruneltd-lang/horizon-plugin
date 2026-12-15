# Review — I0 server skeleton, config, region set, status ping

- Reviewer: lead developer
- Author: server integrator
- Commit on `main`: `7f4f71d`
- Supersedes: the first integrator pass (not merged) that embedded the JSON
  without its `String` length prefix.

## Decision

```
Decision: APPROVE (after one S1 fix)
Scope: crates/horizon-server/** (new lib+bin), crates/horizon-core/src/wire.rs
       (new public codec, ADR-0001 §5 grant), horizon-core ServerSettings
       ([server] table, ADR-0001 §7), data/horizon_world_rules.toml, root
       Cargo.toml/Cargo.lock workspace entry. No crates/horizon-ui change, no
       feature flag flip.
Evidence verified (commands + result, run by the reviewer):
       cargo fmt --all -- --check                              -> exit 0
       cargo clippy --workspace --all-targets -- -D warnings   -> exit 0
       cargo test --workspace                                  -> 433 passed, 0 failed
       independent spec client (Python, not repo code), real socket:
         handshake 0x00/state 1 -> status request 0x00 -> response 0x00
         payload 00 9f 01 7b 22 ... (id, VarInt length 159, JSON) parses;
         ping 0x01 -> pong 0x01 with the exact i64 echo 0x1122334455667788;
         same command from a different cwd resolves the same config
       invalid config x3 (unknown field, missing [server], bad type) -> exit 1,
         message names file and field, no panic
       SIGTERM -> exit 0, "shutdown complete", port released;
       second SIGTERM during drain -> exit 2, no panic, no double save
Blocking issues: one, fixed before merge (below)
Non-blocking notes:
       - WireError::Truncated reports `needed: 5` for a short buffer; correct
         for a VarInt but reads oddly for a 1-byte input. Documented in the
         golden, not a bug.
       - `region_ids = [0]` is a configured set, not a derived grid; I2 owns
         deriving it from the world size (ADR-0001 §3). Recorded in the plan.
       - The unused-workspace-dependency warning for `horizon-server` is
         expected until a second crate consumes it (I2 tests) and is a cargo
         warning, not a lint failure.
Risk / rollback: new binary, no persisted state; rollback is a revert.
```

## The blocked issue and its regression test

The first pass encoded the status response as `VarInt(0x00) || json`, omitting
the `JSON Response: String (32767)` length field. `tests/status_ping.rs` pinned
the same bytes, so 407 green tests could not catch it; a spec client read
`0x7b` (`{`) as a 123-byte string and truncated the JSON. A vanilla 1.20.1
client would have shown the server as incompatible/errored.

Fixed by `encode_status_response`: `VarInt(0x00) || VarInt(len) || json` via
the bounded writer, a `tests/fixtures/status_response.hex` fixture of the
full payload, a decoder in the test that consumes the whole payload (what the
client does), and a negative test (`a_status_response_without_the_string_length_is_rejected`).

## Invariant checks specific to I0

- No global mutable world state: `Server` owns the listener and the scheduler
  set; region state is a `RegionHandle` per `RegionId` and only its actor task
  drains it (`src/region.rs`).
- No lock across `await`: `run_tick` is synchronous and the drain loop holds no
  handle across a yield point (`src/region.rs`, `src/runtime.rs`).
- Bounds: frame length prefix capped at three bytes and 2 MiB before
  allocation; status frame capped at 4 KiB; handshake host at 255 bytes.
- Flags: `feature_flags_enabled()` logs zero and `data/horizon_world_rules.toml`
  flips nothing.
