use horizon_core::RegionId;
use horizon_region::{Scheduler, TaskPriority};
use std::sync::{Arc, Mutex};

fn log() -> Arc<Mutex<Vec<String>>> {
    Arc::new(Mutex::new(Vec::new()))
}

#[test]
fn a_tick_runs_tasks_in_priority_then_insertion_order() {
    let scheduler = Scheduler::new([RegionId(1)], 1024);
    let events = log();
    let post = |name: &'static str, priority: TaskPriority| {
        let events = Arc::clone(&events);
        scheduler
            .post(RegionId(1), 0, priority, move |_| {
                events.lock().unwrap().push(name.to_string());
            })
            .unwrap();
    };
    post("low", TaskPriority::Low);
    post("high-1", TaskPriority::High);
    post("normal", TaskPriority::Normal);
    post("high-2", TaskPriority::High);

    let report = scheduler.run_tick(RegionId(1)).unwrap();
    assert_eq!(report.tick, 1);
    assert_eq!(report.executed, 4);
    assert_eq!(
        *events.lock().unwrap(),
        vec!["high-1", "high-2", "normal", "low"]
    );
}

#[test]
fn delayed_tasks_run_on_the_expected_tick() {
    let scheduler = Scheduler::new([RegionId(1)], 1024);
    let events = log();
    for (name, delay) in [("now", 0u64), ("one", 1), ("two", 2)] {
        let events = Arc::clone(&events);
        scheduler
            .post(RegionId(1), delay, TaskPriority::Normal, move |ctx| {
                events.lock().unwrap().push(format!("{name}@{}", ctx.tick));
            })
            .unwrap();
    }
    assert_eq!(scheduler.run_tick(RegionId(1)).unwrap().executed, 1);
    assert_eq!(scheduler.run_tick(RegionId(1)).unwrap().executed, 1);
    assert_eq!(scheduler.run_tick(RegionId(1)).unwrap().executed, 1);
    assert_eq!(scheduler.run_tick(RegionId(1)).unwrap().executed, 0);
    assert_eq!(*events.lock().unwrap(), vec!["now@1", "one@2", "two@3"]);
}

#[test]
fn work_posted_during_a_tick_runs_next_tick_not_reentrantly() {
    let scheduler = Scheduler::new([RegionId(1)], 1024);
    let events = log();
    let events2 = Arc::clone(&events);
    scheduler
        .post(RegionId(1), 0, TaskPriority::Normal, move |ctx| {
            events2.lock().unwrap().push("first".into());
            let events3 = Arc::clone(&events2);
            ctx.post_local(0, move |_| {
                events3.lock().unwrap().push("second".into());
            })
            .unwrap();
        })
        .unwrap();

    let report = scheduler.run_tick(RegionId(1)).unwrap();
    assert_eq!(report.executed, 1);
    assert_eq!(*events.lock().unwrap(), vec!["first"]);
    let report = scheduler.run_tick(RegionId(1)).unwrap();
    assert_eq!(report.executed, 1);
    assert_eq!(*events.lock().unwrap(), vec!["first", "second"]);
}

#[test]
fn cross_region_work_lands_in_the_target_queue() {
    let scheduler = Scheduler::new([RegionId(1), RegionId(2)], 1024);
    let events = log();
    let events2 = Arc::clone(&events);
    scheduler
        .post(RegionId(1), 0, TaskPriority::Normal, move |ctx| {
            events2.lock().unwrap().push("r1".into());
            let events3 = Arc::clone(&events2);
            ctx.post(RegionId(2), 0, TaskPriority::Normal, move |ctx| {
                events3.lock().unwrap().push(format!("r2@{}", ctx.tick));
            })
            .unwrap();
        })
        .unwrap();

    assert_eq!(scheduler.run_tick(RegionId(1)).unwrap().executed, 1);
    assert_eq!(*events.lock().unwrap(), vec!["r1"]);
    assert_eq!(scheduler.region(RegionId(2)).unwrap().queue_depth(), 1);

    assert_eq!(scheduler.run_tick(RegionId(1)).unwrap().executed, 0);
    assert_eq!(scheduler.run_tick(RegionId(2)).unwrap().executed, 1);
    assert_eq!(*events.lock().unwrap(), vec!["r1", "r2@1"]);
}
