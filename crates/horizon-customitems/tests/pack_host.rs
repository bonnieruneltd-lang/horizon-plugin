mod common;

use common::*;
use horizon_customitems::{
    read_zip_entries, sha1_hex, PackError, PackHost, PackHttpServer, ResourcePackBuilder,
};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Arc;

#[test]
fn host_publishes_atomically_and_offers_the_hash() {
    let dir = tempfile::tempdir().unwrap();
    let mut builder = ResourcePackBuilder::new(pack(), items());
    let host = PackHost::new(dir.path(), pack());
    let manifest = host.publish(&mut builder).unwrap();

    assert_eq!(manifest.pack_format, 15);
    assert_eq!(manifest.sha1, sha1_hex(&host.bytes().unwrap()));
    assert_eq!(manifest.url, "http://127.0.0.1:8123/pack.zip");
    assert_eq!(
        std::fs::read(dir.path().join("pack.zip")).unwrap(),
        host.bytes().unwrap()
    );

    let offer = host.offer().unwrap();
    assert_eq!(offer.hash, manifest.sha1);
    assert_eq!(offer.url, manifest.url);
    assert!(!offer.forced);
    assert_eq!(offer.prompt, "Horizon custom content");
}

#[test]
fn http_server_serves_republished_packs_without_restart() {
    let dir = tempfile::tempdir().unwrap();
    let host = Arc::new(PackHost::new(dir.path(), pack()));
    let mut builder = ResourcePackBuilder::new(pack(), items());
    let first = host.publish(&mut builder).unwrap();
    let mut server = PackHttpServer::spawn_on(Arc::clone(&host), "127.0.0.1:0").unwrap();

    let (status, headers, body) = http_get(&server.url());
    assert_eq!(status, 200);
    assert_eq!(body, host.bytes().unwrap());
    assert_eq!(headers.get("x-pack-sha1").unwrap(), &first.sha1);

    let mut settings = items();
    let mut definition = settings.definitions["horizon:magic_wand"].clone();
    definition.custom_model_data = 2001;
    settings
        .definitions
        .insert("horizon:second_wand".into(), definition);
    let mut second_builder = ResourcePackBuilder::new(pack(), settings);
    let second = host.publish(&mut second_builder).unwrap();
    assert_ne!(first.sha1, second.sha1);

    let (status, headers, body) = http_get(&server.url());
    assert_eq!(status, 200);
    assert_eq!(body, host.bytes().unwrap());
    assert_eq!(headers.get("x-pack-sha1").unwrap(), &second.sha1);
    let entries = read_zip_entries(&body).unwrap();
    assert!(entries.contains_key("assets/horizon/models/item/second_wand.json"));

    server.shutdown();
}

#[test]
fn disabled_publishing_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let mut settings = pack();
    settings.enabled = false;
    let host = PackHost::new(dir.path(), settings);
    let mut builder = ResourcePackBuilder::new(pack(), items());
    assert!(matches!(
        host.publish(&mut builder),
        Err(PackError::Disabled)
    ));
    assert!(host.manifest().is_none());
}

#[test]
fn unknown_paths_return_404() {
    let dir = tempfile::tempdir().unwrap();
    let host = Arc::new(PackHost::new(dir.path(), pack()));
    let mut builder = ResourcePackBuilder::new(pack(), items());
    host.publish(&mut builder).unwrap();
    let server = PackHttpServer::spawn_on(Arc::clone(&host), "127.0.0.1:0").unwrap();
    let addr = server.addr().to_string();
    let mut stream = TcpStream::connect(addr).unwrap();
    stream
        .write_all(b"GET /missing HTTP/1.1\r\nHost: localhost\r\n\r\n")
        .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    assert!(response.starts_with("HTTP/1.1 404"));
}

fn http_get(url: &str) -> (u16, std::collections::BTreeMap<String, String>, Vec<u8>) {
    let addr = url
        .trim_start_matches("http://")
        .trim_end_matches("/pack.zip");
    let mut stream = TcpStream::connect(addr).unwrap();
    stream
        .write_all(b"GET /pack.zip HTTP/1.1\r\nHost: localhost\r\n\r\n")
        .unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).unwrap();
    let split = response
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .expect("headers end");
    let head = String::from_utf8_lossy(&response[..split]);
    let body = response[split + 4..].to_vec();
    let mut lines = head.lines();
    let status = lines
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let headers = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(key, value)| (key.trim().to_ascii_lowercase(), value.trim().to_string()))
        .collect();
    (status, headers, body)
}
