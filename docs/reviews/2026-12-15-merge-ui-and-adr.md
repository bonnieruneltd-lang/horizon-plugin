# Review — UI payload crate (I6a–e) and ADR-0001 revision

- Reviewer: lead developer
- Commits reviewed: `25419b7`, `94ee787`, `d5e8a00`, `339ceaf`, `025a3f9` (UI);
  `fa006e8` (ADR-0001 revision)
- Merge commits on `main`: `e7329ef` (UI), `18f3160` (ADR)

## Decision

```
Decision: APPROVE
Scope: crates/horizon-ui (view models + protocol 763 payload encoders),
       docs/adr/ADR-0001-server-architecture.md revision. No server code,
       no feature flag, no data change.
Evidence verified (commands + result):
       cargo fmt --all -- --check                         -> exit 0
       cargo clippy --workspace --all-targets -- -D warnings -> exit 0
       cargo test --workspace                             -> 360 passed, 0 failed
       (286 pre-existing + 74 new horizon-ui tests)
       git grep tokio|std::net|TcpStream|UdpSocket|unsafe crates/horizon-ui/src -> no hits
       crates/horizon-ui has no dependency on horizon-server
Blocking issues: none
Non-blocking notes:
       - ClickWindow::encode_payload clamps window_id to 0..=255 instead of
         rejecting an out-of-range id; the server must validate the id before
         encoding, or the writer should return an error. Tracking as a UI
         follow-up, not a merge blocker (no caller yet).
       - The workspace now declares `horizon-ui` in workspace.dependencies with
         no consumer; the I0 server crate consumes it and the warning clears.
Risk / rollback: additive crate, unreferenced by the binary until I0;
       rollback is a revert with no data impact.
```

## Why the ADR moved with this merge

The ADR revision promotes `horizon-ui` from a `horizon-server` module to a
crate, names `horizon-ui` the owner of the protocol-763 id tables and fixes the
I0 proof list (state-scoped ids, invalid-config exit, double SIGTERM, cwd
independence, codec goldens, `ui_boundary`, no flag flipped). The merged UI
branch is exactly that crate, so the two land together: the ADR describes what
exists, and the `ui_boundary` test (I0) can now be written against a real crate
edge.
