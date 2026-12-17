# ADR-0002 — Chunk bytes on the client path: palette policy and its own golden

- Status: Accepted (unblocks I2b; lead developer owns this text, the integrator
owns the server change, the bug tester owns the probe assertion)
- Date: 2026-12-16 (revision 2 — decision 4 of revision 1 was wrong; see Context)
- Deciders: lead developer (owner), server integrator (consumer), bug tester
  (probe assertions), UI developer (not affected)
- Supersedes: none. Amends `docs/server-integration-plan.md` § I2 only where the
  plan is silent about which bytes a client receives. No feature flag changes.

## Context

I2a pins a deterministic fixture column (`crates/horizon-server/src/world/fixture.rs`)
and freezes its bytes in `tests/chunk_goldens.rs`. The fixture is a
**specification**: `fixture::policies()` forces `PalettePolicy::Direct { bits: 9 }`
on section 2 because Horizon's twelve-state registry would otherwise pick a
four-bit indirect palette, and the golden proves the nine-bit packing a growing
registry forces without inventing 300 states to trigger it.

I2b streams a column to a joined client. `crates/horizon-server/src/world/vanilla.rs`
translates Horizon ids to vanilla 763 block-state ids and re-encodes for the
client. The checkpoint note recorded the resulting probe failure
(`join_streams_the_fixture_column_in_order`: section 2 arrives indirect at 4 bits,
the probe expects direct at 9) and called it a spec decision.

**Revision 1 of this ADR decided wrongly.** It said the client path should reuse
`fixture::policies()`, on the reasoning that the streamed bytes should be the
bytes the golden pins. That is impossible, and the integrator's first attempt
proved it before any code shipped: a 9-bit direct container can hold values
`0..=511`, and the mapped vanilla ids are far above that (glass `519`,
sandstone `535`, deepslate `22450`; 1.20.1 has ~26k block states). The world-model
golden is encoded over *Horizon* ids, which are dense and small; the client
stream is encoded over *vanilla* ids, which are not. The two byte streams are
different by construction and cannot share one golden or one policy set.

So the real question was narrower than revision 1 assumed: what does the client
path promise, and where is it pinned?

## Decision

1. **Two encoding contracts, two goldens.** The world-model golden (I2a,
   `chunk_goldens.rs`, Horizon ids, `fixture::policies()`) is unchanged and keeps
   pinning the codec. The client path gets its **own** pinned golden over the
   translated column, so the bytes a client actually receives are evidence, not
   an inference from a different byte stream.
2. **Id translation does not make palette decisions.** `world::vanilla` maps ids
   one-to-one and takes the policy set as a parameter; it never picks a policy
   for the caller. A missing mapping stays an error
   (`WorldError::NoVanillaMapping`), never a silent air.
3. **The client path's policy is `PalettePolicy::Auto` for every section**, and
   each call site spells it. `Auto` is the correct client-path policy precisely
   because vanilla ids are sparse and large: it picks the smallest legal
   container, indirect while the section's distinct-state count fits
   (`4..=8` bits for blocks) and direct (up to 15 bits) when it does not. Forcing
   a width for the client would be inventing a cost the registry does not need.
4. **The probe asserts the client-path contract, not the world-model one.** The
   bug tester's `join_stream.rs` is rewritten against this ADR — mapped vanilla
   ids, `Auto` shapes per section — and the integrator's `join_state.rs` asserts
   the same shapes over a real socket plus byte-identity to the new client
   golden. Two independent artifacts (a frozen hex golden and an independent
   decoder) must agree; a single artifact agreeing with itself is not evidence.
5. **`ChunkColumn` does not grow a policy field.** Nothing in the world model
   needs one in I2b, and an API change to the shared world model is its own
   integrator PR with its own review.

## Rejected alternatives

- **(Revision 1) Reuse `fixture::policies()` on the client path.** Rejected as
  impossible: the mapped vanilla ids do not fit a 9-bit direct container, so the
  encode is an error, not a choice.
- **Relax the client to a fixed 15-bit direct for every section.** Legal, and
  rejected: it pays ~2 bytes per 16 blocks in every section, including the 21
  empty ones, and pins a width the registry does not require. `Auto` sizes each
  section to its contents.
- **Send the untranslated Horizon column** (matching the I2a golden and the old
  probe assertion). Rejected: a 763 client resolves palette entries against the
  vanilla registry, so Horizon ids render as arbitrary other blocks. A chunk that
  is byte-correct and visually wrong is the exact failure the I2a module doc
  warns about.
- **Keep one golden and call it "the chunk" in both roles.** Rejected: it is how
  the checkpoint ended up with two documents disagreeing. A golden pins one byte
  stream for one contract.
- **Compute the client policy by inspection** (`Auto` unless ids exceed a
  threshold). Rejected: same silent decision as `Auto`, plus a threshold nobody
  owns.

## Consequences

- I2b can merge with a passing gate: the client golden is a new artifact, the
  probe assertion is rewritten once against this ADR, and the I2a golden and
  `fixture::policies()` are untouched.
- `crates/horizon-server/src/world/vanilla.rs` stays a pure translation plus an
  explicit policy parameter; its unit test (mapping table, missing id is an
  error) stays sufficient for what it does.
- The client body for the fixture column is now pinned, so a future change that
  silently alters streamed bytes fails a test instead of shipping — the property
  the checkpoint wanted.
- Any future non-fixture column source must state its policy at the call site.
  `Auto` is the documented default; a source that needs a fixed width passes one,
  as the world-model golden does.
- The bug tester's rewrite is authorized by decision 4. The old assertion
  described the world-model spec, not the streamed bytes; the new one describes
  what a client receives, and the ADR records why it changed so the change is
  not mistaken for weakened evidence.
