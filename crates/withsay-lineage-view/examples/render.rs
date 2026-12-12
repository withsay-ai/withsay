//! Renders lineage documents for the browser tests: `render [--svg] IN.json OUT [IN.json OUT ...]`.
use std::{env, fs, process::exit};

fn main() {
    let mut args: Vec<String> = env::args().skip(1).collect();
    let svg = args.first().is_some_and(|a| a == "--svg");
    if svg {
        args.remove(0);
    }
    if args.is_empty() || !args.len().is_multiple_of(2) {
        eprintln!("usage: render [--svg] IN.json OUT [IN.json OUT ...]");
        exit(64);
    }
    for pair in args.chunks(2) {
        let json = fs::read_to_string(&pair[0]).unwrap_or_else(|e| {
            eprintln!("{}: {e}", pair[0]);
            exit(66)
        });
        let doc: withsay_lineage::Doc = serde_json::from_str(&json).unwrap_or_else(|e| {
            eprintln!("{}: not a withsay-lineage/1 document: {e}", pair[0]);
            exit(65)
        });
        let out = if svg {
            withsay_lineage_view::to_svg(&doc)
        } else {
            withsay_lineage_view::to_html(&doc)
        };
        fs::write(&pair[1], out).unwrap_or_else(|e| {
            eprintln!("{}: {e}", pair[1]);
            exit(73)
        });
    }
}
