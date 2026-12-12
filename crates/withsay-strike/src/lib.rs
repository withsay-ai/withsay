//! withsay-strike: plans strikes per artifact, applies them atomically behind a write-ahead journal,
//! and undoes them byte-for-byte. No ledger access (D1): the CLI records receipts from the returned values.

use base64::{Engine, engine::general_purpose::STANDARD as B64};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;
use withsay_core::git::{self, GitCmd};
use withsay_core::{ArtifactKind, Env, Location, Occurrence, Stage, now_rfc3339, sha256_hex};

const GIT_TIMEOUT: Duration = Duration::from_secs(30);
const HTTP_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq)]
pub enum Plan {
    Edit(Edit), // memory / instruction files
    GitNote {
        commit: String,
        text: String,
    }, // commits
    PrComment {
        slug: String,
        number: u64,
        body: String,
    }, // pull requests
    InjectOnly {
        occurrence: Occurrence,
    }, // transcripts: never edited
    Skipped {
        occurrence: Occurrence,
        why: String,
    }, // minhash match, changed file, already struck, code
}

#[derive(Debug, Clone, PartialEq)]
pub struct Edit {
    pub occurrence_id: i64,
    pub path: PathBuf,
    pub byte_range: [u64; 2],
    pub before: Vec<u8>,
    pub after: Vec<u8>,
    pub pre_sha256: String, // of the whole file as planned against
}

#[derive(Debug, thiserror::Error)]
pub enum StrikeError {
    #[error("file changed since trace: {0}")]
    Changed(PathBuf),
    #[error("{0}")]
    Io(String),
    #[error("{0}")]
    Remote(String),
}

#[derive(Debug, Default, PartialEq)]
pub struct UndoReport {
    pub restored: Vec<PathBuf>,
    pub identical: Vec<PathBuf>,
    pub not_restored: Vec<(PathBuf, String)>,
    pub notes_removed: Vec<String>,
}

fn io(e: impl std::fmt::Display) -> StrikeError {
    StrikeError::Io(e.to_string())
}

/// `reason` is the receipt reason; `receipt` is "sha256:<hex>". Reads the files, changes nothing.
/// Edits come first, per file from the highest offset to the lowest: the order `apply` must be called in.
pub fn plan(
    erratum_id: &str,
    reason: &str,
    receipt: &str,
    occurrences: &[Occurrence],
) -> Vec<Plan> {
    let note = format!("ERRATUM {erratum_id}: {reason}; receipt {receipt}");
    let hex = receipt.strip_prefix("sha256:").unwrap_or(receipt);
    let tag = format!(
        "ERRATUM {erratum_id}: {reason}; receipt sha256:{}…",
        hex.chars().take(12).collect::<String>()
    );
    let (mut edits, rest): (Vec<_>, Vec<_>) = occurrences
        .iter()
        .map(|o| (plan_one(erratum_id, &note, &tag, o), o))
        .partition(|(p, _)| matches!(p, Plan::Edit(_)));
    let key = |p: &Plan| match p {
        Plan::Edit(e) => (e.path.clone(), std::cmp::Reverse(e.byte_range[0])),
        _ => unreachable!(),
    };
    edits.sort_by_key(|(p, _)| key(p));
    // Plain-text strikes widen to whole lines, so two hits on one line overlap: strike it once.
    let mut prev: Option<(PathBuf, u64)> = None;
    for (p, o) in edits.iter_mut() {
        let Plan::Edit(e) = p else { continue };
        let overlaps = prev
            .as_ref()
            .is_some_and(|(path, start)| *path == e.path && e.byte_range[1] > *start);
        if overlaps {
            *p = Plan::Skipped {
                occurrence: (*o).clone(),
                why: "overlaps another strike".into(),
            };
        } else {
            prev = Some((e.path.clone(), e.byte_range[0]));
        }
    }
    edits.into_iter().chain(rest).map(|(p, _)| p).collect()
}

fn plan_one(erratum_id: &str, note: &str, tag: &str, o: &Occurrence) -> Plan {
    let skip = |why: &str| Plan::Skipped {
        occurrence: o.clone(),
        why: why.into(),
    };
    match o.artifact_kind {
        ArtifactKind::Transcript => Plan::InjectOnly {
            occurrence: o.clone(),
        },
        _ if o.stage != Stage::Exact => skip("not an exact match"),
        ArtifactKind::Code => skip("code comments are proposed for review, not edited"),
        ArtifactKind::Commit => Plan::GitNote {
            commit: o.locator.clone(),
            text: note.into(),
        },
        ArtifactKind::Pr => match parse_pr(&o.locator) {
            Some((slug, number)) => Plan::PrComment {
                slug,
                number,
                body: note.into(),
            },
            None => skip("not a pull request URL"),
        },
        ArtifactKind::Memory | ArtifactKind::Instructions => {
            plan_edit(erratum_id, tag, o).unwrap_or_else(skip)
        }
    }
}

fn plan_edit(erratum_id: &str, tag: &str, o: &Occurrence) -> Result<Plan, &'static str> {
    let path = PathBuf::from(&o.locator);
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    if ext == "jsonl" {
        return Err("structured file, not edited");
    }
    let bytes = fs::read(&path).map_err(|_| "file missing")?;
    let (Some(s), Some(e)) = (o.byte_start, o.byte_end) else {
        return Err("no byte range");
    };
    let (s, e) = (s as usize, e as usize);
    if s >= e || e > bytes.len() {
        return Err("file changed since trace");
    }
    let line_start = bytes[..s]
        .iter()
        .rposition(|&b| b == b'\n')
        .map_or(0, |i| i + 1);
    let prefix = &bytes[line_start..s];
    let tildes = prefix.windows(2).filter(|w| w == b"~~").count();
    if prefix.starts_with(b"STRUCK E-")
        || prefix.starts_with(b"ERRATUM E-")
        || tildes % 2 == 1
        || bytes[s..e].starts_with(b"~~")
    {
        return Err("already struck");
    }
    let markdown = matches!(ext, "md" | "markdown" | "mdx");
    let (range, after) = if markdown {
        let after = [b"~~", &bytes[s..e], b"~~ [", tag.as_bytes(), b"]"].concat();
        (s..e, after)
    } else {
        let end = bytes[e..]
            .iter()
            .position(|&b| b == b'\n')
            .map_or(bytes.len(), |i| e + i + 1);
        let before = &bytes[line_start..end];
        let mut after = Vec::new();
        // A line with no ending of its own borrows the previous line's style.
        let mut le: &[u8] = if bytes[..line_start].ends_with(b"\r\n") {
            b"\r\n"
        } else {
            b"\n"
        };
        for line in before.split_inclusive(|&b| b == b'\n') {
            after.extend_from_slice(format!("STRUCK {erratum_id}: ").as_bytes());
            after.extend_from_slice(line);
            if line.ends_with(b"\r\n") {
                le = b"\r\n";
            }
        }
        let had_eol = before.ends_with(b"\n");
        if !had_eol {
            after.extend_from_slice(le);
        }
        after.extend_from_slice(tag.as_bytes());
        if had_eol {
            after.extend_from_slice(le);
        }
        (line_start..end, after)
    };
    Ok(Plan::Edit(Edit {
        occurrence_id: o.id.unwrap_or(0),
        path,
        byte_range: [range.start as u64, range.end as u64],
        before: bytes[range].to_vec(),
        after,
        pre_sha256: sha256_hex(&bytes),
    }))
}

/// "https://github.com/o/r/pull/42#body" → ("o/r", 42).
fn parse_pr(url: &str) -> Option<(String, u64)> {
    let url = url.split('#').next()?;
    let parts: Vec<&str> = url.trim_end_matches('/').split('/').collect();
    let i = parts.iter().rposition(|p| *p == "pull")?;
    if i < 2 || parts[i - 2].is_empty() || parts[i - 1].is_empty() {
        return None;
    }
    Some((
        format!("{}/{}", parts[i - 2], parts[i - 1]),
        parts.get(i + 1)?.parse().ok()?,
    ))
}

/// Human-readable unified-style preview of one plan item, for `--dry-run` and the approval prompt.
pub fn preview(plan: &Plan) -> String {
    let lines = |sign: char, b: &[u8]| -> String {
        String::from_utf8_lossy(b)
            .split_inclusive('\n')
            .map(|l| format!("{sign}{}", l.trim_end_matches(['\r', '\n'])))
            .collect::<Vec<_>>()
            .join("\n")
    };
    match plan {
        Plan::Edit(e) => format!(
            "--- {p}\n+++ {p}\n@@ bytes {}..{} @@\n{}\n{}\n",
            e.byte_range[0],
            e.byte_range[1],
            lines('-', &e.before),
            lines('+', &e.after),
            p = e.path.display()
        ),
        Plan::GitNote { commit, text } => format!(
            "git notes --ref=withsay add {commit}\n{}\n",
            lines('+', text.as_bytes())
        ),
        Plan::PrComment { slug, number, body } => format!(
            "comment on {slug}#{number}\n{}\n",
            lines('+', body.as_bytes())
        ),
        Plan::InjectOnly { occurrence } => format!(
            "{}: not edited; the erratum is injected at the next session start\n",
            occurrence.locator
        ),
        Plan::Skipped { occurrence, why } => format!("{}: skipped ({why})\n", occurrence.locator),
    }
}

/// Applies one item. Edits follow §9.2; returns the Location to record in the erratum.
pub fn apply(
    erratum_id: &str,
    plan: &Plan,
    repo_root: &Path,
    journal_dir: &Path,
    env: &Env,
    github_token: Option<&str>,
) -> Result<Location, StrikeError> {
    let loc = |path: String| Location {
        path,
        byte_range: None,
        pre_sha256: None,
        post_sha256: None,
    };
    match plan {
        Plan::Edit(e) => apply_edit(erratum_id, e, repo_root, journal_dir),
        Plan::GitNote { commit, text } => {
            append_journal(journal_dir, erratum_id, json!({ "note": commit }))?;
            let out = git::run(
                repo_root,
                GitCmd::NotesAdd {
                    commit,
                    message: text,
                },
                GIT_TIMEOUT,
            )
            .map_err(io)?;
            if out.status != 0 {
                return Err(StrikeError::Io(
                    String::from_utf8_lossy(&out.stderr).trim().to_string(),
                ));
            }
            Ok(loc(format!("commit:{commit}")))
        }
        Plan::PrComment { slug, number, body } => {
            let token =
                github_token.ok_or_else(|| StrikeError::Remote("no GitHub token".into()))?;
            let api = env
                .get("WITHSAY_GITHUB_API")
                .unwrap_or("https://api.github.com")
                .trim_end_matches('/');
            let remote = |e: ureq::Error| StrikeError::Remote(e.to_string());
            let mut resp = ureq::post(format!("{api}/repos/{slug}/issues/{number}/comments"))
                .header("Authorization", format!("Bearer {token}"))
                .header("Accept", "application/vnd.github+json")
                .header("User-Agent", "withsay")
                .config()
                .timeout_global(Some(HTTP_TIMEOUT))
                .build()
                .send_json(json!({ "body": body }))
                .map_err(remote)?;
            let v: Value = resp.body_mut().read_json().map_err(remote)?;
            let id = v["id"]
                .as_u64()
                .ok_or_else(|| StrikeError::Remote("comment response has no id".into()))?;
            let comment = format!("{slug}#{number}#comment-{id}");
            append_journal(journal_dir, erratum_id, json!({ "pr_comment": comment }))?;
            Ok(loc(format!("pr:{comment}")))
        }
        Plan::InjectOnly { occurrence } => Ok(loc(occurrence.locator.clone())),
        Plan::Skipped { why, .. } => Err(StrikeError::Io(format!("skipped: {why}"))),
    }
}

fn apply_edit(
    erratum_id: &str,
    e: &Edit,
    repo_root: &Path,
    journal_dir: &Path,
) -> Result<Location, StrikeError> {
    let path = repo_root.join(&e.path);
    let path_str = path.to_string_lossy().to_string();
    let _lock = lock_journal(journal_dir)?;
    // A later edit in the same file checks against the previous step's result (§9.1).
    let expected = read_journal(&journal_path(journal_dir, erratum_id))?
        .iter()
        .rev()
        .find(|s| s["path"].as_str() == Some(&path_str))
        .and_then(|s| s["post_sha256"].as_str().map(String::from))
        .unwrap_or_else(|| e.pre_sha256.clone());
    // Checked here so a refused edit leaves no journal line; `replace_range` checks again as it writes.
    let (_, new, pre) = splice(&path, e.byte_range, Some(&e.before), &e.after, &expected)?;
    let post = sha256_hex(&new);
    // Write-ahead (D20): the journal line is durable before the file changes.
    append_journal(
        journal_dir,
        erratum_id,
        json!({ "path": path_str, "byte_range": e.byte_range, "before": B64.encode(&e.before),
                "after": B64.encode(&e.after), "pre_sha256": pre, "post_sha256": post }),
    )?;
    let (_, mut loc) = replace_range(&path, e.byte_range, Some(&e.before), &e.after, &expected)?;
    loc.path = e.path.to_string_lossy().to_string();
    Ok(loc)
}

/// Reads `path` and checks it: the whole file must hash to `expected_sha256` and, when `before` is given, the
/// bytes in `range` must equal it. Returns (file bytes, file bytes with `range` replaced by `after`, file hash).
fn splice(
    path: &Path,
    range: [u64; 2],
    before: Option<&[u8]>,
    after: &[u8],
    expected_sha256: &str,
) -> Result<(Vec<u8>, Vec<u8>, String), StrikeError> {
    let bytes = fs::read(path).map_err(|_| StrikeError::Changed(path.to_path_buf()))?;
    let pre = sha256_hex(&bytes);
    let [s, end] = range.map(|x| x as usize);
    let held = bytes.get(s..end);
    if pre != expected_sha256 || held.is_none() || before.is_some_and(|b| held != Some(b)) {
        return Err(StrikeError::Changed(path.to_path_buf()));
    }
    let new = [&bytes[..s], after, &bytes[end..]].concat();
    Ok((bytes, new, pre))
}

/// Replaces `range` of `path` with `after`: compare-and-set on the whole-file hash and, when `before` is given, on
/// the bytes in the range; atomic write; no journal. Returns the bytes it replaced and the location, whose `path`
/// is `path` as given. The shared core of `apply_edit` and of withholding.
pub fn replace_range(
    path: &Path,
    range: [u64; 2],
    before: Option<&[u8]>,
    after: &[u8],
    expected_sha256: &str,
) -> Result<(Vec<u8>, Location), StrikeError> {
    let (bytes, new, pre) = splice(path, range, before, after, expected_sha256)?;
    write_atomic(path, &new)?;
    let [s, end] = range.map(|x| x as usize);
    Ok((
        bytes[s..end].to_vec(),
        Location {
            path: path.to_string_lossy().to_string(),
            byte_range: Some(range),
            pre_sha256: Some(pre),
            post_sha256: Some(sha256_hex(&new)),
        },
    ))
}

/// One span of `replace_ranges`: its bytes before (checked when given) and after.
pub struct RangeEdit<'a> {
    pub range: [u64; 2],
    pub before: Option<&'a [u8]>,
    pub after: &'a [u8],
}

/// Replaces every span of `edits` in one atomic write of `path` (one temp file, one fsync). The file must hash to
/// `expected_sha256` and each span must hold its `before` bytes; spans may not overlap. A symlink is refused, never
/// written through or over. Returns the hash of the new bytes.
pub fn replace_ranges(
    path: &Path,
    edits: &[RangeEdit],
    expected_sha256: &str,
) -> Result<String, StrikeError> {
    let changed = || StrikeError::Changed(path.to_path_buf());
    if fs::symlink_metadata(path)
        .map_err(|_| changed())?
        .is_symlink()
    {
        return Err(changed());
    }
    let bytes = fs::read(path).map_err(|_| changed())?;
    if sha256_hex(&bytes) != expected_sha256 {
        return Err(changed());
    }
    let mut order: Vec<&RangeEdit> = edits.iter().collect();
    order.sort_by_key(|e| e.range);
    let mut new = Vec::with_capacity(bytes.len());
    let mut at = 0usize;
    for e in order {
        let [s, end] = e.range.map(|x| x as usize);
        let held = bytes.get(s..end).filter(|_| s >= at).ok_or_else(changed)?;
        if e.before.is_some_and(|b| b != held) {
            return Err(changed());
        }
        new.extend_from_slice(&bytes[at..s]);
        new.extend_from_slice(e.after);
        at = end;
    }
    new.extend_from_slice(&bytes[at..]);
    write_atomic(path, &new)?;
    Ok(sha256_hex(&new))
}

fn journal_path(dir: &Path, erratum_id: &str) -> PathBuf {
    dir.join(format!("{erratum_id}.jsonl"))
}

/// A torn last line (crash mid-append) is ignored: its file change never happened.
fn read_journal(path: &Path) -> Result<Vec<Value>, StrikeError> {
    match fs::read_to_string(path) {
        Ok(s) => Ok(s
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(io(e)),
    }
}

fn append_journal(dir: &Path, erratum_id: &str, mut step: Value) -> Result<(), StrikeError> {
    fs::create_dir_all(dir).map_err(io)?;
    let path = journal_path(dir, erratum_id);
    let existing = fs::read(&path).unwrap_or_default();
    step["seq"] = json!(read_journal(&path)?.len());
    step["at"] = json!(now_rfc3339());
    let mut line = if existing.is_empty() || existing.ends_with(b"\n") {
        String::new()
    } else {
        "\n".into()
    };
    line += &format!("{step}\n");
    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(io)?;
    f.write_all(line.as_bytes()).map_err(io)?;
    f.sync_all().map_err(io)
}

/// Temp file in the same directory with the original permissions, fsync, rename, fsync the directory.
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), StrikeError> {
    let dir = path
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = path
        .file_name()
        .ok_or_else(|| io("not a file path"))?
        .to_string_lossy();
    let tmp = dir.join(format!(".{name}.withsay.tmp"));
    let perms = fs::metadata(path).map_err(io)?.permissions();
    let written = (|| {
        let mut f = File::create(&tmp)?;
        f.write_all(bytes)?;
        f.set_permissions(perms)?;
        f.sync_all()?;
        fs::rename(&tmp, path)
    })();
    if let Err(e) = written {
        let _ = fs::remove_file(&tmp);
        return Err(io(e));
    }
    #[cfg(unix)]
    File::open(dir).and_then(|d| d.sync_all()).map_err(io)?;
    Ok(())
}

/// Replays .withsay/journal/<erratum_id>.jsonl in reverse.
pub fn undo(
    erratum_id: &str,
    repo_root: &Path,
    journal_dir: &Path,
) -> Result<UndoReport, StrikeError> {
    let _lock = lock_journal(journal_dir)?;
    let jpath = journal_path(journal_dir, erratum_id);
    let steps = read_journal(&jpath)?;
    let mut report = UndoReport::default();
    let mut first_pre: BTreeMap<PathBuf, String> = BTreeMap::new();
    for step in steps.iter().rev() {
        if let Some(p) = step["path"].as_str() {
            let path = PathBuf::from(p);
            first_pre.insert(
                path.clone(),
                step["pre_sha256"].as_str().unwrap_or("").into(),
            );
            match undo_file_step(&path, step) {
                Ok(true) if !report.restored.contains(&path) => report.restored.push(path),
                Ok(_) => {}
                Err(why) => report.not_restored.push((path, why)),
            }
        } else if let Some(sha) = step["note"].as_str() {
            match remove_note(repo_root, sha) {
                Ok(true) => report.notes_removed.push(sha.into()),
                Ok(false) => {} // the note was never added (crash after the journal line)
                Err(why) => report
                    .not_restored
                    .push((format!("commit:{sha}").into(), why)),
            }
        }
        // PR comments are not deleted; the CLI lists them from the erratum's locations.
    }
    for (path, pre) in first_pre {
        if fs::read(&path).is_ok_and(|b| sha256_hex(&b) == pre) {
            report.identical.push(path);
        }
    }
    if jpath.exists() {
        fs::rename(
            &jpath,
            journal_dir.join(format!("{erratum_id}.undone.jsonl")),
        )
        .map_err(io)?;
    }
    Ok(report)
}

/// Ok(true) = restored, Ok(false) = nothing to do (the file already holds the pre-strike bytes).
fn undo_file_step(path: &Path, step: &Value) -> Result<bool, String> {
    let decode = |k: &str| {
        B64.decode(step[k].as_str().unwrap_or(""))
            .map_err(|e| format!("bad journal: {e}"))
    };
    let (before, after) = (decode("before")?, decode("after")?);
    let bytes = fs::read(path).map_err(|e| format!("cannot open: {e}"))?;
    let hash = sha256_hex(&bytes);
    if Some(hash.as_str()) == step["pre_sha256"].as_str() {
        return Ok(false);
    }
    let at = if Some(hash.as_str()) == step["post_sha256"].as_str() {
        step["byte_range"][0].as_u64().map(|s| s as usize)
    } else {
        find_unique(&bytes, &after)
    };
    let Some(at) = at.filter(|&i| bytes.get(i..i + after.len()) == Some(&after[..])) else {
        return Err("file changed since the strike and the struck text is no longer intact".into());
    };
    let new = [&bytes[..at], &before[..], &bytes[at + after.len()..]].concat();
    write_atomic(path, &new).map_err(|e| e.to_string())?;
    Ok(true)
}

/// Serialises edits and undos across processes. A stable sidecar, not the edited file: the rename in
/// `write_atomic` replaces that file, so a lock on it would leave a waiter reading the old inode.
fn lock_journal(journal_dir: &Path) -> Result<File, StrikeError> {
    let path = journal_dir.with_extension("lock"); // beside the journal: a refused edit creates no journal
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(io)?;
    }
    let f = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
        .map_err(io)?;
    f.lock().map_err(io)?;
    Ok(f)
}

fn find_unique(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return None;
    }
    let mut hits = hay
        .windows(needle.len())
        .enumerate()
        .filter(|(_, w)| *w == needle)
        .map(|(i, _)| i);
    let first = hits.next()?;
    hits.next().is_none().then_some(first)
}

fn remove_note(repo_root: &Path, sha: &str) -> Result<bool, String> {
    let shown = git::run(repo_root, GitCmd::NotesShow { commit: sha }, GIT_TIMEOUT)
        .map_err(|e| e.to_string())?;
    if shown.status != 0 {
        return Ok(false);
    }
    let out = git::run(repo_root, GitCmd::NotesRemove { commit: sha }, GIT_TIMEOUT)
        .map_err(|e| e.to_string())?;
    if out.status != 0 {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(true)
}

#[cfg(test)]
mod tests;
