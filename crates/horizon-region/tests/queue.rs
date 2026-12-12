use horizon_core::RegionId;
use horizon_region::{run_ticks, RegionCtx, Scheduler, TaskPriority};
use std::sync::{Arc, Mutex};

fn log() -> Arc<Mutex<Vec<String>>> {
    Arc::new(Mutex::new(Vec::new()))
}

#[test]
fn backpressure_rejects_without_dropping_queued_work() {
    let scheduler = Scheduler::new([RegionId(1)], 2);
    let events = log();
    for _ in 0..2 {
        let events = Arc::clone(&events);
        scheduler
            .post(RegionId(1), 0, TaskPriority::Normal, move |_| {
                events.lock().unwrap().push("ran".into());
            })
            .unwrap();
    }
    let err = scheduler
        .post(RegionId(1), 0, TaskPriority::Normal, |_| {})
        .unwrap_err();
    assert_eq!(err.region, RegionId(1));
    assert_eq!(err.max, 2);
    let metrics = scheduler.region(RegionId(1)).unwrap().metrics();
    assert_eq!(metrics.rejected, 1);
    assert_eq!(metrics.max_queue_depth, 2);

    assert_eq!(scheduler.run_tick(RegionId(1)).unwrap().executed, 2);
    assert_eq!(events.lock().unwrap().len(), 2);
    scheduler
        .post(RegionId(1), 0, TaskPriority::Normal, |_| {})
        .unwrap();
}

#[test]
fn unknown_regions_are_rejected() {
    let scheduler = Scheduler::new([RegionId(1)], 8);
    assert!(scheduler
        .post(RegionId(9), 0, TaskPriority::Normal, |_| {})
        .is_err());
    assert!(scheduler.run_tick(RegionId(9)).is_none());
}

#[test]
fn regions_are_isolated_and_ticks_are_reproducible() {
    fn run_once() -> Vec<String> {
        let scheduler = Scheduler::new([RegionId(1), RegionId(2)], 1024);
        let events = log();
        for region in [RegionId(1), RegionId(2)] {
            for i in 0..10 {
                let events = Arc::clone(&events);
                scheduler
                    .post(region, i % 3, TaskPriority::Normal, move |ctx| {
                        events
                            .lock()
                            .unwrap()
                            .push(format!("r{}:{}@{}", ctx.region.0, i, ctx.tick));
                    })
                    .unwrap();
            }
        }
        run_ticks(&scheduler, 5);
        let out = events.lock().unwrap().clone();
        out
    }
    let first = run_once();
    let second = run_once();
    assert_eq!(first, second, "tick order must be deterministic");
    assert_eq!(first.len(), 20);
    assert!(first.iter().any(|e| e.starts_with("r1:")));
    assert!(first.iter().any(|e| e.starts_with("r2:")));
}

#[test]
fn context_exposes_the_region_and_tick() {
    let scheduler = Scheduler::new([RegionId(4)], 8);
    let seen = Arc::new(Mutex::new(None));
    let seen2 = Arc::clone(&seen);
    scheduler
        .post(
            RegionId(4),
            0,
            TaskPriority::Normal,
            move |ctx: &mut RegionCtx| {
                *seen2.lock().unwrap() = Some((ctx.region, ctx.tick));
            },
        )
        .unwrap();
    scheduler.run_tick(RegionId(4)).unwrap();
    assert_eq!(*seen.lock().unwrap(), Some((RegionId(4), 1)));
}
