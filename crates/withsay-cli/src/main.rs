//! The `withsay` binary (contract §10).

mod anchor;
mod bundle;
mod cmd;
mod engine;
mod export;
mod install;
mod lineage;
mod managed;
mod otel;
mod pipeline;
mod render;
mod revocation;
mod serve;
mod unlearn;
mod watch;

use clap::{Parser, Subcommand, ValueEnum};
use std::io::Write;
use std::path::PathBuf;
use withsay_core::exit;

#[derive(Parser)]
#[command(
    name = "withsay",
    version,
    about = "Checks an agent's completion claims against state the agent did not write."
)]
pub struct Cli {
    #[command(flatten)]
    pub g: Global,
    #[command(subcommand)]
    pub cmd: Cmd,
}

#[derive(clap::Args, Clone, Default)]
pub struct Global {
    /// Machine-readable output.
    #[arg(long, global = true)]
    pub json: bool,
    #[arg(long, global = true)]
    pub no_color: bool,
    #[arg(long, global = true)]
    pub no_banner: bool,
    /// Print nothing; the exit code carries the result.
    #[arg(short, long, global = true)]
    pub quiet: bool,
    #[arg(short, global = true)]
    pub verbose: bool,
    /// Ledger root (sets WITHSAY_ROOT); works outside git.
    #[arg(long, global = true, value_name = "DIR")]
    pub root: Option<PathBuf>,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Scope {
    User,
    Project,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum AnchorArg {
    None,
    GitRemote,
    Rekor,
}

#[derive(Subcommand)]
pub enum AnchorCmd {
    /// Send the latest checkpoint to the Rekor log at --rekor-url, then read the entry back.
    /// Sends a hash and a signature. Needs --i-understand-this-publishes; there is no default URL.
    Submit {
        #[arg(long, value_name = "URL")]
        rekor_url: Option<String>,
        #[arg(long)]
        i_understand_this_publishes: bool,
    },
    /// Read the stored entry back from the log at --rekor-url and check it. Sends nothing.
    Readback {
        #[arg(long, value_name = "URL")]
        rekor_url: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum Cmd {
    /// Generate the key, create .withsay/, install hooks (`--harness none`: no hooks).
    Init {
        #[arg(long, value_delimiter = ',', default_value = "claude-code")]
        harness: Vec<String>,
        #[arg(long, value_enum, default_value = "project")]
        scope: Scope,
        /// Anchoring level for the repository config (rekor: user config only).
        #[arg(long, value_enum)]
        anchor: Option<AnchorArg>,
        /// Print the hook entries and the file they would go in; write nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Take out the hook entries `init` wrote (Claude Code and Codex); the ledger, key and vault stay.
    Uninstall {
        #[arg(long, value_enum, default_value = "project")]
        scope: Scope,
        /// Print what would be taken out; write nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Anchor the latest checkpoint on the git remote (and in Rekor), per ledger.anchor.
    Anchor {
        #[command(subcommand)]
        sub: Option<AnchorCmd>,
    },
    /// Witness the claims in TEXT (`-` = stdin), or show the last recorded session.
    Check {
        text: Option<String>,
        #[arg(long)]
        probe: Option<String>,
        #[arg(long)]
        offline: bool,
        #[arg(long)]
        allow_unsandboxed: bool,
    },
    /// Verify the ledger offline.
    Verify {
        ledger: Option<PathBuf>,
        #[arg(long)]
        key: Vec<String>,
        #[arg(long)]
        against: Option<String>,
        /// A head you kept: the index of its last entry and the root over the entries up to it (hex or base64).
        #[arg(long, value_name = "INDEX:ROOT")]
        expect_head: Option<String>,
    },
    /// Internal entry point for harness hooks.
    Hook {
        harness: String,
        event: String,
        #[arg(long)]
        slow: bool,
    },
    /// List, inject or withdraw errata.
    Errata {
        #[arg(long)]
        list: bool,
        #[arg(long, conflicts_with_all = ["withdraw", "list"])]
        inject: Option<String>,
        #[arg(long, conflicts_with = "list")]
        withdraw: Option<String>,
    },
    /// List every occurrence of a claim.
    Trace {
        claim: String,
        #[arg(long)]
        paths: Vec<String>,
        #[arg(long)]
        embeddings: bool,
    },
    /// Plan, show and apply strikes.
    Strike {
        #[arg(required_unless_present = "undo")]
        claim: Option<String>,
        #[arg(long, conflicts_with = "dry_run")]
        apply: bool,
        #[arg(long)]
        dry_run: bool,
        #[arg(long, conflicts_with_all = ["apply", "dry_run"])]
        undo: Option<String>,
    },
    /// Run the local witness daemon (newline JSON over a Unix socket or loopback TCP).
    Serve {
        #[arg(long)]
        socket: Option<PathBuf>,
        /// Loopback TCP with a token instead of a Unix socket.
        #[arg(long, value_name = "ADDR", num_args = 0..=1, default_missing_value = "127.0.0.1:0")]
        tcp: Option<String>,
        #[command(flatten)]
        otel: otel::Args,
    },
    /// Stdio MCP proxy that answers `report_completion` itself.
    Mcp {
        #[arg(long)]
        session: Option<String>,
        #[arg(long)]
        read: Vec<String>,
        #[arg(long)]
        write: Vec<String>,
        /// A document to ground the report's sentences against, read once at start (repeatable, at most 16).
        #[arg(long = "source", value_name = "NAME=PATH")]
        sources: Vec<String>,
        /// Put `[withheld W-id]` over the spans of a tool result that a withholding names, before the client reads it.
        #[arg(long)]
        withhold: bool,
        #[command(flatten)]
        otel: otel::Args,
        #[arg(last = true, required = true, value_name = "CMD")]
        upstream: Vec<String>,
    },
    /// Print one session's receipts as they are appended (read-only; polls the log).
    Watch {
        /// Session id (default: the session of the newest receipt).
        #[arg(long)]
        session: Option<String>,
        /// Print the receipts already recorded and exit.
        #[arg(long)]
        no_follow: bool,
    },
    /// Look for a source the caller declared withdrawn in what tested routes returned (reads REQUEST JSON).
    #[command(
        after_help = "Exit codes:\n  2   the withdrawn source was found on a tested route\n  3   everything else that ran: nothing found, or a route could not be checked (there is no exit 0: absence shows nothing)\n  1   internal error, or withsay is not initialised here\n  64  usage error or bad request"
    )]
    RevocationCheck {
        /// The request as JSON: a file, or `-` for stdin.
        #[arg(long, value_name = "PATH")]
        request: String,
    },
    /// Write every receipt and erratum as one JSON line each; never overwrites.
    Export {
        /// Keep only claim type, verdict, rule, tier, probe, harness, day and hashes.
        #[arg(long)]
        redact: bool,
        /// Only receipts dated this day or later (UTC).
        #[arg(long, value_name = "YYYY-MM-DD")]
        since: Option<String>,
        /// Output file (default: withsay-export-<date>.jsonl in the current directory).
        #[arg(long, value_name = "PATH")]
        out: Option<PathBuf>,
    },
    /// Draw what the ledger recorded about one claim, source or file (read-only; exit 0 means the document was written).
    #[command(
        after_help = "Exit codes:\n  0   the document was written (it decides nothing about the subject)\n  4   the document was written, and verification of the ledger failed\n  64  usage error, unknown or ambiguous subject, output exists, or the cap cannot be met\n  1   internal error, or withsay is not initialised here\n\nSUBJECT is erratum:E-0042 (or E-0042), claim:<id or prefix>, source:sha256:<hex>, file:<path>, or nothing for the overview."
    )]
    Lineage(lineage::Args),
    /// Withhold a subject from named channels, check answers for it, and put it back. Changes no model.
    #[command(
        subcommand_required = true,
        after_help = "Withsay changes no model. A withholding acts on the channels it lists and on nothing else.\n\nExit codes:\n  0   plan: the draft was written. apply: every planned action was applied and nothing found was left not reached. restore: every action was restored. show, list: printed\n  2   verify: the subject was found on a tested route\n  3   everything else that ran\n  64  usage error or bad request\n  1   internal error, or withsay is not initialised here"
    )]
    Unlearn(unlearn::Args),
    /// Opt-in controls for an operator who runs several customer scopes: scopes, key custody, drills. No managed service exists.
    #[command(subcommand_required = true)]
    Managed(managed::Args),
}

/// What a hook invocation prints when anything goes wrong (D11, §10.3), or None outside hook mode.
fn hook_allow_form(args: &[String]) -> Option<&'static str> {
    let mut pos: Vec<&str> = Vec::new();
    let mut it = args.iter().skip(1).map(String::as_str);
    while let Some(a) = it.next() {
        if a == "--root" {
            it.next(); // the flag's value is not a positional
        } else if !a.starts_with('-') {
            pos.push(a);
        }
    }
    match pos.first() {
        Some(&"hook") if pos.get(2) == Some(&"pre-compact") => Some(""),
        Some(&"hook") => Some("{}"),
        Some(&"errata") => {
            let i = args
                .iter()
                .position(|a| a == "--inject" || a.starts_with("--inject="))?;
            let harness = match args[i].strip_prefix("--inject=") {
                Some(h) => h,
                None => args.get(i + 1).map(String::as_str).unwrap_or(""),
            };
            // OpenCode takes plain text; empty means "nothing to add".
            Some(if harness == "opencode" { "" } else { "{}" })
        }
        _ => None,
    }
}

fn main() {
    pipeline::start();
    let args: Vec<String> = std::env::args().collect();
    let hook = hook_allow_form(&args);
    let cli = match Cli::try_parse_from(&args) {
        Ok(c) => c,
        Err(e) => {
            if let Some(allow) = hook {
                eprintln!("withsay: {}", e.kind());
                print_allow(allow);
                std::process::exit(exit::OK);
            }
            let _ = e.print();
            std::process::exit(if e.use_stderr() {
                exit::USAGE
            } else {
                exit::OK
            });
        }
    };
    // A panic (e.g. `print!` into a closed pipe) is exit 0 with the Allow form in hook mode
    // (D10) and exit 1 otherwise, never Rust's 101.
    let code = match (std::panic::catch_unwind(|| cmd::run(cli)), hook) {
        (Ok(c), _) => c,
        (Err(_), Some(allow)) => {
            print_allow(allow);
            exit::OK
        }
        (Err(_), None) => exit::INTERNAL,
    };
    std::process::exit(code);
}

/// Unlike `print!`, never panics: a closed stdout (EPIPE) is ignored.
fn print_allow(allow: &str) {
    let _ = write!(std::io::stdout().lock(), "{allow}");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(s: &str) -> Vec<String> {
        s.split(' ').map(String::from).collect()
    }

    #[test]
    fn hook_mode_detection() {
        assert_eq!(
            hook_allow_form(&argv("withsay hook claude-code stop")),
            Some("{}")
        );
        assert_eq!(
            hook_allow_form(&argv("withsay hook claude-code pre-compact")),
            Some("")
        );
        assert_eq!(hook_allow_form(&argv("withsay --bad hook x")), Some("{}"));
        assert_eq!(
            hook_allow_form(&argv("withsay errata --inject claude-code")),
            Some("{}")
        );
        assert_eq!(
            hook_allow_form(&argv("withsay errata --inject=opencode")),
            Some("")
        );
        assert_eq!(hook_allow_form(&argv("withsay errata --list")), None);
        assert_eq!(
            hook_allow_form(&argv("withsay --root /r hook claude-code stop")),
            Some("{}")
        );
        assert_eq!(hook_allow_form(&argv("withsay check --nope")), None);
    }

    #[test]
    fn clap_definitions_are_valid() {
        use clap::CommandFactory;
        Cli::command().debug_assert();
        assert!(Cli::try_parse_from(argv("withsay strike --undo E-0001")).is_ok());
        assert!(Cli::try_parse_from(argv("withsay strike")).is_err());
        assert!(Cli::try_parse_from(argv("withsay errata --inject x --withdraw y")).is_err());
        assert!(Cli::try_parse_from(argv("withsay check --json hi")).is_ok());
        assert!(Cli::try_parse_from(argv("withsay --root /r serve --tcp")).is_ok());
        assert!(Cli::try_parse_from(argv("withsay mcp --write a -- npx srv --x")).is_ok());
        assert!(Cli::try_parse_from(argv("withsay mcp --write a")).is_err());
        assert!(Cli::try_parse_from(argv("withsay serve --otel-file f --otel-endpoint u")).is_ok());
        assert!(Cli::try_parse_from(argv("withsay mcp --otel-file f -- srv --otel-file")).is_ok());
        // The Stop hook's detached spawn (§18 A2) depends on this exact form.
        assert!(Cli::try_parse_from(argv("withsay anchor --quiet")).is_ok_and(|c| c.g.quiet));
        assert!(Cli::try_parse_from(argv("withsay anchor submit")).is_ok());
        assert!(Cli::try_parse_from(argv("withsay anchor readback --rekor-url u")).is_ok());
    }
}
