#![allow(dead_code)]

use flate2::write::DeflateEncoder;
use flate2::Compression;
use std::io::Write;
use std::path::Path;

pub fn sample_files() -> Vec<(String, Vec<u8>)> {
    vec![
        (
            "pack.mcmeta".into(),
            br#"{"pack":{"pack_format":15,"description":"Fixture"}}"#.to_vec(),
        ),
        (
            "data/demo/functions/main.mcfunction".into(),
            b"# main\nsay hello\nfunction demo:child\nfunction #demo:tick\n$say $(msg)".to_vec(),
        ),
        (
            "data/demo/functions/child.mcfunction".into(),
            b"say child\n".to_vec(),
        ),
        (
            "data/demo/functions/tagged.mcfunction".into(),
            b"say tagged\n".to_vec(),
        ),
        (
            "data/demo/functions/macro.mcfunction".into(),
            b"$say $(msg)\n".to_vec(),
        ),
        (
            "data/demo/tags/functions/tick.json".into(),
            br#"{"values":["demo:tagged", "demo:child"]}"#.to_vec(),
        ),
        (
            "data/demo/loot_tables/chests/simple.json".into(),
            br#"{"type":"minecraft:chest","pools":[{"rolls":1,"entries":[{"type":"minecraft:item","name":"minecraft:emerald","functions":[{"function":"minecraft:set_count","count":2}]}]}]}"#.to_vec(),
        ),
        (
            "data/demo/advancements/story/root.json".into(),
            br#"{"criteria":{"a":{"trigger":"minecraft:inventory_changed"}}}"#.to_vec(),
        ),
        (
            "data/demo/worldgen/density_function/noise.json".into(),
            br#"{"type":"minecraft:noise","noise":"minecraft:overworld"}"#.to_vec(),
        ),
        (
            "data/demo/worldgen/noise_settings/normal.json".into(),
            br#"{"noise":{"min_y":-64,"height":384},"default_block":{"Name":"minecraft:stone"},"default_fluid":{"Name":"minecraft:water"}}"#.to_vec(),
        ),
    ]
}

pub fn write_pack(root: &Path, name: &str, format: u32, files: &[(String, Vec<u8>)]) {
    let dir = root.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    for (path, bytes) in files {
        let path = if path == "pack.mcmeta" {
            dir.join("pack.mcmeta")
        } else {
            dir.join(path)
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        let bytes = if path.ends_with("pack.mcmeta") {
            let text = String::from_utf8_lossy(bytes)
                .replace("\"pack_format\":15", &format!("\"pack_format\":{format}"));
            text.into_bytes()
        } else {
            bytes.clone()
        };
        std::fs::write(path, bytes).unwrap();
    }
}

pub fn zip_of(files: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in files {
        let offset = out.len() as u32;
        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(data).unwrap();
        let compressed = encoder.finish().unwrap();
        let crc = crc32(data);
        let name = name.as_bytes();
        put_u32(&mut out, 0x0403_4b50);
        put_u16(&mut out, 20);
        put_u16(&mut out, 0);
        put_u16(&mut out, 8);
        put_u16(&mut out, 0);
        put_u16(&mut out, 0x0021);
        put_u32(&mut out, crc);
        put_u32(&mut out, compressed.len() as u32);
        put_u32(&mut out, data.len() as u32);
        put_u16(&mut out, name.len() as u16);
        put_u16(&mut out, 0);
        out.extend_from_slice(name);
        out.extend_from_slice(&compressed);

        put_u32(&mut central, 0x0201_4b50);
        put_u16(&mut central, 20);
        put_u16(&mut central, 20);
        put_u16(&mut central, 0);
        put_u16(&mut central, 8);
        put_u16(&mut central, 0);
        put_u16(&mut central, 0x0021);
        put_u32(&mut central, crc);
        put_u32(&mut central, compressed.len() as u32);
        put_u32(&mut central, data.len() as u32);
        put_u16(&mut central, name.len() as u16);
        put_u16(&mut central, 0);
        put_u16(&mut central, 0);
        put_u16(&mut central, 0);
        put_u16(&mut central, 0);
        put_u32(&mut central, 0);
        put_u32(&mut central, offset);
        central.extend_from_slice(name);
    }
    let offset = out.len() as u32;
    let size = central.len() as u32;
    out.extend_from_slice(&central);
    put_u32(&mut out, 0x0605_4b50);
    put_u16(&mut out, 0);
    put_u16(&mut out, 0);
    put_u16(&mut out, files.len() as u16);
    put_u16(&mut out, files.len() as u16);
    put_u32(&mut out, size);
    put_u32(&mut out, offset);
    put_u16(&mut out, 0);
    out
}

fn put_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for byte in data {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}
