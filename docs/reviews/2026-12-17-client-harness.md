# Review: headless client harness (crates/horizon-client)

Date: 2026-12-17  
Reviewer: Horizon lead developer  
Merged: `main` (`79a2d21` merge of `5a74a61`, docs `932e781`)

## What was reviewed

A new workspace crate `crates/horizon-client` plus its `horizon-client` binary:

- an independent protocol-763 client (status, login, play bootstrap, chunk
  decode, keep-alive, clean disconnect),
- a library `Session`/`Event`/`EventHandler` API used by tests and by the binary,
- `tests/acceptance.rs`, which spawns the real `horizon-server` binary through the
  bug tester's process harness and drives it end to end.

Ownership: the bug tester owns `crates/horizon-client/**` and
`crates/*/tests/**`; this merge follows the roster, so the harness is the bug
tester's artefact. The lead developer reviewed it as the merge gate.

## Evidence reproduced by the lead developer

Gate on the branch tip (`5a74a61`) and again after the merge into `main`
(`932e781`):

```
cargo fmt --all -- --check          -> 0
cargo clippy --workspace --all-targets -- -D warnings
                                    -> 0 (no warnings)
cargo test --workspace              -> 0, PASSED=594 FAILED=0 IGNORED=2
```

The acceptance test is not a skipped or in-process stub: it launches the real
`horizon-server` binary as a child process and speaks the wire protocol over a
TCP socket. A live run captured:

- status response: `version_name=1.20.1`, `protocol=763`, `online=0`,
  ping/pong echo answered in under 3 s;
- offline-mode login: username `Steve`, derived UUID
  `5627dd98-e6be-3c21-b8a8-e92344183641`, Set Compression threshold 256;
- join: Join Game for `minecraft:overworld`, Set Center Chunk (0,0),
  Synchronize Player Position teleport id 1,
- chunk: exactly one column (0,0), `min_y=-64`, `height=384`, 24 sections,
  body 11,783 bytes, FNV-1a checksum `8f3ff414e813c3c8`;
- keep-alive: 3 echoes answered, connection survived past the 3 s deadline;
- disconnect: clean, and the server logged `ended=client closed`;
- the server logged `flags_enabled=0` throughout: no feature flag was flipped.

The negative tests use hostile peers (malformed Set Compression, overlong frame
prefix, play Disconnect) and assert typed, bounded errors rather than hangs.

## Findings and limits

- The harness is an independent reimplementation, **not a vanilla client**. It
  exercises the same wire contract, so it is strong evidence for framing, login,
  join and chunk decoding, but it cannot stand in for the vanilla 1.20.1 client
  in the definition of done. That gap stays open and is recorded in
  `docs/server-integration-plan.md`.
- The client lives in the workspace and therefore shares the server's
  dependencies (`horizon-core`, `horizon-nbt`, `horizon-ui`). Cross-checking the
  shared codecs against an external implementation is still worth doing when a
  vanilla client is available.
- The harness is the acceptance vehicle for I4-I10: every later milestone should
  extend it rather than adding a second client.

## Decision

Merged. Gate green, evidence reproduced from a real process, no flag flipped,
and the ownership rule (bug tester owns the harness) is respected. The vanilla
client gap is unchanged by this merge and is not claimed as closed.
