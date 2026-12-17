//! `delta`, `debt` and `facts` run without the user's git configuration (#65): an unreadable
//! global file or include changes nothing, and only `safe.directory` passes on.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Output;

use serde_json::Value;

mod common;
use common::{command, git_only_path};

const BIN: &str = env!("CARGO_BIN_EXE_alean");

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let p = std::env::temp_dir().join(format!("alean-config-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        // A fresh directory only: never adopt one, or a link, that is already there.
        fs::create_dir(&p).unwrap();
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

fn assert_dubious(v: &Value) {
    assert!(
        v["reason"].as_str().unwrap().contains("dubious ownership"),
        "{v}"
    );
}

/// git's own test switch makes a repository count as another user's.
const OTHER: (&str, &str) = ("GIT_TEST_ASSUME_DIFFERENT_OWNER", "1");

/// Whether this git rejects `dir` under the test switch and honors a command-line
/// `safe.directory` for it (git 2.38 and later). The ownership tests need both.
fn ownership_testable(dir: &Path) -> bool {
    let rev_parse = |extra: &[&str]| {
        command("git")
            .args(extra)
            .arg("-C")
            .arg(dir)
            .args(["rev-parse", "HEAD"])
            .env(OTHER.0, OTHER.1)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap()
            .status
            .success()
    };
    let entry = format!("safe.directory={}", dir.display());
    let ok = !rev_parse(&[]) && rev_parse(&["-c", &entry]);
    if !ok {
        eprintln!("skipped: this git cannot simulate another owner with a command-line exception");
    }
    ok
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
        assert_eq!(runs(&d.0, &range, &env), plain, "output bytes differ");
    }
}

#[test]
fn only_the_safe_directory_entries_pass_on() {
    let (d, range) = fixture("safe");
    if !ownership_testable(&d.0) {
        return;
    }
    let home = Dir::new("safe-home");
    let global = home.0.join("global");
    let global = global.to_str().unwrap();
    fs::write(global, "[core]\n\tabbrev = bogus\n").unwrap();
    for (code, _, v) in runs(&d.0, &range, &[OTHER, ("GIT_CONFIG_GLOBAL", global)]) {
        assert_eq!(code, Some(3), "{v}");
        assert_dubious(&v);
    }
    fs::write(
        global,
        format!(
            "[core]\n\tabbrev = bogus\n[safe]\n\tdirectory = {}\n",
            d.0.display()
        ),
    )
    .unwrap();
    assert_known(&d.0, &range, &[OTHER, ("GIT_CONFIG_GLOBAL", global)]);
    // GIT_CONFIG points `git config` alone at another file; the global entry still counts.
    let redirected = [
        OTHER,
        ("GIT_CONFIG_GLOBAL", global),
        ("GIT_CONFIG", "/dev/null"),
    ];
    assert_known(&d.0, &range, &redirected);
    // A relative GIT_CONFIG_GLOBAL names a file below the current directory.
    fs::copy(global, d.0.join(".git/alean-global")).unwrap();
    assert_known(
        &d.0,
        &range,
        &[OTHER, ("GIT_CONFIG_GLOBAL", ".git/alean-global")],
    );
    // A relative HOME would make git expand `~` in a value against another directory: no entries.
    let relative_home = [OTHER, ("GIT_CONFIG_GLOBAL", global), ("HOME", ".")];
    for (code, _, v) in runs(&d.0, &range, &relative_home) {
        assert_eq!(code, Some(3), "{v}");
        assert_dubious(&v);
    }
    // Nor does a system entry come back through git's own ownership check when none pass on.
    let system = home.0.join("system");
    fs::write(&system, "[safe]\n\tdirectory = *\n").unwrap();
    let system = system.to_str().unwrap();
    // The test environment sets GIT_CONFIG_NOSYSTEM; the user's would not.
    let with_system = [
        OTHER,
        ("GIT_CONFIG_NOSYSTEM", "0"),
        ("GIT_CONFIG_SYSTEM", system),
    ];
    let dropped = [
        with_system[0],
        with_system[1],
        with_system[2],
        ("HOME", "."),
    ];
    for (code, _, v) in runs(&d.0, &range, &dropped) {
        assert_eq!(code, Some(3), "{v}");
        assert_dubious(&v);
    }
    assert_known(&d.0, &range, &with_system);
    // An entry of the repository's own configuration does not count, as in git.
    git(&d.0, &["config", "safe.directory", "*"]);
    for (code, _, v) in runs(&d.0, &range, &[OTHER]) {
        assert_eq!(code, Some(3), "{v}");
        assert_dubious(&v);
    }
}

#[test]
fn a_conditional_include_of_the_current_repository_trusts_no_other() {
    let (a, _) = fixture("include-a");
    let (b, _) = fixture("include-b");
    if !ownership_testable(&b.0) {
        return;
    }
    // A is trusted; an include for A alone would trust every repository.
    let home = Dir::new("include-home");
    let inc = home.0.join("inc");
    fs::write(&inc, "[safe]\n\tdirectory = *\n").unwrap();
    let global = home.0.join("global");
    fs::write(
        &global,
        format!(
            "[safe]\n\tdirectory = {a}\n[includeIf \"gitdir:{a}/\"]\n\tpath = {}\n",
            inc.display(),
            a = a.0.display(),
        ),
    )
    .unwrap();
    let global = global.to_str().unwrap();
    let in_a = command("git")
        .arg("-C")
        .arg(&a.0)
        .args(["config", "--includes", "--get-all", "safe.directory"])
        .env(OTHER.0, OTHER.1)
        .env("GIT_CONFIG_GLOBAL", global)
        .output()
        .unwrap();
    let in_a = String::from_utf8(in_a.stdout).unwrap();
    assert!(
        in_a.lines().any(|l| l == "*"),
        "the include applies in A: {in_a}"
    );
    let env = [OTHER, ("GIT_CONFIG_GLOBAL", global)];
    let out = alean(&a.0, &["facts", "at", "a.rs:2"], &env);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let b_root = b.0.to_str().unwrap();
    let out = alean(&a.0, &["facts", "--root", b_root, "at", "a.rs:2"], &env);
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(out.status.code(), Some(3), "{v}");
    assert_dubious(&v);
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
