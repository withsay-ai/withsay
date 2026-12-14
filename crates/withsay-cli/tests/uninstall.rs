//! Scoped uninstall and a previewed setup (WP13). Every path is inside the tempdir environment.
mod common;
use common::{Env, stdout};
use std::path::Path;

const THIRD: &str = r#"{
  "hooks": {
    "Stop": [
      {
        "hooks": [
          {
            "command": "other",
            "type": "command"
          }
        ]
      }
    ]
  },
  "model": "x"
}
"#;

fn settings(repo: &Path) -> std::path::PathBuf {
    repo.join(".claude/settings.json")
}

#[test]
fn round_trip_restores_the_file_and_keeps_third_party_hooks() {
    let e = Env::new();
    let repo = e.fixture();
    std::fs::create_dir_all(repo.join(".claude")).unwrap();
    std::fs::write(settings(&repo), THIRD).unwrap();
    e.init(&repo);
    e.init(&repo);
    assert_ne!(std::fs::read_to_string(settings(&repo)).unwrap(), THIRD);
    for _ in 0..2 {
        let out = e.run(&repo, &["uninstall"], None);
        assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    }
    assert_eq!(std::fs::read_to_string(settings(&repo)).unwrap(), THIRD);
}

#[test]
fn file_init_created_is_taken_out_and_ledger_key_stay() {
    let e = Env::new();
    let repo = e.fixture();
    e.init(&repo);
    assert!(settings(&repo).exists());
    let out = e.run(&repo, &["uninstall"], None);
    assert_eq!(out.status.code(), Some(0));
    assert!(!settings(&repo).exists());
    assert!(repo.join(".withsay").is_dir());
    assert!(e.home().join("keys").is_dir());
    let s = stdout(&out);
    assert!(
        s.contains(".withsay") && s.contains("keys") && s.contains("vault"),
        "{s}"
    );
    assert!(s.contains("withsay export"), "{s}");
}

#[test]
fn dry_run_writes_nothing() {
    let e = Env::new();
    let repo = e.fixture();
    e.init(&repo);
    let before = std::fs::read(settings(&repo)).unwrap();
    let out = e.run(&repo, &["uninstall", "--dry-run"], None);
    assert_eq!(out.status.code(), Some(0));
    assert!(stdout(&out).contains("would take out"), "{}", stdout(&out));
    assert_eq!(std::fs::read(settings(&repo)).unwrap(), before);

    // init --dry-run in a fresh repository creates nothing at all.
    let fresh = e.fixture_named("fresh");
    let keys = e.home().join("keys");
    let _ = std::fs::remove_dir_all(&keys);
    let out = e.run(&fresh, &["init", "--dry-run", "--no-banner"], None);
    assert_eq!(out.status.code(), Some(0));
    let s = stdout(&out);
    assert!(s.contains("settings.json") && s.contains("\"hook\""), "{s}");
    assert!(!fresh.join(".withsay").exists());
    assert!(!fresh.join(".claude").exists());
    assert!(!keys.exists());
}

#[test]
fn uninstall_without_hooks_exits_zero_and_says_so() {
    let e = Env::new();
    let repo = e.fixture();
    std::fs::create_dir_all(repo.join(".claude")).unwrap();
    std::fs::write(settings(&repo), THIRD).unwrap();
    let out = e.run(&repo, &["uninstall"], None);
    assert_eq!(out.status.code(), Some(0));
    assert!(
        stdout(&out).contains("no withsay hooks"),
        "{}",
        stdout(&out)
    );
    assert_eq!(std::fs::read_to_string(settings(&repo)).unwrap(), THIRD);
}

#[test]
fn user_scope_touches_only_the_user_file() {
    let e = Env::new();
    let repo = e.fixture();
    e.init(&repo);
    let out = e.run(&repo, &["init", "--scope", "user", "--no-banner"], None);
    assert_eq!(out.status.code(), Some(0));
    let user = e.home().join(".claude/settings.json");
    assert!(user.exists());
    let out = e.run(&repo, &["uninstall", "--scope", "user"], None);
    assert_eq!(out.status.code(), Some(0));
    assert!(!user.exists());
    assert!(settings(&repo).exists());
}

#[test]
fn unparseable_settings_are_left_untouched() {
    let e = Env::new();
    let repo = e.fixture();
    std::fs::create_dir_all(repo.join(".claude")).unwrap();
    std::fs::write(settings(&repo), "{oops").unwrap();
    let out = e.run(&repo, &["uninstall"], None);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(std::fs::read_to_string(settings(&repo)).unwrap(), "{oops");
}

const PLUGIN: &str = include_str!("../../../plugins/opencode/withsay.ts");
const OPENCODE: &[&str] = &["init", "--no-banner", "--harness", "opencode"];

#[test]
fn opencode_init_writes_the_plugin_and_uninstall_takes_it_out() {
    let e = Env::new();
    let repo = e.fixture();
    let file = repo.join(".opencode/plugins/withsay.ts");

    let out = e.run(&repo, &[OPENCODE, &["--dry-run"]].concat(), None);
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    assert!(stdout(&out).contains("would write"), "{}", stdout(&out));
    assert!(!file.exists());

    for _ in 0..2 {
        let out = e.run(&repo, OPENCODE, None);
        assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    }
    assert_eq!(std::fs::read_to_string(&file).unwrap(), PLUGIN);

    let out = e.run(&repo, &["uninstall", "--dry-run"], None);
    assert!(stdout(&out).contains("would take out"), "{}", stdout(&out));
    assert!(file.exists());
    let out = e.run(&repo, &["uninstall"], None);
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    assert!(!file.exists());
}

#[test]
fn opencode_user_scope_writes_under_the_config_home() {
    let e = Env::new();
    let repo = e.fixture();
    let file = e.home().join(".config/opencode/plugins/withsay.ts");
    let out = e.run(&repo, &[OPENCODE, &["--scope", "user"]].concat(), None);
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), PLUGIN);
    let out = e.run(&repo, &["uninstall", "--scope", "user"], None);
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    assert!(!file.exists());
}

#[test]
fn opencode_never_overwrites_or_removes_a_changed_plugin() {
    let e = Env::new();
    let repo = e.fixture();
    let file = repo.join(".opencode/plugins/withsay.ts");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "// mine\n").unwrap();
    for args in [OPENCODE, &["uninstall"][..]] {
        let out = e.run(&repo, args, None);
        assert_ne!(out.status.code(), Some(0), "{}", stdout(&out));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "// mine\n");
    }
}

#[test]
fn opencode_hand_copy_in_the_old_directory_is_not_doubled() {
    let e = Env::new();
    let repo = e.fixture();
    let old = repo.join(".opencode/plugin/withsay.ts");
    std::fs::create_dir_all(old.parent().unwrap()).unwrap();
    std::fs::write(&old, PLUGIN).unwrap();
    let out = e.run(&repo, OPENCODE, None);
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    assert!(!repo.join(".opencode/plugins/withsay.ts").exists());
    let out = e.run(&repo, &["uninstall"], None);
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    assert!(!old.exists());
}

#[test]
fn opencode_dry_run_refuses_a_changed_plugin_and_names_the_same_file_as_init() {
    for dir in ["plugins", "plugin"] {
        let e = Env::new();
        let repo = e.fixture();
        let file = repo.join(format!(".opencode/{dir}/withsay.ts"));
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "// mine\n").unwrap();
        let out = e.run(&repo, &[OPENCODE, &["--dry-run"]].concat(), None);
        let err = String::from_utf8_lossy(&out.stderr);
        assert_ne!(out.status.code(), Some(0), "{}", stdout(&out));
        assert!(!stdout(&out).contains("would write"), "{}", stdout(&out));
        assert!(
            err.contains(&format!(
                "{dir}{}withsay.ts differs",
                std::path::MAIN_SEPARATOR
            )),
            "{err}"
        );
    }
}

#[test]
fn opencode_dry_run_does_not_offer_to_write_an_identical_plugin() {
    for dir in ["plugins", "plugin"] {
        let e = Env::new();
        let repo = e.fixture();
        let file = repo.join(format!(".opencode/{dir}/withsay.ts"));
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, PLUGIN).unwrap();
        let out = e.run(&repo, &[OPENCODE, &["--dry-run"]].concat(), None);
        assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
        assert!(!stdout(&out).contains("would write"), "{}", stdout(&out));
        assert!(
            stdout(&out).contains("would not change it"),
            "{}",
            stdout(&out)
        );
    }
}
