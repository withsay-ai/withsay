//! withsay-sandbox: run one shell command in a directory with a timeout, a clean
//! environment and (where the platform has a mechanism) no network and no writes
//! outside that directory. Contract §5.

use std::ffi::OsString;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mechanism {
    SandboxExec,
    Bubblewrap,
    None,
}

impl Mechanism {
    pub fn name(&self) -> &'static str {
        match self {
            Mechanism::SandboxExec => "sandbox-exec",
            Mechanism::Bubblewrap => "bwrap",
            Mechanism::None => "none",
        }
    }
}

const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";

/// macOS: SandboxExec if /usr/bin/sandbox-exec exists. Linux: Bubblewrap if `bwrap` is on PATH. Otherwise None.
pub fn detect() -> Mechanism {
    if cfg!(target_os = "macos") && Path::new(SANDBOX_EXEC).exists() {
        return Mechanism::SandboxExec;
    }
    let on_path = |exe: &str| {
        std::env::var_os("PATH")
            .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(exe).is_file()))
    };
    if cfg!(target_os = "linux") && on_path("bwrap") {
        return Mechanism::Bubblewrap;
    }
    Mechanism::None
}

pub struct Spec<'a> {
    /// Run as `/bin/sh -c <command>`.
    pub command: &'a str,
    /// The only writable directory besides a private temp dir.
    pub cwd: &'a Path,
    pub timeout: Duration,
    /// false = no network.
    pub network: bool,
    pub allow_unsandboxed: bool,
}

pub struct Output {
    pub exit_code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub timed_out: bool,
    pub mechanism: Mechanism,
}

#[derive(Debug, thiserror::Error)]
pub enum SandboxError {
    #[error("no sandbox mechanism on this platform")]
    NoMechanism,
    #[error("{0}")]
    Io(String),
}

impl From<std::io::Error> for SandboxError {
    fn from(e: std::io::Error) -> Self {
        SandboxError::Io(e.to_string())
    }
}

const OUTPUT_CAP: usize = 8 << 20;
const PASS_ENV: [&str; 5] = ["PATH", "HOME", "LANG", "LC_ALL", "TZ"];

pub fn run(spec: &Spec) -> Result<Output, SandboxError> {
    run_with(spec, detect())
}

fn run_with(spec: &Spec, mechanism: Mechanism) -> Result<Output, SandboxError> {
    if mechanism == Mechanism::None && !spec.allow_unsandboxed {
        return Err(SandboxError::NoMechanism);
    }
    let tmp = tempfile::tempdir()?;
    // Canonical paths: sandbox-exec matches real paths (/var -> /private/var on macOS).
    let cwd = spec.cwd.canonicalize()?;
    let tmp_path = tmp.path().canonicalize()?;

    let mut cmd = match mechanism {
        Mechanism::SandboxExec => {
            let mut c = Command::new(SANDBOX_EXEC);
            c.arg("-D").arg(kv("CWD=", &cwd));
            c.arg("-D").arg(kv("TMP=", &tmp_path));
            c.arg("-p").arg(macos_profile(spec.network));
            c
        }
        Mechanism::Bubblewrap => {
            let mut c = Command::new("bwrap");
            c.args(["--ro-bind", "/", "/"]);
            // A work dir under /tmp is bound after --tmpfs so it is not hidden; one at or above /tmp
            // before it, so the host's /tmp stays out of reach.
            let above_tmp = Path::new("/tmp").starts_with(&cwd);
            if above_tmp {
                c.arg("--bind").arg(&cwd).arg(&cwd);
            }
            c.args(["--tmpfs", "/tmp"]);
            if !above_tmp {
                c.arg("--bind").arg(&cwd).arg(&cwd);
            }
            c.arg("--bind").arg(&tmp_path).arg(&tmp_path);
            c.args(["--dev", "/dev", "--proc", "/proc", "--die-with-parent"]);
            if !spec.network {
                c.arg("--unshare-net");
            }
            c.arg("--chdir").arg(&cwd);
            c
        }
        Mechanism::None => Command::new("/bin/sh"),
    };
    if mechanism != Mechanism::None {
        cmd.arg("/bin/sh");
    }
    cmd.arg("-c").arg(spec.command);
    cmd.current_dir(&cwd).env_clear();
    for key in PASS_ENV {
        if let Some(v) = std::env::var_os(key) {
            cmd.env(key, v);
        }
    }
    cmd.env("TMPDIR", &tmp_path);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);

    let mut child = cmd.spawn()?;
    let out = child
        .stdout
        .take()
        .map(|r| std::thread::spawn(|| capture(r)));
    let err = child
        .stderr
        .take()
        .map(|r| std::thread::spawn(|| capture(r)));

    let deadline = Instant::now() + spec.timeout;
    let mut timed_out = false;
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        }
        if Instant::now() >= deadline {
            timed_out = true;
            kill_tree(&mut child);
            break child.wait()?;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    // Reap background children the command left behind; they would otherwise hold the pipes open.
    kill_tree(&mut child);
    let join = |h: Option<std::thread::JoinHandle<Vec<u8>>>| {
        h.map(|h| h.join().unwrap_or_default()).unwrap_or_default()
    };
    Ok(Output {
        exit_code: if timed_out { None } else { status.code() },
        stdout: join(out),
        stderr: join(err),
        timed_out,
        mechanism,
    })
}

fn kv(prefix: &str, path: &Path) -> OsString {
    let mut s = OsString::from(prefix);
    s.push(path);
    s
}

fn macos_profile(network: bool) -> String {
    let net = if network { "" } else { "(deny network*)\n" };
    format!(
        "(version 1)\n(allow default)\n{net}(deny file-write* (require-not (require-any \
         (subpath (param \"CWD\")) (subpath (param \"TMP\")) (literal \"/dev/null\"))))\n"
    )
}

/// Keep the first OUTPUT_CAP bytes, drain the rest so the child never blocks on a full pipe.
fn capture(mut r: impl Read) -> Vec<u8> {
    let mut kept = Vec::new();
    let mut buf = [0u8; 64 * 1024];
    while let Ok(n) = r.read(&mut buf) {
        if n == 0 {
            break;
        }
        let room = OUTPUT_CAP - kept.len();
        kept.extend_from_slice(&buf[..n.min(room)]);
    }
    kept
}

#[cfg(unix)]
fn kill_tree(child: &mut std::process::Child) {
    // The child leads its own process group (process_group(0)), so -pid names the whole tree.
    // shortcut: a grandchild that calls setsid escapes the group, upgrade to cgroups/job objects if that matters.
    let _ = Command::new("/bin/kill")
        .args(kill_group_args(child.id()))
        .stderr(Stdio::null())
        .status();
}

#[cfg(unix)]
fn kill_group_args(pid: u32) -> Vec<String> {
    // `--` ends the options: without it procps-ng reads `-12345` as the pid -1 and kills all the user's processes.
    vec!["-KILL".into(), "--".into(), format!("-{pid}")]
}

#[cfg(not(unix))]
fn kill_tree(child: &mut std::process::Child) {
    let _ = child.kill();
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn spec<'a>(command: &'a str, cwd: &'a Path) -> Spec<'a> {
        Spec {
            command,
            cwd,
            timeout: Duration::from_secs(10),
            network: false,
            allow_unsandboxed: true,
        }
    }

    #[test]
    fn refuses_without_mechanism_unless_allowed() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = spec("true", dir.path());
        s.allow_unsandboxed = false;
        assert!(matches!(
            run_with(&s, Mechanism::None),
            Err(SandboxError::NoMechanism)
        ));
        s.allow_unsandboxed = true;
        let out = run_with(&s, Mechanism::None).unwrap();
        assert_eq!(out.exit_code, Some(0));
        assert_eq!(out.mechanism, Mechanism::None);
    }

    /// The work dir is writable even when it lives under /tmp (Linux temp dirs do): bwrap's /tmp tmpfs
    /// must not hide it.
    #[test]
    fn work_dir_under_tmp_is_writable() {
        let dir = tempfile::Builder::new().tempdir_in("/tmp").unwrap();
        let out = run(&spec("echo hi > r.xml", dir.path())).unwrap();
        assert_eq!(
            out.exit_code,
            Some(0),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(std::fs::read(dir.path().join("r.xml")).unwrap(), b"hi\n");
    }

    /// A work dir of /tmp itself must not expose the host's /tmp (bwrap only).
    #[cfg(target_os = "linux")]
    #[test]
    fn work_dir_of_tmp_keeps_host_tmp_private() {
        if detect() != Mechanism::Bubblewrap {
            return;
        }
        let name = format!("withsay-sandbox-{}", std::process::id());
        let out = run(&spec(&format!("echo x > {name}"), Path::new("/tmp"))).unwrap();
        assert_eq!(
            out.exit_code,
            Some(0),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(!Path::new("/tmp").join(&name).exists());
    }

    /// Without `--`, procps-ng before 4.0.5 reads `-12345` as the pid -1: every process of the user.
    #[cfg(unix)]
    #[test]
    fn group_kill_ends_options_before_the_negative_pid() {
        assert_eq!(kill_group_args(12345), ["-KILL", "--", "-12345"]);
    }

    #[test]
    fn timeout_kills_process_tree() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = spec("sleep 30 & sleep 30; wait", dir.path());
        s.timeout = Duration::from_millis(300);
        let start = Instant::now();
        let out = run(&s).unwrap();
        assert!(out.timed_out);
        assert_eq!(out.exit_code, None);
        // Readers only finish once every holder of the pipes (including the background sleep) is dead.
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn clean_env_and_capture() {
        // SAFETY: unique variable name, no other test reads or writes it.
        unsafe { std::env::set_var("WITHSAY_SANDBOX_SENTINEL", "leak") };
        let dir = tempfile::tempdir().unwrap();
        let s = spec(
            "echo \"[$WITHSAY_SANDBOX_SENTINEL]\"; echo \"$TMPDIR\"; touch \"$TMPDIR/x\" && echo err >&2; exit 3",
            dir.path(),
        );
        let out = run(&s).unwrap();
        let stdout = String::from_utf8(out.stdout).unwrap();
        let mut lines = stdout.lines();
        assert_eq!(lines.next(), Some("[]"));
        let tmpdir = lines.next().unwrap();
        assert!(!tmpdir.is_empty());
        assert!(!Path::new(tmpdir).exists(), "private temp dir is removed");
        assert_eq!(out.stderr, b"err\n");
        assert_eq!(out.exit_code, Some(3));
        assert!(!out.timed_out);
        assert_eq!(out.mechanism, detect());
    }

    #[test]
    fn output_is_capped() {
        let dir = tempfile::tempdir().unwrap();
        let s = spec("head -c 9000000 /dev/zero", dir.path());
        let out = run_with(&s, Mechanism::None).unwrap();
        assert_eq!(out.stdout.len(), OUTPUT_CAP);
        assert_eq!(out.exit_code, Some(0));
    }

    #[test]
    fn write_outside_cwd_fails() {
        if detect() == Mechanism::None {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let cmd = format!(
            "echo ok > inside.txt && echo bad > '{}/escaped'",
            outside.path().display()
        );
        let mut s = spec(&cmd, dir.path());
        s.allow_unsandboxed = false;
        let out = run(&s).unwrap();
        assert!(dir.path().join("inside.txt").exists(), "cwd stays writable");
        assert!(!outside.path().join("escaped").exists());
        assert_ne!(out.exit_code, Some(0));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn network_denied_unless_enabled() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let dir = tempfile::tempdir().unwrap();
        let cmd = format!("/usr/bin/nc -z -w 2 127.0.0.1 {port}");
        let mut s = spec(&cmd, dir.path());
        s.allow_unsandboxed = false;
        let denied = run(&s).unwrap();
        assert_ne!(denied.exit_code, Some(0));
        // Positive control: the same connect succeeds when network is allowed.
        s.network = true;
        let allowed = run(&s).unwrap();
        assert_eq!(allowed.exit_code, Some(0));
    }
}
