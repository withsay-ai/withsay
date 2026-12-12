use crate::{Format, Target};
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use withsay_core::{ArtifactKind, Config, Paths, now_rfc3339};

const MAX_BYTES: u64 = 4 << 20;

/// Files to trace, read from disk (contract §8). Unreadable, non-UTF-8 and over-4-MiB files are skipped;
/// a file reached twice is traced once, as the first kind that listed it.
pub fn file_targets(
    paths: &Paths,
    cwd: &Path,
    config: &Config,
    transcript: Option<&Path>,
) -> Vec<Target> {
    collect(paths, cwd, config, transcript, true).targets
}

/// A file the trace reached and did not read, and why; `link_to` is where a symbolic link points.
pub struct Unread {
    pub path: PathBuf,
    pub why: String,
    pub link_to: Option<PathBuf>,
}

/// What `file_targets_report` found: the texts, the files it could not use, and the `config.trace.paths` patterns
/// that matched no file.
pub struct Found {
    pub targets: Vec<Target>,
    pub unread: Vec<Unread>,
    pub unmatched: Vec<String>,
}

/// `file_targets`, and what it left out instead of leaving it out silently. A symbolic link is never a target: its
/// text is not read here.
pub fn file_targets_report(
    paths: &Paths,
    cwd: &Path,
    config: &Config,
    transcript: Option<&Path>,
) -> Found {
    collect(paths, cwd, config, transcript, false)
}

fn collect(
    paths: &Paths,
    cwd: &Path,
    config: &Config,
    transcript: Option<&Path>,
    follow: bool,
) -> Found {
    let mut unmatched: Vec<String> = Vec::new();
    let mut unread: Vec<Unread> = Vec::new();
    let root = paths.repo_root.clone().unwrap_or_else(|| cwd.to_path_buf());
    let mut found: Vec<(PathBuf, ArtifactKind)> = Vec::new();

    let mut dir = root.clone();
    let below: Vec<Component> = cwd
        .strip_prefix(&root)
        .map(|p| p.components().collect())
        .unwrap_or_default();
    for step in std::iter::once(None).chain(below.into_iter().map(Some)) {
        if let Some(c) = step {
            dir.push(c);
        }
        for name in ["CLAUDE.md", "AGENTS.md"] {
            found.push((dir.join(name), ArtifactKind::Instructions));
        }
    }

    let slug: String = root
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let memory = paths.claude_dir.join("projects").join(slug).join("memory");
    for p in glob(&memory, "**/*.md") {
        found.push((p, ArtifactKind::Memory));
    }
    for p in glob(&paths.codex_dir.join("memories"), "**") {
        found.push((p, ArtifactKind::Memory));
    }
    for pattern in &config.trace.paths {
        // Repo config may set these: never let a pattern leave the repository.
        let p = Path::new(pattern);
        if p.is_absolute() || p.components().any(|c| c == Component::ParentDir) {
            continue;
        }
        let hits = glob(&root, pattern);
        if hits.is_empty() {
            unmatched.push(pattern.clone());
        }
        for p in hits {
            found.push((p, ArtifactKind::Instructions));
        }
    }

    let mut out: Vec<Target> = Vec::new();
    let mut seen: Vec<PathBuf> = Vec::new();
    for (path, kind) in found {
        if seen.contains(&path) {
            continue;
        }
        match read(&path, kind, format_of(&path), follow) {
            Ok(t) => {
                seen.push(path);
                out.push(t);
            }
            Err(Some(u)) => {
                seen.push(path);
                unread.push(u);
            }
            Err(None) => {}
        }
    }
    if let Ok(t) = transcript.map_or(Err(None), |p| {
        read(p, ArtifactKind::Transcript, Format::Jsonl, follow)
    }) {
        out.push(t);
    }
    Found {
        targets: out,
        unread,
        unmatched,
    }
}

/// `Err(None)` is a path that is no file (nothing to say); `Err(Some)` a file that was left out.
fn read(
    path: &Path,
    kind: ArtifactKind,
    format: Format,
    follow: bool,
) -> Result<Target, Option<Unread>> {
    let left = |why: String, link_to: Option<PathBuf>| {
        Err(Some(Unread {
            path: path.to_path_buf(),
            why,
            link_to,
        }))
    };
    let link = std::fs::symlink_metadata(path).map_err(|_| None)?;
    if !follow && link.file_type().is_symlink() {
        let to = std::fs::canonicalize(path)
            .or_else(|_| std::fs::read_link(path))
            .ok();
        // A link to nothing holds nothing.
        return match &to {
            Some(t) if t.is_file() => left("a symbolic link".into(), to),
            _ => Err(None),
        };
    }
    let meta = std::fs::metadata(path).map_err(|_| None)?;
    if !meta.is_file() {
        return Err(None);
    }
    if meta.len() > MAX_BYTES {
        return left("over 4 MiB, so it was not scanned".into(), None);
    }
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) => {
            return left(
                format!("could not be read ({e}), so it was not scanned"),
                None,
            );
        }
    };
    let text = match String::from_utf8(bytes) {
        Ok(t) => t,
        Err(e) => {
            let b = e.as_bytes();
            let utf16 = b.starts_with(&[0xFF, 0xFE]) || b.starts_with(&[0xFE, 0xFF]);
            let what = if utf16 { "UTF-16" } else { "not valid UTF-8" };
            return left(format!("{what}, so it was not scanned"), None);
        }
    };
    let first_seen = meta
        .modified()
        .map(rfc3339)
        .unwrap_or_else(|_| now_rfc3339());
    Ok(Target {
        kind,
        locator: path.display().to_string(),
        format,
        text,
        first_seen,
    })
}

fn format_of(path: &Path) -> Format {
    match path.extension().and_then(|e| e.to_str()) {
        Some("md" | "markdown" | "mdx") => Format::Markdown,
        Some("jsonl") => Format::Jsonl,
        _ => Format::Plain,
    }
}

/// `*` matches within one path segment, `**` any number of segments; nothing else.
/// Wildcards skip dot-entries and do not descend through symlinked directories.
fn glob(base: &Path, pattern: &str) -> Vec<PathBuf> {
    let mut segs: Vec<&str> = pattern
        .split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .collect();
    if segs.last() == Some(&"**") {
        segs.push("*");
    }
    let mut out = Vec::new();
    expand(base.to_path_buf(), &segs, &mut out);
    out
}

fn expand(dir: PathBuf, segs: &[&str], out: &mut Vec<PathBuf>) {
    let Some((seg, rest)) = segs.split_first() else {
        if dir.is_file() {
            out.push(dir);
        }
        return;
    };
    if !seg.contains('*') {
        return expand(dir.join(seg), rest, out);
    }
    if *seg == "**" {
        expand(dir.clone(), rest, out);
    }
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') {
            continue;
        }
        if *seg == "**" {
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                expand(e.path(), segs, out);
            }
        } else if wildmatch(seg.as_bytes(), name.as_bytes()) {
            expand(e.path(), rest, out);
        }
    }
}

fn wildmatch(p: &[u8], s: &[u8]) -> bool {
    match p.split_first() {
        None => s.is_empty(),
        Some((b'*', rest)) => (0..=s.len()).any(|i| wildmatch(rest, &s[i..])),
        Some((c, rest)) => s.first() == Some(c) && wildmatch(rest, &s[1..]),
    }
}

/// UTC, second precision (Hinnant's civil-from-days; trace may not depend on `time`).
fn rfc3339(t: SystemTime) -> String {
    let secs = t
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::Duration;

    fn write(p: &Path, s: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, s).unwrap();
    }

    #[test]
    fn collects_every_source_in_order() {
        let tmp = tempfile::tempdir().unwrap();
        let t = tmp.path();
        let repo = t.join("repo");
        let cwd = repo.join("sub");
        write(&repo.join("CLAUDE.md"), "root");
        write(&repo.join("AGENTS.md"), "agents");
        write(&cwd.join("CLAUDE.md"), "sub");
        write(&repo.join("notes/a.txt"), "progress");
        write(&repo.join("notes/deep/b.txt"), "deep");
        write(&repo.join("notes/.hidden/c.txt"), "hidden");
        write(
            &repo.join("notes/big.txt"),
            &"x".repeat(MAX_BYTES as usize + 1),
        );
        write(&t.join("outside.txt"), "nope");
        let slug: String = repo
            .to_string_lossy()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        let mem = t.join("claude/projects").join(slug).join("memory");
        write(&mem.join("MEMORY.md"), "mem");
        write(&mem.join("x/y.md"), "mem2");
        write(&mem.join("skip.txt"), "no");
        write(&t.join("codex/memories/one"), "codex");
        let transcript = t.join("s.jsonl");
        write(&transcript, "{}\n");
        fs::write(repo.join("notes/bin.txt"), [0xff, 0xfe]).unwrap();

        let paths = Paths {
            user_dir: t.join("u"),
            key_dir: t.join("u"),
            system_config: t.join("none"),
            repo_root: Some(repo.clone()),
            claude_dir: t.join("claude"),
            codex_dir: t.join("codex"),
        };
        let mut config = Config::default();
        config.trace.paths = vec![
            "notes/**".into(),
            "CLAUDE.md".into(),
            "../outside.txt".into(),
        ];
        let got = file_targets(&paths, &cwd, &config, Some(&transcript));
        let rel: Vec<(String, ArtifactKind, Format)> = got
            .iter()
            .map(|g| {
                let p = Path::new(&g.locator).strip_prefix(t).unwrap();
                // Compared with `/` on every platform.
                (p.display().to_string().replace('\\', "/"), g.kind, g.format)
            })
            .collect();
        use ArtifactKind::*;
        let want = [
            ("repo/CLAUDE.md", Instructions, Format::Markdown),
            ("repo/AGENTS.md", Instructions, Format::Markdown),
            ("repo/sub/CLAUDE.md", Instructions, Format::Markdown),
            (
                &*format!("{}/MEMORY.md", mem.strip_prefix(t).unwrap().display()),
                Memory,
                Format::Markdown,
            ),
            (
                &*format!("{}/x/y.md", mem.strip_prefix(t).unwrap().display()),
                Memory,
                Format::Markdown,
            ),
            ("codex/memories/one", Memory, Format::Plain),
            ("repo/notes/a.txt", Instructions, Format::Plain),
            ("repo/notes/deep/b.txt", Instructions, Format::Plain),
            ("s.jsonl", Transcript, Format::Jsonl),
        ];
        let want: Vec<_> = want
            .iter()
            .map(|(p, k, f)| (p.replace('\\', "/"), *k, *f))
            .collect();
        assert_eq!(rel, want);
        assert!(
            got.iter()
                .all(|g| g.first_seen.ends_with('Z') && g.first_seen.len() == 20)
        );
    }

    #[test]
    fn glob_star_stays_in_one_segment() {
        assert!(wildmatch(b"*.md", b"a.md"));
        assert!(!wildmatch(b"*.md", b"a.mdx"));
        assert!(wildmatch(b"a*b*c", b"axxbyyc"));
        let tmp = tempfile::tempdir().unwrap();
        write(&tmp.path().join("d/x.md"), "");
        write(&tmp.path().join("d/e/y.md"), "");
        assert_eq!(glob(tmp.path(), "d/*.md"), vec![tmp.path().join("d/x.md")]);
        assert_eq!(
            glob(tmp.path(), "**/y.md"),
            vec![tmp.path().join("d/e/y.md")]
        );
    }

    #[test]
    fn rfc3339_known_values() {
        assert_eq!(rfc3339(UNIX_EPOCH), "1970-01-01T00:00:00Z");
        let leap = UNIX_EPOCH + Duration::from_secs(951_782_400 + 3_723);
        assert_eq!(rfc3339(leap), "2000-02-29T01:02:03Z");
        let today = UNIX_EPOCH + Duration::from_secs(1_796_860_800);
        assert_eq!(rfc3339(today), "2026-12-10T00:00:00Z");
    }
}
