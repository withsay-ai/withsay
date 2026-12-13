//! `withsay serve` (frameworks.md §5.1–5.3, §5.6): newline-delimited JSON over a Unix socket or
//! loopback TCP with a token. One std thread per connection; no async runtime (D16).

use crate::cmd::{Ctx, Fail, Out, usage};
use crate::engine::{Engine, OpError, op_err};
use crate::otel;
use crate::pipeline::withsay_dir;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use withsay_core::{ServeCfg, VERSION, exit};
use withsay_ledger::Signer;

const MAX_LINE: usize = 8 << 20;
const MAX_CONNS: usize = 64;
const IDLE: Duration = Duration::from_secs(60);
/// A TCP peer must send its first (token-bearing) line within this, in total, before it counts.
const AUTH: Duration = Duration::from_secs(3);
/// TCP peers not yet authenticated; bounded so they cannot exhaust file descriptors.
const MAX_PENDING: usize = 2 * MAX_CONNS;
/// The `data.retry_after_ms` of a `busy` or `timeout` error (§21.5).
const RETRY_AFTER_MS: u64 = 1000;
/// Connections being served and TCP peers not yet authenticated: the two counts `health.load` reports.
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PENDING: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn connections() -> (usize, usize) {
    (LIVE.load(Ordering::SeqCst), PENDING.load(Ordering::SeqCst))
}
/// sockaddr_un holds ~104 bytes on macOS; leave room for the terminator.
#[cfg(unix)]
const MAX_SOCKET_PATH: usize = 100;

fn fatal(msg: impl Into<String>) -> Fail {
    Fail(exit::INTERNAL, msg.into())
}

pub fn run(ctx: &Ctx, socket: Option<PathBuf>, tcp: Option<String>, otel: &otel::Args) -> Out {
    let mut engine = Engine::new(ctx)?;
    let not_init = || fatal("withsay is not initialised here (run withsay init)");
    let dir = withsay_dir(&engine.paths).ok_or_else(not_init)?;
    Signer::load(&engine.paths.key_dir).map_err(|_| not_init())?;
    engine.otel = otel::Sinks::open(otel)?;
    // The first read of a long ledger happens here, not inside a caller's `health`.
    let _ = engine.handle("health", &json!({}));
    // Read once: a change takes effect at the next start.
    let limit = engine.config().map_or_else(
        |_| ServeCfg::default().request_timeout_ms,
        |c| c.config.serve.request_timeout_ms,
    );
    let tcp_addr = match (&tcp, cfg!(unix)) {
        (Some(a), _) => Some(loopback(a)?),
        (None, false) => Some(loopback("127.0.0.1:0")?),
        (None, true) => None,
    };
    let run = dir.join("run");
    private_dir(&run)?;
    let info = run.join("serve.json");
    let default_sock = run.join("serve.sock");
    if let Ok(text) = std::fs::read_to_string(&info) {
        let old: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        if let Some(pid) = alive(&old) {
            return Err(fatal(format!("already running (pid {pid})")));
        }
        // Never delete the path a stale serve.json names: the file is untrusted (only run/ is ours).
        let _ = std::fs::remove_file(&info);
    }
    // No serve.json: a socket file left here is from a daemon that died before it was ready.
    let _ = std::fs::remove_file(&default_sock);

    let (listener, record) = match tcp_addr {
        Some(addr) => {
            let l =
                TcpListener::bind(addr).map_err(|e| fatal(format!("cannot bind {addr}: {e}")))?;
            let addr = l.local_addr().map_err(|e| fatal(e.to_string()))?;
            let token = token()?;
            let rec = json!({"v": 1, "transport": "tcp", "addr": addr.to_string(), "token": token,
                             "pid": std::process::id(), "version": VERSION});
            (Listener::Tcp(l, Arc::new(token)), rec)
        }
        None => unix_listener(socket, default_sock)?,
    };
    write_private(&info, format!("{record}\n").as_bytes())
        .map_err(|e| fatal(format!("cannot write {}: {e}", info.display())))?;
    let on = record["path"]
        .as_str()
        .or(record["addr"].as_str())
        .unwrap_or("");
    eprintln!("withsay serve {VERSION} on {on}");
    accept(Arc::new(engine), listener, Duration::from_millis(limit));
    Ok(exit::OK)
}

fn loopback(a: &str) -> Result<SocketAddr, Fail> {
    match a.parse::<SocketAddr>() {
        Ok(s) if s.ip().is_loopback() => Ok(s),
        _ => Err(usage(format!("--tcp needs a loopback address, got {a}"))),
    }
}

fn token() -> Result<String, Fail> {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).map_err(|e| fatal(format!("token: {e}")))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

enum Listener {
    #[cfg(unix)]
    Unix(std::os::unix::net::UnixListener),
    Tcp(TcpListener, Arc<String>),
}

#[cfg(unix)]
fn unix_listener(socket: Option<PathBuf>, default: PathBuf) -> Result<(Listener, Value), Fail> {
    use std::os::unix::fs::PermissionsExt;
    let path = match socket {
        Some(p) => {
            let p = std::path::absolute(&p).map_err(|e| fatal(e.to_string()))?;
            let parent = p.parent().unwrap_or(Path::new("/"));
            if !is_private(parent) {
                return Err(fatal(format!(
                    "{} must not be accessible to group or other (--socket)",
                    parent.display()
                )));
            }
            p
        }
        None => default,
    };
    let n = path.as_os_str().len();
    if n > MAX_SOCKET_PATH {
        return Err(fatal(format!(
            "socket path {} is {n} bytes (max {MAX_SOCKET_PATH}); pass a shorter --socket",
            path.display()
        )));
    }
    let l = std::os::unix::net::UnixListener::bind(&path)
        .map_err(|e| fatal(format!("cannot bind {}: {e}", path.display())))?;
    // The run dir is already 0700, so there is no window in which another user can connect.
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
        .map_err(|e| fatal(e.to_string()))?;
    let rec = json!({"v": 1, "transport": "unix", "path": path.display().to_string(),
                     "pid": std::process::id(), "version": VERSION});
    Ok((Listener::Unix(l), rec))
}

#[cfg(not(unix))]
fn unix_listener(_: Option<PathBuf>, _: PathBuf) -> Result<(Listener, Value), Fail> {
    unreachable!("TCP is forced off unix")
}

#[cfg(unix)]
fn is_private(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.permissions().mode() & 0o077 == 0)
}

/// Creates `dir` with mode 0700 before anything is bound in it; an existing one must already be private.
fn private_dir(dir: &Path) -> Result<(), Fail> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        if !dir.exists() {
            std::fs::DirBuilder::new()
                .mode(0o700)
                .create(dir)
                .map_err(|e| fatal(format!("cannot create {}: {e}", dir.display())))?;
        }
        if !is_private(dir) {
            return Err(fatal(format!(
                "{} is accessible to group or other",
                dir.display()
            )));
        }
    }
    #[cfg(not(unix))]
    std::fs::create_dir_all(dir).map_err(|e| fatal(e.to_string()))?;
    Ok(())
}

/// Temp file with mode 0600, then rename: readers never see a partial file.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("json.tmp");
    let _ = std::fs::remove_file(&tmp);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let mut f = o.open(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    std::fs::rename(&tmp, path)
}

/// Pid of the daemon a serve.json describes, if it answers `health`.
fn alive(info: &Value) -> Option<u64> {
    let req = json!({"v": 1, "id": "probe", "op": "health", "params": {}, "token": info["token"]});
    let wait = Duration::from_secs(1);
    let line = match info["transport"].as_str()? {
        #[cfg(unix)]
        "unix" => {
            let s = std::os::unix::net::UnixStream::connect(info["path"].as_str()?).ok()?;
            s.set_read_timeout(Some(wait)).ok()?;
            ask(s, &req)?
        }
        "tcp" => {
            let addr: SocketAddr = info["addr"].as_str()?.parse().ok()?;
            let s = TcpStream::connect_timeout(&addr, wait).ok()?;
            s.set_read_timeout(Some(wait)).ok()?;
            ask(s, &req)?
        }
        _ => return None,
    };
    serde_json::from_str::<Value>(&line).ok()?;
    Some(info["pid"].as_u64().unwrap_or(0))
}

fn ask(mut s: impl Read + Write, req: &Value) -> Option<String> {
    s.write_all(format!("{req}\n").as_bytes()).ok()?;
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line).ok()?;
    (!line.is_empty()).then_some(line)
}

/// Decrements the connection count it was taken from when a connection thread ends, panic or not.
struct Slot(&'static AtomicUsize);
impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// A place in `count`, unless `max` are taken.
fn take(count: &'static AtomicUsize, max: usize) -> Option<Slot> {
    if count.fetch_add(1, Ordering::SeqCst) >= max {
        count.fetch_sub(1, Ordering::SeqCst);
        return None;
    }
    Some(Slot(count))
}

fn busy() -> Result<Value, OpError> {
    Err(op_err("busy", "too many connections"))
}

fn accept(engine: Arc<Engine>, listener: Listener, limit: Duration) {
    macro_rules! serve_one {
        ($stream:expr, $token:expr) => {{
            let mut s = $stream;
            let token: Option<Arc<String>> = $token;
            // Unix peers passed the 0600 socket and count at once; a TCP peer counts once its first
            // line carries the token, so tokenless peers cannot make the daemon busy.
            let slot = match &token {
                None => take(&LIVE, MAX_CONNS),
                Some(_) => take(&PENDING, MAX_PENDING),
            };
            // Accept first, then refuse: a 65th client gets an answer instead of a hang.
            let Some(slot) = slot else {
                let _ = s.set_write_timeout(Some(Duration::from_secs(1)));
                let _ = reply(&mut s, Value::Null, busy());
                continue;
            };
            let engine = engine.clone();
            let _ = s.set_read_timeout(Some(if token.is_some() { AUTH } else { IDLE }));
            match s.try_clone() {
                Ok(r) => {
                    std::thread::spawn(move || {
                        let set = |d| {
                            let _ = s.set_read_timeout(Some(d));
                        };
                        let token = token.as_deref().map(String::as_str);
                        conn(
                            &engine,
                            Deadline::new(r, token.is_some(), set),
                            &s,
                            token,
                            slot,
                            limit,
                        );
                    });
                }
                Err(e) => eprintln!("withsay serve: {e}"),
            }
        }};
    }
    match listener {
        #[cfg(unix)]
        Listener::Unix(l) => {
            for s in l.incoming() {
                match s {
                    Ok(s) => serve_one!(s, None),
                    Err(e) => eprintln!("withsay serve: accept: {e}"),
                }
            }
        }
        Listener::Tcp(l, token) => {
            for s in l.incoming() {
                match s {
                    Ok(s) => serve_one!(s, Some(token.clone())),
                    Err(e) => eprintln!("withsay serve: accept: {e}"),
                }
            }
        }
    }
}

/// Until `until` is cleared, every read gets only the time left before it: a total deadline,
/// so a peer dripping bytes cannot stretch the per-read timeout.
struct Deadline<R, F> {
    inner: R,
    until: Option<Instant>,
    set: F,
}

impl<R, F: Fn(Duration)> Deadline<R, F> {
    fn new(inner: R, auth: bool, set: F) -> Self {
        let until = auth.then(|| Instant::now() + AUTH);
        Deadline { inner, until, set }
    }
}

impl<R: Read, F: Fn(Duration)> Read for Deadline<R, F> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if let Some(until) = self.until {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(std::io::ErrorKind::TimedOut.into());
            }
            (self.set)(left);
        }
        self.inner.read(buf)
    }
}

/// Requests in order until EOF, an idle timeout, or an error that closes the connection.
/// A TCP connection holds `slot` in the pending count until its first line authenticates.
fn conn<R: Read, F: Fn(Duration)>(
    engine: &Engine,
    read: Deadline<R, F>,
    mut out: impl Write,
    token: Option<&str>,
    mut _slot: Slot,
    limit: Duration,
) {
    let mut r = BufReader::new(read);
    let mut line = Vec::new();
    loop {
        line.clear();
        match r
            .by_ref()
            .take(MAX_LINE as u64 + 1)
            .read_until(b'\n', &mut line)
        {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        if line.len() > MAX_LINE && line.last() != Some(&b'\n') {
            let _ = reply(
                &mut out,
                Value::Null,
                Err(op_err("too_large", "request line over 8 MiB")),
            );
            return;
        }
        if let (Some(t), Some(_)) = (token, r.get_ref().until)
            && serde_json::from_slice::<Value>(&line).is_ok_and(|req| authorized(&req, t))
        {
            // Authenticated: leave the pending count for a real slot (the old one drops here).
            let Some(s) = take(&LIVE, MAX_CONNS) else {
                let _ = reply(&mut out, Value::Null, busy());
                return;
            };
            _slot = s;
            let d = r.get_mut();
            d.until = None;
            (d.set)(IDLE);
        }
        let (id, request) = parse(&line, token);
        let (op, params) = match request {
            Ok(r) => r,
            Err(e) => {
                let close = e.code == "unauthorized";
                if reply(&mut out, id, Err(e)).is_err() || close {
                    return;
                }
                continue;
            }
        };
        if !answer(engine, &op, &params, id, limit, &mut out) {
            return;
        }
    }
}

fn authorized(req: &Value, token: &str) -> bool {
    req["token"]
        .as_str()
        .is_some_and(|g| same(g.as_bytes(), token.as_bytes()))
}

/// Runs one request and writes its reply; false when the reply could not be written. A handler cannot be
/// cancelled, so past `limit` the caller is told `timeout` while it runs on (what it writes still lands) and its
/// result is dropped. This connection reads nothing more until it ends, so no more than MAX_CONNS ever run.
fn answer(
    engine: &Engine,
    op: &str,
    params: &Value,
    id: Value,
    limit: Duration,
    out: &mut impl Write,
) -> bool {
    std::thread::scope(|scope| {
        let (tx, rx) = mpsc::channel();
        scope.spawn(move || {
            let run = std::panic::AssertUnwindSafe(|| engine.handle(op, params));
            let res = std::panic::catch_unwind(run)
                .unwrap_or_else(|_| Err(op_err("internal", "handler panicked")));
            let _ = tx.send(res);
        });
        let res = match rx.recv_timeout(limit) {
            Ok(res) => res.map(encode_time),
            Err(_) => Err(op_err("timeout", "the request is still running")),
        };
        reply(out, id, res).is_ok()
    })
}

/// `timing.encode_ms` (§21.5) is only known here, where the reply is encoded.
fn encode_time(mut result: Value) -> Value {
    if result.get("timing").is_some() {
        let from = Instant::now();
        let _ = serde_json::to_vec(&result);
        result["timing"]["encode_ms"] = json!(from.elapsed().as_secs_f64() * 1000.0);
    }
    result
}

/// The id, and the op and params of a request this peer may make.
fn parse(line: &[u8], token: Option<&str>) -> (Value, Result<(String, Value), OpError>) {
    let req: Value = match serde_json::from_slice(line) {
        Ok(v @ Value::Object(_)) => v,
        // On TCP an unparseable line carries no token: an unauthenticated peer gets nothing more.
        _ if token.is_some() => {
            return (
                Value::Null,
                Err(op_err("unauthorized", "missing or wrong token")),
            );
        }
        _ => {
            return (
                Value::Null,
                Err(op_err("bad_request", "not a JSON object on one line")),
            );
        }
    };
    let id = req.get("id").cloned().unwrap_or(Value::Null);
    if let Some(t) = token
        && !authorized(&req, t)
    {
        return (id, Err(op_err("unauthorized", "missing or wrong token")));
    }
    if req.get("v") != Some(&json!(1)) {
        return (
            id,
            Err(op_err("unsupported_version", "protocol version 1 only")),
        );
    }
    let Some(op) = req["op"].as_str() else {
        return (id, Err(op_err("bad_request", "missing op")));
    };
    let params = match req.get("params") {
        None | Some(Value::Null) => json!({}),
        Some(p) => p.clone(),
    };
    let op = op.to_string();
    (id, Ok((op, params)))
}

/// Constant-time for equal lengths; the token length is public.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn reply(out: &mut impl Write, id: Value, res: Result<Value, OpError>) -> std::io::Result<()> {
    let v = match res {
        Ok(result) => json!({"v": 1, "id": id, "ok": true, "result": result}),
        Err(e) => {
            let mut error = json!({"code": e.code, "message": e.message});
            if matches!(e.code, "busy" | "timeout") {
                error["data"] = json!({"retry_after_ms": RETRY_AFTER_MS});
            }
            json!({"v": 1, "id": id, "ok": false, "error": error})
        }
    };
    let mut bytes = serde_json::to_vec(&v).unwrap_or_default();
    bytes.push(b'\n');
    out.write_all(&bytes)?;
    out.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_compare_and_loopback() {
        assert!(same(b"abc", b"abc"));
        assert!(!same(b"abc", b"abd"));
        assert!(!same(b"abc", b"ab"));
        assert!(loopback("127.0.0.1:0").is_ok());
        assert!(loopback("[::1]:9").is_ok());
        assert!(loopback("0.0.0.0:9").is_err());
        assert!(loopback("example.com:9").is_err());
        assert!(token().is_ok_and(|t| t.len() == 64));
    }
}
