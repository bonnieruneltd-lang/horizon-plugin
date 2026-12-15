//! Resource-pack offer safety: hash verification and republish notices.

mod common;

use common::*;
use horizon_core::config::ResourcePackSettings;
use horizon_customitems::PackHost;
use horizon_ui::{PackPrompt, PackRepublish, PackUiError};

fn host(name: &str, settings: ResourcePackSettings) -> (std::path::PathBuf, PackHost) {
    let dir = std::env::temp_dir().join(format!("horizon-ui-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    (dir.clone(), PackHost::new(dir, settings))
}

#[test]
fn a_valid_offer_reports_the_hash_that_is_served() {
    let (dir, host) = host("valid", pack_settings(true));
    let manifest = host.publish_bytes(pack_bytes()).expect("publish");
    assert_eq!(manifest.sha1, pack_hash());

    let prompt = PackPrompt::from_host(&host).expect("offer");
    assert_eq!(prompt.hash, pack_hash());
    assert_eq!(prompt.url, "http://127.0.0.1:8080/pack.zip");
    assert_eq!(prompt.prompt, "Horizon resource pack");
    assert!(!prompt.forced);
    assert!(prompt.auto_download);
    assert!(prompt.to_plain().contains(&pack_hash()));
    assert!(prompt.to_plain().contains("auto-download on"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_hash_mismatch_is_refused_before_it_reaches_a_player() {
    let settings = pack_settings(true);
    let mut offer = horizon_customitems::ResourcePackOffer {
        url: "http://127.0.0.1:8080/pack.zip".to_string(),
        hash: pack_hash(),
        prompt: "Horizon resource pack".to_string(),
        forced: false,
    };
    offer.hash = "b".repeat(40);
    match PackPrompt::from_offer(&offer, &pack_bytes(), &settings) {
        Err(PackUiError::HashMismatch { shown, actual }) => {
            assert_eq!(shown, "b".repeat(40));
            assert_eq!(actual, pack_hash());
        }
        other => panic!("expected HashMismatch, got {other:?}"),
    }

    // Uppercase is normalised, a short or non-hex hash is invalid.
    offer.hash = pack_hash().to_uppercase();
    let normalised = PackPrompt::from_offer(&offer, &pack_bytes(), &settings).expect("uppercase");
    assert_eq!(normalised.hash, pack_hash());
    offer.hash = "abc".to_string();
    assert!(matches!(
        PackPrompt::from_offer(&offer, &pack_bytes(), &settings),
        Err(PackUiError::InvalidHash(_))
    ));
    offer.hash = "z".repeat(40);
    assert!(matches!(
        PackPrompt::from_offer(&offer, &pack_bytes(), &settings),
        Err(PackUiError::InvalidHash(_))
    ));
}

#[test]
fn disabled_packs_unpublished_hosts_and_empty_urls_are_refused() {
    let (dir, unpublished) = host("unpublished", pack_settings(true));
    assert_eq!(
        PackPrompt::from_host(&unpublished).unwrap_err(),
        PackUiError::NotPublished
    );

    let mut settings = pack_settings(true);
    settings.enabled = false;
    let offer = horizon_customitems::ResourcePackOffer {
        url: "http://127.0.0.1:8080/pack.zip".to_string(),
        hash: pack_hash(),
        prompt: "Horizon resource pack".to_string(),
        forced: false,
    };
    assert_eq!(
        PackPrompt::from_offer(&offer, &pack_bytes(), &settings).unwrap_err(),
        PackUiError::Disabled
    );

    let offer = horizon_customitems::ResourcePackOffer {
        url: "  ".to_string(),
        hash: pack_hash(),
        prompt: "Horizon resource pack".to_string(),
        forced: false,
    };
    assert_eq!(
        PackPrompt::from_offer(&offer, &pack_bytes(), &pack_settings(true)).unwrap_err(),
        PackUiError::EmptyUrl
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn republishing_produces_a_new_hash_and_names_both() {
    let (dir, host) = host("republish", pack_settings(true));
    host.publish_bytes(pack_bytes()).expect("publish");
    let first = PackPrompt::from_host(&host).expect("first offer");

    let second_bytes = b"horizon-pack-fixture-v2".to_vec();
    let manifest = host.publish_bytes(second_bytes).expect("republish");
    let second = PackPrompt::from_host(&host).expect("second offer");
    assert_ne!(first.hash, second.hash);
    assert_eq!(second.hash, manifest.sha1);

    let notice = PackRepublish::new(&first.hash, &second.hash);
    assert!(notice.to_plain().contains(&first.hash));
    assert!(notice.to_plain().contains(&second.hash));
    assert!(notice.to_plain().contains("re-accept"));
    assert!(!notice.encode_payload().is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_served_bytes_decide_the_hash_not_the_manifest() {
    // What a republish between the manifest read and the byte read looks like:
    // the offer still advertises pack A while the host would serve pack B.
    let offer = horizon_customitems::ResourcePackOffer {
        url: "http://127.0.0.1:8080/pack.zip".to_string(),
        hash: pack_hash(),
        prompt: "Horizon resource pack".to_string(),
        forced: false,
    };
    let second_bytes = b"horizon-pack-fixture-v2";
    match PackPrompt::from_offer(&offer, second_bytes, &pack_settings(true)) {
        Err(PackUiError::HashMismatch { shown, actual }) => {
            assert_eq!(shown, pack_hash());
            assert_eq!(actual, horizon_customitems::sha1_hex(second_bytes));
        }
        other => panic!("expected HashMismatch, got {other:?}"),
    }
}

#[test]
fn an_admin_prompt_with_markup_is_sent_as_literal_text_with_a_plain_fallback() {
    let offer = horizon_customitems::ResourcePackOffer {
        url: "http://127.0.0.1:8080/pack.zip".to_string(),
        hash: pack_hash(),
        prompt: "<red>Install the pack</red>".to_string(),
        forced: true,
    };
    let prompt =
        PackPrompt::from_offer(&offer, &pack_bytes(), &pack_settings(true)).expect("offer");
    // The prompt is a literal text component: the UI never parses config text as
    // MiniMessage, so it cannot colour or link the player's screen.
    assert!(
        !prompt.prompt_json.contains("\"color\":\"red\""),
        "{}",
        prompt.prompt_json
    );
    assert!(
        prompt.prompt_json.contains("Install the pack"),
        "{}",
        prompt.prompt_json
    );
    assert!(prompt.to_plain().contains("<red>Install the pack</red>"));
    assert!(prompt.to_plain().contains("forced"));
    assert!(!prompt.encode_payload().is_empty());
}
