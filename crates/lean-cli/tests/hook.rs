//! Hook output and instruction-file checks in isolated temporary directories.

use std::fs;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_alean");
static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Fixture {
    root: PathBuf,
    cwd: PathBuf,
    home: PathBuf,
    config: PathBuf,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "alean-hook-{}-{name}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let cwd = root.join("repo").join("nested");
        let home = root.join("home");
        let config = root.join("claude-config");
        fs::create_dir_all(&cwd).unwrap();
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&config).unwrap();
        fs::create_dir_all(root.join("repo/.git")).unwrap();
        Self {
            root,
            cwd,
            home,
            config,
        }
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(BIN)
            .args(args)
            .current_dir(&self.cwd)
            .env_clear()
            .env("HOME", &self.home)
            .env("CLAUDE_CONFIG_DIR", &self.config)
            .output()
            .unwrap()
    }

    fn run_timeout(&self, args: &[&str], timeout: Duration) -> Output {
        let mut child = Command::new(BIN)
            .args(args)
            .current_dir(&self.cwd)
            .env_clear()
            .env("HOME", &self.home)
            .env("CLAUDE_CONFIG_DIR", &self.config)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let started = Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if started.elapsed() >= timeout {
                let _ = child.kill();
                let _ = child.wait();
                panic!("hook did not exit within {timeout:?}");
            }
            thread::sleep(Duration::from_millis(10));
        };
        let mut stdout = Vec::new();
        child
            .stdout
            .take()
            .unwrap()
            .read_to_end(&mut stdout)
            .unwrap();
        let mut stderr = Vec::new();
        child
            .stderr
            .take()
            .unwrap()
            .read_to_end(&mut stderr)
            .unwrap();
        Output {
            status,
            stdout,
            stderr,
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn assert_rules_json(out: &Output, event: &str) {
    assert_eq!(out.status.code(), Some(0));
    let value: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        value["hookSpecificOutput"]["hookEventName"],
        event,
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert_eq!(
        value["hookSpecificOutput"]["additionalContext"],
        lean_core::rules::rules_text()
    );
}

fn marker(path: &Path) {
    fs::write(path, b"before\n## agent-lean rules\nafter\n").unwrap();
}

#[test]
fn block_prints_the_shared_rules_text_exactly() {
    let f = Fixture::new("block");
    let out = f.run(&["block"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(out.stdout, lean_core::rules::rules_text().as_bytes());
}

#[test]
fn both_hook_events_print_the_exact_block_as_json() {
    let f = Fixture::new("events");
    assert_rules_json(&f.run(&["hook", "session-start"]), "SessionStart");
    assert_rules_json(&f.run(&["hook", "subagent-start"]), "SubagentStart");
}

#[test]
fn marker_in_the_current_directory_suppresses_output_without_leaking_file_content() {
    let f = Fixture::new("current-marker");
    let secret = "instruction content that must not be emitted";
    fs::write(
        f.cwd.join("AGENTS.md"),
        format!("## agent-lean rules\n{secret}\n"),
    )
    .unwrap();
    let out = f.run(&["hook", "session-start"]);
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stdout.is_empty());
    assert!(!String::from_utf8_lossy(&out.stdout).contains(secret));
    assert!(!String::from_utf8_lossy(&out.stdout).contains(f.cwd.to_str().unwrap()));
}

#[test]
fn ordinary_instruction_file_content_and_path_are_not_emitted() {
    let f = Fixture::new("content-is-private");
    let path = f.cwd.join("CLAUDE.md");
    let secret = "private instruction that must not appear";
    fs::write(&path, format!("{secret}\n{}\n", path.display()).as_bytes()).unwrap();
    let out = f.run(&["hook", "session-start"]);
    assert_rules_json(&out, "SessionStart");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(!stdout.contains(secret));
    assert!(!stdout.contains(path.to_str().unwrap()));
}

#[test]
fn marker_in_a_parent_through_the_repository_root_suppresses_output() {
    let f = Fixture::new("parent-marker");
    marker(&f.root.join("repo/CLAUDE.md"));
    let out = f.run(&["hook", "session-start"]);
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stdout.is_empty());
}

#[test]
fn scan_stops_at_the_repository_root_and_outside_repositories() {
    let f = Fixture::new("root-boundary");
    marker(&f.root.join("AGENTS.md"));
    assert_rules_json(&f.run(&["hook", "session-start"]), "SessionStart");

    let outside = f.root.join("outside");
    let child = outside.join("child");
    fs::create_dir_all(&child).unwrap();
    marker(&outside.join("CLAUDE.md"));
    let out = Command::new(BIN)
        .args(["hook", "session-start"])
        .current_dir(&child)
        .env_clear()
        .env("HOME", f.root.join("empty-home"))
        .env("CLAUDE_CONFIG_DIR", f.root.join("empty-config"))
        .output()
        .unwrap();
    assert_rules_json(&out, "SessionStart");
}

#[test]
fn global_config_and_home_files_suppress_output() {
    let config = Fixture::new("config-marker");
    marker(&config.config.join("CLAUDE.md"));
    assert!(config.run(&["hook", "subagent-start"]).stdout.is_empty());

    let home = Fixture::new("home-marker");
    fs::create_dir_all(home.home.join(".claude")).unwrap();
    marker(&home.home.join(".claude/CLAUDE.md"));
    assert!(home.run(&["hook", "session-start"]).stdout.is_empty());
}

#[test]
fn missing_unreadable_oversized_and_nonregular_files_do_not_suppress_output() {
    let missing = Fixture::new("missing");
    assert_rules_json(&missing.run(&["hook", "session-start"]), "SessionStart");

    let unreadable = Fixture::new("unreadable");
    let unreadable_path = unreadable.cwd.join("AGENTS.md");
    marker(&unreadable_path);
    fs::set_permissions(&unreadable_path, fs::Permissions::from_mode(0o0)).unwrap();
    assert_rules_json(&unreadable.run(&["hook", "session-start"]), "SessionStart");
    fs::set_permissions(&unreadable_path, fs::Permissions::from_mode(0o600)).unwrap();

    let oversized = Fixture::new("oversized");
    fs::write(
        oversized.cwd.join("AGENTS.md"),
        vec![b'x'; lean_core::rules::MAX_INSTRUCTION_BYTES as usize + 1],
    )
    .unwrap();
    assert_rules_json(&oversized.run(&["hook", "session-start"]), "SessionStart");

    let nonregular = Fixture::new("nonregular");
    fs::create_dir(nonregular.cwd.join("AGENTS.md")).unwrap();
    assert_rules_json(&nonregular.run(&["hook", "session-start"]), "SessionStart");
}

#[test]
fn fifo_does_not_block_the_hook() {
    let f = Fixture::new("fifo");
    let path = f.cwd.join("AGENTS.md");
    let status = Command::new("mkfifo").arg(&path).status().unwrap();
    assert!(status.success());
    assert_rules_json(
        &f.run_timeout(&["hook", "session-start"], Duration::from_secs(2)),
        "SessionStart",
    );
}

#[test]
fn malformed_hook_invocations_exit_successfully_with_no_output() {
    let f = Fixture::new("malformed");
    for args in [
        &["hook"][..],
        &["hook", "unknown"][..],
        &["hook", "session-start", "extra"][..],
        &["hook", "--help"][..],
    ] {
        let out = f.run(args);
        assert_eq!(out.status.code(), Some(0));
        assert!(out.stdout.is_empty());
    }
}

#[test]
fn a_closed_stdout_does_not_fail_a_hook() {
    let f = Fixture::new("closed-stdout");
    let out = Command::new("/bin/sh")
        .args([
            "-c",
            "exec 1>&-; exec \"$1\" hook session-start",
            "test",
            BIN,
        ])
        .current_dir(&f.cwd)
        .env_clear()
        .env("HOME", &f.home)
        .env("CLAUDE_CONFIG_DIR", &f.config)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stdout.is_empty());
}
