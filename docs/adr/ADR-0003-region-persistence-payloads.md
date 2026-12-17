# ADR-0003 — Region persistence: durability mechanics vs payload ownership

- Status: Accepted (unblocks I3a; lead developer owns this text, the server
  integrator implements the library change and the adapter, the bug tester
  co-signs the crash surface)
- Date: 2026-12-16
- Deciders: lead developer (owner), server integrator (consumer and implementer),
  bug tester (crash/torn-file evidence), UI developer (not affected)
- Supersedes: none. It records the ownership split that
  `docs/server-integration-plan.md` § File ownership left unstated for
  `crates/horizon-persistence/**`.

## Context

I3a needs a real chunk store: the world the server streams must be mutable and
must survive a restart and a `kill -9`. `crates/horizon-persistence` already owns
the durability mechanics (`atomic_write` = temp + `fsync` + `rename` + directory
`fsync`, a checksummed region file format, `DirtyTracker` with per-region
generations, and `SaveTimer` with a `RegionSnapshotSource`), but its persisted
unit is **block entities**: `Snapshot { region, entities: Vec<BlockEntity> }`,
encoded as NBT through `horizon-blockentity`.

A chunk column is not block entities. The integrator stopped at the boundary
rather than fabricating entities to carry terrain or bypassing `RegionStore` with
a server-local file format, which is the right call: the first would lie in the
file format, the second would duplicate the durability mechanics in the server
and let them drift from the library the plan says to wire.

The missing decision is which side owns what. This ADR fixes it before code
exists, so review points at a decision rather than an opinion. It changes no
feature flag and no wire behaviour.

## Decision

1. **The library owns durability mechanics; it never learns what a chunk is.**
   File naming, magic/version/checksum framing, temp + `fsync` + `rename` +
   directory `fsync`, leftover-temp and torn-file detection, per-region dirty
   generations and the periodic save loop stay in `horizon-persistence`.
2. **The persisted unit becomes a region payload: opaque bytes plus a kind
   discriminator.** The store writes `PayloadKind::BlockEntities` (today's
   entity snapshot) or `PayloadKind::Chunks` (the server's column bytes) and
   never parses the payload. A file whose kind/version it cannot interpret is
   refused as corruption, not guessed at.
3. **The consumer supplies the payload.** The save loop takes a payload source
   (`fn payload(&self, region) -> Option<(PayloadKind, Vec<u8>)>`, or the closest
   shape that keeps `None` meaning "nothing to save") instead of one that
   returns `Vec<BlockEntity>`. The existing entity path stays available as a
   thin adapter over it, so `RegionStore::save/load`, the entity snapshot format
   and every current consumer keep working unchanged; this is an additive
   library change, not a rewrite.
4. **The server owns column serialization.** A deterministic, versioned,
   byte-stable encoding of a column (including sections, palettes as stored,
   biome, light and block entities) lives in `crates/horizon-server`. The same
   column reloaded and re-encoded must produce identical bytes, and an
   unmodified fixture column must still encode to the pinned client golden
   (`crates/horizon-server/tests/fixtures/chunk/client_column_0_0.hex`) after a
   store round trip.
5. **Corruption is refused at the boundary; recovery is the consumer's policy.**
   A checksum mismatch, a bad version, a truncated payload or a leftover temp
   file is detected by the library and surfaced as an error. The server decides
   what a missing unreadable region means (fall back to the last committed state,
   never stream partial or invented terrain) and must not start with a silently
   empty world when a file exists but is unreadable.
6. **Lock and write discipline is unchanged**: one write owner per region, locks
   acquired by ascending `RegionId`, never held across `await`, and the payload
   callback runs on the owning region's thread (no region lock taken by the save
   loop).
7. **No new dependencies, stable Rust, no `unsafe`.**

## Rejected alternatives

- **Encode columns as fabricated block entities.** Rejected: it puts a lie in
  the on-disk format and makes the entity codec responsible for terrain it does
  not describe.
- **Let the server write its own region files with `atomic_write` and re-implement
  dirty tracking and the timer.** Rejected: it duplicates the durability
  mechanics the plan says to wire, and two implementations of temp+fsync+rename
  drift. The primitives may be used directly by tests, not by a second store.
- **Put the chunk codec in `horizon-persistence`.** Rejected: the library would
  then depend on the server's world model, which inverts the dependency and makes
  the persistence crate unusable by the feature engines that use it today.
- **One mega-change across both crates without a decision.** Rejected by the
  ownership rule (cross-ownership changes split into a library API change plus
  an adapter) and because a reviewer cannot tell a library contract change from
  server semantics in one diff.

## Consequences

- I3a lands as two focused changes: (a) the additive payload/kind API in
  `horizon-persistence` with its own tests, (b) the server adapter — region-keyed
  chunk store, column encoding, timer and shutdown-drain wiring, restart and
  crash tests.
- `horizon-persistence` gains one public concept (`PayloadKind` plus a payload
  source) and keeps its current one; existing callers compile unchanged.
- The bug tester co-signs the crash surface: a kill -9 mid-dirty-window must
  leave either the previous or the new complete file, and a torn or corrupt file
  must be refused rather than loaded.
- The server's on-disk column format becomes its own versioned artifact, so a
  later wire change (ADR-0002 territory) does not silently reinterpret stored
  data.
