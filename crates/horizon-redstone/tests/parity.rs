mod common;

use common::*;

#[test]
fn line_parity_10k_ticks() {
    run_compare(&line_scenario(), 10_000);
}

#[test]
fn fan_parity_10k_ticks() {
    run_compare(&fan_scenario(), 10_000);
}

#[test]
fn column_parity_10k_ticks() {
    run_compare(&column_scenario(), 10_000);
}

#[test]
fn torch_parity_10k_ticks() {
    run_compare(&torch_scenario(), 10_000);
}

#[test]
fn repeater_parity_10k_ticks() {
    run_compare(&repeater_scenario(), 10_000);
}

#[test]
fn observer_parity_10k_ticks() {
    run_compare(&observer_scenario(), 10_000);
}
