//! `delta`, `debt` and `facts` run without the user's git configuration (#65): an unreadable
//! global file or include changes nothing, and only `safe.directory` passes on.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Output;

mod common;
use common::{command, git_only_path};

const BIN: &str = env!("CARGO_BIN_EXE_alean");

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let p = std::env::temp_dir().join(format!("alean-config-{}-{name}", std::process::id()));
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

fn git(dir: &Path, args: &[&str]) -> String {
    let out = command("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "commit.gpgsign=false", "-c", "user.name=t"])
        .args(["-c", "user.email=t@example.com", "-c", "core.hooksPath="])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

/// A repository with two commits, a function and a marker; the range of the two commits.
fn fixture(name: &str) -> (Dir, String) {
    let d = Dir::new(name);
    git(&d.0, &["init", "-q"]);
    fs::write(d.0.join("a.rs"), "fn f() {}\n").unwrap();
    git(&d.0, &["add", "."]);
    git(&d.0, &["commit", "-q", "-m", "one"]);
    let base = git(&d.0, &["rev-parse", "HEAD"]);
    fs::write(d.0.join("a.rs"), "// ponytail: kept\nfn f() {}\n").unwrap();
    git(&d.0, &["commit", "-q", "-am", "two"]);
    let head = git(&d.0, &["rev-parse", "HEAD"]);
    (d, format!("{base}..{head}"))
}

fn alean(dir: &Path, args: &[&str], env: &[(&str, &str)]) -> Output {
    let mut c = command(BIN);
    c.args(args)
        .current_dir(dir)
        .env("GIT_CEILING_DIRECTORIES", dir.parent().unwrap())
        .env("XDG_DATA_HOME", dir.join(".alean-test-data"))
        .env("XDG_CACHE_HOME", dir.join(".alean-test-cache"))
        .env("PATH", git_only_path());
    for (k, v) in env {
        c.env(k, v);
    }
    c.output().unwrap()
}

/// Each command with `env`: its exit code and its JSON.
fn runs(dir: &Path, range: &str, env: &[(&str, &str)]) -> Vec<(Option<i32>, serde_json::Value)> {
    let commands: [&[&str]; 3] = [
        &["delta", range, "--json"],
        &["debt", "--json"],
        &["facts", "at", "a.rs:2"],
    ];
    commands
        .iter()
        .map(|args| {
            let out = alean(dir, args, env);
            let v =
                serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{args:?}: {out:?}"));
            (out.status.code(), v)
        })
        .collect()
}

fn assert_known(dir: &Path, range: &str, env: &[(&str, &str)]) {
    for (code, v) in runs(dir, range, env) {
        assert_eq!(code, Some(0), "{v}");
        assert_eq!(v["status"], "known", "{v}");
    }
}

/// A file nobody but root can read; `None` when this process reads it anyway.
fn unreadable(dir: &Path, name: &str) -> Option<PathBuf> {
    let p = dir.join(name);
    fs::write(&p, "[core]\n\tbare = true\n").unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o000)).unwrap();
    fs::read(&p).is_err().then_some(p)
}

#[test]
fn an_unreadable_global_file_or_include_changes_nothing() {
    let (d, range) = fixture("unreadable");
    let home = Dir::new("unreadable-home");
    let Some(file) = unreadable(&home.0, "global") else {
        eprintln!("skipped: the file stays readable (root)");
        return;
    };
    let include = home.0.join("include");
    let path = unreadable(&home.0, "target").unwrap();
    fs::write(
        &include,
        format!("[include]\n\tpath = {}\n", path.display()),
    )
    .unwrap();
    // On the git of the original report each file fails a plain git call (#65); the
    // versions differ in whether an unreadable global file is fatal.
    for global in [&file, &include] {
        assert_known(
            &d.0,
            &range,
            &[("GIT_CONFIG_GLOBAL", global.to_str().unwrap())],
        );
    }
}

#[test]
fn a_global_setting_or_one_from_the_environment_changes_nothing() {
    let (d, range) = fixture("settings");
    let home = Dir::new("settings-home");
    let global = home.0.join("global");
    // A value git refuses: the call fails wherever the setting is read.
    fs::write(&global, "[core]\n\tabbrev = bogus\n").unwrap();
    let plain = runs(&d.0, &range, &[]);
    for env in [
        vec![("GIT_CONFIG_GLOBAL", global.to_str().unwrap())],
        vec![
            ("GIT_CONFIG_COUNT", "1"),
            ("GIT_CONFIG_KEY_0", "core.abbrev"),
            ("GIT_CONFIG_VALUE_0", "bogus"),
        ],
        vec![("GIT_CONFIG_PARAMETERS", "'core.abbrev'='bogus'")],
    ] {
        assert_known(&d.0, &range, &env);
        assert_eq!(runs(&d.0, &range, &env), plain);
    }
}

#[test]
fn only_the_safe_directory_entries_pass_on() {
    let (d, range) = fixture("safe");
    let home = Dir::new("safe-home");
    let global = home.0.join("global");
    // git's own test switch: the repository counts as another user's.
    let other = ("GIT_TEST_ASSUME_DIFFERENT_OWNER", "1");
    fs::write(&global, "[core]\n\tabbrev = bogus\n").unwrap();
    for (code, v) in runs(
        &d.0,
        &range,
        &[other, ("GIT_CONFIG_GLOBAL", global.to_str().unwrap())],
    ) {
        assert_eq!(code, Some(3), "{v}");
        assert!(
            v["reason"].as_str().unwrap().contains("dubious ownership"),
            "{v}"
        );
    }
    fs::write(
        &global,
        format!(
            "[core]\n\tabbrev = bogus\n[safe]\n\tdirectory = {}\n",
            d.0.display()
        ),
    )
    .unwrap();
    assert_known(
        &d.0,
        &range,
        &[other, ("GIT_CONFIG_GLOBAL", global.to_str().unwrap())],
    );
    // An entry of the repository's own configuration does not count, as in git.
    git(&d.0, &["config", "safe.directory", "*"]);
    for (code, v) in runs(&d.0, &range, &[other]) {
        assert_eq!(code, Some(3), "{v}");
    }
}
