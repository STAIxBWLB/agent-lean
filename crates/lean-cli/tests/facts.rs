//! `alean facts` arguments, exit codes and the JSON shape without an engine.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const BIN: &str = env!("CARGO_BIN_EXE_alean");

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let p = std::env::temp_dir().join(format!("alean-cli-facts-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        Dir(p.canonicalize().unwrap())
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Run with an empty data directory and a PATH holding only git, so no engine is found.
fn alean(dir: &Path, data: &Path, args: &[&str]) -> Output {
    let git = Command::new("sh")
        .args(["-c", "command -v git"])
        .output()
        .unwrap();
    let git = String::from_utf8(git.stdout).unwrap();
    let git_dir = Path::new(git.trim()).parent().unwrap().to_path_buf();
    Command::new(BIN)
        .args(args)
        .current_dir(dir)
        .env("XDG_DATA_HOME", data)
        .env("PATH", git_dir)
        .env("GIT_CEILING_DIRECTORIES", dir.parent().unwrap())
        .output()
        .unwrap()
}

fn json(o: &Output) -> serde_json::Value {
    serde_json::from_slice(&o.stdout).unwrap()
}

#[test]
fn usage_errors_exit_2() {
    let d = Dir::new("usage");
    for args in [
        &["facts", "callers", "--mcp"][..],
        &["facts", "callees", ""],
        &["facts", "pr-context", "--output=x"],
        &["facts", "at", "a.rs"],
        &["facts", "at", "../a.rs:3"],
        &["facts", "at", "a.rs:0"],
        &["facts", "nope", "x"],
    ] {
        let o = alean(&d.0, &d.0, args);
        assert_eq!(o.status.code(), Some(2), "{args:?}");
        assert!(o.stdout.is_empty(), "{args:?}");
    }
}

#[test]
fn without_an_engine_the_answer_is_unknown() {
    let d = Dir::new("missing");
    let repo = d.0.join("repo");
    fs::create_dir_all(&repo).unwrap();
    assert!(
        Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["init", "-q"])
            .status()
            .unwrap()
            .success()
    );
    let o = alean(
        &repo,
        &d.0.join("data"),
        &["facts", "callers", "loadConfig"],
    );
    assert_eq!(o.status.code(), Some(3));
    let v = json(&o);
    assert_eq!(v["kind"], "lean.facts");
    assert_eq!(v["v"], 1);
    assert_eq!(v["status"], "unknown");
    assert_eq!(v["reason"], "engine-missing");
    assert_eq!(v["query"]["verb"], "callers");
    assert_eq!(v["query"]["arg"], "loadConfig");
    assert_eq!(v["engine"], serde_json::Value::Null);
    assert_eq!(v["head"], serde_json::Value::Null);
    assert!(v.get("symbols").is_none());

    // --root names the repository from elsewhere.
    let o = alean(
        &d.0,
        &d.0.join("data"),
        &["facts", "--root", repo.to_str().unwrap(), "at", "./a.rs:3"],
    );
    let v = json(&o);
    assert_eq!(v["reason"], "engine-missing");
    assert_eq!(v["query"]["arg"], "a.rs:3");
    assert_eq!(v["root"], repo.to_str().unwrap());
}

#[test]
fn outside_a_repository() {
    let d = Dir::new("outside");
    let o = alean(&d.0, &d.0.join("data"), &["facts", "callees", "f"]);
    assert_eq!(o.status.code(), Some(3));
    assert_eq!(json(&o)["reason"], "not-a-git-work-tree");
}
