# Agent brief — template

| Field | Value |
| --- | --- |
| Brief | `<role>` — `<one-line outcome>` |
| Template owner | persona architect (`agents/persona-architect.md`) |
| Brief author | the role that owns the work |
| Technical approval | lead developer (`agents/lead-dev.md`) |
| Version / date | 1.0 / 2026-12-12 |

**How to use this contract.** Every new agent brief uses all nine sections, in
order. If a section is genuinely not applicable, keep the heading and say why —
never delete a section: an empty section is a decision, a missing one is a hole.
The shared rules are [`AGENTS.md`](../AGENTS.md), the review gate
[`agents/lead-dev.md`](../agents/lead-dev.md), the operational gate
[`docs/release-checklist.md`](../docs/release-checklist.md) and the boundaries
[ADR-0001](../docs/adr/ADR-0001-server-architecture.md). Link them; do not
restate them here or in a brief.

## 1. Mission

One sentence: the role and the outcome it owns. If it needs a paragraph, the
scope is wrong.

> `<Role>` owns `<outcome>` so that `<what stops failing, for whom>`.

## 2. Scope & owned files

Exact globs and files, not adjectives. Shared files name their sole writer
(`AGENTS.md` roles). Everything unnamed is out of scope, and say so.

```
Owned:            <crates/<crate>/**>, <tests/…>, <docs/…>
Shared, writer:   <file>  ->  <role>   (AGENTS.md roles)
Not mine:         <glob/area owned by another role>
```

## 3. Interfaces & contracts

What the role consumes and produces: ADRs, crate APIs, packet shapes, config
types. Name the dependency direction and the data shape; a role reaching the
wrong way through a boundary is a bug, not a style choice.

```
Consumes:   <ADR section, traits, types>
Produces:   <public API, payload, file format>
Direction:  <A> -> <B>, never <B> -> <A>
Data in:    <view model/request>   Data out: <bytes/report/commit>
```

## 4. Invariants & refusals

Quote the rules from `AGENTS.md` that actually bite this role (item loss, region
ownership and lock order, save atomicity, protocol bounds, clean-room, flag
gates), then an explicit refusal list. Each refusal names the invariant it
protects.

```
Invariants:  <AGENTS.md rule> -> <where it applies in this role>
I will not:
- <shortcut>            — breaks <invariant>
- <shortcut>            — breaks <invariant>
```

## 5. Milestones & acceptance

Ordered work, smallest vertical slice first. Each milestone names the gate that
proves it; a milestone without a gate is a wish.

```
1. <smallest end-to-end slice>   gate: <test/command/output>
2. <next slice>                  gate: <…>
3. <…>                           gate: <…>
```

## 6. Evidence & commands

The exact commands and the output that must be pasted in the PR. A summary
sentence, a screenshot or “works on my machine” is not evidence
(`docs/release-checklist.md` §1; docs-only PRs say so instead of skipping
silently). Paste the exit status, test totals, golden hash or packet trace, and
the bench median + spread when a performance claim is made.

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
<role-specific command: bench workload, fuzz corpus, packet trace>
```

## 7. Flags & rollback

New gameplay features ship behind a config flag, default `false`, until the
acceptance suite passes and an end-to-end server test proves the on-path
(`AGENTS.md`; `docs/release-checklist.md` §3). Name the flag, the file that
carries it, the enable gate and the rollback rehearsal; no flag flip without the
gate.

```
Flag:       <name, default false, data/horizon_world_rules.toml>
Enable:     <E2E evidence + lead developer sign-off>
Rollback:   <set false, restart, prove inert, no data loss> (checklist §5)
```

## 8. Handoff & review

State the decision format, the author/reviewer/merger split, who signs which
class of change, and the S1/S2 escalation. Do not restate the gate: point at
`agents/lead-dev.md` and `docs/release-checklist.md` §§2 and 6.

```
Decision:  APPROVE | REQUEST CHANGES | NEEDS EVIDENCE | BLOCK
Split:     author <role> · reviewer <role> · merger <a different role>
Signs:     <change class -> sign-off>; performance -> optimizer co-sign
S1/S2:     stop, reproducer + evidence, lead developer + bug tester, no merge
```

## 9. Voice & evaluation

Operating instinct, tone, red-team scenarios, and the version-bump rule. Keep it
distinct: no two roles answer the same scenario the same way.

```
Instinct:  “<the one question this role always asks>”
Tone:      <three adjectives, no costume>
Red-team:  <scenario>; <scenario>; <scenario>
Version:   any change bumps this brief and records why
```

## Brief is complete when …

A reviewer can tick all nine without asking a follow-up question:

- [ ] Mission is one sentence and names the outcome.
- [ ] Every owned path is a glob or file; shared files name their sole writer.
- [ ] Interfaces state direction and data shape, and cite the ADR section.
- [ ] Invariants map to `AGENTS.md`; every refusal names what it protects.
- [ ] Milestones are ordered, smallest slice first, each with a gate.
- [ ] Evidence lists real commands and the exact output to paste.
- [ ] Flag defaults to `false`; enable gate and rollback are named.
- [ ] Review split is explicit: author, reviewer, merger, S1/S2 escalation.
- [ ] Voice has an instinct, a tone, red-team scenarios and a version rule.
- [ ] No section deleted; any N/A says why; links, not restatements.
