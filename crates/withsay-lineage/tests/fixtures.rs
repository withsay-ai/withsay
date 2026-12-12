//! Every committed fixture is a valid `Doc` and re-serialises to the same bytes (the §5 byte format).
use std::path::PathBuf;
use withsay_lineage::{Doc, to_json};

#[test]
fn every_fixture_round_trips_byte_identically() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../spec/lineage/fixtures");
    let mut n = 0;
    for e in std::fs::read_dir(&dir).expect("fixtures directory exists") {
        let p = e.unwrap().path();
        if p.extension().is_some_and(|x| x == "json") {
            let text = std::fs::read_to_string(&p).unwrap();
            let d: Doc = serde_json::from_str(&text)
                .unwrap_or_else(|e| panic!("{} is not a Doc: {e}", p.display()));
            assert_eq!(to_json(&d), text, "{} does not round-trip", p.display());
            n += 1;
        }
    }
    assert!(n >= 5, "expected the five committed fixtures, found {n}");
}
