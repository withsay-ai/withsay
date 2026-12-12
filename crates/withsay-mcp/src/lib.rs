//! withsay-mcp: a transparent stdio MCP proxy (docs/design/frameworks.md §9).
//!
//! `withsay mcp -- <CMD>` spawns the upstream server and pumps newline-delimited JSON-RPC both
//! ways, forwarding the original bytes of every line. It records each `tools/call` outcome into a
//! tier-0 trace (§4.1, coverage `path`) and answers one injected tool, `report_completion`, by
//! calling the caller's [`Witness`]. Spec 2026-07-28 and the legacy `initialize` era are both passed
//! through; nothing is originated except the `report_completion` replies.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, MutexGuard, mpsc};
use std::time::{Duration, Instant};

mod state;

use state::{FromClient, State};

#[derive(Debug, Clone, Default)]
pub struct Options {
    /// argv; spawned directly, no shell; stderr inherited.
    pub upstream: Vec<String>,
    /// `--session`, else `"mcp-"` + first 16 hex of sha256(upstream argv joined by NUL) (the caller computes it).
    pub session: String,
    /// `<root>/.withsay/mcp/<session>.jsonl`, an append-only record (dir 0700, file 0600) that is
    /// never reloaded: each proxy process witnesses only its own calls. None = no record.
    pub history: Option<PathBuf>,
    /// Per-tool effect overrides; `write` wins over `read`.
    pub read: Vec<String>,
    pub write: Vec<String>,
    /// `--source NAME=PATH` documents, read by the operator before start (§17 G13): `(name, text)`, attached to
    /// every witness. Never taken from the agent.
    pub sources: Vec<(String, String)>,
    /// `--withhold`: the text blocks of every `tools/call` result go through the caller's [`Scan`] and each
    /// matched span is replaced by `[withheld W-id]` before the client reads it. Off by default (unlearn.md U17).
    pub withhold: bool,
}

/// Witness params (§5.4) in, witness result out. Err = message for the tool result text.
pub type Witness<'a> =
    dyn FnMut(serde_json::Value) -> Result<serde_json::Value, String> + Send + 'a;

/// One matched span of a text, in bytes of the text as sent, and the withholding that matched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub text: usize,
    pub range: (usize, usize),
    pub id: String,
}

/// The texts of one tool result in, the spans to replace out. Err = the scan could not run: the result is
/// forwarded as it came (the guard's fail mode is open) and one line goes to stderr.
pub type Scan<'a> = dyn FnMut(&[String]) -> Result<Vec<Span>, String> + Send + 'a;

enum Event {
    Client(Vec<u8>),
    ClientEof,
    UpstreamEof,
}

/// Runs until the client closes its side or the upstream exits. Returns the upstream's exit code (1 if it was killed).
///
/// `client_in` is read on a detached thread (`'static`): a blocking read cannot be cancelled, and the
/// proxy must still return when the upstream exits while the client stays silent.
pub fn run<R: Read + Send + 'static, W: Write + Send>(
    opts: &Options,
    client_in: R,
    client_out: W,
    witness: &mut Witness,
) -> io::Result<i32> {
    run_with_scan(opts, client_in, client_out, witness, None)
}

/// [`run`] with a [`Scan`] for `Options::withhold`. Without a scan, `withhold` does nothing.
pub fn run_with_scan<R: Read + Send + 'static, W: Write + Send>(
    opts: &Options,
    client_in: R,
    client_out: W,
    witness: &mut Witness,
    scan: Option<&mut Scan>,
) -> io::Result<i32> {
    let scan = scan.filter(|_| opts.withhold).map(Mutex::new);
    let (prog, args) = opts
        .upstream
        .split_first()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no upstream command"))?;
    let mut child = Command::new(prog)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()?;
    let mut up_in = child.stdin.take();
    let up_out = child.stdout.take().expect("piped stdout");
    let state = Mutex::new(State::new(opts));
    let out = Mutex::new(client_out);
    let (tx, rx) = mpsc::channel();

    let client_tx = tx.clone();
    std::thread::spawn(move || {
        lines(client_in, |l| client_tx.send(Event::Client(l)).is_ok());
        let _ = client_tx.send(Event::ClientEof);
    });

    let code = std::thread::scope(|s| {
        s.spawn(|| {
            lines(up_out, |line| {
                let mut st = lock(&state);
                // The spans are replaced first, so the trace and the history hold what the client got.
                let masked = scan
                    .as_ref()
                    .and_then(|s| st.withhold_result(&line, &mut **lock(s)));
                let current: &[u8] = masked.as_deref().unwrap_or(&line);
                let replaced = st.upstream_line(current);
                drop(st);
                send(&out, replaced.as_deref().unwrap_or(current));
                true
            });
            let _ = tx.send(Event::UpstreamEof);
        });
        while let Ok(Event::Client(line)) = rx.recv() {
            let action = lock(&state).client_line(&line);
            match action {
                FromClient::Forward => {
                    if let Some(w) = up_in.as_mut() {
                        // A failed write means the upstream is gone; its stdout EOF ends the loop.
                        let _ = w.write_all(&line).and_then(|()| w.flush());
                    }
                }
                FromClient::Report { id, modern, params } => {
                    send(&out, &state::answer(&id, modern, witness(params)))
                }
            }
        }
        drop(up_in.take());
        stop(&mut child)
    });
    lock(&state).finish();
    code
}

/// Calls `f` with every `\n`-terminated line (terminator included; a final unterminated fragment as is)
/// until EOF, a read error, or `f` returns false.
fn lines(r: impl Read, mut f: impl FnMut(Vec<u8>) -> bool) {
    let mut r = BufReader::new(r);
    loop {
        let mut buf = Vec::new();
        match r.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => return,
            Ok(_) if !f(buf) => return,
            Ok(_) => {}
        }
    }
}

fn send<W: Write>(out: &Mutex<W>, line: &[u8]) {
    let mut w = lock(out);
    // The client going away surfaces as EOF on its side; nothing to do here.
    let _ = w.write_all(line).and_then(|()| w.flush());
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Stdin is already closed: give the upstream 2 s to exit, then kill it.
fn stop(child: &mut Child) -> io::Result<i32> {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        if let Some(st) = child.try_wait()? {
            return Ok(st.code().unwrap_or(1));
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            return Ok(child.wait()?.code().unwrap_or(1));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}
