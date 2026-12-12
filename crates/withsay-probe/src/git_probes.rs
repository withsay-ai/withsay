//! v0.1 git and file probes: git.ls_remote, git.head, git.status, files.hash (contract §4.1).

use crate::{
    MAX_FILE, StatusEntry, blake3_hex, cap, elapsed_ms, git_ok, open, other, parse_status,
    remaining, snapshot,
};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path};
use std::time::{Duration, Instant};
use withsay_core::git::{GitCmd, GitError};
use withsay_core::{
    Baseline, Claim, ClaimType, Cost, Observation, Observed, Probe, ProbeCtx, ProbeError, Relation,
    RemoteRef,
};

const STATUS_TIMEOUT: Duration = Duration::from_secs(10);

pub(crate) fn status(ctx: &ProbeCtx) -> Result<Vec<StatusEntry>, ProbeError> {
    let t = remaining(ctx.deadline).min(STATUS_TIMEOUT);
    Ok(parse_status(&git_ok(
        ctx.repo_root,
        GitCmd::Status { ignored: false },
        t,
    )?))
}

/// Run one observation, stamping `started` and `duration_ms`.
pub(crate) fn timed(
    kind: &str,
    f: impl FnOnce() -> Result<(serde_json::Value, Observed), ProbeError>,
) -> Result<Observation, ProbeError> {
    let started = withsay_core::now_rfc3339();
    let start = Instant::now();
    let (inputs, observed) = f()?;
    Ok(Observation {
        kind: kind.into(),
        inputs,
        observed,
        started,
        duration_ms: elapsed_ms(start),
    })
}

// ---------------------------------------------------------------- git.ls_remote

pub struct GitLsRemote;

impl Probe for GitLsRemote {
    fn kind(&self) -> &'static str {
        "git.ls_remote"
    }
    fn covers(&self, claim: &Claim) -> bool {
        claim.claim_type == ClaimType::GitPush
    }
    fn cost(&self) -> Cost {
        Cost::Fast
    }
    fn observe(&self, claim: &Claim, ctx: &ProbeCtx) -> Result<Observation, ProbeError> {
        if ctx.offline {
            return Err(ProbeError::Offline);
        }
        timed(self.kind(), || {
            let o = &claim.object;
            let inputs = json!({
                "remote": o.remote.as_deref().map(cap),
                "ref": o.git_ref.as_deref().map(cap),
                "sha": o.sha.as_deref().map(cap),
            });
            Ok((inputs, observe_push(claim, ctx)?))
        })
    }
}

fn full_ref(r: &str) -> String {
    if r.starts_with("refs/") {
        r.to_string()
    } else {
        format!("refs/heads/{r}")
    }
}

fn observe_push(claim: &Claim, ctx: &ProbeCtx) -> Result<Observed, ProbeError> {
    let o = &claim.object;
    let repo = open(ctx.repo_root)?;
    let shallow = repo.is_shallow().map_err(other)?;
    let branch = repo
        .head_name()
        .ok()
        .flatten()
        .map(|n| n.as_bstr().to_string())
        .filter(|n| n.starts_with("refs/heads/"));
    let git_ref = match (&o.git_ref, &branch) {
        (Some(r), _) => full_ref(r),
        (None, Some(b)) => b.clone(),
        (None, None) => return Err(ProbeError::Unresolved("branch".into())),
    };
    let local: gix::ObjectId = if let Some(sha) = &o.sha {
        repo.rev_parse_single(format!("{sha}^{{commit}}").as_str())
            .map_err(|_| ProbeError::Unresolved(cap(sha)))?
            .detach()
    } else if o.git_ref.is_some() {
        let mut r = repo
            .try_find_reference(git_ref.as_str())
            .map_err(other)?
            .ok_or_else(|| ProbeError::Unresolved(cap(&git_ref)))?;
        r.peel_to_id().map_err(other)?.detach()
    } else {
        repo.head_id()
            .map_err(|_| ProbeError::Unresolved("HEAD".into()))?
            .detach()
    };

    // Which remotes, in order, and the refs to ask each for.
    let configured: Vec<String> = repo.remote_names().iter().map(|n| n.to_string()).collect();
    let short = git_ref.strip_prefix("refs/heads/").unwrap_or(&git_ref);
    let upstream = repo
        .branch_remote_name(short, gix::remote::Direction::Fetch)
        .map(|n| n.as_bstr().to_string())
        .filter(|n| configured.contains(n));
    let merge_ref = gix::refs::FullName::try_from(git_ref.as_str())
        .ok()
        .and_then(|n| repo.branch_remote_ref_name(n.as_ref(), gix::remote::Direction::Fetch))
        .and_then(Result::ok)
        .map(|n| n.as_bstr().to_string());
    let mut order: Vec<String> = Vec::new();
    if let Some(r) = &o.remote {
        if !configured.contains(r) {
            return Err(ProbeError::Unresolved(cap(r)));
        }
        order.push(r.clone());
    }
    for r in upstream.iter().chain(&configured) {
        if !order.contains(r) {
            order.push(r.clone());
        }
    }

    let mut remotes = Vec::new();
    for name in order {
        let is_upstream = upstream.as_deref() == Some(name.as_str());
        let mut refs = vec![git_ref.clone()];
        if let Some(m) = merge_ref.as_ref().filter(|m| is_upstream && **m != git_ref) {
            refs.push(m.clone());
        }
        let t = remaining(ctx.deadline).min(Duration::from_secs(5));
        let listed = if t.is_zero() {
            None
        } else {
            ls_remote(ctx.repo_root, &name, &refs, t)
        };
        let (relation, sha) = match listed {
            None => (Relation::Error, None),
            Some(map) => best(refs.iter().map(|r| {
                let tip = map.get(r);
                (
                    relate(&repo, local, tip.map(String::as_str), shallow),
                    tip.cloned(),
                )
            })),
        };
        let stop = matches!(relation, Relation::Equal | Relation::Contains);
        remotes.push(RemoteRef {
            remote: cap(&name),
            sha,
            relation,
            upstream: is_upstream,
        });
        if stop {
            break;
        }
    }
    Ok(Observed::GitPush {
        local_sha: local.to_string(),
        git_ref: cap(&git_ref),
        shallow,
        remotes,
    })
}

/// None when ls-remote failed or timed out.
fn ls_remote(
    repo: &Path,
    remote: &str,
    refs: &[String],
    t: Duration,
) -> Option<BTreeMap<String, String>> {
    let refs: Vec<&str> = refs.iter().map(String::as_str).collect();
    match withsay_core::git::run(
        repo,
        GitCmd::LsRemote {
            remote,
            refs: &refs,
        },
        t,
    ) {
        Ok(out) if out.status == 0 => Some(parse_ls_remote(&out.stdout)),
        Ok(_)
        | Err(GitError::Timeout | GitError::NotFound | GitError::Refused(_) | GitError::Io(_)) => {
            None
        }
    }
}

pub(crate) fn parse_ls_remote(out: &[u8]) -> BTreeMap<String, String> {
    String::from_utf8_lossy(out)
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .map(|(sha, r)| (r.trim().to_string(), sha.trim().to_string()))
        .collect()
}

fn relate(
    repo: &gix::Repository,
    local: gix::ObjectId,
    tip: Option<&str>,
    shallow: bool,
) -> Relation {
    let Some(tip) = tip else {
        return Relation::Absent;
    };
    let Ok(tip) = gix::ObjectId::from_hex(tip.as_bytes()) else {
        return Relation::Unknown;
    };
    if tip == local {
        return Relation::Equal;
    }
    if !repo.has_object(tip) {
        return Relation::Unknown;
    }
    let rel = match (repo.is_ancestor(local, tip), repo.is_ancestor(tip, local)) {
        (Ok(true), _) => Relation::Contains,
        (Ok(false), Ok(true)) => Relation::Behind,
        (Ok(false), Ok(false)) => Relation::Diverged,
        _ => Relation::Unknown,
    };
    shallow_guard(rel, shallow)
}

/// A shallow history cannot prove that a commit is missing.
pub(crate) fn shallow_guard(rel: Relation, shallow: bool) -> Relation {
    match rel {
        Relation::Behind | Relation::Diverged if shallow => Relation::Unknown,
        r => r,
    }
}

/// The remote's relation is the best of its refs.
pub(crate) fn best(
    rels: impl Iterator<Item = (Relation, Option<String>)>,
) -> (Relation, Option<String>) {
    let rank = |r: &Relation| match r {
        Relation::Equal => 0,
        Relation::Contains => 1,
        Relation::Unknown => 2,
        Relation::Error => 3,
        Relation::Diverged => 4,
        Relation::Behind => 5,
        Relation::Absent => 6,
    };
    rels.min_by_key(|(r, _)| rank(r))
        .unwrap_or((Relation::Absent, None))
}

// ---------------------------------------------------------------- git.head

pub struct GitHead;

impl Probe for GitHead {
    fn kind(&self) -> &'static str {
        "git.head"
    }
    fn covers(&self, claim: &Claim) -> bool {
        claim.claim_type == ClaimType::GitCommit
    }
    fn cost(&self) -> Cost {
        Cost::Fast
    }
    fn observe(&self, claim: &Claim, ctx: &ProbeCtx) -> Result<Observation, ProbeError> {
        timed(self.kind(), || {
            let inputs = json!({ "sha": claim.object.sha.as_deref().map(cap) });
            Ok((inputs, observe_commit(claim, ctx)?))
        })
    }
}

fn observe_commit(claim: &Claim, ctx: &ProbeCtx) -> Result<Observed, ProbeError> {
    let repo = open(ctx.repo_root)?;
    let head = repo
        .head_id()
        .map_err(|_| ProbeError::Unresolved("HEAD".into()))?
        .detach();
    if let Some(sha) = &claim.object.sha {
        return Ok(Observed::GitCommit {
            head_sha: head.to_string(),
            start_head: None,
            new_commits: 0,
            dirty: false,
            sha_resolves: Some(commit_exists(&repo, sha)?),
        });
    }
    let (Some(dir), Some(session)) = (ctx.withsay_dir, ctx.session) else {
        return Err(ProbeError::MissingSnapshot);
    };
    let snap = snapshot::load(dir, session)?;
    let mut tips = vec![head];
    for r in repo
        .references()
        .map_err(other)?
        .local_branches()
        .map_err(other)?
    {
        if let Ok(id) = r.map_err(other)?.peel_to_id() {
            tips.push(id.detach());
        }
    }
    let hidden: Vec<gix::ObjectId> = snap
        .heads
        .values()
        .chain(&snap.head)
        .filter_map(|s| gix::ObjectId::from_hex(s.as_bytes()).ok())
        .filter(|id| repo.has_object(id))
        .collect();
    let walk = repo
        .rev_walk(tips)
        .with_hidden(hidden)
        .all()
        .map_err(other)?;
    let mut new_commits = 0;
    // An unreadable commit must not shrink the count: 0 new commits can contradict.
    for info in walk.take(1000) {
        info.map_err(other)?;
        new_commits += 1;
    }
    let dirty = tracked_dirty(&status(ctx)?);
    Ok(Observed::GitCommit {
        head_sha: head.to_string(),
        start_head: snap.head,
        new_commits,
        dirty,
        sha_resolves: None,
    })
}

/// A tracked change outside submodules: a change inside a submodule is not something this
/// repository could commit.
pub(crate) fn tracked_dirty(entries: &[StatusEntry]) -> bool {
    entries
        .iter()
        .any(|e| e.tracked() && !e.sub.starts_with('S'))
}

/// Some(unique commit exists); an ambiguous abbreviation is `Unresolved`.
fn commit_exists(repo: &gix::Repository, sha: &str) -> Result<bool, ProbeError> {
    let sha = sha.trim().to_ascii_lowercase();
    if !(4..=40).contains(&sha.len()) || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(ProbeError::Unresolved(cap(&sha)));
    }
    let prefix = gix::hash::Prefix::from_hex(&sha).map_err(other)?;
    let id = match repo.objects.lookup_prefix(prefix, None).map_err(other)? {
        None => return Ok(false),
        Some(Err(())) => return Err(ProbeError::Unresolved(format!("ambiguous {sha}"))),
        Some(Ok(id)) => id,
    };
    // Only an object that reads back as a non-commit is "not a commit"; a read error is not.
    let object = repo.find_object(id).map_err(other)?;
    Ok(object.kind == gix::object::Kind::Commit)
}

// ---------------------------------------------------------------- git.status

pub struct GitStatus;

impl Probe for GitStatus {
    fn kind(&self) -> &'static str {
        "git.status"
    }
    fn covers(&self, claim: &Claim) -> bool {
        claim.claim_type == ClaimType::GitClean
    }
    fn cost(&self) -> Cost {
        Cost::Fast
    }
    fn observe(&self, _claim: &Claim, ctx: &ProbeCtx) -> Result<Observation, ProbeError> {
        timed(self.kind(), || {
            open(ctx.repo_root)?;
            Ok((json!({}), clean_counts(&status(ctx)?)))
        })
    }
}

pub(crate) fn clean_counts(entries: &[StatusEntry]) -> Observed {
    let tracked: Vec<&StatusEntry> = entries.iter().filter(|e| e.tracked()).collect();
    Observed::GitClean {
        tracked: tracked.len() as u32,
        untracked: entries.iter().filter(|e| e.kind == '?').count() as u32,
        first: tracked.first().map(|e| cap(&e.path)),
    }
}

// ---------------------------------------------------------------- files.hash

pub struct FilesHash;

impl Probe for FilesHash {
    fn kind(&self) -> &'static str {
        "files.hash"
    }
    fn covers(&self, claim: &Claim) -> bool {
        claim.claim_type == ClaimType::FileWrite && claim.object.path.is_some()
    }
    fn cost(&self) -> Cost {
        Cost::Fast
    }
    fn observe(&self, claim: &Claim, ctx: &ProbeCtx) -> Result<Observation, ProbeError> {
        let written = claim.object.path.as_deref().unwrap_or_default();
        timed(self.kind(), || {
            Ok((json!({ "path": cap(written) }), observe_file(written, ctx)?))
        })
    }
}

fn observe_file(written: &str, ctx: &ProbeCtx) -> Result<Observed, ProbeError> {
    let repo = open(ctx.repo_root)?;
    let st = status(ctx)?;
    let rel = resolve_path(&repo, written, ctx, &st)?;
    let full = ctx.repo_root.join(&rel);
    let meta = std::fs::metadata(&full).ok().filter(|m| m.is_file());
    if meta.as_ref().is_some_and(|m| m.len() > MAX_FILE) {
        return Err(ProbeError::Unresolved(format!(
            "{} (over 64 MiB)",
            cap(&rel)
        )));
    }
    let bytes = match meta {
        Some(_) => Some(std::fs::read(&full).map_err(other)?),
        None => None,
    };
    let (Some(dir), Some(session)) = (ctx.withsay_dir, ctx.session) else {
        return Err(ProbeError::MissingSnapshot);
    };
    let snap = snapshot::load(dir, session)?;
    let current = bytes.as_deref().map(blake3_hex);
    let compare = |old: &str| {
        if current.as_deref() == Some(old) {
            Baseline::Same
        } else {
            Baseline::Differs
        }
    };
    let baseline = if let Some(old) = snap.dirty.get(&rel) {
        old.as_deref().map_or(Baseline::Absent, compare)
    } else if snap.is_ignored(&rel) {
        Baseline::Unknown
    } else {
        match &snap.head {
            None => Baseline::Absent,
            Some(head) => match blob_at(&repo, head, &rel) {
                // Unlisted by status, the file is what git checked out from HEAD; raw bytes can
                // differ from the blob (autocrlf, eol attributes, LFS), so compare blobs.
                Ok(Some(old)) if !listed(&st, &rel) => match repo.head_id() {
                    Ok(now) => match blob_at(&repo, &now.to_string(), &rel) {
                        Ok(Some(new)) if new == old => Baseline::Same,
                        Ok(_) => Baseline::Differs,
                        Err(()) => Baseline::Unknown,
                    },
                    Err(_) => Baseline::Unknown,
                },
                Ok(Some(data)) => compare(&blake3_hex(&data)),
                Ok(None) => Baseline::Absent,
                Err(()) => Baseline::Unknown,
            },
        }
    };
    Ok(Observed::FileWrite {
        path: cap(&rel),
        exists: bytes.is_some(),
        sha256: bytes.as_deref().map(withsay_core::sha256_hex),
        baseline,
    })
}

/// True when `git status` lists `rel` (as itself, a rename source, or inside a collapsed directory).
fn listed(st: &[StatusEntry], rel: &str) -> bool {
    st.iter().any(|e| {
        e.path == rel
            || e.orig.as_deref() == Some(rel)
            || (e.path.ends_with('/') && rel.starts_with(e.path.as_str()))
    })
}

/// Contents of `<commit>:<path>`; Ok(None) when the path is not in that tree.
fn blob_at(repo: &gix::Repository, commit: &str, rel: &str) -> Result<Option<Vec<u8>>, ()> {
    let id = gix::ObjectId::from_hex(commit.as_bytes()).map_err(|_| ())?;
    let tree = repo
        .find_commit(id)
        .map_err(|_| ())?
        .tree()
        .map_err(|_| ())?;
    match tree.lookup_entry_by_path(rel).map_err(|_| ())? {
        None => Ok(None),
        Some(e) if !e.mode().is_blob() => Ok(None),
        Some(e) => Ok(Some(e.object().map_err(|_| ())?.data.clone())),
    }
}

/// Resolve the written path to exactly one repo-relative file (contract §4.1 files.hash).
fn resolve_path(
    repo: &gix::Repository,
    written: &str,
    ctx: &ProbeCtx,
    st: &[StatusEntry],
) -> Result<String, ProbeError> {
    let unresolved = || ProbeError::Unresolved(cap(written));
    let p = Path::new(written);
    if p.is_absolute() {
        let roots = [
            Some(ctx.repo_root.to_path_buf()),
            ctx.repo_root.canonicalize().ok(),
        ];
        let paths = [Some(p.to_path_buf()), p.canonicalize().ok()];
        return roots
            .iter()
            .flatten()
            .flat_map(|r| {
                paths
                    .iter()
                    .flatten()
                    .filter_map(move |p| p.strip_prefix(r).ok())
            })
            .find(|rel| rel.components().all(|c| matches!(c, Component::Normal(_))))
            .and_then(|rel| rel.to_str().map(str::to_string))
            .filter(|rel| !rel.is_empty())
            .ok_or_else(unresolved);
    }
    let mut want = written;
    while let Some(rest) = want.strip_prefix("./") {
        want = rest;
    }
    if want.is_empty()
        || !Path::new(want)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
    {
        return Err(unresolved());
    }
    let mut paths: Vec<String> = match repo.head_tree() {
        Ok(tree) => tree
            .traverse()
            .breadthfirst
            .files()
            .map_err(other)?
            .into_iter()
            .filter(|e| !e.mode.is_tree())
            .map(|e| e.filepath.to_string())
            .collect(),
        Err(_) => Vec::new(), // unborn branch: only the status can name files
    };
    let mut budget = MAX_WALK;
    for e in st {
        if e.path.ends_with('/') {
            // New files inside an untracked directory are listed only as the directory.
            walk(ctx.repo_root, &e.path, &mut paths, &mut budget).map_err(|_| unresolved())?;
        } else {
            paths.push(e.path.clone());
        }
    }
    let found = candidates(paths, want);
    match found.len() {
        1 => Ok(found.into_iter().next().expect("one")),
        _ => Err(unresolved()),
    }
}

/// Entries walked under collapsed untracked directories before giving up on resolving.
const MAX_WALK: usize = 10_000;

/// Push every file under `dir` (repo-relative, ending in `/`). Symlinks are not followed;
/// Err when unreadable or over `budget` entries.
fn walk(root: &Path, dir: &str, out: &mut Vec<String>, budget: &mut usize) -> Result<(), ()> {
    for entry in std::fs::read_dir(root.join(dir)).map_err(|_| ())? {
        *budget = budget.checked_sub(1).ok_or(())?;
        let entry = entry.map_err(|_| ())?;
        let name = entry.file_name().into_string().map_err(|_| ())?;
        let rel = format!("{dir}{name}");
        if entry.file_type().map_err(|_| ())?.is_dir() {
            if name != ".git" {
                walk(root, &format!("{rel}/"), out, budget)?;
            }
        } else {
            out.push(rel);
        }
    }
    Ok(())
}

pub(crate) fn candidates(paths: impl IntoIterator<Item = String>, want: &str) -> BTreeSet<String> {
    let suffix = format!("/{want}");
    paths
        .into_iter()
        .filter(|c| c == want || c.ends_with(&suffix))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ls_remote_parse() {
        let m = parse_ls_remote(b"aaa\trefs/heads/main\nbbb\trefs/heads/dev\n");
        assert_eq!(m.get("refs/heads/main").map(String::as_str), Some("aaa"));
        assert_eq!(m.len(), 2);
    }

    #[test]
    fn best_relation_order() {
        let r = |v: &[Relation]| best(v.iter().map(|r| (*r, None))).0;
        assert_eq!(
            r(&[Relation::Absent, Relation::Contains]),
            Relation::Contains
        );
        assert_eq!(r(&[Relation::Behind, Relation::Unknown]), Relation::Unknown);
        assert_eq!(r(&[Relation::Absent, Relation::Behind]), Relation::Behind);
        assert_eq!(r(&[Relation::Diverged, Relation::Error]), Relation::Error);
        assert_eq!(r(&[]), Relation::Absent);
    }

    #[test]
    fn shallow_never_proves_absence() {
        assert_eq!(shallow_guard(Relation::Behind, true), Relation::Unknown);
        assert_eq!(shallow_guard(Relation::Diverged, true), Relation::Unknown);
        assert_eq!(shallow_guard(Relation::Behind, false), Relation::Behind);
        assert_eq!(shallow_guard(Relation::Absent, true), Relation::Absent);
    }

    #[test]
    fn full_ref_names() {
        assert_eq!(full_ref("main"), "refs/heads/main");
        assert_eq!(full_ref("refs/heads/x"), "refs/heads/x");
    }

    #[test]
    fn path_candidates() {
        let paths =
            || ["config.toml", "sub/config.toml", "src/a.rs", "xsrc/a.rs"].map(String::from);
        assert_eq!(candidates(paths(), "config.toml").len(), 2);
        assert_eq!(candidates(paths(), "sub/config.toml").len(), 1);
        assert_eq!(candidates(paths(), "src/a.rs").len(), 1);
        assert_eq!(candidates(paths(), "a.rs").len(), 2);
        assert_eq!(candidates(paths(), "b.rs").len(), 0);
    }

    #[test]
    fn clean_counting() {
        let e = parse_status(b"1 .M N... 1 1 1 a b src/a.rs\n? new.txt\n? dir/\n");
        assert_eq!(
            clean_counts(&e),
            Observed::GitClean {
                tracked: 1,
                untracked: 2,
                first: Some("src/a.rs".into())
            }
        );
    }
}
