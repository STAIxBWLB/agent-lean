//! `alean delta` on a fixture repository with two commits (acceptance criterion 3).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

mod common;
use common::{command, git_only_path, git_path};

const BIN: &str = env!("CARGO_BIN_EXE_alean");

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let p = std::env::temp_dir().join(format!("alean-delta-{}-{name}", std::process::id()));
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
        .args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
        .args(args)
        .env("GIT_AUTHOR_NAME", "fixture")
        .env("GIT_AUTHOR_EMAIL", "fixture@example.invalid")
        .env("GIT_COMMITTER_NAME", "fixture")
        .env("GIT_COMMITTER_EMAIL", "fixture@example.invalid")
        .env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00Z")
        .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00Z")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

fn write(root: &Path, path: &str, content: &[u8]) {
    let p = root.join(path);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, content).unwrap();
}

/// Writes an executable test file from a child shell, so this process never holds a writable
/// descriptor on it. A descriptor held here leaks into any child another test thread forks in
/// that moment, and running the file while such a child lives fails with ETXTBSY (#42).
#[cfg(unix)]
fn write_exec(path: &std::path::Path, bytes: &[u8]) {
    use std::io::Write;
    let mut child = std::process::Command::new("/bin/sh")
        .args(["-c", "cat > \"$1\" && chmod 755 \"$1\"", "sh"])
        .arg(path)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(bytes).unwrap();
    assert!(
        child.wait().unwrap().success(),
        "writing {}",
        path.display()
    );
}

const RENAMED: &str = "fn one() {}\nfn two() {}\nfn three() {}\nfn four() {}\nfn five() {}\n";

/// Two commits that cover every case of criterion 3. Returns (dir, base, head).
fn fixture(name: &str) -> (Dir, String, String) {
    let d = Dir::new(name);
    let r = &d.0;
    git(r, &["init", "-q"]);
    write(r, "Cargo.toml", b"[package]\nname = \"x\"\n[dependencies]\nserde = \"1\"\nold-crate = \"1\"\n[dev-dependencies]\ntempfile = \"3\"\n");
    write(
        r,
        "web/package.json",
        br#"{"dependencies":{"left-pad":"1.0.0","react":"18"},"devDependencies":{"jest":"29"}}"#,
    );
    write(
        r,
        "py/pyproject.toml",
        b"[project]\nname = \"p\"\ndependencies = [\"requests>=2\", \"Old_Lib\"]\n",
    );
    write(r, "sub/Cargo.toml", b"[dependencies]\na = \"1\"\n");
    write(r, "go.mod", b"module x\n");
    write(r, "src/a.rs", b"// ponytail: stays\nfn a() {}\n// ponytail: removed one\n// ponytail: edited before\nfn b() {}\n// ponytail: moves\n");
    write(
        r,
        "src/gone.rs",
        b"// ponytail: in a deleted file\nfn gone() {}\n",
    );
    write(r, "src/old_name.rs", RENAMED.as_bytes());
    write(r, "img.bin", b"\0\x01\x02old");
    git(r, &["add", "."]);
    git(r, &["commit", "-q", "-m", "base"]);
    let base = git(r, &["rev-parse", "HEAD"]);

    write(r, "Cargo.toml", b"[package]\nname = \"x\"\n[dependencies]\nserde = \"2\"\nnew-crate = \"1\"\n[dev-dependencies]\ntempfile = \"3\"\n[target.'cfg(unix)'.dependencies]\nlibc = \"0.2\"\n");
    write(
        r,
        "web/package.json",
        br#"{"dependencies":{"react":"19","zod":"3"},"devDependencies":{"jest":"29"}}"#,
    );
    write(r, "py/pyproject.toml", b"[project]\nname = \"p\"\ndependencies = [\"requests>=3\"]\n[dependency-groups]\ndev = [\"pytest\"]\n");
    write(r, "sub/Cargo.toml", b"[dependencies\nbroken\n");
    write(r, "go.mod", b"module x\nrequire y v1\n");
    write(r, "src/a.rs", b"// ponytail: moves\n// ponytail: stays\nfn a() {}\n// ponytail: edited after\nfn b() {}\n// ponytail: added here, see #4\n");
    fs::remove_file(r.join("src/gone.rs")).unwrap();
    fs::rename(r.join("src/old_name.rs"), r.join("src/new_name.rs")).unwrap();
    write(r, "src/new.rs", b"// ponytail: in a new file\n");
    write(r, "img.bin", b"\0\x01\x02new");
    git(r, &["add", "-A"]);
    git(r, &["commit", "-q", "-m", "head"]);
    let head = git(r, &["rev-parse", "HEAD"]);
    (d, base, head)
}

fn alean(dir: &Path, args: &[&str]) -> Output {
    alean_env(dir, args, &[])
}

fn alean_env(dir: &Path, args: &[&str], env: &[(&str, &Path)]) -> Output {
    let mut c = command(BIN);
    c.args(args)
        .current_dir(dir)
        .env("GIT_CEILING_DIRECTORIES", dir.parent().unwrap())
        // The person's engine and cache never take part: an empty data and cache directory.
        .env("XDG_DATA_HOME", dir.join(".alean-test-data"))
        .env("XDG_CACHE_HOME", dir.join(".alean-test-cache"))
        .env("PATH", git_only_path());
    for (k, v) in env {
        c.env(k, v);
    }
    c.output().unwrap()
}

fn normalized(out: &Output, root: &Path, base: &str, head: &str) -> String {
    String::from_utf8(out.stdout.clone())
        .unwrap()
        .replace(root.to_str().unwrap(), "<root>")
        .replace(base, "<base>")
        .replace(head, "<head>")
}

#[test]
fn json_matches_the_expected_fixture() {
    let (d, base, head) = fixture("json");
    let range = format!("{base}..{head}");
    let out = alean(&d.0, &["delta", &range, "--json"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let expected = include_str!("fixtures/delta.json");
    assert_eq!(normalized(&out, &d.0, &base, &head), expected);
}

#[test]
fn work_tree_and_user_config_do_not_change_the_result() {
    let (d, base, head) = fixture("stable");
    let range = format!("{base}..{head}");
    let first = alean(&d.0, &["delta", &range, "--json"]);
    // An uncommitted edit, an untracked file and configuration that would change git's output.
    write(&d.0, "src/a.rs", b"// ponytail: uncommitted\n");
    write(&d.0, "untracked.rs", b"// ponytail: untracked\n");
    for (k, v) in [
        ("diff.renames", "false"),
        ("diff.external", "false"),
        ("color.ui", "always"),
        ("core.quotePath", "true"),
        ("diff.noprefix", "true"),
        ("diff.algorithm", "patience"),
    ] {
        git(&d.0, &["config", k, v]);
    }
    // Attributes that would mark every file binary, from each place git reads them, and a
    // big-file threshold that would do the same.
    write(&d.0, ".gitattributes", b"* -diff\n");
    write(&d.0, ".git/info/attributes", b"* binary\n");
    git(&d.0, &["config", "core.bigFileThreshold", "1"]);
    let home = Dir::new("stable-home");
    write(&home.0, "attributes", b"* -diff\n");
    write(&home.0, "git/attributes", b"* -diff\n");
    write(
        &home.0,
        "global",
        format!(
            "[core]\n\tattributesFile = {}\n\tbigFileThreshold = 1\n",
            home.0.join("attributes").display()
        )
        .as_bytes(),
    );
    let global = home.0.join("global");
    let env = [
        ("GIT_CONFIG_GLOBAL", global.as_path()),
        ("XDG_CONFIG_HOME", home.0.as_path()),
    ];
    let second = alean_env(&d.0, &["delta", &range, "--json"], &env);
    assert_eq!(
        String::from_utf8_lossy(&first.stdout),
        String::from_utf8_lossy(&second.stdout)
    );
}

#[test]
fn a_negated_side_or_a_suffix_name_is_reported_correctly() {
    let (d, base, head) = fixture("negated");
    let out = alean(&d.0, &["delta", &format!("{head}..^{base}"), "--json"]);
    assert_eq!(out.status.code(), Some(3));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["reason"], format!("unknown-revision: ^{base}"));
    // The base name is a suffix of the missing head name.
    git(&d.0, &["branch", "trunk", &head]);
    let out = alean(&d.0, &["delta", "trunk..origin/trunk", "--json"]);
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["reason"], "unknown-revision: origin/trunk");
}

#[test]
fn a_missed_search_that_quotes_a_failure_is_an_unknown_revision() {
    let (d, _, _) = fixture("quoted-failure");
    // git quotes the search in its error; only the start of its fatal line names the failure.
    for (range, side) in [
        (
            "HEAD^{/not a git repository}..HEAD",
            "HEAD^{/not a git repository}",
        ),
        (
            "HEAD..HEAD^{/this operation must be run in a work tree}",
            "HEAD^{/this operation must be run in a work tree}",
        ),
    ] {
        let out = alean(&d.0, &["delta", range, "--json"]);
        assert_eq!(out.status.code(), Some(3), "{range}");
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(v["status"], "unknown", "{range}");
        assert_eq!(v["reason"], format!("unknown-revision: {side}"));
    }
    // A search over lines, a wildcard that could read as a path, and git's trace, which quotes
    // both sides: still the side that missed.
    let multiline = "HEAD^{/fix\n\nfatal: not a git repository}";
    let wildcard = "HEAD^{/not a git repository.*}";
    let mut cases = vec![(format!("{multiline}..HEAD"), multiline, None)];
    for side in [
        wildcard,
        multiline,
        "HEAD^{/this operation must be run in a work tree}",
    ] {
        cases.push((format!("{side}..HEAD"), side, None));
        cases.push((format!("HEAD..{side}"), side, Some(Path::new("1"))));
    }
    for (range, side, trace) in cases {
        let env: Vec<(&str, &Path)> = trace.map(|t| ("GIT_TRACE", t)).into_iter().collect();
        let out = alean_env(&d.0, &["delta", &range, "--json"], &env);
        assert_eq!(out.status.code(), Some(3), "{range}: {out:?}");
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(v["reason"], format!("unknown-revision: {side}"), "{range}");
    }
    // A search that git prints changed (a carriage return as `?`), and one that quotes the
    // other side's whole message: still the side that missed.
    let crlf = "HEAD^{/fix\r\n\r\nfatal: not a git repository}";
    let quoting = "HEAD^{/x\nfatal: bad revision 'HEAD^{commit}'\nend}";
    for side in [crlf, quoting] {
        for (range, missed) in [
            (format!("{side}..HEAD"), side),
            (format!("HEAD..{side}"), side),
        ] {
            let out = alean(&d.0, &["delta", &range, "--json"]);
            let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(
                v["reason"],
                format!("unknown-revision: {missed}"),
                "{range}"
            );
        }
    }
    // Outside a repository, git's trace of a search that quotes the failure changes nothing.
    let outside = Dir::new("quoted-failure-outside");
    let range = "HEAD..HEAD^{/fix\n\nfatal: this operation must be run in a work tree}";
    let out = alean_env(
        &outside.0,
        &["delta", range, "--json"],
        &[("GIT_TRACE", Path::new("1"))],
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["reason"], "not-a-git-work-tree", "{out:?}");
    // The final `--` of the rev-parse is no side of a range that resolves.
    let out = alean(&d.0, &["delta", "HEAD~1..HEAD", "--json"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
}

#[test]
fn a_miss_keeps_git_s_cause_and_a_path_keeps_its_bytes() {
    let (d, _, _) = fixture("odd-paths");
    // A detached HEAD has no upstream: git's line says why.
    git(&d.0, &["checkout", "-q", "--detach"]);
    let out = alean(&d.0, &["delta", "@{upstream}..HEAD", "--json"]);
    assert_eq!(json(&out)["reason"], "unknown-revision: @{upstream}");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("branch"), "{err}");
    // Linked work trees with a newline in the path, and one that ends in a carriage return
    // next to one that does not.
    let wts = Dir::new("odd-paths-wt");
    fs::create_dir(wts.0.join("c")).unwrap();
    for leaf in ["a\nb", "c\r"] {
        let wt = wts.0.join(leaf);
        git(
            &d.0,
            &["worktree", "add", "-q", "--detach", wt.to_str().unwrap()],
        );
        for (range, side) in [("HEAD..missing-ref", "missing-ref"), ("nope..HEAD", "nope")] {
            let out = alean(&wt, &["delta", range, "--json"]);
            assert_eq!(
                json(&out)["reason"],
                format!("unknown-revision: {side}"),
                "{leaf:?}"
            );
        }
    }
    let wt = wts.0.join("c\r");
    let out = alean(&wt, &["delta", "HEAD~1..HEAD", "--json"]);
    let v = json(&out);
    assert_eq!(v["status"], "known", "{out:?}");
    assert_eq!(v["root"], wt.to_str().unwrap(), "{out:?}");
}

#[test]
fn an_empty_side_is_head() {
    let (d, base, head) = fixture("empty-side");
    let full = alean(&d.0, &["delta", &format!("{base}..{head}"), "--json"]);
    let short = alean(&d.0, &["delta", &format!("{base}.."), "--json"]);
    assert_eq!(full.stdout, short.stdout);
    let none = alean(&d.0, &["delta", "..", "--json"]);
    let v: serde_json::Value = serde_json::from_slice(&none.stdout).unwrap();
    assert_eq!(v["totals"]["files"], 0);
    assert_eq!(v["base"], head.as_str());
}

#[test]
fn exit_codes_and_reasons() {
    let (d, base, _) = fixture("exit");
    assert_eq!(alean(&d.0, &["delta", "a...b"]).status.code(), Some(2));
    assert_eq!(alean(&d.0, &["delta", "HEAD"]).status.code(), Some(2));
    let out = alean(&d.0, &["delta", &format!("{base}..nope"), "--json"]);
    assert_eq!(out.status.code(), Some(3));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["status"], "unknown");
    assert_eq!(v["reason"], "unknown-revision: nope");
    // A revision that looks like an option is a revision, not an option.
    let out = alean(&d.0, &["delta", "--output=x..HEAD", "--json"]);
    assert_eq!(out.status.code(), Some(3));
    assert!(!d.0.join("x").exists());
    let outside = Dir::new("outside");
    let out = alean(&outside.0, &["delta", "a..b", "--json"]);
    assert_eq!(out.status.code(), Some(3));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["reason"], "not-a-git-work-tree");
}

#[test]
fn table_summarizes() {
    let (d, base, head) = fixture("table");
    let out = alean(&d.0, &["delta", &format!("{base}..{head}")]);
    let s = String::from_utf8(out.stdout).unwrap();
    assert!(s.contains("R src/old_name.rs -> src/new_name.rs"), "{s}");
    assert!(
        s.contains("dependency added zod in web/package.json"),
        "{s}"
    );
    assert!(
        s.contains("manifest not read sub/Cargo.toml (parse-error)"),
        "{s}"
    );
}

/// A small repository with one commit holding `files`; returns its dir and the commit.
fn one_commit(name: &str, files: &[(&str, &[u8])]) -> (Dir, String) {
    let d = Dir::new(name);
    git(&d.0, &["init", "-q"]);
    for (p, c) in files {
        write(&d.0, p, c);
    }
    git(&d.0, &["add", "-A"]);
    git(&d.0, &["commit", "-qm", "one"]);
    let id = git(&d.0, &["rev-parse", "HEAD"]);
    (d, id)
}

fn commit_all(dir: &Path, msg: &str) -> String {
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-qm", msg]);
    git(dir, &["rev-parse", "HEAD"])
}

fn json(out: &Output) -> serde_json::Value {
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn a_dynamic_swift_manifest_is_unread() {
    let (d, base) = one_commit("dynamic-swift", &[("readme", b"docs")]);
    write(
        &d.0,
        "app/Package.swift",
        b"let package = Package(name: \"App\", dependencies: findPackages())",
    );
    let head = commit_all(&d.0, "add manifest");
    let out = alean(&d.0, &["delta", &format!("{base}..{head}"), "--json"]);
    assert_eq!(
        json(&out)["dependencies"]["unread"],
        serde_json::json!([
            {"path":"app/Package.swift", "reason":"unsupported-manifest"}
        ])
    );
}

#[test]
fn a_replace_ref_does_not_move_the_range() {
    let (d, first) = one_commit("replace", &[("a.rs", b"fn a() {}\n")]);
    write(&d.0, "a.rs", b"fn a() {}\nfn b() {}\n");
    let second = commit_all(&d.0, "two");
    write(&d.0, "a.rs", b"fn a() {}\nfn b() {}\nfn c() {}\n");
    let third = commit_all(&d.0, "three");
    let plain = json(&alean(&d.0, &["delta", "HEAD~1..HEAD", "--json"]));
    assert_eq!(plain["base"], second.as_str());
    // Graft HEAD onto the first commit: with replace refs, HEAD~1 would be `first`.
    git(&d.0, &["replace", "--graft", &third, &first]);
    // On some older git the repository's setting, read after the environment, overrides
    // GIT_NO_REPLACE_OBJECTS.
    git(&d.0, &["config", "core.useReplaceRefs", "true"]);
    let grafted = json(&alean(&d.0, &["delta", "HEAD~1..HEAD", "--json"]));
    assert_eq!(grafted, plain);
    // The legacy graft file does the same and is ignored too.
    git(&d.0, &["replace", "-d", &third]);
    write(
        &d.0,
        ".git/info/grafts",
        format!("{third} {first}\n").as_bytes(),
    );
    let legacy = json(&alean(&d.0, &["delta", "HEAD~1..HEAD", "--json"]));
    assert_eq!(legacy, plain);
}

#[test]
fn a_partial_clone_does_not_fetch() {
    let (origin, local) = one_commit("partial-origin", &[("a.rs", b"fn a() {}\n")]);
    git(&origin.0, &["config", "uploadpack.allowFilter", "true"]);
    git(
        &origin.0,
        &["config", "uploadpack.allowAnySHA1InWant", "true"],
    );
    let clone = Dir::new("partial-clone");
    let url = format!("file://{}", origin.0.display());
    git(
        &clone.0,
        &[
            "clone",
            "-q",
            "--filter=blob:none",
            "--no-checkout",
            &url,
            "c",
        ],
    );
    let c = clone.0.join("c");
    // Even a repository that allows the file transport explicitly.
    git(&c, &["config", "protocol.file.allow", "always"]);
    // A commit that exists only on the promisor remote.
    write(&origin.0, "a.rs", b"fn a() {}\nfn b() {}\n");
    let remote_only = commit_all(&origin.0, "two");
    let out = alean(&c, &["delta", &format!("HEAD..{remote_only}"), "--json"]);
    assert_eq!(out.status.code(), Some(3));
    assert_eq!(
        json(&out)["reason"],
        format!("unknown-revision: {remote_only}")
    );
    // The probes themselves must not fetch either: a git before 2.45 ignores
    // GIT_NO_LAZY_FETCH, and only the empty protocol allow list stops it (#31).
    let probe = |git: &std::ffi::OsStr, rev: &str, path: Option<&std::ffi::OsStr>| {
        let mut cmd = command(git);
        cmd.arg("-C")
            .arg(&c)
            .args(["cat-file", "-e", rev])
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_ALLOW_PROTOCOL", "")
            .env("REAL_GIT", git_path());
        if let Some(path) = path {
            cmd.env("PATH", path);
        }
        cmd.status().unwrap().success()
    };
    // Positive control: the closed probe still finds a local object.
    assert!(
        probe("git".as_ref(), &local, None),
        "a local object is not found"
    );
    assert!(
        !probe("git".as_ref(), &remote_only, None),
        "the commit was fetched"
    );
    // A git that ignores GIT_NO_LAZY_FETCH (before 2.45), simulated by a wrapper that drops
    // it: the empty protocol allow list must still block the fetch.
    #[cfg(unix)]
    {
        let bin = Dir::new("partial-bin");
        let shim = bin.0.join("git");
        write_exec(
            &shim,
            b"#!/bin/sh\nunset GIT_NO_LAZY_FETCH\nexec \"$REAL_GIT\" \"$@\"\n",
        );
        let path = format!("{}:{}", bin.0.display(), std::env::var("PATH").unwrap());
        let out = command(BIN)
            .args(["delta", &format!("HEAD..{remote_only}"), "--json"])
            .current_dir(&c)
            .env("PATH", &path)
            .env("REAL_GIT", git_path())
            .env("GIT_CEILING_DIRECTORIES", &clone.0)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(3));
        assert_eq!(
            json(&out)["reason"],
            format!("unknown-revision: {remote_only}")
        );
        // The probe runs through the same wrapper: without the empty allow list it would
        // fetch the commit itself and fail this test on such a git.
        assert!(
            probe(shim.as_os_str(), &local, Some(path.as_ref())),
            "a local object is not found through the wrapper"
        );
        assert!(
            !probe(shim.as_os_str(), &remote_only, Some(path.as_ref())),
            "fetched when GIT_NO_LAZY_FETCH is ignored"
        );
    }
}

#[cfg(unix)]
#[test]
fn a_symlinked_manifest_is_unread() {
    let (d, base) = one_commit(
        "symlink",
        &[
            ("Cargo.toml", b"[dependencies]\nserde = \"1\"\n"),
            ("real.toml", b"[dependencies]\nserde = \"1\"\n"),
        ],
    );
    fs::remove_file(d.0.join("Cargo.toml")).unwrap();
    std::os::unix::fs::symlink("real.toml", d.0.join("Cargo.toml")).unwrap();
    let head = commit_all(&d.0, "link");
    let v = json(&alean(
        &d.0,
        &["delta", &format!("{base}..{head}"), "--json"],
    ));
    assert_eq!(v["dependencies"]["removed"], serde_json::json!([]));
    assert_eq!(
        v["dependencies"]["unread"],
        serde_json::json!([{ "path": "Cargo.toml", "reason": "symlink" }])
    );
}

#[test]
fn an_oversized_blob_is_too_large() {
    let big = vec![b'a'; 9 * 1024 * 1024];
    let (d, base) = one_commit("oversized", &[("big.rs", b"fn a() {}\n")]);
    write(&d.0, "big.rs", &big);
    let head = commit_all(&d.0, "big");
    let out = alean(&d.0, &["delta", &format!("{base}..{head}"), "--json"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        json(&out)["markers"]["unread"],
        serde_json::json!([{ "path": "big.rs", "reason": "too-large" }])
    );
}

#[cfg(unix)]
#[test]
fn a_code_file_that_becomes_a_symlink_has_unread_markers() {
    let (d, base) = one_commit(
        "symlink-code",
        &[
            ("a.rs", b"// ponytail: kept\nfn a() {}\n"),
            ("b.rs", b"fn b() {}\n"),
        ],
    );
    fs::remove_file(d.0.join("a.rs")).unwrap();
    std::os::unix::fs::symlink("b.rs", d.0.join("a.rs")).unwrap();
    let head = commit_all(&d.0, "link");
    let v = json(&alean(
        &d.0,
        &["delta", &format!("{base}..{head}"), "--json"],
    ));
    assert_eq!(v["markers"]["removed"], serde_json::json!([]));
    assert_eq!(
        v["markers"]["unread"],
        serde_json::json!([{ "path": "a.rs", "reason": "symlink" }])
    );
}

#[test]
fn no_graft_hint_and_no_message_search() {
    let (d, _) = one_commit("hints", &[("a.rs", b"fn a() {}\n")]);
    let out = alean(&d.0, &["delta", "HEAD..HEAD@{900}", "--json"]);
    assert_eq!(out.status.code(), Some(3));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!err.contains("graft"), "{err}");
    let out = alean(&d.0, &["delta", "HEAD..:/one", "--json"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("HEAD^{/text}"));
}

#[test]
fn a_partial_clone_with_missing_blobs_names_the_next_step() {
    let (origin, _) = one_commit("blobless-origin", &[("a.rs", b"fn a() {}\n")]);
    write(&origin.0, "a.rs", b"fn a() {}\nfn b() {}\n");
    commit_all(&origin.0, "two");
    git(&origin.0, &["config", "uploadpack.allowFilter", "true"]);
    let clone = Dir::new("blobless-clone");
    let url = format!("file://{}", origin.0.display());
    git(
        &clone.0,
        &[
            "clone",
            "-q",
            "--filter=blob:none",
            "--no-checkout",
            &url,
            "c",
        ],
    );
    let c = clone.0.join("c");
    let out = alean(&c, &["delta", "HEAD~1..HEAD", "--json"]);
    assert_eq!(out.status.code(), Some(3));
    assert!(
        json(&out)["reason"]
            .as_str()
            .unwrap()
            .starts_with("git-failed: "),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("partial clone"), "{err}");
    assert!(err.contains("diff --numstat"), "{err}");
}

#[test]
fn an_ambiguous_short_id_shows_git_s_candidates() {
    let (d, _) = one_commit("ambiguous", &[("a.rs", b"fn a() {}\n")]);
    // Enough objects that two share a four-digit prefix.
    let mut paths = Vec::new();
    for i in 0..600 {
        let p = d.0.join(format!("blob{i}"));
        fs::write(&p, format!("{i}\n")).unwrap();
        paths.push(p.display().to_string());
    }
    let out = command("git")
        .arg("-C")
        .arg(&d.0)
        .args(["hash-object", "-w"])
        .args(&paths)
        .output()
        .unwrap();
    let ids = String::from_utf8(out.stdout).unwrap();
    let mut seen = std::collections::HashSet::new();
    let prefix = ids
        .lines()
        .map(|l| l[..4].to_string())
        .find(|p| !seen.insert(p.clone()))
        .expect("two objects share a prefix");
    let out = alean(&d.0, &["delta", &format!("{prefix}..HEAD"), "--json"]);
    assert_eq!(out.status.code(), Some(3));
    assert_eq!(json(&out)["reason"], format!("unknown-revision: {prefix}"));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("is ambiguous"), "{err}");
}

#[test]
fn alternate_object_directories_from_the_environment_are_used() {
    let (src, base) = one_commit("alt-src", &[("a.rs", b"fn a() {}\n")]);
    write(&src.0, "a.rs", b"fn a() {}\nfn b() {}\n");
    let head = commit_all(&src.0, "two");
    let (user, _) = one_commit("alt-user", &[("x.rs", b"fn x() {}\n")]);
    // A relative entry, as seen from the directory alean runs in.
    let rel = format!(
        "../{}/.git/objects",
        src.0.file_name().unwrap().to_str().unwrap()
    );
    let out = command(BIN)
        .args(["delta", &format!("{base}..{head}"), "--json"])
        .current_dir(&user.0)
        .env("GIT_CEILING_DIRECTORIES", user.0.parent().unwrap())
        .env("GIT_ALTERNATE_OBJECT_DIRECTORIES", &rel)
        .env("PATH", git_only_path())
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert_eq!(json(&out)["totals"]["added"], 1);
}

#[test]
fn relative_alternates_are_resolved_from_the_work_tree_top() {
    let (src, base) = one_commit("alt-src2", &[("a.rs", b"fn a() {}\n")]);
    write(&src.0, "a.rs", b"fn a() {}\nfn b() {}\n");
    let head = commit_all(&src.0, "two");
    let (user, _) = one_commit("alt-user2", &[("sub/x.rs", b"fn x() {}\n")]);
    // Relative to the top of the work tree, as git reads it, while alean runs in `sub`.
    let rel = format!(
        "../{}/.git/objects",
        src.0.file_name().unwrap().to_str().unwrap()
    );
    let out = command(BIN)
        .args(["delta", &format!("{base}..{head}"), "--json"])
        .current_dir(user.0.join("sub"))
        .env("GIT_CEILING_DIRECTORIES", user.0.parent().unwrap())
        .env("GIT_ALTERNATE_OBJECT_DIRECTORIES", &rel)
        .env("PATH", git_only_path())
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
}

#[test]
fn quality_without_an_engine() {
    let (d, base, head) = fixture("quality");
    let range = format!("{base}..{head}");
    // Without --quality: not computed, and the command succeeds.
    let out = alean(&d.0, &["delta", &range, "--json"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(json(&out)["quality"]["reason"], "not-computed");
    // With --quality and no engine: unknown, exit 3, the rest of the delta still printed.
    let out = alean(&d.0, &["delta", &range, "--json", "--quality"]);
    assert_eq!(out.status.code(), Some(3));
    let v = json(&out);
    assert_eq!(v["status"], "known");
    assert_eq!(v["quality"]["status"], "unknown");
    assert_eq!(v["quality"]["reason"], "engine-missing");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("quality: engine-missing"), "{stderr}");
    // scripts/smoke.sh checks the install command, with a data directory outside the repository.
    assert!(stderr.contains("no verified ripwire"), "{stderr}");
    let table = alean(&d.0, &["delta", &range, "--quality"]);
    assert!(String::from_utf8_lossy(&table.stdout).contains("quality: unknown (engine-missing)"));
}

#[test]
fn quoted_alternates_with_a_colon_are_left_to_git() {
    let (src, base) = one_commit("alt:quoted", &[("a.rs", b"fn a() {}\n")]);
    write(&src.0, "a.rs", b"fn a() {}\nfn b() {}\n");
    let head = commit_all(&src.0, "two");
    let (user, _) = one_commit("alt-user3", &[("sub/x.rs", b"fn x() {}\n")]);
    let name = src.0.file_name().unwrap().to_str().unwrap();
    let abs = format!("\"{}/.git/objects\"", src.0.display());
    // Relative to the top of the work tree, while alean runs in `sub`.
    let rel = format!("\"../{name}/.git/objects\"");
    for entry in [abs, rel] {
        let out = command(BIN)
            .args(["delta", &format!("{base}..{head}"), "--json"])
            .current_dir(user.0.join("sub"))
            .env("GIT_CEILING_DIRECTORIES", user.0.parent().unwrap())
            .env("GIT_ALTERNATE_OBJECT_DIRECTORIES", &entry)
            .env("PATH", git_only_path())
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(0),
            "{entry}: {}",
            String::from_utf8_lossy(&out.stdout)
        );
        assert_eq!(json(&out)["totals"]["added"], 1, "{entry}");
    }
}

#[test]
fn message_search_dots_on_either_side_are_not_separators() {
    let (d, first) = one_commit("search-dots", &[("a.rs", b"one\n")]);
    write(&d.0, "a.rs", b"two\n");
    let second = commit_all(&d.0, "Parse text with main..HEAD a{b and a}..b in foo..bar");
    // Git's regex engines disagree on an unescaped opening brace.
    let range = lean_core::delta::parse_range("HEAD^{/a{b}..HEAD").unwrap();
    assert_eq!(range.base, "HEAD^{/a{b}");
    assert_eq!(range.head, "HEAD");
    let search = "HEAD^{/text with main..HEAD}";
    for (range, base, head) in [
        ("HEAD^{/Parse|[{]}..HEAD".into(), &second, &second),
        (r"HEAD^{/a\{b}..HEAD".into(), &second, &second),
        ("HEAD^{/a}..b}..HEAD".into(), &second, &second),
        ("HEAD^{/fo{2}..bar}..HEAD~1".into(), &second, &first),
        ("HEAD^{/text|[{]}..HEAD~1".into(), &second, &first),
        ("HEAD^{/main..HEAD|[{]}..HEAD~1".into(), &second, &first),
        ("HEAD~1..HEAD^{/[}]|main..HEAD}".into(), &first, &second),
        ("HEAD^{/[]{}]|main..HEAD}..HEAD~1".into(), &second, &first),
        (
            "HEAD^{/[[:digit:]{]|main..HEAD}..HEAD~1".into(),
            &second,
            &first,
        ),
        (format!("{search}..HEAD~1"), &second, &first),
        (format!("HEAD~1..{search}"), &first, &second),
        (format!("{search}..HEAD^{{/main...EAD}}"), &second, &second),
    ] {
        let out = alean(&d.0, &["delta", &range, "--json"]);
        assert!(out.status.success(), "{range}: {out:?}");
        let v = json(&out);
        assert_eq!(v["base"], base.as_str());
        assert_eq!(v["head"], head.as_str());
    }
    for range in [
        "a..b..c",
        "a...b",
        search,
        "HEAD^{/x..y}",
        "HEAD^{/x..y}..b..c",
        "A^{/x}..B^{/y}..C",
        "HEAD^{/[{]}..b..c",
        "HEAD^{/[{]}...b",
    ] {
        assert_eq!(alean(&d.0, &["delta", range]).status.code(), Some(2));
    }
}

#[cfg(target_os = "linux")]
#[test]
fn delta_refuses_a_non_utf8_root_before_using_a_lossy_path() {
    use std::os::unix::ffi::OsStrExt;
    let d = Dir::new("non-utf8");
    let root = d.0.join(std::ffi::OsStr::from_bytes(&[255]));
    fs::create_dir(&root).unwrap();
    git(&root, &["init", "-q"]);
    git(&root, &["commit", "--allow-empty", "-qm", "base"]);
    let out = alean(&root, &["delta", "HEAD..HEAD", "--json"]);
    assert_eq!(out.status.code(), Some(3), "{out:?}");
    let v = json(&out);
    assert_eq!(v["status"], "unknown");
    assert!(
        v["reason"]
            .as_str()
            .unwrap()
            .contains("non-UTF-8 repository path")
    );
}

#[test]
fn comments_compare_pinned_blobs_in_both_directions() {
    let first =
        b"// ponytail: cap at 10, add paging at 11\nconst TEXT: &str = \"ponytail: prose\";\n";
    let (d, _) = one_commit("comments", &[("fixture.rs", first)]);
    let extra = b"const SAMPLE: &str = \"// ponytail: example\";\nconst EMPTY: &str = \"/* ponytail: */\";\n";
    write(&d.0, "fixture.rs", &[&first[..], extra].concat());
    commit_all(&d.0, "examples");
    write(&d.0, "fixture.rs", b"// ponytail: uncommitted\n");
    for range in ["HEAD~1..HEAD", "HEAD..HEAD~1"] {
        let out = alean(&d.0, &["delta", range, "--comments", "--json"]);
        assert!(out.status.success(), "{out:?}");
        let v = json(&out);
        assert_eq!(v["markers"]["added"], serde_json::json!([]));
        assert_eq!(v["markers"]["removed"], serde_json::json!([]));
        assert_eq!(v["comments"]["unsupported_files"], serde_json::json!([]));
    }
    let plain = json(&alean(&d.0, &["delta", "HEAD~1..HEAD", "--json"]));
    assert_eq!(plain["markers"]["added"].as_array().unwrap().len(), 2);
    assert!(plain.get("comments").is_none());
}

#[test]
fn comments_report_fallback_paths_before_cancelling_marker_texts() {
    let (d, _) = one_commit(
        "fallback",
        &[
            ("old.md", b"# ponytail: kept\n"),
            ("same.py", b"# ponytail: kept\n"),
        ],
    );
    fs::rename(d.0.join("old.md"), d.0.join("new.txt")).unwrap();
    write(&d.0, "same.py", b"pass\n# ponytail: kept\n");
    write(
        &d.0,
        "src.rs",
        b"const E: &str = \"# ponytail: lit\"; // ponytail: real\n",
    );
    commit_all(&d.0, "renamed and moved");
    let out = alean(&d.0, &["delta", "HEAD~1..HEAD", "--comments", "--json"]);
    assert!(out.status.success(), "{out:?}");
    let v = json(&out);
    assert_eq!(
        v["comments"]["unsupported_files"],
        serde_json::json!(["new.txt", "old.md"])
    );
    assert_eq!(
        v["markers"]["added"],
        serde_json::json!([{"path":"src.rs","line":1,"text":"real"}])
    );
    assert_eq!(v["markers"]["removed"], serde_json::json!([]));
}

#[test]
fn worktree_is_read_only_for_delta_and_both_contexts() {
    // Include the index, refs, object store and ignored paths, not just git status.
    fn snapshot(root: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
        let mut result = std::collections::BTreeMap::new();
        for entry in fs::read_dir(root).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if entry.file_type().unwrap().is_dir() {
                result.extend(snapshot(&path));
            } else if entry.file_type().unwrap().is_symlink() {
                result.insert(
                    path.clone(),
                    fs::read_link(path)
                        .unwrap()
                        .into_os_string()
                        .into_encoded_bytes(),
                );
            } else {
                result.insert(path.clone(), fs::read(path).unwrap());
            }
        }
        result
    }
    let d = Dir::new("disk");
    let r = &d.0;
    git(r, &["init", "-q"]);
    write(r, ".gitignore", b"ignored.rs\n");
    write(r, "old.rs", RENAMED.as_bytes());
    write(r, "removed.rs", b"fn gone() {}\n");
    write(r, "edit.rs", b"// ponytail: before\n");
    git(r, &["add", "."]);
    git(r, &["commit", "-qm", "base"]);
    let base = git(r, &["rev-parse", "HEAD"]);
    git(r, &["mv", "old.rs", "new name.rs"]);
    fs::remove_file(r.join("removed.rs")).unwrap();
    write(r, "staged.rs", b"fn stage() {}\n");
    write(r, "edit.rs", b"// ponytail: staged\n");
    git(r, &["add", "edit.rs", "staged.rs"]);
    write(r, "edit.rs", b"// ponytail: disk\n");
    write(r, "ignored.rs", b"// ponytail: ignored\n");
    write(r, "새 파일\n.rs", b"// ponytail: new\n");
    write(r, "package.json", br#"{"dependencies":{"example":"1"}}"#);
    std::os::unix::fs::symlink("ignored.rs", r.join("link.rs")).unwrap();
    let before = snapshot(r);
    let out = alean(r, &["delta", &base, "--worktree", "--json"]);
    let v = json(&out);
    assert!(out.status.success(), "{v}");
    assert_eq!(v["worktree"], true);
    assert_eq!(v["head"], "WORKTREE");
    assert_eq!(v["base"], base);
    assert_eq!(v["quality"]["reason"], "not-computed");
    let files = v["files"].as_array().unwrap();
    assert_eq!(files.len(), 7, "{v}");
    for (path, change) in [
        ("edit.rs", "modified"),
        ("new name.rs", "renamed"),
        ("removed.rs", "deleted"),
        ("staged.rs", "added"),
        ("새 파일\n.rs", "added"),
        ("package.json", "added"),
        ("link.rs", "added"),
    ] {
        assert!(
            files
                .iter()
                .any(|f| f["path"] == path && f["change"] == change),
            "{v}"
        );
    }
    assert_eq!(v["dependencies"]["added"][0]["name"], "example");
    assert_eq!(v["markers"]["added"][0]["text"], "disk");
    assert_eq!(v["markers"]["added"][1]["text"], "new");
    assert_eq!(v["markers"]["removed"][0]["text"], "before");
    assert!(snapshot(r) == before);
    for args in [
        &["facts", "pr-context", "HEAD"][..],
        &["facts", "pr-context", "HEAD", "--changed-lines"],
    ] {
        let out = alean(r, args);
        assert!(out.status.success(), "{out:?}");
        assert!(snapshot(r) == before, "{args:?}");
    }
    let bad = alean(r, &["delta", "HEAD", "--worktree", "--quality"]);
    assert_eq!(bad.status.code(), Some(2));
    let reason = String::from_utf8_lossy(&bad.stderr);
    assert!(reason.contains("--worktree") && reason.contains("--quality"));
    assert_eq!(
        alean(r, &["delta", "HEAD..HEAD", "--worktree"])
            .status
            .code(),
        Some(2)
    );
    assert!(
        json(&alean(r, &["delta", "HEAD..HEAD", "--json"]))
            .get("worktree")
            .is_none()
    );
}

fn disk_repo(name: &str) -> Dir {
    let d = Dir::new(name);
    git(&d.0, &["init", "-q"]);
    write(&d.0, "a.rs", b"fn a() {}\nfn b() {}\n");
    git(&d.0, &["add", "."]);
    git(&d.0, &["commit", "-qm", "base"]);
    d
}

fn disk_answers(d: &Dir, env: &[(&str, &Path)]) -> [serde_json::Value; 3] {
    [
        &["delta", "HEAD", "--worktree", "--json"][..],
        &["facts", "pr-context", "HEAD"],
        &["facts", "pr-context", "HEAD", "--changed-lines"],
    ]
    .map(|args| {
        let out = alean_env(&d.0, args, env);
        let v = json(&out);
        assert!(out.status.success(), "{args:?}: {v}");
        v
    })
}

fn assert_clean(d: &Dir) {
    assert_eq!(git(&d.0, &["status", "--porcelain"]), "");
    let [delta, plain, lines] = disk_answers(d, &[]);
    assert_eq!(delta["files"], serde_json::json!([]));
    for v in [plain, lines] {
        assert_eq!(v["symbols"], serde_json::json!([]));
    }
}

#[test]
fn disk_respects_checkout_conversions() {
    for mode in ["attributes", "autocrlf", "input", "filter"] {
        let d = disk_repo(mode);
        let r = &d.0;
        match mode {
            "attributes" => write(r, ".gitattributes", b"*.rs text eol=crlf\n"),
            "autocrlf" | "input" => {
                let value = if mode == "input" { "input" } else { "true" };
                git(r, &["config", "core.autocrlf", value]);
            }
            _ => {
                write(r, ".gitattributes", b"*.rs filter=example\n");
                git(r, &["config", "filter.example.clean", "sed s/expanded/a/"]);
                git(r, &["config", "filter.example.smudge", "sed s/a/expanded/"]);
            }
        }
        git(r, &["add", "."]);
        git(r, &["commit", "--allow-empty", "-qm", "conversion"]);
        fs::remove_file(r.join("a.rs")).unwrap();
        // Do not override the repository's autocrlf setting for checkout or status.
        let run = |args: &[&str]| {
            let out = command("git").current_dir(r).args(args).output().unwrap();
            assert!(out.status.success(), "{out:?}");
            out.stdout
        };
        run(&["checkout", "--", "a.rs"]);
        assert!(run(&["status", "--porcelain"]).is_empty());
        let [delta, plain, lines] = disk_answers(&d, &[]);
        assert_eq!(delta["files"], serde_json::json!([]), "{mode}");
        assert_eq!(plain["symbols"], serde_json::json!([]));
        assert_eq!(lines["symbols"], serde_json::json!([]));
        if mode == "filter" {
            // Change ctime without changing the content or executable bit.
            use std::os::unix::fs::PermissionsExt;
            git(r, &["config", "core.trustctime", "false"]);
            fs::set_permissions(r.join("a.rs"), fs::Permissions::from_mode(0o600)).unwrap();
            assert_clean(&d);
            // Minimal stat comparison ignores inode changes with the same
            // size and mtime. Keep trustctime off across this replacement.
            git(r, &["config", "core.checkStat", "minimal"]);
            let path = r.join("a.rs");
            let mtime = fs::metadata(&path).unwrap().modified().unwrap();
            let copy = r.join("copy");
            fs::copy(&path, &copy).unwrap();
            fs::File::open(&copy).unwrap().set_modified(mtime).unwrap();
            fs::rename(copy, path).unwrap();
            assert_clean(&d);
            // Change only the timestamp. Even a clean status must not refresh
            // the index here, or it would conceal the stat mismatch.
            let path = r.join("a.rs");
            let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
            fs::File::open(&path).unwrap().set_modified(old).unwrap();
            let index = fs::read(r.join(".git/index")).unwrap();
            assert!(run(&["--no-optional-locks", "status", "--porcelain"]).is_empty());
            assert_eq!(fs::read(r.join(".git/index")).unwrap(), index);
            let uncertain = || {
                let index = fs::read(r.join(".git/index")).unwrap();
                git(r, &["config", "filter.example.clean", "touch ran; cat"]);
                for args in [
                    &["delta", "HEAD", "--worktree", "--json"][..],
                    &["facts", "pr-context", "HEAD"],
                    &["facts", "pr-context", "HEAD", "--changed-lines"],
                ] {
                    let out = alean(r, args);
                    let v = json(&out);
                    assert_eq!(out.status.code(), Some(3), "{args:?}: {v}");
                    assert_eq!(v["status"], "unknown");
                    let reason = v["reason"].as_str().unwrap();
                    for expected in [r#"filtered file "a.rs""#, "git status", "git add"] {
                        assert!(reason.contains(expected), "{reason}");
                    }
                    assert!(v.get("symbols").is_none());
                    if args[0] == "delta" {
                        assert_eq!(v["files"], serde_json::json!([]));
                    }
                }
                assert_eq!(fs::read(r.join(".git/index")).unwrap(), index);
                assert!(!r.join("ran").exists());
                git(r, &["config", "filter.example.clean", "sed s/expanded/a/"]);
            };
            uncertain();
            // Normal status refreshes the unchanged entry. The reader never does.
            assert_clean(&d);
            write(r, "a.rs", b"fn expanded() {}\nfn changed() {}\n");
            uncertain();
            run(&["add", "--", "a.rs"]);
            let [delta, plain, lines] = disk_answers(&d, &[]);
            assert_eq!(delta["files"][0]["added"], 1);
            assert_eq!(plain["symbols"][0]["name"], "a");
            assert_eq!(lines["symbols"].as_array().unwrap().len(), 1);
            assert_eq!(lines["symbols"][0]["name"], "changed");
            fs::remove_file(path).unwrap();
            let [delta, _, _] = disk_answers(&d, &[]);
            assert_eq!(delta["files"][0]["change"], "deleted");
            assert!(!r.join("ran").exists());
        } else {
            let eol = if mode == "input" { "\r\n" } else { "\n" };
            write(
                r,
                "a.rs",
                format!("fn a() {{}}{eol}fn changed() {{}}{eol}").as_bytes(),
            );
            write(r, "new.rs", format!("fn fresh() {{}}{eol}").as_bytes());
            assert_eq!(run(&["status", "--porcelain"]), b" M a.rs\n?? new.rs\n");
            let [delta, plain, lines] = disk_answers(&d, &[]);
            assert_eq!(delta["files"][0]["added"], 1, "{mode}");
            assert_eq!(delta["files"][0]["removed"], 1);
            assert_eq!(delta["files"][1]["added"], 1);
            assert_eq!(plain["symbols"].as_array().unwrap().len(), 3);
            assert_eq!(lines["symbols"].as_array().unwrap().len(), 2);
            assert_eq!(lines["symbols"][0]["name"], "changed");
            assert_eq!(lines["symbols"][1]["name"], "fresh");
        }
    }
}

#[test]
fn changed_lines_keeps_long_filter_diagnostic_on_stderr() {
    let d = disk_repo("long-filter");
    let name = format!("{} name\n.rs", "x".repeat(160));
    write(&d.0, ".gitattributes", b"*.rs filter=example\n");
    write(&d.0, &name, b"fn old() {}\n");
    git(&d.0, &["add", "."]);
    git(&d.0, &["commit", "-qm", "long path"]);
    write(&d.0, &name, b"fn changed() {}\n");
    let out = alean(&d.0, &["facts", "pr-context", "HEAD", "--changed-lines"]);
    assert_eq!(out.status.code(), Some(3));
    assert!(json(&out)["reason"].as_str().unwrap().len() <= 256);
    let note = String::from_utf8(out.stderr).unwrap();
    assert!(note.contains(&format!("{name:?}")), "{note}");
    assert!(note.contains("git status") && note.contains("git add"));
}

#[test]
fn disk_respects_plain_file_symlink_checkout() {
    let d = disk_repo("plain-link");
    let r = &d.0;
    std::os::unix::fs::symlink("a.rs", r.join("link.rs")).unwrap();
    git(r, &["add", "link.rs"]);
    git(r, &["commit", "-qm", "link"]);
    git(r, &["config", "core.symlinks", "false"]);
    fs::remove_file(r.join("link.rs")).unwrap();
    git(r, &["checkout", "--", "link.rs"]);
    assert!(r.join("link.rs").is_file() && !r.join("link.rs").is_symlink());
    assert_clean(&d);
    write(r, "link.rs", b"fn not_source() {}\n");
    assert_eq!(git(r, &["status", "--porcelain"]), "M link.rs");
    let [delta, plain, lines] = disk_answers(&d, &[]);
    assert_eq!(delta["files"][0]["change"], "modified");
    for v in [plain, lines] {
        assert_eq!(v["symbols"], serde_json::json!([]));
        assert_eq!(v["skipped"]["unsupported_kind"], 1);
    }
}

#[test]
fn disk_respects_repository_filemode() {
    use std::os::unix::fs::PermissionsExt;
    let d = disk_repo("filemode");
    let path = d.0.join("a.rs");
    git(&d.0, &["config", "core.fileMode", "false"]);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    assert_clean(&d);

    git(&d.0, &["config", "core.fileMode", "true"]);
    assert_eq!(git(&d.0, &["status", "--porcelain"]), "M a.rs");
    let [delta, plain, lines] = disk_answers(&d, &[]);
    assert_eq!(delta["files"][0]["change"], "modified");
    assert_eq!(delta["files"][0]["added"], 0);
    assert_eq!(plain["symbols"].as_array().unwrap().len(), 2);
    assert_eq!(lines["symbols"], serde_json::json!([]));

    git(&d.0, &["add", "a.rs"]);
    git(&d.0, &["commit", "-qm", "executable"]);
    git(&d.0, &["config", "core.fileMode", "false"]);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    assert_clean(&d);

    // Reverting only the staged text on disk must recover the executable
    // HEAD entry even though the filesystem mode says non-executable.
    write(&d.0, "a.rs", b"fn staged() {}\n");
    git(&d.0, &["add", "a.rs"]);
    write(&d.0, "a.rs", b"fn a() {}\nfn b() {}\n");
    assert_eq!(git(&d.0, &["status", "--porcelain"]), "MM a.rs");
    let [delta, plain, lines] = disk_answers(&d, &[]);
    assert_eq!(delta["files"], serde_json::json!([]));
    for v in [plain, lines] {
        assert_eq!(v["symbols"], serde_json::json!([]));
    }
    write(&d.0, "a.rs", b"fn changed() {}\nfn b() {}\n");
    let [delta, plain, lines] = disk_answers(&d, &[]);
    assert_eq!(delta["files"][0]["added"], 1);
    assert_eq!(plain["symbols"].as_array().unwrap().len(), 2);
    assert_eq!(lines["symbols"][0]["name"], "changed");
}

#[test]
fn disk_respects_sparse_and_index_flags() {
    let d = disk_repo("sparse");
    let r = &d.0;
    write(r, "outside/x.rs", b"fn outside() {}\n");
    write(r, "inside/y.rs", b"fn inside() {}\n");
    git(r, &["add", "."]);
    git(r, &["commit", "-qm", "dirs"]);
    git(r, &["sparse-checkout", "set", "--cone", "inside"]);
    assert!(!r.join("outside/x.rs").exists());
    assert_clean(&d);
    git(r, &["sparse-checkout", "disable"]);
    git(r, &["update-index", "--skip-worktree", "outside/x.rs"]);
    git(r, &["update-index", "--assume-unchanged", "a.rs"]);
    write(r, "a.rs", b"fn assumed() {}\n");
    write(r, "outside/x.rs", b"fn skipped() {}\n");
    assert_clean(&d);
}

#[test]
fn disk_skips_nested_repositories() {
    let d = disk_repo("nested");
    git(&d.0, &["init", "-q", "sub"]);
    git(&d.0, &["worktree", "add", "-q", "--detach", "linked"]);
    write(&d.0, "local.rs", b"fn local() {}\n");
    assert_eq!(
        git(&d.0, &["status", "--porcelain"]),
        "?? linked/\n?? local.rs\n?? sub/"
    );
    let [delta, plain, lines] = disk_answers(&d, &[]);
    assert_eq!(delta["files"].as_array().unwrap().len(), 1);
    for v in [plain, lines] {
        assert_eq!(v["symbols"][0]["name"], "local");
        assert_eq!(v["skipped"]["unsupported_kind"], 2);
    }
}

#[test]
fn disk_file_replaced_by_directory() {
    let d = disk_repo("directory");
    fs::remove_file(d.0.join("a.rs")).unwrap();
    write(&d.0, "a.rs/d.rs", b"fn fresh() {}\n");
    assert_eq!(
        git(&d.0, &["status", "--porcelain", "-uall"]),
        "D a.rs\n?? a.rs/d.rs"
    );
    let [delta, plain, lines] = disk_answers(&d, &[]);
    assert_eq!(delta["files"][0]["change"], "deleted");
    assert_eq!(delta["files"][1]["change"], "added");
    for v in [plain, lines] {
        assert_eq!(v["symbols"][0]["path"], "a.rs/d.rs");
    }
}

#[test]
fn disk_global_ignore_only() {
    let d = disk_repo("global-ignore");
    let home = Dir::new("ignore-home");
    let config = home.0.join("global");
    write(&home.0, "ignore", b"settings.rs\n");
    fs::write(
        &config,
        "[core]\nexcludesFile = ~/ignore\nfsmonitor = touch ran\n",
    )
    .unwrap();
    write(&d.0, "settings.rs", b"fn hidden() {}\n");
    write(&d.0, "local.rs", b"fn local() {}\n");
    let out = command("git")
        .current_dir(&d.0)
        .env("HOME", &home.0)
        .env("GIT_CONFIG_GLOBAL", &config)
        .args(["-c", "core.fsmonitor=false", "status", "--porcelain"])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(out.stdout, b"?? local.rs\n");
    let [delta, plain, lines] =
        disk_answers(&d, &[("HOME", &home.0), ("GIT_CONFIG_GLOBAL", &config)]);
    assert!(!d.0.join("ran").exists());
    assert_eq!(delta["files"].as_array().unwrap().len(), 1);
    for v in [plain, lines] {
        assert_eq!(v["symbols"].as_array().unwrap().len(), 1);
        assert_eq!(v["symbols"][0]["name"], "local");
    }
}

#[test]
fn disk_excludes_only_its_own_scratch_directory() {
    let d = disk_repo("scratch");
    write(&d.0, "temp/alean-delta-real/a.rs", b"fn real() {}\n");
    let tmp = d.0.join("temp");
    let [delta, plain, lines] = disk_answers(&d, &[("TMPDIR", &tmp)]);
    assert_eq!(delta["files"].as_array().unwrap().len(), 1, "{delta}");
    assert_eq!(delta["files"][0]["path"], "temp/alean-delta-real/a.rs");
    for v in [plain, lines] {
        assert_eq!(v["skipped"]["unsupported_kind"], 0);
        assert_eq!(v["skipped"]["unsupported_language"], 0);
        assert_eq!(v["symbols"][0]["name"], "real");
    }
    assert_eq!(fs::read_dir(tmp).unwrap().count(), 1);
}

#[test]
fn disk_ignore_precedence_and_pinned_isolation() {
    let d = disk_repo("ignore-precedence");
    let home = Dir::new("ignore-precedence-home");
    let xdg = home.0.join("xdg");
    let global = home.0.join("global");
    let system = home.0.join("system");
    write(&home.0, ".config/git/ignore", b"home.rs\n");
    write(&xdg, "git/ignore", b"xdg.rs\n");
    write(&home.0, "global-ignore", b"global.rs\n");
    write(&home.0, "repo-ignore", b"repo.rs\n");
    fs::write(&system, "[core]\nexcludesFile = ~/global-ignore\n").unwrap();
    for name in ["home.rs", "xdg.rs", "global.rs", "repo.rs"] {
        write(&d.0, name, b"fn entry() {}\n");
    }
    let check = |xdg: &Path, omitted: &str| {
        let env = [
            ("HOME", home.0.as_path()),
            ("XDG_CONFIG_HOME", xdg),
            ("GIT_CONFIG_GLOBAL", &global),
            ("GIT_CONFIG_SYSTEM", &system),
        ];
        let [delta, plain, lines] = disk_answers(&d, &env);
        for rows in [&delta["files"], &plain["symbols"], &lines["symbols"]] {
            let rows = rows.as_array().unwrap();
            assert_eq!(rows.len(), 3, "{rows:?}");
            assert!(rows.iter().all(|r| r["path"] != omitted), "{rows:?}");
        }
    };
    check(Path::new(""), "home.rs");
    check(&xdg, "xdg.rs");
    fs::write(&global, "[core]\nexcludesFile = ~/global-ignore\n").unwrap();
    check(&xdg, "global.rs");
    git(&d.0, &["config", "core.excludesFile", "~/repo-ignore"]);
    check(&xdg, "repo.rs");

    // A broken user config makes an accidental global lookup observable.
    fs::write(&global, "[invalid").unwrap();
    for args in [
        &["delta", "HEAD..HEAD", "--json"][..],
        &["facts", "pr-context", "HEAD", "--rev", "HEAD"],
        &[
            "facts",
            "pr-context",
            "HEAD",
            "--rev",
            "HEAD",
            "--changed-lines",
        ],
    ] {
        let original = alean(&d.0, args);
        let out = alean_env(&d.0, args, &[("GIT_CONFIG_GLOBAL", &global)]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(out.stdout, original.stdout);
    }
}

#[test]
fn static_go_and_swift_dependencies_compare_identities_on_both_sides() {
    let (d, base) = one_commit("static-packages", &[
        ("go.mod", b"module demo\nrequire (\nexample.org/old v1.0.0\nexample.org/kept v1.0.0\n)\n"),
        ("app/Package.swift", br#"import PackageDescription
let package = Package(name: "A", dependencies: [.package(path: "../Old"), .package(url: "https://example.org/kept", from: "1.0.0")])"#)
    ]);
    write(&d.0,"go.mod",b"module demo\nrequire example.org/new v1.0.0 // indirect\nrequire example.org/kept v1.1.0\n");
    write(&d.0,"app/Package.swift",br#"let package = Package(name: "A", dependencies: [.package(path: "../New"), .package(url: "https://example.org/kept", from: "1.1.0")])"#);
    let head = commit_all(&d.0, "update modules");
    let v = json(&alean(
        &d.0,
        &["delta", &format!("{base}..{head}"), "--json"],
    ));
    assert_eq!(
        v["dependencies"],
        serde_json::json!({
            "added":[{"manifest":"app/Package.swift","name":"../New"},{"manifest":"go.mod","name":"example.org/new"}],
            "removed":[{"manifest":"app/Package.swift","name":"../Old"},{"manifest":"go.mod","name":"example.org/old"}],
            "unread":[]
        })
    );
}

#[test]
fn sql_compares_declarations_without_leaking_statement_text() {
    let (d, base) = one_commit(
        "schema",
        &[
            (
                "up.sql",
                b"CREATE TABLE jobs(id INT);\nDROP VIEW v;\nDROP VIEW v;\n",
            ),
            ("mixed.sql", b"UPDATE seeds SET code = 1;\nCREATE VIEW old_v AS SELECT 1;\nDROP TABLE gone;\nDROP TABLE gone;"),
            ("unsafe.sql", b"DROP TABLE old;"),
        ],
    );
    write(&d.0, "up.sql", b"-- DROP TABLE hidden;\nCREATE TABLE jobs(id TEXT DEFAULT 'sql_fixture_literal; value');\nDROP VIEW v;\nCREATE UNIQUE INDEX ids ON jobs(id);");
    write(
        &d.0,
        "mixed.sql",
        b"DROP TABLE gone;\nINSERT INTO seeds(code) VALUES ('sql_fixture_literal; DROP TABLE fake;');\n-- DROP TABLE fake;\nDELETE FROM seeds WHERE code=2;\nCREATE TABLE ready(id int);",
    );
    write(&d.0, "unsupported.sql", b"INSERT INTO seeds VALUES (3);");
    write(
        &d.0,
        "unsafe.sql",
        b"CREATE TABLE leaked(i int); INSERT INTO seeds VALUES ('cut; DROP TABLE fake;",
    );

    let check = |out: Output| {
        assert!(out.status.success(), "{out:?}");
        assert!(!String::from_utf8_lossy(&out.stdout).contains("sql_fixture_literal"));
        let v = json(&out);
        let sql = &v["sql"];
        assert_eq!(
            sql["added"],
            serde_json::json!([
                {"operation":"create","kind":"table","name":"ready","path":"mixed.sql","line":5},
                {"operation":"create","kind":"table","name":"jobs","path":"up.sql","line":2},
                {"operation":"create","kind":"index","name":"ids","path":"up.sql","line":4}
            ])
        );
        assert_eq!(
            sql["removed"],
            serde_json::json!([
                {"operation":"create","kind":"view","name":"old_v","path":"mixed.sql","line":2},
                {"operation":"drop","kind":"table","name":"gone","path":"mixed.sql","line":4},
                {"operation":"create","kind":"table","name":"jobs","path":"up.sql","line":1},
                {"operation":"drop","kind":"view","name":"v","path":"up.sql","line":3}
            ])
        );
        assert_eq!(
            sql["unread"],
            serde_json::json!([
                {"path":"mixed.sql","reason":"partial-sql"},
                {"path":"unsafe.sql","reason":"unsupported-sql"},
                {"path":"unsupported.sql","reason":"unsupported-sql"}
            ])
        );
    };
    check(alean(&d.0, &["delta", &base, "--worktree", "--json"]));
    let head = commit_all(&d.0, "edit migrations");
    let range = format!("{base}..{head}");
    check(alean(&d.0, &["delta", &range, "--json"]));
    let table = String::from_utf8(alean(&d.0, &["delta", &range]).stdout).unwrap();
    assert!(!table.contains("sql_fixture_literal"));
    assert!(table.contains("SQL added create index ids in up.sql:4"));
    assert!(table.contains("SQL added create table ready in mixed.sql:5"));
    assert!(table.contains("SQL partially read mixed.sql (partial-sql)"));
    assert!(table.contains("SQL not read unsupported.sql (unsupported-sql)"));
}
