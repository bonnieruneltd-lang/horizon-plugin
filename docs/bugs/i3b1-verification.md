# I3b1 verification: inventory and container windows

**Tip reviewed:** `7f6a663412100b690b7e233c34b560e5c4b4e57e` (base `eb779d8`)  
**Verification branch:** `verify-i3b1`  
**Method:** Integration tests below spawned the real `horizon-server` binary with the existing `ServerProcess` harness and used protocol-763 frames over TCP.

## Claim results

| # | Verdict | Exact command | Observed output |
|---|---|---|---|
| 1. Item conservation across clicks | **Falsified** for supported partial quick-move behavior. No persistent loss/duplication was observed: the server's conservation guard rejected the candidate and left the authoritative count at 90. However, a client-reachable shift-click which should partially merge a 64-stack into a matching 10-stack instead overwrites slot 0 in the candidate, computes 74 instead of 90, and disconnects the client. The supported quick-move path therefore does not resolve this valid partial move. | `cd /home/runner/workspace/work-verify-i3b && . /home/runner/workspace/env.sh && export CARGO_BUILD_JOBS=2 && cargo test -p horizon-server --test container_windows partial_shift_merge_preserves_source_slot_and_all_other_stacks -- --exact --nocapture` | **FAILED** as a regression test: `after rejected partial shift: A=[10, 64], B=[16], total=90`; then `got packet 0x1a, disconnect=Some((26, "{\"text\":\"Container click rejected safely: item-count invariant violated: 90 before, 74 after\"}"))`. The observer confirms the persisted stacks still sum to 90. This is a fail-closed safety guard, not evidence of committed item loss. |
| 2. CAS under two-connection click race | **Confirmed** for the reproduced simultaneous state-0 pickup. | `cd /home/runner/workspace/work-verify-i3b && . /home/runner/workspace/env.sh && export CARGO_BUILD_JOBS=2 && cargo test -p horizon-server --test container_windows concurrent_players_cannot_pick_up_the_same_container_stack -- --exact --nocapture` | `1 passed; 0 failed`. Both clients sent the same pickup before reading updates; assertions require exactly one winner and `64 + cursor1 + cursor2 == 128`. No duplicate cursor or negative/overfull stack was observed. |
| 3. Hostile frame bounds and rejection | **Confirmed** for malformed/truncated, frame-oversize, wrong window, unsupported mode, forged item NBT, and a malformed NBT declaration. | `cd /home/runner/workspace/work-verify-i3b && . /home/runner/workspace/env.sh && export CARGO_BUILD_JOBS=2 && cargo test -p horizon-server --test container_windows malformed_and_oversized_clicks_are_typed_protocol_errors_without_panic -- --exact --nocapture`<br>`cd /home/runner/workspace/work-verify-i3b && . /home/runner/workspace/env.sh && export CARGO_BUILD_JOBS=2 && cargo test -p horizon-server --test container_windows wrong_window_unknown_mode_forged_nbt_and_post_close_clicks_do_not_move_items -- --exact --nocapture`<br>`cd /home/runner/workspace/work-verify-i3b && . /home/runner/workspace/env.sh && export CARGO_BUILD_JOBS=2 && cargo test -p horizon-server --test container_windows huge_declared_click_nbt_is_rejected_without_mutating_container_state -- --exact --nocapture` | Each command: `1 passed; 0 failed`. Malformed/oversized and declared-16-MiB NBT receive typed disconnects; the tests observe no panic and an unchanged chest count. Wrong window closes the window; unknown mode and NBT claiming `id=minecraft:diamond` on numeric stone ID produce no update; clicks after close are ignored. The malformed tiny NBT frame exercises a 16-MiB bounded byte-array allocation before typed rejection, so the per-decode bound is finite but has noticeable request-to-allocation amplification. |
| 4. Item NBT bytes through the window | **Confirmed** for custom name, damage, and custom data on initial contents, cursor pickup, and placement. | `cd /home/runner/workspace/work-verify-i3b && . /home/runner/workspace/env.sh && export CARGO_BUILD_JOBS=2 && cargo test -p horizon-server --test container_windows item_nbt_bytes_survive_pickup_and_placement -- --exact --nocapture` | `1 passed; 0 failed`. The test compares raw NBT tails in the `Set Container Content`, cursor `Set Container Slot`, and destination `Set Container Slot` packets against the original encoded NBT bytes; they match byte-for-byte. |

Additional existing real-binary coverage passed in the workspace run: stale state resync, full destination, invalid/negative slots, repeated stale click, accepted normal pickup/placement, and closed-window commit behavior. A click cannot be delivered after TCP EOF; a frame buffered before the peer disconnect may still be processed, so this does not prove a stronger “no buffered frame after disconnect” ordering guarantee.

## Added tests

- `partial_shift_merge_preserves_source_slot_and_all_other_stacks` — failing reproducer for the partial quick-move bug; also verifies persisted state remains count-conserving after the disconnect.
- `item_nbt_bytes_survive_pickup_and_placement` — compares raw packet NBT bytes.
- `wrong_window_unknown_mode_forged_nbt_and_post_close_clicks_do_not_move_items` — checks no mutation for hostile but well-formed clicks.
- `huge_declared_click_nbt_is_rejected_without_mutating_container_state` — checks typed rejection and unchanged state for a declared huge NBT array.

## Gates

Environment: `. /home/runner/workspace/env.sh`; `CARGO_BUILD_JOBS=2`.

- `cargo fmt --all -- --check` — **PASS**.
- `cargo clippy --workspace --all-targets -- -D warnings` — **PASS**.
- `cargo test --workspace` — **FAIL**, stops after the failing server integration test.
- `cargo test --workspace --no-fail-fast` — **FAIL**; aggregate **624 PASSED / 1 FAILED / 2 IGNORED**. The only failure is `partial_shift_merge_preserves_source_slot_and_all_other_stacks`.

## Recommendation

**Reject I3b1 pending a fix and passing regression test.** The precise failing behavior is claim 1's supported partial quick-move case: `partial_shift_merge_preserves_source_slot_and_all_other_stacks` returns the item-count-invariant disconnect instead of the expected source/destination slot updates. The guard currently prevents a persisted loss, but the candidate move uses the wrong source slot and would overwrite the unrelated slot-0 stack if that guard were absent. Fix the slot identity for partial shift remainders, then require this test and all three gates to pass. The reproduced two-connection CAS and NBT-preservation checks passed; the connection-drop/buffered-frame ordering boundary remains unproven.
