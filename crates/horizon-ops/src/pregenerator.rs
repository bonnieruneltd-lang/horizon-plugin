use horizon_core::config::PregeneratorSettings;
use horizon_core::RegionId;
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct ChunkPos {
    pub x: i32,
    pub z: i32,
}

impl ChunkPos {
    pub const fn new(x: i32, z: i32) -> Self {
        Self { x, z }
    }
}

pub trait ChunkGenerator {
    fn generate(&mut self, chunk: ChunkPos) -> Result<(), String>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Progress {
    pub region: RegionId,
    pub total: usize,
    pub done: usize,
    pub remaining: usize,
    pub percent: u8,
    pub paused: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PregeneratorTick {
    pub generated: u32,
    pub done: usize,
    pub remaining: usize,
    pub finished: bool,
    pub paused: bool,
}

/// Deterministic region pregenerator. Each `tick` processes at most
/// `chunks_per_tick`, so a scheduler can interleave gameplay work fairly.
#[derive(Debug, Clone)]
pub struct Pregenerator {
    region: RegionId,
    chunks: Vec<ChunkPos>,
    next: usize,
    paused: bool,
}

impl Pregenerator {
    pub fn new(region: RegionId, mut chunks: Vec<ChunkPos>) -> Self {
        chunks.sort_unstable();
        chunks.dedup();
        Self {
            region,
            chunks,
            next: 0,
            paused: false,
        }
    }

    pub fn region(&self) -> RegionId {
        self.region
    }

    pub fn pause(&mut self) {
        self.paused = true;
    }

    pub fn resume(&mut self) {
        self.paused = false;
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    pub fn is_finished(&self) -> bool {
        self.next >= self.chunks.len()
    }

    pub fn progress(&self) -> Progress {
        let total = self.chunks.len();
        let done = self.next;
        Progress {
            region: self.region,
            total,
            done,
            remaining: total - done,
            percent: (done * 100)
                .checked_div(total)
                .map_or(100, |value| value as u8),
            paused: self.paused,
        }
    }

    pub fn tick(
        &mut self,
        generator: &mut impl ChunkGenerator,
        settings: &PregeneratorSettings,
    ) -> Result<PregeneratorTick, PregeneratorError> {
        if !settings.enabled {
            return Err(PregeneratorError::Disabled);
        }
        if self.paused {
            return Ok(PregeneratorTick {
                done: self.next,
                remaining: self.chunks.len() - self.next,
                finished: self.is_finished(),
                paused: true,
                ..PregeneratorTick::default()
            });
        }
        let mut generated = 0u32;
        while generated < settings.chunks_per_tick && self.next < self.chunks.len() {
            let chunk = self.chunks[self.next];
            generator
                .generate(chunk)
                .map_err(|message| PregeneratorError::Generator { chunk, message })?;
            self.next += 1;
            generated += 1;
        }
        Ok(PregeneratorTick {
            generated,
            done: self.next,
            remaining: self.chunks.len() - self.next,
            finished: self.is_finished(),
            paused: false,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PregeneratorError {
    #[error("chunk pregenerator is disabled by config")]
    Disabled,
    #[error("generator failed for chunk ({chunk:?}): {message}")]
    Generator { chunk: ChunkPos, message: String },
}
