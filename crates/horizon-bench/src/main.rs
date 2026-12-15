//! Phase 0 benchmark harness. Run with `cargo run --release -p horizon-bench`.
//!
//! These numbers are pasted into the PR description. They are intentionally
//! simple wall-clock measurements; the acceptance tests use deterministic
//! counters instead.
//!
//! A single printed run is an anecdote. `--repeat N` runs the selected workload
//! in `N` independent child processes and prints the median plus a per-token
//! min–max `spread` line (see [`aggregate`]); `--aggregate <file…>` folds saved
//! run output the same way. Neither option changes what a workload measures.

mod aggregate;

use horizon_automation::{
    AutoMine, AutoMineDefinition, ChestRole, NetworkItem, RoutingMode, Spawner, StorageNetwork,
    TestMineWorld,
};
use horizon_blockentity::{BlockEntity, BlockEntityKind, ItemStack};
use horizon_core::config::ItemActivator;
use horizon_core::{BlockPos, Direction, RegionId};
use horizon_customitems::{sha1_hex, AbilitySink, CustomItemEngine, ResourcePackBuilder};
use horizon_datapack::{
    Advancement, AdvancementManager, CommandSink, Datapack, FunctionRuntime, LootRng, LootTable,
    ResourceLocation, RollContext,
};
use horizon_economy::Ledger;
use horizon_gameplay::{
    fell_tree, mount_speed_percent, plan_leaf_decay, roll_player_head, vein_mine, DroppedStack,
    GameplayWorld, ItemStacker, PlayerProfile, PlayerSession, TestWorld,
};
use horizon_nbt::NbtTag;
use horizon_ops::{
    encode_section, ChatFormatter, ChatIdentity, ChunkGenerator, ChunkPos, ChunkWorld,
    CombatTagService, Pregenerator,
};
use horizon_permissions::{Group, PermissionNode, PermissionStore, User};
use horizon_persistence::{atomic_write, RegionStore, Snapshot};
use horizon_progression::{
    HomeService, JobKind, JobService, Location, ProgressionData, ProgressionStore, TeleportReason,
    TeleportService, TestTeleportWorld, TpaService, WarpService,
};
use horizon_redstone::{Block, FastEngine, RedstoneEngine, ReferenceEngine};
use horizon_region::{Scheduler, TaskPriority};
use horizon_server::net::frame;
use horizon_server::net::handshake::{Handshake, NextState};
use horizon_server::net::play::encode_keep_alive;
use horizon_server::net::state::ClientboundId;
use horizon_server::net::status::{encode_status_response, StatusInfo};
use horizon_server::region::RegionSet;
use horizon_server::ServerConfig;
use horizon_storage::{piston_move, MemoryWorld, PistonMoveRequest, PistonRules, PistonWorld};
use horizon_voice::{OpusCodec, Packet, VoiceServer};
use std::hint::black_box;
use std::sync::{Arc, Mutex};
use std::time::Instant;

fn sample_chest(index: i32) -> BlockEntity {
    let mut chest = BlockEntity::new(BlockEntityKind::Chest, BlockPos::new(index, 64, 0));
    for slot in 0..27u8 {
        chest
            .set_item(
                ItemStack::new(slot, "minecraft:diamond_sword", 1)
                    .with_custom_name(r#"{"text":"Excalibur"}"#)
                    .with_damage(10 + slot as i32)
                    .with_custom_data(NbtTag::compound([
                        ("points", NbtTag::Int(slot as i32)),
                        ("owner", NbtTag::String("steve".into())),
                    ])),
            )
            .unwrap();
    }
    chest
}

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let mut selector: Option<String> = None;
    let mut repeat: Option<usize> = None;
    let mut aggregate_files: Vec<String> = Vec::new();
    let mut index = 0;
    while index < arguments.len() {
        match arguments[index].as_str() {
            "--repeat" => {
                let value = arguments.get(index + 1).map(String::as_str).unwrap_or("");
                match value.parse::<usize>() {
                    Ok(runs) if runs > 0 => repeat = Some(runs),
                    _ => {
                        eprintln!("--repeat needs a run count, e.g. `--repeat 5`");
                        std::process::exit(2);
                    }
                }
                index += 2;
                continue;
            }
            "--aggregate" => {
                aggregate_files.extend(arguments[index + 1..].iter().cloned());
                break;
            }
            argument if SELECTORS.contains(&argument) => selector = Some(argument.to_string()),
            _ => {}
        }
        index += 1;
    }

    if !aggregate_files.is_empty() {
        let runs: Vec<String> = aggregate_files
            .iter()
            .map(|path| match std::fs::read_to_string(path) {
                Ok(text) => text,
                Err(error) => {
                    eprintln!("cannot read {path}: {error}");
                    std::process::exit(1);
                }
            })
            .collect();
        print_header(selector.as_deref(), runs.len(), &aggregate_files);
        print!("{}", aggregate::aggregate(&runs));
        return;
    }
    if let Some(runs) = repeat {
        repeat_runs(selector.as_deref(), runs);
        return;
    }
    run_workloads(selector.as_deref());
}

/// Every selector the harness accepts. No selector means the full default run.
///
/// `server` is opt-in (not in the default run) so the committed `phase0`
/// baseline keeps the shape it was measured in; it measures the `horizon-server`
/// lib API in-process, never a socket.
const SELECTORS: [&str; 10] = [
    "storage",
    "gameplay",
    "progression",
    "customitems",
    "automation",
    "ops",
    "voice",
    "redstone",
    "datapacks",
    "server",
];

/// Run one pass of a selector exactly as before; the numbers are unchanged.
fn run_workloads(selector: Option<&str>) {
    match selector {
        Some("storage") => {
            println!("Horizon milestone 1 benchmarks\n");
            bench_pushable_storage();
        }
        Some("gameplay") => {
            println!("Horizon phase 1 benchmarks\n");
            bench_gameplay();
        }
        Some("progression") => {
            println!("Horizon phase 2 benchmarks\n");
            bench_progression();
        }
        Some("customitems") => {
            println!("Horizon phase 3 benchmarks\n");
            bench_customitems();
        }
        Some("automation") => {
            println!("Horizon phase 4 benchmarks\n");
            bench_automation();
        }
        Some("ops") => {
            println!("Horizon phase 5 benchmarks\n");
            bench_ops();
        }
        Some("voice") => {
            println!("Horizon phase 6 benchmarks\n");
            bench_voice();
        }
        Some("redstone") => {
            println!("Horizon feature A benchmarks\n");
            bench_redstone();
        }
        Some("datapacks") => {
            println!("Horizon datapack benchmarks\n");
            bench_datapacks();
        }
        Some("server") => {
            println!("Horizon server benchmarks\n");
            bench_server();
        }
        _ => {
            println!("Horizon phase 0 benchmarks\n");
            bench_nbt();
            bench_block_entities();
            bench_permissions();
            bench_economy();
            bench_scheduler();
            bench_persistence();
            bench_text();
            bench_pushable_storage();
            bench_gameplay();
            bench_progression();
            bench_customitems();
            bench_automation();
            bench_ops();
            bench_voice();
            bench_redstone();
            bench_datapacks();
        }
    }
}

/// Protocol run: `runs` independent child processes, serially, then fold.
fn repeat_runs(selector: Option<&str>, runs: usize) {
    let executable = std::env::current_exe().expect("current executable path");
    let label = selector.unwrap_or("phase0");
    let directory = std::path::Path::new("target")
        .join("bench-runs")
        .join(label);
    let mut captured = Vec::with_capacity(runs);
    let load_before = load_average();
    for run in 0..runs {
        let mut command = std::process::Command::new(&executable);
        if let Some(selector) = selector {
            command.arg(selector);
        }
        command.stderr(std::process::Stdio::inherit());
        let output = command.output().expect("spawn benchmark child");
        if !output.status.success() {
            eprintln!("run {}/{} failed: {}", run + 1, runs, output.status);
            std::process::exit(1);
        }
        let text = String::from_utf8_lossy(&output.stdout).to_string();
        if std::fs::create_dir_all(&directory).is_ok() {
            let path = directory.join(format!("run-{}.txt", run + 1));
            if let Err(error) = std::fs::write(&path, &text) {
                eprintln!("could not save {}: {error}", path.display());
            }
        }
        eprintln!("run {}/{} complete", run + 1, runs);
        captured.push(text);
    }
    print_header(selector, runs, &[]);
    println!(
        "# loadavg    : {load_before} before the first run, {} after the last (1-min, /proc/loadavg)",
        load_average()
    );
    println!();
    print!("{}", aggregate::aggregate(&captured));
}

/// One-minute load average, or `unknown` where `/proc/loadavg` is absent.
fn load_average() -> String {
    std::fs::read_to_string("/proc/loadavg")
        .ok()
        .and_then(|text| {
            text.split_whitespace()
                .next()
                .map(|value| value.to_string())
        })
        .unwrap_or_else(|| "unknown".to_string())
}

/// One header block, so a number is never quoted without its machine.
fn print_header(selector: Option<&str>, runs: usize, sources: &[String]) {
    let workload = selector.unwrap_or("phase0 (default run: every phase)");
    println!("# Horizon benchmark baseline — protocol: agents/optimizer.md + docs/benchmarks.md");
    println!("# workload   : {workload}");
    if sources.is_empty() {
        println!("# runs       : {runs} independent processes, serial, one session, one binary");
    } else {
        println!("# runs       : {runs} saved run files, folded by `--aggregate`");
        let names: Vec<&str> = sources
            .iter()
            .map(|path| {
                std::path::Path::new(path)
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or(path)
            })
            .collect();
        println!("# sources    : {}", names.join(" "));
    }
    println!("# generated  : {}", utc_timestamp());
    println!("# commit     : {}", commit_stamp(sources));
    println!("# cpu        : {}", cpu_model());
    println!("# vcpus      : {}", cpu_quota());
    println!("# ram        : {}", memory_limits());
    println!(
        "# os         : {}, Linux {} {}",
        os_name(),
        kernel_release(),
        std::env::consts::ARCH
    );
    println!(
        "# toolchain  : {} | {} | release profile",
        tool_version("rustc"),
        tool_version("cargo")
    );
    println!("# shape      : metric line = median of the runs, in the shape the workload prints;");
    println!("#              `spread/N` line = min–max of that line's numeric tokens, in order,");
    println!("#              omitted when no token moved across the N runs.");
    println!("#              `*` marks a token whose unit changed between runs (not comparable).");
    println!();
}

/// The measured tree, so a number is never quoted without the commit it came
/// from (review note `docs/reviews/2026-12-15-bench-rebaseline.md`).
///
/// `--aggregate` folds files that were measured elsewhere, so it cannot know the
/// tree: it says so instead of stamping the current HEAD onto old numbers.
fn commit_stamp(sources: &[String]) -> String {
    if !sources.is_empty() {
        return "not recorded (--aggregate folds saved files; stamp the runs that produced them)"
            .to_string();
    }
    let head = match std::process::Command::new("git")
        .args(["rev-parse", "--short=7", "HEAD"])
        .output()
    {
        Ok(output) if output.status.success() => {
            String::from_utf8_lossy(&output.stdout).trim().to_string()
        }
        _ => return "unknown (git unavailable; the tree cannot be identified)".to_string(),
    };
    let dirty = std::process::Command::new("git")
        .args(["status", "--porcelain"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).lines().count());
    describe_tree(&head, dirty)
}

/// Renders the tree state: clean, dirty (with the path count) or unknown.
fn describe_tree(head: &str, dirty: Option<usize>) -> String {
    match dirty {
        Some(0) => format!("{head} (clean working tree)"),
        Some(count) => format!(
            "{head} + uncommitted working tree ({count} changed paths when the header was written)"
        ),
        None => format!("{head} (working-tree state unknown: git status failed)"),
    }
}

fn first_line_matching(path: &str, predicate: impl Fn(&str) -> bool) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    text.lines()
        .find(|line| predicate(line))
        .map(str::to_string)
}

fn cpu_model() -> String {
    first_line_matching("/proc/cpuinfo", |line| line.starts_with("model name"))
        .and_then(|line| {
            line.split_once(':')
                .map(|(_, value)| value.trim().to_string())
        })
        .unwrap_or_else(|| "unknown".to_string())
}

fn processor_count() -> usize {
    std::fs::read_to_string("/proc/cpuinfo")
        .map(|text| {
            text.lines()
                .filter(|line| line.starts_with("processor"))
                .count()
        })
        .unwrap_or(0)
}

fn cpu_quota() -> String {
    let visible = processor_count();
    match std::fs::read_to_string("/sys/fs/cgroup/cpu.max") {
        Ok(text) => {
            let mut fields = text.split_whitespace();
            let quota = fields.next().unwrap_or("max").to_string();
            let period = fields.next().unwrap_or("100000").to_string();
            match (quota.parse::<f64>(), period.parse::<f64>()) {
                (Ok(quota), Ok(period)) if period > 0.0 => format!(
                    "{:.1} (container cpu.max {quota}/{period}; /proc/cpuinfo lists {visible})",
                    quota / period
                ),
                _ => format!("{quota}/{period} (container cpu.max; /proc/cpuinfo lists {visible})"),
            }
        }
        Err(_) => format!("{visible} (/proc/cpuinfo)"),
    }
}

fn gib(bytes: f64) -> String {
    format!("{:.1} GiB", bytes / (1024.0 * 1024.0 * 1024.0))
}

fn memory_limits() -> String {
    let limit = std::fs::read_to_string("/sys/fs/cgroup/memory.max")
        .ok()
        .and_then(|text| text.trim().parse::<f64>().ok())
        .map(|bytes| format!("{} (container memory.max)", gib(bytes)));
    let total = first_line_matching("/proc/meminfo", |line| line.starts_with("MemTotal"))
        .and_then(|line| {
            line.split_whitespace()
                .nth(1)
                .and_then(|value| value.parse::<f64>().ok())
        })
        .map(|kilobytes| format!("{} total (/proc/meminfo)", gib(kilobytes * 1024.0)));
    match (limit, total) {
        (Some(limit), Some(total)) => format!("{limit}; {total}"),
        (Some(limit), None) => limit,
        (None, Some(total)) => total,
        (None, None) => "unknown".to_string(),
    }
}

fn os_name() -> String {
    first_line_matching("/etc/os-release", |line| line.starts_with("PRETTY_NAME="))
        .map(|line| {
            line.trim_start_matches("PRETTY_NAME=")
                .trim_matches('"')
                .to_string()
        })
        .unwrap_or_else(|| "unknown OS".to_string())
}

fn kernel_release() -> String {
    std::fs::read_to_string("/proc/sys/kernel/osrelease")
        .map(|text| text.trim().to_string())
        .unwrap_or_else(|_| "unknown".to_string())
}

fn tool_version(command: &str) -> String {
    std::process::Command::new(command)
        .arg("--version")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
        .unwrap_or_else(|| format!("{command} --version unavailable"))
}

fn utc_timestamp() -> String {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0);
    let (year, month, day) = civil_from_days((seconds / 86_400) as i64);
    let remainder = seconds % 86_400;
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        remainder / 3_600,
        (remainder % 3_600) / 60,
        remainder % 60
    )
}

/// Howard Hinnant's days-to-civil date conversion (public-domain algorithm).
fn civil_from_days(days_since_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    };
    (
        if month <= 2 { year + 1 } else { year },
        month as u32,
        day as u32,
    )
}

fn bench_nbt() {
    let entity = sample_chest(0);
    let named = entity.to_nbt();
    let encoded = horizon_nbt::to_bytes(&named);

    let iterations = 20_000;
    let start = Instant::now();
    for _ in 0..iterations {
        let bytes = horizon_nbt::to_bytes(&named);
        black_box(bytes.len());
    }
    let encode = start.elapsed();

    let start = Instant::now();
    for _ in 0..iterations {
        let decoded = horizon_nbt::from_bytes(&encoded).unwrap();
        black_box(decoded);
    }
    let decode = start.elapsed();
    println!(
        "nbt            : encode {:>8.2} us/op  decode {:>8.2} us/op  ({} bytes/storage)",
        encode.as_secs_f64() * 1e6 / iterations as f64,
        decode.as_secs_f64() * 1e6 / iterations as f64,
        encoded.len()
    );
}

fn bench_block_entities() {
    const COUNT: usize = 10_000;
    let template = sample_chest(0);
    let blob = template.to_bytes();
    let mut durations = Vec::with_capacity(COUNT);
    let start = Instant::now();
    let mut items = 0usize;
    for _ in 0..COUNT {
        let t = Instant::now();
        let entity = BlockEntity::from_bytes(&blob).unwrap();
        durations.push(t.elapsed());
        items += entity.items.len();
    }
    let total = start.elapsed();
    durations.sort();
    println!(
        "block entities : 10k load {:>8.2} ms total, median {:>8.1} us, p99 {:>8.1} us, max {:>8.1} us ({} items)",
        total.as_secs_f64() * 1e3,
        durations[COUNT / 2].as_secs_f64() * 1e6,
        durations[COUNT * 99 / 100].as_secs_f64() * 1e6,
        durations[COUNT - 1].as_secs_f64() * 1e6,
        items
    );

    let entities: Vec<BlockEntity> = (0..COUNT as i32).map(sample_chest).collect();
    let snapshot = Snapshot::new(RegionId(0), entities);
    let start = Instant::now();
    let bytes = horizon_persistence::encode_snapshot(&snapshot);
    let encode = start.elapsed();
    let start = Instant::now();
    let decoded = horizon_persistence::decode_snapshot(&bytes).unwrap();
    let decode = start.elapsed();
    println!(
        "region snapshot: encode {:>8.2} ms  decode {:>8.2} ms  size {:>8.1} MiB",
        encode.as_secs_f64() * 1e3,
        decode.as_secs_f64() * 1e3,
        bytes.len() as f64 / (1024.0 * 1024.0)
    );
    black_box(decoded.entities.len());
}

fn bench_permissions() {
    let mut store = PermissionStore::new("default", 32);
    store.add_group(Group::new("default", 0).with_nodes([
        PermissionNode::allow("horizon.home"),
        PermissionNode::allow("prefix.1.[D]"),
    ]));
    store.add_group(
        Group::new("helper", 10)
            .with_parent("default")
            .with_nodes([PermissionNode::allow("horizon.veinminer")]),
    );
    store.add_group(
        Group::new("admin", 100)
            .with_parent("helper")
            .with_nodes([PermissionNode::allow("*")]),
    );
    store.add_user(User::new("alice").in_group("admin"));
    store.add_user(User::new("bob").in_group("helper"));

    let queries = [
        "horizon.home",
        "horizon.veinminer",
        "horizon.ban.permanent",
        "horizon.eco.set",
    ];
    let iterations = 200_000;
    let start = Instant::now();
    let mut allowed = 0usize;
    for i in 0..iterations {
        if store.resolve("alice", queries[i % queries.len()], 0) {
            allowed += 1;
        }
    }
    let elapsed = start.elapsed();
    println!(
        "permissions    : {:>8.2} M ops/s ({} allowed of {})",
        iterations as f64 / elapsed.as_secs_f64() / 1e6,
        allowed,
        iterations
    );
}

fn bench_economy() {
    let ledger = Ledger::in_memory();
    ledger.deposit("seed", "alice", 1_000_000_000).unwrap();
    let iterations = 100_000u64;
    let start = Instant::now();
    for i in 0..iterations {
        if i % 2 == 0 {
            ledger
                .transfer(format!("tx{i}"), "alice", "bob", 1)
                .unwrap();
        } else {
            ledger
                .transfer(format!("tx{i}"), "bob", "alice", 1)
                .unwrap();
        }
    }
    let elapsed = start.elapsed();
    println!(
        "economy (mem)  : {:>8.2} M tx/s  (final supply {})",
        iterations as f64 / elapsed.as_secs_f64() / 1e6,
        ledger.total_supply()
    );

    let dir = tempfile::tempdir().unwrap();
    let ledger = Ledger::open(dir.path().join("economy.journal"), true).unwrap();
    ledger.deposit("seed", "alice", 10_000_000).unwrap();
    let start = Instant::now();
    let journaled = 2_000u64;
    for i in 0..journaled {
        ledger.transfer(format!("j{i}"), "alice", "bob", 1).unwrap();
    }
    let elapsed = start.elapsed();
    println!(
        "economy (wal)  : {:>8.2} k tx/s fsync each",
        journaled as f64 / elapsed.as_secs_f64() / 1e3
    );
}

fn bench_scheduler() {
    let ids: Vec<RegionId> = (0..8).map(RegionId).collect();
    let scheduler = Scheduler::new(ids.clone(), 1_000_000);
    let counter = Arc::new(Mutex::new(0u64));
    let tasks = 10_000usize;
    for region in &ids {
        for i in 0..tasks {
            let counter = Arc::clone(&counter);
            scheduler
                .post(*region, (i % 4) as u64, TaskPriority::Normal, move |_| {
                    *counter.lock().unwrap() += 1;
                })
                .unwrap();
        }
    }
    let start = Instant::now();
    for _ in 0..4 {
        for region in &ids {
            scheduler.run_tick(*region);
        }
    }
    let elapsed = start.elapsed();
    let executed = *counter.lock().unwrap();
    println!(
        "scheduler      : {:>8.2} M tasks/s  ({} tasks over 8 regions, {} executed)",
        executed as f64 / elapsed.as_secs_f64() / 1e6,
        tasks * 8,
        executed
    );
}

fn bench_persistence() {
    let dir = tempfile::tempdir().unwrap();
    let store = RegionStore::new(dir.path());
    let entities: Vec<BlockEntity> = (0..10_000).map(sample_chest).collect();
    let snapshot = Snapshot::new(RegionId(0), entities);
    let writes = 20;
    let start = Instant::now();
    for _ in 0..writes {
        store.save(&snapshot).unwrap();
    }
    let elapsed = start.elapsed();
    let bytes = horizon_persistence::encode_snapshot(&snapshot).len();
    println!(
        "save (10k BE)  : {:>8.2} ms/write, {:>8.1} MiB/s, {:>8.1} MiB/file",
        elapsed.as_secs_f64() * 1e3 / writes as f64,
        (bytes * writes as usize) as f64 / elapsed.as_secs_f64() / (1024.0 * 1024.0),
        bytes as f64 / (1024.0 * 1024.0)
    );

    let payload = vec![0xABu8; 1024 * 1024];
    let path = dir.path().join("atomic.bin");
    let writes = 100;
    let start = Instant::now();
    for _ in 0..writes {
        atomic_write(&path, &payload).unwrap();
    }
    let elapsed = start.elapsed();
    println!(
        "atomic write   : {:>8.2} ms/MiB, {:>8.1} MiB/s (temp+fsync+rename)",
        elapsed.as_secs_f64() * 1e3 / writes as f64,
        (payload.len() * writes) as f64 / elapsed.as_secs_f64() / (1024.0 * 1024.0)
    );
}

fn bench_text() {
    let message = "<gradient:#ff5555:#5555ff><bold>Hello</bold> <click:run_command:'/spawn'>world</click></gradient> <hover:show_text:'tip'>!</hover>";
    let iterations = 100_000;
    let start = Instant::now();
    let mut chars = 0usize;
    for _ in 0..iterations {
        let component = horizon_text::parse(message).unwrap();
        chars += component.to_plain().len();
    }
    let elapsed = start.elapsed();
    println!(
        "minimessage    : {:>8.2} k parse/s  ({} plain chars)",
        iterations as f64 / elapsed.as_secs_f64() / 1e3,
        chars / iterations
    );
}

fn storage_world() -> (MemoryWorld, Vec<BlockPos>) {
    let mut world = MemoryWorld::default();
    world.load_region(RegionId(0));
    let mut sources = Vec::with_capacity(100);
    for index in 0..100 {
        let pos = BlockPos::new(1 + index * 4, 64, 0);
        let mut chest = BlockEntity::new(BlockEntityKind::Chest, pos);
        for slot in 0..3u8 {
            chest
                .set_item(
                    ItemStack::new(slot, "minecraft:diamond", 5).with_custom_data(
                        NbtTag::compound([
                            ("chest", NbtTag::Int(index)),
                            ("slot", NbtTag::Byte(slot as i8)),
                        ]),
                    ),
                )
                .unwrap();
        }
        world.insert_container(pos, chest);
        sources.push(pos);
    }
    (world, sources)
}

/// "Before": plugin-style move that serialises the block entity through NBT
/// for every push before restoring it at the destination.
fn baseline_push(world: &mut MemoryWorld, source: BlockPos) {
    let destination = source.offset(Direction::East);
    let kind = world.block(source);
    let entity = world.block_entity(source).expect("chest").clone();
    let bytes = entity.to_bytes();
    let mut restored = BlockEntity::from_bytes(&bytes).expect("nbt round-trip");
    world.clear_block(source);
    world.place_block(destination, kind);
    restored.pos = destination;
    world.restore_block_entity(destination, restored);
    for direction in Direction::EXPANSION_ORDER {
        world.notify_neighbour(source, direction);
    }
    for direction in Direction::EXPANSION_ORDER {
        world.notify_neighbour(destination, direction);
    }
    world.mark_region_dirty(RegionId(0));
}

fn bench_pushable_storage() {
    let iterations = 200u32;
    let mut rules = PistonRules::from_shipped().expect("shipped storage rules");
    rules.pushable_storage = true;

    // Correctness: both paths produce the same destination entities.
    {
        let (mut baseline_world, sources) = storage_world();
        for source in &sources {
            baseline_push(&mut baseline_world, *source);
        }
        let (mut native_world, sources_native) = storage_world();
        for source in &sources_native {
            let outcome = piston_move(
                &mut native_world,
                &PistonMoveRequest::push(source.offset_by(-1, 0, 0), Direction::East),
                &rules,
            );
            assert!(outcome.receipt().is_some());
        }
        assert_eq!(baseline_world.entities(), native_world.entities());
        assert_eq!(native_world.entity_count(), 100);
    }

    let mut baseline = std::time::Duration::ZERO;
    for _ in 0..iterations {
        let (mut world, sources) = storage_world();
        let start = Instant::now();
        for source in &sources {
            baseline_push(&mut world, *source);
        }
        baseline += start.elapsed();
        black_box(world.entity_count());
    }

    let mut native = std::time::Duration::ZERO;
    for _ in 0..iterations {
        let (mut world, sources) = storage_world();
        let start = Instant::now();
        for source in &sources {
            let outcome = piston_move(
                &mut world,
                &PistonMoveRequest::push(source.offset_by(-1, 0, 0), Direction::East),
                &rules,
            );
            debug_assert!(outcome.receipt().is_some());
        }
        native += start.elapsed();
        black_box(world.entity_count());
    }

    let baseline_tick = baseline.as_secs_f64() * 1e3 / f64::from(iterations);
    let native_tick = native.as_secs_f64() * 1e3 / f64::from(iterations);
    let baseline_push = baseline.as_secs_f64() * 1e6 / (f64::from(iterations) * 100.0);
    let native_push = native.as_secs_f64() * 1e6 / (f64::from(iterations) * 100.0);
    println!(
        "storage before : {:>8.3} ms / 100-push tick, {:>8.2} us/push (NBT round-trip snapshot)",
        baseline_tick, baseline_push
    );
    println!(
        "storage after  : {:>8.3} ms / 100-push tick, {:>8.2} us/push (Arc snapshot pipeline)",
        native_tick, native_push
    );
    println!(
        "storage speedup: {:>8.2}x ({:.1}% less time)",
        baseline_tick / native_tick,
        (1.0 - native_tick / baseline_tick) * 100.0
    );
}

fn phase1() -> horizon_core::config::Phase1 {
    horizon_core::WorldRules::shipped()
        .expect("shipped config")
        .phase1
}

fn bench_player(region: RegionId, permission: &str) -> PlayerSession {
    PlayerSession::new("bench", region)
        .with_permission(permission)
        .with_tool("minecraft:diamond_pickaxe", 1_000_000)
}

fn bench_leaf() {
    let mut world = TestWorld::new(8);
    world.load_region(RegionId(0));
    let broken = BlockPos::new(0, 64, 0);
    world.set(broken, "minecraft:oak_log");
    for dx in -4..=4 {
        for dy in -4..=4 {
            for dz in -4..=4 {
                if dx == 0 && dy == 0 && dz == 0 {
                    continue;
                }
                world.set(broken.offset_by(dx, dy, dz), "minecraft:oak_leaves");
            }
        }
    }
    world.remove(broken);
    let mut cfg = phase1().leaf_decay;
    cfg.enabled = true;

    let iterations = 2_000;
    let start = Instant::now();
    for _ in 0..iterations {
        let plan = plan_leaf_decay(&world, broken, &cfg);
        black_box(plan.leaves.len());
    }
    let elapsed = start.elapsed();
    println!(
        "leaf decay     : {:>8.2} us/plan (9^3 canopy, delay {} tick)",
        elapsed.as_secs_f64() * 1e6 / f64::from(iterations),
        cfg.decay_delay_ticks
    );
}

fn coal_world() -> TestWorld {
    let mut world = TestWorld::new(8);
    world.load_region(RegionId(0));
    let origin = BlockPos::new(0, 64, 0);
    for dx in 0..4 {
        for dy in 0..4 {
            for dz in 0..4 {
                world.set(origin.offset_by(dx, dy, dz), "minecraft:deepslate_coal_ore");
            }
        }
    }
    world
}

fn naive_vein_scan(
    world: &mut TestWorld,
    center: BlockPos,
    cfg: &horizon_core::config::VeinMinerSettings,
) -> usize {
    let group = &cfg.groups["coal"];
    let region = world.region_of(center);
    let mut mined = 0usize;
    for dx in -32..32 {
        for dy in -32..32 {
            for dz in -32..32 {
                let pos = center.offset_by(dx, dy, dz);
                if world.region_of(pos) != region {
                    continue;
                }
                if let Some(id) = world.block_at(pos) {
                    if group.blocks.iter().any(|block| block == id) {
                        world.set_block(pos, None);
                        mined += 1;
                        if mined >= cfg.max_blocks {
                            return mined;
                        }
                    }
                }
            }
        }
    }
    mined
}

fn bench_vein() {
    let cfg = {
        let mut cfg = phase1().vein_miner;
        cfg.enabled = true;
        cfg
    };
    let iterations = 2_000;
    let mut elapsed = std::time::Duration::ZERO;
    for _ in 0..iterations {
        let mut world = coal_world();
        let mut player = bench_player(RegionId(0), "horizon.veinminer");
        let start = Instant::now();
        let result = vein_mine(&mut world, BlockPos::new(0, 64, 0), &mut player, &cfg).unwrap();
        elapsed += start.elapsed();
        debug_assert_eq!(result.blocks.len(), 32);
    }
    println!(
        "vein miner     : {:>8.2} us/vein (BFS, 32 of 64 blocks)",
        elapsed.as_secs_f64() * 1e6 / f64::from(iterations)
    );

    let baseline_iterations = 100;
    let mut baseline = std::time::Duration::ZERO;
    for _ in 0..baseline_iterations {
        let mut world = coal_world();
        let start = Instant::now();
        let mined = naive_vein_scan(&mut world, BlockPos::new(0, 64, 0), &cfg);
        baseline += start.elapsed();
        debug_assert_eq!(mined, 32);
    }
    println!(
        "vein baseline  : {:>8.2} us/vein (naive 64^3 region scan)",
        baseline.as_secs_f64() * 1e6 / f64::from(baseline_iterations)
    );
}

fn tree_world() -> TestWorld {
    let mut world = TestWorld::new(8);
    world.load_region(RegionId(0));
    let base = BlockPos::new(0, 64, 0);
    for dy in 0..10 {
        world.set(base.offset_by(0, dy, 0), "minecraft:oak_log");
    }
    for branch in 0..6 {
        world.set(
            base.offset_by(1 + (branch % 2), 3 + branch, 0),
            "minecraft:oak_log",
        );
    }
    world
}

fn bench_tree() {
    let mut cfg = phase1().tree_felling;
    cfg.enabled = true;
    let iterations = 2_000;
    let mut elapsed = std::time::Duration::ZERO;
    for _ in 0..iterations {
        let mut world = tree_world();
        let mut player = bench_player(RegionId(0), "horizon.treefelling");
        let start = Instant::now();
        let result = fell_tree(&mut world, BlockPos::new(0, 64, 0), &mut player, &cfg).unwrap();
        elapsed += start.elapsed();
        debug_assert!(!result.logs.is_empty());
    }
    println!(
        "tree felling   : {:>8.2} us/tree (16 logs, replant)",
        elapsed.as_secs_f64() * 1e6 / f64::from(iterations)
    );
}

fn bench_heads() {
    let mut cfg = phase1().player_heads;
    cfg.enabled = true;
    let victim = PlayerProfile {
        uuid: "00112233-4455-6677-8899-aabbccddeeff".to_string(),
        name: "Victim".to_string(),
        skin: Some(horizon_gameplay::SkinTexture {
            value: "dGV4dHVyZQ==".to_string(),
            signature: Some("c2lnbmF0dXJl".to_string()),
        }),
    };
    let killer = PlayerProfile {
        uuid: "ffeeddcc-bbaa-9988-7766-554433221100".to_string(),
        name: "Killer".to_string(),
        skin: None,
    };
    let iterations = 1_000_000u32;
    let start = Instant::now();
    let mut drops = 0usize;
    for roll in 0..iterations {
        if roll_player_head(&cfg, &victim, Some(&killer), 0, (roll % 100) as u8).is_some() {
            drops += 1;
        }
    }
    let elapsed = start.elapsed();
    println!(
        "player heads   : {:>8.2} M rolls/s ({} heads)",
        f64::from(iterations) / elapsed.as_secs_f64() / 1e6,
        drops
    );
}

fn bench_roads() {
    let mut world = TestWorld::new(8);
    world.load_region(RegionId(0));
    let mount = BlockPos::new(0, 64, 0);
    world.set(BlockPos::new(0, 63, 0), "minecraft:gold_block");
    let mut cfg = phase1().road_speed;
    cfg.enabled = true;
    let iterations = 1_000_000u32;
    let start = Instant::now();
    let mut total = 0u64;
    for _ in 0..iterations {
        total += u64::from(mount_speed_percent(&world, mount, true, &cfg));
    }
    let elapsed = start.elapsed();
    println!(
        "road speed     : {:>8.2} M lookups/s (checksum {})",
        f64::from(iterations) / elapsed.as_secs_f64() / 1e6,
        total
    );
}

fn bench_stacking() {
    let mut cfg = phase1().item_stacking;
    cfg.enabled = true;
    let mut stacker = ItemStacker::new();
    let iterations = 100_000u32;
    let start = Instant::now();
    for index in 0..iterations {
        let pos = BlockPos::new(0, 64, 0).offset_by(i32::from((index % 3) as u8) - 1, 0, 0);
        stacker.spawn(
            DroppedStack::new("minecraft:diamond", 1),
            pos,
            RegionId(0),
            Some("bench"),
            u64::from(index),
            &cfg,
        );
    }
    let elapsed = start.elapsed();
    println!(
        "item stacking  : {:>8.2} M spawns/s ({} drops after {} spawns)",
        f64::from(iterations) / elapsed.as_secs_f64() / 1e6,
        stacker.len(),
        iterations
    );
}

fn bench_gameplay() {
    bench_leaf();
    bench_vein();
    bench_tree();
    bench_heads();
    bench_roads();
    bench_stacking();
}

fn progression_loc(x: i32) -> Location {
    Location::new("minecraft:overworld", BlockPos::new(x, 64, 0))
}

fn progression_world() -> TestTeleportWorld {
    let mut world = TestTeleportWorld::default();
    world.load_region(RegionId(0));
    world.load_region(RegionId(1));
    world.set_player("alice", progression_loc(0));
    world.set_player("bob", progression_loc(512));
    world
}

fn bench_homes() {
    let mut homes = HomeService::new();
    let iterations = 1_000_000u32;
    let start = Instant::now();
    for _ in 0..iterations {
        homes
            .set_home("alice", "base", progression_loc(0), 1)
            .unwrap();
        black_box(homes.get_home("alice", "base").is_some());
    }
    let elapsed = start.elapsed();
    println!(
        "homes          : {:>8.2} M set+get/s",
        f64::from(iterations) / elapsed.as_secs_f64() / 1e6
    );
}

fn bench_teleports() {
    let mut world = progression_world();
    let mut service = TeleportService::new();
    let iterations = 1_000_000u32;
    let mut cfg = horizon_core::WorldRules::shipped().unwrap().phase2.homes;
    cfg.enabled = true;
    cfg.warmup_ticks = 0;
    cfg.cooldown_ticks = 0;
    let start = Instant::now();
    for index in 0..iterations {
        let destination = progression_loc(if index % 2 == 0 { 100 } else { 0 });
        let request = service
            .request(&world, "alice", destination, 0, 0, TeleportReason::Home)
            .unwrap();
        service.complete(&mut world, &request, RegionId(0)).unwrap();
    }
    let elapsed = start.elapsed();
    println!(
        "teleports      : {:>8.2} M request+complete/s (same region)",
        f64::from(iterations) / elapsed.as_secs_f64() / 1e6
    );

    let cross_iterations = 100_000u32;
    let start = Instant::now();
    for _ in 0..cross_iterations {
        world.set_player("alice", progression_loc(0));
        let request = service
            .request(
                &world,
                "alice",
                progression_loc(512),
                0,
                0,
                TeleportReason::Warp,
            )
            .unwrap();
        service.complete(&mut world, &request, RegionId(1)).unwrap();
    }
    let elapsed = start.elapsed();
    println!(
        "teleports      : {:>8.2} M request+complete/s (cross region)",
        f64::from(cross_iterations) / elapsed.as_secs_f64() / 1e6
    );
}

fn bench_warps() {
    let world = progression_world();
    let mut warps = WarpService::new();
    warps
        .set_warp("spawn", progression_loc(100), None, None)
        .unwrap();
    let mut service = TeleportService::new();
    let grants: std::collections::BTreeSet<String> =
        ["horizon.warps".to_string()].into_iter().collect();
    let mut cfg = horizon_core::WorldRules::shipped().unwrap().phase2.warps;
    cfg.enabled = true;
    cfg.warmup_ticks = 0;
    cfg.cooldown_ticks = 0;
    let iterations = 1_000_000u32;
    let start = Instant::now();
    for _ in 0..iterations {
        warps
            .request_warp(&world, &mut service, "alice", &grants, "spawn", &cfg)
            .unwrap();
        service.cancel("alice");
    }
    let elapsed = start.elapsed();
    println!(
        "warps          : {:>8.2} M permission-checked requests/s",
        f64::from(iterations) / elapsed.as_secs_f64() / 1e6
    );
}

fn bench_tpa() {
    let mut world = progression_world();
    let mut tpa = TpaService::new();
    let grants: std::collections::BTreeSet<String> =
        ["horizon.tpa".to_string()].into_iter().collect();
    let mut cfg = horizon_core::WorldRules::shipped().unwrap().phase2.tpa;
    cfg.enabled = true;
    cfg.warmup_ticks = 0;
    cfg.cooldown_ticks = 0;
    cfg.request_timeout_ticks = 1_000_000;
    let mut teleports = TeleportService::new();
    let iterations = 100_000u32;
    let start = Instant::now();
    for _ in 0..iterations {
        let request = tpa.request(&world, "alice", "bob", &grants, &cfg).unwrap();
        tpa.accept(request.id, "bob", &mut world, &mut teleports, &cfg)
            .unwrap();
        teleports.cancel("alice");
    }
    let elapsed = start.elapsed();
    println!(
        "tpa            : {:>8.2} M request+accept/s",
        f64::from(iterations) / elapsed.as_secs_f64() / 1e6
    );
}

fn bench_jobs() {
    let ledger = Ledger::in_memory();
    ledger.deposit("seed", "alice", 1_000_000_000).unwrap();
    let mut service = JobService::new();
    let mut cfg = horizon_core::WorldRules::shipped().unwrap().phase2.jobs;
    cfg.enabled = true;
    cfg.max_prestige = 0;
    cfg.event_history = 200_000;
    let iterations = 100_000u32;
    let start = Instant::now();
    for index in 0..iterations {
        service
            .award(
                &ledger,
                "alice",
                JobKind::Mining,
                1,
                &format!("bench-{index}"),
                &cfg,
            )
            .unwrap();
    }
    let elapsed = start.elapsed();
    println!(
        "jobs           : {:>8.2} M fresh awards/s (xp+money+ledger)",
        f64::from(iterations) / elapsed.as_secs_f64() / 1e6
    );

    let retries = 1_000_000u32;
    let start = Instant::now();
    for _ in 0..retries {
        let award = service
            .award(&ledger, "alice", JobKind::Mining, 1, "bench-0", &cfg)
            .unwrap();
        debug_assert!(award.duplicate);
    }
    let elapsed = start.elapsed();
    println!(
        "jobs           : {:>8.2} M idempotent retries/s",
        f64::from(retries) / elapsed.as_secs_f64() / 1e6
    );
}

fn bench_progression_store() {
    let mut homes = HomeService::new();
    for index in 0..1_000 {
        homes
            .set_home(
                &format!("player-{index}"),
                "base",
                progression_loc(index),
                1,
            )
            .unwrap();
    }
    let warps = WarpService::new();
    let jobs = JobService::new();
    let data = ProgressionData::from_services(&homes, &warps, &jobs);

    let iterations = 100;
    let start = Instant::now();
    let mut bytes = 0usize;
    for _ in 0..iterations {
        let encoded = serde_json::to_vec(&data).unwrap();
        black_box(encoded.len());
        bytes += encoded.len();
    }
    let elapsed = start.elapsed();
    println!(
        "store (json)   : {:>8.2} ms/encode, {:>8.1} MiB/s ({:.1} KiB)",
        elapsed.as_secs_f64() * 1e3 / f64::from(iterations),
        bytes as f64 / elapsed.as_secs_f64() / (1024.0 * 1024.0),
        bytes as f64 / f64::from(iterations) / 1024.0
    );

    let dir = tempfile::tempdir().unwrap();
    let store = ProgressionStore::open(dir.path().join("progression.json")).unwrap();
    let mut store = store;
    store.replace(data);
    let writes = 20;
    let start = Instant::now();
    for _ in 0..writes {
        store.save().unwrap();
    }
    let elapsed = start.elapsed();
    println!(
        "store (atomic) : {:>8.2} ms/write (temp+fsync+rename)",
        elapsed.as_secs_f64() * 1e3 / f64::from(writes)
    );
}

fn bench_progression() {
    bench_homes();
    bench_teleports();
    bench_warps();
    bench_tpa();
    bench_jobs();
    bench_progression_store();
}

struct CountingSink {
    count: u64,
}

impl AbilitySink for CountingSink {
    fn apply(
        &mut self,
        _ability: &str,
        _power: i64,
        _radius: i64,
        _player: &str,
        _variables: &std::collections::BTreeMap<String, i64>,
    ) -> Result<(), String> {
        self.count += 1;
        Ok(())
    }
}

fn bench_customitems() {
    let phase3 = horizon_core::WorldRules::shipped()
        .expect("shipped config")
        .phase3;
    let mut item_settings = phase3.custom_items.clone();
    item_settings.enabled = true;
    let wand = item_settings
        .definitions
        .get_mut("horizon:magic_wand")
        .expect("wand definition");
    wand.max_charges = 1_000_000;
    wand.cooldown_ticks = 0;
    let engine = CustomItemEngine::new(item_settings);
    let mut item = engine.create("horizon:magic_wand").unwrap();
    let mut sink = CountingSink { count: 0 };
    let activations = 1_000_000u64;
    let start = Instant::now();
    for _ in 0..activations {
        engine
            .activate(&mut item, ItemActivator::RightClick, 0, "bench", &mut sink)
            .unwrap();
    }
    let elapsed = start.elapsed();
    println!(
        "activation     : {:>8.2} M abilities/s ({} invocations)",
        activations as f64 / elapsed.as_secs_f64() / 1e6,
        sink.count
    );

    let identifications = 1_000_000u32;
    let start = Instant::now();
    for _ in 0..identifications {
        black_box(engine.identify(&item).is_some());
    }
    let elapsed = start.elapsed();
    println!(
        "identify       : {:>8.2} M items/s",
        f64::from(identifications) / elapsed.as_secs_f64() / 1e6
    );

    let named = horizon_nbt::NamedTag::root(item.to_nbt());
    let bytes = horizon_nbt::to_bytes(&named);
    let iterations = 100_000u32;
    let start = Instant::now();
    for _ in 0..iterations {
        let encoded = horizon_nbt::to_bytes(&named);
        let decoded = horizon_nbt::from_bytes(&encoded).unwrap();
        black_box(decoded);
    }
    let elapsed = start.elapsed();
    println!(
        "item nbt       : {:>8.2} us/encode+decode ({} bytes)",
        elapsed.as_secs_f64() * 1e6 / f64::from(iterations),
        bytes.len()
    );

    let mut pack_settings = phase3.resource_pack;
    pack_settings.enabled = true;
    let pack_items = phase3.custom_items;
    let builds = 100u32;
    let start = Instant::now();
    let mut size = 0usize;
    let mut hash = String::new();
    for _ in 0..builds {
        let mut builder = ResourcePackBuilder::new(pack_settings.clone(), pack_items.clone());
        let pack = builder.build();
        size = pack.len();
        hash = sha1_hex(&pack);
        black_box(pack);
    }
    let elapsed = start.elapsed();
    println!(
        "pack build     : {:>8.2} ms/build, {:>8.1} KiB, sha1 {}",
        elapsed.as_secs_f64() * 1e3 / f64::from(builds),
        size as f64 / 1024.0,
        &hash[..12]
    );

    let payload = vec![0xABu8; 1024 * 1024];
    let hashes = 1_000u32;
    let start = Instant::now();
    for _ in 0..hashes {
        black_box(sha1_hex(&payload));
    }
    let elapsed = start.elapsed();
    println!(
        "sha-1          : {:>8.2} MiB/s",
        (payload.len() * hashes as usize) as f64 / elapsed.as_secs_f64() / (1024.0 * 1024.0)
    );
}

fn bench_automation() {
    let phase4 = horizon_core::WorldRules::shipped()
        .expect("shipped config")
        .phase4;
    let mut storage_settings = phase4.storage_networks.clone();
    storage_settings.enabled = true;
    let mut network = StorageNetwork::new("bench", storage_settings.clone());

    let start = Instant::now();
    for index in 0..1_000i32 {
        network
            .link_chest(
                BlockPos::new(index, 64, 0),
                RegionId(if index < 512 { 0 } else { 1 }),
                ChestRole::Input,
                [],
            )
            .unwrap();
    }
    println!(
        "network link   : {:>8.2} us/chest (1,000 chests)",
        start.elapsed().as_secs_f64() * 1e6 / 1_000.0
    );

    let inserts = 100_000u32;
    let start = Instant::now();
    for _ in 0..inserts {
        network
            .insert(
                NetworkItem::new("minecraft:cobblestone", 1),
                RoutingMode::Auto,
            )
            .unwrap();
    }
    let elapsed = start.elapsed();
    println!(
        "network insert : {:>8.3} ms/insert, {:>8.2} k inserts/s (1,000 chests)",
        elapsed.as_secs_f64() * 1e3 / f64::from(inserts),
        f64::from(inserts) / elapsed.as_secs_f64() / 1e3
    );

    let start = Instant::now();
    let withdrawn = network
        .terminal_withdraw("minecraft:cobblestone", None, 100_000)
        .unwrap();
    let elapsed = start.elapsed();
    println!(
        "terminal       : {:>8.2} ms for {} items",
        elapsed.as_secs_f64() * 1e3,
        withdrawn.extracted
    );

    let mut spawner_settings = phase4.gui_spawners.clone();
    spawner_settings.enabled = true;
    let mut spawner = Spawner::new("basic");
    let cycles = 1_000_000u32;
    let start = Instant::now();
    for _ in 0..cycles {
        spawner.tick(200, false, &spawner_settings).unwrap();
        spawner.collect_items(1);
    }
    let elapsed = start.elapsed();
    println!(
        "spawner        : {:>8.2} M cycles/s",
        f64::from(cycles) / elapsed.as_secs_f64() / 1e6
    );

    let mut mine_settings = phase4.auto_mines.clone();
    mine_settings.enabled = true;
    let mut world = TestMineWorld::new(8);
    world.load_region(RegionId(0));
    for x in 0..8 {
        for y in 0..8 {
            for z in 0..8 {
                world.set_block(BlockPos::new(x, 64 + y, z), "minecraft:stone");
            }
        }
    }
    world.set_drops(
        "minecraft:stone",
        vec![NetworkItem::new("minecraft:cobblestone", 1)],
    );
    let mut mine_network = StorageNetwork::new("mine", storage_settings);
    mine_network
        .link_chest(BlockPos::new(0, 100, 0), RegionId(0), ChestRole::Input, [])
        .unwrap();
    let definition = AutoMineDefinition {
        id: "bench".into(),
        min: BlockPos::new(0, 64, 0),
        max: BlockPos::new(7, 71, 7),
        region: RegionId(0),
        interval_ticks: 1,
        blocks_per_cycle: 8,
    };
    let mut mine = AutoMine::new(definition).unwrap();
    let grants: std::collections::BTreeSet<String> =
        ["horizon.automine".to_string()].into_iter().collect();
    let cycles = 64u32;
    let start = Instant::now();
    for _ in 0..cycles {
        mine.tick(1, &mut world, &mut mine_network, &grants, &mine_settings)
            .unwrap();
    }
    let elapsed = start.elapsed();
    println!(
        "auto-mine      : {:>8.2} us/cycle, {} blocks mined",
        elapsed.as_secs_f64() * 1e6 / f64::from(cycles),
        mine.mined_total
    );
}

struct BenchGenerator {
    count: u64,
}

impl ChunkGenerator for BenchGenerator {
    fn generate(&mut self, _chunk: ChunkPos) -> Result<(), String> {
        self.count += 1;
        Ok(())
    }
}

/// Flat 16^3 section, like a real chunk encoder input. Outside the section is
/// air; this benchmark measures encoder overhead rather than test-map lookup.
struct FlatSection {
    origin: BlockPos,
    blocks: Vec<Option<String>>,
    light: Vec<u8>,
}

impl FlatSection {
    fn new(origin: BlockPos) -> Self {
        Self {
            origin,
            blocks: vec![None; 4096],
            light: vec![0; 4096],
        }
    }

    fn set(&mut self, x: usize, y: usize, z: usize, id: &str, light: u8) {
        let index = y * 256 + z * 16 + x;
        self.blocks[index] = Some(id.to_string());
        self.light[index] = light;
    }
}

impl ChunkWorld for FlatSection {
    fn block(&self, pos: BlockPos) -> Option<&str> {
        let x = pos.x - self.origin.x;
        let y = pos.y - self.origin.y;
        let z = pos.z - self.origin.z;
        if !(0..16).contains(&x) || !(0..16).contains(&y) || !(0..16).contains(&z) {
            return None;
        }
        self.blocks[(y * 256 + z * 16 + x) as usize].as_deref()
    }

    fn light(&self, pos: BlockPos) -> u8 {
        let x = pos.x - self.origin.x;
        let y = pos.y - self.origin.y;
        let z = pos.z - self.origin.z;
        if !(0..16).contains(&x) || !(0..16).contains(&y) || !(0..16).contains(&z) {
            return 0;
        }
        self.light[(y * 256 + z * 16 + x) as usize]
    }
}

fn bench_ops() {
    let phase5 = horizon_core::WorldRules::shipped()
        .expect("shipped config")
        .phase5;
    let mut obfuscation = phase5.ore_obfuscation.clone();
    obfuscation.enabled = true;

    let origin = BlockPos::new(0, 0, 0);
    let mut world = FlatSection::new(origin);
    for x in 0..16 {
        for y in 0..16 {
            for z in 0..16 {
                let id = if (x * 5 + y * 3 + z) % 17 == 0 {
                    "minecraft:diamond_ore"
                } else {
                    "minecraft:stone"
                };
                world.set(
                    x as usize,
                    y as usize,
                    z as usize,
                    id,
                    ((x + y + z) % 16) as u8,
                );
            }
        }
    }
    let iterations = 1_000u32;
    let start = Instant::now();
    let mut section = None;
    for _ in 0..iterations {
        section = Some(encode_section(&world, origin, &obfuscation));
    }
    let elapsed = start.elapsed();
    let section = section.unwrap();
    println!(
        "obfuscation    : {:>8.2} us/section (cave, {} hidden, {} KiB packet)",
        elapsed.as_secs_f64() * 1e6 / f64::from(iterations),
        section.obfuscated,
        section.packet_bytes().len() / 1024
    );

    let mut light = obfuscation.clone();
    light.mode = horizon_core::config::ObfuscationMode::Light;
    let start = Instant::now();
    for _ in 0..iterations {
        black_box(encode_section(&world, origin, &light).obfuscated);
    }
    println!(
        "obfuscation    : {:>8.2} us/section (light)",
        start.elapsed().as_secs_f64() * 1e6 / f64::from(iterations)
    );

    let mut combat_settings = phase5.combat_tagging.clone();
    combat_settings.enabled = true;
    let mut combat = CombatTagService::new();
    let tag_iterations = 1_000_000u64;
    let start = Instant::now();
    for tick in 0..tag_iterations {
        combat.tag("alice", "bob", tick, &combat_settings).unwrap();
    }
    println!(
        "combat tag     : {:>8.2} M tags/s",
        tag_iterations as f64 / start.elapsed().as_secs_f64() / 1e6
    );

    let mut chat_settings = phase5.chat_formatting.clone();
    chat_settings.enabled = true;
    let identity = ChatIdentity {
        name: "Alice".into(),
        prefix: Some("<gold>[Admin]</gold>".into()),
        suffix: Some("<gray>»</gray>".into()),
    };
    let chat_iterations = 100_000u32;
    let start = Instant::now();
    for _ in 0..chat_iterations {
        black_box(
            ChatFormatter
                .format(&identity, "hello world", &chat_settings)
                .unwrap(),
        );
    }
    println!(
        "chat format    : {:>8.2} k messages/s",
        f64::from(chat_iterations) / start.elapsed().as_secs_f64() / 1e3
    );

    let mut pregen_settings = phase5.chunk_pregenerator.clone();
    pregen_settings.enabled = true;
    pregen_settings.chunks_per_tick = 1_000;
    let chunks: Vec<ChunkPos> = (0..1_000_000)
        .map(|index| ChunkPos::new(index, 0))
        .collect();
    let mut pregen = Pregenerator::new(RegionId(0), chunks);
    let mut generator = BenchGenerator { count: 0 };
    let start = Instant::now();
    while !pregen.is_finished() {
        pregen.tick(&mut generator, &pregen_settings).unwrap();
    }
    println!(
        "pregenerator   : {:>8.2} M chunks/s ({} chunks, budget {})",
        generator.count as f64 / start.elapsed().as_secs_f64() / 1e6,
        generator.count,
        pregen_settings.chunks_per_tick
    );
}

fn bench_voice() {
    let mut settings = horizon_core::WorldRules::shipped()
        .expect("shipped config")
        .phase6
        .voice;
    settings.enabled = true;
    settings.max_speakers = 100_000;
    settings.proximity_radius = 64.0;

    let mut handshake_server = VoiceServer::new(settings.clone());
    let handshakes = 10_000u64;
    let start = Instant::now();
    for index in 0..handshakes {
        let addr: std::net::SocketAddr = format!("127.0.0.1:{}", 20_000 + index).parse().unwrap();
        let packet = Packet::Hello {
            player_id: index,
            token: 0,
            x: 0.0,
            y: 64.0,
            z: 0.0,
            group: 0,
            capabilities: 1,
        };
        black_box(handshake_server.handle(&packet.encode(1), addr, index));
    }
    println!(
        "voice handshake: {:>8.2} k handshakes/s",
        handshakes as f64 / start.elapsed().as_secs_f64() / 1e3
    );

    settings.max_speakers = 64;
    let mut server = VoiceServer::new(settings);
    let mut speakers = Vec::new();
    for index in 0..20u16 {
        let address: std::net::SocketAddr =
            format!("127.0.0.1:{}", 30_000 + index).parse().unwrap();
        let packet = Packet::Hello {
            player_id: u64::from(index),
            token: 0,
            x: f32::from(index),
            y: 64.0,
            z: 0.0,
            group: 0,
            capabilities: 1,
        };
        let outputs = server.handle(&packet.encode(1), address, 0);
        let session = match Packet::decode(&outputs[0].bytes, 1).unwrap() {
            Packet::Welcome { session, .. } => session,
            other => panic!("expected welcome, got {other:?}"),
        };
        speakers.push((address, session));
    }

    let frames = 100_000u32;
    let mut max_latency = std::time::Duration::ZERO;
    let start = Instant::now();
    for frame in 0..frames {
        let (address, session) = speakers[(frame as usize) % speakers.len()];
        let packet = Packet::Voice {
            session,
            sequence: frame,
            timestamp_ms: frame * 20,
            group: 0,
            payload: vec![0x33; 160],
        };
        let tick = Instant::now();
        let outputs = server.handle(&packet.encode(1), address, u64::from(frame));
        max_latency = max_latency.max(tick.elapsed());
        black_box(outputs.len());
    }
    let elapsed = start.elapsed();
    println!(
        "voice routing  : {:>8.2} k frames/s, max {:.3} ms ({:.1} M deliveries/s)",
        f64::from(frames) / elapsed.as_secs_f64() / 1e3,
        max_latency.as_secs_f64() * 1e3,
        (u64::from(frames) * 19) as f64 / elapsed.as_secs_f64() / 1e6
    );

    if OpusCodec::available() {
        let mut codec = OpusCodec::new(48_000, 20).expect("opus codec");
        let pcm: Vec<i16> = (0..codec.frame_size())
            .map(|index| {
                let angle = 2.0 * std::f32::consts::PI * 440.0 * index as f32 / 48_000.0;
                (angle.sin() * 8_000.0) as i16
            })
            .collect();
        let opus_frames = 10_000u32;
        let start = Instant::now();
        let mut packet = Vec::new();
        for _ in 0..opus_frames {
            packet = codec.encode(&pcm).unwrap();
        }
        let encode = start.elapsed();
        let start = Instant::now();
        for _ in 0..opus_frames {
            black_box(codec.decode(&packet).unwrap());
        }
        let decode = start.elapsed();
        let audio_seconds = f64::from(opus_frames) * 0.020;
        println!(
            "opus           : {:>8.2} us/encode, {:>8.2} us/decode, {:>6.1}x realtime ({} B)",
            encode.as_secs_f64() * 1e6 / f64::from(opus_frames),
            decode.as_secs_f64() * 1e6 / f64::from(opus_frames),
            audio_seconds / (encode + decode).as_secs_f64(),
            packet.len()
        );
    } else {
        println!("opus           : libopus unavailable on this host");
    }
}

fn redstone_workload(
    name: &str,
    blocks: &[(BlockPos, Block)],
    ticks: u32,
    mut toggle: impl FnMut(&mut dyn RedstoneEngine, u32),
) {
    let mut fast = FastEngine::new(131_072, 512);
    let mut reference = ReferenceEngine::new(512);
    for (pos, block) in blocks {
        fast.set_block(*pos, block.clone());
        reference.set_block(*pos, block.clone());
    }
    for index in 0..12_000 {
        let pos = BlockPos::new(1_000 + index % 128, 200 + index / 128, 0);
        fast.set_block(pos, Block::dust(0));
        reference.set_block(pos, Block::dust(0));
    }

    let start = Instant::now();
    for tick in 1..=ticks {
        toggle(&mut fast, tick);
        fast.tick();
    }
    let fast_time = start.elapsed();
    let start = Instant::now();
    for tick in 1..=ticks {
        toggle(&mut reference, tick);
        reference.tick();
    }
    let reference_time = start.elapsed();
    let fast_steps = fast.metrics().steps;
    let reference_steps = reference.metrics().steps;
    println!(
        "{name:<16}: fast {:>12} steps/{:>8.2?}, ref {:>12} steps/{:>8.2?}, {:>6.2}x, {} hotspots",
        fast_steps,
        fast_time,
        reference_steps,
        reference_time,
        reference_steps as f64 / fast_steps as f64,
        fast.hotspots(3).len()
    );
}

fn bench_redstone() {
    let clock = vec![
        (BlockPos::new(0, 1, 0), Block::torch(false, Direction::Down)),
        (BlockPos::new(0, 0, 0), Block::dust(0)),
        (BlockPos::new(1, 0, 0), Block::dust(0)),
        (BlockPos::new(1, 1, 0), Block::dust(0)),
    ];
    redstone_workload("clock", &clock, 1_000, |_, _| {});

    let mut wire: Vec<(BlockPos, Block)> = (0..15)
        .map(|x| (BlockPos::new(x, 64, 0), Block::dust(0)))
        .collect();
    wire.push((BlockPos::new(0, 64, -1), Block::lever(false)));
    redstone_workload("instant wire", &wire, 1_000, |engine, tick| {
        engine.set_block(BlockPos::new(0, 64, -1), Block::lever(tick % 2 == 0));
    });

    let mut observers = Vec::new();
    for index in 0..1_024 {
        let x = index;
        observers.push((BlockPos::new(x, 60, 0), Block::dust(0)));
        observers.push((BlockPos::new(x, 61, 0), Block::dust(0)));
        observers.push((BlockPos::new(x, 62, 0), Block::observer(Direction::Down)));
        observers.push((BlockPos::new(x, 63, 0), Block::dust(0)));
    }
    observers.push((BlockPos::new(0, 60, -1), Block::lever(false)));
    redstone_workload("1024 observers", &observers, 200, |engine, tick| {
        engine.set_block(BlockPos::new(0, 60, -1), Block::lever(tick % 2 == 0));
    });
}

struct DatapackSink {
    count: u64,
}

impl CommandSink for DatapackSink {
    fn execute(&mut self, _command: &str) -> Result<(), String> {
        self.count += 1;
        Ok(())
    }
}

fn bench_datapacks() {
    let root = tempfile::tempdir().expect("tempdir");
    let pack_dir = root.path().join("bench_pack");
    std::fs::create_dir_all(pack_dir.join("data/demo/functions")).unwrap();
    std::fs::write(
        pack_dir.join("pack.mcmeta"),
        br#"{"pack":{"pack_format":15,"description":"Bench"}}"#,
    )
    .unwrap();

    let functions = 1_000;
    let mut main = String::new();
    for index in 0..functions {
        std::fs::write(
            pack_dir.join(format!("data/demo/functions/f{index}.mcfunction")),
            format!("say f{index}\n"),
        )
        .unwrap();
        main.push_str(&format!("function demo:f{index}\n"));
    }
    std::fs::write(pack_dir.join("data/demo/functions/main.mcfunction"), main).unwrap();
    std::fs::create_dir_all(pack_dir.join("data/demo/tags/functions")).unwrap();
    std::fs::write(
        pack_dir.join("data/demo/tags/functions/tick.json"),
        br#"{"values":["demo:f0","demo:f1"]}"#,
    )
    .unwrap();

    std::fs::create_dir_all(pack_dir.join("data/demo/loot_tables/chests")).unwrap();
    let loot_json = br#"{"pools":[{"rolls":1,"entries":[{"type":"minecraft:item","name":"minecraft:emerald","functions":[{"function":"minecraft:set_count","count":1}]}]}]}"#;
    for index in 0..1_000 {
        std::fs::write(
            pack_dir.join(format!("data/demo/loot_tables/chests/t{index}.json")),
            loot_json,
        )
        .unwrap();
    }
    std::fs::create_dir_all(pack_dir.join("data/demo/advancements/story")).unwrap();
    let advancement_json = br#"{"criteria":{"a":{"trigger":"minecraft:impossible"}}}"#;
    for index in 0..200 {
        std::fs::write(
            pack_dir.join(format!("data/demo/advancements/story/a{index}.json")),
            advancement_json,
        )
        .unwrap();
    }
    std::fs::create_dir_all(pack_dir.join("data/demo/worldgen/density_function")).unwrap();
    std::fs::create_dir_all(pack_dir.join("data/demo/worldgen/noise_settings")).unwrap();
    for index in 0..100 {
        std::fs::write(
            pack_dir.join(format!("data/demo/worldgen/density_function/d{index}.json")),
            br#"{"type":"minecraft:noise","noise":"minecraft:overworld"}"#,
        )
        .unwrap();
        std::fs::write(
            pack_dir.join(format!("data/demo/worldgen/noise_settings/n{index}.json")),
            br#"{"noise":{"min_y":-64,"height":384},"default_block":{"Name":"minecraft:stone"},"default_fluid":{"Name":"minecraft:water"}}"#,
        )
        .unwrap();
    }

    let start = Instant::now();
    let pack = Datapack::load_directory(&pack_dir).unwrap();
    let load = start.elapsed();
    println!(
        "pack load      : {:>8.2} ms ({} functions, {} loot tables, {} advancements, {} density, {} noise)",
        load.as_secs_f64() * 1e3,
        pack.functions.len(),
        pack.loot_tables.len(),
        pack.advancements.len(),
        pack.density_functions.len(),
        pack.noise_settings.len()
    );

    let runtime = FunctionRuntime::new(&pack.functions, &pack.function_tags);
    let mut sink = DatapackSink { count: 0 };
    let runs = 1_000u32;
    let start = Instant::now();
    for _ in 0..runs {
        runtime
            .run(
                &ResourceLocation::parse("demo:main").unwrap(),
                None,
                &mut sink,
            )
            .unwrap();
    }
    let elapsed = start.elapsed();
    println!(
        "functions      : {:>8.2} M commands/s ({} commands)",
        sink.count as f64 / elapsed.as_secs_f64() / 1e6,
        sink.count
    );

    let table = LootTable::parse(
        ResourceLocation::parse("demo:bench").unwrap(),
        &serde_json::from_slice(loot_json).unwrap(),
    )
    .unwrap();
    let mut rng = LootRng::new(1);
    let rolls = 1_000_000u32;
    let start = Instant::now();
    for _ in 0..rolls {
        black_box(table.roll(&RollContext::default(), &mut rng).len());
    }
    println!(
        "loot rolls     : {:>8.2} M rolls/s",
        f64::from(rolls) / start.elapsed().as_secs_f64() / 1e6
    );

    let advancement = Advancement::parse(
        ResourceLocation::parse("demo:bench_adv").unwrap(),
        &serde_json::from_slice(advancement_json).unwrap(),
    )
    .unwrap();
    let id = advancement.id.clone();
    let mut manager = AdvancementManager::new([(id.clone(), advancement)].into_iter().collect());
    let triggers = 1_000_000u32;
    let start = Instant::now();
    for _ in 0..triggers {
        manager.trigger("alice", &id, "a").unwrap();
    }
    println!(
        "advancements   : {:>8.2} M triggers/s",
        f64::from(triggers) / start.elapsed().as_secs_f64() / 1e6
    );
}

/// `horizon-server` library workloads (I1 merged: config, frame/compression
/// codecs, status JSON, region set).
///
/// Everything here is an in-process call into the lib API. There is no TCP
/// connection, no tokio runtime, no region actor task and no compression, so
/// these are floors for the code a tick or a connection handler runs — **not**
/// tick latency under load and **not** status-ping RTT. Both of those stay named
/// gaps in `docs/benchmarks.md` until the integrator ships a tick loop and a
/// queue-work injection point.
fn bench_server() {
    // Region tick floor: a configured set with nothing queued. Handles are
    // resolved once, so the timer measures `run_tick`, not a BTreeMap lookup.
    let ids: Vec<RegionId> = (0..8u32).map(RegionId).collect();
    let set = RegionSet::build(&ids, 1024, std::time::Duration::from_secs(1));
    let runtimes: Vec<_> = ids
        .iter()
        .map(|id| set.region(*id).expect("configured region").clone())
        .collect();
    let ticks = 200_000u32;
    let start = Instant::now();
    for _ in 0..ticks {
        for runtime in &runtimes {
            black_box(runtime.run_tick());
        }
    }
    let elapsed = start.elapsed();
    println!(
        "region tick    : {:>8.3} us/tick ({} regions, empty queues; one run_tick per region per set tick)",
        elapsed.as_secs_f64() * 1e6 / f64::from(ticks),
        runtimes.len()
    );
    println!(
        "zero regions   : not measured — a zero-region set has nothing to tick (named gap, not a zero)"
    );

    // Status view model + the server-side write path: JSON build, packet id,
    // string prefix, frame length prefix. No socket is touched.
    let rules = horizon_core::WorldRules::shipped().expect("shipped world rules");
    let config = ServerConfig::from_rules(
        std::path::PathBuf::from("data/horizon_world_rules.toml"),
        rules,
    )
    .expect("server config from shipped rules");
    let info = StatusInfo::from_config(&config);

    let builds = 200_000u32;
    let start = Instant::now();
    let mut json_len = 0usize;
    for _ in 0..builds {
        let json = info.response_json();
        json_len = json.len();
        black_box(json);
    }
    let elapsed = start.elapsed();
    println!(
        "status json    : {:>8.3} us/build ({json_len}-byte JSON, protocol {})",
        elapsed.as_secs_f64() * 1e6 / f64::from(builds),
        info.protocol
    );

    let frames = 100_000u32;
    let start = Instant::now();
    let mut frame_len = 0usize;
    for _ in 0..frames {
        let payload = encode_status_response(&info).expect("status response");
        let frame = frame::encode_frame(&payload).expect("status frame");
        frame_len = frame.len();
        black_box(frame);
    }
    let elapsed = start.elapsed();
    println!(
        "status frame   : {:>8.3} us/frame ({frame_len}-byte frame incl. length prefix; JSON build + id + string prefix + framing)",
        elapsed.as_secs_f64() * 1e6 / f64::from(frames)
    );

    // Handshake decode: the first packet every connection reads.
    let handshake_payload = Handshake {
        protocol: info.protocol,
        server_address: "localhost".to_string(),
        server_port: 25565,
        next_state: NextState::Status,
    }
    .encode()
    .expect("handshake payload");
    let decodes = 2_000_000u32;
    let start = Instant::now();
    for _ in 0..decodes {
        black_box(Handshake::decode(&handshake_payload).expect("handshake decodes"));
    }
    let elapsed = start.elapsed();
    println!(
        "handshake      : {:>8.3} us/decode ({}-byte payload, status next state)",
        elapsed.as_secs_f64() * 1e6 / f64::from(decodes),
        handshake_payload.len()
    );

    // Keep-alive payload encode: the one play packet I1 sends on a timer. The
    // id comes from the horizon-ui table, never from a second copy here.
    let clientbound = ClientboundId(horizon_ui::clientbound::KEEP_ALIVE);
    let encodes = 5_000_000u32;
    let start = Instant::now();
    for index in 0..encodes {
        black_box(encode_keep_alive(clientbound, i64::from(index)));
    }
    let elapsed = start.elapsed();
    println!(
        "keep alive     : {:>8.3} us/encode (9-byte payload, id from the horizon-ui table)",
        elapsed.as_secs_f64() * 1e6 / f64::from(encodes)
    );

    println!(
        "scope          : in-process lib calls; no socket, no tokio runtime, no compression, no client parse"
    );
}

#[cfg(test)]
mod clock_tests {
    use super::civil_from_days;

    #[test]
    fn civil_dates_round_the_epoch_correctly() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(59), (1970, 3, 1));
        assert_eq!(civil_from_days(11_016), (2000, 2, 29));
    }
}

#[cfg(test)]
mod commit_stamp_tests {
    use super::describe_tree;

    #[test]
    fn a_clean_tree_is_stamped_as_clean() {
        assert_eq!(
            describe_tree("ccb4169", Some(0)),
            "ccb4169 (clean working tree)"
        );
    }

    #[test]
    fn a_dirty_tree_says_so_instead_of_claiming_the_commit() {
        let stamp = describe_tree("7f4f71d", Some(3));
        assert!(stamp.starts_with("7f4f71d + uncommitted working tree (3 changed paths"));
        assert!(!stamp.contains("(clean"));
    }

    #[test]
    fn an_unknown_tree_state_is_not_silently_stamped_clean() {
        assert!(describe_tree("ccb4169", None).contains("unknown"));
    }
}
