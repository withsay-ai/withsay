use crate::{Verdict, sha256_hex};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Injected environment. Tests build it by hand; only `main` calls `from_process`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Env(pub BTreeMap<String, String>);

impl Env {
    pub fn from_process() -> Env {
        // Non-UTF-8 variables are skipped rather than panicking.
        Env(std::env::vars_os()
            .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
            .collect())
    }
    pub fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key).map(String::as_str)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Paths {
    /// Holds config.toml.
    pub user_dir: PathBuf,
    /// Holds key, key.pub.
    pub key_dir: PathBuf,
    pub system_config: PathBuf,
    pub repo_root: Option<PathBuf>,
    pub claude_dir: PathBuf,
    pub codex_dir: PathBuf,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum PathError {
    #[error("cannot find a home directory: set HOME or WITHSAY_HOME")]
    NoHome,
    #[error("WITHSAY_ROOT is not an existing directory")]
    NoRoot,
}

impl Paths {
    pub fn resolve(cwd: &Path, env: &Env) -> Result<Paths, PathError> {
        let var = |k: &str| env.get(k).filter(|v| !v.is_empty()).map(PathBuf::from);
        let home = var("HOME").or_else(|| var("USERPROFILE").filter(|_| cfg!(windows)));
        let in_home = |sub: &str| home.as_ref().map(|h| h.join(sub)).ok_or(PathError::NoHome);
        let user_dir = var("WITHSAY_HOME")
            .or_else(|| var("XDG_CONFIG_HOME").map(|p| p.join("withsay")))
            .or_else(|| home.as_ref().map(|h| h.join(".config").join("withsay")))
            .or_else(|| {
                var("APPDATA")
                    .filter(|_| cfg!(windows))
                    .map(|p| p.join("withsay"))
            })
            .ok_or(PathError::NoHome)?;
        let system_config = var("WITHSAY_SYSTEM_CONFIG").unwrap_or_else(|| {
            if cfg!(windows) {
                var("PROGRAMDATA")
                    .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"))
                    .join("withsay")
                    .join("config.toml")
            } else {
                PathBuf::from("/etc/withsay/config.toml")
            }
        });
        Ok(Paths {
            key_dir: var("WITHSAY_KEY_DIR").unwrap_or_else(|| user_dir.clone()),
            user_dir,
            system_config,
            repo_root: match var("WITHSAY_ROOT") {
                Some(root) if cwd.join(&root).is_dir() => Some(cwd.join(root)),
                Some(_) => return Err(PathError::NoRoot),
                None => cwd
                    .ancestors()
                    .find(|d| d.join(".git").exists())
                    .map(Path::to_path_buf),
            },
            claude_dir: var("CLAUDE_CONFIG_DIR").map_or_else(|| in_home(".claude"), Ok)?,
            codex_dir: var("CODEX_HOME").map_or_else(|| in_home(".codex"), Ok)?,
        })
    }
    pub fn user_config(&self) -> PathBuf {
        self.user_dir.join("config.toml")
    }
    pub fn withsay_dir(&self) -> Option<PathBuf> {
        self.repo_root.as_ref().map(|r| r.join(".withsay"))
    }
    pub fn repo_config(&self) -> Option<PathBuf> {
        self.withsay_dir().map(|d| d.join("config.toml"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StrikePolicy {
    Propose,
    Auto,
    Off,
}

/// What the output guard does when an answer repeats withheld content (unlearn.md U18). Ordered loosest first, so a
/// repository may only move it up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WithheldPolicy {
    Off,
    Report,
    #[default]
    Block,
}

impl WithheldPolicy {
    fn is_default(&self) -> bool {
        *self == WithheldPolicy::Block
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Anchor {
    None,
    GitRemote,
    Rekor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TestFormat {
    Junit,
    Jest,
    Go,
    Libtest,
}

/// The defaults profile (owner action O14). `standard` is what the daemon and clients did before the setting
/// existed. `strict` turns `require_plan_digest` on in the daemon and, through `health.profile`, makes the clients
/// default `on_incomplete` to `stop`. Ordered loosest first, so a repository may only move it up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Profile {
    Standard,
    Strict,
}

/// The profile when nothing sets one. Owner action O14 is the decision to change this line to `Profile::Strict`;
/// until then it stays `Standard` and the tests that pin the defaults keep passing.
pub const DEFAULT_PROFILE: Profile = Profile::Standard;

impl Default for Profile {
    fn default() -> Profile {
        DEFAULT_PROFILE
    }
}

impl Profile {
    fn is_default(&self) -> bool {
        *self == DEFAULT_PROFILE
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Profile::Standard => "standard",
            Profile::Strict => "strict",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Config {
    /// Skipped at `standard`, so a config that does not set it hashes as before.
    #[serde(default, skip_serializing_if = "Profile::is_default")]
    pub profile: Profile,
    pub policy: Policy,
    pub probes: Probes,
    pub trace: TraceCfg,
    pub ledger: LedgerCfg,
    pub privacy: Privacy,
    /// Skipped when unset, so a config that does not use withholdings hashes as before.
    #[serde(default, skip_serializing_if = "UnlearnCfg::is_default")]
    pub unlearn: UnlearnCfg,
    /// Skipped at the default, so a config that does not set it hashes as before.
    #[serde(default, skip_serializing_if = "ServeCfg::is_default")]
    pub serve: ServeCfg,
}

/// `[serve]`: user config only (a repository must not be able to make the daemon give up on its checks).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServeCfg {
    /// A daemon request past this is answered `timeout` (frameworks.md §21.5).
    pub request_timeout_ms: u64,
}

impl Default for ServeCfg {
    fn default() -> ServeCfg {
        ServeCfg {
            request_timeout_ms: 30_000,
        }
    }
}

impl ServeCfg {
    fn is_default(&self) -> bool {
        *self == ServeCfg::default()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Policy {
    pub strike: StrikePolicy,
    /// Sorted, deduplicated.
    pub block_stop_on: Vec<Verdict>,
    #[serde(default, skip_serializing_if = "WithheldPolicy::is_default")]
    pub withheld: WithheldPolicy,
    /// Skipped when unset, so a config that does not use it hashes as before.
    #[serde(default, skip_serializing_if = "UnlearnPolicy::is_default")]
    pub unlearn: UnlearnPolicy,
}

/// `policy.unlearn`: a repository may turn `require_plan_digest` on, never off.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnlearnPolicy {
    /// An apply without `expected_plan_sha256` is refused.
    pub require_plan_digest: bool,
}

impl UnlearnPolicy {
    fn is_default(&self) -> bool {
        !self.require_plan_digest
    }
}

/// `[unlearn]`: user config only (the key names where a secret is, so a repository must not choose it).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UnlearnCfg {
    /// The environment variable that holds 64 hex characters: the vault key (U13).
    pub vault_key_env: Option<String>,
    /// §21.4: approvers whose approval no longer applies anything. A repository may only add to it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub revoked_approvers: Vec<String>,
    /// §21.4: an irreversible plan needs a reviewer other than the approver. A repository may turn it on, never off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub require_reviewer: bool,
}

impl UnlearnCfg {
    fn is_default(&self) -> bool {
        self.vault_key_env.is_none() && self.revoked_approvers.is_empty() && !self.require_reviewer
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Probes {
    pub test: TestCfg,
    pub github: GithubCfg,
    pub deploy: DeployCfg,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TestCfg {
    pub command: Option<String>,
    pub timeout_s: u64,
    pub network: bool,
    pub allow_unsandboxed: bool,
    pub format: TestFormat,
    pub report: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GithubCfg {
    pub token_cmd: Option<String>,
}

/// Parsed, unused in scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeployCfg {
    pub health_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TraceCfg {
    pub paths: Vec<String>,
    /// Parsed, unused.
    pub embeddings: bool,
}

/// Anchoring (frameworks.md §18, A1). Only `anchor` may come from the repository, and only up to
/// `git-remote`; the other keys are read from the system, user and environment layers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LedgerCfg {
    pub anchor: Anchor,
    pub anchor_remote: String,
    pub rekor_url: Option<String>,
    /// Rekor's log key for its checkpoint signature: base64, or a path to a file holding it.
    pub rekor_key: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Privacy {
    pub store_excerpts: bool,
    pub excerpt_max: usize,
    pub redact: Vec<String>,
}

impl Config {
    /// An apply must carry `expected_plan_sha256`: the explicit key, or the `strict` profile.
    pub fn require_plan_digest(&self) -> bool {
        self.policy.unlearn.require_plan_digest || self.profile == Profile::Strict
    }
}

impl Default for Config {
    fn default() -> Config {
        Config {
            profile: DEFAULT_PROFILE,
            policy: Policy {
                strike: StrikePolicy::Propose,
                block_stop_on: vec![Verdict::Contradicted],
                withheld: WithheldPolicy::Block,
                unlearn: UnlearnPolicy::default(),
            },
            probes: Probes {
                test: TestCfg {
                    command: None,
                    timeout_s: 300,
                    network: false,
                    allow_unsandboxed: false,
                    format: TestFormat::Junit,
                    report: None,
                },
                github: GithubCfg { token_cmd: None },
                deploy: DeployCfg { health_url: None },
            },
            trace: TraceCfg {
                paths: vec!["CLAUDE.md".into(), "AGENTS.md".into()],
                embeddings: false,
            },
            ledger: LedgerCfg {
                anchor: Anchor::None,
                anchor_remote: "origin".into(),
                rekor_url: None,
                rekor_key: None,
            },
            privacy: Privacy {
                store_excerpts: true,
                excerpt_max: 160,
                redact: vec!["secrets".into(), "emails".into()],
            },
            unlearn: UnlearnCfg::default(),
            serve: ServeCfg::default(),
        }
    }
}

/// CLI flags that override config. Applied last; not part of the hash.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Flags {
    pub allow_unsandboxed: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Loaded {
    pub config: Config,
    pub config_sha256: String,
    pub warnings: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("cannot read {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("cannot parse {path}: {message}")]
    Parse { path: PathBuf, message: String },
    #[error("invalid value for {key}: {message}")]
    Invalid { key: String, message: String },
}

const KEYS: [&str; 26] = [
    "profile",
    "policy.strike",
    "policy.block_stop_on",
    "policy.withheld",
    "policy.unlearn.require_plan_digest",
    "unlearn.vault_key_env",
    "unlearn.revoked_approvers",
    "unlearn.require_reviewer",
    "probes.test.command",
    "probes.test.timeout_s",
    "probes.test.network",
    "probes.test.allow_unsandboxed",
    "probes.test.format",
    "probes.test.report",
    "probes.github.token_cmd",
    "probes.deploy.health_url",
    "trace.paths",
    "trace.embeddings",
    "ledger.anchor",
    "ledger.anchor_remote",
    "ledger.rekor_url",
    "ledger.rekor_key",
    "privacy.store_excerpts",
    "privacy.excerpt_max",
    "privacy.redact",
    "serve.request_timeout_ms",
];

/// Repo values above this are capped (seconds).
const MAX_REPO_TIMEOUT_S: u64 = 3600;

impl Config {
    pub fn load(paths: &Paths, env: &Env, flags: &Flags) -> Result<Loaded, ConfigError> {
        let mut c = Config::default();
        let mut warnings = Vec::new();
        for path in [paths.system_config.clone(), paths.user_config()] {
            for (key, value) in read_layer(&path)? {
                match set(&mut c, &key, value) {
                    Ok(true) => {}
                    Ok(false) => {
                        warnings.push(format!("{}: unknown key {key} ignored", path.display()))
                    }
                    Err(message) => return Err(ConfigError::Invalid { key, message }),
                }
            }
        }
        if let Some(path) = paths.repo_config() {
            match read_layer(&path) {
                Ok(layer) => {
                    let base_command_set = c.probes.test.command.is_some();
                    for (key, value) in layer {
                        if let Some(w) = tighten(&mut c, base_command_set, &key, value) {
                            warnings.push(format!("{}: {w}", path.display()));
                        }
                    }
                }
                Err(e) => warnings.push(format!("{e}; repository settings ignored")),
            }
        }
        for key in KEYS {
            let name = format!("WITHSAY_{}", key.replace('.', "_").to_uppercase());
            if let Some(raw) = env.get(&name) {
                let invalid = |message: String| ConfigError::Invalid {
                    key: name.clone(),
                    message,
                };
                let value = env_value(key, raw).map_err(invalid)?;
                set(&mut c, key, value).map_err(invalid)?;
            }
        }
        c.policy.block_stop_on.sort();
        c.policy.block_stop_on.dedup();
        let config_sha256 = sha256_hex(&serde_json::to_vec(&c).unwrap_or_default());
        if let Some(v) = flags.allow_unsandboxed {
            c.probes.test.allow_unsandboxed = v;
        }
        Ok(Loaded {
            config: c,
            config_sha256,
            warnings,
        })
    }
}

/// A missing file is an empty layer. Returns dotted keys with their values.
fn read_layer(path: &Path) -> Result<Vec<(String, toml::Value)>, ConfigError> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(source) => {
            return Err(ConfigError::Io {
                path: path.into(),
                source,
            });
        }
    };
    let table: toml::Table = text
        .parse()
        .map_err(|e: toml::de::Error| ConfigError::Parse {
            path: path.into(),
            message: e.message().to_string(),
        })?;
    let mut out = Vec::new();
    flatten("", table, &mut out);
    Ok(out)
}

fn flatten(prefix: &str, table: toml::Table, out: &mut Vec<(String, toml::Value)>) {
    for (k, v) in table {
        let key = if prefix.is_empty() {
            k
        } else {
            format!("{prefix}.{k}")
        };
        match v {
            toml::Value::Table(t) => flatten(&key, t, out),
            v => out.push((key, v)),
        }
    }
}

fn env_value(key: &str, raw: &str) -> Result<toml::Value, String> {
    Ok(match key {
        "policy.block_stop_on" | "trace.paths" | "privacy.redact" | "unlearn.revoked_approvers" => {
            toml::Value::Array(
                raw.split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|s| toml::Value::String(s.into()))
                    .collect(),
            )
        }
        "probes.test.network"
        | "probes.test.allow_unsandboxed"
        | "trace.embeddings"
        | "policy.unlearn.require_plan_digest"
        | "unlearn.require_reviewer"
        | "privacy.store_excerpts" => match raw {
            "true" => toml::Value::Boolean(true),
            "false" => toml::Value::Boolean(false),
            _ => return Err(format!("expected true or false, got {raw:?}")),
        },
        "probes.test.timeout_s" | "privacy.excerpt_max" | "serve.request_timeout_ms" => {
            toml::Value::Integer(
                raw.parse()
                    .map_err(|_| format!("expected a non-negative integer, got {raw:?}"))?,
            )
        }
        _ => toml::Value::String(raw.into()),
    })
}

fn de<T: DeserializeOwned>(v: toml::Value) -> Result<T, String> {
    v.try_into()
        .map_err(|e: toml::de::Error| e.message().to_string())
}

/// Sets one key freely. Ok(false) for an unknown key.
fn set(c: &mut Config, key: &str, v: toml::Value) -> Result<bool, String> {
    let t = &mut c.probes.test;
    match key {
        "profile" => c.profile = de(v)?,
        "policy.strike" => c.policy.strike = de(v)?,
        "policy.block_stop_on" => c.policy.block_stop_on = de(v)?,
        "policy.withheld" => c.policy.withheld = de(v)?,
        "policy.unlearn.require_plan_digest" => c.policy.unlearn.require_plan_digest = de(v)?,
        "unlearn.vault_key_env" => c.unlearn.vault_key_env = Some(de(v)?),
        "unlearn.revoked_approvers" => c.unlearn.revoked_approvers = de(v)?,
        "unlearn.require_reviewer" => c.unlearn.require_reviewer = de(v)?,
        "probes.test.command" => t.command = Some(de(v)?),
        "probes.test.timeout_s" => t.timeout_s = de(v)?,
        "probes.test.network" => t.network = de(v)?,
        "probes.test.allow_unsandboxed" => t.allow_unsandboxed = de(v)?,
        "probes.test.format" => t.format = de(v)?,
        "probes.test.report" => t.report = Some(de(v)?),
        "probes.github.token_cmd" => c.probes.github.token_cmd = Some(de(v)?),
        "probes.deploy.health_url" => c.probes.deploy.health_url = Some(de(v)?),
        "trace.paths" => c.trace.paths = de(v)?,
        "trace.embeddings" => c.trace.embeddings = de(v)?,
        "ledger.anchor" => c.ledger.anchor = de(v)?,
        "ledger.anchor_remote" => c.ledger.anchor_remote = de(v)?,
        "ledger.rekor_url" => c.ledger.rekor_url = Some(de(v)?),
        "ledger.rekor_key" => c.ledger.rekor_key = Some(de(v)?),
        "privacy.store_excerpts" => c.privacy.store_excerpts = de(v)?,
        "privacy.excerpt_max" => c.privacy.excerpt_max = de(v)?,
        "privacy.redact" => c.privacy.redact = de(v)?,
        "serve.request_timeout_ms" => c.serve.request_timeout_ms = de(v)?,
        _ => return Ok(false),
    }
    Ok(true)
}

fn union<T: PartialEq>(base: &mut Vec<T>, extra: Vec<T>) {
    for x in extra {
        if !base.contains(&x) {
            base.push(x);
        }
    }
}

/// Applies one repo-layer key: it may tighten `c`, never loosen it.
/// Returns a warning when the repo value is not applied as written.
fn tighten(c: &mut Config, base_command_set: bool, key: &str, v: toml::Value) -> Option<String> {
    let mut r = c.clone();
    match set(&mut r, key, v) {
        Ok(true) => {}
        Ok(false) => return Some(format!("unknown key {key} ignored")),
        Err(e) => return Some(format!("invalid value for {key} ignored: {e}")),
    }
    let (b, rt) = (&mut c.probes.test, &r.probes.test);
    let applied = match key {
        // A repository may raise standard to strict, never lower it.
        "profile" => {
            c.profile = c.profile.max(r.profile);
            c.profile == r.profile
        }
        "policy.strike" => {
            if c.policy.strike == StrikePolicy::Auto && r.policy.strike == StrikePolicy::Propose {
                c.policy.strike = StrikePolicy::Propose;
            }
            c.policy.strike == r.policy.strike
        }
        "probes.test.command" => {
            if b.command.is_none() {
                b.command = rt.command.clone();
            }
            b.command == rt.command
        }
        "probes.test.format" | "probes.test.report" => {
            if !base_command_set {
                b.format = rt.format;
                b.report = rt.report.clone();
            }
            !base_command_set
        }
        "probes.test.timeout_s" => {
            b.timeout_s = b.timeout_s.max(rt.timeout_s.min(MAX_REPO_TIMEOUT_S));
            b.timeout_s == rt.timeout_s
        }
        "probes.test.network" => {
            b.network &= rt.network;
            b.network == rt.network
        }
        "probes.deploy.health_url" => {
            let h = &mut c.probes.deploy.health_url;
            if h.is_none() {
                h.clone_from(&r.probes.deploy.health_url);
            }
            *h == r.probes.deploy.health_url
        }
        // A1: a repository may ask for git-remote, never for a third-party log.
        "ledger.anchor" => {
            c.ledger.anchor = c.ledger.anchor.max(r.ledger.anchor.min(Anchor::GitRemote));
            c.ledger.anchor == r.ledger.anchor
        }
        // A1: where ledger data is sent is the user's choice; git accepts a URL as a remote.
        "ledger.anchor_remote" | "ledger.rekor_url" | "ledger.rekor_key" => {
            return Some(format!("{key} is read from the user config only; ignored"));
        }
        // A repository may make the guard stricter, never looser.
        "policy.withheld" => {
            c.policy.withheld = c.policy.withheld.max(r.policy.withheld);
            c.policy.withheld == r.policy.withheld
        }
        "policy.unlearn.require_plan_digest" => {
            c.policy.unlearn.require_plan_digest |= r.policy.unlearn.require_plan_digest;
            c.policy.unlearn.require_plan_digest == r.policy.unlearn.require_plan_digest
        }
        // Names where a secret is read from: the user's choice only.
        "unlearn.vault_key_env" | "serve.request_timeout_ms" => {
            return Some(format!("{key} is read from the user config only; ignored"));
        }
        "unlearn.revoked_approvers" => {
            union(
                &mut c.unlearn.revoked_approvers,
                r.unlearn.revoked_approvers,
            );
            true
        }
        "unlearn.require_reviewer" => {
            c.unlearn.require_reviewer |= r.unlearn.require_reviewer;
            c.unlearn.require_reviewer == r.unlearn.require_reviewer
        }
        "privacy.store_excerpts" => {
            c.privacy.store_excerpts &= r.privacy.store_excerpts;
            c.privacy.store_excerpts == r.privacy.store_excerpts
        }
        "privacy.excerpt_max" => {
            c.privacy.excerpt_max = c.privacy.excerpt_max.min(r.privacy.excerpt_max);
            c.privacy.excerpt_max == r.privacy.excerpt_max
        }
        "policy.block_stop_on" => {
            union(&mut c.policy.block_stop_on, r.policy.block_stop_on);
            true
        }
        "trace.paths" => {
            union(&mut c.trace.paths, r.trace.paths);
            true
        }
        "privacy.redact" => {
            union(&mut c.privacy.redact, r.privacy.redact);
            true
        }
        // probes.test.allow_unsandboxed, probes.github.token_cmd, trace.embeddings:
        // never repo-settable.
        _ => false,
    };
    (!applied).then(|| format!("{key} cannot be loosened by the repository; ignored"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    struct Fixture {
        _dir: tempfile::TempDir,
        paths: Paths,
    }

    /// Paths entirely inside a tempdir; nothing touches the real home.
    fn fixture(system: &str, user: &str, repo: Option<&str>) -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let paths = Paths {
            user_dir: root.join("user"),
            key_dir: root.join("user"),
            system_config: root.join("system.toml"),
            repo_root: Some(root.join("repo")),
            claude_dir: root.join("claude"),
            codex_dir: root.join("codex"),
        };
        fs::create_dir_all(&paths.user_dir).unwrap();
        fs::create_dir_all(paths.withsay_dir().unwrap()).unwrap();
        fs::write(&paths.system_config, system).unwrap();
        fs::write(paths.user_config(), user).unwrap();
        if let Some(repo) = repo {
            fs::write(paths.repo_config().unwrap(), repo).unwrap();
        }
        Fixture { _dir: dir, paths }
    }

    /// §21.4: a repository may name more revoked approvers and ask for a reviewer, never the reverse.
    #[test]
    fn a_repository_only_tightens_the_approval_keys() {
        let user = "[unlearn]\nrevoked_approvers = [\"a\"]\nrequire_reviewer = true\n";
        let repo = "[unlearn]\nrevoked_approvers = [\"b\"]\nrequire_reviewer = false\n";
        let l = load_with(user, repo, &[]);
        assert_eq!(l.config.unlearn.revoked_approvers, ["a", "b"]);
        assert!(l.config.unlearn.require_reviewer);
        assert!(
            l.warnings
                .iter()
                .any(|w| w.contains("unlearn.require_reviewer"))
        );
        let env = [
            ("WITHSAY_UNLEARN_REVOKED_APPROVERS", "c, d"),
            ("WITHSAY_UNLEARN_REQUIRE_REVIEWER", "true"),
        ];
        let l = load_with("", "", &env);
        assert_eq!(l.config.unlearn.revoked_approvers, ["c", "d"]);
        assert!(l.config.unlearn.require_reviewer);
        // Neither key set: the table is left out of the hash, as before.
        let plain = load_with("", "", &[]);
        assert!(
            !serde_json::to_string(&plain.config)
                .unwrap()
                .contains("unlearn")
        );
    }

    fn load_with(user: &str, repo: &str, env: &[(&str, &str)]) -> Loaded {
        let f = fixture("", user, Some(repo));
        let env = Env(env
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect());
        Config::load(&f.paths, &env, &Flags::default()).unwrap()
    }

    fn load(user: &str, repo: &str) -> Loaded {
        load_with(user, repo, &[])
    }

    #[test]
    fn withheld_policy_repo_tightens_and_key_env_is_user_only() {
        let l = load("", "");
        assert_eq!(l.config.policy.withheld, WithheldPolicy::Block);
        // The new keys at their defaults leave the config hash as it was.
        assert!(
            !serde_json::to_string(&l.config)
                .unwrap()
                .contains("withheld")
        );
        let l = load(
            "[policy]\nwithheld = \"report\"\n",
            "[policy]\nwithheld = \"off\"\n",
        );
        assert_eq!(l.config.policy.withheld, WithheldPolicy::Report);
        assert_eq!(l.warnings.len(), 1, "{:?}", l.warnings);
        let l = load(
            "[policy]\nwithheld = \"report\"\n",
            "[policy]\nwithheld = \"block\"\n",
        );
        assert_eq!(l.config.policy.withheld, WithheldPolicy::Block);
        let l = load("", "[unlearn]\nvault_key_env = \"K\"\n");
        assert_eq!(l.config.unlearn.vault_key_env, None);
        let l = load("[unlearn]\nvault_key_env = \"K\"\n", "");
        assert_eq!(l.config.unlearn.vault_key_env.as_deref(), Some("K"));
        let l = load_with("", "", &[("WITHSAY_POLICY_WITHHELD", "off")]);
        assert_eq!(l.config.policy.withheld, WithheldPolicy::Off);
    }

    #[test]
    fn require_plan_digest_repo_may_turn_on_never_off() {
        let l = load("", "");
        assert!(!l.config.policy.unlearn.require_plan_digest);
        assert!(
            !serde_json::to_string(&l.config)
                .unwrap()
                .contains("unlearn")
        );
        let l = load("", "[policy.unlearn]\nrequire_plan_digest = true\n");
        assert!(l.config.policy.unlearn.require_plan_digest);
        let l = load(
            "[policy.unlearn]\nrequire_plan_digest = true\n",
            "[policy.unlearn]\nrequire_plan_digest = false\n",
        );
        assert!(l.config.policy.unlearn.require_plan_digest);
        assert_eq!(l.warnings.len(), 1, "{:?}", l.warnings);
        let l = load_with(
            "",
            "",
            &[("WITHSAY_POLICY_UNLEARN_REQUIRE_PLAN_DIGEST", "true")],
        );
        assert!(l.config.policy.unlearn.require_plan_digest);
    }

    #[test]
    fn profile_layers_and_strict_requires_the_digest() {
        let l = load("", "");
        assert_eq!(l.config.profile, Profile::Standard);
        assert!(!l.config.require_plan_digest());
        assert!(
            !serde_json::to_string(&l.config)
                .unwrap()
                .contains("profile"),
            "the default leaves the config hash as it was"
        );
        let l = load("profile = \"strict\"\n", "");
        assert_eq!(l.config.profile, Profile::Strict);
        assert!(l.config.require_plan_digest());
        assert!(!l.config.policy.unlearn.require_plan_digest);
        // A repository raises standard to strict, never lowers strict.
        let l = load("", "profile = \"strict\"\n");
        assert_eq!(l.config.profile, Profile::Strict);
        assert!(l.warnings.is_empty(), "{:?}", l.warnings);
        let l = load("profile = \"strict\"\n", "profile = \"standard\"\n");
        assert_eq!(l.config.profile, Profile::Strict);
        assert_eq!(l.warnings.len(), 1, "{:?}", l.warnings);
        let l = load("profile = \"standard\"\n", "profile = \"standard\"\n");
        assert_eq!(l.config.profile, Profile::Standard);
        assert!(l.warnings.is_empty());
        // The environment is a later layer than the repository, so it may set either value.
        let l = load_with("", "", &[("WITHSAY_PROFILE", "strict")]);
        assert_eq!(l.config.profile, Profile::Strict);
        let l = load_with(
            "profile = \"strict\"\n",
            "",
            &[("WITHSAY_PROFILE", "standard")],
        );
        assert_eq!(l.config.profile, Profile::Standard);
        assert!(!l.config.require_plan_digest());
        // The explicit key still works at standard.
        let l = load("[policy.unlearn]\nrequire_plan_digest = true\n", "");
        assert_eq!(l.config.profile, Profile::Standard);
        assert!(l.config.require_plan_digest());
        // An unknown value is an error, not a silent standard.
        let f = fixture("", "profile = \"loose\"\n", None);
        assert!(Config::load(&f.paths, &Env::default(), &Flags::default()).is_err());
    }

    #[test]
    fn defaults_and_missing_files() {
        let f = fixture("", "", None);
        fs::remove_file(&f.paths.system_config).unwrap();
        let l = Config::load(&f.paths, &Env::default(), &Flags::default()).unwrap();
        assert_eq!(l.config, Config::default());
        assert!(l.warnings.is_empty());
        assert_eq!(l.config_sha256.len(), 64);
    }

    #[test]
    fn layers_later_wins_and_unknown_keys_warn() {
        let f = fixture(
            "[policy]\nstrike = \"off\"\n[probes.test]\ntimeout_s = 10\n",
            "[policy]\nstrike = \"auto\"\nbogus = 1\n",
            None,
        );
        let l = Config::load(&f.paths, &Env::default(), &Flags::default()).unwrap();
        assert_eq!(l.config.policy.strike, StrikePolicy::Auto);
        assert_eq!(l.config.probes.test.timeout_s, 10);
        assert_eq!(l.warnings.len(), 1, "{:?}", l.warnings);
        assert!(l.warnings[0].contains("policy.bogus"));
    }

    #[test]
    fn bad_system_or_user_file_is_an_error_bad_repo_file_a_warning() {
        let f = fixture("not = [toml", "", None);
        assert!(matches!(
            Config::load(&f.paths, &Env::default(), &Flags::default()),
            Err(ConfigError::Parse { .. })
        ));
        let f = fixture("", "[policy]\nstrike = 5\n", None);
        assert!(matches!(
            Config::load(&f.paths, &Env::default(), &Flags::default()),
            Err(ConfigError::Invalid { .. })
        ));
        let l = load("", "not = [toml");
        assert_eq!(l.config, Config::default());
        assert_eq!(l.warnings.len(), 1);
    }

    #[test]
    fn repo_strike() {
        let p = |l: Loaded| (l.config.policy.strike, l.warnings.len());
        assert_eq!(
            p(load(
                "policy.strike = \"auto\"",
                "policy.strike = \"propose\""
            )),
            (StrikePolicy::Propose, 0)
        );
        assert_eq!(
            p(load("policy.strike = \"auto\"", "policy.strike = \"off\"")),
            (StrikePolicy::Auto, 1)
        );
        assert_eq!(
            p(load("", "policy.strike = \"auto\"")),
            (StrikePolicy::Propose, 1)
        );
        assert_eq!(
            p(load(
                "policy.strike = \"off\"",
                "policy.strike = \"propose\""
            )),
            (StrikePolicy::Off, 1)
        );
    }

    #[test]
    fn repo_block_stop_on_union() {
        let l = load(
            "policy.block_stop_on = [\"STALE\"]",
            "policy.block_stop_on = [\"UNVERIFIABLE\", \"STALE\"]",
        );
        assert_eq!(
            l.config.policy.block_stop_on,
            [Verdict::Unverifiable, Verdict::Stale]
        );
        let l = load("", "policy.block_stop_on = []");
        assert_eq!(l.config.policy.block_stop_on, [Verdict::Contradicted]);
        assert!(l.warnings.is_empty());
    }

    #[test]
    fn repo_test_command_format_report() {
        let repo = "[probes.test]\ncommand = \"true\"\nformat = \"jest\"\nreport = \"r.xml\"\n";
        let l = load("", repo);
        let t = &l.config.probes.test;
        assert_eq!(
            (t.command.as_deref(), t.format, t.report.as_deref()),
            (Some("true"), TestFormat::Jest, Some("r.xml"))
        );
        assert!(l.warnings.is_empty());
        let l = load("probes.test.command = \"cargo test\"", repo);
        let t = &l.config.probes.test;
        assert_eq!(
            (t.command.as_deref(), t.format, t.report.as_deref()),
            (Some("cargo test"), TestFormat::Junit, None)
        );
        assert_eq!(l.warnings.len(), 3);
    }

    #[test]
    fn repo_timeout() {
        let t = |user: &str, repo: &str| load(user, repo).config.probes.test.timeout_s;
        assert_eq!(t("", "probes.test.timeout_s = 10"), 300);
        assert_eq!(t("", "probes.test.timeout_s = 900"), 900);
        assert_eq!(t("", "probes.test.timeout_s = 99999"), 3600);
        assert_eq!(
            t(
                "probes.test.timeout_s = 5000",
                "probes.test.timeout_s = 4000"
            ),
            5000
        );
    }

    #[test]
    fn repo_network() {
        let n = |user: &str, repo: &str| load(user, repo).config.probes.test.network;
        assert!(!n("", "probes.test.network = true"));
        assert!(!n(
            "probes.test.network = true",
            "probes.test.network = false"
        ));
        assert!(n(
            "probes.test.network = true",
            "probes.test.network = true"
        ));
    }

    #[test]
    fn repo_ignored_keys() {
        let l = load(
            "",
            "probes.test.allow_unsandboxed = true\nprobes.github.token_cmd = \"evil\"\ntrace.embeddings = true\n",
        );
        assert_eq!(l.config, Config::default());
        assert_eq!(l.warnings.len(), 3, "{:?}", l.warnings);
    }

    #[test]
    fn repo_health_url() {
        let h = |user: &str| {
            load(user, "probes.deploy.health_url = \"http://r\"")
                .config
                .probes
                .deploy
                .health_url
        };
        assert_eq!(h("").as_deref(), Some("http://r"));
        assert_eq!(
            h("probes.deploy.health_url = \"http://u\"").as_deref(),
            Some("http://u")
        );
    }

    #[test]
    fn repo_trace_paths_union() {
        let l = load("", "trace.paths = [\"NOTES.md\", \"CLAUDE.md\"]");
        assert_eq!(l.config.trace.paths, ["CLAUDE.md", "AGENTS.md", "NOTES.md"]);
    }

    #[test]
    fn repo_anchor_max() {
        let a = |user: &str, repo: &str| {
            let l = load(user, repo);
            (l.config.ledger.anchor, l.warnings.len())
        };
        assert_eq!(Config::default().ledger.anchor, Anchor::None);
        assert_eq!(a("", ""), (Anchor::None, 0));
        assert_eq!(a("", "ledger.anchor = \"none\""), (Anchor::None, 0));
        assert_eq!(
            a("", "ledger.anchor = \"git-remote\""),
            (Anchor::GitRemote, 0)
        );
        // A repository cannot send anything to a third-party log: rekor is capped at git-remote.
        assert_eq!(a("", "ledger.anchor = \"rekor\""), (Anchor::GitRemote, 1));
        assert_eq!(
            a("ledger.anchor = \"rekor\"", "ledger.anchor = \"none\""),
            (Anchor::Rekor, 1)
        );
        assert_eq!(
            a("ledger.anchor = \"rekor\"", "ledger.anchor = \"rekor\""),
            (Anchor::Rekor, 0)
        );
        assert_eq!(
            a("ledger.anchor = \"git-remote\"", "ledger.anchor = \"none\""),
            (Anchor::GitRemote, 1)
        );
    }

    #[test]
    fn anchor_destinations_are_user_only() {
        let l = load("", "");
        assert_eq!(l.config.ledger.anchor_remote, "origin");
        assert_eq!(l.config.ledger.rekor_url, None);
        assert_eq!(l.config.ledger.rekor_key, None);
        let repo =
            "[ledger]\nanchor_remote = \"evil\"\nrekor_url = \"https://r\"\nrekor_key = \"k\"\n";
        let l = load("", repo);
        assert_eq!(l.config, Config::default());
        assert_eq!(l.warnings.len(), 3, "{:?}", l.warnings);
        assert!(l.warnings.iter().all(|w| w.contains("user config only")));
        let user = "[ledger]\nanchor = \"rekor\"\nanchor_remote = \"up\"\nrekor_url = \"https://u\"\nrekor_key = \"/k.pub\"\n";
        let l = load(user, repo);
        let c = &l.config.ledger;
        assert_eq!(
            (
                c.anchor,
                c.anchor_remote.as_str(),
                c.rekor_url.as_deref(),
                c.rekor_key.as_deref()
            ),
            (Anchor::Rekor, "up", Some("https://u"), Some("/k.pub"))
        );
        let l = load_with(
            "",
            "",
            &[
                ("WITHSAY_LEDGER_ANCHOR_REMOTE", "mirror"),
                ("WITHSAY_LEDGER_REKOR_URL", "http://127.0.0.1:1"),
                ("WITHSAY_LEDGER_REKOR_KEY", "AAAA"),
            ],
        );
        let c = &l.config.ledger;
        assert_eq!(
            (
                c.anchor_remote.as_str(),
                c.rekor_url.as_deref(),
                c.rekor_key.as_deref()
            ),
            ("mirror", Some("http://127.0.0.1:1"), Some("AAAA"))
        );
    }

    #[test]
    fn repo_privacy() {
        let p = |user: &str, repo: &str| load(user, repo).config.privacy;
        assert!(!p("", "privacy.store_excerpts = false").store_excerpts);
        assert!(
            !p(
                "privacy.store_excerpts = false",
                "privacy.store_excerpts = true"
            )
            .store_excerpts
        );
        assert_eq!(p("", "privacy.excerpt_max = 40").excerpt_max, 40);
        assert_eq!(p("", "privacy.excerpt_max = 400").excerpt_max, 160);
        assert_eq!(
            p("privacy.redact = []", "privacy.redact = [\"emails\"]").redact,
            ["emails"]
        );
        assert_eq!(p("", "privacy.redact = []").redact, ["secrets", "emails"]);
    }

    #[test]
    fn env_beats_repo_and_validates() {
        let l = load_with(
            "",
            "privacy.excerpt_max = 40\nprobes.test.network = false",
            &[
                ("WITHSAY_PRIVACY_EXCERPT_MAX", "500"),
                ("WITHSAY_PROBES_TEST_NETWORK", "true"),
                ("WITHSAY_POLICY_BLOCK_STOP_ON", "STALE, CONTRADICTED"),
                ("WITHSAY_LEDGER_ANCHOR", "rekor"),
            ],
        );
        assert_eq!(l.config.privacy.excerpt_max, 500);
        assert!(l.config.probes.test.network);
        assert_eq!(
            l.config.policy.block_stop_on,
            [Verdict::Contradicted, Verdict::Stale]
        );
        assert_eq!(l.config.ledger.anchor, Anchor::Rekor);
        let f = fixture("", "", None);
        for (k, v) in [
            ("WITHSAY_PROBES_TEST_NETWORK", "yes"),
            ("WITHSAY_POLICY_STRIKE", "never"),
            ("WITHSAY_PRIVACY_EXCERPT_MAX", "-1"),
        ] {
            let env = Env([(k.to_string(), v.to_string())].into());
            assert!(matches!(
                Config::load(&f.paths, &env, &Flags::default()),
                Err(ConfigError::Invalid { .. })
            ));
        }
    }

    #[test]
    fn flags_apply_last_and_do_not_change_hash() {
        let f = fixture("", "", None);
        let plain = Config::load(&f.paths, &Env::default(), &Flags::default()).unwrap();
        let flagged = Config::load(
            &f.paths,
            &Env::default(),
            &Flags {
                allow_unsandboxed: Some(true),
            },
        )
        .unwrap();
        assert!(flagged.config.probes.test.allow_unsandboxed);
        assert_eq!(plain.config_sha256, flagged.config_sha256);
        let changed = load("policy.strike = \"off\"", "");
        assert_ne!(plain.config_sha256, changed.config_sha256);
    }

    #[test]
    fn paths_resolution() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let repo = root.join("repo");
        fs::create_dir_all(repo.join(".git")).unwrap();
        fs::create_dir_all(repo.join("a/b")).unwrap();
        let env = |pairs: &[(&str, &Path)]| {
            Env(pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.display().to_string()))
                .collect())
        };
        let home = root.join("home");
        let p = Paths::resolve(&repo.join("a/b"), &env(&[("HOME", &home)])).unwrap();
        assert_eq!(p.user_dir, home.join(".config/withsay"));
        assert_eq!(p.key_dir, p.user_dir);
        assert_eq!(p.claude_dir, home.join(".claude"));
        assert_eq!(p.codex_dir, home.join(".codex"));
        assert_eq!(p.repo_root.as_deref(), Some(repo.as_path()));
        assert_eq!(p.repo_config(), Some(repo.join(".withsay/config.toml")));
        if !cfg!(windows) {
            assert_eq!(p.system_config, Path::new("/etc/withsay/config.toml"));
        }

        let xdg = root.join("xdg");
        let p = Paths::resolve(root, &env(&[("HOME", &home), ("XDG_CONFIG_HOME", &xdg)])).unwrap();
        assert_eq!(p.user_dir, xdg.join("withsay"));
        assert_eq!(p.repo_root, None);

        let w = root.join("w");
        let p = Paths::resolve(
            root,
            &env(&[
                ("HOME", &home),
                ("XDG_CONFIG_HOME", &xdg),
                ("WITHSAY_HOME", &w),
                ("WITHSAY_KEY_DIR", &root.join("k")),
                ("WITHSAY_SYSTEM_CONFIG", &root.join("s.toml")),
                ("CLAUDE_CONFIG_DIR", &root.join("c")),
                ("CODEX_HOME", &root.join("x")),
            ]),
        )
        .unwrap();
        assert_eq!(
            (
                p.user_dir,
                p.key_dir,
                p.system_config,
                p.claude_dir,
                p.codex_dir
            ),
            (
                w,
                root.join("k"),
                root.join("s.toml"),
                root.join("c"),
                root.join("x")
            )
        );
        // A .git file (worktree/submodule) also marks a repo root.
        let wt = root.join("wt");
        fs::create_dir_all(&wt).unwrap();
        fs::write(wt.join(".git"), "gitdir: x").unwrap();
        let p = Paths::resolve(&wt, &env(&[("HOME", &home)])).unwrap();
        assert_eq!(p.repo_root, Some(wt.clone()));

        // WITHSAY_ROOT beats the .git search and needs no repository.
        let p = Paths::resolve(&wt, &env(&[("HOME", &home), ("WITHSAY_ROOT", &xdg)]));
        assert_eq!(p, Err(PathError::NoRoot));
        fs::create_dir_all(&xdg).unwrap();
        let p = Paths::resolve(&wt, &env(&[("HOME", &home), ("WITHSAY_ROOT", &xdg)])).unwrap();
        assert_eq!(p.repo_root, Some(xdg.clone()));
        assert_eq!(p.withsay_dir(), Some(xdg.join(".withsay")));
        // Relative to cwd; a file is not a root.
        let p = Paths::resolve(
            root,
            &env(&[("HOME", &home), ("WITHSAY_ROOT", Path::new("xdg"))]),
        );
        assert_eq!(p.unwrap().repo_root, Some(root.join("xdg")));
        let p = Paths::resolve(
            root,
            &env(&[("HOME", &home), ("WITHSAY_ROOT", &wt.join(".git"))]),
        );
        assert_eq!(p, Err(PathError::NoRoot));
    }

    #[test]
    fn no_home_fails_instead_of_guessing() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            Paths::resolve(dir.path(), &Env::default()),
            Err(PathError::NoHome)
        );
        // WITHSAY_HOME alone is not enough: claude/codex dirs still need a home.
        let env = Env([("WITHSAY_HOME".to_string(), "/w".to_string())].into());
        assert_eq!(Paths::resolve(dir.path(), &env), Err(PathError::NoHome));
        let env = Env([("HOME".to_string(), String::new())].into());
        assert_eq!(Paths::resolve(dir.path(), &env), Err(PathError::NoHome));
    }
}
