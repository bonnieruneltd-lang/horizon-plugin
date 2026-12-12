# Horizon benchmarks

Status: 2026-12-12. Owner: optimizer (`agents/optimizer.md`). This page
summarises the measurement protocol, the commands, and the honest status of the
committed `bench-*.txt` baselines. It records no new measurement.

## Protocol

A number is reportable only with all of these (full text in
[`agents/optimizer.md`](../agents/optimizer.md)):

1. **Workload name** — the `horizon-bench` selector and what it exercises.
2. **Median of at least 5 runs**, plus spread and min/max. One run is an anecdote.
3. **Toolchain** — `rustc --version`, `--release` profile, target triple.
4. **Machine** — CPU model, physical cores, RAM, OS and kernel.
5. **Before/after** on the same machine in the same session, interleaved when the
   delta is small; different days are two numbers, not a comparison.
6. **Scope honesty** — say what the number is *not*: a derived per-op cost is
   labelled derived, a library micro-benchmark is never end-to-end tick latency,
   and a counter pass is never a wall-clock win.

## Commands

```
rustc --version && cargo --version
cargo run --release -p horizon-bench                 # default: phase 0 workloads
cargo run --release -p horizon-bench -- <selector>   # storage gameplay progression customitems
                                                     # automation ops voice redstone datapacks
```

## Baseline status

Every baseline below is a **single run** with no run count, spread, min/max,
machine or rustc field. None is protocol-compliant; each file now carries a dated
status header saying so. Do not quote a spread for these — none was measured, so
any spread would be invented — and do not cite the ratios (2667.50x, 1602.10x,
10.21x) as a median until a protocol run replaces them.

| File | Producing selector | Status | Owner |
| --- | --- | --- | --- |
| `bench-phase0.txt` | default full run | grandfathered single run — re-baseline pending | optimizer |
| `bench-phase1.txt` | `gameplay` | grandfathered single run — re-baseline pending | optimizer |
| `bench-phase2.txt` | `progression` | grandfathered single run — re-baseline pending | optimizer |
| `bench-phase3.txt` | `customitems` | grandfathered single run — re-baseline pending | optimizer |
| `bench-phase4.txt` | `automation` | grandfathered single run — re-baseline pending | optimizer |
| `bench-phase5.txt` | `ops` | grandfathered single run — re-baseline pending | optimizer |
| `bench-phase6.txt` | `voice` | grandfathered single run — re-baseline pending | optimizer |
| `bench-feature-a.txt` | `redstone` | grandfathered single run — re-baseline pending | optimizer |
| `bench-datapacks.txt` | `datapacks` | grandfathered single run — re-baseline pending | optimizer |
| `bench-milestone1.txt` | `storage` | grandfathered single run — re-baseline pending | optimizer |

Re-baselining needs five release runs per workload with machine and `rustc`
recorded; it is the optimizer's next task, not done here. The audit's
`grep -c 'rustc\|machine\|CPU\|spread' bench-*.txt` evidence returns 0 at
`4a64b13`; those words now appear in the status header, which is a label, not a
measurement. The audit table stays a dated snapshot of that commit.

## References

- [`agents/optimizer.md`](../agents/optimizer.md) — protocol, baseline protocol, co-sign format.
- [`docs/audit-2026-12-12.md`](audit-2026-12-12.md) — Class B finding and correction queue.
