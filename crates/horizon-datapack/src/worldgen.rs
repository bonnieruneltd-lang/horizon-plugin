use crate::resource::ResourceLocation;
use serde_json::Value;
use std::collections::BTreeMap;
use thiserror::Error;

#[derive(Debug, Clone, PartialEq)]
pub struct DensityFunction {
    pub id: ResourceLocation,
    pub kind: String,
    pub value: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NoiseSettings {
    pub id: ResourceLocation,
    pub value: Value,
}

#[derive(Debug, Default)]
pub struct WorldgenRegistry {
    density_functions: BTreeMap<ResourceLocation, DensityFunction>,
    noise_settings: BTreeMap<ResourceLocation, NoiseSettings>,
    warnings: Vec<String>,
}

impl WorldgenRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn density(&self, id: &ResourceLocation) -> Option<&DensityFunction> {
        self.density_functions.get(id)
    }

    pub fn noise(&self, id: &ResourceLocation) -> Option<&NoiseSettings> {
        self.noise_settings.get(id)
    }

    pub fn density_count(&self) -> usize {
        self.density_functions.len()
    }

    pub fn noise_count(&self) -> usize {
        self.noise_settings.len()
    }

    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    pub fn register_density(
        &mut self,
        id: ResourceLocation,
        value: Value,
    ) -> Result<(), WorldgenError> {
        let object = value
            .as_object()
            .ok_or_else(|| WorldgenError::Invalid("density function must be an object".into()))?;
        let kind = object
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| WorldgenError::Invalid("density function missing type".into()))?;
        if kind.is_empty() {
            return Err(WorldgenError::Invalid("empty density function type".into()));
        }
        self.density_functions.insert(
            id.clone(),
            DensityFunction {
                id,
                kind: kind.strip_prefix("minecraft:").unwrap_or(kind).to_string(),
                value,
            },
        );
        Ok(())
    }

    pub fn register_noise(
        &mut self,
        id: ResourceLocation,
        value: Value,
    ) -> Result<(), WorldgenError> {
        let object = value
            .as_object()
            .ok_or_else(|| WorldgenError::Invalid("noise settings must be an object".into()))?;
        if !object.get("noise").is_some_and(Value::is_object) {
            return Err(WorldgenError::Invalid(
                "noise settings missing noise".into(),
            ));
        }
        if !object.contains_key("default_block") || !object.contains_key("default_fluid") {
            return Err(WorldgenError::Invalid(
                "noise settings missing default_block/default_fluid".into(),
            ));
        }
        self.noise_settings
            .insert(id.clone(), NoiseSettings { id, value });
        Ok(())
    }
}

#[derive(Debug, Error)]
pub enum WorldgenError {
    #[error("invalid worldgen resource: {0}")]
    Invalid(String),
    #[error(transparent)]
    Resource(#[from] crate::resource::ResourceError),
}
