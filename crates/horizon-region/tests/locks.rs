use horizon_core::RegionId;
use horizon_region::RegionLocks;
use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;

#[test]
fn ordered_locks_cannot_deadlock_under_opposite_request_orders() {
    let locks = Arc::new(RegionLocks::new([RegionId(1), RegionId(2)], |_| 0u64));
    let (tx, rx) = mpsc::channel();
    let mut handles = Vec::new();
    for thread in 0..4 {
        let locks = Arc::clone(&locks);
        let tx = tx.clone();
        handles.push(std::thread::spawn(move || {
            for _ in 0..500 {
                if thread % 2 == 0 {
                    locks
                        .with_two(RegionId(1), RegionId(2), |_, a, _, b| {
                            *a += 1;
                            *b += 1;
                        })
                        .unwrap();
                } else {
                    locks
                        .with_two(RegionId(2), RegionId(1), |_, a, _, b| {
                            *a += 1;
                            *b += 1;
                        })
                        .unwrap();
                }
            }
            tx.send(()).unwrap();
        }));
    }
    for _ in 0..4 {
        rx.recv_timeout(Duration::from_secs(10))
            .expect("deadlock or timeout in ordered lock test");
    }
    for handle in handles {
        handle.join().unwrap();
    }
    let a = locks.with_one(RegionId(1), |v| *v).unwrap();
    let b = locks.with_one(RegionId(2), |v| *v).unwrap();
    assert_eq!(a, 2000);
    assert_eq!(b, 2000);
}

#[test]
fn multi_region_locks_are_acquired_in_ascending_order() {
    let locks = RegionLocks::new([RegionId(1), RegionId(2), RegionId(3)], |id| id.0);
    let order = locks
        .with_regions(&[RegionId(3), RegionId(1), RegionId(2)], |regions| {
            regions.iter().map(|(id, _)| id.0).collect::<Vec<_>>()
        })
        .unwrap();
    assert_eq!(order, vec![1, 2, 3]);
    assert!(locks
        .with_two(RegionId(2), RegionId(2), |_, _, _, _| ())
        .is_none());
}
