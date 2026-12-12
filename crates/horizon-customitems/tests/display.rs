mod common;

use common::*;
use horizon_customitems::{CustomItemEngine, ItemError};

#[test]
fn invalid_minimessage_display_name_is_rejected_at_creation() {
    let mut settings = items();
    settings
        .definitions
        .get_mut("horizon:magic_wand")
        .unwrap()
        .display_name = "<not_a_real_tag>broken".into();
    let engine = CustomItemEngine::new(settings);
    assert!(matches!(
        engine.create("horizon:magic_wand"),
        Err(ItemError::InvalidDisplay(_))
    ));
}
