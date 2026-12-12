//! §4.6 subject resolution.
use crate::facts::{Facts, bare};
use crate::idx::Idx;
use crate::model::{Subject, SubjectKind};
use crate::{Entry, LineageError, Local, Options, text};
use std::collections::BTreeSet;
use std::path::Path;
use withsay_core::ErratumAction;

const CROCKFORD: &str = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// A path as the ledger and the arguments compare it: relative to the repository root, `/` separators.
pub(crate) fn norm_path(p: &str, root: Option<&Path>) -> String {
    let mut s = p.replace('\\', "/");
    if let Some(r) = root {
        let r = r.to_string_lossy().replace('\\', "/");
        let r = r.trim_end_matches('/');
        if let Some(rest) = s.strip_prefix(r).and_then(|x| x.strip_prefix('/')) {
            s = rest.to_string();
        }
    }
    s.strip_prefix("./").map_or(s.clone(), str::to_string)
}

pub(crate) fn short(sha: &str) -> &str {
    let b = bare(sha);
    b.get(..12).unwrap_or(b)
}

/// The label of a claim subject: its first excerpt, cleaned and cut.
pub(crate) fn claim_label(ix: &Idx, cid: &str) -> String {
    let ex = ix
        .verdicts
        .get(cid)
        .and_then(|v| v.first())
        .and_then(|&p| ix.fx.f[p].claim())
        .map_or("", |c| c.excerpt.as_str());
    text::cut(&text::clean(ex).0, 80)
}

pub(crate) fn source_name<'a>(ix: &Idx<'a>, sha: &str) -> &'a str {
    ix.names
        .get(sha)
        .and_then(|n| n.iter().find(|x| !x.is_empty()))
        .copied()
        .unwrap_or("")
}

pub(crate) fn source_label(ix: &Idx, sha: &str) -> String {
    let n = text::cut(&text::clean(source_name(ix, sha)).0, 48);
    format!("{n}@{}", short(sha))
}

/// Claims named by a path: signed strike locations, and `local` occurrence rows.
pub(crate) fn file_claims(
    ix: &Idx,
    local: Option<&Local>,
    path: &str,
    root: Option<&Path>,
) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let eq = |p: &str| {
        let n = norm_path(p, root);
        n == path || (root.is_none() && n.ends_with(&format!("/{path}")))
    };
    for f in &ix.fx.f {
        if f.action() == Some(ErratumAction::Strike)
            && let Some(e) = f.erratum()
            && e.locations.iter().any(|l| eq(&l.path))
        {
            out.insert(e.claim_id.clone());
        }
    }
    if let Some(l) = local {
        for o in &l.occurrences {
            if eq(&o.locator) {
                out.insert(o.claim_id.clone());
            }
        }
    }
    out
}

/// `W-` and digits: the id a withholding is given when it is declared.
fn is_w_id(s: &str) -> bool {
    s.strip_prefix("W-")
        .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
}

fn subject_withholding(ix: &Idx, wid: &str, query: &str) -> Result<Subject, LineageError> {
    let label = ix
        .whs
        .get(wid)
        .and_then(|ps| {
            ps.iter()
                .find_map(|&p| ix.fx.f[p].wh().map(|w| w.label).filter(|l| !l.is_empty()))
        })
        .ok_or_else(|| LineageError::NotFound(format!("no withholding {wid}")))?;
    Ok(Subject {
        kind: SubjectKind::Withholding,
        id: format!("withholding:{wid}"),
        label: text::cut(&text::hyg(label), 80),
        query: Some(query.to_string()),
    })
}

/// A claim of a withholding's own receipts is drawn as that withholding, never as a claim.
fn of_withholding(ix: &Idx, cid: &str) -> Option<String> {
    let p = *ix.verdicts.get(cid)?.first()?;
    ix.fx.f[p].wh().map(|w| w.id.to_string())
}

fn subject_claim(ix: &Idx, cid: &str, query: &str) -> Subject {
    Subject {
        kind: SubjectKind::Claim,
        id: format!("claim:{cid}"),
        label: claim_label(ix, cid),
        query: Some(query.to_string()),
    }
}

fn claim_ids<'a>(ix: &Idx<'a>) -> BTreeSet<&'a str> {
    ix.verdicts
        .keys()
        .copied()
        .chain(ix.errata_of.keys().copied())
        .collect()
}

fn by_prefix(ix: &Idx, prefix: &str, query: &str) -> Result<Option<Subject>, LineageError> {
    if prefix.len() < 6 {
        return Err(LineageError::NotFound(format!(
            "claim prefix {prefix:?} is shorter than 6 characters"
        )));
    }
    let p = prefix.to_uppercase();
    let hits: Vec<&str> = claim_ids(ix)
        .into_iter()
        .filter(|c| c.starts_with(&p))
        .collect();
    match hits.as_slice() {
        [] => Ok(None),
        [one] => match of_withholding(ix, one) {
            Some(w) => subject_withholding(ix, &w, query).map(Some),
            None => Ok(Some(subject_claim(ix, one, query))),
        },
        many => Err(LineageError::Ambiguous(
            many.iter().take(10).map(|s| (*s).to_string()).collect(),
        )),
    }
}

fn by_source(ix: &Idx, arg: &str) -> Result<Subject, LineageError> {
    let rest = arg.strip_prefix("source:").unwrap_or(arg);
    let (id, hex) = match rest.rfind("sha256:") {
        Some(p) => (rest[..p].trim_end_matches('@'), &rest[p + 7..]),
        None => return Err(LineageError::NotFound(format!("no source version {arg:?}"))),
    };
    let hex = hex.to_lowercase();
    if hex.len() < 12 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(LineageError::NotFound(
            "a source version needs at least 12 hex characters".into(),
        ));
    }
    let hits: Vec<&str> = ix
        .uses
        .keys()
        .chain(ix.revs.keys())
        .copied()
        .filter(|k| k.starts_with(&hex))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    match hits.as_slice() {
        [] => Err(LineageError::NotFound(format!("no source version {arg:?}"))),
        [sha] => {
            let names = ix.names.get(sha).cloned().unwrap_or_default();
            let stored_in_clear =
                !names.is_empty() && names.iter().all(|n| !n.starts_with("sha256:"));
            if !id.is_empty() && stored_in_clear && !names.contains(id) {
                return Err(LineageError::NotFound(format!(
                    "no source version {arg:?}: that hash is stored under a different id"
                )));
            }
            Ok(Subject {
                kind: SubjectKind::Source,
                id: format!("source:{sha}"),
                label: source_label(ix, sha),
                query: Some(arg.to_string()),
            })
        }
        many => Err(LineageError::Ambiguous(
            many.iter()
                .take(10)
                .map(|s| format!("source:{s}"))
                .collect(),
        )),
    }
}

pub(crate) fn resolve(
    entries: &[Entry],
    local: Option<&Local>,
    arg: Option<&str>,
    o: &Options,
) -> Result<Subject, LineageError> {
    let fx = Facts::new(entries);
    let ix = Idx::new(&fx);
    let Some(arg) = arg.map(str::trim).filter(|a| !a.is_empty()) else {
        return Ok(Subject {
            kind: SubjectKind::Overview,
            id: "overview".into(),
            label: "this ledger".into(),
            query: None,
        });
    };
    let root = o.repo_root.as_deref();
    if let Some(w) = arg
        .strip_prefix("withholding:")
        .or(Some(arg).filter(|a| is_w_id(a)))
    {
        return if is_w_id(w) {
            subject_withholding(&ix, w, arg)
        } else {
            Err(LineageError::NotFound(format!("no withholding in {arg:?}")))
        };
    }
    let erratum_id = arg
        .strip_prefix("erratum:")
        .or(Some(arg).filter(|a| a.starts_with("E-")))
        .filter(|e| {
            e.starts_with("E-") && e[2..].bytes().all(|b| b.is_ascii_digit()) && e.len() > 2
        });
    if let Some(eid) = erratum_id {
        let cid = ix
            .errata
            .get(eid)
            .and_then(|v| v.first())
            .and_then(|&p| ix.fx.f[p].erratum())
            .map(|e| e.claim_id.clone());
        return match cid {
            Some(c) => Ok(subject_claim(&ix, &c, arg)),
            None => Err(LineageError::NotFound(format!("no erratum {eid}"))),
        };
    }
    if arg.starts_with("erratum:") {
        return Err(LineageError::NotFound(format!("no erratum in {arg:?}")));
    }
    if let Some(p) = arg.strip_prefix("claim:") {
        return by_prefix(&ix, p, arg)?
            .ok_or_else(|| LineageError::NotFound(format!("no claim {arg:?}")));
    }
    if arg.starts_with("source:") {
        return by_source(&ix, arg);
    }
    let file_arg = arg.strip_prefix("file:");
    if file_arg.is_none() {
        let crock = (6..=26).contains(&arg.len())
            && arg
                .chars()
                .all(|c| CROCKFORD.contains(c.to_ascii_uppercase()));
        if crock && let Some(s) = by_prefix(&ix, arg, arg)? {
            return Ok(s);
        }
        if arg.contains("sha256:") {
            return by_source(&ix, arg);
        }
    }
    let named = file_arg.or_else(|| Path::new(arg).is_file().then_some(arg));
    if let Some(p) = named {
        let path = norm_path(p, root);
        if file_claims(&ix, local, &path, root).is_empty() {
            return Err(LineageError::NotFound(
                "no receipt or index row names this path".into(),
            ));
        }
        return Ok(Subject {
            kind: SubjectKind::File,
            id: format!("file:{path}"),
            label: text::cut(&text::hyg(&path), 80),
            query: Some(arg.to_string()),
        });
    }
    Err(LineageError::NotFound(format!("nothing matches {arg:?}")))
}

pub(crate) fn needs_local(entries: &[Entry], s: &Subject) -> Vec<String> {
    match s.kind {
        SubjectKind::Claim => vec![s.id.strip_prefix("claim:").unwrap_or(&s.id).to_string()],
        SubjectKind::File => {
            let fx = Facts::new(entries);
            let ix = Idx::new(&fx);
            let path = s.id.strip_prefix("file:").unwrap_or(&s.id);
            // Occurrence-only claims cannot be known without the index; the CLI reads what the receipts name.
            file_claims(&ix, None, path, None).into_iter().collect()
        }
        SubjectKind::Source | SubjectKind::Overview | SubjectKind::Withholding => Vec::new(),
    }
}
