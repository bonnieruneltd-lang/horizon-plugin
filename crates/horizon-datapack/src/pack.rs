use crate::advancement::Advancement;
use crate::function::Function;
use crate::loot::LootTable;
use crate::resource::ResourceLocation;
use crate::worldgen::WorldgenRegistry;
use crate::zip;
use horizon_core::config::Datapacks;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use thiserror::Error;

pub const PACK_FORMAT: u32 = 15;

#[derive(Debug, Clone, PartialEq)]
pub struct PackMetadata {
    pub pack_format: u32,
    pub description: Value,
}

#[derive(Debug, Clone, Default)]
pub struct Datapack {
    pub name: String,
    pub metadata: Option<PackMetadata>,
    pub functions: BTreeMap<ResourceLocation, Function>,
    pub function_tags: BTreeMap<ResourceLocation, Vec<String>>,
    pub loot_tables: BTreeMap<ResourceLocation, LootTable>,
    pub advancements: BTreeMap<ResourceLocation, Advancement>,
    pub density_functions: BTreeMap<ResourceLocation, Value>,
    pub noise_settings: BTreeMap<ResourceLocation, Value>,
    pub warnings: Vec<String>,
}

impl Datapack {
    pub fn load_directory(path: &Path) -> Result<Self, DatapackError> {
        let mut entries = BTreeMap::new();
        if !path.join("pack.mcmeta").exists() {
            return Err(DatapackError::MissingManifest(path.to_path_buf()));
        }
        collect_directory(path, path, &mut entries)?;
        Self::from_entries(
            path.file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("datapack")
                .to_string(),
            entries,
        )
    }

    pub fn load_zip(path: &Path) -> Result<Self, DatapackError> {
        let entries = zip::read_zip(path)?;
        Self::from_entries(
            path.file_stem()
                .and_then(|name| name.to_str())
                .unwrap_or("datapack")
                .to_string(),
            entries,
        )
    }

    pub fn from_entries(
        name: String,
        entries: BTreeMap<String, Vec<u8>>,
    ) -> Result<Self, DatapackError> {
        let manifest = entries
            .get("pack.mcmeta")
            .ok_or_else(|| DatapackError::MissingManifest(PathBuf::from(&name)))?;
        let metadata = parse_metadata(manifest)?;
        if metadata.pack_format != PACK_FORMAT {
            return Err(DatapackError::UnsupportedPackFormat {
                name: name.clone(),
                found: metadata.pack_format,
            });
        }
        let mut pack = Self {
            name,
            metadata: Some(metadata),
            ..Self::default()
        };
        for (relative, bytes) in entries {
            let Some(rest) = relative.strip_prefix("data/") else {
                continue;
            };
            pack.load_resource(rest, &bytes)?;
        }
        Ok(pack)
    }

    fn load_resource(&mut self, relative: &str, bytes: &[u8]) -> Result<(), DatapackError> {
        let Some((namespace, path)) = relative.split_once('/') else {
            return Ok(());
        };
        if path.is_empty() || namespace.is_empty() {
            return Ok(());
        }
        if let Some(path) = path.strip_prefix("functions/") {
            if let Some(path) = path.strip_suffix(".mcfunction") {
                let id = resource(namespace, path)?;
                let text = std::str::from_utf8(bytes)
                    .map_err(|_| DatapackError::InvalidResource(relative.to_string()))?;
                let function = Function::parse(id.clone(), text)?;
                self.functions.insert(id, function);
            }
        } else if let Some(path) = path.strip_prefix("tags/functions/") {
            if let Some(path) = path.strip_suffix(".json") {
                let id = resource(namespace, path)?;
                let value: Value = serde_json::from_slice(bytes)?;
                let values = value
                    .get("values")
                    .and_then(Value::as_array)
                    .ok_or_else(|| DatapackError::InvalidResource(relative.to_string()))?;
                let mut parsed = Vec::new();
                for value in values {
                    let string = value
                        .as_str()
                        .ok_or_else(|| DatapackError::InvalidResource(relative.to_string()))?;
                    parsed.push(string.to_string());
                }
                self.function_tags.insert(id, parsed);
            }
        } else if let Some(path) = path.strip_prefix("loot_tables/") {
            if let Some(path) = path.strip_suffix(".json") {
                let id = resource(namespace, path)?;
                let value: Value = serde_json::from_slice(bytes)?;
                let table = LootTable::parse(id.clone(), &value)?;
                self.warnings.extend(table.warnings.clone());
                self.loot_tables.insert(id, table);
            }
        } else if let Some(path) = path.strip_prefix("advancements/") {
            if let Some(path) = path.strip_suffix(".json") {
                let id = resource(namespace, path)?;
                let value: Value = serde_json::from_slice(bytes)?;
                self.advancements
                    .insert(id.clone(), Advancement::parse(id, &value)?);
            }
        } else if let Some(path) = path.strip_prefix("worldgen/density_function/") {
            if let Some(path) = path.strip_suffix(".json") {
                let id = resource(namespace, path)?;
                let value: Value = serde_json::from_slice(bytes)?;
                self.density_functions.insert(id, value);
            }
        } else if let Some(path) = path.strip_prefix("worldgen/noise_settings/") {
            if let Some(path) = path.strip_suffix(".json") {
                let id = resource(namespace, path)?;
                let value: Value = serde_json::from_slice(bytes)?;
                self.noise_settings.insert(id, value);
            }
        }
        Ok(())
    }
}

fn resource(namespace: &str, path: &str) -> Result<ResourceLocation, DatapackError> {
    ResourceLocation::parse(&format!("{namespace}:{path}")).map_err(DatapackError::Resource)
}

fn parse_metadata(bytes: &[u8]) -> Result<PackMetadata, DatapackError> {
    let value: Value = serde_json::from_slice(bytes)?;
    let pack = value
        .get("pack")
        .and_then(Value::as_object)
        .ok_or_else(|| DatapackError::InvalidResource("pack.mcmeta".into()))?;
    let pack_format = pack
        .get("pack_format")
        .and_then(Value::as_u64)
        .ok_or_else(|| DatapackError::InvalidResource("pack.mcmeta pack_format".into()))?
        as u32;
    Ok(PackMetadata {
        pack_format,
        description: pack.get("description").cloned().unwrap_or(Value::Null),
    })
}

fn collect_directory(
    root: &Path,
    directory: &Path,
    out: &mut BTreeMap<String, Vec<u8>>,
) -> Result<(), DatapackError> {
    let mut entries: Vec<_> = std::fs::read_dir(directory)?.collect::<Result<_, _>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        if path.is_dir() {
            collect_directory(root, &path, out)?;
        } else if path.is_file() {
            let relative = path
                .strip_prefix(root)
                .map_err(|_| DatapackError::InvalidResource(path.display().to_string()))?
                .to_string_lossy()
                .replace('\\', "/");
            out.insert(relative, std::fs::read(&path)?);
        }
    }
    Ok(())
}

#[derive(Debug, Default)]
pub struct DatapackRegistry {
    pub packs: Vec<Datapack>,
    pub functions: BTreeMap<ResourceLocation, Function>,
    pub function_tags: BTreeMap<ResourceLocation, Vec<String>>,
    pub loot_tables: BTreeMap<ResourceLocation, LootTable>,
    pub advancements: BTreeMap<ResourceLocation, Advancement>,
    pub worldgen: WorldgenRegistry,
    pub warnings: Vec<String>,
}

impl DatapackRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn load(settings: &Datapacks) -> Result<Self, DatapackError> {
        if !settings.enabled {
            return Ok(Self::new());
        }
        let mut packs = Vec::new();
        for directory in &settings.directories {
            load_packs(Path::new(directory), &mut packs)?;
        }
        Self::from_packs(packs)
    }

    pub fn load_root(path: &Path) -> Result<Self, DatapackError> {
        let mut packs = Vec::new();
        load_packs(path, &mut packs)?;
        Self::from_packs(packs)
    }

    pub fn from_packs(packs: Vec<Datapack>) -> Result<Self, DatapackError> {
        let mut registry = Self::new();
        for pack in packs {
            registry.warnings.extend(pack.warnings.clone());
            registry
                .functions
                .extend(pack.functions.iter().map(|(id, f)| (id.clone(), f.clone())));
            registry.function_tags.extend(
                pack.function_tags
                    .iter()
                    .map(|(id, values)| (id.clone(), values.clone())),
            );
            registry.loot_tables.extend(
                pack.loot_tables
                    .iter()
                    .map(|(id, t)| (id.clone(), t.clone())),
            );
            registry.advancements.extend(
                pack.advancements
                    .iter()
                    .map(|(id, a)| (id.clone(), a.clone())),
            );
            for (id, value) in &pack.density_functions {
                registry
                    .worldgen
                    .register_density(id.clone(), value.clone())?;
            }
            for (id, value) in &pack.noise_settings {
                registry
                    .worldgen
                    .register_noise(id.clone(), value.clone())?;
            }
            registry.packs.push(pack);
        }
        Ok(registry)
    }

    pub fn function(&self, id: &ResourceLocation) -> Option<&Function> {
        self.functions.get(id)
    }

    pub fn loot_table(&self, id: &ResourceLocation) -> Option<&LootTable> {
        self.loot_tables.get(id)
    }

    pub fn advancement(&self, id: &ResourceLocation) -> Option<&Advancement> {
        self.advancements.get(id)
    }
}

fn load_packs(path: &Path, out: &mut Vec<Datapack>) -> Result<(), DatapackError> {
    if !path.exists() {
        return Ok(());
    }
    if path.join("pack.mcmeta").is_file() {
        out.push(Datapack::load_directory(path)?);
        return Ok(());
    }
    let mut entries: Vec<_> = std::fs::read_dir(path)?.collect::<Result<_, _>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let child = entry.path();
        if child.is_dir() {
            if child.join("pack.mcmeta").is_file() {
                out.push(Datapack::load_directory(&child)?);
            }
        } else if child
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("zip"))
        {
            out.push(Datapack::load_zip(&child)?);
        }
    }
    Ok(())
}

#[derive(Debug, Error)]
pub enum DatapackError {
    #[error("datapack i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("datapack zip error: {0}")]
    Zip(#[from] zip::ZipError),
    #[error("datapack json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("datapack `{0}` is missing pack.mcmeta")]
    MissingManifest(PathBuf),
    #[error("datapack `{name}` has pack_format {found}, expected {expected}", expected = PACK_FORMAT)]
    UnsupportedPackFormat { name: String, found: u32 },
    #[error("invalid datapack resource `{0}`")]
    InvalidResource(String),
    #[error(transparent)]
    Function(#[from] crate::function::FunctionError),
    #[error(transparent)]
    Advancement(#[from] crate::advancement::AdvancementError),
    #[error(transparent)]
    Loot(#[from] crate::loot::LootError),
    #[error(transparent)]
    Worldgen(#[from] crate::worldgen::WorldgenError),
    #[error(transparent)]
    Resource(#[from] crate::resource::ResourceError),
}
