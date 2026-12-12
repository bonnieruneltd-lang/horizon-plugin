use crate::resource::ResourceLocation;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use thiserror::Error;

#[derive(Debug, Clone, PartialEq)]
pub struct Criterion {
    pub trigger: String,
    pub conditions: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Advancement {
    pub id: ResourceLocation,
    pub parent: Option<ResourceLocation>,
    pub display: Option<Value>,
    pub criteria: BTreeMap<String, Criterion>,
    /// Outer list is AND; each inner list is OR. Defaults to one criterion each.
    pub requirements: Vec<Vec<String>>,
}

impl Advancement {
    pub fn parse(id: ResourceLocation, value: &Value) -> Result<Self, AdvancementError> {
        let object = value
            .as_object()
            .ok_or_else(|| AdvancementError::Invalid("advancement must be an object".into()))?;
        let parent = object
            .get("parent")
            .and_then(Value::as_str)
            .map(ResourceLocation::parse)
            .transpose()?;
        let display = object.get("display").cloned();
        let criteria_value = object
            .get("criteria")
            .and_then(Value::as_object)
            .ok_or_else(|| AdvancementError::Invalid("missing criteria".into()))?;
        let mut criteria = BTreeMap::new();
        for (name, criterion) in criteria_value {
            let criterion = criterion
                .as_object()
                .ok_or_else(|| AdvancementError::Invalid(format!("criterion {name}")))?;
            let trigger = criterion
                .get("trigger")
                .and_then(Value::as_str)
                .ok_or_else(|| AdvancementError::Invalid(format!("criterion {name} trigger")))?
                .to_string();
            criteria.insert(
                name.clone(),
                Criterion {
                    trigger,
                    conditions: criterion.get("conditions").cloned().unwrap_or(Value::Null),
                },
            );
        }
        let requirements = match object.get("requirements") {
            Some(value) => {
                let rows = value.as_array().ok_or_else(|| {
                    AdvancementError::Invalid("requirements must be arrays".into())
                })?;
                let mut parsed = Vec::new();
                for row in rows {
                    let names: Vec<String> =
                        row.as_array()
                            .ok_or_else(|| AdvancementError::Invalid("requirement row".into()))?
                            .iter()
                            .map(|value| {
                                value.as_str().map(str::to_string).ok_or_else(|| {
                                    AdvancementError::Invalid("requirement name".into())
                                })
                            })
                            .collect::<Result<_, _>>()?;
                    for name in &names {
                        if !criteria.contains_key(name) {
                            return Err(AdvancementError::Invalid(format!(
                                "requirement names unknown criterion {name}"
                            )));
                        }
                    }
                    parsed.push(names);
                }
                parsed
            }
            None => criteria.keys().map(|name| vec![name.clone()]).collect(),
        };
        Ok(Self {
            id,
            parent,
            display,
            criteria,
            requirements,
        })
    }

    fn requirements_met(&self, done: &BTreeSet<String>) -> bool {
        self.requirements
            .iter()
            .all(|group| group.iter().any(|criterion| done.contains(criterion)))
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GrantResult {
    pub criterion_new: bool,
    pub advancement_completed: bool,
}

#[derive(Debug, Error)]
pub enum AdvancementError {
    #[error("invalid advancement: {0}")]
    Invalid(String),
    #[error("unknown advancement `{0}`")]
    UnknownAdvancement(ResourceLocation),
    #[error("unknown criterion `{0}`")]
    UnknownCriterion(String),
    #[error(transparent)]
    Resource(#[from] crate::resource::ResourceError),
}

#[derive(Debug, Default)]
pub struct AdvancementManager {
    advancements: BTreeMap<ResourceLocation, Advancement>,
    progress: BTreeMap<String, BTreeMap<ResourceLocation, BTreeSet<String>>>,
}

impl AdvancementManager {
    pub fn new(advancements: BTreeMap<ResourceLocation, Advancement>) -> Self {
        Self {
            advancements,
            progress: BTreeMap::new(),
        }
    }

    pub fn advancement(&self, id: &ResourceLocation) -> Option<&Advancement> {
        self.advancements.get(id)
    }

    pub fn completed(&self, player: &str, id: &ResourceLocation) -> bool {
        let Some(advancement) = self.advancements.get(id) else {
            return false;
        };
        let done = self
            .progress
            .get(player)
            .and_then(|entries| entries.get(id));
        done.is_some_and(|done| advancement.requirements_met(done))
    }

    pub fn done_criteria(&self, player: &str, id: &ResourceLocation) -> BTreeSet<String> {
        self.progress
            .get(player)
            .and_then(|entries| entries.get(id))
            .cloned()
            .unwrap_or_default()
    }

    pub fn trigger(
        &mut self,
        player: &str,
        id: &ResourceLocation,
        criterion: &str,
    ) -> Result<GrantResult, AdvancementError> {
        let advancement = self
            .advancements
            .get(id)
            .ok_or_else(|| AdvancementError::UnknownAdvancement(id.clone()))?;
        if !advancement.criteria.contains_key(criterion) {
            return Err(AdvancementError::UnknownCriterion(criterion.to_string()));
        }
        let was_complete = self.completed(player, id);
        let done = self
            .progress
            .entry(player.to_string())
            .or_default()
            .entry(id.clone())
            .or_default();
        let criterion_new = done.insert(criterion.to_string());
        let completed = advancement.requirements_met(done);
        Ok(GrantResult {
            criterion_new,
            advancement_completed: completed && !was_complete,
        })
    }

    /// Grants every criterion whose trigger name matches `trigger`.
    pub fn trigger_event(
        &mut self,
        player: &str,
        id: &ResourceLocation,
        trigger: &str,
    ) -> Result<GrantResult, AdvancementError> {
        let names: Vec<String> = self
            .advancements
            .get(id)
            .ok_or_else(|| AdvancementError::UnknownAdvancement(id.clone()))?
            .criteria
            .iter()
            .filter(|(_, criterion)| criterion.trigger == trigger)
            .map(|(name, _)| name.clone())
            .collect();
        let mut result = GrantResult::default();
        for name in names {
            let grant = self.trigger(player, id, &name)?;
            result.criterion_new |= grant.criterion_new;
            result.advancement_completed |= grant.advancement_completed;
        }
        Ok(result)
    }
}
