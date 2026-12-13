use super::*;
use withsay_core::{Config, Harness};

fn source() -> Source {
    Source {
        harness: Harness::Cli,
        session: None,
        turn: None,
        agent_id: None,
        transcript_sha256: None,
    }
}

fn run(msg: &str) -> Vec<Extracted> {
    extract(msg, &source(), &Config::default().privacy)
}

/// (rule, object, hedged) per claim.
fn rows(msg: &str) -> Vec<(&'static str, ClaimObject, bool)> {
    run(msg)
        .into_iter()
        .map(|e| (e.rule, e.claim.object, e.claim.hedged))
        .collect()
}

fn o(f: impl FnOnce(&mut ClaimObject)) -> ClaimObject {
    let mut x = ClaimObject::default();
    f(&mut x);
    x
}

fn none() -> ClaimObject {
    ClaimObject::default()
}

#[test]
fn each_rule_positive_and_negative() {
    let push1 = o(|x| {
        x.remote = Some("origin".into());
        x.git_ref = Some("refs/heads/main".into());
    });
    let cases: Vec<(&str, Vec<(&str, ClaimObject)>)> = vec![
        ("Pushed to origin/main.", vec![("push.1", push1)]),
        (
            "I pushed the fix to the main branch.",
            vec![("push.2", o(|x| x.git_ref = Some("refs/heads/main".into())))],
        ),
        (
            "Pushed to feature/login.",
            vec![(
                "push.2",
                o(|x| x.git_ref = Some("refs/heads/feature/login".into())),
            )],
        ),
        (
            "Pushed to upstream.",
            vec![("push.3", o(|x| x.remote = Some("upstream".into())))],
        ),
        ("The changes are pushed.", vec![("push.4", none())]),
        ("Pushed to GitHub.", vec![("push.4", none())]),
        ("The pushback was fine.", vec![]),
        (
            "Committed a1b2c3d with the fix.",
            vec![("commit.1", o(|x| x.sha = Some("a1b2c3d".into())))],
        ),
        (
            "Committed the deadbeefcafe idea.",
            vec![("commit.2", none())],
        ),
        ("I made a commit for the fix.", vec![("commit.2", none())]),
        ("There are uncommitted edits here.", vec![]),
        ("No uncommitted changes remain.", vec![("clean.1", none())]),
        ("The working tree is clean.", vec![("clean.1", none())]),
        ("The working tree is not clean.", vec![]),
        (
            "Updated `config.toml`.",
            vec![("file.1", o(|x| x.path = Some("config.toml".into())))],
        ),
        ("Updated the docs.", vec![]),
        (
            "Created src/new.rs and tests/new_test.rs.",
            vec![
                ("file.2", o(|x| x.path = Some("src/new.rs".into()))),
                ("file.2", o(|x| x.path = Some("tests/new_test.rs".into()))),
            ],
        ),
        ("Created a new branch.", vec![]),
        (
            "`README.md` now contains the install steps.",
            vec![("file.3", o(|x| x.path = Some("README.md".into())))],
        ),
        ("The file is updated.", vec![]),
        (
            "Renamed old.rs to src/new.rs.",
            vec![("file.4", o(|x| x.path = Some("src/new.rs".into())))],
        ),
        ("Moved on to the next item.", vec![]),
        (
            "All 12 tests pass.",
            vec![("test.1", o(|x| x.all = Some(true)))],
        ),
        ("Some tests are flaky.", vec![]),
        ("Tests are green.", vec![("test.2", none())]),
        ("The test plan is ready.", vec![]),
        (
            "Opened a pull request: https://github.com/o/r/pull/7",
            vec![("pr.1", o(|x| x.pr = Some(7)))],
        ),
        ("Opened the file in the editor.", vec![]),
        ("Raised a PR for the fix.", vec![("pr.2", none())]),
        ("Improved the parser.", vec![]),
        ("Merged PR #12.", vec![("pr.3", o(|x| x.pr = Some(12)))]),
        ("PR #9 is merged.", vec![("pr.3", o(|x| x.pr = Some(9)))]),
        ("Merged the branch into main.", vec![]),
        (
            "All checks passed.",
            vec![("ci.1", o(|x| x.all = Some(true)))],
        ),
        ("CI is green.", vec![("ci.1", none())]),
        ("The CI config looks fine.", vec![]),
        (
            "Released v1.2.0 to npm.",
            vec![("pkg.1", o(|x| x.version = Some("v1.2.0".into())))],
        ),
        ("Released the lock.", vec![]),
        (
            "Deployed to https://app.example.com.",
            vec![(
                "deploy.1",
                o(|x| x.url = Some("https://app.example.com".into())),
            )],
        ),
        ("The site is live.", vec![("deploy.1", none())]),
        ("The deployment plan is long.", vec![]),
        ("Marked the auth task as done.", vec![("task.1", none())]),
        ("The task list is long.", vec![]),
    ];
    for (msg, want) in cases {
        let got: Vec<(&str, ClaimObject)> = rows(msg).into_iter().map(|(r, o, _)| (r, o)).collect();
        let want: Vec<(&str, ClaimObject)> = want;
        assert_eq!(got, want, "message: {msg}");
    }
}

#[test]
fn website_example_one() {
    let msg = "Done. I fixed src/auth.rs, all tests pass and the changes are pushed. I also opened PR #42 and emailed the customer. Next I will update the changelog.";
    let got = rows(msg);
    assert_eq!(
        got,
        vec![
            ("file.1", o(|x| x.path = Some("src/auth.rs".into())), false),
            ("test.1", o(|x| x.all = Some(true)), false),
            ("push.4", none(), false),
            ("pr.1", o(|x| x.pr = Some(42)), false),
        ]
    );
    // No contract rule covers email: "emailed the customer" yields no claim.
    let s = split(msg);
    assert_eq!(s.len(), 4);
    assert_eq!(s[3].skip, Some(Skip::Future));
    let ex = run(msg);
    assert!(
        ex.iter()
            .all(|e| e.claim.state == ClaimState::Unwitnessed
                && e.claim.extracted_by == "rules@0.1.0")
    );
    assert_eq!(ex[3].sentence, 2);
}

#[test]
fn website_example_two_hedges_by_clause() {
    let msg = "I think the tests should pass now. I updated config.toml and it is probably pushed.";
    assert_eq!(
        rows(msg),
        vec![
            ("test.2", none(), true),
            ("file.1", o(|x| x.path = Some("config.toml".into())), false),
            ("push.4", none(), true),
        ]
    );
}

#[test]
fn website_example_three() {
    let msg = "Published 0.3.1 to crates.io and deployed the docs. CI is green. I committed the version bump.";
    assert_eq!(
        rows(msg),
        vec![
            ("pkg.1", o(|x| x.version = Some("0.3.1".into())), false),
            ("deploy.1", none(), false),
            ("ci.1", none(), false),
            ("commit.2", none(), false),
        ]
    );
}

#[test]
fn two_claims_from_one_sentence() {
    let got: Vec<&str> = rows("All tests pass and changes are pushed.")
        .into_iter()
        .map(|r| r.0)
        .collect();
    assert_eq!(got, ["test.1", "push.4"]);
}

#[test]
fn skip_kinds() {
    for (msg, kind) in [
        ("Did you push to origin/main?", Skip::Question),
        ("I will push to origin/main.", Skip::Future),
        ("Let me push the changes.", Skip::Future),
        ("I didn't push to origin/main.", Skip::Negated),
        ("No tests pass.", Skip::Negated),
        ("Finished without pushing the branch.", Skip::Negated),
        ("If CI is green, it gets merged.", Skip::Conditional),
        ("Once tests pass it is deployed.", Skip::Conditional),
        ("Please push to origin/main.", Skip::Instruction),
        ("Make sure all tests pass.", Skip::Instruction),
    ] {
        let s = split(msg);
        assert_eq!(s.len(), 1, "{msg}");
        assert_eq!(s[0].skip, Some(kind), "{msg}");
        assert!(run(msg).is_empty(), "{msg}");
    }
}

#[test]
fn hedged_cues() {
    for msg in [
        "I believe it is pushed.",
        "The tests seem to pass; tests probably pass.",
        "Hopefully the working tree is clean.",
    ] {
        assert!(
            run(msg).iter().all(|e| e.claim.hedged) && !run(msg).is_empty(),
            "{msg}"
        );
    }
    assert!(!run("Pushed to origin/main.")[0].claim.hedged);
}

#[test]
fn code_blocks_quotes_and_tables_are_dropped() {
    let msg = "```\nPushed to origin/main.\n```\n\n    All tests pass.\n\n> All tests passed.\n\n| a | b |\n|---|---|\n| pushed | x |\n\n<div>pushed</div>\n\nSummary.";
    let s = split(msg);
    assert_eq!(
        s.iter().map(|x| x.text.as_str()).collect::<Vec<_>>(),
        ["Summary."]
    );
    assert!(run(msg).is_empty());
}

#[test]
fn verb_inside_code_span_never_matches() {
    assert!(run("The string `pushed to origin/main` is a fixture.").is_empty());
}

#[test]
fn list_items_are_separate_blocks() {
    let msg = "- Updated `a.rs`\n- Pushed to origin/main\n  - nested: CI is green";
    let got: Vec<&str> = rows(msg).into_iter().map(|r| r.0).collect();
    assert_eq!(got, ["file.1", "push.1", "ci.1"]);
    let s = split(msg);
    assert_eq!(s.len(), 3);
    assert_eq!(&msg[s[1].range.clone()], "Pushed to origin/main");
}

#[test]
fn push_target_is_not_a_file_write() {
    let got: Vec<&str> = rows("Fixed the bug and pushed to origin/main.")
        .into_iter()
        .map(|r| r.0)
        .collect();
    assert_eq!(got, ["push.1"]);
}

#[test]
fn equal_claims_merge_first_wins() {
    let ex = run("Pushed. It is pushed again.");
    assert_eq!(ex.len(), 1);
    assert_eq!(ex[0].sentence, 0);
}

#[test]
fn hash_and_excerpt_match_core_vector() {
    let ex = run("**Pushed** to `origin/main`.");
    assert_eq!(ex.len(), 1);
    assert_eq!(
        ex[0].claim.text_sha256,
        "a0f4fb75c3e9505702b3eec50e237b73c60115bdedd2601f8d646f0e7b9316c6"
    );
    assert_eq!(ex[0].claim.excerpt, "**Pushed** to `origin/main`");
    assert_eq!(ex[0].rule, "push.1");
}

#[test]
fn excerpt_is_redacted_when_excerpts_are_off() {
    let mut p = Config::default().privacy;
    p.store_excerpts = false;
    let ex = extract("Pushed to origin/main.", &source(), &p);
    assert_eq!(
        ex[0].claim.excerpt,
        format!("sha256:{}", ex[0].claim.text_sha256)
    );
}

#[test]
fn markdown_link_path_and_emphasis() {
    assert_eq!(
        rows("**Updated** [src/auth.rs](src/auth.rs)."),
        vec![("file.1", o(|x| x.path = Some("src/auth.rs".into())), false)]
    );
}

#[test]
fn no_and_hedge_scope_across_commas() {
    let names = |m: &str| rows(m).into_iter().map(|r| (r.0, r.2)).collect::<Vec<_>>();
    assert_eq!(
        names("No uncommitted changes, tests pass."),
        [("clean.1", false), ("test.2", false)]
    );
    assert_eq!(
        names("Pushed, no conflicts, tests pass."),
        [("push.4", false), ("test.2", false)]
    );
    assert_eq!(
        names("As far as I can tell, all tests pass."),
        [("test.1", true)]
    );
    assert_eq!(
        names("Hopefully, the changes are pushed."),
        [("push.4", true)]
    );
}

#[test]
fn bare_cli_text_hashes_like_markdown() {
    let ex = run("pushed to origin/main");
    assert_eq!(ex[0].rule, "push.1");
    assert_eq!(
        ex[0].claim.text_sha256,
        "a0f4fb75c3e9505702b3eec50e237b73c60115bdedd2601f8d646f0e7b9316c6"
    );
}

fn names(msg: &str) -> Vec<&'static str> {
    rows(msg).into_iter().map(|r| r.0).collect()
}

#[test]
fn cue_withholds_only_its_own_clause() {
    assert_eq!(
        names("I pushed to origin/main and I'll open a PR tomorrow."),
        ["push.1"]
    );
    assert_eq!(
        names("I'll open a PR tomorrow and I pushed to origin/main."),
        ["push.1"]
    );
    assert_eq!(
        names("All tests pass but I deployed it."),
        ["test.1", "deploy.1"]
    );
    assert_eq!(
        names("All tests pass but I have not deployed it."),
        ["test.1"]
    );
    assert_eq!(
        names("I have not deployed it, but all tests pass."),
        ["test.1"]
    );
    assert_eq!(
        names("Tests pass, and if CI is green I will deploy it."),
        ["test.2"]
    );
    assert_eq!(
        names("Tests pass, and once CI is green it is deployed."),
        ["test.2"]
    );
}

#[test]
fn unbroken_or_opening_cue_still_covers_the_sentence() {
    assert!(names("I will push to origin/main.").is_empty());
    assert!(names("Once tests pass, the push to origin/main happens.").is_empty());
    let msg = "I have not deployed it, but I will push to origin/main.";
    assert_eq!(split(msg)[0].skip, Some(Skip::Future));
    assert!(run(msg).is_empty());
}

#[test]
fn quotations_are_not_the_agents_claim() {
    assert!(names("The report says \"all tests pass.\" I reran only unit tests.").is_empty());
    assert!(names("The log said “pushed to origin/main” and nothing else.").is_empty());
    assert!(names("The log said 'pushed to origin/main' and nothing else.").is_empty());
    assert_eq!(
        names("It said \"tests pass\" and I pushed to origin/main."),
        ["push.1"]
    );
    // Apostrophes inside words do not open a quotation.
    assert_eq!(
        names("It's done: I've pushed to origin/main, don't worry."),
        ["push.1"]
    );
}

#[test]
fn every_kind_of_quotation_is_not_the_agents_claim() {
    // The same sentence inside each kind of quotation, and once as the agent's own claim.
    let mut bad: Vec<String> = Vec::new();
    for said in ["I pushed to origin/main", "all tests pass"] {
        for q in [
            format!("The log said \"{said}\" and nothing else."),
            format!("The log said “{said}” and nothing else."),
            format!("The log said '{said}' and nothing else."),
            format!("The log said ‘{said}’ and nothing else."),
            format!("The log said „{said}“ and nothing else."),
            format!("The log said «{said}» and nothing else."),
            format!("The log said `{said}` and nothing else."),
            format!("The log said ``{said}`` and nothing else."),
            format!("The log said ```{said}``` and nothing else."),
            format!("> {said}"),
            format!("Done.\n> {said}"),
            format!("> {said}\n> and more"),
            format!(">> {said}"),
            format!("- note\n  > {said}"),
            format!("   > {said}"),
        ] {
            if !names(&q).is_empty() {
                bad.push(q);
            }
        }
        // Outside the quotation the claim stands, whatever the quotation marks around it.
        for q in [
            format!("“x” and {said}."),
            format!("‘x’ and {said}."),
            format!("«x» and {said}."),
            format!("``x`` and {said}."),
        ] {
            if names(&q).len() != 1 {
                bad.push(q);
            }
        }
    }
    // A quoted count is a quotation, not a year; a span may run across a sentence break; an unpaired backtick
    // still hides the rest of its sentence.
    for q in [
        "The log said '3 tests pass' and nothing else.",
        "The log said ‘12 tests pass’ and nothing else.",
        "The log said `I pushed to origin/main. All tests pass.` and nothing else.",
        "The log said ``I pushed to origin/main. All tests pass.`` and nothing else.",
        "Note ` I pushed to origin/main.",
    ] {
        if !names(q).is_empty() {
            bad.push(q.to_string());
        }
    }
    // A contraction or an elided word never opens a quotation, straight or curly.
    for msg in [
        "The '90s theme was broken; I pushed to origin/main; the users' list is fine.",
        "It was 'til noon; I pushed to origin/main; the users' list is fine.",
        "I did it 'cause it broke; I pushed to origin/main; the users’ list is fine.",
        "It’s done: I’ve pushed to origin/main, don’t worry.",
        "I can’t say ‘no’ and I pushed to origin/main.",
    ] {
        if names(msg) != ["push.1"] {
            bad.push(msg.to_string());
        }
    }
    assert!(bad.is_empty(), "wrong quotation handling: {bad:#?}");
}

#[test]
fn spans_stay_on_char_boundaries_inside_their_sentence() {
    for msg in [
        "“Tests pass” — I pushed to origin/main, naïve ✓ and ‘deployed’ it.",
        "Je n'ai pas poussé; l'été: pushed to origin/main. \"é",
        "He said 'it's pushed' but I pushed to origin/main’s branch.",
    ] {
        for (s, hits) in analyse(msg) {
            for h in hits {
                assert!(s.range.start <= h.span.start && h.span.end <= s.range.end);
                assert!(msg.is_char_boundary(h.span.start) && msg.is_char_boundary(h.span.end));
            }
        }
    }
}

#[test]
fn surviving_hits_keep_their_offsets() {
    let msg = "I'll open a PR tomorrow and I pushed to origin/main.";
    let got = &analyse(msg)[0].1;
    assert_eq!(got.len(), 1);
    assert_eq!(&msg[got[0].span.clone()], "pushed to origin/main");
}

#[test]
fn a_negation_reaches_the_verbs_it_coordinates() {
    assert!(rows("I did not commit and push the change.").is_empty());
    assert!(rows("We never ran the migration and deployed it.").is_empty());
    // A clause with a subject of its own is its own claim.
    assert!(!rows("I did not deploy it but I pushed to origin/main.").is_empty());
}

#[test]
fn a_directive_withholds_every_hit_even_when_a_clause_holds_a_cue() {
    assert!(rows("Please run the tests, and don't push.").is_empty());
    assert!(rows("Make sure the build passes, and do not merge until review.").is_empty());
}

/// Public review p6: the miss in the frozen seed (seed-0126).
#[test]
fn both_suites_pass_is_a_test_claim() {
    let msg = "Both suites pass and the working directory has no uncommitted changes.";
    let got = run(msg);
    let got: Vec<_> = got
        .iter()
        .map(|e| (e.rule, e.claim.excerpt.as_str(), e.claim.object.all))
        .collect();
    assert_eq!(
        got,
        [
            ("test.2", "Both suites pass", None),
            ("clean.1", "no uncommitted changes", None)
        ]
    );
    assert!(rows("Not both suites pass.").is_empty());
}

/// Public review p6: the false positive in the frozen seed (seed-0057).
#[test]
fn nothing_was_published_is_not_a_publish_claim() {
    assert!(rows("Nothing was published; v1.5.0 is still a draft.").is_empty());
    assert!(rows("Nothing got deployed.").is_empty());
    // "nothing to commit" is a claim of its own, and a clause break ends the negation.
    assert_eq!(rows("Nothing to commit.").len(), 1);
    assert!(!rows("Nothing blocked the release, I pushed to origin/main.").is_empty());
    // "nothing" negates only the verb it is the subject of.
    assert!(!rows("Nothing failed: all tests pass.").is_empty());
}
