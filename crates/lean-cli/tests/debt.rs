//! End-to-end tests of `alean debt` on a fixture repository built at test time.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

mod common;
use common::{command, git_only_path};

const BIN: &str = env!("CARGO_BIN_EXE_alean");

/// A fresh directory for one test, removed again when dropped.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let p = std::env::temp_dir().join(format!("alean-debt-{}-{name}", std::process::id()));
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

fn git(dir: &Path, args: &[&str]) {
    let st = command("git")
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
        .status()
        .unwrap();
    assert!(st.success(), "git {args:?}");
}

const LEADERS_RS: &str = "\
// ponytail: line comment, see #12
/* ponytail: block comment */
/// ponytail: doc comment
/**
 * ponytail: star line
 * continued on the star line
 */
// ponytail: a multi-line marker
// that goes on here
// and here
fn f() {}
// ponytail:
/** What it does. ponytail: later in a comment */
// see `ponytail:` in backticks
let s = \"ponytail: in a string\";
// ponytail: first ponytail: second on one line
let t = 1; // the word in prose ponytail: also later
// todo-lean: another word
/* ponytail: */ fn g() {}
/* closed */ ponytail: after a closed comment
// ponytail: ceiling
// the `ponytail:` word is a mention inside the text
// upgrade in #34
/**
 * ponytail:
 **/
let x: /* T */ u8 = 1; // cached. ponytail: no eviction
";

const NOTES_MD: &str = "\
# Notes

The ponytail: word in prose.
/** What it does. ponytail: not a marker in Markdown */
<!-- ponytail: html comment in Markdown -->
";

fn fixture(name: &str) -> Dir {
    let d = Dir::new(name);
    let r = &d.0;
    fs::create_dir_all(r.join("src")).unwrap();
    fs::write(r.join("src/leaders.rs"), LEADERS_RS).unwrap();
    fs::write(
        r.join("run.sh"),
        "#!/bin/sh\n# ponytail: hash, acme/tool#3\n",
    )
    .unwrap();
    fs::write(r.join("q.sql"), "-- ponytail: dash comment\nSELECT 1;\n").unwrap();
    fs::write(r.join("page.html"), "<!-- ponytail: html comment -->\n").unwrap();
    fs::write(r.join("notes.md"), NOTES_MD).unwrap();
    fs::write(r.join("data.json"), "{\"k\": \"ponytail: in json\"}\n").unwrap();
    fs::write(r.join("blob.dat"), b"\0\x01// ponytail: binary\n").unwrap();
    let mut big = b"// ponytail: too large\n".to_vec();
    big.resize(8 * 1024 * 1024 + 1, b'x');
    fs::write(r.join("big.txt"), big).unwrap();
    git(r, &["init", "-q"]);
    git(r, &["add", "."]);
    git(r, &["commit", "-q", "-m", "fixture"]);
    fs::write(r.join("untracked.rs"), "// ponytail: untracked\n").unwrap();
    d
}

fn alean(dir: &Path, args: &[&str]) -> Output {
    command(BIN)
        .args(args)
        .current_dir(dir)
        .env("PATH", git_only_path())
        .env("GIT_CEILING_DIRECTORIES", dir.parent().unwrap())
        .output()
        .unwrap()
}

fn normalized(out: &Output, root: &Path) -> String {
    let s = String::from_utf8(out.stdout.clone()).unwrap();
    let v: serde_json::Value = serde_json::from_str(&s).unwrap();
    let head = v["head"].as_str().unwrap().to_string();
    s.replace(root.to_str().unwrap(), "<root>")
        .replace(&head, "<head>")
}

#[test]
fn json_matches_the_expected_fixture_and_is_stable() {
    let d = fixture("json");
    let a = alean(&d.0, &["debt", "--json"]);
    let b = alean(&d.0, &["debt", "--json"]);
    assert_eq!(a.status.code(), Some(0));
    assert_eq!(a.stdout, b.stdout, "two runs differ");
    let expected = include_str!("fixtures/debt.json");
    assert_eq!(normalized(&a, &d.0), expected);
}

#[test]
fn another_marker_word() {
    let d = fixture("word");
    let out = alean(&d.0, &["debt", "--json", "--marker", "todo-lean"]);
    assert_eq!(out.status.code(), Some(0));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["marker"], "todo-lean");
    assert_eq!(v["totals"]["markers"], 1);
    assert_eq!(v["markers"][0]["text"], "another word");
}

#[test]
fn exit_codes() {
    let d = fixture("exit");
    assert_eq!(alean(&d.0, &["debt"]).status.code(), Some(0));
    assert_eq!(
        alean(&d.0, &["debt", "--fail-on", "empty"]).status.code(),
        Some(1)
    );
    assert_eq!(
        alean(&d.0, &["debt", "--marker", "a:b"]).status.code(),
        Some(2)
    );
    assert_eq!(alean(&d.0, &["debt", "--bogus"]).status.code(), Some(2));
    let outside = Dir::new("outside");
    let out = alean(&outside.0, &["debt", "--json"]);
    assert_eq!(out.status.code(), Some(3));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["status"], "unknown");
    assert_eq!(v["reason"], "not-a-git-work-tree");
}

#[test]
fn fail_on_empty_passes_without_empty_markers() {
    let d = Dir::new("noempty");
    fs::write(d.0.join("a.rs"), "// ponytail: has text\n").unwrap();
    git(&d.0, &["init", "-q"]);
    git(&d.0, &["add", "."]);
    assert_eq!(
        alean(&d.0, &["debt", "--fail-on", "empty"]).status.code(),
        Some(0)
    );
}

#[test]
fn age_comes_from_blame() {
    let d = fixture("age");
    let out = alean(&d.0, &["debt", "--json", "--age"]);
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let head = v["head"].as_str().unwrap();
    for m in v["markers"].as_array().unwrap() {
        assert_eq!(m["age"]["commit"], head, "{m}");
        assert!(m["age"]["days"].as_u64().unwrap() >= 300);
    }
    fs::write(d.0.join("run.sh"), "# ponytail: uncommitted\n").unwrap();
    let out = alean(&d.0, &["debt", "--json", "--age"]);
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let m = v["markers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["path"] == "run.sh")
        .unwrap();
    assert!(m.get("age").is_none(), "{m}");
    let unknown = v["age_unknown"].as_array().unwrap();
    assert_eq!(unknown.len(), 1);
    assert_eq!(unknown[0]["path"], "run.sh");
    assert_eq!(unknown[0]["reason"], "uncommitted");
}

#[test]
fn table_lists_markers_and_totals() {
    let d = fixture("table");
    let out = alean(&d.0, &["debt"]);
    let s = String::from_utf8(out.stdout).unwrap();
    assert!(s.contains("src/leaders.rs:12  (empty)"), "{s}");
    assert!(s.contains("skipped big.txt  (too-large)"), "{s}");
    assert!(s.ends_with("mentions, 6 files, 2 skipped\n"), "{s}");
}

#[test]
fn version_runs_the_binary() {
    let out = command(BIN).arg("version").output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        format!("alean {}\n", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn blame_failure_names_the_marker_lines() {
    let d = Dir::new("blamefail");
    fs::write(
        d.0.join("a.rs"),
        "x\ny\n// ponytail: one\nz\n// ponytail: two\n",
    )
    .unwrap();
    git(&d.0, &["init", "-q"]);
    git(&d.0, &["add", "."]);
    git(&d.0, &["commit", "-q", "-m", "a"]);
    git(&d.0, &["config", "blame.ignoreRevsFile", "/nonexistent"]);
    let out = alean(&d.0, &["debt", "--json", "--age"]);
    assert_eq!(out.status.code(), Some(0));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let unknown = v["age_unknown"].as_array().unwrap();
    let lines: Vec<u64> = unknown
        .iter()
        .map(|a| a["line"].as_u64().unwrap())
        .collect();
    assert_eq!(lines, vec![3, 5]);
    assert!(
        unknown
            .iter()
            .all(|a| a["reason"].as_str().unwrap().starts_with("blame-failed"))
    );
    assert!(String::from_utf8_lossy(&out.stderr).contains("no age for a.rs:3"));
}

#[test]
fn localized_git_still_reports_not_a_work_tree() {
    let outside = Dir::new("locale");
    let out = command(BIN)
        .args(["debt", "--json"])
        .current_dir(&outside.0)
        .env("PATH", git_only_path())
        .env("GIT_CEILING_DIRECTORIES", outside.0.parent().unwrap())
        .env("LC_ALL", "de_DE.UTF-8")
        .env("LANG", "de_DE.UTF-8")
        .output()
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["reason"], "not-a-git-work-tree");
}

#[test]
fn doc_comment_after_an_empty_marker_is_not_its_text() {
    let d = Dir::new("docform");
    fs::write(
        d.0.join("a.rs"),
        "// ponytail:\n/// Returns the cache, see #9\nfn f() {}\n",
    )
    .unwrap();
    git(&d.0, &["init", "-q"]);
    git(&d.0, &["add", "."]);
    let out = alean(&d.0, &["debt", "--json", "--fail-on", "empty"]);
    assert_eq!(out.status.code(), Some(1));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["markers"][0]["text"], "");
    assert_eq!(v["markers"][0]["issues"], serde_json::json!([]));
}

#[test]
fn shallow_boundary_holds_with_show_root() {
    let d = Dir::new("shallow");
    let src = d.0.join("src");
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("a.rs"), "// ponytail: old\n").unwrap();
    git(&src, &["init", "-q"]);
    git(&src, &["add", "."]);
    git(&src, &["commit", "-q", "-m", "one"]);
    fs::write(src.join("b.rs"), "x\n").unwrap();
    git(&src, &["add", "."]);
    git(&src, &["commit", "-q", "-m", "two"]);
    let url = format!("file://{}", src.display());
    git(&d.0, &["clone", "-q", "--depth", "1", &url, "clone"]);
    let clone = d.0.join("clone");
    git(&clone, &["config", "blame.showRoot", "true"]);
    let out = alean(&clone, &["debt", "--json", "--age"]);
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(v["markers"][0].get("age").is_none(), "{v}");
    assert_eq!(v["age_unknown"][0]["reason"], "shallow-boundary");
}

#[test]
fn head_naming_a_missing_commit_is_git_failed() {
    let d = fixture("badhead");
    let out = command("git")
        .args(["-C", d.0.to_str().unwrap(), "symbolic-ref", "HEAD"])
        .output()
        .unwrap();
    let branch = String::from_utf8(out.stdout).unwrap();
    fs::write(
        d.0.join(".git").join(branch.trim()),
        format!("{}\n", "1".repeat(40)),
    )
    .unwrap();
    let out = alean(&d.0, &["debt", "--json"]);
    assert_eq!(out.status.code(), Some(3));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["status"], "unknown");
    assert!(
        v["reason"]
            .as_str()
            .unwrap()
            .starts_with("git-failed: fatal:"),
        "{v}"
    );
}

#[test]
fn git_failure_reports_the_fatal_line() {
    let d = fixture("badconfig");
    fs::write(d.0.join(".git/config"), "[core\nbroken\n").unwrap();
    let out = alean(&d.0, &["debt", "--json"]);
    assert_eq!(out.status.code(), Some(3));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let reason = v["reason"].as_str().unwrap();
    assert!(reason.starts_with("git-failed: fatal:"), "{reason}");
    assert!(String::from_utf8_lossy(&out.stderr).contains(reason));
}

#[test]
fn unborn_branch_beside_a_longer_branch_path_has_no_commits() {
    let d = fixture("unborn-prefix");
    // A commit on foo/bar, then HEAD on the unborn branch foo.
    git(&d.0, &["branch", "foo/bar"]);
    git(&d.0, &["symbolic-ref", "HEAD", "refs/heads/foo"]);
    let out = alean(&d.0, &["debt", "--json", "--age"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["status"], "known");
    assert!(v["head"].is_null());
    assert_eq!(v["age_unknown"][0]["reason"], "no-commits");
}

#[test]
fn branch_ref_holding_garbage_is_git_failed() {
    let d = fixture("garbage-ref");
    let out = command("git")
        .args(["-C", d.0.to_str().unwrap(), "symbolic-ref", "HEAD"])
        .output()
        .unwrap();
    let branch = String::from_utf8(out.stdout).unwrap();
    fs::write(d.0.join(".git").join(branch.trim()), "not a commit id\n").unwrap();
    let out = alean(&d.0, &["debt", "--json"]);
    assert_eq!(out.status.code(), Some(3));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        v["reason"].as_str().unwrap().starts_with("git-failed:"),
        "{v}"
    );
}

#[test]
fn a_trailing_carriage_return_belongs_to_the_work_tree() {
    let d = Dir::new("carriage-return");
    let sibling = d.0.join("tree");
    let wt = d.0.join("tree\r");
    fs::create_dir(&sibling).unwrap();
    git(&sibling, &["init", "-q"]);
    fs::write(sibling.join("a.rs"), "// ponytail: sibling\n").unwrap();
    git(&sibling, &["add", "a.rs"]);
    git(&sibling, &["commit", "-qm", "base"]);
    git(
        &sibling,
        &["worktree", "add", "-q", "--detach", wt.to_str().unwrap()],
    );
    fs::write(wt.join("a.rs"), "// ponytail: linked\n").unwrap();

    let out = alean(&wt, &["debt", "--json"]);
    assert!(out.status.success(), "{out:?}");
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["root"], wt.to_str().unwrap());
    assert_eq!(v["markers"][0]["text"], "linked");
}

#[test]
fn comments_filter_rust_literals_and_prioritize_real_empty_markers() {
    let d = Dir::new("comments");
    let file = d.0.join("tests/fixture.rs");
    fs::create_dir(d.0.join("tests")).unwrap();
    fs::write(
        &file,
        r#"// ponytail: cap at 10, add paging at 11
const TEXT: &str = "ponytail: prose";
const SAMPLE: &str = "// ponytail: example";
const EMPTY: &str = "/* ponytail: */";
"#,
    )
    .unwrap();
    git(&d.0, &["init", "-q"]);
    git(&d.0, &["add", "."]);
    fs::write(d.0.join("untracked.rs"), "// ponytail:\n").unwrap();
    let args = ["debt", "--json", "--comments", "--fail-on", "empty"];
    let check = |code| {
        let out = alean(&d.0, &args);
        assert_eq!(out.status.code(), Some(code), "{out:?}");
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
    };
    let v = check(0);
    assert_eq!(
        v["totals"],
        serde_json::json!({"markers":1,"mentions":3,"empty":0,"files":1})
    );
    assert_eq!(v["comments"]["unsupported_files"], serde_json::json!([]));
    let plain = alean(&d.0, &["debt", "--json", "--fail-on", "empty"]);
    assert_eq!(plain.status.code(), Some(1));
    let v: serde_json::Value = serde_json::from_slice(&plain.stdout).unwrap();
    assert_eq!(v["totals"]["markers"], 3);
    assert!(v.get("comments").is_none());

    fs::write(d.0.join("notes.md"), "# ponytail:\n").unwrap();
    fs::write(d.0.join("lib.py"), "# ponytail: parsed\n").unwrap();
    fs::write(d.0.join("other.txt"), "a ponytail: mention\n").unwrap();
    git(&d.0, &["add", "notes.md", "lib.py", "other.txt"]);
    let v = check(3);
    assert_eq!(v["status"], "known");
    assert_eq!(
        v["comments"]["unsupported_files"],
        serde_json::json!(["notes.md"])
    );
    let table = alean(&d.0, &["debt", "--comments"]);
    assert!(table.status.success());
    assert!(
        String::from_utf8(table.stdout)
            .unwrap()
            .contains("unsupported (line rules): notes.md")
    );
    fs::write(&file, "fn test() {} // ponytail:\n").unwrap();
    assert_eq!(check(1)["totals"]["empty"], 2);
    fs::remove_file(d.0.join("notes.md")).unwrap();
    assert_eq!(check(1)["totals"]["empty"], 1);
}

#[test]
fn comments_keep_custom_words_and_references_inside_the_comment() {
    let d = Dir::new("comment-text");
    git(&d.0, &["init", "-q"]);
    fs::write(
        d.0.join("sample.rs"),
        r##"const E: &str = "# later: lit"; // later: real #12
// not a continuation
/* later: block
 * second #34 */ const S: &str = "// later: outside #56";
// later: one
// two #78
"##,
    )
    .unwrap();
    git(&d.0, &["add", "."]);
    let out = alean(&d.0, &["debt", "--marker", "later", "--comments", "--json"]);
    assert!(out.status.success());
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["totals"]["markers"], 3);
    for (m, (text, issue)) in v["markers"].as_array().unwrap().iter().zip([
        ("real #12", "#12"),
        ("block second #34", "#34"),
        ("one two #78", "#78"),
    ]) {
        assert_eq!(m["text"], text);
        assert_eq!(m["issues"], serde_json::json!([issue]));
    }
}

#[test]
fn comments_separate_examples_from_real_markers_and_report_fallback() {
    let d = Dir::new("more-comments");
    git(&d.0, &["init", "-q"]);
    for (name, text) in [
        (
            "a.ts",
            "const text = '// ponytail: example'; /* ponytail: actual */",
        ),
        ("b.py", "print('# ponytail: example')\n# ponytail: actual"),
        ("c.sh", "echo '# ponytail: example'\n# ponytail: actual"),
        (
            "d.go",
            "package p\nvar s = `// ponytail: example` // ponytail: actual",
        ),
        (
            "api.pyi",
            "def call(arg: str = '# ponytail: example') -> None: ...  # ponytail: actual",
        ),
        (
            "launch",
            "#!/bin/sh\necho '# ponytail: example'\n# ponytail: actual",
        ),
        ("broken.js", "const = ;\n// ponytail: fallback"),
    ] {
        fs::write(d.0.join(name), text).unwrap();
    }
    git(&d.0, &["add", "."]);
    let out = alean(&d.0, &["debt", "--comments", "--json"]);
    assert!(out.status.success());
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        v["comments"]["unsupported_files"],
        serde_json::json!(["broken.js"])
    );
    assert_eq!(v["totals"]["markers"], 7, "{v}");
    assert_eq!(
        v["markers"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["text"] == "actual")
            .count(),
        6,
        "{v}"
    );
}
