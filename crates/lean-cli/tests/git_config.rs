//! `delta`, `debt` and `facts` run without the user's git configuration (#65): an unreadable
//! global file or include changes nothing, no `safe.directory` entry of it passes on, only those of
//! `ALEAN_SAFE_DIRECTORY` (#70), and a bare repository is used only when named.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::Value;

mod common;
use common::{command, git_only_path};

const BIN: &str = env!("CARGO_BIN_EXE_alean");

struct Dir(PathBuf);

impl Dir {
    /// A fresh directory: never one, or a link, that is already there, which stays untouched.
    fn new(name: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let leaf = format!("alean-config-{}-{n}-{name}", std::process::id());
            let p = std::env::temp_dir().join(leaf);
            match fs::create_dir(&p) {
                Ok(()) => return Dir(p.canonicalize().unwrap()),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("{}: {e}", p.display()),
            }
        }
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

/// Each command with `env`: its exit code, its output and its JSON.
fn runs(dir: &Path, range: &str, env: &[(&str, &str)]) -> Vec<(Option<i32>, Vec<u8>, Value)> {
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
            (out.status.code(), out.stdout, v)
        })
        .collect()
}

fn assert_known(dir: &Path, range: &str, env: &[(&str, &str)]) {
    for (code, _, v) in runs(dir, range, env) {
        assert_eq!(code, Some(0), "{v}");
        assert_eq!(v["status"], "known", "{v}");
    }
}

/// Refused for its owner: by the git version, "dubious ownership" or "unsafe repository".
fn assert_dubious(v: &Value) {
    let reason = v["reason"].as_str().unwrap();
    assert!(
        reason.contains("dubious ownership") || reason.contains("unsafe repository"),
        "{v}"
    );
}

/// git's own test switch makes a repository count as another user's.
const OTHER: (&str, &str) = ("GIT_TEST_ASSUME_DIFFERENT_OWNER", "1");

/// Whether this git rejects `dir` under the test switch and opens it with a global
/// `safe.directory` entry, so that the user's own git would open it. The ownership test needs both.
fn ownership_testable(dir: &Path, global: &str) -> bool {
    let rev_parse = |global: &str| {
        command("git")
            .arg("-C")
            .arg(dir)
            .args(["rev-parse", "HEAD"])
            .env(OTHER.0, OTHER.1)
            .env("GIT_CONFIG_GLOBAL", global)
            .output()
            .unwrap()
            .status
            .success()
    };
    let ok = !rev_parse("/dev/null") && rev_parse(global);
    if !ok {
        eprintln!("skipped: this git cannot simulate another owner");
    }
    ok
}

/// `p` as a quoted git configuration value, so `#` or `;` in it starts no comment.
fn quoted(p: &Path) -> String {
    let s = p.to_str().unwrap();
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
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
    fs::write(&include, format!("[include]\n\tpath = {}\n", quoted(&path))).unwrap();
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
        assert_eq!(runs(&d.0, &range, &env), plain, "output bytes differ");
    }
}

#[test]
fn no_entry_of_the_users_configuration_trusts_another_owner() {
    let (d, range) = fixture("safe");
    let home = Dir::new("safe-home");
    let global = home.0.join("global");
    fs::write(&global, format!("[safe]\n\tdirectory = {}\n", quoted(&d.0))).unwrap();
    let global = global.to_str().unwrap();
    if !ownership_testable(&d.0, global) {
        return;
    }
    let system = home.0.join("system");
    fs::write(&system, "[safe]\n\tdirectory = *\n").unwrap();
    let system = system.to_str().unwrap();
    let entry = format!("'safe.directory'='{}'", d.0.display());
    for env in [
        vec![OTHER, ("GIT_CONFIG_GLOBAL", global)],
        // The test environment sets GIT_CONFIG_NOSYSTEM; the user's would not.
        vec![
            OTHER,
            ("GIT_CONFIG_NOSYSTEM", "0"),
            ("GIT_CONFIG_SYSTEM", system),
        ],
        vec![OTHER, ("GIT_CONFIG_PARAMETERS", &entry)],
    ] {
        for (code, _, v) in runs(&d.0, &range, &env) {
            assert_eq!(code, Some(3), "{env:?}: {v}");
            assert_dubious(&v);
        }
    }
    // git's remedy, a global exception, does not reach alean; its own note says what does.
    for args in [&["delta", range.as_str()][..], &["debt"]] {
        let out = alean(&d.0, args, &[OTHER, ("GIT_CONFIG_GLOBAL", global)]);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains(lean_core::OWNER_NOTE), "{args:?}: {err}");
        assert!(!err.contains("--global"), "{args:?}: {err}");
    }
}

#[test]
fn a_refusal_that_quotes_a_path_with_the_words_is_no_missing_work_tree() {
    // git quotes the repository's path in its refusal (#71).
    let (d, range) = fixture("not a git repository");
    let home = Dir::new("quoted-home");
    let global = home.0.join("global");
    fs::write(&global, format!("[safe]\n\tdirectory = {}\n", quoted(&d.0))).unwrap();
    if !ownership_testable(&d.0, global.to_str().unwrap()) {
        return;
    }
    for (code, _, v) in runs(&d.0, &range, &[OTHER]) {
        assert_eq!(code, Some(3), "{v}");
        assert_dubious(&v);
    }
}

#[test]
fn a_repository_listed_in_alean_safe_directory_opens() {
    let (d, range) = fixture("trusted");
    let home = Dir::new("trusted-home");
    let global = home.0.join("global");
    fs::write(&global, format!("[safe]\n\tdirectory = {}\n", quoted(&d.0))).unwrap();
    if !ownership_testable(&d.0, global.to_str().unwrap()) {
        return;
    }
    // git honors a command-line safe.directory from 2.38.
    let entry = format!("safe.directory={}", d.0.display());
    let honored = command("git")
        .args(["-c", &entry, "-C"])
        .arg(&d.0)
        .args(["rev-parse", "HEAD"])
        .env(OTHER.0, OTHER.1)
        .output()
        .unwrap();
    if !honored.status.success() {
        eprintln!("skipped: this git ignores a command-line safe.directory");
        return;
    }
    let path = d.0.to_str().unwrap();
    let elsewhere = format!("/nonexistent:{path}");
    // A path that holds the separator cannot be listed; the wildcard still trusts it.
    let listable = !path.contains(':');
    if !listable {
        eprintln!("skipped the path entries: the fixture's path holds ':'");
    }
    let trusted: &[&str] = if listable {
        &[path, "*", elsewhere.as_str()]
    } else {
        &["*"]
    };
    for trusted in trusted {
        assert_known(&d.0, &range, &[OTHER, ("ALEAN_SAFE_DIRECTORY", trusted)]);
    }
    // Neither another path nor a relative one trusts it.
    let other = home.0.to_str().unwrap();
    for untrusted in [other, ".", ""] {
        for (code, _, v) in runs(&d.0, &range, &[OTHER, ("ALEAN_SAFE_DIRECTORY", untrusted)]) {
            assert_eq!(code, Some(3), "{untrusted}: {v}");
            assert_dubious(&v);
        }
    }
    // An entry of the user's configuration stays out beside the variable's.
    let env = [
        OTHER,
        ("ALEAN_SAFE_DIRECTORY", other),
        ("GIT_CONFIG_GLOBAL", global.to_str().unwrap()),
    ];
    for (code, _, v) in runs(&d.0, &range, &env) {
        assert_eq!(code, Some(3), "{v}");
        assert_dubious(&v);
    }
}

#[test]
fn a_bare_repository_is_used_only_when_named() {
    let (d, range) = fixture("bare");
    // A bare repository inside the work tree whose configuration names another work tree.
    let bare = d.0.join("embedded");
    git(&d.0, &["init", "-q", "--bare", "embedded"]);
    let dir = format!("--git-dir={}", bare.display());
    git(&d.0, &[&dir, "config", "core.bare", "false"]);
    git(
        &d.0,
        &[&dir, "config", "core.worktree", d.0.to_str().unwrap()],
    );
    let refused = command("git")
        .args(["-c", "safe.bareRepository=explicit", "-C"])
        .arg(&bare)
        .args(["rev-parse", "--git-dir"])
        .output()
        .unwrap();
    if refused.status.success() {
        eprintln!("skipped: this git does not know safe.bareRepository");
        return;
    }
    for (code, _, v) in runs(&bare, &range, &[]) {
        assert_eq!(code, Some(3), "{v}");
        let reason = v["reason"].as_str().unwrap();
        assert!(reason.contains("safe.bareRepository"), "{v}");
    }
    // git's remedy, a configuration change, does not reach alean; its own note says what does.
    let root = bare.to_str().unwrap();
    let calls: [(&Path, &[&str]); 3] = [
        (&bare, &["delta", &range]),
        (&bare, &["debt"]),
        (&d.0, &["facts", "--root", root, "at", "a.rs:2"]),
    ];
    for (dir, args) in calls {
        let err = String::from_utf8_lossy(&alean(dir, args, &[]).stderr).into_owned();
        assert!(err.contains(lean_core::BARE_NOTE), "{args:?}: {err}");
    }
    // A stderr that cannot be written changes neither the answer nor the exit code (#72).
    #[cfg(target_os = "linux")]
    for (dir, args) in calls {
        let full = fs::OpenOptions::new()
            .write(true)
            .open("/dev/full")
            .unwrap();
        let mut args = args.to_vec();
        args.push("--json");
        if args[0] == "facts" {
            args.pop();
        }
        let out = command(BIN)
            .args(&args)
            .current_dir(dir)
            .env("GIT_CEILING_DIRECTORIES", dir.parent().unwrap())
            .env("PATH", git_only_path())
            .stderr(full)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(3), "{args:?}: {out:?}");
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(v["status"], "unknown", "{args:?}: {v}");
    }
    // The scratch git directory of `delta` is named, so it still works.
    assert_known(&d.0, &range, &[]);
}

#[test]
fn debt_age_in_a_partial_clone_does_not_fetch() {
    let (origin, _) = fixture("age-origin");
    let old = git(&origin.0, &["rev-parse", "HEAD~1:a.rs"]);
    git(&origin.0, &["config", "uploadpack.allowFilter", "true"]);
    git(
        &origin.0,
        &["config", "uploadpack.allowAnySHA1InWant", "true"],
    );
    let clone = Dir::new("age-clone");
    let url = format!("file://{}", origin.0.display());
    git(&clone.0, &["clone", "-q", "--filter=blob:none", &url, "c"]);
    let c = clone.0.join("c");
    // Even a repository that allows the file transport explicitly.
    git(&c, &["config", "protocol.file.allow", "always"]);
    let present = |id: &str| {
        command("git")
            .arg("-C")
            .arg(&c)
            .args(["cat-file", "-e", id])
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_ALLOW_PROTOCOL", "")
            .status()
            .unwrap()
            .success()
    };
    assert!(!present(&old), "the clone holds the old blob");
    let out = alean(&c, &["debt", "--json", "--age"], &[]);
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(out.status.code(), Some(0), "{v}");
    let unknown = v["age_unknown"].as_array().unwrap();
    assert_eq!(unknown.len(), 1, "{v}");
    assert!(
        unknown[0]["reason"]
            .as_str()
            .unwrap()
            .starts_with("blame-failed:"),
        "{v}"
    );
    assert!(!present(&old), "the old blob was fetched");
}

#[test]
fn an_unrelated_trust_entry_keeps_other_sources_out() {
    let (d, range) = fixture("refused");
    let home = Dir::new("refused-home");
    let trusted = home.0.join("trusted");
    fs::write(&trusted, format!("[safe]\n directory = {}\n", quoted(&d.0))).unwrap();
    if !ownership_testable(&d.0, trusted.to_str().unwrap()) {
        return;
    }
    let refused = |settings: &[(&str, &str)]| {
        let mut env = vec![OTHER, ("ALEAN_SAFE_DIRECTORY", home.0.to_str().unwrap())];
        env.extend_from_slice(settings);
        for (code, _, v) in runs(&d.0, &range, &env) {
            assert_eq!(code, Some(3), "{env:?}: {v}");
            assert_eq!(v["status"], "unknown", "{v}");
            assert_dubious(&v);
        }
    };
    let conditional = home.0.join("conditional");
    fs::write(
        &conditional,
        format!(
            "[includeIf \"gitdir:**/.git\"]\n path = {}\n",
            quoted(&trusted)
        ),
    )
    .unwrap();
    let global = conditional.to_str().unwrap();
    assert_eq!(
        git(
            &d.0,
            &[
                "config",
                "--file",
                global,
                "--includes",
                "--get",
                "safe.directory"
            ]
        ),
        d.0.to_str().unwrap()
    );
    refused(&[("GIT_CONFIG_GLOBAL", global)]);

    let system = home.0.join("system");
    fs::write(&system, "[safe]\n directory = *\n").unwrap();
    let skipped = unreadable(&home.0, "skipped").unwrap_or_else(|| home.0.join("missing"));
    refused(&[
        ("GIT_CONFIG_SYSTEM", system.to_str().unwrap()),
        ("GIT_CONFIG_NOSYSTEM", "0"),
        ("GIT_CONFIG_GLOBAL", skipped.to_str().unwrap()),
    ]);

    git(&d.0, &["config", "--local", "safe.directory", "*"]);
    refused(&[]);
}

#[test]
fn a_later_git_that_cannot_start_keeps_its_reason() {
    let (d, range) = fixture("spawn");
    let bin = Dir::new("git");
    let wrapper = bin.0.join("git");
    // Let N calls succeed, then leave a non-executable git on PATH for the next call.
    fs::write(
        &wrapper,
        r#"#!/bin/sh
n=0
if test -f "$0.count"; then read -r n < "$0.count"; fi
n=$((n+1))
echo "$n" > "$0.count"
if test "$n" = "$ALLOW"; then /bin/chmod 600 "$0"; fi
exec "$REAL_GIT" "$@"
"#,
    )
    .unwrap();
    let real = common::git_path();
    let context = [
        "facts",
        "pr-context",
        "HEAD~1",
        "--rev",
        "HEAD",
        "--changed-lines",
    ];
    for (args, allow) in [
        (&["debt", "--json", "--age"][..], 4),
        (&["delta", &range, "--json"], 2),
        (&["facts", "--rev", "HEAD", "at", "a.rs:2"], 3),
        (&context, 8),
    ] {
        for n in 0..=allow {
            fs::write(bin.0.join("git.count"), "0\n").unwrap();
            fs::set_permissions(
                &wrapper,
                fs::Permissions::from_mode(if n == 0 { 0o600 } else { 0o755 }),
            )
            .unwrap();
            let out = alean(
                &d.0,
                args,
                &[
                    ("PATH", bin.0.to_str().unwrap()),
                    ("REAL_GIT", real.to_str().unwrap()),
                    ("ALLOW", &n.to_string()),
                ],
            );
            let v: Value = serde_json::from_slice(&out.stdout).unwrap();
            let reason = if args[0] == "debt" && n >= 3 {
                // A failed age lookup leaves the marker ledger available.
                assert_eq!(out.status.code(), Some(0), "{v}");
                &v["age_unknown"][0]["reason"]
            } else {
                assert_eq!(out.status.code(), Some(3), "{args:?} after {n}: {v}");
                assert_eq!(v["status"], "unknown", "{v}");
                &v["reason"]
            };
            assert!(
                reason
                    .as_str()
                    .unwrap()
                    .starts_with("git-failed: cannot start git: "),
                "{args:?} after {n}: {v}"
            );
        }
    }
}
