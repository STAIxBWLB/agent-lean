//! `alean facts`: each verb in each language against a golden list, the files on disk and a
//! commit, the `unknown` answers, and the arguments. No engine is on the PATH of these runs.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Output;

use serde_json::Value;

mod common;
use common::command;

const BIN: &str = env!("CARGO_BIN_EXE_alean");

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let p = std::env::temp_dir().join(format!("alean-cli-facts-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        Dir(p.canonicalize().unwrap())
    }

    /// A new git repository.
    fn repo(name: &str) -> Self {
        let d = Dir::new(name);
        git(&d.0, &["init", "-q"]);
        d
    }

    fn write(&self, path: &str, text: impl AsRef<[u8]>) {
        let p = self.0.join(path);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }

    /// Commit everything and return the commit id.
    fn commit(&self) -> String {
        git(&self.0, &["add", "-A"]);
        git(&self.0, &["commit", "-q", "--allow-empty", "-m", "c"]);
        git(&self.0, &["rev-parse", "HEAD"])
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

/// Run with an empty data directory and a PATH holding only git, so no engine is found.
fn alean(dir: &Path, args: &[&str]) -> Output {
    command(BIN)
        .arg("facts")
        .args(args)
        .current_dir(dir)
        .env("XDG_DATA_HOME", dir.join("no-data"))
        .env("PATH", common::git_only_path())
        .env(
            "GIT_CEILING_DIRECTORIES",
            std::env::temp_dir().canonicalize().unwrap(),
        )
        .output()
        .unwrap()
}

fn json(o: &Output) -> Value {
    serde_json::from_slice(&o.stdout).unwrap()
}

fn known(dir: &Path, args: &[&str]) -> Value {
    let o = alean(dir, args);
    let v = json(&o);
    assert_eq!(o.status.code(), Some(0), "{args:?}: {v}");
    assert_eq!(v["status"], "known");
    v
}

fn reason(dir: &Path, args: &[&str]) -> String {
    let o = alean(dir, args);
    let v = json(&o);
    assert_eq!(o.status.code(), Some(3), "{args:?}: {v}");
    assert_eq!(v["status"], "unknown");
    for absent in ["symbols", "defs", "floor"] {
        assert!(v.get(absent).is_none(), "{args:?}: {v}");
    }
    v["reason"].as_str().unwrap().to_string()
}

/// One line for each row: place, kind, name and whether it is ambiguous.
fn rows(v: &Value) -> Vec<String> {
    let row = |s: &Value| {
        let end = s.get("end_line").map_or(String::new(), |e| format!("-{e}"));
        let sure = if s["ambiguous"] == true { " ?" } else { "" };
        let text = |k: &str| s[k].as_str().unwrap().to_string();
        let (path, kind, name) = (text("path"), text("kind"), text("name"));
        format!("{path}:{}{end} {kind} {name}{sure}", s["line"])
    };
    v["symbols"].as_array().unwrap().iter().map(row).collect()
}

/// `BLESS=1 cargo test -p lean-cli --test facts` writes the list again: read its diff.
#[test]
fn each_verb_in_each_language() {
    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden");
    let mut list = String::new();
    for ext in ["rs", "ts", "js", "py", "go"] {
        let d = Dir::repo(ext);
        let (main, other) = (format!("main.{ext}"), format!("other.{ext}"));
        let source = fs::read_to_string(golden.join("repo").join(&main)).unwrap();
        d.write(&other, fs::read(golden.join("repo").join(&other)).unwrap());
        let base = d.commit();
        d.write(&format!("src/{main}"), &source);
        let head = d.commit();

        let inside = source.lines().position(|l| l.contains("other.step"));
        let at = format!("src/{main}:{}", inside.unwrap() + 1);
        let queries = [
            ("at", &*at),
            ("callers", "remote"),
            ("callers", "helper"),
            ("callers", "shared"),
            ("callers", "step"),
            ("callees", "run"),
            ("callees", "shared"),
            ("pr-context", &*base),
        ];
        let answers = |dir: &Path, rev: &[&str]| {
            let mut list = String::new();
            for (verb, arg) in queries {
                let v = known(dir, &[&[verb, arg], rev].concat());
                assert_eq!(v["v"], 1);
                assert_eq!(v["kind"], "lean.facts");
                assert_eq!(v["query"]["verb"], verb);
                assert_eq!(v["query"]["arg"], arg);
                assert_eq!(v["head"], head);
                assert_eq!(v["root"], d.0.to_str().unwrap());
                let engine = format!("native {}", env!("CARGO_PKG_VERSION"));
                assert_eq!(v["engine"], engine);
                let edges = verb.starts_with("call");
                assert_eq!(v.get("floor"), edges.then_some(&Value::Bool(true)));
                assert_eq!(v.get("defs").is_some(), edges);
                let pr = verb == "pr-context";
                assert_eq!(v.get("base"), pr.then_some(&Value::String(base.clone())));
                let arg = if pr { "BASE" } else { arg };
                let defs = v
                    .get("defs")
                    .map_or(String::new(), |n| format!(", defs {n}"));
                list += &format!("# {ext}: {verb} {arg}{defs}\n{}\n\n", rows(&v).join("\n"));
            }
            list
        };
        let disk = answers(&d.0, &[]);
        // The same answers for the commit, whatever the work tree, the index and HEAD hold now,
        // and from a directory below the root.
        git(&d.0, &["rm", "-rq", "--cached", "."]);
        d.write(&format!("src/{main}"), "remote(\n");
        git(&d.0, &["update-ref", "-d", "HEAD"]);
        assert_eq!(disk, answers(&d.0.join("src"), &["--rev", &head]));
        list += &disk;
    }
    let file = golden.join("facts.txt");
    if std::env::var_os("BLESS").is_some() {
        fs::write(&file, &list).unwrap();
    }
    assert_eq!(list, fs::read_to_string(&file).unwrap());
}

#[test]
fn the_files_on_disk() {
    let d = Dir::repo("disk");
    d.write("a.rs", "fn a() {}\n");
    d.write("gone.rs", "fn gone() { a(); }\n");
    d.write("moved.rs", "fn moved() {}\n");
    d.write("한글 이름.rs", "fn b() {\n    a();\n}\n");
    let base = d.commit();
    git(&d.0, &["mv", "moved.rs", "new place.rs"]);
    fs::remove_file(d.0.join("gone.rs")).unwrap();
    d.write("a.rs", "fn a() {}\nfn unsaved() {}\n");
    d.write("staged.rs", "fn staged() { a(); }\n");
    git(&d.0, &["add", "staged.rs"]);
    d.write("untracked.rs", "fn untracked() { a(); }\n");
    // Git does not look behind a link, and neither does a fact.
    std::os::unix::fs::symlink("untracked.rs", d.0.join("link.rs")).unwrap();
    git(&d.0, &["add", "link.rs"]);

    assert_eq!(
        rows(&known(&d.0, &["pr-context", &base])),
        [
            "a.rs:1 fn a",
            "a.rs:2 fn unsaved",
            "new place.rs:1 fn moved",
            "staged.rs:1 fn staged"
        ]
    );
    assert_eq!(
        rows(&known(&d.0, &["callers", "a"])),
        ["staged.rs:1 fn staged", "한글 이름.rs:1 fn b"]
    );
    assert_eq!(
        rows(&known(&d.0, &["callers", "a", "--rev", "HEAD"])),
        ["gone.rs:1 fn gone", "한글 이름.rs:1 fn b"]
    );
    // A file named by its path is read, tracked or not.
    let v = known(&d.0, &["at", "./untracked.rs:1"]);
    assert_eq!(v["query"]["arg"], "untracked.rs:1");
    assert_eq!(reason(&d.0, &["at", "link.rs:1"]), "file-not-read");
    // No changed file, no rows.
    let v = known(&d.0, &["pr-context", "HEAD", "--rev", "HEAD"]);
    assert!(rows(&v).is_empty());
}

#[test]
fn an_edge_stays_in_its_language() {
    let d = Dir::repo("languages");
    d.write("a.rs", "fn a() {\n    shared();\n    script();\n}\n");
    d.write("b.rs", "fn shared() {}\n");
    d.write(
        "c.py",
        "def shared():\n    pass\n\ndef d():\n    shared()\n",
    );
    d.write("e.js", "function script() {}\n");
    d.write("f.tsx", "export const g = () => script();\n");
    d.commit();
    let v = known(&d.0, &["callers", "shared"]);
    assert_eq!(v["defs"], 2);
    assert_eq!(rows(&v), ["a.rs:1 fn a", "c.py:4 fn d"]);
    assert_eq!(rows(&known(&d.0, &["callers", "script"])), ["f.tsx:1 fn g"]);
    assert_eq!(rows(&known(&d.0, &["callees", "a"])), ["b.rs:1 fn shared"]);
    assert_eq!(rows(&known(&d.0, &["callees", "g"])), ["e.js:1 fn script"]);
}

#[test]
fn a_called_name_with_many_definitions_is_named_once() {
    let d = Dir::repo("common");
    d.write(
        "a.rs",
        "fn run() {\n    one();\n    x.five();\n    x.six();\n    x.near();\n}\nfn near() {}\n",
    );
    d.write("b.rs", "fn run() {\n    two();\n}\n");
    d.write("c.rs", "fn run() {\n    x.six();\n}\n");
    d.write(
        "e.py",
        "def mixed():\n    many()\n    x.many()\n\ndef many(): pass\n",
    );
    d.write("one.rs", "fn one() {}\nfn two() {}\n");
    for i in 0..6 {
        let five = if i < 5 { "fn five() {}\n" } else { "" };
        d.write(&format!("d{i}.rs"), format!("fn six() {{}}\n{five}"));
        d.write(&format!("p{i}.py"), "def many(): pass\n");
    }
    d.commit();
    let five: Vec<String> = (0..5).map(|i| format!("d{i}.rs:2 fn five ?")).collect();
    for rev in [&[][..], &["--rev", "HEAD"]] {
        let ask = |args: &[&str]| known(&d.0, &[&["callees", "run"], args, rev].concat());
        let near = "a.rs:7 fn near ?".to_string();
        let (one, two) = ("one.rs:1 fn one", "one.rs:2 fn two");

        // Five ambiguous rows stay, six do not; a name with one definition is never left out.
        let v = ask(&[]);
        let mut want = vec![near.clone()];
        want.extend(five.clone());
        want.extend([one.to_string(), two.to_string()]);
        assert_eq!(rows(&v), want);
        let six = serde_json::json!([{ "name": "six", "defs": 6 }]);
        assert_eq!(v["omitted"], six);
        assert_eq!(v["defs"], 3);
        assert!(v["query"].get("in").is_none());

        let v = ask(&["--all"]);
        assert_eq!(rows(&v).len(), want.len() + 6);
        assert!(v.get("omitted").is_none());

        // One file's definitions of the symbol; what they call may be anywhere.
        let v = ask(&["--in", "./a.rs"]);
        want.pop();
        assert_eq!(rows(&v), want);
        assert_eq!(v["omitted"], six);
        assert_eq!(v["defs"], 1);
        assert_eq!(v["query"]["in"], "a.rs");
        let v = ask(&["--in", "a.rs", "--all"]);
        want.splice(1..1, (0..6).map(|i| format!("d{i}.rs:1 fn six ?")));
        want.sort();
        assert_eq!(rows(&v), want);
        assert!(v.get("omitted").is_none());
        assert_eq!(v["defs"], 1);
        assert_eq!(v["query"]["in"], "a.rs");
        let v = ask(&["--in", "b.rs"]);
        assert_eq!(rows(&v), [two]);
        assert!(v.get("omitted").is_none());
        // Every row left out is still a known answer.
        let v = ask(&["--in", "c.rs"]);
        assert!(rows(&v).is_empty());
        assert_eq!(v["omitted"], six);
        // The file's own definition is certain, so it stays next to the rows left out.
        let mixed = |args: &[&str]| known(&d.0, &[&["callees", "mixed"], args, rev].concat());
        let v = mixed(&[]);
        assert_eq!(rows(&v), ["e.py:5 fn many"]);
        assert_eq!(
            v["omitted"],
            serde_json::json!([{ "name": "many", "defs": 6 }])
        );
        assert_eq!(rows(&mixed(&["--all"])).len(), 7);
        for file in ["one.rs", "gone.rs"] {
            let args = [&["callees", "run", "--in", file], rev].concat();
            assert_eq!(reason(&d.0, &args), "symbol-not-found");
        }
    }
}

#[test]
fn many_files_give_one_order() {
    let d = Dir::repo("order");
    for i in 0..60 {
        d.write(&format!("f{i:02}.py"), format!("def g{i}():\n    a()\n"));
    }
    d.write("a.py", "def a():\n    pass\n");
    d.commit();
    let want: Vec<String> = (0..60).map(|i| format!("f{i:02}.py:1 fn g{i}")).collect();
    for _ in 0..5 {
        assert_eq!(rows(&known(&d.0, &["callers", "a"])), want);
    }
}

#[test]
fn unknown_answers() {
    let d = Dir::repo("unknown");
    d.write("a.rs", "\nfn a() {}\n");
    d.write("a.txt", "a\n");
    d.write("latin.py", b"def b(): pass # \xe9\n");
    d.write("big.js", vec![b' '; 8 * 1024 * 1024 + 1]);
    let indents: String = (0..400).map(|i| format!("{}x\n", " ".repeat(i))).collect();
    d.write("deep.py", format!("def c(): pass\n{indents}"));
    // No commit yet: the files are still read, and `head` is null.
    let v = known(&d.0, &["at", "a.rs:2"]);
    assert_eq!(v["head"], Value::Null);
    assert_eq!(
        reason(&d.0, &["pr-context", "HEAD"]),
        "git-failed: HEAD is not a commit"
    );
    d.commit();
    for rev in [&[][..], &["--rev", "HEAD"]] {
        let reason = |args: &[&str]| reason(&d.0, &[args, rev].concat());
        for file in ["a.txt", "latin.py", "big.js", "deep.py", "none.rs"] {
            assert_eq!(reason(&["at", &format!("{file}:1")]), "file-not-read");
        }
        assert_eq!(reason(&["at", "a.rs:1"]), "symbol-not-found");
        assert_eq!(reason(&["at", "a.rs:9"]), "symbol-not-found");
        for name in ["b", "c", "nothing", "Type.a"] {
            assert_eq!(reason(&["callers", name]), "symbol-not-found");
            assert_eq!(reason(&["callees", name]), "symbol-not-found");
        }
        assert_eq!(
            reason(&["pr-context", "nope"]),
            "git-failed: nope is not a commit"
        );
    }
    assert_eq!(
        reason(&d.0, &["callers", "a", "--rev", "HEAD:a.rs"]),
        "git-failed: HEAD:a.rs is not a commit"
    );
    // A history of its own has no merge base.
    let tree = git(&d.0, &["write-tree"]);
    let alone = git(&d.0, &["commit-tree", "-m", "alone", &tree]);
    assert_eq!(
        reason(&d.0, &["pr-context", &alone]),
        format!("git-failed: no merge base of {alone} and HEAD")
    );

    let o = Dir::new("outside");
    for args in [&["callees", "f"][..], &["callees", "f", "--rev", "HEAD"]] {
        assert_eq!(reason(&o.0, args), "not-a-git-work-tree");
    }
    // --root names the repository from elsewhere.
    let v = known(&o.0, &["--root", d.0.to_str().unwrap(), "at", "a.rs:2"]);
    assert_eq!(v["root"], d.0.to_str().unwrap());
}

#[test]
fn a_file_that_cannot_be_read_is_no_part_of_an_answer() {
    let d = Dir::repo("unreadable");
    d.write("a.rs", "fn a() {}\n");
    d.write("shut/b.rs", "fn b() { a(); }\n");
    let base = d.commit();
    d.write("shut/b.rs", "fn b() { a(); }\nfn c() {}\n");
    let mode = |path: &str, mode| {
        fs::set_permissions(d.0.join(path), fs::Permissions::from_mode(mode)).unwrap();
    };
    for (path, shut, open) in [("shut/b.rs", 0o000, 0o644), ("shut", 0o000, 0o755)] {
        mode(path, shut);
        for args in [["callers", "a"], ["callees", "b"], ["at", "shut/b.rs:1"]] {
            let reason = reason(&d.0, &args);
            assert!(
                reason.starts_with("file-unreadable: shut/b.rs: "),
                "{reason}"
            );
        }
        assert_eq!(rows(&known(&d.0, &["at", "a.rs:1"])), ["a.rs:1-1 fn a"]);
        let v = known(&d.0, &["callers", "a", "--rev", "HEAD"]);
        assert_eq!(rows(&v), ["shut/b.rs:1 fn b"]);
        mode(path, open);
    }
    mode("shut/b.rs", 0o000);
    let reason = reason(&d.0, &["pr-context", &base]);
    assert!(reason.contains("shut/b.rs"), "{reason}");
}

#[test]
fn file_names() {
    let d = Dir::repo("names");
    d.write("dir/a.rs", "fn a() {}\n");
    d.commit();
    // `at` takes any spelling of a path inside the root.
    for rev in [&[][..], &["--rev", "HEAD"]] {
        for file in [
            "dir/a.rs",
            "./dir/a.rs",
            ".//dir/a.rs",
            "dir//a.rs",
            "dir/./a.rs",
        ] {
            let v = known(&d.0, &[&["at", &format!("{file}:1")], rev].concat());
            assert_eq!(v["query"]["arg"], "dir/a.rs:1");
            assert_eq!(rows(&v), ["dir/a.rs:1-1 fn a"]);
        }
    }
    // A name that is not UTF-8 is left out: two of them would look the same in an answer.
    let script = r#"b=$(printf 'fn b() { a(); }' | git hash-object -w --stdin) &&
        printf "100644 $b\tb\377.rs\0" | git update-index -z --index-info"#;
    let mut sh = command("/bin/sh");
    let sh = sh.args(["-c", script]).current_dir(&d.0);
    sh.env("PATH", common::git_only_path());
    assert!(sh.status().unwrap().success());
    git(&d.0, &["commit", "-q", "-m", "name"]);
    for rev in [&[][..], &["--rev", "HEAD"]] {
        assert!(rows(&known(&d.0, &[&["callers", "a"], rev].concat())).is_empty());
        assert_eq!(
            reason(&d.0, &[&["callers", "b"], rev].concat()),
            "symbol-not-found"
        );
    }
}

#[test]
fn usage_errors_exit_2() {
    let d = Dir::new("usage");
    for args in [
        &["callers", "--mcp"][..],
        &["callees", ""],
        &["callees", "a", "--in", "--all"],
        &["callers", "a", "--all"],
        &["pr-context", "--output=x"],
        &["callers", "a", "--rev", "--all"],
        &["callers", "a", "--rev", ""],
        &["at", "a.rs"],
        &["at", "a/../a.rs:3"],
        &["at", "a.rs:0"],
        &["nope", "x"],
    ] {
        let o = alean(&d.0, args);
        assert_eq!(o.status.code(), Some(2), "{args:?}");
        assert!(o.stdout.is_empty(), "{args:?}");
    }
}

#[test]
fn file_usage_errors_name_the_reason() {
    let d = Dir::new("file-usage");
    let relative = "the file must be a path relative to the root, inside it";
    for (file, message) in [
        ("/a.rs", relative),
        ("../a.rs", relative),
        ("./", relative),
        (
            "./-draft.rs",
            "use a file path without a leading '-' ('./' is ignored)",
        ),
        ("a\tb.rs", "use a file path without control characters"),
    ] {
        for args in [
            &["at", &format!("{file}:1")][..],
            &["callees", "run", "--in", file],
        ] {
            let o = alean(&d.0, args);
            assert_eq!(o.status.code(), Some(2), "{args:?}");
            assert!(o.stdout.is_empty(), "{args:?}");
            let stderr = String::from_utf8(o.stderr).unwrap();
            assert!(stderr.contains(message), "{args:?}: {stderr}");
        }
    }
}
