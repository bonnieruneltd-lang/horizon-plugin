# Horizon agent playbooks

Horizon currently ships all roadmap engines/libraries as merged PRs #1–#10.
What remains is the **server integration layer**: protocol 763, chunk/world
storage, command dispatch, packet-level UI, worldgen, and client-mod surfaces.
That work is split across four agent roles so ownership stays disjoint.

## Roles

| Agent | Playbook | Owns |
| --- | --- | --- |
| Server integrator | [`agents/server-integrator.md`](agents/server-integrator.md) | `horizon-server` binary, protocol/networking, chunk/world adapters, command dispatcher, region tick loop, graceful shutdown. |
| UI developer | [`agents/ui-developer.md`](agents/ui-developer.md) | Menus/GUI packets, chat/tab/scoreboard formatting, resource-pack offer/download UI, custom-item presentation, terminal/spawner views. |
| Bug tester | [`agents/bug-tester.md`](agents/bug-tester.md) | Adversarial tests, fuzzing, crash/concurrency/parity/regression suites, bug reports with reproducers. Does not change gameplay. |
| Feature implementer | [`agents/feature-implementer.md`](agents/feature-implementer.md) | New post-roadmap features, one phase per PR, behind config flags, with tests/docs/benchmarks. |

The integration roadmap and acceptance gates are in
[`docs/server-integration-plan.md`](docs/server-integration-plan.md).

## Shared non-negotiable rules

- Clean-room only: no JVM, Bukkit API, jars, decompiled sources or copied
  assets. Behaviour comes from documentation and observed vanilla behaviour.
- One write owner per region. No global mutable state; cross-region work goes
  through the target region queue. Locks acquired by ascending `RegionId`;
  never held across `await`.
- No item loss. Container move/save/restart must remain byte-identical.
- Every new gameplay feature has a config flag, shipped `false` until its
  acceptance suite passes. Datapack loading and foundation services stay on.
- Save writes are temp + fsync + rename; crash tests are required for anything
  that persists.
- Stable Rust only. `unsafe` needs a safety comment and a test; it is currently
  confined to the runtime Opus FFI in the voice process.
- Gate for every PR: `cargo fmt --all -- --check`,
  `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo test --workspace`, plus the phase integration tests.
- Report benchmark numbers and before/after comparisons in the PR body.
- Do not enable a feature flag without an end-to-end test through the server
  binary.

## Handoff protocol

1. Pick a milestone from `docs/server-integration-plan.md`; claim only the
   files listed under your ownership.
2. Open a focused PR (one integration milestone or one feature). Include the
   gate output and evidence.
3. Bug tester reviews with reproduction steps; integrator reviews region,
   persistence and protocol invariants; UI developer reviews presentation and
   resource-pack contracts.
4. If a change crosses ownership, split it: the owner produces a library API +
   tests, the consumer adds the adapter.
5. Handoffs include: PR link, changed files, acceptance evidence, known gaps,
   and the next unblocked milestone.

## Current green gate

`cargo test --workspace` passes 286 tests; clippy and fmt are clean. The agent
playbooks must keep that green while wiring the server layer.
