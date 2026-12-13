//! `cargo xtask golden | load | release` (contract §10.5).

mod load;

use std::process::{Command, exit};

fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("golden") => {
            let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
            let status = Command::new(cargo)
                .args(["test", "--workspace"])
                .env("INSTA_UPDATE", "always")
                .status();
            exit(status.map_or(1, |s| s.code().unwrap_or(1)));
        }
        Some("load") => {
            let args: Vec<String> = std::env::args().skip(2).collect();
            if let Err(e) = load::run(&args) {
                eprintln!("xtask load: {e}");
                exit(1);
            }
        }
        Some("release") => {
            println!("not implemented");
        }
        _ => {
            eprintln!("usage: cargo xtask golden | load | release");
            exit(64);
        }
    }
}
