//! Hook installation for `withsay init` (contract §7.3).

use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// The TSD Claude Code hooks block, verbatim.
pub const CLAUDE_HOOKS: &str = r#"{"hooks":{
 "Stop":[{"hooks":[
   {"type":"command","command":"withsay","args":["hook","claude-code","stop"],"timeout":10},
   {"type":"command","command":"withsay","args":["hook","claude-code","stop","--slow"],"async":true,"asyncRewake":true}]}],
 "SubagentStop":[{"hooks":[{"type":"command","command":"withsay","args":["hook","claude-code","subagent-stop"],"timeout":10}]}],
 "TaskCompleted":[{"hooks":[{"type":"command","command":"withsay","args":["hook","claude-code","task-completed"]}]}],
 "PreCompact":[{"matcher":"auto|manual","hooks":[{"type":"command","command":"withsay","args":["hook","claude-code","pre-compact"]}]}],
 "SessionStart":[{"matcher":"startup|resume|compact","hooks":[{"type":"command","command":"withsay","args":["errata","--inject","claude-code"]}]}],
 "PostToolUse":[{"matcher":"Edit|Write","hooks":[{"type":"command","command":"withsay","args":["hook","claude-code","post-write"]}]}]}}"#;

/// Codex hooks [v0.3]. Same `hooks.json` shape as Claude Code; Codex runs `command` through a shell.
// shortcut: event names and shape assumed from the TSD, not checked against the Codex docs (contract flagged risk).
pub const CODEX_HOOKS: &str = r#"{"hooks":{
 "Stop":[{"hooks":[{"type":"command","command":"withsay hook codex stop","timeout":10}]}],
 "SessionStart":[{"hooks":[{"type":"command","command":"withsay errata --inject codex"}]}]}}"#;

pub const CODEX_TRUST: &str = "Codex runs new hooks only after you trust them: open /hooks in Codex and approve withsay. Repeat after every withsay upgrade that changes the hook command.";

fn same_handler(a: &Value, b: &Value) -> bool {
    a.get("command") == b.get("command") && a.get("args") == b.get("args")
}

/// Appends our handler groups to `existing`, skipping handlers already present. Keeps every other key.
pub fn merge(existing: &mut Value, ours: &Value) -> Result<(), String> {
    let root = existing
        .as_object_mut()
        .ok_or("settings is not a JSON object")?;
    let hooks = root.entry("hooks").or_insert_with(|| json!({}));
    let hooks = hooks
        .as_object_mut()
        .ok_or("\"hooks\" is not a JSON object")?;
    for (event, groups) in ours["hooks"].as_object().into_iter().flatten() {
        let list = hooks.entry(event.clone()).or_insert_with(|| json!([]));
        let list = list
            .as_array_mut()
            .ok_or_else(|| format!("hooks.{event} is not an array"))?;
        for group in groups.as_array().into_iter().flatten() {
            let present: Vec<Value> = list
                .iter()
                .flat_map(|g| g["hooks"].as_array().cloned().unwrap_or_default())
                .collect();
            let missing: Vec<Value> = group["hooks"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|h| !present.iter().any(|p| same_handler(p, h)))
                .cloned()
                .collect();
            if !missing.is_empty() {
                let mut g = group.clone();
                g["hooks"] = Value::Array(missing);
                list.push(g);
            }
        }
    }
    Ok(())
}

fn read_json(path: &Path) -> Result<Value, String> {
    match std::fs::read_to_string(path) {
        Ok(s) if s.trim().is_empty() => Ok(json!({})),
        Ok(s) => serde_json::from_str(&s)
            .map_err(|e| format!("{} does not parse ({e}); left untouched", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(json!({})),
        Err(e) => Err(format!("cannot read {}: {e}", path.display())),
    }
}

fn write_atomic(path: &Path, v: &Value) -> Result<(), String> {
    let dir = path.parent().ok_or("settings path has no parent")?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let tmp = dir.join(".withsay-settings.tmp");
    std::fs::write(&tmp, pretty(v)?).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

fn pretty(v: &Value) -> Result<String, String> {
    let mut text = serde_json::to_string_pretty(v).map_err(|e| e.to_string())?;
    text.push('\n');
    Ok(text)
}

/// The file `install` would write for `path`; writes nothing.
pub fn preview(path: &Path, ours: &str) -> Result<String, String> {
    let ours: Value = serde_json::from_str(ours).map_err(|e| e.to_string())?;
    let mut existing = read_json(path)?;
    merge(&mut existing, &ours).map_err(|e| format!("{}: {e}; left untouched", path.display()))?;
    pretty(&existing)
}

/// Merges `ours` into the JSON file at `path` (created if missing), written atomically.
/// A file that does not parse is left untouched and reported.
pub fn install(path: &Path, ours: &str) -> Result<(), String> {
    let ours: Value = serde_json::from_str(ours).map_err(|e| e.to_string())?;
    let mut existing = read_json(path)?;
    merge(&mut existing, &ours).map_err(|e| format!("{}: {e}; left untouched", path.display()))?;
    write_atomic(path, &existing)
}

/// Takes out of `existing` the handlers `merge` would add (same marker), dropping the groups, events and
/// `hooks` key that this leaves empty. Returns how many handlers were taken out.
pub fn unmerge(existing: &mut Value, ours: &Value) -> Result<usize, String> {
    let root = existing
        .as_object_mut()
        .ok_or("settings is not a JSON object")?;
    let Some(hooks) = root.get_mut("hooks") else {
        return Ok(0);
    };
    let hooks = hooks
        .as_object_mut()
        .ok_or("\"hooks\" is not a JSON object")?;
    let mut n = 0;
    for (event, groups) in ours["hooks"].as_object().into_iter().flatten() {
        let Some(list) = hooks.get_mut(event) else {
            continue;
        };
        let list = list
            .as_array_mut()
            .ok_or_else(|| format!("hooks.{event} is not an array"))?;
        let mine: Vec<&Value> = groups
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|g| g["hooks"].as_array().into_iter().flatten())
            .collect();
        let before = list.len();
        list.retain_mut(|g| {
            let Some(hs) = g["hooks"].as_array_mut() else {
                return true;
            };
            let len = hs.len();
            hs.retain(|h| !mine.iter().any(|m| same_handler(h, m)));
            n += len - hs.len();
            !(hs.is_empty() && len > 0)
        });
        if list.is_empty() && list.len() != before {
            hooks.remove(event);
        }
    }
    if hooks.is_empty() && n > 0 {
        root.remove("hooks");
    }
    Ok(n)
}

/// Takes our handlers out of the file at `path`; `None` when none are there. Returns how many, and whether the file
/// held nothing else (and went too). With `dry_run` nothing is written.
pub fn uninstall(path: &Path, ours: &str, dry_run: bool) -> Result<Option<(usize, bool)>, String> {
    let ours: Value = serde_json::from_str(ours).map_err(|e| e.to_string())?;
    let mut existing = read_json(path)?;
    let n = unmerge(&mut existing, &ours)
        .map_err(|e| format!("{}: {e}; left untouched", path.display()))?;
    if n == 0 {
        return Ok(None);
    }
    let empty = existing.as_object().is_some_and(|o| o.is_empty());
    if !dry_run {
        if empty {
            std::fs::remove_file(path).map_err(|e| e.to_string())?;
        } else {
            write_atomic(path, &existing)?;
        }
    }
    Ok(Some((n, empty)))
}

/// A copy of `plugins/opencode/withsay.ts`, kept inside the crate so the published binary carries it.
pub const OPENCODE_PLUGIN: &str = include_str!("../assets/opencode-withsay.ts");
pub const OPENCODE_NOTE: &str = "OpenCode 1.x loads this plugin; OpenCode 2.x does not run it yet.";

/// The two places OpenCode 1.x reads plugins from under a config directory: current, then older.
pub fn plugin_paths(config_dir: &Path) -> [PathBuf; 2] {
    ["plugins", "plugin"].map(|d| config_dir.join(d).join("withsay.ts"))
}

/// `None` when there is no file, else whether it is exactly the plugin this binary ships.
fn ours(path: &Path) -> Result<Option<bool>, String> {
    match std::fs::read_to_string(path) {
        Ok(s) => Ok(Some(s == OPENCODE_PLUGIN)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("cannot read {}: {e}", path.display())),
    }
}

/// The file `install_plugin` would act on, and whether the shipped plugin is already there; writes nothing.
/// A file that differs is an error.
// shortcut: a plugin shipped by an earlier version also counts as "differs"; keep the old texts once it changes.
pub fn plugin_target(config_dir: &Path) -> Result<(PathBuf, bool), String> {
    let [new, old] = plugin_paths(config_dir);
    // A hand copy in the older directory counts: a second one would load the plugin twice.
    let path = if ours(&old)?.is_some() { old } else { new };
    match ours(&path)? {
        Some(false) => Err(format!(
            "{} differs from the plugin this version ships; left untouched. Move it away and run init again",
            path.display()
        )),
        there => Ok((path, there.is_some())),
    }
}

/// Writes the plugin and says where it is. A file that differs is never overwritten.
pub fn install_plugin(config_dir: &Path) -> Result<PathBuf, String> {
    let (path, there) = plugin_target(config_dir)?;
    if !there {
        let dir = path.parent().ok_or("plugin path has no parent")?;
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let tmp = dir.join(".withsay-plugin.tmp");
        std::fs::write(&tmp, OPENCODE_PLUGIN).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    }
    Ok(path)
}

/// Removes the plugin at `path` if it is the one shipped; `false` when there is no file.
pub fn uninstall_plugin(path: &Path, dry_run: bool) -> Result<bool, String> {
    match ours(path)? {
        None => Ok(false),
        Some(false) => Err(format!(
            "{} differs from the plugin this version ships; left in place",
            path.display()
        )),
        Some(true) => {
            if !dry_run {
                std::fs::remove_file(path).map_err(|e| e.to_string())?;
            }
            Ok(true)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_is_idempotent_and_keeps_other_keys() {
        let ours: Value = serde_json::from_str(CLAUDE_HOOKS).unwrap();
        let mut s = json!({"model":"x","hooks":{"Stop":[{"hooks":[{"type":"command","command":"other"}]}]}});
        merge(&mut s, &ours).unwrap();
        let once = s.clone();
        merge(&mut s, &ours).unwrap();
        assert_eq!(s, once);
        assert_eq!(s["model"], "x");
        let stop = s["hooks"]["Stop"].as_array().unwrap();
        assert_eq!(stop.len(), 2);
        assert_eq!(stop[0]["hooks"][0]["command"], "other");
        assert_eq!(stop[1]["hooks"].as_array().unwrap().len(), 2);
        assert_eq!(
            s["hooks"]["SessionStart"][0]["matcher"],
            "startup|resume|compact"
        );
    }

    #[test]
    fn merge_adds_only_missing_handlers() {
        let ours: Value = serde_json::from_str(CLAUDE_HOOKS).unwrap();
        let mut s = json!({"hooks":{"Stop":[{"hooks":[
            {"type":"command","command":"withsay","args":["hook","claude-code","stop"],"timeout":10}]}]}});
        merge(&mut s, &ours).unwrap();
        let stop = s["hooks"]["Stop"].as_array().unwrap();
        assert_eq!(stop.len(), 2);
        assert_eq!(stop[1]["hooks"][0]["args"][3], "--slow");
    }

    #[test]
    fn unparseable_file_is_left_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        std::fs::write(&p, "{not json").unwrap();
        assert!(install(&p, CLAUDE_HOOKS).is_err());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "{not json");
        let q = dir.path().join("new/settings.json");
        install(&q, CLAUDE_HOOKS).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&q).unwrap()).unwrap();
        assert_eq!(v["hooks"]["PostToolUse"][0]["matcher"], "Edit|Write");
        assert!(merge(&mut json!([]), &v).is_err());
    }

    #[test]
    fn unmerge_undoes_merge_and_keeps_others() {
        let ours: Value = serde_json::from_str(CLAUDE_HOOKS).unwrap();
        let base = json!({"model":"x","hooks":{"Stop":[{"hooks":[{"type":"command","command":"other"}]}]}});
        let mut s = base.clone();
        merge(&mut s, &ours).unwrap();
        assert_eq!(unmerge(&mut s, &ours).unwrap(), 7);
        assert_eq!(s, base);
        assert_eq!(unmerge(&mut s, &ours).unwrap(), 0);
        let mut empty = json!({});
        merge(&mut empty, &ours).unwrap();
        unmerge(&mut empty, &ours).unwrap();
        assert_eq!(empty, json!({}));
    }
}
