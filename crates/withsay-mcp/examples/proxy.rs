//! The proxy without a ledger, for manual runs and process-level tests:
//! `cargo run -p withsay-mcp --example proxy -- [--read T]… [--write T]… -- CMD [ARGS…]`.
//! `report_completion` is answered with `withsay: not recorded (…)` naming the trace size.

fn main() {
    let mut o = withsay_mcp::Options {
        session: "mcp-example".into(),
        ..Default::default()
    };
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match (a.as_str(), args.next()) {
            ("--", first) => {
                o.upstream = first.into_iter().chain(args.by_ref()).collect();
            }
            ("--read", Some(t)) => o.read.push(t),
            ("--write", Some(t)) => o.write.push(t),
            _ => {
                eprintln!("usage: proxy [--read TOOL]… [--write TOOL]… -- CMD [ARGS…]");
                std::process::exit(64);
            }
        }
    }
    let mut witness = |p: serde_json::Value| {
        let n = p["trace"]["calls"].as_array().map_or(0, Vec::len);
        Err(format!("example proxy has no ledger; trace has {n} calls"))
    };
    let code = withsay_mcp::run(&o, std::io::stdin(), std::io::stdout(), &mut witness)
        .unwrap_or_else(|e| {
            eprintln!("proxy: {e}");
            1
        });
    std::process::exit(code);
}
