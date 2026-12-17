# Review: I3b1 — inventory and container windows

Date: 2026-12-17
Reviewer: Horizon lead developer
Merged: `main` — `e412625` (branch tip `f0c4a77`, reporter tests `d716f3e`)

## Scope reviewed

Server wiring of the inventory/container half of I3, persistence deliberately left
to I3b2:

- `crates/horizon-server/src/inventory.rs`: connection-owned inventory (hotbar, main,
  armor, offhand), cursor and window state; containment of item totals.
- Container block entities decoded from the loaded region as typed
  `horizon-blockentity` entities and exposed to `horizon_ui` as a `ContainerView`.
- Serverbound `Use Item On` (right-click) on a container block opens the window
  (Open Screen + Container Content); serverbound Click Container resolves through
  `horizon_ui::ClickWindow::resolve` with a `WindowSession`, and the accepted plan
  is applied under the region owner with a compare-and-set against the contents it
  was resolved from.
- A conservation guard: if applying a plan would change the total item count, the
  connection is disconnected rather than committing.
- Additive `horizon-ui` encoders/ids needed by the server (Open Screen, Container
  Content, Set Slot, Cursor, Close) plus tests.

## Evidence reproduced by the lead developer

Gate on the branch tip and again after the merge into `main`:

```
cargo fmt --all -- --check                              -> 0
cargo clippy --workspace --all-targets -- -D warnings   -> 0 (no warnings)
cargo test --workspace                                  -> 0, PASSED=625 FAILED=0 IGNORED=2
```

End-to-end through the real binary (the reporter's added suite, 7 tests in
`crates/horizon-server/tests/container_windows.rs`, all passing): opening a chest,
picking up a stack, placing it, the full NBT byte-identity check, the two-client
same-stack race, stale state resync, wrong-window/unknown-mode/forged-NBT/
post-close clicks, malformed and oversized click frames, and a huge declared NBT
payload. Client-visible sequence observed: Join Game, Set Center Chunk, Player
Position, Chunk Data, Open Screen, Container Content, then Set Slot for the
container slot and the cursor on accepted clicks; item counts stayed 128 through
every rejection and resync, and 90 through the partial shift-click case.

## Findings

1. **A real defect in partial quick-move, found only by the adversarial pass.** A
   shift-click whose destination has only partial space planned the source
   remainder with `remainder()`, a helper written for the carried cursor, which
   embeds `slot = 0`. The integrator applies a change by removing the indexed
   source slot and then calling `set_item`, which indexes by the stack's embedded
   slot, so unrelated items at slot 0 were replaced and the conservation guard
tripped, disconnecting a legitimate client ("item-count invariant violated: 90
before, 74 after"). Fixed by `remainder_at` (preserve the source index). Two
   things matter here: the guard did its job — the persisted containers kept all 90
   items — and the author's own tests passed while the input was broken, so the
   independent pass is what caught it.
2. **Ownership crossing, accepted and recorded.** The integrator added encoder
   functions and packet ids to `crates/horizon-ui/**`, which the UI developer owns,
   in the same commit as the server wiring. The additions are additive and were
   reviewed here, so they are accepted for this change; future non-additive
   `horizon-ui` changes should again go to the UI developer.
3. **Item registry coverage.** Only `minecraft:stone` has a protocol item mapping in
   this slice. Other stored item names fail explicitly instead of being encoded as
   empty, which is the right failure mode, but the mapping table is a gap for
   I6/I9.
4. **The test chest is a synthetic typed block entity** at a fixture coordinate,
   because the block-state registry has no chest mapping yet. Packet handling and
   item conservation are proven; real client rendering of a chest block is not.
5. **Container contents are not persisted yet.** Window state lives in the
   connection and the loaded region, so a restart loses container changes. That is
   I3b2 and it is the next dispatch.

## Decision

Merged. Gate green on the fixed tip and on `main`; the one real defect was found by
an independent pass, fixed at the root, and kept as a regression test with the
reporter's authorship; no feature flag was flipped (the binary still logs
`flags_enabled=0`). I3b2 is unblocked and is now dispatched.
