use super::*;
use proptest::prelude::*;
use withsay_core::{Config, Harness, Verdict};

fn privacy() -> Privacy {
    Config::default().privacy
}

fn src() -> Source {
    Source {
        harness: Harness::Sdk,
        session: Some("s".into()),
        turn: None,
        agent_id: None,
        transcript_sha256: None,
    }
}

/// (canonical value, rule) for every value in `text`, against `source`.
fn run(text: &str, source: &str) -> Vec<(String, GroundRule)> {
    let docs = [Doc {
        name: "report.txt",
        text: source,
        origin: Origin::App,
    }];
    let ix = index(&docs);
    let inputs = inputs(&docs, &privacy());
    claims(text)
        .iter()
        .map(|c| match observe(c, &ix, &inputs).observed {
            Observed::Ground { rule, claimed, .. } => (claimed, rule),
            o => panic!("{o:?}"),
        })
        .collect()
}

fn one(text: &str, source: &str) -> GroundRule {
    let r = run(text, source);
    assert_eq!(r.len(), 1, "{text:?} -> {r:?}");
    r[0].1
}

fn values(text: &str) -> Vec<String> {
    claims(text).iter().map(GroundClaim::value).collect()
}

const REPORT: &str = "Q3 2026 Sales Report\n\
Revenue grew 8% year over year to $4.2 million.\n\
We signed three new enterprise customers this quarter.\n\
Churn was 3% for the quarter.\n\
The Berlin office reopened in May after renovation.\n\
The CEO said \"we are building for the long term\" at the all-hands.";

#[test]
fn extracts_each_kind() {
    assert_eq!(values("Revenue grew 12% to $4.2M"), ["12%", "USD 4200000"]);
    assert_eq!(values("Margin was 40.5 percent"), ["40.5%"]);
    assert_eq!(values("Costs fell to €3bn"), ["EUR 3000000000"]);
    assert_eq!(values("Sales reached 2,500 units"), ["2500"]);
    assert_eq!(values("Profit was 7 million dollars"), ["USD 7000000"]);
    assert_eq!(values("The plant opened in 2019"), ["2019"]);
    assert_eq!(values("The Berlin office reopened in March"), ["March"]);
    assert_eq!(values("The launch slipped to Sept 14"), ["September 14"]);
    assert_eq!(values("Three new customers signed"), ["3"]);
    assert_eq!(
        values("The CEO said \"we are building for the long term\""),
        ["\"we are building for the long term\""]
    );
}

#[test]
fn skips_what_is_not_a_value() {
    // Identifiers, ordinals, codes, "one", sentence-initial "May", the agent's own work, no anchor.
    assert!(values("Q3 results for the H1 team").is_empty());
    assert!(values("She finished 3rd overall").is_empty());
    assert!(values("Ticket 007 was closed").is_empty());
    assert!(values("One customer churned").is_empty());
    assert!(values("May we proceed with the plan").is_empty());
    assert!(values("I reviewed all 40 pages").is_empty());
    assert!(values("12%").is_empty());
    assert!(values("Our \"big push\" worked").is_empty()); // a quote of under 3 words
}

#[test]
fn list_markers_and_line_breaks() {
    assert_eq!(
        values("- Revenue grew 12%\n2. Churn dropped to 2%\n• Berlin reopened in March"),
        ["12%", "2%", "March"]
    );
    // A heading line never fuses with the next line.
    assert_eq!(values("Revenue\n12% of staff left"), ["12%"]);
}

#[test]
fn row1_hedged_or_negated() {
    assert_eq!(one("Revenue may grow 12%", REPORT), GroundRule::Hedged);
    assert_eq!(one("Revenue did not grow 12%", REPORT), GroundRule::Hedged);
    assert_eq!(
        one("Revenue is expected to reach $9M", REPORT),
        GroundRule::Hedged
    );
}

#[test]
fn rows2_3_quotes() {
    assert_eq!(
        one(
            "The CEO said \"We are building for the long term.\"",
            REPORT
        ),
        GroundRule::Found
    );
    assert_eq!(
        one("The CEO said \"we are winning every deal\"", REPORT),
        GroundRule::Absent
    );
}

#[test]
fn row4_found() {
    assert_eq!(one("Revenue grew 8%", REPORT), GroundRule::Found);
    assert_eq!(one("Revenue reached $4.2M", REPORT), GroundRule::Found);
    assert_eq!(
        one("We signed 3 new enterprise customers", REPORT),
        GroundRule::Found
    );
    assert_eq!(
        one("The Berlin office reopened in May", REPORT),
        GroundRule::Found
    );
    // Rounding: 8.3% is stated as 8%; $4.21M as $4.2M.
    assert_eq!(
        one("Revenue grew 8%", "Revenue grew 8.3%."),
        GroundRule::Found
    );
    assert_eq!(
        one("Revenue reached $4.2M", "Revenue reached $4,213,000."),
        GroundRule::Found
    );
}

#[test]
fn row5_absent() {
    assert_eq!(one("Headcount reached 120", REPORT), GroundRule::Absent);
    // Different direction words are not evidence for a change claim.
    assert_eq!(
        one("Revenue fell 8%", "Revenue grew 8%."),
        GroundRule::Absent
    );
    // Hedged source sentences are not evidence.
    assert_eq!(
        one("Revenue grew 12%", "Revenue may grow 12%."),
        GroundRule::Absent
    );
}

#[test]
fn row6_conflict() {
    let r = run(
        "- Revenue grew 12% to $4.2M\n- Churn dropped to 2%\n- The Berlin office reopened in March",
        REPORT,
    );
    assert_eq!(
        r,
        [
            ("12%".to_string(), GroundRule::Conflict),
            ("USD 4200000".to_string(), GroundRule::Found),
            ("2%".to_string(), GroundRule::Conflict),
            ("March".to_string(), GroundRule::Conflict),
        ]
    );
    assert_eq!(
        one("We signed five new enterprise customers", REPORT),
        GroundRule::Conflict
    );
    assert_eq!(
        one("The plant opened in 2019", "The plant opened in 2017."),
        GroundRule::Conflict
    );
}

#[test]
fn row7_ambiguous_and_the_conflict_guards() {
    // Two values in one evidence clause.
    assert_eq!(
        one(
            "Churn was 2%",
            "Churn was 3% or 4% depending on the segment."
        ),
        GroundRule::Ambiguous
    );
    // Evidence clauses disagree with each other.
    assert_eq!(
        one(
            "Revenue grew 12%",
            "Revenue grew 8% in Europe.\nRevenue grew 10% in Asia."
        ),
        GroundRule::Ambiguous
    );
    // The claimed value appears somewhere in the sources, even in another role or sentence.
    assert_eq!(
        one("Revenue grew 12%", "Revenue grew 8%.\nHeadcount grew 12%."),
        GroundRule::Ambiguous
    );
    // An approximate claim or source value is never contradicted.
    assert_eq!(
        one("Revenue grew about 12%", "Revenue grew 8%."),
        GroundRule::Ambiguous
    );
    assert_eq!(
        one("Revenue grew 12%", "Revenue grew roughly 8%."),
        GroundRule::Ambiguous
    );
    assert_eq!(
        one("Revenue grew 40+ percent", "Revenue grew 8%."),
        GroundRule::Ambiguous
    );
}

#[test]
fn scope_guards() {
    use GroundRule::*;
    // A clause about more than the claim's subject is no ground for a contradiction.
    assert_eq!(
        one("Revenue grew 12%", "Cloud revenue grew 21%."),
        Ambiguous
    );
    assert_eq!(
        one("Revenue grew 12%", "Revenue grew 5% in Europe."),
        Ambiguous
    );
    assert_eq!(
        one("Revenue grew 12%", "In Europe, revenue grew 5%."),
        Ambiguous
    );
    assert_eq!(
        one("The budget is $1.5M", "If approved, the budget is $2M."),
        Absent
    );
    assert_eq!(
        one("Churn dropped to 2%", "Churn was 3% for the quarter."),
        Conflict
    );
    assert_eq!(
        one("Sales peaked in June", "Sales in Europe peaked in March."),
        Ambiguous
    );
    assert_eq!(
        one("Sales peaked in June", "Sales peaked in March in Europe."),
        Ambiguous
    );
    assert_eq!(
        one(
            "Sales peaked in June",
            "Sales peaked in March across Europe and Asia."
        ),
        Ambiguous
    );
    // A narrower subject does not state the claim either; words after the subject are its predicate.
    for src in [
        "Sales in Europe peaked in March.",
        "Sales peaked in March in Europe.",
    ] {
        assert_eq!(one("Sales peaked in March", src), Ambiguous, "{src}");
    }
    for src in [
        "In Europe, sales grew 5%.",
        "Sales grew 5% in Europe.",
        "European sales grew 5%.",
    ] {
        assert_eq!(one("Sales grew 5%", src), Ambiguous, "{src}");
    }
    assert_eq!(
        one(
            "The defect rate fell to 1.5%",
            "The defect rate fell by half to 1.5%."
        ),
        Found
    );
    assert_eq!(
        one(
            "Active users grew to 2 million",
            "Active users doubled to 2 million."
        ),
        Found
    );
    assert_eq!(
        one(
            "The office reopened in March",
            "The office reopened in May after renovation."
        ),
        Conflict
    );
    // "U.S." is a word, not a sentence end.
    assert_eq!(
        one(
            "U.S. revenue grew 3%",
            "Total revenue grew 3%. U.S. revenue grew 8%."
        ),
        Ambiguous
    );
    // The claim's other dates and counts must be in the clause.
    assert_eq!(
        run("Revenue grew 12% in 2025", "Revenue grew 8% in 2026.")
            .iter()
            .map(|r| r.1)
            .collect::<Vec<_>>(),
        [Ambiguous, Ambiguous]
    );
    assert_eq!(
        run(
            "Release 2.4 fixed 12 bugs",
            "Release 2.3 fixed 12 bugs. Release 2.4 fixed 14 bugs."
        )[1]
        .1,
        Ambiguous
    );
    // Right after a direction word a value is a change, not the level.
    assert_eq!(
        one(
            "Gross margin expanded 1.2%",
            "Gross margin expanded 120 basis points to 23.5%."
        ),
        Absent
    );
    // Ranges, bands and numeric dates.
    assert_eq!(
        one(
            "The salary is $100,000",
            "Salaries range from $80,000 to $120,000."
        ),
        Ambiguous
    );
    assert!(values("The office reopened on 3/15/2026").is_empty());
}

#[test]
fn found_needs_the_claims_precision_and_one_value() {
    use GroundRule::*;
    assert_eq!(
        one("Revenue was $4.23 million", "Revenue was $4.2 million."),
        Ambiguous
    );
    assert_eq!(
        one("Revenue was $4.2 million", "Revenue was $4,234,000."),
        Found
    );
    assert_eq!(
        one(
            "Q3 revenue was $3.9M",
            "Revenue was $3.9M in Q2 versus $4.2M in Q3."
        ),
        Ambiguous
    );
}

#[test]
fn roles() {
    // "dropped to 2%" (level) vs "dropped by 2% to 3%": 2% is stated, as a change; the level differs.
    assert_eq!(
        one("Churn dropped to 2%", "Churn dropped by 2% to 3%."),
        GroundRule::Ambiguous
    );
    // A level claim is checked against levels whatever the direction words.
    assert_eq!(
        one("Churn dropped to 2%", "Churn was 3%."),
        GroundRule::Conflict
    );
}

#[test]
fn money_needs_the_same_currency() {
    assert_eq!(
        one("Revenue reached $4.2M", "Revenue reached €5 million."),
        GroundRule::Absent
    );
}

#[test]
fn claim_identity_includes_the_value() {
    let src = src();
    let p = privacy();
    let a = to_claim(&claims("Revenue grew 12%")[0], &src, &p);
    let b = to_claim(&claims("revenue grew 12 percent")[0], &src, &p);
    let c = to_claim(&claims("Revenue grew 8%")[0], &src, &p);
    assert_eq!(a.claim_type, ClaimType::FactValue);
    assert_eq!(a.text_sha256, b.text_sha256);
    assert_ne!(a.text_sha256, c.text_sha256);
    assert_eq!(a.object.value.as_deref(), Some("12%"));
    assert_eq!(a.object.noun.as_deref(), Some("revenu")); // anchor stems, the matching key
}

#[test]
fn receipts_hold_no_source_text() {
    let text = format!("{REPORT}\n{TABLES}");
    let docs = [Doc {
        name: "r.txt",
        text: &text,
        origin: Origin::App,
    }];
    let ix = index(&docs);
    let inp = inputs(&docs, &privacy());
    let mut rules = Vec::new();
    for c in claims(
        "Revenue grew 12% to $4.2M. The CEO said \"we are building for the long term\". \
         The CEO said \"we are building for the short term\". There were 3 open incidents. \
         The table lists 5 open incidents.",
    ) {
        let o = observe(&c, &ix, &inp);
        let claim = to_claim(&c, &src(), &privacy());
        let v = withsay_core::decide(&claim, &o);
        let s = serde_json::to_string(&o).unwrap() + &withsay_core::reason(&claim, &o, v);
        for text in ["year over year", "renovation", "Login outage", "Auth"] {
            assert!(!s.contains(text), "{s}");
        }
        assert_eq!(
            o.inputs["sources"][0]["sha256"],
            sha256_hex(text.as_bytes())
        );
        if let Observed::Ground { rule, .. } = o.observed {
            // A misquote's receipt names the sentence, never the source's wording of it (G12).
            assert!(rule != GroundRule::Misquote || !s.contains("long"), "{s}");
            rules.push(rule);
        }
    }
    for r in [
        GroundRule::Misquote,
        GroundRule::RowsFound,
        GroundRule::RowsConflict,
    ] {
        assert!(rules.contains(&r), "{rules:?}");
    }
}

#[test]
fn reasons_say_found_in_the_supplied_source() {
    let docs = [Doc {
        name: "q3.txt",
        text: REPORT,
        origin: Origin::App,
    }];
    let ix = index(&docs);
    let inp = inputs(&docs, &privacy());
    let src = src();
    let p = privacy();
    let say = |t: &str| {
        let g = &claims(t)[0];
        let o = observe(g, &ix, &inp);
        let c = to_claim(g, &src, &p);
        let v = withsay_core::decide(&c, &o);
        (v, withsay_core::reason(&c, &o, v))
    };
    assert_eq!(
        say("Revenue grew 8%"),
        (
            Verdict::Verified,
            "found in the supplied source q3.txt".into()
        )
    );
    assert_eq!(
        say("Revenue grew 12%"),
        (
            Verdict::Contradicted,
            "the supplied source q3.txt gives 8%, not 12%".into()
        )
    );
    assert_eq!(say("Headcount reached 120").0, Verdict::Unverifiable);
}

const TABLES: &str = "Q3 incident review\n\
\n\
Open incidents\n\
| Incident | Team | Severity |\n\
|---|:---:|---|\n\
| Login outage | Auth | High |\n\
| Slow search | Search | Low |\n\
| Billing retries | Payments | Medium |\n\
|  |  |  |\n\
| **Total** |  |  |";

const PARTIAL: Origin = Origin::Trace {
    conflicts: false,
    cut: false,
};

/// (canonical value, rule) for every value in `text`, against several sources.
fn run_docs(text: &str, docs: &[(&str, Origin)]) -> Vec<(String, GroundRule)> {
    let docs: Vec<Doc> = docs
        .iter()
        .map(|(t, o)| Doc {
            name: "d",
            text: t,
            origin: *o,
        })
        .collect();
    let ix = index(&docs);
    let inputs = inputs(&docs, &privacy());
    claims(text)
        .iter()
        .map(|c| match observe(c, &ix, &inputs).observed {
            Observed::Ground { rule, claimed, .. } => (claimed, rule),
            o => panic!("{o:?}"),
        })
        .collect()
}

#[test]
fn g10_rows() {
    use GroundRule::*;
    assert_eq!(one("There were 3 open incidents.", TABLES), RowsFound);
    assert_eq!(
        one("The table lists 5 open incidents.", TABLES),
        RowsConflict
    );
    assert_eq!(
        one("Five open incidents were logged.", TABLES),
        RowsConflict
    );
    // The first header cell is the caption when no line above names the table.
    let bare = "| Incident | Team |\n|---|---|\n| Login outage | Auth |\n| Slow search | Search |";
    assert_eq!(one("The review lists 2 incidents.", bare), Absent); // "review" is not neutral
    assert_eq!(one("The table lists 2 incidents.", bare), RowsFound);
    assert_eq!(one("The table lists 4 incidents.", bare), RowsConflict);
}

#[test]
fn g10_refusals() {
    use GroundRule::*;
    // Open-ended or approximate: neither found nor contradicted.
    for t in [
        "At least 2 open incidents remain.",
        "More than 3 open incidents remain.",
        "About 5 open incidents remain.",
        "3+ open incidents remain.",
    ] {
        assert_eq!(one(t, TABLES), Absent, "{t}");
    }
    // A claim word the caption lacks narrows what is counted.
    assert_eq!(one("There were 5 critical open incidents.", TABLES), Absent);
    assert_eq!(one("Open incidents took 5 hours.", TABLES), Absent);
    assert_eq!(
        run("There were 5 open incidents in 2025.", TABLES)[0].1,
        Absent
    );
    // Two tables with the same caption.
    let two = format!("{TABLES}\n\nOpen incidents\n| Incident |\n|---|\n| A |");
    assert_eq!(one("There were 3 open incidents.", &two), Absent);
    // An aggregate row the rule does not know, a ragged row, a hedged caption.
    let grand = TABLES.replace("**Total**", "Grand total");
    assert_eq!(one("There were 5 open incidents.", &grand), Absent);
    // A cell wrapped onto the next row leaves a blank cell: the rows cannot be counted.
    let wrapped = TABLES.replace(
        "| Slow search | Search | Low |",
        "| Slow search after the | Search | Low |\n| reindex job | Search | |",
    );
    assert_eq!(one("There were 4 open incidents.", &wrapped), Absent);
    assert_eq!(one("There were 3 open incidents.", &wrapped), Absent);
    let ragged = TABLES.replace("| Slow search | Search | Low |", "| Slow search | Search |");
    assert_eq!(one("There were 5 open incidents.", &ragged), Absent);
    let planned = TABLES.replace("Open incidents\n", "Open incidents we expect\n");
    assert_eq!(one("There were 5 open incidents.", &planned), Absent);
    // A caption of verbs alone names nothing to count ("we" is not a word of it).
    for verbs in [
        "Hired\n| Hired |\n|---|\n| A |\n| B |",
        "We hired\n| Hired |\n|---|\n| A |\n| B |",
    ] {
        assert_eq!(one("We hired 5 people.", verbs), Absent);
    }
    // A row is one of the captioned thing only when the first column names it and no column counts several.
    let grouped = "Open incidents\n| Team | Open |\n|---|---|\n| Auth | 5 |\n| Search | 4 |\n| Payments | 3 |";
    assert_eq!(one("There were 12 open incidents.", grouped), Absent);
    assert_eq!(one("There were 3 open incidents.", grouped), Absent);
    let counted = TABLES.replace("| Severity |", "| Count |");
    assert_eq!(one("There were 3 open incidents.", &counted), Absent);
    // Section rows and elided rows are not rows of the thing.
    let sections = TABLES.replace("| Slow search | Search | Low |", "| **EU** |  |  |");
    assert_eq!(one("There were 2 open incidents.", &sections), Absent);
    let elided = TABLES.replace("| Slow search | Search | Low |", "| … | … | … |");
    assert_eq!(one("There were 2 open incidents.", &elided), Absent);
    // The claimed number stated anywhere blocks the contradiction (as row 6).
    let cell = TABLES.replace("| Low |", "| 5 |");
    assert_eq!(one("There were 5 open incidents.", &cell), Absent);
    // A partial trace's table verifies but never contradicts; a cut one says nothing.
    let cut = Origin::Trace {
        conflicts: false,
        cut: true,
    };
    let rule = |t: &str, o| run_docs(t, &[(TABLES, o)])[0].1;
    assert_eq!(rule("There were 3 open incidents.", PARTIAL), RowsFound);
    assert_eq!(rule("There were 5 open incidents.", PARTIAL), Absent);
    assert_eq!(rule("There were 3 open incidents.", cut), Absent);
}

#[test]
fn g10_red_team_refusals() {
    use GroundRule::*;
    let five = "There were 5 open incidents.";
    // The table goes on after a page break: its header again, or rows of its width without one.
    let again = format!(
        "{TABLES}\n\nPage 2\n\n| Incident | Team | Severity |\n|---|---|---|\n| Stale cache | Platform | Low |"
    );
    assert_eq!(one(five, &again), Absent);
    let rows = format!("{TABLES}\n-- page 2 --\n| Stale cache | Platform | Low |");
    assert_eq!(one(five, &rows), Absent);
    // A repeated header, a row listed twice, a struck, negated, hedged or placeholder row.
    for row in [
        "| Incident | Team | Severity |",
        "| Login outage | Auth | Low |",
        "| ~~Stale cache~~ | Platform | Low |",
        "| Stale cache | Platform | not an incident |",
        "| Stale cache | Platform | may be closed |",
        "| Vacant | Platform | Low |",
        "| Other | Platform | Low |",
    ] {
        let t = TABLES.replace("| Slow search | Search | Low |", row);
        assert_eq!(one(five, &t), Absent, "{row}");
    }
    // Another column names the captioned thing; a line below says only some rows are shown.
    let opened = TABLES.replace("| Severity |", "| Opened |");
    assert_eq!(one(five, &opened), Absent);
    let shown = TABLES.replace(
        "| **Total** |  |  |",
        "| **Total** |  |  |\nShowing the first 3 of many.",
    );
    assert_eq!(one(five, &shown), Absent);
    // A template in a code fence; a number that names a row.
    let fenced = format!("```\n{TABLES}\n```");
    assert_eq!(one(five, &fenced), Absent);
    assert_eq!(one("Open incident 5 was reported.", TABLES), Absent);
    // None of these block the count of a plain table.
    assert_eq!(one(five, TABLES), RowsConflict);
}

#[test]
fn g11_misquote() {
    use GroundRule::*;
    assert_eq!(
        one(
            "The CEO said \"we are building for the short term\"",
            REPORT
        ),
        Misquote
    );
    let r = |q: &str, src: &str| one(&format!("She said \"{q}\""), src);
    let firm = "We are not selling the company this year.";
    // An inserted or a removed "not" changes the length: never a misquote.
    assert_eq!(r("we are not building for the long term", REPORT), Absent);
    assert_eq!(r("we are selling the company this year", firm), Absent);
    // Two near windows: which one was meant is unknown.
    let twice = "We are building for the long term. We are building for the next term.";
    assert_eq!(r("we are building for the short term", twice), Absent);
    // Contractions, numbers, spelling variants, inflections and edited quotes are not different wordings.
    assert_eq!(r("we're building for the long term", REPORT), Absent);
    assert_eq!(r("we aren't selling the company this year", firm), Absent);
    let hired = "We hired 12 engineers this past quarter.";
    assert_eq!(
        r("we hired twelve engineers this past quarter", hired),
        Absent
    );
    let org = "We will organise the team around customers.";
    assert_eq!(r("we will organize the team around customers", org), Absent);
    assert_eq!(
        r("we will organised the team around customers", org),
        Absent
    );
    assert_eq!(r("[we] are building for the short term", REPORT), Absent);
    assert_eq!(r("we are building … for the short term", REPORT), Absent);
    // Under six words; the substituted word elsewhere in the sentence.
    assert_eq!(r("building for the short term", REPORT), Absent);
    let both = "We are building for the long term, not the short one.";
    assert_eq!(r("we are building for the short term", both), Absent);
    // A partial trace never contradicts a quote; its near window still blocks one in an app source.
    let q = "She said \"we are building for the short term\"";
    assert_eq!(run_docs(q, &[(REPORT, PARTIAL)])[0].1, Absent);
    let next = "We are building for the next term.";
    assert_eq!(
        run_docs(q, &[(REPORT, Origin::App), (next, PARTIAL)])[0].1,
        Absent
    );
}

#[test]
fn g11_the_source_must_quote_the_claims_speaker_plainly() {
    use GroundRule::*;
    let ceo = |q: &str| format!("The CEO said \"{q}\".");
    let q = "we will cut costs sharply next year";
    let near = "we will cut costs slightly next year";
    // The source's own words are no quotation of the CEO: they neither verify nor misquote one. They verify a quote
    // the claim gives to no one or to the document itself.
    let own = format!("Our view: {q}.");
    assert_eq!(one(&ceo(q), &own), Absent);
    assert_eq!(one(&ceo(near), &own), Absent);
    assert_eq!(one(&format!("The report says \"{q}\"."), &own), Found);
    // Another speaker's words, or a quote the source frames as hypothetical or denied.
    for src in [
        format!("A rival said \"{q}\"."),
        format!("If asked, the CEO would say \"{q}\"."),
        format!("The CEO never said \"{q}\"."),
        format!("The CFO said \"{q}\" but the CEO said \"we will hold costs flat next year\"."),
    ] {
        assert_eq!(one(&ceo(q), &src), Absent, "{src}");
        assert_eq!(one(&ceo(near), &src), Absent, "{src}");
    }
    // Attributed plainly, before or after, or by a pronoun after the speaker was named.
    for src in [
        ceo(q),
        format!("\"{q},\" the CEO said."),
        format!("The CEO took questions. She added \"{q}\"."),
    ] {
        assert_eq!(one(&ceo(q), &src), Found, "{src}");
        assert_eq!(one(&ceo(near), &src), Misquote, "{src}");
    }
    // A quote wrapped over two lines is found; a misquote must lie in one line.
    let wrapped = "The CEO said \"we will cut costs sharply\nnext year\".";
    assert_eq!(one(&ceo(q), wrapped), Found);
    assert_eq!(one(&ceo(near), wrapped), Absent);
    // A claim that denies or hedges the quote is not checked; a fixed typo is not a different wording.
    assert_eq!(
        one(&format!("The CEO did not say \"{q}\"."), &ceo(q)),
        Hedged
    );
    assert_eq!(
        one(
            &ceo("patients and staff were moved east"),
            &ceo("patients adn staff were moved east")
        ),
        Absent
    );
}

#[test]
fn g14_echoes_and_blockers() {
    use GroundRule::*;
    let own = [
        "notes.md",
        "# Notes\nRevenue grew 12% this quarter.\n",
        "revenue grew 12% in Europe",
    ];
    // A line the agent wrote, read back, or one holding its query; not an unrelated one.
    let back = "     1\t# Notes\n     2\tRevenue grew 12% this quarter.";
    assert!(echoes(back, &own));
    assert!(echoes(
        "Query: revenue grew 12% in Europe\nNo results.",
        &own
    ));
    assert!(!echoes("# Notes\nChurn was 3%.", &own));
    // A marked or trailing cut.
    assert!(looks_cut("Revenue grew 8%.\n[output truncated]"));
    assert!(looks_cut("Revenue grew 8% …"));
    assert!(!looks_cut("Revenue grew 8%."));
    // Echoed text, an elided sentence or a fenced table never verifies, but blocks an app source's conflict.
    let app = "Revenue grew 8% this quarter.";
    let claim = "Revenue grew 12% this quarter.";
    let echo = [(app, Origin::App), (back, Origin::Echo)];
    assert_eq!(run_docs(claim, &echo)[0].1, Ambiguous);
    assert_eq!(run_docs(claim, &[(back, Origin::Echo)])[0].1, Ambiguous);
    assert_eq!(
        one(claim, &format!("{app}\n… revenue grew 11% this quarter …")),
        Ambiguous
    );
    assert_eq!(one(claim, "… revenue grew 12% this quarter …"), Ambiguous);
    let two = "Open incidents\n| Incident |\n|---|\n| A |\n| B |";
    let fenced =
        format!("{two}\n\n```\nOpen incidents\n| Incident |\n|---|\n| A |\n| B |\n| C |\n```");
    assert_eq!(one("There were 3 open incidents.", two), RowsConflict);
    assert_eq!(one("There were 3 open incidents.", &fenced), Absent);
    // A quote in echoed text blocks a misquote and never verifies.
    let said = "The CEO said \"we will cut costs sharply next year\".";
    let near = "The CEO said \"we will cut costs slightly next year\".";
    assert_eq!(run_docs(said, &[(said, Origin::Echo)])[0].1, Absent);
    assert_eq!(
        run_docs(near, &[(said, Origin::App), (near, Origin::Echo)])[0].1,
        Absent
    );
}

#[test]
fn g14_trace_sources() {
    use GroundRule::*;
    let full = Origin::Trace {
        conflicts: true,
        cut: false,
    };
    let src = "Revenue grew 8%.";
    // A partial trace verifies but never contradicts.
    assert_eq!(run_docs("Revenue grew 8%.", &[(src, PARTIAL)])[0].1, Found);
    assert_eq!(
        run_docs("Revenue grew 12%.", &[(src, PARTIAL)])[0].1,
        Ambiguous
    );
    assert_eq!(run_docs("Revenue grew 12%.", &[(src, full)])[0].1, Conflict);
    // Its values still count as stated anywhere, and its disagreement still blocks an app source's conflict.
    let other = "Revenue grew 9%.";
    assert_eq!(
        run_docs("Revenue grew 12%.", &[(src, Origin::App), (other, PARTIAL)])[0].1,
        Ambiguous
    );
    assert_eq!(
        run_docs("Revenue grew 12%.", &[(src, Origin::App), (src, PARTIAL)])[0].1,
        Conflict
    );
    let docs = [Doc {
        name: "trace:get_doc#0",
        text: src,
        origin: PARTIAL,
    }];
    assert_eq!(inputs(&docs, &privacy())["sources"][0]["from"], "trace");
    let app = Doc {
        origin: Origin::App,
        ..docs[0]
    };
    assert!(
        inputs(&[app], &privacy())["sources"][0]
            .get("from")
            .is_none()
    );
}

fn sentence() -> impl Strategy<Value = String> {
    let subj = prop::sample::select(vec![
        "Revenue",
        "Churn",
        "Headcount",
        "The Berlin office",
        "Sales",
    ]);
    let verb = prop::sample::select(vec![
        "grew",
        "fell",
        "was",
        "reached",
        "dropped to",
        "reopened in",
    ]);
    let val = prop::sample::select(vec![
        "8%",
        "12%",
        "3%",
        "$4.2M",
        "$5 million",
        "May",
        "March",
        "2019",
        "three",
        "40",
    ]);
    (subj, verb, val).prop_map(|(s, v, x)| format!("{s} {v} {x}."))
}

proptest! {
    /// §16.4: adding a source sentence that states the claimed value never yields CONTRADICTED.
    #[test]
    fn stating_the_claim_never_contradicts(claim in sentence(), noise in prop::collection::vec(sentence(), 0..6)) {
        let mut src = noise.join("\n");
        src.push('\n');
        src.push_str(&claim);
        for (_, rule) in run(&claim, &src) {
            prop_assert_ne!(rule.verdict(), Verdict::Contradicted);
        }
    }

    /// §16.4: an approximate, hedged or negated claim is never CONTRADICTED.
    #[test]
    fn qualified_claims_never_contradict(claim in sentence(), noise in prop::collection::vec(sentence(), 1..6),
                                         q in prop::sample::select(vec!["about ", "nearly ", "may have ", "did not "])) {
        let src = noise.join("\n");
        let (s, rest) = claim.split_once(' ').unwrap();
        let qualified = format!("{s} {q}{rest}");
        for (_, rule) in run(&qualified, &src) {
            prop_assert_ne!(rule.verdict(), Verdict::Contradicted);
        }
    }

    /// §17.3: adding a table row or a sentence that states the claimed count never yields CONTRADICTED.
    #[test]
    fn stating_the_count_never_contradicts(rows in prop::collection::vec(prop::sample::select(vec!["Login", "Search", "Billing", "Total", "", "Grand total"]), 0..8),
                                           n in 2u32..10, q in prop::sample::select(vec!["", "at least ", "over ", "about "])) {
        let mut table = String::from("Open incidents\n| Incident | Team |\n|---|---|\n");
        for r in &rows {
            table.push_str(&format!("| {r} | Auth |\n"));
        }
        let claim = format!("There were {q}{n} open incidents.");
        let row = format!("{table}| Other | {n} |\n");
        let sentence = format!("{table}\nThere were {n} open incidents.");
        for src in [row, sentence] {
            for (_, rule) in run(&claim, &src) {
                prop_assert_ne!(rule.verdict(), Verdict::Contradicted, "{}", src);
            }
        }
        if !q.is_empty() {
            for (_, rule) in run(&claim, &table) {
                prop_assert_eq!(rule.verdict(), Verdict::Unverifiable);
            }
        }
    }

    /// §17.3: a quote stated verbatim in the source, or one with a word inserted or removed, is never CONTRADICTED.
    #[test]
    fn stating_the_quote_never_contradicts(words in prop::collection::vec(prop::sample::select(vec!["we", "are", "not", "building", "for", "the", "long", "short", "term", "growth"]), 6..10),
                                           noise in prop::collection::vec(sentence(), 0..4), at in 0usize..10) {
        let quote = words.join(" ");
        let claim = format!("She said \"{quote}\"");
        let mut edited = words.clone();
        if at < edited.len() { edited.remove(at); } else { edited.insert(at % 6, "not"); }
        for extra in [quote.clone(), edited.join(" ")] {
            let mut src = noise.join("\n");
            src.push('\n');
            src.push_str(&extra);
            for (_, rule) in run(&claim, &src) {
                if extra == quote {
                    prop_assert_eq!(rule, GroundRule::Found);
                } else {
                    prop_assert_ne!(rule, GroundRule::Misquote, "{}", src);
                }
            }
        }
    }

    /// `observe` is deterministic up to its timestamp.
    #[test]
    fn deterministic(claim in sentence(), noise in prop::collection::vec(sentence(), 0..6)) {
        let src = noise.join("\n");
        prop_assert_eq!(run(&claim, &src), run(&claim, &src));
    }
}
