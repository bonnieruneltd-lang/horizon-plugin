//! Region scheduler-set invariants (ADR-0001 I0 item 5).
//!
//! Proves: exactly one scheduler set per `RegionSet` value (no `static`), one
//! queue owner per region, cross-region work landing in the **target** queue
//! instead of running inline, and the shutdown broadcast draining every queue.

use horizon_core::RegionId;
use horizon_region::TaskPriority;
use horizon_server::region::RegionSet;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;

fn region_set(ids: &[u32]) -> RegionSet {
    let ids: Vec<RegionId> = ids.iter().copied().map(RegionId::new).collect();
    RegionSet::build(&ids, 64, Duration::from_secs(5))
}

#[test]
fn the_set_owns_exactly_the_configured_region_ids() {
    let set = region_set(&[0, 2, 7]);
    assert_eq!(
        set.ids(),
        vec![RegionId::new(0), RegionId::new(2), RegionId::new(7)]
    );
    assert_eq!(set.len(), 3);
    assert!(set.region(RegionId::new(1)).is_none());
    // N = 0 is a legal set (ADR-0001 open question), not a panicking special case.
    let empty = region_set(&[]);
    assert!(empty.is_empty());
}

#[test]
fn two_sets_do_not_share_queues_or_state() {
    let a = region_set(&[0]);
    let b = region_set(&[0]);
    let hit = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&hit);
    a.region(RegionId::new(0))
        .expect("region 0 in set a")
        .handle()
        .post(0, TaskPriority::Normal, move |_| {
            flag.store(true, Ordering::SeqCst);
        })
        .expect("post");
    assert_eq!(
        b.region(RegionId::new(0))
            .expect("region 0 in set b")
            .queue_depth(),
        0,
        "sets must not share a global queue"
    );
    assert!(!hit.load(Ordering::SeqCst));
}

#[test]
fn cross_region_post_lands_in_the_target_queue() {
    let set = region_set(&[0, 4]);
    let source = set.region(RegionId::new(0)).expect("region 0");
    let target = set.region(RegionId::new(4)).expect("region 4");

    let ran_on = Arc::new(Mutex::new(Vec::new()));
    let record = Arc::clone(&ran_on);
    source
        .handle()
        .post(0, TaskPriority::Normal, move |ctx| {
            assert_eq!(ctx.region, RegionId::new(0));
            let record = Arc::clone(&record);
            ctx.post(RegionId::new(4), 0, TaskPriority::High, move |ctx| {
                record.lock().expect("record lock").push(ctx.region);
            })
            .expect("post to region 4");
        })
        .expect("post to region 0");

    // Region 0's tick runs the posting task only.
    let report = source.run_tick();
    assert_eq!(report.executed, 1);
    assert_eq!(
        target.queue_depth(),
        1,
        "cross-region work belongs to region 4's queue"
    );
    assert!(
        ran_on.lock().expect("record lock").is_empty(),
        "cross-region work must never run inline in the source region"
    );

    // Region 4's own tick executes it, in region 4.
    let report = target.run_tick();
    assert_eq!(report.executed, 1);
    assert_eq!(
        ran_on.lock().expect("record lock").as_slice(),
        &[RegionId::new(4)]
    );
    assert_eq!(source.metrics().executed, 1);
    assert_eq!(target.metrics().executed, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shutdown_broadcast_drains_every_region_queue() {
    let set = region_set(&[0, 2, 5]);
    let hits = Arc::new(AtomicUsize::new(0));
    for id in [RegionId::new(0), RegionId::new(2), RegionId::new(5)] {
        for _ in 0..3 {
            let hits = Arc::clone(&hits);
            set.region(id)
                .expect("configured region")
                .handle()
                .post(0, TaskPriority::Normal, move |_| {
                    hits.fetch_add(1, Ordering::SeqCst);
                })
                .expect("post");
        }
    }

    let (shutdown, receiver) = watch::channel(false);
    let task = tokio::spawn(async move { set.run(receiver).await });
    tokio::time::sleep(Duration::from_millis(25)).await;
    assert_eq!(
        hits.load(Ordering::SeqCst),
        0,
        "I0 has no tick loop: queued work waits for the drain"
    );

    shutdown.send(true).expect("broadcast shutdown");
    let reports = task.await.expect("actor task joins").expect("drain");
    assert_eq!(hits.load(Ordering::SeqCst), 9, "every queued task ran");
    assert_eq!(reports.len(), 3);
    assert!(
        reports.iter().all(|report| report.remaining == 0),
        "no region may finish the drain with work left: {reports:?}"
    );
    assert_eq!(
        reports
            .iter()
            .map(|report| report.drained_tasks)
            .sum::<usize>(),
        9
    );
}
