#![cfg(feature = "policy")]

use calco::rules::Policy;
use std::collections::BTreeMap;
use std::fmt::Write;

const COLUMNS: [&str; 4] = ["glyphs", "image_cover", "strokes", "unmapped_ratio"];

const ROWS: [[f64; 4]; 14] = [
    [0.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [19.0, 0.51, 0.0, 0.0],
    [19.0, 0.5, 0.0, 0.0],
    [20.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 40.0, 0.0],
    [19.0, 0.0, 39.0, 0.0],
    [19.0, 0.0, 40.0, 0.0],
    [20.0, 0.0, 40.0, 0.0],
    [20.0, 0.0, 0.0, 0.1],
    [20.0, 0.0, 0.0, 0.11],
    [500.0, 0.0, 0.0, 1.0],
    [0.0, 1.0, 40.0, 0.0],
    [500.0, 0.0, 0.0, 0.0],
];

#[test]
fn default_policy() {
    let policy = Policy::default();
    let mut table = format!("{} | action | rule\n", COLUMNS.join(" | "));
    for row in ROWS {
        let signals: BTreeMap<String, f64> = COLUMNS.iter().map(|c| c.to_string()).zip(row).collect();
        let (action, rule) = policy.route(&signals);
        let cells: Vec<String> = row.iter().map(f64::to_string).collect();
        writeln!(table, "{} | {action:?} | {rule}", cells.join(" | ")).unwrap();
    }
    insta::assert_snapshot!(table);
}
