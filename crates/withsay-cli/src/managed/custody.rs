//! Key custody for a scope: a signer interface with two implementations.
//!
//! `KeyFile` is the key file `withsay init` writes. `External` runs a command, gives it the bytes to sign on its
//! standard input, and reads a hex signature from its standard output, so the private key can live in a device or a
//! service the command talks to. withsay checks every signature it gets back against the public key pinned in the
//! scope. An external signer is only as strong as what the owner puts behind the command: withsay cannot see it.

use super::scope::Scope;
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use withsay_ledger::{KeyError, PublicKey, Signer};

pub trait Custody {
    fn public(&self) -> PublicKey;
    fn sign(&self, msg: &[u8]) -> Result<[u8; 64], String>;
    fn kind(&self) -> &'static str;
}

pub struct KeyFile(pub Signer);

impl Custody for KeyFile {
    fn public(&self) -> PublicKey {
        self.0.public()
    }
    fn sign(&self, msg: &[u8]) -> Result<[u8; 64], String> {
        Ok(self.0.sign(msg))
    }
    fn kind(&self) -> &'static str {
        "key-file"
    }
}

pub struct External {
    pub command: Vec<String>,
    pub public: PublicKey,
    pub timeout: Duration,
}

impl Custody for External {
    fn public(&self) -> PublicKey {
        self.public
    }
    fn kind(&self) -> &'static str {
        "external-command"
    }
    fn sign(&self, msg: &[u8]) -> Result<[u8; 64], String> {
        let (prog, args) = self.command.split_first().ok_or("empty signer command")?;
        // The command gets no environment: it is an absolute path and carries its own configuration.
        let mut child = Command::new(prog)
            .args(args)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("signer command {prog}: {e}"))?;
        let mut stdin = child.stdin.take().ok_or("no stdin")?;
        let body = msg.to_vec();
        // A thread, so a large message cannot block against a signer that answers before it has read it all.
        let writer = std::thread::spawn(move || {
            let _ = stdin.write_all(&body);
        });
        let mut stdout = child.stdout.take().ok_or("no stdout")?;
        let reader = std::thread::spawn(move || {
            let mut out = Vec::new();
            let _ = (&mut stdout).take(4096).read_to_end(&mut out);
            out
        });
        let deadline = Instant::now() + self.timeout;
        let status = loop {
            match child.try_wait().map_err(|e| e.to_string())? {
                Some(s) => break s,
                None if Instant::now() >= deadline => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!(
                        "signer command did not answer within {} s",
                        self.timeout.as_secs()
                    ));
                }
                None => std::thread::sleep(Duration::from_millis(5)),
            }
        };
        let _ = writer.join();
        let out = reader.join().map_err(|_| "reader thread failed")?;
        if !status.success() {
            return Err(format!("signer command exited with {status}"));
        }
        let sig = parse_hex_sig(String::from_utf8_lossy(&out).trim())?;
        if !self.public.verify(msg, &sig) {
            return Err("signer output does not verify under the scope's pinned public key".into());
        }
        Ok(sig)
    }
}

fn parse_hex_sig(s: &str) -> Result<[u8; 64], String> {
    if s.len() != 128 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("signer output is not 128 hex characters".into());
    }
    let mut out = [0u8; 64];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// `custody.json` of a scope.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Config {
    KeyFile,
    ExternalCommand {
        command: Vec<String>,
        public_key: String,
    },
}

impl Config {
    pub fn read(scope: &Scope) -> Result<Config, String> {
        serde_json::from_slice(&scope.read("custody.json")?)
            .map_err(|e| format!("custody.json: {e}"))
    }
}

/// The custody of a scope. A key file must be owner-only, and must be the key pinned in `keys/key.pub`: a key file
/// that was replaced is refused before anything is signed with it.
pub fn load(scope: &Scope) -> Result<Box<dyn Custody>, String> {
    let keys = scope.keys()?;
    let pinned =
        PublicKey::load(&keys.join("key.pub")).map_err(|e| format!("keys/key.pub: {e}"))?;
    match Config::read(scope)? {
        Config::KeyFile => {
            let s = Signer::load(&keys).map_err(|e| match e {
                KeyError::Missing => "the scope's signing key is missing (keys/key)".to_string(),
                e => format!("signing key: {e}"),
            })?;
            if s.public() != pinned {
                return Err(
                    "the signing key file is not the key pinned in keys/key.pub: refused".into(),
                );
            }
            Ok(Box::new(KeyFile(s)))
        }
        Config::ExternalCommand {
            command,
            public_key,
        } => {
            let public =
                PublicKey::parse_line(&public_key).map_err(|e| format!("custody.json: {e}"))?;
            if public != pinned {
                return Err("custody.json names a different key than keys/key.pub".into());
            }
            Ok(Box::new(External {
                command,
                public,
                timeout: Duration::from_secs(10),
            }))
        }
    }
}

/// Lays out a new scope: ledger, keys, home, pinned public key, `custody.json`. A key file is generated unless an
/// external command and its public key are given. Returns the scope's public key.
pub fn init(
    scope: &Scope,
    external: Option<(Vec<String>, PublicKey)>,
) -> Result<PublicKey, String> {
    use super::scope::private_dir;
    let ledger = scope.file(".withsay")?;
    private_dir(&ledger)?;
    withsay_ledger::Ledger::init(&ledger).map_err(|e| e.to_string())?;
    private_dir(&scope.file("home")?)?;
    let keys = scope.file("keys")?;
    private_dir(&keys)?;
    let (cfg, public) = match external {
        None => {
            let s = Signer::generate();
            s.save(&keys).map_err(|e| format!("keys: {e}"))?;
            (Config::KeyFile, s.public())
        }
        Some((command, public)) => {
            scope.write("keys/key.pub", format!("{}\n", public.to_line()).as_bytes())?;
            let public_key = public.to_line();
            (
                Config::ExternalCommand {
                    command,
                    public_key,
                },
                public,
            )
        }
    };
    scope.write(
        "keys/origin.pub",
        format!("{}\n", public.to_line()).as_bytes(),
    )?;
    let text = serde_json::to_string_pretty(&cfg).map_err(|e| e.to_string())?;
    scope.write("custody.json", text.as_bytes())?;
    Ok(public)
}

/// What a custody has to do for a scope to use it. Each row is a name and whether it held.
pub fn conformance(c: &dyn Custody) -> Vec<(&'static str, Result<(), String>)> {
    let check = |msg: &[u8]| -> Result<(), String> {
        let sig = c.sign(msg)?;
        if !c.public().verify(msg, &sig) {
            return Err("signature does not verify under the public key".into());
        }
        let mut other = msg.to_vec();
        other.push(0);
        if c.public().verify(&other, &sig) {
            return Err("signature also verifies a different message".into());
        }
        Ok(())
    };
    let big = vec![0x5au8; 1 << 20];
    vec![
        (
            "signs a short message",
            check(b"withsay managed conformance"),
        ),
        ("signs an empty message", check(b"")),
        ("signs a 1 MiB message", check(&big)),
        (
            "signs the same message twice",
            check(b"again").and_then(|_| check(b"again")),
        ),
    ]
}

/// The reference signer behind `withsay managed stand-in-signer`: reads the message on stdin, signs it with the
/// key file in `key_dir`, prints 128 hex characters. A stand-in that shows the protocol; it is not a custody product.
pub fn stand_in(key_dir: &Path) -> Result<String, String> {
    let mut msg = Vec::new();
    std::io::stdin()
        .read_to_end(&mut msg)
        .map_err(|e| e.to_string())?;
    let s = Signer::load(key_dir).map_err(|e| e.to_string())?;
    Ok(hex(&s.sign(&msg)))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn ext(script: &str, signer: &Signer) -> External {
        External {
            command: vec!["/bin/sh".into(), "-c".into(), script.into()],
            public: signer.public(),
            timeout: Duration::from_millis(400),
        }
    }

    #[test]
    fn key_file_conforms() {
        let k = KeyFile(Signer::from_seed([9; 32]));
        for (name, r) in conformance(&k) {
            assert!(r.is_ok(), "{name}: {r:?}");
        }
    }

    #[test]
    fn external_failure_modes_are_refused() {
        let s = Signer::from_seed([4; 32]);
        for (script, want) in [
            ("exit 3", "exited"),
            ("cat >/dev/null; echo nothex", "128 hex"),
            ("cat >/dev/null; sleep 5", "did not answer"),
        ] {
            let e = ext(script, &s).sign(b"m").unwrap_err();
            assert!(e.contains(want), "{script}: {e}");
        }
        // A well-formed answer made with another key is refused.
        let other = Signer::from_seed([5; 32]);
        let sig = hex(&other.sign(b"m"));
        let e = ext(&format!("cat >/dev/null; echo {sig}"), &s)
            .sign(b"m")
            .unwrap_err();
        assert!(e.contains("does not verify"), "{e}");
        // And the right key's answer is taken.
        let sig = hex(&s.sign(b"m"));
        assert!(
            ext(&format!("cat >/dev/null; echo {sig}"), &s)
                .sign(b"m")
                .is_ok()
        );
    }
}
