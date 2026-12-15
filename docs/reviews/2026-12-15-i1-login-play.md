# Review — I1 login/play state machine, compression, keep-alive, fuzz corpus

- Reviewer: lead developer
- Author: server integrator (both runs; the second resumed the same task)
- Files: `crates/horizon-server/**` (net/connection.rs, login.rs, play.rs,
  uuid.rs, disconnect.rs, compression.rs, handshake cap, runtime wiring,
  4 new test files + fixtures/corpus), `horizon-core::ServerSettings` additive
  keys, `data/horizon_world_rules.toml` `[server]` keys, `horizon-server`
  `flate2` dependency, the probe's PROBE-0001 un-ignore

## Decision

```
Decision: APPROVE (after one S2 protocol bug and one S3 regression were found
          in review and fixed)
Scope: I1 only. Status/status goldens unchanged; no UI/core/bench code; no
       feature flag flipped.
Evidence verified (commands + result, run by the reviewer):
       cargo fmt --all -- --check                            -> exit 0
       cargo clippy --workspace --all-targets -- -D warnings -> exit 0
       cargo test --workspace                                -> 518 passed, 0 failed
       independent spec client (Python, not repo code) against the binary:
         handshake(next_state=2) -> Login Start (no login ack, per 763)
         -> Set Compression 256 -> Login Success name=Probe
            uuid=3f0ca0c8-9f16-3b87-92fb-b626b9a1bb99
            (= MD5("OfflinePlayer:Probe") v3/variant, verified separately)
         -> play Keep Alive 0x23 -> echo on 0x12 -> second 0x23 -> OK
         silent client -> play Disconnect 0x1A
            {"text":"Timed out: no keep-alive reply within 2s"} -> clean close
         SIGTERM -> exit 0; log shows `login ok` at success and
            `session end ... ended=keep-alive timeout` separately
       probe suite (independent codec): PROBE-0001 reproducer now passes, 256
         seeded fuzz cases, 21 malformed cases, 100-ping burst, cap refusal
Blocking issues: two, both fixed before merge (below)
Non-blocking notes:
       - Login Start accepts the name-only form as "no UUID" (documented,
         pinned); a client-supplied UUID is decoded but never trusted.
       - keep_alive_secs/timeout are configurable so tests do not sleep 15 s;
         shipped defaults are the vanilla 15/30 pair and validation enforces
         timeout >= interval.
       - `horizon_ui` ids are the authority and are pinned by
         `codec_goldens::i1_play_ids_match_the_documented_763_table`. The
         first integrator run claimed 0x1B/0x24 for Disconnect/Keep Alive;
         that is the 1.20.2 (764) set. Differential evidence (763 -> 764):
         disconnect 0x1a -> 0x1b, keep_alive 0x23 -> 0x24, chunk 0x24 -> 0x25,
         update_light 0x27 -> 0x28, join 0x28 -> 0x29, open_screen 0x30 -> 0x31,
         serverbound keep_alive 0x12 -> 0x14. The merged UI table is 763 and is
         correct.
       - Play accepts keep-alive only; Join Game and chunk streaming are I2.
       - The `unused workspace dependency horizon-server` warning is cargo
         manifest lint, not clippy; it clears when a crate uses the entry.
Risk / rollback: additive; no persisted state; revert is a clean revert.
```

## The two blocking issues

1. **S2 — Login Acknowledged is not a 763 packet.** The first pass waited for a
   clientbound-triggered login ack that only exists from 1.20.2 (764). A vanilla
   1.20.1 client would have been held until the login idle timeout and
   disconnected; the tests passed only because the test client also sent the
   764-only packet (the same "golden encodes the bug" shape as the I0 status
   length prefix). Fixed: Login Success goes straight into play, and
   `a_client_that_sends_nothing_after_login_start_reaches_play` plus
   `a_login_ack_from_a_1_20_2_client_is_an_unknown_play_packet` pin it.
2. **S3 — handshake frame cap (PROBE-0001, regression from I0).** The dispatcher
   read the handshake with the 2 MiB global cap, so a three-byte prefix reserved
   2 MiB and held the connection for the 5 s idle timeout; 200 connections added
   +410 MB of address space. Fixed with `MAX_HANDSHAKE_FRAME = 4096` and a
   compile-time pin; `status_ping.rs` now bounds the refusal to < 1 s so the
   assertion discriminates again, and the probe's reproducer is un-ignored.

Also fixed in this PR: debug instrumentation from the interrupted run
(a 500 ms `timeout(...)` around the play read — cancellation-unsafe, it could
drop a partially read frame and desync the stream — plus two log lines per
loop), two tests nested inside another test body that had never run, and the
stale I0 assertion that login is refused.
