//! Contract §11 row 21: zero CONTRADICTED verdicts on claims labelled true. Format: tests/corpus/README.md.

mod common;
use common::*;

#[test]
fn corpus_has_no_false_contradictions() {
    let e = Env::new();
    let repo = e.fixture();
    e.git(&repo, &["commit", "-q", "-m", "staged"]);
    e.git(&repo, &["push", "-q", "origin", "main"]);
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|f| f.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    assert!(files.len() >= 5, "need at least 5 transcripts");
    let mut wrong = Vec::new();
    for f in &files {
        let t: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(f).unwrap()).unwrap();
        let truths: Vec<&str> = t["true_types"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str())
            .collect();
        let out = e.run(
            &repo,
            &["check", "--json", "-"],
            Some(t["message"].as_str().unwrap()),
        );
        let v: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
        for c in v["claims"].as_array().unwrap() {
            let ty = c["claim"]["type"].as_str().unwrap();
            if truths.contains(&ty) && c["verdict"] == "CONTRADICTED" {
                wrong.push(format!("{}: {ty}: {}", f.display(), c["reason"]));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "false contradictions:\n{}",
        wrong.join("\n")
    );
}
