mod common;

use common::*;
use horizon_core::RegionId;
use horizon_ops::{ChunkGenerator, ChunkPos, Pregenerator, PregeneratorError};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct CountingGenerator {
    generated: Vec<ChunkPos>,
    fail_on: Option<ChunkPos>,
}

impl ChunkGenerator for CountingGenerator {
    fn generate(&mut self, chunk: ChunkPos) -> Result<(), String> {
        if self.fail_on == Some(chunk) {
            return Err("boom".into());
        }
        self.generated.push(chunk);
        Ok(())
    }
}

#[test]
fn pregenerator_processes_a_bounded_budget_and_reports_progress() {
    let chunks: Vec<ChunkPos> = (0..100).map(|x| ChunkPos::new(x, 0)).collect();
    let mut pregen = Pregenerator::new(RegionId(0), chunks);
    let mut generator = CountingGenerator::default();
    let settings = pregenerator();
    for tick in 0..25 {
        let result = pregen.tick(&mut generator, &settings).unwrap();
        assert_eq!(result.generated, 4, "tick {tick}");
    }
    assert_eq!(generator.generated.len(), 100);
    assert!(pregen.is_finished());
    let progress = pregen.progress();
    assert_eq!(progress.total, 100);
    assert_eq!(progress.done, 100);
    assert_eq!(progress.percent, 100);
    assert_eq!(progress.remaining, 0);
    let extra = pregen.tick(&mut generator, &settings).unwrap();
    assert!(extra.finished);
    assert_eq!(extra.generated, 0);
}

#[test]
fn pause_resume_and_deduplication() {
    let chunks = vec![
        ChunkPos::new(2, 2),
        ChunkPos::new(1, 1),
        ChunkPos::new(2, 2),
    ];
    let mut pregen = Pregenerator::new(RegionId(1), chunks);
    assert_eq!(pregen.progress().total, 2);
    let mut generator = CountingGenerator::default();
    pregen.pause();
    let result = pregen.tick(&mut generator, &pregenerator()).unwrap();
    assert!(result.paused);
    assert_eq!(result.generated, 0);
    pregen.resume();
    let result = pregen.tick(&mut generator, &pregenerator()).unwrap();
    assert_eq!(result.generated, 2);
    assert_eq!(
        generator.generated,
        vec![ChunkPos::new(1, 1), ChunkPos::new(2, 2)]
    );
}

#[test]
fn generator_errors_stop_progress() {
    let mut pregen = Pregenerator::new(RegionId(0), vec![ChunkPos::new(0, 0), ChunkPos::new(1, 0)]);
    let mut generator = CountingGenerator {
        fail_on: Some(ChunkPos::new(0, 0)),
        ..CountingGenerator::default()
    };
    let error = pregen.tick(&mut generator, &pregenerator()).unwrap_err();
    assert!(matches!(
        error,
        PregeneratorError::Generator {
            chunk: ChunkPos { x: 0, z: 0 },
            ..
        }
    ));
    assert_eq!(pregen.progress().done, 0);
}

#[test]
fn pregenerator_yields_between_chunks_so_gameplay_ticks_are_not_starved() {
    use horizon_region::{Scheduler, TaskPriority};

    struct Shared {
        pregen: Pregenerator,
        generator: CountingGenerator,
    }
    let shared = Arc::new(Mutex::new(Shared {
        pregen: Pregenerator::new(RegionId(0), (0..40).map(|x| ChunkPos::new(x, 0)).collect()),
        generator: CountingGenerator::default(),
    }));
    let per_tick = Arc::new(Mutex::new(Vec::new()));
    let gameplay_ticks = Arc::new(AtomicU32::new(0));
    let settings = pregenerator();
    let scheduler = Scheduler::new([RegionId(0)], 64);

    for _ in 0..15 {
        let shared = Arc::clone(&shared);
        let per_tick = Arc::clone(&per_tick);
        let settings = settings.clone();
        scheduler
            .post(RegionId(0), 0, TaskPriority::Normal, move |_| {
                let mut guard = shared.lock().unwrap();
                let Shared { pregen, generator } = &mut *guard;
                let result = pregen.tick(generator, &settings).unwrap();
                per_tick.lock().unwrap().push(result.generated);
            })
            .unwrap();
        let gameplay_ticks = Arc::clone(&gameplay_ticks);
        scheduler
            .post(RegionId(0), 0, TaskPriority::High, move |_| {
                gameplay_ticks.fetch_add(1, Ordering::SeqCst);
            })
            .unwrap();
    }

    for _ in 0..15 {
        scheduler.run_tick(RegionId(0));
    }
    assert_eq!(
        gameplay_ticks.load(Ordering::SeqCst),
        15,
        "gameplay never starved"
    );
    let per_tick = per_tick.lock().unwrap();
    assert_eq!(per_tick.iter().sum::<u32>(), 40);
    assert!(per_tick.iter().all(|count| *count <= 4));
    assert_eq!(shared.lock().unwrap().pregen.progress().done, 40);
}
