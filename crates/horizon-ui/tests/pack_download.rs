//! Resource-pack download UX: serverbound responses, acceptance state and
//! republish invalidation.

mod common;

use common::*;
use horizon_customitems::{sha1_hex, ResourcePackOffer};
use horizon_ui::{
    serverbound, PackPrompt, PackRepublish, PackResponse, PackResponseStatus, PackSession,
    PackStatus, ProtoError,
};

fn offer() -> ResourcePackOffer {
    ResourcePackOffer {
        url: "http://127.0.0.1:8080/pack.zip".to_string(),
        hash: pack_hash(),
        prompt: "Horizon resource pack".to_string(),
        forced: false,
    }
}

fn prompt() -> PackPrompt {
    PackPrompt::from_offer(&offer(), &pack_bytes(), &pack_settings(true)).expect("prompt")
}

#[test]
fn serverbound_pack_response_id_is_0x24_in_763() {
    assert_eq!(serverbound::RESOURCE_PACK_RESPONSE, 0x24);
}

#[test]
fn response_payloads_match_fixtures_and_round_trip() {
    let cases = [
        (
            PackResponseStatus::SuccessfullyLoaded,
            "pack_response_loaded",
        ),
        (PackResponseStatus::Declined, "pack_response_declined"),
        (
            PackResponseStatus::FailedDownload,
            "pack_response_failed_download",
        ),
        (PackResponseStatus::Accepted, "pack_response_accepted"),
    ];
    for (status, fixture_name) in cases {
        let response = PackResponse::new(status);
        let payload = response.encode_payload();
        assert_eq!(
            encode_hex(&payload),
            encode_hex(&fixture(fixture_name)),
            "status {status:?}"
        );
        assert_eq!(PackResponse::decode_payload(&payload), Ok(response));
        assert_eq!(PackResponseStatus::from_id(status.id()), Some(status));
    }
}

#[test]
fn unknown_statuses_and_trailing_bytes_are_rejected() {
    for id in [4, 5, -1, 100] {
        let payload = if id >= 0 {
            vec![id as u8]
        } else {
            let mut writer = horizon_ui::PayloadWriter::new();
            writer.var_int(id);
            writer.into_vec()
        };
        assert_eq!(
            PackResponse::decode_payload(&payload),
            Err(ProtoError::UnknownPackStatus(id))
        );
    }
    assert_eq!(
        PackResponse::decode_payload(&[]),
        Err(ProtoError::Truncated)
    );
    assert_eq!(
        PackResponse::decode_payload(&[0, 0]),
        Err(ProtoError::TrailingBytes)
    );
}

#[test]
fn acceptance_flow_tracks_the_hash_and_is_sticky_once_loaded() {
    let prompt = prompt();
    let mut session = prompt.session();
    assert_eq!(session.hash, pack_hash());
    assert_eq!(session.status, PackStatus::Offered);
    assert!(!session.is_ready());

    assert_eq!(
        session.apply(PackResponseStatus::Accepted),
        PackStatus::Accepted
    );
    assert_eq!(
        session.apply(PackResponseStatus::SuccessfullyLoaded),
        PackStatus::Downloaded
    );
    assert!(session.is_ready());

    // A late decline cannot unload a pack the client already applied.
    assert_eq!(
        session.apply(PackResponseStatus::Declined),
        PackStatus::Downloaded
    );
    assert!(session.player_notice().is_none());
    assert!(session.status_line().to_plain().contains("downloaded"));
    assert!(session.status_line().to_plain().contains(&pack_hash()));
}

#[test]
fn decline_and_failure_produce_plain_notices() {
    let prompt = prompt();

    let mut declined = prompt.session();
    declined.apply(PackResponseStatus::Declined);
    assert!(declined.status.is_problem());
    let notice = declined.player_notice().expect("notice");
    assert!(notice.to_plain().contains("declined"));
    assert!(!notice.has_interaction_event());
    assert!(!notice.encode_payload().is_empty());
    assert!(declined.status_line().to_plain().contains("declined"));

    let mut failed = prompt.session();
    failed.apply(PackResponseStatus::FailedDownload);
    let notice = failed.player_notice().expect("notice");
    assert!(notice.to_plain().contains("download failed"));
    assert!(!notice.encode_payload().is_empty());
    assert!(failed.status_line().to_plain().contains("failed_download"));

    let mut accepted = prompt.session();
    accepted.apply(PackResponseStatus::Accepted);
    assert!(accepted.player_notice().is_none());
}

#[test]
fn forced_decline_is_reported_only_for_the_current_hash() {
    let mut forced_offer = offer();
    forced_offer.forced = true;
    let forced =
        PackPrompt::from_offer(&forced_offer, &pack_bytes(), &pack_settings(true)).expect("prompt");
    assert!(forced.forced);

    let mut session = forced.session();
    session.apply(PackResponseStatus::Declined);
    assert!(session.declined_forced(&forced));

    let second_bytes = b"horizon-pack-fixture-v2".to_vec();
    let mut second_offer = forced_offer.clone();
    second_offer.hash = sha1_hex(&second_bytes);
    let second = PackPrompt::from_offer(&second_offer, &second_bytes, &pack_settings(true))
        .expect("second prompt");
    // The old session's decline does not apply to the new pack.
    assert!(session.needs_offer(&second));
    assert!(!session.declined_forced(&second));
}

#[test]
fn republish_invalidates_acceptance_and_resets_on_reoffer() {
    let first = prompt();
    let mut session = first.session();
    session.apply(PackResponseStatus::Accepted);
    session.apply(PackResponseStatus::SuccessfullyLoaded);
    assert!(session.is_ready());
    assert!(!session.needs_offer(&first));

    let second_bytes = b"horizon-pack-fixture-v2".to_vec();
    let mut second_offer = offer();
    second_offer.hash = sha1_hex(&second_bytes);
    let second = PackPrompt::from_offer(&second_offer, &second_bytes, &pack_settings(true))
        .expect("second prompt");
    assert_ne!(first.hash, second.hash);
    assert!(session.needs_offer(&second));

    let reset = PackSession::offer(&second);
    assert_eq!(reset.hash, second.hash);
    assert_eq!(reset.status, PackStatus::Offered);
    assert!(!reset.is_ready());
}

#[test]
fn every_status_line_is_plain_and_non_empty() {
    let prompt = prompt();
    let session = prompt.session();
    assert!(session.status_line().to_plain().contains("offered"));

    for response in [
        PackResponseStatus::Accepted,
        PackResponseStatus::SuccessfullyLoaded,
        PackResponseStatus::Declined,
        PackResponseStatus::FailedDownload,
    ] {
        let mut step = prompt.session();
        step.apply(response);
        let line = step.status_line();
        assert!(!line.to_plain().trim().is_empty());
        assert!(line.to_plain().contains(&pack_hash()));
        assert!(!line.has_interaction_event());
        assert!(!line.encode_payload().is_empty());
    }
}

#[test]
fn every_response_is_reachable_and_only_a_loaded_pack_is_ready() {
    let prompt = prompt();
    let responses = [
        PackResponseStatus::Accepted,
        PackResponseStatus::SuccessfullyLoaded,
        PackResponseStatus::Declined,
        PackResponseStatus::FailedDownload,
    ];
    let states = [
        PackStatus::Offered,
        PackStatus::Accepted,
        PackStatus::Downloaded,
        PackStatus::Declined,
        PackStatus::Failed,
    ];
    for state in states {
        for response in responses {
            let mut session = prompt.session();
            session.status = state;
            // SuccessfullyLoaded is sticky for the *other* responses: a late
            // decline or failure cannot unload a pack the client applied.
            let expected = if state == PackStatus::Downloaded
                && response != PackResponseStatus::SuccessfullyLoaded
            {
                PackStatus::Downloaded
            } else {
                match response {
                    PackResponseStatus::SuccessfullyLoaded => PackStatus::Downloaded,
                    PackResponseStatus::Declined => PackStatus::Declined,
                    PackResponseStatus::FailedDownload => PackStatus::Failed,
                    PackResponseStatus::Accepted => PackStatus::Accepted,
                }
            };
            assert_eq!(
                session.apply(response),
                expected,
                "{state:?} + {response:?}"
            );
            assert_eq!(session.status, expected);
            assert_eq!(
                session.is_ready(),
                expected.is_ready(),
                "{state:?} + {response:?}"
            );
            // A problem state always explains itself in plain text, and the
            // status line always names the hash the client is running.
            assert_eq!(
                session.player_notice().is_some(),
                expected.is_problem(),
                "{state:?} + {response:?}"
            );
            let line = session.status_line();
            assert!(line.to_plain().contains(&pack_hash()), "{}", line.plain);
            assert!(
                line.to_plain().contains(expected.as_str()),
                "{}",
                line.plain
            );
            assert!(!line.has_interaction_event());
        }
    }
}

#[test]
fn a_republish_after_the_pack_was_loaded_needs_a_new_offer_and_a_notice() {
    let first = prompt();
    let mut session = first.session();
    session.apply(PackResponseStatus::Accepted);
    session.apply(PackResponseStatus::SuccessfullyLoaded);
    assert!(session.is_ready());
    assert!(!session.needs_offer(&first));

    let second_bytes = b"horizon-pack-fixture-v2".to_vec();
    let mut second_offer = offer();
    second_offer.hash = sha1_hex(&second_bytes);
    let second = PackPrompt::from_offer(&second_offer, &second_bytes, &pack_settings(true))
        .expect("second prompt");

    // The client is still running the old pack, so acceptance no longer holds.
    assert!(session.needs_offer(&second));
    assert!(!session.declined_forced(&second));

    // The notice names what the client has and what the server now serves, so
    // a player whose models changed knows why.
    let notice = PackRepublish::new(&first.hash, &second.hash);
    assert!(
        notice.to_plain().contains(&first.hash),
        "{}",
        notice.to_plain()
    );
    assert!(
        notice.to_plain().contains(&second.hash),
        "{}",
        notice.to_plain()
    );
    assert!(notice.to_plain().contains("re-accept"));
    assert!(!notice.notice.has_interaction_event());
    assert!(!notice.encode_payload().is_empty());

    // Re-offering resets the tracked acceptance to the new hash.
    let reset = PackSession::offer(&second);
    assert!(!reset.is_ready());
    assert!(!reset.needs_offer(&second));
    assert_eq!(reset.status, PackStatus::Offered);
}
