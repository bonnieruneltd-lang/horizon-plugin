use horizon_core::config::{JobRates, JobsSettings};
use horizon_economy::Ledger;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JobKind {
    Mining,
    Woodcutting,
    Fishing,
    Building,
}

impl JobKind {
    pub const ALL: [JobKind; 4] = [
        JobKind::Mining,
        JobKind::Woodcutting,
        JobKind::Fishing,
        JobKind::Building,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            JobKind::Mining => "mining",
            JobKind::Woodcutting => "woodcutting",
            JobKind::Fishing => "fishing",
            JobKind::Building => "building",
        }
    }

    pub const fn rates(self, settings: &JobsSettings) -> &JobRates {
        match self {
            JobKind::Mining => &settings.mining,
            JobKind::Woodcutting => &settings.woodcutting,
            JobKind::Fishing => &settings.fishing,
            JobKind::Building => &settings.building,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobAward {
    pub player: String,
    pub job: JobKind,
    pub actions: u64,
    pub xp_gained: u64,
    pub money_paid: i64,
    pub old_level: u32,
    pub new_level: u32,
    pub prestige: u32,
    pub prestige_gained: u32,
    pub duplicate: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobProfile {
    pub level: u32,
    pub xp: u64,
    pub total_xp: u64,
    pub prestige: u32,
    pub total_money: i64,
    /// Payout receipts by event id, for idempotent retries.
    pub applied: BTreeMap<String, JobAward>,
    pub applied_order: VecDeque<String>,
}

impl Default for JobProfile {
    fn default() -> Self {
        Self {
            level: 1,
            xp: 0,
            total_xp: 0,
            prestige: 0,
            total_money: 0,
            applied: BTreeMap::new(),
            applied_order: VecDeque::new(),
        }
    }
}

#[derive(Debug, Error)]
pub enum JobError {
    #[error("jobs are disabled by config")]
    Disabled,
    #[error("actions must be > 0")]
    NoActions,
    #[error("event id must not be empty")]
    EmptyEventId,
    #[error("event id `{0}` contains invalid characters")]
    InvalidEventId(String),
    #[error("event id `{0}` was reused with different contents")]
    EventReuse(String),
    #[error("ledger error: {0}")]
    Ledger(String),
    #[error("job arithmetic overflow")]
    Overflow,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct JobService {
    profiles: BTreeMap<String, BTreeMap<JobKind, JobProfile>>,
}

impl JobService {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn profile(&self, player: &str, job: JobKind) -> Option<&JobProfile> {
        self.profiles.get(player).and_then(|jobs| jobs.get(&job))
    }

    pub fn profiles_for(&self, player: &str) -> BTreeMap<JobKind, JobProfile> {
        self.profiles.get(player).cloned().unwrap_or_default()
    }

    pub fn all_profiles(&self) -> BTreeMap<String, BTreeMap<JobKind, JobProfile>> {
        self.profiles.clone()
    }

    pub fn from_profiles(profiles: BTreeMap<String, BTreeMap<JobKind, JobProfile>>) -> Self {
        Self { profiles }
    }
}

impl JobService {
    /// Awards XP and money for `actions`. The event id makes retries
    /// idempotent: the same id and body returns the original receipt with
    /// `duplicate = true` and pays nothing twice.
    pub fn award(
        &mut self,
        ledger: &Ledger,
        player: &str,
        job: JobKind,
        actions: u64,
        event_id: &str,
        settings: &JobsSettings,
    ) -> Result<JobAward, JobError> {
        if !settings.enabled {
            return Err(JobError::Disabled);
        }
        if actions == 0 {
            return Err(JobError::NoActions);
        }
        if event_id.is_empty() {
            return Err(JobError::EmptyEventId);
        }
        if !event_id.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, ':' | '-' | '_' | '.')
        }) {
            return Err(JobError::InvalidEventId(event_id.to_string()));
        }

        let profile = self
            .profiles
            .entry(player.to_string())
            .or_default()
            .entry(job)
            .or_default();

        if let Some(existing) = profile.applied.get(event_id) {
            if existing.job == job && existing.actions == actions {
                let mut duplicate = existing.clone();
                duplicate.duplicate = true;
                return Ok(duplicate);
            }
            return Err(JobError::EventReuse(event_id.to_string()));
        }

        let rates = job.rates(settings);
        let xp_multiplier = 100u128
            + u128::from(profile.prestige)
                * u128::from(settings.xp_multiplier_percent_per_prestige);
        let money_multiplier = 100u128
            + u128::from(profile.prestige)
                * u128::from(settings.money_multiplier_percent_per_prestige);
        let xp_gained = (u128::from(rates.xp_per_action) * u128::from(actions) * xp_multiplier
            / 100)
            .min(u128::from(u64::MAX)) as u64;
        let money = (i128::from(rates.money_minor_per_action)
            * i128::from(actions)
            * money_multiplier as i128
            / 100)
            .clamp(0, i128::from(i64::MAX)) as i64;
        let new_total_money = profile
            .total_money
            .checked_add(money)
            .ok_or(JobError::Overflow)?;

        // The ledger deposit is idempotent by transaction id. Do it before the
        // profile mutation so a ledger failure leaves XP unchanged.
        if money > 0 {
            let transaction_id = format!("job:{player}:{}:{event_id}", job.as_str());
            ledger
                .deposit(transaction_id, player, money)
                .map_err(|error| JobError::Ledger(error.to_string()))?;
        }

        let old_level = profile.level;
        let mut level = profile.level;
        let mut xp = profile.xp.saturating_add(xp_gained);
        while level < settings.max_level {
            let needed = xp_to_next(level, settings);
            if xp < needed {
                break;
            }
            xp -= needed;
            level += 1;
        }
        profile.total_xp = profile.total_xp.saturating_add(xp_gained);
        profile.total_money = new_total_money;

        let mut prestige_gained = 0u32;
        if level >= settings.max_level {
            while profile.prestige < settings.max_prestige
                && profile.total_xp
                    >= settings
                        .prestige_xp_required
                        .saturating_mul(u64::from(profile.prestige).saturating_add(1))
            {
                profile.prestige += 1;
                prestige_gained += 1;
            }
            if prestige_gained > 0 {
                level = 1;
                xp = 0;
            }
        }
        profile.level = level;
        profile.xp = xp;

        let award = JobAward {
            player: player.to_string(),
            job,
            actions,
            xp_gained,
            money_paid: money,
            old_level,
            new_level: level,
            prestige: profile.prestige,
            prestige_gained,
            duplicate: false,
        };
        profile.applied.insert(event_id.to_string(), award.clone());
        profile.applied_order.push_back(event_id.to_string());
        while profile.applied_order.len() > settings.event_history {
            if let Some(oldest) = profile.applied_order.pop_front() {
                profile.applied.remove(&oldest);
            }
        }
        Ok(award)
    }
}

/// XP needed to advance from `level` to `level + 1`.
pub fn xp_to_next(level: u32, settings: &JobsSettings) -> u64 {
    let growth = u128::from(settings.level_growth_percent);
    let mut value = u128::from(settings.base_level_xp);
    for _ in 1..level {
        value = value.saturating_mul(growth) / 100;
        if value > u128::from(u64::MAX) {
            return u64::MAX;
        }
    }
    value.min(u128::from(u64::MAX)) as u64
}
