use crate::resource::ResourceLocation;
use serde_json::Value;
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LootTableType {
    Generic,
    Entity,
    Block,
    Chest,
    Fishing,
    Gift,
    AdvancementReward,
}

#[derive(Debug, Clone, PartialEq)]
pub enum NumberProvider {
    Constant(f32),
    Uniform { min: f32, max: f32 },
    Binomial { n: f32, p: f32 },
}

impl NumberProvider {
    pub fn roll(&self, rng: &mut LootRng) -> f32 {
        match self {
            NumberProvider::Constant(value) => *value,
            NumberProvider::Uniform { min, max } => {
                if max <= min {
                    *min
                } else {
                    *min + rng.next_f32() * (max - min)
                }
            }
            NumberProvider::Binomial { n, p } => {
                let mut successes = 0.0;
                for _ in 0..(*n as u32) {
                    if rng.next_f32() < *p {
                        successes += 1.0;
                    }
                }
                successes
            }
        }
    }

    fn constant(value: f32) -> Self {
        NumberProvider::Constant(value)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum LootCondition {
    RandomChance(f32),
    KilledByPlayer,
    Unsupported(String),
}

impl LootCondition {
    fn passes(&self, context: &RollContext, rng: &mut LootRng) -> bool {
        match self {
            LootCondition::RandomChance(chance) => rng.next_f32() < *chance,
            LootCondition::KilledByPlayer => context.killed_by_player,
            LootCondition::Unsupported(_) => true,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum LootFunction {
    SetCount(NumberProvider),
    SetNbt(String),
    SetName(String),
    LootingEnchant { limit: f32 },
    Unsupported(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum LootEntry {
    Item {
        name: String,
        weight: f32,
        quality: f32,
        functions: Vec<LootFunction>,
        conditions: Vec<LootCondition>,
    },
    Empty {
        weight: f32,
    },
    Alternatives(Vec<LootEntry>),
    Group(Vec<LootEntry>),
    Sequence(Vec<LootEntry>),
    Unsupported {
        kind: String,
        weight: f32,
    },
}

impl LootEntry {
    fn weight(&self, luck: f32) -> f32 {
        match self {
            LootEntry::Item {
                weight, quality, ..
            } => (*weight + luck * *quality).max(0.0),
            LootEntry::Empty { weight } => weight.max(0.0),
            LootEntry::Unsupported { weight, .. } => weight.max(0.0),
            LootEntry::Alternatives(_) | LootEntry::Group(_) | LootEntry::Sequence(_) => 1.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct LootPool {
    pub rolls: NumberProvider,
    pub bonus_rolls: NumberProvider,
    pub entries: Vec<LootEntry>,
    pub conditions: Vec<LootCondition>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LootTable {
    pub id: ResourceLocation,
    pub table_type: LootTableType,
    pub pools: Vec<LootPool>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LootStack {
    pub name: String,
    pub count: u32,
    pub nbt: Option<String>,
    pub display_name: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RollContext {
    pub luck: f32,
    pub looting: u32,
    pub killed_by_player: bool,
}

#[derive(Debug, Clone)]
pub struct LootRng {
    state: u64,
}

impl LootRng {
    pub fn new(seed: u64) -> Self {
        Self { state: seed.max(1) }
    }

    pub fn next_u64(&mut self) -> u64 {
        let mut value = self.state;
        value ^= value >> 12;
        value ^= value << 25;
        value ^= value >> 27;
        self.state = value;
        value.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    pub fn next_f32(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32
    }

    pub fn range_i32(&mut self, min: i32, max: i32) -> i32 {
        if max <= min {
            return min;
        }
        let span = (i64::from(max) - i64::from(min) + 1) as u64;
        min + (self.next_u64() % span) as i32
    }
}

impl LootTable {
    pub fn parse(id: ResourceLocation, value: &Value) -> Result<Self, LootError> {
        let object = value
            .as_object()
            .ok_or_else(|| LootError::Invalid("loot table must be an object".into()))?;
        let table_type = match object.get("type").and_then(Value::as_str) {
            Some("minecraft:entity") | Some("entity") => LootTableType::Entity,
            Some("minecraft:block") | Some("block") => LootTableType::Block,
            Some("minecraft:chest") | Some("chest") => LootTableType::Chest,
            Some("minecraft:fishing") | Some("fishing") => LootTableType::Fishing,
            Some("minecraft:gift") | Some("gift") => LootTableType::Gift,
            Some("minecraft:advancement_reward") | Some("advancement_reward") => {
                LootTableType::AdvancementReward
            }
            _ => LootTableType::Generic,
        };
        let mut warnings = Vec::new();
        let pools = object
            .get("pools")
            .and_then(Value::as_array)
            .ok_or_else(|| LootError::Invalid("missing pools".into()))?
            .iter()
            .map(|pool| parse_pool(pool, &mut warnings))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            id,
            table_type,
            pools,
            warnings,
        })
    }
}

fn named_kind(value: &Value, key: &str) -> String {
    let raw = value.get(key).and_then(Value::as_str).unwrap_or("");
    raw.strip_prefix("minecraft:").unwrap_or(raw).to_string()
}

fn entry_kind(value: &Value) -> String {
    named_kind(value, "type")
}

fn parse_pool(value: &Value, warnings: &mut Vec<String>) -> Result<LootPool, LootError> {
    let object = value
        .as_object()
        .ok_or_else(|| LootError::Invalid("pool must be an object".into()))?;
    let rolls = object
        .get("rolls")
        .map(|value| parse_provider(value, warnings))
        .transpose()?
        .unwrap_or(NumberProvider::constant(1.0));
    let bonus_rolls = object
        .get("bonus_rolls")
        .map(|value| parse_provider(value, warnings))
        .transpose()?
        .unwrap_or(NumberProvider::constant(0.0));
    let entries = object
        .get("entries")
        .and_then(Value::as_array)
        .ok_or_else(|| LootError::Invalid("pool missing entries".into()))?
        .iter()
        .map(|entry| parse_entry(entry, warnings))
        .collect::<Result<Vec<_>, _>>()?;
    let conditions = parse_conditions(object.get("conditions"), warnings)?;
    Ok(LootPool {
        rolls,
        bonus_rolls,
        entries,
        conditions,
    })
}

fn parse_provider(value: &Value, warnings: &mut Vec<String>) -> Result<NumberProvider, LootError> {
    if let Some(number) = value.as_f64() {
        return Ok(NumberProvider::Constant(number as f32));
    }
    let object = value
        .as_object()
        .ok_or_else(|| LootError::Invalid("number provider must be a number/object".into()))?;
    let kind = entry_kind(value);
    let number = |key: &str, default: f32| -> f32 {
        object
            .get(key)
            .and_then(Value::as_f64)
            .map_or(default, |value| value as f32)
    };
    match kind.as_str() {
        "uniform" => Ok(NumberProvider::Uniform {
            min: number("min", 0.0),
            max: number("max", 0.0),
        }),
        "binomial" => Ok(NumberProvider::Binomial {
            n: number("n", 0.0),
            p: number("p", 0.0),
        }),
        "constant" => Ok(NumberProvider::Constant(number("value", 0.0))),
        "" if object.contains_key("min") || object.contains_key("max") => {
            Ok(NumberProvider::Uniform {
                min: number("min", 0.0),
                max: number("max", 0.0),
            })
        }
        other => {
            warnings.push(format!("unsupported number provider `{other}`"));
            Ok(NumberProvider::Constant(0.0))
        }
    }
}

fn parse_entry(value: &Value, warnings: &mut Vec<String>) -> Result<LootEntry, LootError> {
    let object = value
        .as_object()
        .ok_or_else(|| LootError::Invalid("entry must be an object".into()))?;
    let kind = entry_kind(value);
    let weight = object.get("weight").and_then(Value::as_f64).unwrap_or(1.0) as f32;
    let conditions = parse_conditions(object.get("conditions"), warnings)?;
    match kind.as_str() {
        "item" => {
            let name = object
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| LootError::Invalid("item entry missing name".into()))?
                .to_string();
            let quality = object.get("quality").and_then(Value::as_f64).unwrap_or(0.0) as f32;
            let functions = object
                .get("functions")
                .and_then(Value::as_array)
                .map(|functions| {
                    functions
                        .iter()
                        .map(|function| parse_function(function, warnings))
                        .collect::<Result<Vec<_>, _>>()
                })
                .transpose()?
                .unwrap_or_default();
            Ok(LootEntry::Item {
                name,
                weight,
                quality,
                functions,
                conditions,
            })
        }
        "empty" => Ok(LootEntry::Empty { weight }),
        "alternatives" | "group" | "sequence" => {
            let children = object
                .get("children")
                .and_then(Value::as_array)
                .ok_or_else(|| LootError::Invalid(format!("{kind} missing children")))?
                .iter()
                .map(|child| parse_entry(child, warnings))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(match kind.as_str() {
                "alternatives" => LootEntry::Alternatives(children),
                "group" => LootEntry::Group(children),
                _ => LootEntry::Sequence(children),
            })
        }
        other => {
            warnings.push(format!("unsupported loot entry `{other}`"));
            Ok(LootEntry::Unsupported {
                kind: other.to_string(),
                weight,
            })
        }
    }
}

fn parse_conditions(
    value: Option<&Value>,
    warnings: &mut Vec<String>,
) -> Result<Vec<LootCondition>, LootError> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let array = value
        .as_array()
        .ok_or_else(|| LootError::Invalid("conditions must be an array".into()))?;
    array
        .iter()
        .map(|condition| {
            let kind = named_kind(condition, "condition");
            Ok(match kind.as_str() {
                "random_chance" => LootCondition::RandomChance(
                    condition
                        .get("chance")
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0) as f32,
                ),
                "killed_by_player" => LootCondition::KilledByPlayer,
                other => {
                    warnings.push(format!("unsupported loot condition `{other}`"));
                    LootCondition::Unsupported(other.to_string())
                }
            })
        })
        .collect()
}

fn parse_function(value: &Value, warnings: &mut Vec<String>) -> Result<LootFunction, LootError> {
    let kind = named_kind(value, "function");
    Ok(match kind.as_str() {
        "set_count" => LootFunction::SetCount(
            value
                .get("count")
                .map(|count| parse_provider(count, warnings))
                .transpose()?
                .unwrap_or(NumberProvider::constant(1.0)),
        ),
        "set_nbt" => LootFunction::SetNbt(
            value
                .get("tag")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
        ),
        "set_name" => LootFunction::SetName(
            value
                .get("name")
                .map(|name| {
                    name.as_str()
                        .map(str::to_string)
                        .unwrap_or_else(|| name.to_string())
                })
                .unwrap_or_default(),
        ),
        "looting_enchant" => LootFunction::LootingEnchant {
            limit: value.get("limit").and_then(Value::as_f64).unwrap_or(1.0) as f32,
        },
        other => {
            warnings.push(format!("unsupported loot function `{other}`"));
            LootFunction::Unsupported(other.to_string())
        }
    })
}

impl LootTable {
    pub fn roll(&self, context: &RollContext, rng: &mut LootRng) -> Vec<LootStack> {
        let mut out = Vec::new();
        for pool in &self.pools {
            if !pool
                .conditions
                .iter()
                .all(|condition| condition.passes(context, rng))
            {
                continue;
            }
            let bonus = pool.bonus_rolls.roll(rng) * context.luck;
            let rolls = (pool.rolls.roll(rng) + bonus).max(0.0) as u32;
            for _ in 0..rolls {
                roll_entry(&pool.entries, context, rng, &mut out);
            }
        }
        out
    }
}

fn roll_entry(
    entries: &[LootEntry],
    context: &RollContext,
    rng: &mut LootRng,
    out: &mut Vec<LootStack>,
) {
    let total: f32 = entries.iter().map(|entry| entry.weight(context.luck)).sum();
    if total <= 0.0 {
        return;
    }
    let mut pick = rng.next_f32() * total;
    let mut chosen = entries.last().expect("non-empty entries");
    for entry in entries {
        let weight = entry.weight(context.luck);
        if pick < weight {
            chosen = entry;
            break;
        }
        pick -= weight;
    }
    match chosen {
        LootEntry::Item {
            name,
            functions,
            conditions,
            ..
        } => {
            if !conditions
                .iter()
                .all(|condition| condition.passes(context, rng))
            {
                return;
            }
            let mut stack = LootStack {
                name: name.clone(),
                count: 1,
                nbt: None,
                display_name: None,
            };
            for function in functions {
                apply_function(function, context, rng, &mut stack);
            }
            if stack.count > 0 {
                out.push(stack);
            }
        }
        LootEntry::Empty { .. } | LootEntry::Unsupported { .. } => {}
        LootEntry::Alternatives(children) => {
            for child in children {
                let before = out.len();
                roll_entry(std::slice::from_ref(child), context, rng, out);
                if out.len() > before {
                    break;
                }
            }
        }
        LootEntry::Group(children) | LootEntry::Sequence(children) => {
            for child in children {
                roll_entry(std::slice::from_ref(child), context, rng, out);
            }
        }
    }
}

fn apply_function(
    function: &LootFunction,
    context: &RollContext,
    rng: &mut LootRng,
    stack: &mut LootStack,
) {
    match function {
        LootFunction::SetCount(provider) => {
            stack.count = provider.roll(rng).max(0.0) as u32;
        }
        LootFunction::SetNbt(tag) => stack.nbt = Some(tag.clone()),
        LootFunction::SetName(name) => stack.display_name = Some(name.clone()),
        LootFunction::LootingEnchant { limit } => {
            if context.looting > 0 {
                let bonus = rng.range_i32(0, (context.looting as f32 * limit) as i32);
                stack.count = stack.count.saturating_add(bonus.max(0) as u32);
            }
        }
        LootFunction::Unsupported(_) => {}
    }
}

#[derive(Debug, Error)]
pub enum LootError {
    #[error("invalid loot table: {0}")]
    Invalid(String),
    #[error(transparent)]
    Resource(#[from] crate::resource::ResourceError),
}
