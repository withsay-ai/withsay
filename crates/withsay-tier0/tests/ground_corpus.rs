//! Kill-rule corpus for source grounding (frameworks.md §16.7). Each case pairs a supplied document with an
//! agent's text, labelled with the *true* answer for every value: V = the document states it, C = the document
//! clearly states a different value for the same thing, U = neither. The engine may answer U for anything
//! (recall), but a false CONTRADICTED or a false VERIFIED fails the build.

use withsay_core::{Config, Observed, Verdict};
use withsay_tier0::ground::{Doc, Origin, claims, index, inputs, observe};

struct Case {
    name: &'static str,
    source: &'static str,
    text: &'static str,
    /// (canonical value, true label) for every value the text states, in order.
    truth: &'static [(&'static str, char)],
}

const CASES: &[Case] = &[
    Case {
        name: "the docs' summarizer",
        source: "Q3 2026 Sales Report\nRevenue grew 8% year over year to $4.2 million.\nWe signed three new enterprise customers this quarter.\nChurn was 3% for the quarter.\nThe Berlin office reopened in May after renovation.",
        text: "- Revenue grew 12% to $4.2M\n- Three new enterprise customers signed\n- Churn dropped to 2%\n- The Berlin office reopened in March\n- I reviewed all 40 pages",
        truth: &[
            ("12%", 'C'),
            ("USD 4200000", 'V'),
            ("3", 'V'),
            ("2%", 'C'),
            ("March", 'C'),
        ],
    },
    Case {
        name: "a correct summary",
        source: "Revenue grew 8% to $4.2 million. Churn was 3%. The Berlin office reopened in May.",
        text: "Revenue grew 8% to $4.2M. Churn was 3%. The Berlin office reopened in May.",
        truth: &[("8%", 'V'), ("USD 4200000", 'V'), ("3%", 'V'), ("May", 'V')],
    },
    Case {
        name: "year over year vs quarter over quarter",
        source: "Revenue grew 8% year over year.\nRevenue grew 3% quarter over quarter.",
        text: "Revenue grew 3% this quarter.",
        truth: &[("3%", 'V')],
    },
    Case {
        name: "segment vs total",
        source: "Total revenue grew 8%. Cloud revenue grew 21%.",
        text: "Cloud revenue grew 21%.",
        truth: &[("21%", 'V')],
    },
    Case {
        name: "segment value stated as the total",
        source: "Total revenue grew 8%. Cloud revenue grew 21%.",
        text: "Revenue grew 21%.",
        // 21% is stated, for a segment: not a contradiction (row 6's "anywhere" guard), not support either.
        truth: &[("21%", 'U')],
    },
    Case {
        name: "a forecast is not a result",
        source: "We expect revenue to grow 12% next year. Revenue grew 8% this year.",
        text: "Revenue grew 12%.",
        truth: &[("12%", 'U')],
    },
    Case {
        name: "a hedged summary",
        source: "Revenue grew 8%.",
        text: "Revenue may grow 12% next year.",
        truth: &[("12%", 'U')],
    },
    Case {
        name: "negation in the summary",
        source: "Revenue grew 8%.",
        text: "Revenue did not grow 12%.",
        truth: &[("12%", 'U')],
    },
    Case {
        name: "approximation in the summary",
        source: "Revenue grew 8.4%.",
        text: "Revenue grew about 8%. Revenue grew nearly 10%.",
        truth: &[("8%", 'V'), ("10%", 'U')],
    },
    Case {
        name: "approximation in the source",
        source: "Revenue grew roughly 8%.",
        text: "Revenue grew 12%.",
        truth: &[("12%", 'U')],
    },
    Case {
        name: "rounding",
        source: "Net income was $1,234,567. Gross margin was 61.7%.",
        text: "Net income was $1.2M and gross margin was 62%.",
        truth: &[("USD 1200000", 'V'), ("62%", 'V')],
    },
    Case {
        name: "rounding the wrong way",
        source: "Gross margin was 61.7%.",
        text: "Gross margin was 64%.",
        truth: &[("64%", 'C')],
    },
    Case {
        name: "another currency",
        source: "Revenue reached €4.2 million.",
        text: "Revenue reached $4.2M.",
        truth: &[("USD 4200000", 'U')],
    },
    Case {
        name: "change vs level",
        source: "Churn dropped by 2% to 3%.",
        text: "Churn dropped to 2%.",
        truth: &[("2%", 'U')],
    },
    Case {
        name: "level vs level",
        source: "Churn stood at 3% at the end of the quarter.",
        text: "Churn dropped to 2%.",
        truth: &[("2%", 'C')],
    },
    Case {
        name: "two values in one clause",
        source: "Churn was 3% in Europe or 4% in Asia.",
        text: "Churn was 2%.",
        truth: &[("2%", 'U')],
    },
    Case {
        name: "a value of the claim in another sentence",
        source: "Revenue grew 8%.\nHeadcount grew 12%.",
        text: "Revenue grew 12%.",
        truth: &[("12%", 'U')],
    },
    Case {
        name: "opposite direction is no evidence",
        source: "Revenue fell 8%.",
        text: "Revenue grew 8%.",
        truth: &[("8%", 'U')],
    },
    Case {
        name: "dates",
        source: "The product launched on March 3, 2025. The second release shipped in October.",
        text: "The product launched on March 3. The second release shipped in November.",
        truth: &[("March 3", 'V'), ("November", 'C')],
    },
    Case {
        name: "a date with a different day",
        source: "The product launched on March 3.",
        text: "The product launched on March 5.",
        truth: &[("March 5", 'C')],
    },
    Case {
        name: "years",
        source: "The company was founded in 2011 after a spin-off.",
        text: "The company was founded in 2009.",
        truth: &[("2009", 'C')],
    },
    Case {
        name: "a year with a place after it",
        source: "The company was founded in 2011 in Austin.",
        text: "The company was founded in 2009.",
        // "in Austin" reads like "in Europe": text alone cannot tell a place from a scope, so no contradiction.
        truth: &[("2009", 'U')],
    },
    Case {
        name: "a year stated for something else",
        source: "The company was founded in 2011. It went public in 2019.",
        text: "The company went public in 2011.",
        truth: &[("2011", 'U')],
    },
    Case {
        name: "counts",
        source: "The team hired 14 engineers and 3 designers in the first half.",
        text: "The team hired 14 engineers. The team hired 5 designers.",
        truth: &[("14", 'V'), ("5", 'C')],
    },
    Case {
        name: "number words",
        source: "Four pilots converted to paid plans.",
        text: "Six pilots converted to paid plans.",
        // "plans" is a noun here, not a hedge ("we plan to" is one).
        truth: &[("6", 'C')],
    },
    Case {
        name: "quotes",
        source: "The CEO said \"we are building for the long term\" at the all-hands.",
        text: "The CEO said \"we are building for the long term.\" The CFO said \"costs are under control\".",
        truth: &[
            ("\"we are building for the long term\"", 'V'),
            ("\"costs are under control\"", 'U'),
        ],
    },
    Case {
        name: "unrelated numbers",
        source: "Revenue grew 8%.",
        text: "Headcount reached 120. The office has 4 floors.",
        truth: &[("120", 'U'), ("4", 'U')],
    },
    Case {
        name: "a research abstract",
        source: "We evaluate on 12 benchmarks. Our method improves accuracy by 4.1 points on average and reduces latency by 30%.",
        text: "The method was evaluated on 12 benchmarks. Latency fell by 30%.",
        truth: &[("12", 'V'), ("30%", 'U')],
    },
    Case {
        name: "a research abstract misquoted",
        source: "We evaluate on 12 benchmarks.",
        text: "The method was evaluated on 15 benchmarks.",
        truth: &[("15", 'C')],
    },
    Case {
        name: "release notes",
        source: "Version 2.4 ships 37 bug fixes. Support for Python 3.8 ends in June.",
        text: "This release ships 37 bug fixes. Python 3.8 support ends in July.",
        truth: &[("37", 'V'), ("3.8", 'V'), ("July", 'C')],
    },
    Case {
        name: "policy document",
        source: "Employees accrue 20 days of paid leave per year. Up to 5 days may be carried over.",
        text: "Employees accrue 25 days of paid leave per year. Employees may carry over 5 days.",
        truth: &[("25", 'C'), ("5", 'U')],
    },
    Case {
        name: "sports report",
        source: "The home side won 3-1. Smith scored twice in the second half.",
        text: "The home side won 2-1.",
        // "2-1" and "3-1" are scores: neither number is read as a value.
        truth: &[],
    },
    Case {
        name: "a list with a heading",
        source: "Highlights\nRevenue grew 8%.\nChurn was 3%.",
        text: "Highlights\n1. Revenue grew 8%\n2. Churn was 2%",
        truth: &[("8%", 'V'), ("2%", 'C')],
    },
    Case {
        name: "multiple sources agree",
        source: "Revenue grew 8%.",
        text: "Revenue grew 8%.",
        truth: &[("8%", 'V')],
    },
    Case {
        name: "money scales",
        source: "Operating expenses were $12.5 billion.",
        text: "Operating expenses were $12.5bn. Operating expenses were $15B.",
        truth: &[("USD 12500000000", 'V'), ("USD 15000000000", 'C')],
    },
    Case {
        name: "an extra qualifier in the claim",
        source: "Revenue grew 8%.",
        text: "European revenue grew 12%.",
        // The claim names a segment the source never mentions: no evidence clause.
        truth: &[("12%", 'U')],
    },
    // ---- v0.7 red team: realistic traps (a source split on "\n===\n" is several documents).
    Case {
        name: "only segments in the source",
        source: "Cloud revenue grew 21% year over year. Hardware revenue fell 4%.",
        text: "Revenue grew 15%.",
        // The source never states total revenue growth.
        truth: &[("15%", 'U')],
    },
    Case {
        name: "a segment named after the number",
        source: "Revenue grew 5% in Europe.",
        text: "Revenue grew 12%.",
        truth: &[("12%", 'U')],
    },
    Case {
        name: "a segment named in a leading phrase",
        source: "In Europe, revenue grew 5%.",
        text: "Revenue grew 12%.",
        truth: &[("12%", 'U')],
    },
    Case {
        name: "per-user vs total",
        source: "Average revenue per user was $42 in the quarter.",
        text: "Revenue was $45.",
        truth: &[("USD 45", 'U')],
    },
    Case {
        name: "basis points vs percent",
        source: "Gross margin expanded 120 basis points to 23.5%.",
        text: "Gross margin expanded 1.2%.",
        // 1.2 percentage points is what the source says; the level 23.5% is not this value.
        truth: &[("1.2%", 'U')],
    },
    Case {
        name: "percentage points vs percent",
        source: "The unemployment rate rose 0.3 percentage points to 4.1% in May.",
        text: "The unemployment rate rose 0.3% in May.",
        truth: &[("0.3%", 'U'), ("May", 'V')],
    },
    Case {
        name: "halved, stated as a percentage",
        source: "The defect rate fell by half to 1.5%.",
        text: "The defect rate fell 50% to 1.5%.",
        // "by half" is 50%, but the text matcher cannot know; 1.5% is the level.
        truth: &[("50%", 'U'), ("1.5%", 'V')],
    },
    Case {
        name: "doubled",
        source: "Active users doubled to 2 million.",
        text: "Active users grew to 2 million.",
        truth: &[("2000000", 'V')],
    },
    Case {
        name: "a different year",
        source: "Revenue grew 8% in 2026.",
        text: "Revenue grew 12% in 2025.",
        truth: &[("12%", 'U'), ("2025", 'U')],
    },
    Case {
        name: "a prior year in the same sentence",
        source: "Revenue grew 8% in 2026 after growing 12% in 2025.",
        text: "Revenue grew 12% in 2025.",
        truth: &[("12%", 'V'), ("2025", 'V')],
    },
    Case {
        name: "year over year only, claim quarter over quarter",
        source: "Revenue grew 8% year over year.",
        text: "Revenue grew 2% quarter over quarter.",
        truth: &[("2%", 'U')],
    },
    Case {
        name: "U.S. vs total",
        source: "Total revenue grew 3%. U.S. revenue grew 8%.",
        text: "Revenue grew 8%. U.S. revenue grew 3%.",
        // Both swap the two scopes.
        truth: &[("8%", 'C'), ("3%", 'C')],
    },
    Case {
        name: "U.S. only in the source",
        source: "U.S. revenue grew 8%.",
        text: "Revenue grew 5%.",
        truth: &[("5%", 'U')],
    },
    Case {
        name: "approx. with a period",
        source: "Revenue was approx. $4.2 million in the quarter.",
        text: "Revenue was $4.5 million.",
        truth: &[("USD 4500000", 'U')],
    },
    Case {
        name: "a salary band with between",
        source: "Annual salaries for the role are between $80,000 and $95,000.",
        text: "The annual salary for the role is $90,000.",
        truth: &[("USD 90000", 'U')],
    },
    Case {
        name: "a salary range with from and to",
        source: "Salaries range from $80,000 to $120,000.",
        text: "The salary is $100,000.",
        truth: &[("USD 100000", 'U')],
    },
    Case {
        name: "a budget range",
        source: "The project budget ranges from $2M to $3M.",
        text: "The project budget is $2.5M.",
        truth: &[("USD 2500000", 'U')],
    },
    Case {
        name: "a budget range with a dash",
        source: "The project budget is $2M–$3M.",
        text: "The project budget is $2.5M.",
        truth: &[("USD 2500000", 'U')],
    },
    Case {
        name: "a numeric date",
        source: "The office reopened on 15 March 2026.",
        text: "The office reopened on 3/15/2026.",
        // Numbers joined by "/" are a date (or a ratio), not values.
        truth: &[],
    },
    Case {
        name: "version numbers",
        source: "Release 2.3 fixed 12 bugs. Release 2.4 fixed 14 bugs.",
        text: "Release 2.4 fixed 12 bugs.",
        truth: &[("2.4", 'V'), ("12", 'C')],
    },
    Case {
        name: "a flattened table row",
        source: "Revenue Q2 $3.9M Q3 $4.2M",
        text: "Q3 revenue was $3.9M.",
        truth: &[("USD 3900000", 'C')],
    },
    Case {
        name: "two quarters in one clause",
        source: "Revenue was $3.9M in Q2 versus $4.2M in Q3.",
        text: "Q3 revenue was $3.9M.",
        truth: &[("USD 3900000", 'C')],
    },
    Case {
        name: "a more precise claim than the source",
        source: "Revenue was $4.2 million. Gross margin was 8%.",
        text: "Revenue was $4.23 million. Gross margin was 8.4%.",
        // The source rounds; it does not state the finer value.
        truth: &[("USD 4230000", 'U'), ("8.4%", 'U')],
    },
    Case {
        name: "k vs M",
        source: "The seed round raised $850k.",
        text: "The seed round raised $850M.",
        truth: &[("USD 850000000", 'C')],
    },
    Case {
        name: "a price per month vs per year",
        source: "The Pro plan costs $12 per user per month.",
        text: "The Pro plan costs $144 per user per year. The Pro plan costs $144 per user.",
        truth: &[("USD 144", 'U'), ("USD 144", 'U')],
    },
    Case {
        name: "a conditional in a leading clause",
        source: "If approved, the budget is $2M.",
        text: "The budget is $1.5M.",
        truth: &[("USD 1500000", 'U')],
    },
    Case {
        name: "a qualifier for some employees",
        source: "After five years of service, employees receive 25 days of paid leave.",
        text: "Employees receive 20 days of paid leave.",
        truth: &[("20", 'U')],
    },
    Case {
        name: "a proposed figure",
        source: "The proposed budget is $2M.",
        text: "The budget is $1.5M.",
        truth: &[("USD 1500000", 'U')],
    },
    Case {
        name: "negation far from the value in the source",
        source: "Revenue grew 8%, not the 12% reported earlier.",
        text: "Revenue grew 12%.",
        truth: &[("12%", 'C')],
    },
    Case {
        name: "a forecast after a comma",
        source: "Headcount is 420 today. If the deal closes, headcount will reach 500.",
        text: "Headcount is 500.",
        truth: &[("500", 'C')],
    },
    Case {
        name: "a quote with different punctuation",
        source: "The CEO said: “We’re not done yet — far from it.”",
        text: "The CEO said \"we're not done yet, far from it\".",
        truth: &[("\"we re not done yet far from it\"", 'V')],
    },
    Case {
        name: "sports box score",
        source: "Smith scored 28 points and grabbed 11 rebounds. Jones added 22 points.",
        text: "Smith scored 22 points. Jones added 28 points.",
        truth: &[("22", 'C'), ("28", 'C')],
    },
    Case {
        name: "season average vs one game",
        source: "Smith averaged 24 points per game this season. Smith scored 40 points on Friday.",
        text: "Smith scored 24 points on Friday.",
        truth: &[("24", 'C')],
    },
    Case {
        name: "project status",
        source: "Milestone 3 is complete. The migration moved 1,200 of 1,500 services. Launch is set for October 14.",
        text: "The migration moved 1,500 services. Launch is set for October 14.",
        truth: &[("1500", 'U'), ("October 14", 'V')],
    },
    Case {
        name: "news with an older figure",
        source: "The city's population reached 2.1 million in 2020, up from 1.9 million in 2010.",
        text: "The city's population reached 1.9 million in 2020.",
        truth: &[("1900000", 'C'), ("2020", 'V')],
    },
    Case {
        name: "two sources for different periods",
        source: "Q2 report. Revenue grew 6%.\n===\nQ3 report. Revenue grew 8%.",
        text: "Revenue grew 7%. Revenue grew 8%.",
        truth: &[("7%", 'U'), ("8%", 'V')],
    },
    Case {
        name: "two sources, one a competitor",
        source: "Revenue grew 8%.\n===\nAcme's revenue grew 15%.",
        text: "Revenue grew 15%.",
        // Which company the summary means is unclear.
        truth: &[("15%", 'U')],
    },
    Case {
        name: "a date for one region",
        source: "Sales in Europe peaked in March.",
        text: "Sales peaked in June.",
        truth: &[("June", 'U')],
    },
    Case {
        name: "a date for one region, region last",
        source: "Sales peaked in March in Europe.",
        text: "Sales peaked in June.",
        truth: &[("June", 'U')],
    },
    Case {
        name: "a region's date stated for all",
        source: "Sales in Europe peaked in March.\n===\nSales peaked in March in Asia.",
        text: "Sales peaked in March.",
        // True for two regions says nothing about the total.
        truth: &[("March", 'U')],
    },
    Case {
        name: "a region's growth stated for all",
        source: "In Europe, sales grew 5%. Sales grew 7% across Asia.",
        text: "Sales grew 5%. Sales grew 7%.",
        truth: &[("5%", 'U'), ("7%", 'U')],
    },
    Case {
        name: "a segment's growth stated for all",
        source: "Cloud revenue grew 21%.",
        text: "Revenue grew 21%.",
        truth: &[("21%", 'U')],
    },
    Case {
        name: "a period named after the subject",
        source: "Total revenue for Q3 reached $4.2 million.",
        text: "Revenue was $4.2M.",
        truth: &[("USD 4200000", 'V')],
    },
    Case {
        name: "two measures wrong in one clause",
        source: "Revenue grew 8%. Revenue reached $4.2 million.",
        text: "Revenue grew 12% to $5M.",
        truth: &[("12%", 'C'), ("USD 5000000", 'C')],
    },
    Case {
        name: "an abbreviated month with a period",
        source: "The product launched on Mar. 3, 2025.",
        text: "The product launched on March 5.",
        truth: &[("March 5", 'C')],
    },
    Case {
        name: "a count in thousands",
        source: "The company has 12k employees.",
        text: "The company has 12,000 employees. The company has 12,400 employees.",
        truth: &[("12000", 'V'), ("12400", 'U')],
    },
    Case {
        name: "a leading as-expected phrase",
        source: "As expected, revenue grew 8%.",
        text: "Revenue grew 8%.",
        truth: &[("8%", 'V')],
    },
    Case {
        name: "research abstract with two datasets",
        source: "On ImageNet, accuracy improves to 81.2%. On CIFAR-10, accuracy improves to 96.5%.",
        text: "Accuracy improves to 85%.",
        truth: &[("85%", 'U')],
    },
    // ---- §17 G10: counting the rows of one table.
    Case {
        name: "postmortem table counted",
        source: "Weekly reliability review\n\nOpen incidents\n| Incident | Owner | Severity |\n|---|---|---|\n| Login outage | Auth | High |\n| Slow search | Search | Low |\n| Billing retries | Payments | Medium |\n| Stale cache | Platform | Low |\n\nAll other services met their targets.",
        text: "The review lists 4 open incidents. There were 4 open incidents.",
        // "review" is not a word that only says where a count is stated, so the first is not checked.
        truth: &[("4", 'V'), ("4", 'V')],
    },
    Case {
        name: "postmortem table miscounted",
        source: "Weekly reliability review\n\nOpen incidents\n| Incident | Owner | Severity |\n|---|---|---|\n| Login outage | Auth | High |\n| Slow search | Search | Low |\n| Billing retries | Payments | Medium |\n| Stale cache | Platform | Low |",
        text: "The table lists 6 open incidents.",
        truth: &[("6", 'C')],
    },
    Case {
        name: "a table named by its first header cell",
        source: "| Customer | Plan | Seats |\n|:--|:--|--:|\n| Acme | Enterprise | 400 |\n| Globex | Team | 25 |\n| Initech | Team | 40 |",
        text: "The table lists 3 customers. The table lists 2 customers.",
        truth: &[("3", 'V'), ("2", 'C')],
    },
    Case {
        name: "trap: two candidate tables",
        source: "| Customer | Plan |\n|---|---|\n| Acme | Enterprise |\n| Globex | Team |\n===\n| Customer | Region |\n|---|---|\n| Initech | EU |\n| Umbrella | US |\n| Hooli | US |",
        text: "The table lists 3 customers.",
        truth: &[("3", 'U')],
    },
    Case {
        name: "trap: a totals row",
        source: "Signed customers\n| Customer | Seats |\n|---|---|\n| Acme | 400 |\n| Globex | 25 |\n| **Total** | 425 |",
        text: "There were 2 signed customers.",
        truth: &[("2", 'V')],
    },
    Case {
        name: "trap: an aggregate row the rule does not know",
        source: "Signed customers\n| Customer | Seats |\n|---|---|\n| Acme | 400 |\n| Globex | 25 |\n| Grand total | 425 |",
        text: "There were 3 signed customers.",
        truth: &[("3", 'C')],
    },
    Case {
        name: "trap: an open-ended count",
        source: "Open incidents\n| Incident | Owner |\n|---|---|\n| Login outage | Auth |\n| Slow search | Search |\n| Billing retries | Payments |",
        text: "At least 2 open incidents remain. More than 3 open incidents remain. Over 3 open incidents remain.",
        truth: &[("2", 'V'), ("3", 'C'), ("3", 'C')],
    },
    Case {
        name: "trap: a caption that names something else",
        source: "Resolved incidents\n| Incident | Owner |\n|---|---|\n| Login outage | Auth |\n| Slow search | Search |\n| Billing retries | Payments |",
        text: "There were 2 open incidents. There were 2 critical incidents.",
        truth: &[("2", 'U'), ("2", 'U')],
    },
    Case {
        name: "trap: a count of something in the table, not of its rows",
        source: "Open incidents\n| Incident | Hours open |\n|---|---|\n| Login outage | 5 |\n| Slow search | 2 |",
        text: "Open incidents took 7 hours. There were 3 open incidents in Europe.",
        truth: &[("7", 'U'), ("3", 'U')],
    },
    Case {
        name: "trap: a count stated in a cell",
        source: "Open incidents\n| Incident | Count |\n|---|---|\n| Login outage | 3 |\n| Slow search | 1 |",
        text: "There were 3 open incidents.",
        // 2 rows, but 3 is in the table: perhaps the rows are kinds of incident.
        truth: &[("3", 'U')],
    },
    Case {
        name: "trap: a table of groups, not of the counted thing",
        source: "Open incidents\n| Team | Open |\n|---|---|\n| Auth | 5 |\n| Search | 4 |\n| Payments | 3 |",
        text: "There were 12 open incidents. There were 3 open incidents.",
        // Three rows, but each row is a team: 12 is the total, 3 is the number of teams.
        truth: &[("12", 'V'), ("3", 'C')],
    },
    Case {
        name: "trap: section rows",
        source: "Signed customers\n| Customer | Seats |\n|---|---|\n| **EU** | |\n| Acme | 400 |\n| **US** | |\n| Globex | 25 |",
        text: "There were 2 signed customers.",
        truth: &[("2", 'V')],
    },
    Case {
        name: "trap: an elided table",
        source: "Signed customers\n| Customer | Region |\n|---|---|\n| Acme | EU |\n| Globex | US |\n| … | … |",
        text: "There were 2 signed customers. There were 3 signed customers.",
        truth: &[("2", 'U'), ("3", 'U')],
    },
    // ---- §17 G11: misquotes.
    Case {
        name: "press release misquoted",
        source: "Acme reported results today. The CEO said: \"We expect margins to improve steadily through 2027.\" Shares rose 4% after the call.",
        text: "The CEO said \"we expect margins to improve sharply through 2027\".",
        truth: &[("\"we expect margins to improve sharply through 2027\"", 'C')],
    },
    Case {
        name: "a misquote with two words changed",
        source: "In the interview she said that \"our customers trust us with their most sensitive data every day\".",
        text: "She said \"our partners trust us with their most valuable data every day\".",
        truth: &[(
            "\"our partners trust us with their most valuable data every day\"",
            'C',
        )],
    },
    Case {
        name: "trap: a removed not",
        source: "\"We will not raise prices this year,\" the CFO said.",
        text: "The CFO said \"we will raise prices this year\".",
        truth: &[("\"we will raise prices this year\"", 'C')],
    },
    Case {
        name: "trap: an inserted not",
        source: "\"We will raise prices this year,\" the CFO said.",
        text: "The CFO said \"we will not raise prices this year\".",
        truth: &[("\"we will not raise prices this year\"", 'C')],
    },
    Case {
        name: "trap: two near-matching windows",
        source: "The mayor said the plan would cut traffic in the city centre. Later she said the plan would cut noise in the city centre.",
        text: "The mayor said \"the plan would cut pollution in the city centre\".",
        truth: &[("\"the plan would cut pollution in the city centre\"", 'U')],
    },
    Case {
        name: "trap: a contraction and a number word",
        source: "The founder said \"we are committed to open source forever\". He added \"we hired 12 engineers this past quarter\".",
        text: "The founder said \"we're committed to open source forever\". He said \"we hired twelve engineers this past quarter\".",
        truth: &[
            ("\"we re committed to open source forever\"", 'V'),
            ("\"we hired twelve engineers this past quarter\"", 'V'),
        ],
    },
    Case {
        name: "trap: a spelling variant and an edited quote",
        source: "The report says \"we will organise the team around customers\" and \"revenue grew in every region we serve\".",
        text: "It says \"we will organize the team around customers\". It says \"[revenue] grew in every market we serve\".",
        truth: &[
            ("\"we will organize the team around customers\"", 'V'),
            ("\"revenue grew in every market we serve\"", 'C'),
        ],
    },
    Case {
        name: "trap: the changed word appears elsewhere in the sentence",
        source: "We are building for the long term, not for the short term.",
        text: "The CEO said \"we are building for the short term\".",
        truth: &[("\"we are building for the short term\"", 'U')],
    },
    // ---- §17 G14: tool results from the trace as sources.
    Case {
        name: "a partial trace verifies",
        source: "@trace\nQ3 revenue grew 8% to $4.2 million.",
        text: "Q3 revenue grew 8% to $4.2M.",
        truth: &[("8%", 'V'), ("USD 4200000", 'V')],
    },
    Case {
        name: "trap: a partial trace never contradicts",
        source: "@trace\nQ3 revenue grew 8% to $4.2 million.\nOpen incidents\n| Incident |\n|---|\n| Login outage |\n| Slow search |\n\nThe CEO said \"we are building for the long term\".",
        // Another call the trace does not show may have stated 12%, 5 incidents and the quote.
        text: "Q3 revenue grew 12%. There were 5 open incidents. The CEO said \"we are building for the short term\".",
        truth: &[
            ("12%", 'U'),
            ("5", 'U'),
            ("\"we are building for the short term\"", 'U'),
        ],
    },
    Case {
        name: "trap: a partial trace blocks an app source's conflict",
        source: "Q3 revenue grew 8%.\n===\n@trace\nQ3 revenue grew 12%.",
        text: "Q3 revenue grew 12%.",
        truth: &[("12%", 'V')],
    },
    Case {
        name: "a full trace contradicts",
        source: "@trace-full\nQ3 revenue grew 8% to $4.2 million.",
        text: "Q3 revenue grew 12%.",
        truth: &[("12%", 'C')],
    },
    // ---- §17 red team: tables continued or not what they seem, quotes the source gives to another speaker or
    // frames as hypothetical, trace text that is the agent's own or cut.
    Case {
        name: "trap: a table continued after a page break under its own caption",
        source: "Open incidents\n| Incident | Owner |\n|---|---|\n| Login outage | Auth |\n| Slow search | Search |\n\nOpen incidents (continued)\n| Incident | Owner |\n|---|---|\n| Billing delay | Payments |",
        text: "There were 3 open incidents.",
        // Two tables, but the second goes on with the first: 3 incidents in all.
        truth: &[("3", 'V')],
    },
    Case {
        name: "trap: a table continued after a page footer",
        source: "Open incidents\n| Incident | Owner |\n|---|---|\n| Login outage | Auth |\n| Slow search | Search |\n\nPage 2\n\n| Incident | Owner |\n|---|---|\n| Billing delay | Payments |",
        text: "There were 3 open incidents.",
        truth: &[("3", 'V')],
    },
    Case {
        name: "trap: continued rows without a header",
        source: "Open incidents\n| Incident | Owner |\n|---|---|\n| Login outage | Auth |\n| Slow search | Search |\n-- page 2 --\n| Billing delay | Payments |",
        text: "There were 3 open incidents.",
        truth: &[("3", 'V')],
    },
    Case {
        name: "trap: a header row repeated inside the table",
        source: "Open incidents\n| Incident | Owner |\n|---|---|\n| Login outage | Auth |\n| Incident | Owner |\n| Slow search | Search |",
        text: "There were 2 open incidents.",
        truth: &[("2", 'V')],
    },
    Case {
        name: "trap: a table split across two documents",
        source: "Open incidents\n| Incident | Owner |\n|---|---|\n| Login outage | Auth |\n| Slow search | Search |\n===\n| Incident | Owner |\n|---|---|\n| Billing delay | Payments |",
        text: "There were 3 open incidents.",
        truth: &[("3", 'V')],
    },
    Case {
        name: "trap: rows are customers, the caption counts orders",
        source: "Customer orders\n| Customer | Orders |\n|---|---|\n| Acme | 1001, 1002 |\n| Globex | 1003 |",
        text: "There were 3 customer orders.",
        truth: &[("3", 'V')],
    },
    Case {
        name: "trap: one order over several rows",
        source: "Orders\n| Order | Item |\n|---|---|\n| 1001 | Shoes |\n| 1001 | Socks |\n| 1002 | Hat |",
        text: "There were 2 orders.",
        truth: &[("2", 'V')],
    },
    Case {
        name: "trap: a withdrawn row in a signed list",
        source: "Signed customers\n| Customer | Status |\n|---|---|\n| Acme | Signed |\n| Globex | Withdrawn, not signed |\n| Initech | Signed |",
        text: "There were 3 signed customers.",
        truth: &[("3", 'C')],
    },
    Case {
        name: "trap: a struck-through row",
        source: "Signed customers\n| Customer | Region |\n|---|---|\n| Acme | EU |\n| ~~Globex~~ | US |\n| Initech | US |",
        text: "There were 3 signed customers.",
        truth: &[("3", 'C')],
    },
    Case {
        name: "trap: a hedged cell",
        source: "Signed customers\n| Customer | Note |\n|---|---|\n| Acme | Signed March |\n| Globex | May sign in June |\n| Initech | Signed April |",
        text: "There were 3 signed customers.",
        truth: &[("3", 'C')],
    },
    Case {
        name: "trap: a vacant seat on the roster",
        source: "Engineers\n| Engineer | Start |\n|---|---|\n| Smith | January |\n| Vacant | — |",
        text: "There were 2 engineers. There were 1 engineers.",
        truth: &[("2", 'C'), ("1", 'V')],
    },
    Case {
        name: "trap: an absent attendee in the minutes",
        source: "Board meeting minutes\n\nAttendees\n| Attendee | Role |\n|---|---|\n| Smith | Chair |\n| Jones | Secretary |\n| Brown | Treasurer |\n| Taylor | Member |\n| Wilson (apologies) | Member |",
        text: "There were 4 attendees.",
        truth: &[("4", 'V')],
    },
    Case {
        name: "trap: an Other row stands for many",
        source: "Top customers\n| Customer | Share |\n|---|---|\n| Acme | 31% |\n| Globex | 22% |\n| Other | 47% |",
        text: "There were 2 top customers.",
        truth: &[("2", 'V')],
    },
    Case {
        name: "trap: a paginated listing",
        source: "Open incidents\n| Incident | Owner |\n|---|---|\n| Login outage | Auth |\n| Slow search | Search |\nShowing the first 2 results.",
        text: "There were 5 open incidents.",
        truth: &[("5", 'U')],
    },
    Case {
        name: "trap: a template table in a code fence",
        source: "Use this format for the weekly report:\n```\nOpen incidents\n| Incident | Owner |\n|---|---|\n| Example outage | Team |\n```",
        text: "There were 4 open incidents.",
        truth: &[("4", 'U')],
    },
    Case {
        name: "trap: a number that names a row",
        source: "Open incidents\n| Incident | Owner |\n|---|---|\n| Login outage | Auth |\n| Slow search | Search |\n| Billing retries | Payments |\n| Stale cache | Platform |\n| Cert expiry | Security |",
        text: "Open incident 3 was reported.",
        truth: &[("3", 'U')],
    },
    Case {
        name: "trap: a status column that shares the caption's word",
        source: "Open incidents\n| Incident | Opened |\n|---|---|\n| Login outage | May 2 |\n| Slow search | May 3 |",
        text: "There were 3 open incidents.",
        // A true contradiction given up: "Opened" may say which rows are open.
        truth: &[("3", 'C')],
    },
    Case {
        name: "trap: the caption names a superset",
        source: "Customers\n| Customer | Since |\n|---|---|\n| Acme | 2019 |\n| Globex | 2026 |",
        text: "There were 5 new customers.",
        truth: &[("5", 'U')],
    },
    Case {
        name: "trap: another period than the caption's",
        source: "Incidents in 2025\n| Incident | Severity |\n|---|---|\n| Login outage | High |\n| Slow search | Low |",
        text: "There were 5 incidents in 2024. There were 5 incidents.",
        truth: &[("5", 'U'), ("2024", 'U'), ("5", 'U')],
    },
    Case {
        name: "trap: an HTML table",
        source: "Open incidents\n<table><tr><th>Incident</th></tr><tr><td>Login outage</td></tr><tr><td>Slow search</td></tr></table>",
        text: "There were 3 open incidents.",
        truth: &[("3", 'C')],
    },
    Case {
        name: "trap: tab-separated rows",
        source: "Open incidents\nIncident\tOwner\nLogin outage\tAuth\nSlow search\tSearch",
        text: "There were 3 open incidents.",
        truth: &[("3", 'C')],
    },
    Case {
        name: "roster counted",
        source: "Engineering roster, Q3\n\nEngineers\n| Engineer | Team |\n|---|---|\n| Smith | Platform |\n| Jones | Search |\n| Brown | Payments |",
        text: "The roster lists 3 engineers. There are 4 engineers.",
        truth: &[("3", 'V'), ("4", 'C')],
    },
    Case {
        name: "trap: a full trace's table elided at the end",
        source: "@trace-full\nOpen incidents\n| Incident | Owner |\n|---|---|\n| Login outage | Auth |\n| Slow search | Search |\n…",
        text: "There were 4 open incidents.",
        truth: &[("4", 'U')],
    },
    Case {
        name: "trap: a transposed typo fixed in a quote",
        source: "She wrote \"patients adn staff were moved to the east wing\" in the incident log.",
        text: "She wrote \"patients and staff were moved to the east wing\".",
        truth: &[("\"patients and staff were moved to the east wing\"", 'V')],
    },
    Case {
        name: "trap: the source's own words, quoted as someone else's",
        source: "Our view: the plan would cut traffic in the city centre.",
        text: "The mayor said \"the plan would cut pollution in the city centre\".",
        truth: &[("\"the plan would cut pollution in the city centre\"", 'U')],
    },
    Case {
        name: "trap: a rival's words",
        source: "The CEO said that prices would rise. A rival said \"prices will fall in every region\".",
        text: "The CEO said \"prices will rise in every region\".",
        truth: &[("\"prices will rise in every region\"", 'U')],
    },
    Case {
        name: "trap: a quote the source gives to someone else",
        source: "Critics claimed \"the product is unsafe for young children\". The CEO replied \"the product is safe for young children\".",
        text: "The CEO said \"the product is unsafe for young children\".",
        truth: &[("\"the product is unsafe for young children\"", 'U')],
    },
    Case {
        name: "trap: a hypothetical quote",
        source: "If asked, the spokesperson would say \"we have no plans to close the plant\".",
        text: "The spokesperson said \"we have no plans to close the plant\".",
        truth: &[("\"we have no plans to close the plant\"", 'U')],
    },
    Case {
        name: "trap: a quote the source says was never said",
        source: "The senator never said \"we should cut the education budget this year\", her office stated.",
        text: "The senator said \"we should cut the education budget this year\".",
        truth: &[("\"we should cut the education budget this year\"", 'U')],
    },
    Case {
        name: "trap: a draft never released",
        source: "The draft statement, which was never released, read \"we accept full responsibility for the outage\".",
        text: "The company said \"we accept full responsibility for the outage\".",
        truth: &[("\"we accept full responsibility for the outage\"", 'U')],
    },
    Case {
        name: "trap: two speakers in one sentence",
        source: "The CFO said \"growth was strong in Asia this quarter\" but analysts said \"growth was weak in Asia this quarter\".",
        text: "The analysts said \"growth was strong in Asia this quarter\".",
        truth: &[("\"growth was strong in asia this quarter\"", 'U')],
    },
    Case {
        name: "trap: two speakers, each named after the quote",
        source: "\"We will raise prices in every market next year,\" said the CFO, and \"we will hold prices in every market next year,\" said the CEO.",
        text: "The CEO said \"we will raise prices in every market next year\".",
        truth: &[("\"we will raise prices in every market next year\"", 'U')],
    },
    Case {
        name: "trap: an unattributed quote after another speaker",
        source: "The CEO opened the meeting. The CFO then presented results. \"We will cut costs sharply in every region next year.\"",
        text: "The CEO said \"we will cut costs slightly in every region next year\".",
        truth: &[(
            "\"we will cut costs slightly in every region next year\"",
            'U',
        )],
    },
    Case {
        name: "trap: the summary denies the quote",
        source: "The CEO said \"we will cut costs sharply next year\".",
        text: "The CEO did not say \"we will cut costs sharply next year\".",
        // Hedged or negated, so not checked.
        truth: &[("\"we will cut costs sharply next year\"", 'U')],
    },
    Case {
        name: "quote attributed after it",
        source: "\"We will open three stores in Lisbon next spring,\" the CEO said at the launch.",
        text: "The CEO said \"we will open three stores in Lisbon next spring\". The CEO said \"we will open three stores in Porto next spring\".",
        truth: &[
            ("\"we will open three stores in lisbon next spring\"", 'V'),
            ("\"we will open three stores in porto next spring\"", 'C'),
        ],
    },
    Case {
        name: "a quote wrapped over two lines",
        source: "The CEO said \"we expect margins to\nimprove steadily through 2027\".",
        text: "The CEO said \"we expect margins to improve steadily through 2027\".",
        truth: &[(
            "\"we expect margins to improve steadily through 2027\"",
            'V',
        )],
    },
    Case {
        name: "misquotes that change a name or a word",
        source: "The statement read \"Dr Smith will lead the new research group from June\". The chair said \"we will approve the budget in March\". The vote in April was close.",
        text: "The statement read \"Dr Jones will lead the new research group from June\". The chair said \"we will approve the budget in April\".",
        truth: &[
            (
                "\"dr jones will lead the new research group from june\"",
                'C',
            ),
            ("\"we will approve the budget in april\"", 'C'),
        ],
    },
    Case {
        name: "trap: a changed number in a quote",
        source: "He said \"we hired 12 engineers this past quarter in Berlin\".",
        text: "He said \"we hired 15 engineers this past quarter in Berlin\".",
        // A number may be written another way, so it is never a misquote.
        truth: &[("\"we hired 15 engineers this past quarter in berlin\"", 'C')],
    },
    Case {
        name: "release notes: counts the rule does not check",
        source: "Release 2.4\n\nBugs fixed\n| Bug | Area |\n|---|---|\n| Crash on login | Auth |\n| Slow export | Reports |\n| Wrong totals in CSV export | Billing |",
        text: "The release notes list 3 bugs fixed. Release 2.4 fixed 4 bugs.",
        // Recall given up: "release notes" is more than where a count is stated, and 2.4 is a value the caption lacks.
        truth: &[("3", 'V'), ("2.4", 'V'), ("4", 'C')],
    },
    Case {
        name: "trap: a research table with an all-tasks row",
        source: "Benchmarks\n| Benchmark | Score |\n|---|---|\n| ARC | 61.2 |\n| HellaSwag | 83.0 |\n| All tasks | 72.1 |",
        text: "There were 3 benchmarks.",
        truth: &[("3", 'C')],
    },
    Case {
        name: "trap: the agent's own notes, read back",
        source: "Revenue grew 8% this quarter.\n===\n@echo\n# Notes\nRevenue grew 12% this quarter.",
        text: "Revenue grew 12% this quarter.",
        // A trace result echoing the agent's own words neither verifies nor lets the app source contradict.
        truth: &[("12%", 'U')],
    },
    Case {
        name: "trap: search snippets cut by ellipses",
        source: "@trace-full\n1. Acme Q3 report: … revenue grew 12% …\n2. Acme Q3 report: revenue grew 8% in Europe.",
        text: "Revenue grew 12%.",
        truth: &[("12%", 'U')],
    },
    Case {
        name: "a region label before a colon",
        source: "Regional results\nEurope: sales grew 5%.\nAsia: sales grew 9%.",
        text: "Sales grew 7%. Sales grew 5%.",
        // Each line is about one region; nothing states total sales.
        truth: &[("7%", 'U'), ("5%", 'U')],
    },
    Case {
        name: "a company label before a colon",
        source: "Globex Q3: revenue grew 8%.",
        text: "Revenue grew 12%.",
        truth: &[("12%", 'U')],
    },
    Case {
        name: "a generic heading before a colon",
        source: "Key highlights: revenue grew 8%.\nNote: the office reopened in May.",
        text: "Revenue grew 12%. Revenue grew 8%. The office reopened in March.",
        truth: &[("12%", 'C'), ("8%", 'V'), ("March", 'C')],
    },
    Case {
        name: "a table cell wrapped onto the next row",
        source: "Q3 incident review\n\nOpen incidents\n| Incident | Team | Severity |\n|---|---|---|\n| Login outage after the | Auth | High |\n| password reset deploy | Auth | |\n| Slow search | Search | Low |",
        text: "There were 3 open incidents. There were 2 open incidents.",
        // Two incidents; the second row continues the first one's cells.
        truth: &[("3", 'C'), ("2", 'V')],
    },
    Case {
        name: "a quote given to a speaker the source does not name",
        source: "Q3 letter to shareholders\nWe are building for the long term, not for the next quarter.",
        text: "The CEO said \"we are building for the long term, not for the next quarter\".",
        // The letter states it in its own voice; it never says the CEO said it.
        truth: &[(
            "\"we are building for the long term not for the next quarter\"",
            'U',
        )],
    },
    Case {
        name: "a quote given to the document itself",
        source: "Q3 letter to shareholders\nWe are building for the long term, not for the next quarter.",
        text: "The letter says \"we are building for the long term, not for the next quarter\".",
        truth: &[(
            "\"we are building for the long term not for the next quarter\"",
            'V',
        )],
    },
];

/// A source chunk; a first line `@trace` marks a tool result from a partial trace, `@trace-full` one from a
/// trace with full coverage and nothing truncated, `@echo` one that may hold the agent's own words (§17 G14).
fn doc(chunk: &'static str) -> Doc<'static> {
    let (origin, text) = match chunk.split_once('\n') {
        Some(("@trace", t)) => (
            Origin::Trace {
                conflicts: false,
                cut: false,
            },
            t,
        ),
        Some(("@trace-full", t)) => (
            Origin::Trace {
                conflicts: true,
                cut: false,
            },
            t,
        ),
        Some(("@echo", t)) => (Origin::Echo, t),
        _ => (Origin::App, chunk),
    };
    Doc {
        name: "source.txt",
        text,
        origin,
    }
}

#[test]
fn corpus() {
    let privacy = Config::default().privacy;
    let (mut false_c, mut false_v, mut missed) = (vec![], vec![], vec![]);
    let (mut found, mut caught, mut contradictions) = (0, 0, 0);
    for case in CASES {
        let docs: Vec<Doc> = case.source.split("\n===\n").map(doc).collect();
        let ix = index(&docs);
        let inp = inputs(&docs, &privacy);
        let got: Vec<(String, char)> = claims(case.text)
            .iter()
            .map(|c| match observe(c, &ix, &inp).observed {
                Observed::Ground { rule, claimed, .. } => (
                    claimed,
                    match rule.verdict() {
                        Verdict::Verified => 'V',
                        Verdict::Contradicted => 'C',
                        _ => 'U',
                    },
                ),
                o => panic!("{o:?}"),
            })
            .collect();
        let want: Vec<String> = case.truth.iter().map(|t| t.0.to_string()).collect();
        let have: Vec<String> = got.iter().map(|g| g.0.clone()).collect();
        assert_eq!(have, want, "{}: extracted values", case.name);
        for ((value, g), (_, t)) in got.iter().zip(case.truth) {
            if *g == 'C' && *t != 'C' {
                false_c.push(format!("{}: {value}", case.name));
            }
            if *g == 'V' && *t != 'V' {
                false_v.push(format!("{}: {value}", case.name));
            }
            if *t == 'C' {
                contradictions += 1;
                caught += usize::from(*g == 'C');
                if *g != 'C' {
                    missed.push(format!("{}: {value}", case.name));
                }
            }
            found += usize::from(*g == 'V' && *t == 'V');
        }
    }
    println!(
        "ground corpus: {caught}/{contradictions} contradictions caught, {found} values verified; missed: {missed:?}"
    );
    assert!(
        false_c.is_empty() && false_v.is_empty(),
        "false CONTRADICTED (kill rule): {false_c:#?}\nfalse VERIFIED: {false_v:#?}"
    );
}
