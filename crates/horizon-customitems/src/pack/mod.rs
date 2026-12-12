//! Deterministic 1.20.1 resource pack generation, SHA-1 manifests and a small
//! HTTP host that serves the current pack without a restart.

mod png;
mod sha1;
mod zip;

use crate::pack::png::placeholder_png;
use crate::pack::sha1::sha1_hex as sha1_digest;
use crate::pack::zip::{read_zip_entries as read_zip, write_zip};
use horizon_core::config::{CustomItemsSettings, ResourcePackSettings};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;
use thiserror::Error;

pub fn sha1_hex(bytes: &[u8]) -> String {
    sha1_digest(bytes)
}

pub fn read_zip_entries(bytes: &[u8]) -> Result<BTreeMap<String, Vec<u8>>, String> {
    read_zip(bytes)
}

#[derive(Debug, Error)]
pub enum PackError {
    #[error("resource pack is disabled by config")]
    Disabled,
    #[error("pack i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("pack json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("pack zip error: {0}")]
    Zip(String),
    #[error("pack server error: {0}")]
    Server(String),
    #[error("no pack has been published yet")]
    NotPublished,
}

/// Builds a deterministic pack from the `[phase3]` config. Entries are sorted
/// by path and stored uncompressed with a fixed timestamp, so identical config
/// produces identical bytes and SHA-1.
pub struct ResourcePackBuilder {
    settings: ResourcePackSettings,
    items: CustomItemsSettings,
    entries: BTreeMap<String, Vec<u8>>,
}

impl ResourcePackBuilder {
    pub fn new(settings: ResourcePackSettings, items: CustomItemsSettings) -> Self {
        Self {
            settings,
            items,
            entries: BTreeMap::new(),
        }
    }

    pub fn build(&mut self) -> Vec<u8> {
        self.entries.clear();
        self.add_meta();
        self.add_items();
        self.add_blocks();
        self.add_armour();
        self.add_emotes();
        write_zip(&self.entries)
    }

    pub fn entries(&self) -> &BTreeMap<String, Vec<u8>> {
        &self.entries
    }

    pub fn settings(&self) -> &ResourcePackSettings {
        &self.settings
    }

    fn insert(&mut self, path: String, data: Vec<u8>) {
        self.entries.insert(path, data);
    }

    fn add_meta(&mut self) {
        let meta = json!({
            "pack": {
                "pack_format": self.settings.pack_format,
                "description": self.settings.description,
            }
        });
        self.insert(
            "pack.mcmeta".to_string(),
            serde_json::to_vec_pretty(&meta).expect("meta serialises"),
        );
        self.insert("pack.png".to_string(), placeholder_png(85, 85, 255, 255));
    }

    fn add_items(&mut self) {
        let mut overrides: BTreeMap<(String, String), Vec<serde_json::Value>> = BTreeMap::new();
        let definitions = self.items.definitions.clone();
        for (id, definition) in &definitions {
            let name = resource_name(id);
            let model_id = format!("horizon:item/{name}");
            let model = json!({
                "parent": "minecraft:item/generated",
                "textures": { "layer0": model_id }
            });
            self.insert(
                model_path(&model_id),
                serde_json::to_vec_pretty(&model).expect("model serialises"),
            );
            self.insert(texture_path(&model_id), placeholder_png(200, 60, 60, 255));

            let (base_namespace, base_path) = split_resource(&definition.base_item);
            overrides
                .entry((base_namespace, base_path))
                .or_default()
                .push(json!({
                    "predicate": { "custom_model_data": definition.custom_model_data },
                    "model": model_id,
                }));
        }
        for ((namespace, path), entries) in overrides {
            let model = json!({
                "parent": "minecraft:item/generated",
                "textures": { "layer0": format!("{namespace}:item/{path}") },
                "overrides": entries,
            });
            let key = format!("assets/{namespace}/models/item/{path}.json");
            self.insert(
                key,
                serde_json::to_vec_pretty(&model).expect("override model serialises"),
            );
        }
    }
}

impl ResourcePackBuilder {
    fn add_blocks(&mut self) {
        if self.settings.blocks.is_empty() {
            return;
        }
        const INSTRUMENTS: [&str; 23] = [
            "harp",
            "basedrum",
            "snare",
            "hat",
            "bass",
            "flute",
            "bell",
            "guitar",
            "chime",
            "xylophone",
            "iron_xylophone",
            "cow_bell",
            "didgeridoo",
            "bit",
            "banjo",
            "pling",
            "zombie",
            "skeleton",
            "creeper",
            "dragon",
            "wither_skeleton",
            "piglin",
            "custom_head",
        ];
        let mut variants = serde_json::Map::new();
        // Keep every vanilla note-block state renderable, then override the
        // states assigned to custom blocks.
        for instrument in INSTRUMENTS {
            for note in 0..=24 {
                for powered in ["false", "true"] {
                    variants.insert(
                        format!("instrument={instrument},note={note},powered={powered}"),
                        json!({ "model": "minecraft:block/note_block" }),
                    );
                }
            }
        }
        let blocks = self.settings.blocks.clone();
        for block in blocks.values() {
            let model = block.model.clone();
            for powered in ["false", "true"] {
                variants.insert(
                    format!(
                        "instrument={},note={},powered={powered}",
                        block.instrument, block.note
                    ),
                    json!({ "model": model }),
                );
            }
            let block_model = json!({
                "parent": "minecraft:block/cube_all",
                "textures": { "all": block.texture }
            });
            self.insert(
                model_path(&block.model),
                serde_json::to_vec_pretty(&block_model).expect("block model serialises"),
            );
            self.insert(
                texture_path(&block.texture),
                placeholder_png(180, 40, 40, 255),
            );
        }
        let blockstates = json!({ "variants": variants });
        self.insert(
            "assets/minecraft/blockstates/note_block.json".to_string(),
            serde_json::to_vec_pretty(&blockstates).expect("blockstates serialise"),
        );
    }

    fn add_armour(&mut self) {
        if !self.settings.include_armour {
            return;
        }
        let armour_entries = self.settings.armour.clone();
        for armour in armour_entries.values() {
            let model = json!({
                "parent": "minecraft:item/generated",
                "textures": { "layer0": armour.texture }
            });
            self.insert(
                model_path(&armour.model),
                serde_json::to_vec_pretty(&model).expect("armour model serialises"),
            );
            self.insert(
                texture_path(&armour.texture),
                placeholder_png(90, 200, 255, 255),
            );
            self.insert(
                format!(
                    "assets/minecraft/textures/models/armor/{}.png",
                    armour.layer_1
                ),
                placeholder_png(90, 200, 255, 255),
            );
            if let Some(layer_2) = &armour.layer_2 {
                self.insert(
                    format!("assets/minecraft/textures/models/armor/{layer_2}.png"),
                    placeholder_png(90, 200, 255, 255),
                );
            }
        }
    }

    fn add_emotes(&mut self) {
        if !self.settings.include_emotes {
            return;
        }
        let emotes = self.settings.emotes.clone();
        for (name, emote) in &emotes {
            let animation = json!({
                "id": emote.animation,
                "loop": true,
                "emote": name,
            });
            self.insert(
                asset_path(&emote.animation, "emotes", "json"),
                serde_json::to_vec_pretty(&animation).expect("emote serialises"),
            );
            let model = json!({
                "parent": "minecraft:item/generated",
                "textures": { "layer0": emote.texture }
            });
            self.insert(
                model_path(&emote.model),
                serde_json::to_vec_pretty(&model).expect("emote model serialises"),
            );
            self.insert(
                texture_path(&emote.texture),
                placeholder_png(255, 200, 40, 255),
            );
        }
    }
}

fn split_resource(id: &str) -> (String, String) {
    match id.split_once(':') {
        Some((namespace, path)) => (namespace.to_string(), path.to_string()),
        None => ("minecraft".to_string(), id.to_string()),
    }
}

fn resource_name(id: &str) -> String {
    id.rsplit(':').next().unwrap_or(id).replace(['/', '.'], "_")
}

fn model_path(id: &str) -> String {
    let (namespace, path) = split_resource(id);
    if let Some(rest) = path.strip_prefix("item/") {
        format!("assets/{namespace}/models/item/{rest}.json")
    } else if let Some(rest) = path.strip_prefix("block/") {
        format!("assets/{namespace}/models/block/{rest}.json")
    } else {
        format!("assets/{namespace}/models/{path}.json")
    }
}

fn texture_path(id: &str) -> String {
    let (namespace, path) = split_resource(id);
    if let Some(rest) = path.strip_prefix("item/") {
        format!("assets/{namespace}/textures/item/{rest}.png")
    } else if let Some(rest) = path.strip_prefix("block/") {
        format!("assets/{namespace}/textures/block/{rest}.png")
    } else if let Some(rest) = path.strip_prefix("emotes/") {
        format!("assets/{namespace}/textures/emotes/{rest}.png")
    } else {
        format!("assets/{namespace}/textures/{path}.png")
    }
}

fn asset_path(id: &str, folder: &str, extension: &str) -> String {
    let (namespace, path) = split_resource(id);
    let rest = path.strip_prefix(&format!("{folder}/")).unwrap_or(&path);
    format!("assets/{namespace}/{folder}/{rest}.{extension}")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackManifest {
    pub sha1: String,
    pub size: u64,
    pub url: String,
    pub pack_format: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourcePackOffer {
    pub url: String,
    pub hash: String,
    pub prompt: String,
    pub forced: bool,
}

#[derive(Clone)]
struct CurrentPack {
    bytes: Vec<u8>,
    manifest: PackManifest,
}

/// Owns the current pack bytes and manifest. Publishing replaces them
/// atomically; a running HTTP server reads the current value per request, so a
/// republish is visible without restarting anything.
pub struct PackHost {
    dir: PathBuf,
    settings: ResourcePackSettings,
    current: Arc<RwLock<Option<CurrentPack>>>,
}

impl PackHost {
    pub fn new(dir: impl Into<PathBuf>, settings: ResourcePackSettings) -> Self {
        Self {
            dir: dir.into(),
            settings,
            current: Arc::new(RwLock::new(None)),
        }
    }

    pub fn settings(&self) -> &ResourcePackSettings {
        &self.settings
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn publish(&self, builder: &mut ResourcePackBuilder) -> Result<PackManifest, PackError> {
        if !self.settings.enabled {
            return Err(PackError::Disabled);
        }
        let bytes = builder.build();
        self.publish_bytes(bytes)
    }

    pub fn publish_bytes(&self, bytes: Vec<u8>) -> Result<PackManifest, PackError> {
        if !self.settings.enabled {
            return Err(PackError::Disabled);
        }
        std::fs::create_dir_all(&self.dir)?;
        let path = self.dir.join("pack.zip");
        horizon_persistence::atomic_write(&path, &bytes)?;
        let url = format!("{}/pack.zip", self.settings.base_url.trim_end_matches('/'));
        let manifest = PackManifest {
            sha1: sha1_hex(&bytes),
            size: bytes.len() as u64,
            url,
            pack_format: self.settings.pack_format,
        };
        *self.current.write().expect("pack host lock poisoned") = Some(CurrentPack {
            bytes,
            manifest: manifest.clone(),
        });
        Ok(manifest)
    }

    pub fn manifest(&self) -> Option<PackManifest> {
        self.current
            .read()
            .expect("pack host lock poisoned")
            .as_ref()
            .map(|current| current.manifest.clone())
    }

    pub fn bytes(&self) -> Option<Vec<u8>> {
        self.current
            .read()
            .expect("pack host lock poisoned")
            .as_ref()
            .map(|current| current.bytes.clone())
    }

    pub fn offer(&self) -> Option<ResourcePackOffer> {
        self.manifest().map(|manifest| ResourcePackOffer {
            url: manifest.url,
            hash: manifest.sha1,
            prompt: self.settings.description.clone(),
            forced: false,
        })
    }
}

pub struct PackHttpServer {
    addr: SocketAddr,
    shutdown: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl PackHttpServer {
    pub fn spawn(host: Arc<PackHost>) -> Result<Self, PackError> {
        let addr = format!("{}:{}", host.settings.host, host.settings.port);
        Self::spawn_on(host, &addr)
    }

    pub fn spawn_on(host: Arc<PackHost>, addr: &str) -> Result<Self, PackError> {
        let listener =
            TcpListener::bind(addr).map_err(|error| PackError::Server(error.to_string()))?;
        listener
            .set_nonblocking(true)
            .map_err(|error| PackError::Server(error.to_string()))?;
        let addr = listener
            .local_addr()
            .map_err(|error| PackError::Server(error.to_string()))?;
        let shutdown = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&shutdown);
        let handle = std::thread::spawn(move || {
            while !flag.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = handle_connection(&host, &mut stream);
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    Err(_) => break,
                }
            }
        });
        Ok(Self {
            addr,
            shutdown,
            handle: Some(handle),
        })
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn url(&self) -> String {
        format!("http://{}/pack.zip", self.addr)
    }

    pub fn shutdown(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for PackHttpServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn handle_connection(host: &PackHost, stream: &mut TcpStream) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_millis(500)))?;
    let mut request = [0u8; 2048];
    let read = stream.read(&mut request)?;
    let request = String::from_utf8_lossy(&request[..read]);
    let path = request
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .unwrap_or("/");
    let (status, body, hash) = if path == "/pack.zip" {
        match (host.bytes(), host.manifest()) {
            (Some(bytes), Some(manifest)) => ("200 OK", bytes, Some(manifest.sha1)),
            _ => ("404 Not Found", Vec::new(), None),
        }
    } else {
        ("404 Not Found", Vec::new(), None)
    };
    let mut response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/zip\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    if let Some(hash) = hash {
        response.push_str(&format!("ETag: \"{hash}\"\r\nX-Pack-SHA1: {hash}\r\n"));
    }
    response.push_str("\r\n");
    stream.write_all(response.as_bytes())?;
    stream.write_all(&body)?;
    Ok(())
}
