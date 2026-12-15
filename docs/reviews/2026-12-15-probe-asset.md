# Review — independent protocol probe (bug tester)

- Reviewer: lead developer
- Author: bug tester
- Files: `crates/horizon-probe/**` (new test-only crate), root `Cargo.toml`
  member line, `Cargo.lock`

## Decision

```
Decision: APPROVE as a test asset; PROBE-0001 is a real finding and is
          tracked as an I1 fix (not a probe change).
Scope: new test-only crate + workspace member. No production crate touched.
Evidence verified (commands + result, run by the reviewer):
       cargo test -p horizon-probe -> 24 passed, 1 ignored (the PROBE-0001
       reproducer), 0 failed: 14 lib unit tests, 8 status-exchange, 3 malformed
       frame suites, 2 burst/idle, 4 fuzz (256 seeded cases)
       the crate does not depend on horizon-core/horizon-server/horizon-ui, so
       its decoder can disagree with the server
Blocking issues: none for the crate. PROBE-0001 (below) blocks I1, not this.
Non-blocking notes:
       - The probe spawns `target/debug/horizon-server`; it must be built first
         (`cargo build -p horizon-server`). The suites do that implicitly through
         cargo's test profile only when the binary already exists, so the README
         in BUGS.md states the build step.
       - One reproducer is `#[ignore]`d on purpose: it fails today. The un-ignore
         is the I1 acceptance step, and the lead commits it with the fix.
Risk / rollback: test-only crate; revert removes no production code.
```

## Findings this asset produced

1. **PROBE-0001 (S3, regression from I0).** The I1 dispatcher reads the
   handshake with `MAX_FRAME_LEN` (2 MiB), so a three-byte prefix reserves 2 MiB
   and holds the connection for the 5 s idle timeout: 200 connections added
   +410 MB of VmSize. At `max_connections = 4096` that is ~8 GiB from ~12 KiB of
   traffic. I0 read it with the 4 KiB status cap and `status_ping.rs` still says
   "refused *before* the body buffer is allocated" — the assertion now passes
   only because the idle timeout closes the connection, so it stopped
   discriminating. Fix assigned to the integrator: per-state handshake cap, then
   un-ignore the reproducer.
2. **OB-2 (S3).** `binary_login::binary_closes_cleanly_when_the_play_client_hangs_up`
   is a `select!` race between client FIN and the keep-alive deadline, and it
   also depended on a log line that was only written when the session ended.
   Fix assigned: split `login ok` (at success) from `session end … ended=…`.
3. **OB-3 (stale I0 assertion).** `status_ping.rs` pins "login must be refused in
   I0"; I1 serves login, so the case has to be updated in the I1 PR.
4. **OB-1.** fmt/clippy red on the in-flight I1 files (`clippy::never_loop` in
   `login_state.rs`), fixed in the same PR.

Everything else the probe attacks passed against the real binary: 21 malformed
frame cases, 256 seeded random-byte cases (seed `0x484f52495a4f4e31`, replayable
per index), 100 concurrent pings with per-connection pong echo, connection-cap
refusal and recovery, idle-timeout cleanup, and SIGTERM-after-abuse.
