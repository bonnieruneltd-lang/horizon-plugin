# horizon-probe — findings

Probe: independent protocol-763 client (`crates/horizon-probe`), no
`horizon_core::wire`, no `horizon_ui::proto`, no `horizon_server::*`.
System under test: `target/debug/horizon-server`, spawned per test on an
ephemeral port (`[server] port = 0`), driven over TCP, stopped with `SIGTERM`.

Session: 2026-12-15, protocol 763, rustc/cargo 1.100.1, debug profile.
Tree: `main` at `cec7b01` **plus uncommitted I1 work** in
`crates/horizon-server/src/net/{connection,login,play,compression,disconnect,uuid}.rs`
(the integrator was landing I1 during this session; `net/connection.rs` is the
handshake dispatch that runs now).

Reproduce everything with:

```bash
cargo build -p horizon-server              # the binary the probe attacks
cargo test -p horizon-probe                # 5 suites
cargo test -p horizon-probe -- --ignored   # the PROBE-0001 reproducer (fails today)
```

---

## PROBE-0001 — handshake frame cap is the global 2 MiB, so a 3-byte prefix reserves the body (S3)

**Severity:** S3 (hardening / resource reservation; no data loss, no panic, bounded
in time). Regression against I0, which read the handshake frame with the 4096-byte
status cap. Introduced by the uncommitted I1 dispatcher, not by `main`.

**Invariant:** a length prefix is checked against the *state's* cap before the body
is waited for or allocated (`net/frame.rs` documents exactly this: "the payload
length is capped by `MAX_FRAME_LEN` and by the caller's per-state cap, whichever is
smaller").

**Reproducer:**
`cargo test -p horizon-probe --test malformed_frames -- --ignored`
(test `probe_0001_oversized_handshake_length_is_refused_before_the_body`).

**Minimal failing bytes** (sent as the whole first frame, body never sent):

```
ff ff 7f          VarInt 2 097 151  (21-bit maximum)
81 20             VarInt 4 097      (one byte over the status cap)
```

**Expected:** the connection is refused promptly — the frame is larger than any
handshake can be, and `net/frame.rs` promises a per-state cap enforced before the
body is awaited.

**Observed on this tree:**

```
prefix ff ff 7f -> connection still open after 2 s (closed only at the 5 s idle timeout)
prefix 81 20    -> connection still open after 2 s (closed only at the 5 s idle timeout)
```

**Why:** `crates/horizon-server/src/net/connection.rs` reads the handshake with
`frame::MAX_FRAME_LEN` (2 097 151), and `frame::read_frame_compressed` does
`vec![0u8; length]` before `read_exact`, so the announced length is reserved and
then awaited:

```rust
let handshake = match read_stage(&mut stream, frame::MAX_FRAME_LEN, None,
                                 HANDSHAKE_IDLE_TIMEOUT, &mut shutdown).await?
```

**Measured cost** (`/proc/<pid>/status`, 200 connections each sending only
`ff ff 7f`, `max_connections = 256`):

| point | VmSize | VmRSS | Threads |
| --- | --- | --- | --- |
| idle | 145 304 KiB | 8 056 KiB | 3 |
| after 200 three-byte prefixes | 556 100 KiB | 9 256 KiB | 3 |
| after the 200 timeouts | 145 700 KiB | 8 472 KiB | 3 |

+410 796 KiB of address space = 200 × 2 MiB, released again after the 5 s idle
timeout (all 200 connections closed at ~4.5 s, process exited 0). RSS barely moves
because `vec![0u8; n]` is lazily zero-faulted; a peer that *does* send the body
makes RSS follow. At the configured maximum `max_connections = 4096` this is ~8 GiB
of reservation from 12 KiB of traffic.

**Suggested fix (integrator's call):** read the handshake with a handshake-sized
cap (the status state's 4096 is already generous for a 255-byte host), or reject a
declared length against the per-state cap before `read_exact`. No probe change is
needed; drop the `#[ignore]` on the reproducer when it lands.

---

## Everything else: no defects found

Evidence, all reproduced against the real binary (commands in the table are
`cargo test -p horizon-probe --test <suite> <name>`):

| area | test | result |
| --- | --- | --- |
| status body is `id 0x00 \|\| VarInt(byte length) \|\| JSON`, canonical frame prefix, valid JSON, `version.protocol = 763`, `players.max` from config, motd round-trip with 4-byte UTF-8 | `status_exchange::status_response_is_id_then_varint_byte_length_then_json` | pass |
| pong is `id 0x01 \|\| i64 BE`, exact for `0, 1, -1, i64::MAX, i64::MIN, 0x00ff00ff00ff00ff` | `status_exchange::pong_echoes_every_long_exactly` | pass |
| pipelined handshake+status+ping in one write; byte-at-a-time fragmentation | `status_exchange::{pipelined_handshake_status_and_ping_in_one_write,status_exchange_survives_byte_at_a_time_fragmentation}` | pass |
| status-only client hanging up is not an error | `status_exchange::client_may_hang_up_after_the_status_response` | pass |
| handshake `next_state = 2` (login) never gets a status body, server survives | `status_exchange::handshake_next_state_login_gets_no_status_json` | pass |
| status served for client protocol 4 / 47 / 763 / 9999; pong echoes each | `status_exchange::status_is_served_for_any_client_protocol_version` | pass |
| unknown `next_state = 3` refused with no body | `status_exchange::an_unknown_next_state_is_refused_without_a_status_body` | pass |
| 21 malformed cases: overlong/4-byte/5-byte prefix, 3 continuation bytes, negative length, zero-length frame, 4097 over the status cap on the *status* read, truncated frame, host > 255 bytes, negative host length, invalid UTF-8 host, handshake trailing byte, unknown ids, status request with trailing bytes, ping with 7/9 bytes, ping without status, second status request, garbage frame | `malformed_frames::every_malformed_case_is_refused_and_the_server_stays_up` | pass — every case closed (≤ 2 s, or ≥ 4 s for the two idle-bound cases), never served, server alive and still answering after every fifth case |
| 256 seeded random-byte cases, seed `0x484f52495a4f4e31` (`b"HORIZON1"`), 4 workers, replayable per case index | `fuzz_seeded::seeded_random_frames_never_take_the_server_down` | pass — no panic in the log, process alive, valid status ping after the storm |
| 100 concurrent exchanges, every pong echoes its own `long` (cross-talk detector) | `burst_and_idle::one_hundred_concurrent_status_pings_all_echo_their_own_long` | pass |
| `max_connections = 8`: 32 further connections refused and closed with no body, refusal logged, permits released afterwards | `burst_and_idle::a_burst_over_max_connections_is_refused_and_the_server_recovers` | pass |
| silent connection and a half-read VarInt prefix closed at the 5 s idle timeout; permits back (4 fresh exchanges) | `burst_and_idle::idle_connections_are_closed_at_the_idle_timeout_and_do_not_leak` | pass |
| `SIGTERM` after 12 malformed connections: exit 0, summary + save hook logged, no panic, port rebindable | `lifecycle_abuse::sigterm_after_abuse_exits_zero_and_releases_the_port` | pass |
| 4 idle connections + `SIGTERM`: exit 0, `accepted=4`, `drained + aborted = 4`, `save_hook_runs=1` | `lifecycle_abuse::sigterm_with_idle_connections_drains_them_and_accounts_for_every_one` | pass |
| a second `SIGTERM` never leaves the process running and never panics (exit 0 with the summary, or exit 2 with "forcing immediate exit") | `lifecycle_abuse::a_second_sigterm_never_leaves_the_process_running_or_panicking` | pass |

### Not covered, and why

- **Exit code 2 during the drain is not forced end-to-end.** With the I1
  dispatcher every connection stage selects on the shutdown broadcast, so an open
  idle connection no longer keeps the drain busy: the process drains in
  milliseconds and exits 0 before a second signal can land. The branch is still
  asserted as *self-consistent* (exit 2 only with "forcing immediate exit", and
  only when a second signal was actually sent), but a deterministic end-to-end
  trigger needs a deliberately slow task the probe cannot create from outside.
- **A status response larger than the 32767-byte string cap is not reachable from
  a shipped config**: `server.motd` is validated to 1..=256 bytes, so the JSON
  stays far below the cap.
- **The binary was tested as built from the working tree**, which contained the
  uncommitted I1 work. The status path itself is I0 code
  (`status::serve_after_handshake`), but a defect in committed `main` that the I1
  diff happens to mask would not show up here.

---

## Observed during the gate, outside the probe's ownership (for the integrator)

Found while running `cargo fmt --all -- --check`, `cargo clippy --workspace
--all-targets -- -D warnings` and `cargo test --workspace` on the same tree. The
probe does not touch these files, and none of its tests depend on them.

### OB-1 — `fmt` and `clippy` are red on the in-flight I1 files

- `cargo fmt --all -- --check` (exit 1) diffs
  `crates/horizon-server/src/net/connection.rs:332`,
  `crates/horizon-server/tests/binary_login.rs:68,91` and
  `crates/horizon-server/tests/login_state.rs:356`.
- `cargo clippy --workspace --all-targets -- -D warnings` (exit 101) fails with
  `clippy::never_loop` at `crates/horizon-server/tests/login_state.rs:394`
  (`let refused = loop { match read(..) { Ok(0) | Err(_) => break true, Ok(_) => break false } }`).

Reproduce: the two commands above, from the workspace root.

### OB-2 — flaky `binary_login::binary_closes_cleanly_when_the_play_client_hangs_up` (S3)

In the full `cargo test --workspace` run this test failed:

```
timeout waiting for "ended=client closed"
INFO horizon-server: 127.0.0.1:40214: login ok name=Steve uuid=... ended=keep-alive timeout
```

It passes when run alone (3/3) and 5/5 under three busy-loop CPU hogs, so it is
not a plain CPU-contention flake. The shape is a `select!` race in the play
session: the client's FIN and the keep-alive deadline (`keep_alive=1s/2s` in that
test) can both be ready, and which branch wins decides the logged outcome. The
test pins `ended=client closed`, so it will fail whenever the deadline wins.

Reproduce: `cargo test --workspace` (full concurrent load); not reproducible
standalone in 8 attempts. Recommendation: either the play session should prefer
read-EOF over the deadline when both are ready, or the test should accept either
terminal outcome with the disconnect reason it actually sent.

### OB-3 — `status_ping::malformed_input_closes_the_connection_and_keeps_the_server_serving` is red on an I0 assertion (merge blocker for I1)

```
thread '...' panicked at crates/horizon-server/tests/status_ping.rs:169:5:
login must be refused in I0
```

`status_ping.rs` is unmodified from `7f4f71d` (I0) and pins the I0 contract
"a login handshake is refused". With the I1 dispatcher a `next_state = 2`
handshake now enters the login state and waits for `Login Start` (30 s), so the
test's non-blocking `login.closed()` is false and the assertion fires. The test
is stale, not the server: whoever lands I1 has to update it in the same PR, and
the task brief for this session explicitly says a login handshake closing/being
served is I1's business, not a bug.

Same test, same file, one case earlier: `assert_closed_after(addr, &[0xFF, 0xFF,
0x7F])` carries the comment "exceeds the status-state cap of 4 KiB, so it is
refused *before* the body buffer is allocated". That assertion now passes only
because the handshake read waits out the 5 s idle timeout and then closes — i.e.
**PROBE-0001 above is exactly the behaviour this I0 comment says must not happen**,
and the I0 test no longer discriminates (it takes 5 s to "pass").

Reproduce: `cargo test -p horizon-server --test status_ping`.
