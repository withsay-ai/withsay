//! The only place a `git` process is spawned.

use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The allow-list. There is no way to pass a subcommand that is not a variant.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GitCmd<'a> {
    /// git ls-remote <remote> [refs…]
    LsRemote {
        remote: &'a str,
        refs: &'a [&'a str],
    },
    /// git status --porcelain=v2 [--ignored]
    Status { ignored: bool },
    /// git rev-parse <args…>
    RevParse { args: &'a [&'a str] },
    /// git rev-list <args…>
    RevList { args: &'a [&'a str] },
    /// git merge-base [--is-ancestor] a b
    MergeBase {
        is_ancestor: bool,
        a: &'a str,
        b: &'a str,
    },
    /// git notes --ref=withsay show <commit>
    NotesShow { commit: &'a str },
    /// git notes --ref=withsay add -f -m <message> <commit> (strike only)
    NotesAdd { commit: &'a str, message: &'a str },
    /// git notes --ref=withsay remove <commit> (strike undo only)
    NotesRemove { commit: &'a str },
    /// git worktree add --detach <path> <sha> (test probe only)
    WorktreeAddDetach { path: &'a Path, sha: &'a str },
    /// git worktree remove --force <path> (test probe only)
    WorktreeRemove { path: &'a Path },
    /// git hash-object -w <path> (anchor only)
    HashObject { path: &'a Path },
    /// git mktree, with `input` on stdin (anchor only)
    MkTree { input: &'a str },
    /// git commit-tree <tree> [-p <parent>] -m <message>, as a fixed identity (anchor only)
    CommitTree {
        tree: &'a str,
        parent: Option<&'a str>,
        message: &'a str,
    },
    /// git update-ref <ref> <new> [<old>]; the ref must be under refs/withsay/ (anchor only)
    UpdateRef {
        name: &'a str,
        new: &'a str,
        old: Option<&'a str>,
    },
    /// git cat-file blob <object>
    CatFileBlob { object: &'a str },
    /// git push <remote> refs/withsay/checkpoints:refs/withsay/checkpoints (never forced)
    PushCheckpoints { remote: &'a str },
    /// git fetch --no-tags <remote> +refs/withsay/checkpoints:refs/withsay/remote-checkpoints
    FetchCheckpoints { remote: &'a str },
}

/// Anchor commits carry this identity, never the user's: they are pushed to the remote.
const ANCHOR_IDENTITY: [(&str, &str); 4] = [
    ("GIT_AUTHOR_NAME", "withsay"),
    ("GIT_AUTHOR_EMAIL", "withsay@localhost"),
    ("GIT_COMMITTER_NAME", "withsay"),
    ("GIT_COMMITTER_EMAIL", "withsay@localhost"),
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GitOutput {
    pub status: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

#[derive(Debug, thiserror::Error)]
pub enum GitError {
    #[error("git not found")]
    NotFound,
    #[error("git timed out")]
    Timeout,
    #[error("refused argument {0}")]
    Refused(String),
    #[error("{0}")]
    Io(String),
}

const ALLOWED_FLAGS: [&str; 8] = [
    "--verify",
    "--abbrev-ref",
    "--symbolic-full-name",
    "--is-shallow-repository",
    "--show-toplevel",
    "--count",
    "--branches",
    "--not",
];

/// Free arguments (rev-parse/rev-list args) are non-empty and may be one of the allowed flags.
fn free(arg: &str) -> Result<&str, GitError> {
    let max_count = arg
        .strip_prefix("--max-count=")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    if arg.is_empty() || (arg.starts_with('-') && !ALLOWED_FLAGS.contains(&arg) && !max_count) {
        return Err(GitError::Refused(arg.into()));
    }
    Ok(arg)
}

/// Positional arguments (remote, commit, sha, path) are non-empty and never start with `-`.
fn positional(arg: &str) -> Result<&str, GitError> {
    if arg.is_empty() || arg.starts_with('-') {
        return Err(GitError::Refused(arg.into()));
    }
    Ok(arg)
}

fn path_arg(p: &Path) -> Result<&str, GitError> {
    positional(
        p.to_str()
            .ok_or_else(|| GitError::Refused(p.display().to_string()))?,
    )
}

fn argv<'a>(cmd: &GitCmd<'a>) -> Result<Vec<&'a str>, GitError> {
    const NOTES: [&str; 2] = ["notes", "--ref=withsay"];
    Ok(match *cmd {
        GitCmd::LsRemote { remote, refs } => {
            let mut v = vec!["ls-remote", positional(remote)?];
            for r in refs {
                v.push(positional(r)?);
            }
            v
        }
        GitCmd::Status { ignored } => {
            let mut v = vec!["status", "--porcelain=v2"];
            if ignored {
                v.push("--ignored");
            }
            v
        }
        GitCmd::RevParse { args } | GitCmd::RevList { args } => {
            let sub = if matches!(cmd, GitCmd::RevParse { .. }) {
                "rev-parse"
            } else {
                "rev-list"
            };
            let mut v = vec![sub];
            for a in args {
                v.push(free(a)?);
            }
            v
        }
        GitCmd::MergeBase { is_ancestor, a, b } => {
            let mut v = vec!["merge-base"];
            if is_ancestor {
                v.push("--is-ancestor");
            }
            v.extend([positional(a)?, positional(b)?]);
            v
        }
        GitCmd::NotesShow { commit } => [&NOTES[..], &["show", positional(commit)?]].concat(),
        GitCmd::NotesAdd { commit, message } => [
            &NOTES[..],
            &["add", "-f", "-m", message, positional(commit)?],
        ]
        .concat(),
        GitCmd::NotesRemove { commit } => [&NOTES[..], &["remove", positional(commit)?]].concat(),
        GitCmd::WorktreeAddDetach { path, sha } => {
            vec![
                "worktree",
                "add",
                "--detach",
                path_arg(path)?,
                positional(sha)?,
            ]
        }
        GitCmd::WorktreeRemove { path } => vec!["worktree", "remove", "--force", path_arg(path)?],
        GitCmd::HashObject { path } => vec!["hash-object", "-w", path_arg(path)?],
        GitCmd::MkTree { .. } => vec!["mktree"],
        GitCmd::CommitTree {
            tree,
            parent,
            message,
        } => {
            let mut v = vec!["commit-tree", positional(tree)?];
            if let Some(p) = parent {
                v.extend(["-p", positional(p)?]);
            }
            v.extend(["-m", message]);
            v
        }
        GitCmd::UpdateRef { name, new, old } => {
            if !name.starts_with("refs/withsay/") {
                return Err(GitError::Refused(name.into()));
            }
            let mut v = vec!["update-ref", name, positional(new)?];
            if let Some(o) = old {
                v.push(positional(o)?);
            }
            v
        }
        GitCmd::CatFileBlob { object } => vec!["cat-file", "blob", positional(object)?],
        GitCmd::PushCheckpoints { remote } => vec![
            "push",
            positional(remote)?,
            "refs/withsay/checkpoints:refs/withsay/checkpoints",
        ],
        GitCmd::FetchCheckpoints { remote } => vec![
            "fetch",
            "--no-tags",
            positional(remote)?,
            "+refs/withsay/checkpoints:refs/withsay/remote-checkpoints",
        ],
    })
}

pub fn run(repo: &Path, cmd: GitCmd<'_>, timeout: Duration) -> Result<GitOutput, GitError> {
    let args = argv(&cmd)?;
    let input = match cmd {
        GitCmd::MkTree { input } => Some(input.to_string()),
        _ => None,
    };
    let mut command = Command::new("git");
    if matches!(cmd, GitCmd::CommitTree { .. }) {
        command.envs(ANCHOR_IDENTITY);
    }
    let mut child = command
        .arg("-C")
        .arg(repo)
        .args(&args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("LC_ALL", "C")
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => GitError::NotFound,
            _ => GitError::Io(e.to_string()),
        })?;
    // Drain both pipes on threads so a full pipe cannot block the child.
    let drain = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut p) = pipe {
                let _ = p.read_to_end(&mut buf);
            }
            buf
        })
    };
    if let (Some(text), Some(mut stdin)) = (input, child.stdin.take()) {
        std::thread::spawn(move || {
            use std::io::Write;
            let _ = stdin.write_all(text.as_bytes());
        });
    }
    let out = drain(child.stdout.take().map(|p| Box::new(p) as _));
    let err = drain(child.stderr.take().map(|p| Box::new(p) as _));
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(GitError::Timeout);
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(5)),
            Err(e) => return Err(GitError::Io(e.to_string())),
        }
    };
    Ok(GitOutput {
        status: status.code().unwrap_or(-1),
        stdout: out.join().unwrap_or_default(),
        stderr: err.join().unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refused(cmd: GitCmd<'_>, arg: &str) {
        match argv(&cmd) {
            Err(GitError::Refused(a)) => assert_eq!(a, arg),
            other => panic!("{cmd:?} not refused: {other:?}"),
        }
        // run() refuses before spawning anything.
        assert!(matches!(
            run(Path::new("/nonexistent"), cmd, Duration::from_secs(1)),
            Err(GitError::Refused(_))
        ));
    }

    #[test]
    fn refused_forms() {
        refused(
            GitCmd::RevParse {
                args: &["--git-dir"],
            },
            "--git-dir",
        );
        refused(
            GitCmd::RevParse {
                args: &["HEAD", "--output=x"],
            },
            "--output=x",
        );
        refused(GitCmd::RevList { args: &["--all"] }, "--all");
        refused(
            GitCmd::RevList {
                args: &["--max-count=abc"],
            },
            "--max-count=abc",
        );
        refused(
            GitCmd::RevList {
                args: &["--max-count="],
            },
            "--max-count=",
        );
        refused(GitCmd::RevList { args: &["-n5"] }, "-n5");
        refused(
            GitCmd::LsRemote {
                remote: "origin",
                refs: &["--upload-pack=x"],
            },
            "--upload-pack=x",
        );
        // Refs are positional: not even an allowed rev-parse flag reaches ls-remote.
        refused(
            GitCmd::LsRemote {
                remote: "origin",
                refs: &["--branches"],
            },
            "--branches",
        );
        refused(
            GitCmd::LsRemote {
                remote: "origin",
                refs: &[""],
            },
            "",
        );
        refused(
            GitCmd::LsRemote {
                remote: "",
                refs: &[],
            },
            "",
        );
        refused(GitCmd::RevParse { args: &[""] }, "");
        refused(
            GitCmd::LsRemote {
                remote: "--upload-pack=touch x",
                refs: &[],
            },
            "--upload-pack=touch x",
        );
        refused(
            GitCmd::MergeBase {
                is_ancestor: true,
                a: "-a",
                b: "b",
            },
            "-a",
        );
        refused(
            GitCmd::MergeBase {
                is_ancestor: false,
                a: "a",
                b: "--octopus",
            },
            "--octopus",
        );
        refused(GitCmd::NotesShow { commit: "--help" }, "--help");
        refused(
            GitCmd::NotesAdd {
                commit: "-C",
                message: "m",
            },
            "-C",
        );
        refused(GitCmd::NotesRemove { commit: "--stdin" }, "--stdin");
        refused(
            GitCmd::WorktreeAddDetach {
                path: Path::new("-b"),
                sha: "abc",
            },
            "-b",
        );
        refused(
            GitCmd::WorktreeAddDetach {
                path: Path::new("/t/w"),
                sha: "--orphan",
            },
            "--orphan",
        );
        refused(
            GitCmd::WorktreeRemove {
                path: Path::new("--force"),
            },
            "--force",
        );
        refused(
            GitCmd::HashObject {
                path: Path::new("--stdin"),
            },
            "--stdin",
        );
        refused(
            GitCmd::CommitTree {
                tree: "t",
                parent: Some("--amend"),
                message: "m",
            },
            "--amend",
        );
        refused(
            GitCmd::UpdateRef {
                name: "refs/heads/main",
                new: "abc",
                old: None,
            },
            "refs/heads/main",
        );
        refused(
            GitCmd::UpdateRef {
                name: "refs/withsay/checkpoints",
                new: "-d",
                old: None,
            },
            "-d",
        );
        refused(GitCmd::CatFileBlob { object: "--batch" }, "--batch");
        refused(GitCmd::PushCheckpoints { remote: "--force" }, "--force");
        refused(
            GitCmd::FetchCheckpoints {
                remote: "--upload-pack=x",
            },
            "--upload-pack=x",
        );
    }

    #[test]
    fn allowed_forms() {
        let ok = |cmd: GitCmd<'_>| argv(&cmd).unwrap().join(" ");
        assert_eq!(
            ok(GitCmd::RevList {
                args: &["--count", "--max-count=10", "HEAD", "--not", "--branches"]
            }),
            "rev-list --count --max-count=10 HEAD --not --branches"
        );
        assert_eq!(
            ok(GitCmd::RevParse {
                args: &[
                    "--verify",
                    "--abbrev-ref",
                    "--symbolic-full-name",
                    "--is-shallow-repository",
                    "--show-toplevel"
                ]
            }),
            "rev-parse --verify --abbrev-ref --symbolic-full-name --is-shallow-repository --show-toplevel"
        );
        assert_eq!(
            ok(GitCmd::Status { ignored: true }),
            "status --porcelain=v2 --ignored"
        );
        assert_eq!(
            ok(GitCmd::NotesAdd {
                commit: "abc",
                message: "-starts with dash"
            }),
            "notes --ref=withsay add -f -m -starts with dash abc"
        );
        assert_eq!(
            ok(GitCmd::MergeBase {
                is_ancestor: true,
                a: "a",
                b: "b"
            }),
            "merge-base --is-ancestor a b"
        );
        assert_eq!(
            ok(GitCmd::WorktreeAddDetach {
                path: Path::new("/t/w"),
                sha: "abc"
            }),
            "worktree add --detach /t/w abc"
        );
        assert_eq!(
            ok(GitCmd::CommitTree {
                tree: "t",
                parent: Some("p"),
                message: "-m"
            }),
            "commit-tree t -p p -m -m"
        );
        assert_eq!(
            ok(GitCmd::UpdateRef {
                name: "refs/withsay/checkpoints",
                new: "n",
                old: Some("o")
            }),
            "update-ref refs/withsay/checkpoints n o"
        );
        // Never forced: no `+` and no --force in the push.
        assert_eq!(
            ok(GitCmd::PushCheckpoints { remote: "origin" }),
            "push origin refs/withsay/checkpoints:refs/withsay/checkpoints"
        );
        assert_eq!(
            ok(GitCmd::FetchCheckpoints { remote: "origin" }),
            "fetch --no-tags origin +refs/withsay/checkpoints:refs/withsay/remote-checkpoints"
        );
        assert_eq!(ok(GitCmd::MkTree { input: "x" }), "mktree");
    }
}
