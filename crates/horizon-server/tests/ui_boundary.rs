//! Crate-edge assertions (ADR-0001 I0 item 6, in its revised form: the UI crate
//! has landed, so the real edge is asserted).
//!
//! Legal: `horizon-server → horizon-ui` (payloads) and
//! `horizon-server → horizon-core::wire` (the single payload codec).
//! Illegal: `horizon-ui → horizon-server`, and `tokio`/`std::net`/`TcpStream`/
//! `UdpSocket` anywhere in `horizon-ui/src`.

use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

fn manifest(relative: &str) -> toml::Value {
    let path = root().join(relative);
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
    toml::from_str(&text).unwrap_or_else(|error| panic!("parse {}: {error}", path.display()))
}

fn keys(value: &toml::Value, section: &str) -> Vec<String> {
    value
        .get(section)
        .and_then(|section| section.as_table())
        .map(|table| table.keys().cloned().collect())
        .unwrap_or_default()
}

fn rust_sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries =
        std::fs::read_dir(dir).unwrap_or_else(|error| panic!("read {}: {error}", dir.display()));
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_sources(&path, out);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn server_may_depend_on_ui_and_ui_must_not_depend_on_server() {
    let server = manifest("crates/horizon-server/Cargo.toml");
    let server_deps = keys(&server, "dependencies");
    assert!(
        server_deps.iter().any(|key| key == "horizon-ui"),
        "horizon-server must depend on horizon-ui, deps: {server_deps:?}"
    );
    assert!(
        server_deps.iter().any(|key| key == "horizon-core"),
        "the payload codec comes from horizon-core::wire"
    );

    let ui = manifest("crates/horizon-ui/Cargo.toml");
    for section in ["dependencies", "dev-dependencies", "build-dependencies"] {
        assert!(
            !keys(&ui, section).iter().any(|key| key == "horizon-server"),
            "horizon-ui must not depend on horizon-server ({section})"
        );
    }
}

#[test]
fn ui_sources_have_no_socket_or_async_runtime() {
    let mut sources = Vec::new();
    rust_sources(&root().join("crates/horizon-ui/src"), &mut sources);
    assert!(!sources.is_empty(), "expected horizon-ui sources");
    for path in sources {
        let text = std::fs::read_to_string(&path).expect("read UI source");
        for needle in ["tokio", "std::net", "TcpStream", "TcpListener", "UdpSocket"] {
            assert!(
                !text.contains(needle),
                "{} contains {needle:?}: presentation must not own a socket or runtime",
                path.display()
            );
        }
    }
}

#[test]
fn workspace_lists_the_server_and_the_codec_seam_is_public() {
    let root = root();
    let workspace = manifest("Cargo.toml");
    let members: Vec<String> = workspace["workspace"]["members"]
        .as_array()
        .expect("workspace members")
        .iter()
        .filter_map(|member| member.as_str().map(str::to_string))
        .collect();
    assert!(
        members
            .iter()
            .any(|member| member == "crates/horizon-server"),
        "root Cargo.toml must list the server crate: {members:?}"
    );
    let deps = workspace["workspace"]["dependencies"]
        .as_table()
        .expect("workspace dependencies");
    assert!(deps.contains_key("horizon-server"));
    assert!(deps.contains_key("horizon-core"));

    let core_lib = std::fs::read_to_string(root.join("crates/horizon-core/src/lib.rs"))
        .expect("read horizon-core lib");
    assert!(
        core_lib.contains("pub mod wire;"),
        "horizon_core::wire is the public codec seam"
    );
    let net_mod = std::fs::read_to_string(root.join("crates/horizon-server/src/net/mod.rs"))
        .expect("read server net module");
    assert!(
        net_mod.contains("horizon_core::wire"),
        "net must re-export the public codec, not define one"
    );

    let mut server_sources = Vec::new();
    rust_sources(&root.join("crates/horizon-server/src"), &mut server_sources);
    for path in server_sources {
        let text = std::fs::read_to_string(&path).expect("read server source");
        assert!(
            !text.contains("struct VarInt") && !text.contains("struct VarLong"),
            "{} defines a second varint codec; horizon_core::wire is the single source",
            path.display()
        );
    }
}

#[test]
fn socket_reads_stay_inside_net_frame() {
    let mut sources = Vec::new();
    rust_sources(&root().join("crates/horizon-server/src"), &mut sources);
    for path in sources {
        if path.file_name().is_some_and(|name| name == "frame.rs") {
            continue;
        }
        let text = std::fs::read_to_string(&path).expect("read server source");
        for needle in ["read_exact", "write_all", "read_to_end"] {
            assert!(
                !text.contains(needle),
                "{} performs socket IO ({needle}); framing belongs to net::frame",
                path.display()
            );
        }
    }
}

#[test]
fn no_presentation_surface_is_duplicated_in_the_server() {
    let mut sources = Vec::new();
    rust_sources(&root().join("crates/horizon-server/src"), &mut sources);
    for path in sources {
        let text = std::fs::read_to_string(&path).expect("read server source");
        for needle in [
            "MenuWindow",
            "SET_CONTAINER_CONTENT",
            "SYSTEM_CHAT_MESSAGE",
            "TabList",
            "Scoreboard",
            "ResourcePack",
            "BossBar",
        ] {
            assert!(
                !text.contains(needle),
                "{} contains the presentation type {needle}; that belongs to horizon-ui",
                path.display()
            );
        }
    }
}

/// Lead developer's I1 contract: `horizon_ui::proto` owns the protocol-763
/// play-state id table; `net` must not grow a second one.
///
/// Two checks, both cheap and both about the *source*, not about behaviour:
///
/// 1. `net::state` defines the login id table (login framing is the server's)
///    and no `play` id module;
/// 2. any server source that names a play-state id constant (`KEEP_ALIVE`,
///    `DISCONNECT`) in upper case also references `horizon_ui::proto`, i.e. the
///    number is read from the UI crate rather than written down here.
#[test]
fn play_state_packet_ids_come_from_the_ui_crate_only() {
    let state = std::fs::read_to_string(root().join("crates/horizon-server/src/net/state.rs"))
        .expect("read net::state");
    assert!(
        state.contains("pub mod login"),
        "net::state owns the login id table"
    );
    assert!(
        !state.contains("pub mod play"),
        "net::state must not define a play-state id table; horizon_ui::proto owns it"
    );

    let mut sources = Vec::new();
    rust_sources(&root().join("crates/horizon-server/src"), &mut sources);
    for path in sources {
        let text = std::fs::read_to_string(&path).expect("read server source");
        let names_a_play_id = text.contains("KEEP_ALIVE") || text.contains("PLAY_DISCONNECT");
        if names_a_play_id {
            assert!(
                text.contains("horizon_ui::"),
                "{} names a play-state packet id but does not read it from horizon_ui",
                path.display()
            );
        }
    }
}
