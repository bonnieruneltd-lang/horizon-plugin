# Horizon benchmarks

Status: re-baselined 2026-12-15 under the protocol below, and extended the same
day with a `server` library workload (`bench-server.txt`). Owner: optimizer
(`agents/optimizer.md`). The 2026-12-12 single-run numbers are kept verbatim in
each `bench-*.txt` as a dated diagnostic, not as evidence.

## Protocol — only protocol-compliant numbers may be quoted

A number is reportable only with all of these (full text in
[`agents/optimizer.md`](../agents/optimizer.md)):

1. **Workload name** — the `horizon-bench` selector and what it exercises.
2. **At least 5 runs**, serial, one binary, one session; **median plus the
   min–max spread** per metric. One run is an anecdote; a spread that was never
   measured may not be quoted.
3. **Machine** — CPU model, the vCPU quota the process actually ran under, RAM,
   OS and kernel, plus the 1-minute load average before and after the runs.
4. **Toolchain** — `rustc --version`, `cargo --version`, `--release` profile,
   target architecture.
5. **Scope honesty** — say what the number is *not*: a derived per-op or
   per-link cost is labelled derived, a library micro-benchmark is never
   end-to-end tick latency, and a counter ratio is never a wall-clock win.
6. **Before/after** on the same machine in the same session, interleaved when
   the delta is small; different days are two numbers, not a comparison.
7. **Commit stamp** — the `# commit` header field names the measured tree:
   `<sha> (clean working tree)` or `<sha> + uncommitted working tree (N changed
   paths)`. It is written by the harness from `git rev-parse HEAD` and
   `git status --porcelain` when the header is printed; `--aggregate` prints
   `not recorded` because those runs happened elsewhere. **An un-stamped
   baseline is a diagnostic**: its tree cannot be identified, so the number
   cannot be re-derived and may not be quoted as a baseline.

A single run, a cherry-picked run, a derived product sold as a measurement, a
number whose header does not name its tree, or "works on my machine" is not
evidence. If a workload cannot be run, say so and name the gap — an unmeasured
workload is a gap, never a zero.

## Producing a baseline

```
export PATH=$HOME/.cargo/bin:$PATH
cargo build --release -p horizon-bench

# one median+spread block: N independent child processes, serial
./target/release/horizon-bench --repeat 5                 # phase 0 (default run: every phase)
./target/release/horizon-bench --repeat 5 storage         # gameplay progression customitems
                                                          # automation ops voice redstone datapacks
./target/release/horizon-bench --repeat 5 server          # horizon-server lib only: region tick floor,
                                                          # status JSON+frame, handshake, keep-alive

# fold run output that was captured separately (e.g. CI logs) the same way;
# put the selector first so the header names the workload
./target/release/horizon-bench storage --aggregate run-1.txt run-2.txt run-3.txt run-4.txt run-5.txt
```

`--repeat N` writes the raw per-run stdout to
`target/bench-runs/<selector>/run-N.txt` and prints the folded block.
`--aggregate` re-folds saved runs without re-measuring. Neither option changes
what a workload measures: the recorder and the folder live in
`crates/horizon-bench/src/aggregate.rs` and only read the printed numbers.

The crash test is a separate command, not a `horizon-bench` selector:

```
cargo test --release -p horizon-persistence --test crash_safety
```

## Reading a `bench-*.txt`

```
# workload   : storage              <- selector, run count, machine, toolchain, load average
# commit     : 7f4f71d + uncommitted working tree (14 changed paths …)  <- measured tree
storage before :    0.828 ms / 100-push tick,     8.28 us/push (NBT round-trip snapshot)
       spread/5: 0.811–0.845, 100–100, 8.11–8.45   <- min–max, same token order
```

- The **`# commit` line** is the tree the runs were measured on; see protocol
  item 7. A file measured before the field existed carries a hand-written
  historical stamp (the 2026-12-15 re-baseline says `7f4f71d + I1 working tree`
  because I1 had not merged when it ran).
- The **metric line is the median of the runs**, in the shape the workload
  always printed, so it diffs against the old single-run line.
- The **`spread/N` line** is the min–max of that line's numeric tokens in order,
  with the printed decimal places. It is omitted when no token moved across the
  N runs (a `5–5` line would be noise).
- A **`*`** marks a token whose unit changed between runs (e.g. a Duration that
  printed `ms` in one run and `s` in another): that token is *not* comparable,
  and the first run's value is shown.
- `[present in 1/5 runs]` means the line appeared in only some runs — a gap, not
  a median.
- Anything below the `HISTORICAL DIAGNOSTIC` banner is the 2026-12-12 single-run
  number, kept verbatim for the audit and git history. It has no run count, no
  spread, no machine and no toolchain. Do not quote it.

## Baseline status (2026-12-12) — superseded

Snapshot of the state the audit examined: every `bench-*.txt` then held a
**single run** with no run count, spread, machine or `rustc` field, prefixed by a
dated `BASELINE STATUS` header. None was protocol-compliant, and no spread could
have been quoted for them because none was measured. That state is preserved as
the `HISTORICAL DIAGNOSTIC` block at the bottom of each file, including the
2667.50x / 1602.10x / 10.21x Feature A ratios (counter ratios, never medians).

Re-baselining that the audit asked for is done in the section below. The audit
table remains a dated snapshot of commit `4a64b13`; it is not updated here.

## Baseline status (2026-12-15)

Every committed baseline was re-measured on 2026-12-15 in a single quiet
session (start 19:31:59 UTC, last selector folded 19:37:51 UTC). The machine was
verified quiet before the first run — 3% host CPU busy and no other runnable
process — and concurrent builds were held for the window. Each file holds a
median-of-5 block and the old single-run block below it.

Reproducibility check: an earlier independent median-of-5 session (19:24–19:30
UTC, same binary and machine) folded through the same code produced a **0.0%
median delta and 4.4% p90 delta across 247 numeric tokens**; the largest
deltas were tail tokens (`block entities … max`, `spawner`), which is what a
spread is for. Two sessions that disagree on the median are two numbers; these
agree.

| File | Producing selector | Runs | Status |
| --- | --- | --- | --- |
| `bench-phase0.txt` | default run (every phase) | 5 | re-baselined 2026-12-15 |
| `bench-milestone1.txt` | `storage` | 5 | re-baselined 2026-12-15 |
| `bench-phase1.txt` | `gameplay` | 5 | re-baselined 2026-12-15 |
| `bench-phase2.txt` | `progression` | 5 | re-baselined 2026-12-15 |
| `bench-phase3.txt` | `customitems` | 5 | re-baselined 2026-12-15 |
| `bench-phase4.txt` | `automation` | 5 | re-baselined 2026-12-15 |
| `bench-phase5.txt` | `ops` | 5 | re-baselined 2026-12-15 |
| `bench-phase6.txt` | `voice` | 5 | re-baselined 2026-12-15 |
| `bench-feature-a.txt` | `redstone` | 5 | re-baselined 2026-12-15 |
| `bench-datapacks.txt` | `datapacks` | 5 | re-baselined 2026-12-15 |
| `bench-server.txt` | `server` | 5 | new 2026-12-15 (harness change uncommitted) |

The ten re-baselined files were measured on main@`7f4f71d` plus the uncommitted
I1 working tree; I1 merged later as `ccb4169`. Their `# commit` line says
exactly that rather than claiming a clean commit. None of those ten workloads
links `horizon-server`, so the merge does not move their numbers — the stamp
makes the state auditable instead of assumed.

`bench-server.txt` was measured in the same session and on the same machine, but
on `1a167e2` plus the uncommitted `horizon-bench` working tree that adds the
selector (the tree its own header stamps). It is that file's first baseline, not
a re-baseline of the ten above. `server` is opt-in — it is deliberately not part
of the default run, so the committed `phase0` block keeps the shape it was
measured in.

Machine and toolchain for all eleven files: AMD EPYC 7B12, 4 vCPU container quota
(`cpu.max 400000/100000`; `/proc/cpuinfo` lists 32), 8 GiB container memory,
Debian GNU/Linux 12 (bookworm), Linux 6.12.113+ x86_64, `rustc 1.100.1
(20ddd0171 2026-11-25)`, `cargo 1.100.1 (3acc79c0c 2026-11-05)`, `--release`.

Note on the `# loadavg` header field: `/proc/loadavg` is host-wide inside this
container, so it also counts other containers and this workload's own processes
blocked in `fsync`. On `phase0` (20 × 39.5 MiB saves plus 100 × 1 MiB atomic
writes) it reads ~2–3 on an otherwise idle box. The `server` run read 3.25
before and 3.23 after with no fsync work of its own and no concurrent build or
benchmark process we started (six defunct `horizon-bench` zombies from earlier
sessions were present, using no CPU). It is a contention hint, not a load claim;
the quiet-window check for the 19:31 re-baseline is the CPU-busy measurement
above, and for `server` the evidence is the per-metric spread below.

## Headline numbers (2026-12-15, n = 5)

Read from the committed files, one metric per workload. The full metric set with
its spread, and every metric's min–max, lives in the file itself.

| File | Workload metric | Median (n=5) | Spread (min–max) |
| --- | --- | --- | --- |
| `bench-milestone1.txt` | `storage speedup` | 3.43 x | 3.36–3.95 |
| `bench-phase0.txt` | `save (10k BE)` | 872.40 ms/write | 851.03–904.17 |
| `bench-phase1.txt` | `vein miner` | 6.27 us/vein | 6.12–6.65 |
| `bench-phase1.txt` | `vein baseline` | 66.83 us/vein | 66.44–68.69 |
| `bench-phase2.txt` | `teleports` (same region) | 3.28 M request+complete/s | 3.23–3.34 |
| `bench-phase3.txt` | `activation` | 2.03 M abilities/s | 1.97–2.05 |
| `bench-phase4.txt` | `network insert` | 0.032 ms/insert | 0.032–0.039 |
| `bench-phase5.txt` | `obfuscation` (cave) | 167.66 us/section | 164.92–175.05 |
| `bench-phase6.txt` | `voice routing` | 891.87 k frames/s | 822.59–931.94 |
| `bench-feature-a.txt` | `clock` step ratio | 2667.50 x | 2667.50–2667.50 |
| `bench-datapacks.txt` | `pack load` | 57.96 ms | 56.33–75.75 |
| `bench-server.txt` | `region tick` (8 regions, empty queues) | 0.152 us/tick | 0.129–0.153 |
| `bench-server.txt` | `status json` | 0.527 us/build | 0.514–0.533 |
| `bench-server.txt` | `status frame` (JSON + framing) | 0.578 us/frame | 0.556–0.643 |
| `bench-server.txt` | `handshake` decode | 0.032 us/decode | 0.031–0.033 |
| `bench-server.txt` | `keep alive` encode | 0.023 us/encode | 0.023–0.025 |

The Feature A ratio is identical in every run because it is a counter ratio
(`48015000 / 18000`), not a wall clock: its spread is a property of the counter,
which is why the wall-clock durations next to it carry their own spread.
`pack load`'s 56.33–75.75 ms spread is a cold-cache outlier in one run; it is
shown rather than hidden, and the median is the number to quote.

`region tick` is bimodal across its five runs (two at 0.129–0.130, three at
0.152–0.153 us/tick, `spread/5` above); the binary does not change between runs,
so that is the machine, and the spread is shown rather than a single value being
presented as stable. The other four `server` metrics moved by ≤5% across the
same five runs.

Each `server` figure is an elapsed/count average over a fixed loop, not a
single-operation sample: 200,000 set ticks against the 8-region set, 200,000
status JSON builds, 100,000 status frame builds (JSON included), 2,000,000
handshake decodes and 5,000,000 keep-alive encodes. The loop counts are in
`crates/horizon-bench/src/main.rs::bench_server`, so any figure can be
re-derived.

## What the numbers are not

- **`network link`** (`bench-phase4`) is a derived per-link cost: 1,000
  `link_chest` calls divided by 1,000. It is not an end-to-end insertion route.
  The measured route is `network insert`, and the test-backed claim is the
  assertion in `horizon-automation`'s `network_perf.rs`, not the derived product.
- **Feature A ratios** (`bench-feature-a`) are step-counter ratios
  (`reference_steps / fast_steps`), deterministic across runs. The wall-clock
  durations next to them carry a spread; the ratio does not, because it is not a
  wall-clock measurement.
- **`voice routing`** is per-datagram routing for 20 speakers fanning out to 19
  peers. Opus encode/decode and the network are outside that timer; the `opus`
  line measures the codec in isolation on loopback PCM.
- **`opus`** needs `libopus.so.0`; where it is missing the harness prints
  `libopus unavailable on this host`. It was present here, so the numbers exist
  — on a host without it they would not, and no number may be invented to fill
  the line.
- **`server` numbers are in-process library calls**, not a running server: no
  socket, no tokio runtime, no region actor task, no compression. They are the
  floor for the code a tick or a connection handler runs — nothing more.
- **`region tick` is not a tick budget and not tick latency under load.** It is
  `run_tick` over an 8-region set with **empty queues**: no world state, no
  entities, no I/O, no scheduler alignment, no load. Do not compare it to a
  50 ms tick budget. A zero-region set has nothing to tick, so that case prints
  as a named gap line in the file, never as 0.
- **`status json` / `status frame` are the server-side write path only.** They
  build the response and encode it with its id, string prefix and length
  prefix; the timer contains no socket, no client, no parse and no keep-alive
  cadence. They are **not** status-ping RTT. The end-to-end shape (one fresh
  connection: connect → handshake(763, next_state 1) → status request/response →
  ping/pong `long` echo → close, reported as `full` and `exchange`) was defined
  by the UI developer for a future workload but is not implemented here; until
  it is, no RTT number exists. A per-packet figure divided out of it would be
  derived, not evidence.
- **`handshake` / `keep alive`** are single-packet codec costs. The keep-alive
  payload is 9 bytes, below any compression threshold, so no compression cost is
  in the timer. Play-state ids come from the `horizon-ui` table, pinned against
  archived wiki.vg 1.20.1 / protocol 763, `minecraft-data` 1.20/763 and the
  1.19.4/762 range, so the encoder benchmark cannot silently measure the wrong
  packet.
- **Region-actor UI broadcast is unmeasured** and stays that way until the
  integrator ships the region tick loop and a queue-work injection point: no
  region-actor path touches `horizon-ui` today, so a broadcast number now would
  describe an empty tick.
- Every number here is library-level. **End-to-end server tick latency, loaded
  region-actor scheduling and status-ping RTT remain unmeasured** — named gaps,
  not zeros.

## References

- [`agents/optimizer.md`](../agents/optimizer.md) — protocol, baseline protocol, co-sign format.
- [`docs/audit-2026-12-12.md`](audit-2026-12-12.md) — Class B finding and correction queue.
