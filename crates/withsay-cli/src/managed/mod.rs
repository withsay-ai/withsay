//! `withsay managed`: an opt-in layer for an operator who runs withsay for several customer scopes (O12).
//!
//! It adds scope directories, a signer interface, recovery drills, a key-rotation rehearsal and a list of
//! incomplete operations with their operators. It changes nothing when it is not used. No managed service exists:
//! this is code an operator runs on their own machine, and every scope of one root belongs to one
//! operating-system user, so a process running as that user can read every scope.

mod custody;
mod drill;
mod log;
mod ops;
mod rotate;
mod scope;

use crate::cmd::{Ctx, Fail, Out, internal, usage};
use scope::{Root, Scope};
use serde_json::{Value, json};
use std::path::PathBuf;
use withsay_core::exit;
use withsay_ledger::PublicKey;

/// Something is left open or did not hold (a failed drill step, an incomplete operation with no operator).
const OPEN: i32 = 3;

#[derive(clap::Args)]
pub struct Args {
    /// The scope root (default: WITHSAY_SCOPE_ROOT). Drills and the rehearsal use a throwaway directory without it.
    #[arg(long, global = true, value_name = "DIR")]
    scope_root: Option<PathBuf>,
    #[command(subcommand)]
    sub: Sub,
}

#[derive(clap::Subcommand)]
enum Sub {
    /// Create a scope: its ledger, vault directory and keys, owner-only, and register it.
    Create {
        #[arg(long, value_name = "NAME")]
        scope: String,
        /// Sign with this command (an absolute path) instead of a key file: it reads the bytes on stdin and prints a hex signature.
        #[arg(long, value_name = "PROGRAM", requires = "public_key")]
        signer_command: Option<String>,
        #[arg(
            long,
            value_name = "ARG",
            requires = "signer_command",
            allow_hyphen_values = true
        )]
        signer_arg: Vec<String>,
        /// The public key the command signs for, as a `withsay-ed25519 <base64>` line.
        #[arg(long, value_name = "LINE", requires = "signer_command")]
        public_key: Option<String>,
    },
    /// List the registered scopes.
    List,
    /// Print the variables that point ordinary withsay commands at a scope.
    Env {
        #[arg(long, value_name = "NAME")]
        scope: String,
    },
    /// Append one UNVERIFIABLE receipt for TEXT to a scope, signed through its custody, then a checkpoint.
    Record {
        #[arg(long, value_name = "NAME")]
        scope: String,
        #[arg(long, value_name = "TEXT")]
        text: String,
    },
    /// Sign a checkpoint over every entry that no checkpoint covers.
    Checkpoint {
        #[arg(long, value_name = "NAME")]
        scope: String,
    },
    /// Verify a scope's ledger offline from its first key (rotations are followed).
    Verify {
        #[arg(long, value_name = "NAME")]
        scope: String,
    },
    /// Rotate a scope's key file: a rotation entry signed by the old key, then the new key takes its place.
    Rotate {
        #[arg(long, value_name = "NAME")]
        scope: String,
    },
    /// Run the signer conformance checks against a scope's custody.
    CheckSigner {
        #[arg(long, value_name = "NAME")]
        scope: String,
    },
    /// Name the operator responsible for an incomplete operation (W-id).
    Operator {
        #[arg(long, value_name = "NAME")]
        scope: String,
        #[arg(long, value_name = "W-ID")]
        op: String,
        #[arg(long, value_name = "NAME")]
        name: String,
    },
    /// List incomplete operations with their age and operator; exit 3 while any has no operator.
    Incomplete {
        #[arg(long, value_name = "NAME")]
        scope: String,
    },
    /// Break one thing in a throwaway scope, run the documented recovery, report what was and was not recovered.
    Drill {
        #[arg(long, value_name = "KIND", value_parser = clap::builder::PossibleValuesParser::new(drill::KINDS))]
        kind: String,
        /// Keep the throwaway scope for inspection.
        #[arg(long)]
        keep: bool,
    },
    /// Write receipts, rotate the key, write more, verify the whole ledger and a bundle, in a throwaway scope.
    RehearseRotation {
        #[arg(long)]
        keep: bool,
    },
    /// A reference signer for the external-command protocol (a stand-in for tests and rehearsals, not a custody product).
    #[command(hide = true)]
    StandInSigner {
        #[arg(long, value_name = "DIR")]
        key_dir: PathBuf,
    },
}

fn emit(ctx: &Ctx, j: Value, text: String) {
    ctx.say(&if ctx.g.json { j.to_string() } else { text });
}

fn root(ctx: &Ctx, a: &Args, create: bool) -> Result<Root, Fail> {
    let dir = a
        .scope_root
        .clone()
        .or_else(|| ctx.env.get("WITHSAY_SCOPE_ROOT").map(PathBuf::from))
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| usage("give --scope-root DIR or set WITHSAY_SCOPE_ROOT"))?;
    Root::open(&ctx.cwd.join(dir), create).map_err(usage)
}

fn open(ctx: &Ctx, a: &Args, name: &str) -> Result<Scope, Fail> {
    root(ctx, a, false)?.scope(name).map_err(usage)
}

/// Where a drill or rehearsal makes its throwaway scope.
fn base(ctx: &Ctx, a: &Args) -> Result<PathBuf, Fail> {
    match &a.scope_root {
        Some(d) => {
            let d = ctx.cwd.join(d);
            scope::private_dir(&d).map_err(internal)?;
            Ok(d)
        }
        None => Ok(std::env::temp_dir()),
    }
}

pub fn run(ctx: &Ctx, a: Args) -> Out {
    match &a.sub {
        Sub::Create {
            scope: name,
            signer_command,
            signer_arg,
            public_key,
        } => {
            let ext = match (signer_command, public_key) {
                (Some(c), Some(k)) => {
                    if !std::path::Path::new(c).is_absolute() {
                        return Err(usage("--signer-command must be an absolute path"));
                    }
                    let k = PublicKey::parse_line(k)
                        .map_err(|e| usage(format!("--public-key: {e}")))?;
                    let mut command = vec![c.clone()];
                    command.extend(signer_arg.iter().cloned());
                    Some((command, k))
                }
                _ => None,
            };
            let root = root(ctx, &a, true)?;
            let scope = root.create(name).map_err(usage)?;
            let key = match custody::init(&scope, ext) {
                Ok(k) => k,
                Err(e) => {
                    root.discard(name);
                    return Err(internal(format!("scope {name} was not created: {e}")));
                }
            };
            emit(
                ctx,
                json!({"scope": name, "dir": scope.dir, "key": key.key_id()}),
                format!(
                    "scope {name} created in {}\nkey {}",
                    scope.dir.display(),
                    key.key_id()
                ),
            );
            Ok(exit::OK)
        }
        Sub::List => {
            let names = root(ctx, &a, false)?.names().map_err(internal)?;
            emit(ctx, json!({"scopes": names}), names.join("\n"));
            Ok(exit::OK)
        }
        Sub::Env { scope: name } => {
            let s = open(ctx, &a, name)?;
            let keys = s.keys().map_err(internal)?;
            let lines: Vec<String> = s
                .env()
                .iter()
                .map(|(k, v)| format!("export {k}={}", v.display()))
                .collect();
            emit(
                ctx,
                json!({"env": s.env().iter().map(|(k, v)| (k.to_string(), v.display().to_string())).collect::<std::collections::BTreeMap<_, _>>(),
                       "first_key": keys.join("origin.pub")}),
                format!(
                    "{}\n# after a key rotation, give withsay verify the first key too: --key {}",
                    lines.join("\n"),
                    keys.join("origin.pub").display()
                ),
            );
            Ok(exit::OK)
        }
        Sub::Record { scope: name, text } => {
            let s = open(ctx, &a, name)?;
            let c = custody::load(&s).map_err(internal)?;
            let (i, claim) = log::append_note(&s, &*c, text).map_err(internal)?;
            let size = log::checkpoint(&s, &*c).map_err(internal)?;
            emit(
                ctx,
                json!({"entry": i, "claim": claim, "checkpoint_size": size}),
                format!(
                    "entry {i} claim {claim} checkpoint over {} entries",
                    size.unwrap_or(0)
                ),
            );
            Ok(exit::OK)
        }
        Sub::Checkpoint { scope: name } => {
            let s = open(ctx, &a, name)?;
            let c = custody::load(&s).map_err(internal)?;
            let size = log::checkpoint(&s, &*c).map_err(internal)?;
            emit(
                ctx,
                json!({"checkpoint_size": size}),
                size.map_or(
                    "every entry is already covered by a checkpoint".into(),
                    |n| format!("checkpoint over {n} entries"),
                ),
            );
            Ok(exit::OK)
        }
        Sub::Verify { scope: name } => {
            let s = open(ctx, &a, name)?;
            let r = drill::verify(&s).map_err(internal)?;
            emit(
                ctx,
                json!({"ok": r.ok(), "entries": r.entries, "checkpoints": r.checkpoints, "unchecked_tail": r.unchecked_tail,
                       "failures": r.failures.iter().map(|f| json!({"step": f.step, "at": f.at, "message": f.message})).collect::<Vec<_>>()}),
                drill::summary(&r),
            );
            Ok(if r.ok() {
                exit::OK
            } else {
                exit::VERIFY_FAILED
            })
        }
        Sub::Rotate { scope: name } => {
            let s = open(ctx, &a, name)?;
            let r = rotate::rotate(&s).map_err(internal)?;
            emit(
                ctx,
                json!({"old_key": r.old_key_id, "new_key": r.new_key_id, "entry": r.entry}),
                format!(
                    "rotated {} to {}; the old key file is under keys/retired/",
                    r.old_key_id, r.new_key_id
                ),
            );
            Ok(exit::OK)
        }
        Sub::CheckSigner { scope: name } => {
            let s = open(ctx, &a, name)?;
            let c = custody::load(&s).map_err(internal)?;
            let rows = custody::conformance(&*c);
            let all = rows.iter().all(|r| r.1.is_ok());
            emit(
                ctx,
                json!({"custody": c.kind(), "ok": all,
                       "checks": rows.iter().map(|(n, r)| json!({"check": n, "held": r.is_ok(), "detail": r.clone().err()})).collect::<Vec<_>>()}),
                {
                    let mut t = format!("custody {}\n", c.kind());
                    for (n, r) in &rows {
                        t += &format!(
                            "  {n}: {}\n",
                            r.as_ref()
                                .map_or_else(|e| format!("DID NOT HOLD ({e})"), |_| "held".into())
                        );
                    }
                    t + "this shows that signatures verify under the pinned public key; it shows nothing about how the key is held"
                },
            );
            Ok(if all { exit::OK } else { OPEN })
        }
        Sub::Operator {
            scope: name,
            op,
            name: who,
        } => {
            let s = open(ctx, &a, name)?;
            ops::assign(&s, op, who).map_err(usage)?;
            emit(
                ctx,
                json!({"op": op, "operator": who}),
                format!("{op}: operator {who}"),
            );
            Ok(exit::OK)
        }
        Sub::Incomplete { scope: name } => {
            let s = open(ctx, &a, name)?;
            let exe = std::env::current_exe().map_err(internal)?;
            let open_ops = ops::incomplete(&s, &exe).map_err(internal)?;
            let unowned = open_ops.iter().filter(|o| o.operator.is_none()).count();
            let mut t = String::new();
            for o in &open_ops {
                t += &format!(
                    "{}  {}  declared {}  age {}  operator {}\n",
                    o.id,
                    o.state,
                    o.declared,
                    o.age_s.map_or("unknown".into(), ops::age_text),
                    o.operator.as_deref().unwrap_or("NONE"),
                );
            }
            t += &format!(
                "{} incomplete, {unowned} without an operator",
                open_ops.len()
            );
            emit(
                ctx,
                json!({"incomplete": open_ops.iter().map(|o| json!({"id": o.id, "state": o.state, "declared": o.declared,
                        "age_seconds": o.age_s, "operator": o.operator})).collect::<Vec<_>>(), "without_operator": unowned}),
                t,
            );
            Ok(if unowned > 0 { OPEN } else { exit::OK })
        }
        Sub::Drill { kind, keep } => finish(ctx, drill::run(kind, &base(ctx, &a)?), *keep),
        Sub::RehearseRotation { keep } => {
            finish(ctx, drill::rehearse_rotation(&base(ctx, &a)?), *keep)
        }
        Sub::StandInSigner { key_dir } => {
            let hex = custody::stand_in(&ctx.cwd.join(key_dir)).map_err(internal)?;
            println!("{hex}");
            Ok(exit::OK)
        }
    }
}

fn finish(ctx: &Ctx, r: Result<(drill::Rep, PathBuf), String>, keep: bool) -> Out {
    let (rep, dir) = r.map_err(internal)?;
    emit(ctx, rep.json(&dir), rep.text(&dir));
    if !keep {
        drill::discard(&dir);
    }
    Ok(if rep.ok() { exit::OK } else { OPEN })
}
