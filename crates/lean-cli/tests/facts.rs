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

// Captured with alean 0.4.0 for run and r#match. Keep whitespace, ordering
// and the absence of new keys in the comparison.
fn bare_answer(dir: &Path, file: &str, head: &str, name: &str) {
    let callers = r#"{
  "v": 1,
  "kind": "lean.facts",
  "query": {
    "verb": "callers",
    "arg": "run"
  },
  "status": "known",
  "root": "ROOT",
  "head": "HEAD",
  "engine": "native 0.4.0",
  "symbols": [
    {
      "name": "call_a",
      "kind": "fn",
      "path": "FILE",
      "line": 2,
      "ambiguous": true
    },
    {
      "name": "call_b",
      "kind": "fn",
      "path": "FILE",
      "line": 3,
      "ambiguous": true
    }
  ],
  "defs": 2,
  "floor": true
}
"#;
    let callees = r#"{
  "v": 1,
  "kind": "lean.facts",
  "query": {
    "verb": "callees",
    "arg": "run"
  },
  "status": "known",
  "root": "ROOT",
  "head": "HEAD",
  "engine": "native 0.4.0",
  "symbols": [
    {
      "name": "left",
      "kind": "fn",
      "path": "FILE",
      "line": 4,
      "ambiguous": false
    },
    {
      "name": "right",
      "kind": "fn",
      "path": "FILE",
      "line": 5,
      "ambiguous": false
    }
  ],
  "defs": 2,
  "floor": true
}
"#;
    for (verb, template) in [("callers", callers), ("callees", callees)] {
        let expected = template
            .replace("\"run\"", &serde_json::to_string(name).unwrap())
            .replace("HEAD", head)
            .replace("FILE", file)
            .replace("0.4.0", env!("CARGO_PKG_VERSION"))
            .replace("\"ROOT\"", &serde_json::to_string(dir).unwrap());
        let out = alean(dir, &[verb, name]);
        assert!(out.status.success());
        assert_eq!(out.stdout, expected.as_bytes(), "{file} {verb}");
    }
}

#[test]
fn qualified_names_in_each_language() {
    let ecma = "\nfunction call_a() { A.run(); }\nfunction call_b() { B.run(); }\nfunction left() {}\nfunction right() {}\nclass A {\n    static run() { left(); }\n}\nclass B {\n    static run() { right(); }\n}\n";
    for (ext, src) in [
        (
            "rs",
            "struct A; struct B;\nfn call_a() { A::run(); }\nfn call_b() { B::run(); }\nfn left() {}\nfn right() {}\nimpl A {\n    fn run() { left(); }\n}\nimpl B {\n    fn run() { right(); }\n}\n",
        ),
        ("ts", ecma),
        ("js", ecma),
        (
            "py",
            "# Python\ndef call_a(): A.run()\ndef call_b(): B.run()\ndef left(): pass\ndef right(): pass\nclass A:\n    def run(): left()\n\nclass B:\n    def run(): right()\n",
        ),
        (
            "go",
            "package main\nfunc call_a() { A.run(A{}) }\nfunc call_b() { B.run(B{}) }\nfunc left() {}\nfunc right() {}\ntype A struct{}\nfunc (a A) run() { left() }\n\ntype B struct{}\nfunc (b *B) run() { right() }\n",
        ),
    ] {
        let d = Dir::repo(&format!("qualified-{ext}"));
        let path = format!("sample.{ext}");
        d.write(&path, src);
        let head = d.commit();
        bare_answer(&d.0, &path, &head, "run");
        for (owner, line, caller, callee) in
            [("A", 7, "call_a", "left"), ("B", 10, "call_b", "right")]
        {
            for sep in [".", "::", "#"] {
                let name = format!("{owner}{sep}run");
                for (verb, found) in [("callers", caller), ("callees", callee)] {
                    let v = known(&d.0, &[verb, &name]);
                    assert_eq!(v["query"]["arg"], name);
                    assert_eq!(v["defs"], 1);
                    let kind = if ext == "py" { "fn" } else { "method" };
                    assert_eq!(
                        v["definitions"],
                        serde_json::json!([{
                            "path":path, "line":line, "end_line":line, "owner":owner, "kind":kind
                        }]),
                        "{ext} {name}"
                    );
                    assert_eq!(v["symbols"].as_array().unwrap().len(), 1, "{v}");
                    assert_eq!(v["symbols"][0]["name"], found);
                    assert_eq!(v["symbols"][0].get("owner"), Some(&Value::Null));
                    assert_eq!(v["skipped"]["size"], 0);
                }
            }
        }
    }
}

#[test]
fn raw_identifiers_preserve_their_hash() {
    let d = Dir::repo("raw-identifiers");
    d.write(
        "raw.rs",
        "struct A; struct r#type;
fn call_a() { A::r#match(); }
fn call_b() { r#type::r#match(); }
fn left() {}
fn right() {}
impl A {
    fn r#match() { left(); }
}
impl r#type {
    fn r#match() { right(); }
}\n",
    );
    let head = d.commit();
    bare_answer(&d.0, "raw.rs", &head, "r#match");
    for (owner, caller, callee) in [("A", "call_a", "left"), ("r#type", "call_b", "right")] {
        for sep in ["::", ".", "#"] {
            let name = format!("{owner}{sep}r#match");
            for (verb, expected) in [("callers", caller), ("callees", callee)] {
                let v = known(&d.0, &[verb, &name, "--rev", "HEAD"]);
                assert_eq!(v["defs"], 1);
                assert_eq!(v["definitions"][0]["owner"], owner);
                assert_eq!(v["symbols"].as_array().unwrap().len(), 1);
                assert_eq!(v["symbols"][0]["name"], expected);
            }
        }
    }
}

#[test]
fn impl_types_and_enclosing_owners() {
    let d = Dir::repo("impl-owner");
    d.write("a.rs", "impl Type { fn regular() {} }\nimpl Trait for Type { fn provided() {} }\nimpl<T> crate::Type<T> { fn generic() { Self::regular(); } }\nmod outer { impl Another { fn regular() {} fn invoke() { Self::regular(); } } }\n");
    d.commit();
    for (line, method) in [(1, "regular"), (2, "provided"), (3, "generic")] {
        let v = known(&d.0, &["at", &format!("a.rs:{line}")]);
        assert_eq!(v["symbols"][0]["owner"], "Type");
        let v = known(
            &d.0,
            &["callers", &format!("Type::{method}"), "--rev", "HEAD"],
        );
        assert_eq!(v["defs"], 1);
        assert_eq!(v["definitions"][0]["line"], line);
        if line == 1 {
            assert_eq!(v["symbols"].as_array().unwrap().len(), 1);
            assert_eq!(v["symbols"][0]["owner"], "Type");
            assert_eq!(v["symbols"][0]["name"], "generic");
        }
    }
    let v = known(&d.0, &["callees", "Type::generic"]);
    assert_eq!(v["symbols"].as_array().unwrap().len(), 1);
    assert_eq!(v["symbols"][0]["owner"], "Type");
    assert_eq!(
        reason(&d.0, &["callers", "outer.Another.regular"]),
        "symbol-not-found"
    );
}

#[test]
fn owned_calls_stay_with_the_receiver() {
    let samples = [
        (
            "ts",
            "class A { run() {} go() { this.run(); } }\nclass B { run() {} go() { this.run(); } }",
        ),
        (
            "js",
            "class A { run() {} go() { this.run(); } }\nclass B { run() {} go() { this.run(); } }",
        ),
        (
            "py",
            "class A:\n    def run(self): pass\n    def go(self): self.run()\nclass B:\n    def run(self): pass\n    def go(self): self.run()\n",
        ),
        (
            "go",
            "package p\nfunc (a *A[T]) run() {}\nfunc (a *A[T]) goTo() { a.run() }\nfunc (b B) run() {}\nfunc (b B) goTo() { b.run() }",
        ),
        (
            "rs",
            "impl A { fn run(&self) {} fn go(&self) { self.run(); } }\nimpl B { fn run(&self) {} fn go(&self) { self.run(); } }",
        ),
    ];
    for (ext, src) in samples {
        let d = Dir::repo(&format!("own-{ext}"));
        d.write(&format!("sample.{ext}"), src);
        d.commit();
        let caller = if ext == "go" { "A.goTo" } else { "A.go" };
        for (verb, arg) in [("callers", "A.run"), ("callees", caller)] {
            let v = known(&d.0, &[verb, arg]);
            assert_eq!(v["symbols"].as_array().unwrap().len(), 1, "{ext} {v}");
            assert_eq!(v["symbols"][0]["owner"], "A", "{ext} {v}");
        }
    }
}

#[test]
fn a_qualified_call_can_cross_files() {
    let d = Dir::repo("across");
    d.write("a.rs", "impl A { fn go() { Self::run(); } }");
    d.write("b.rs", "impl B { fn go() { B::run(); } fn run() {} }");
    d.write("run.rs", "impl A { fn run() {} }");
    d.commit();
    for name in ["A::run", "run"] {
        let v = known(&d.0, &["callers", name, "--in", "run.rs"]);
        assert_eq!(v["defs"], 1);
        assert_eq!(v["symbols"].as_array().unwrap().len(), 1);
        assert_eq!(v["symbols"][0]["path"], "a.rs");
    }
    for owner in ["A", "B"] {
        let v = known(&d.0, &["callees", &format!("{owner}.go")]);
        assert_eq!(v["symbols"].as_array().unwrap().len(), 1, "{v}");
        assert_eq!(v["symbols"][0]["owner"], owner);
    }
}

#[test]
fn callers_in_a_file_with_a_free_function_filters_method_calls() {
    let d = Dir::repo("free-callers");
    d.write("a.rs", "fn run() {}\n");
    d.write(
        "b.rs",
        "impl A {
    fn run() {}
    fn via_self() { Self::run(); }
    fn via_free() { run(); }
}
fn excluded() { A::run(); }
fn direct() { run(); }
",
    );
    d.write(
        "mixed.rs",
        "fn run() {}\nimpl B { fn run() {} }\nfn via_b() { B::run(); }\n",
    );
    d.commit();
    for rev in [&[][..], &["--rev", "HEAD"]] {
        for (file, expected) in [
            ("a.rs", &["via_free", "direct"][..]),
            ("mixed.rs", &["via_free", "direct", "via_b"][..]),
        ] {
            let v = known(&d.0, &[&["callers", "run", "--in", file], rev].concat());
            let names: Vec<_> = v["symbols"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| row["name"].as_str().unwrap())
                .collect();
            assert_eq!(names, expected, "{file} {rev:?}");
        }
    }
}

#[test]
fn callers_in_restricts_definitions_and_preserves_other_files_callers() {
    let d = Dir::repo("callers-in");
    d.write("a.rs", "fn run() {}\n");
    d.write("b.rs", "fn run() {}\nfn client() { run(); }\n");
    d.commit();
    d.write("untracked.rs", "fn run() {}\n");
    for rev in [&[][..], &["--rev", "HEAD"]] {
        let v = known(&d.0, &[&["callers", "--in", "./a.rs", "run"], rev].concat());
        assert_eq!(v["query"]["in"], "a.rs");
        assert_eq!(v["defs"], 1);
        assert_eq!(
            v["definitions"],
            serde_json::json!([{"path":"a.rs","line":1,"end_line":1,"owner":null,"kind":"fn"}])
        );
        assert_eq!(v["symbols"][0]["path"], "b.rs");
        assert_eq!(v["symbols"][0]["name"], "client");
        assert_eq!(v["symbols"][0]["ambiguous"], true);
        assert_eq!(
            reason(
                &d.0,
                &[&["callers", "run", "--in", "untracked.rs"], rev].concat()
            ),
            "symbol-not-found"
        );
    }
}

#[test]
fn qualified_absence_reports_skipped_paths() {
    let d = Dir::repo("qualified-skips");
    d.write(
        "large.rs",
        vec![b' '; lean_core::MAX_FILE_BYTES as usize + 1],
    );
    d.write("bad.py", [255]);
    d.write("readme.txt", "hello");
    d.write(
        "deep.py",
        (1..=384)
            .map(|i| format!("{}x\n", " ".repeat(i)))
            .collect::<String>(),
    );
    std::os::unix::fs::symlink("bad.py", d.0.join("symlink.rs")).unwrap();
    d.write("ok.rs", "impl B { fn run() {} }\n");
    d.commit();
    for rev in [&[][..], &["--rev", "HEAD"]] {
        for verb in ["callers", "callees"] {
            let args = [&[verb, "A.run"], rev].concat();
            let v = json(&alean(&d.0, &args));
            assert_eq!(v["reason"], "symbol-not-found");
            assert_eq!(
                v["skipped"],
                serde_json::json!({
                    "unsupported_kind":1, "unsupported_language":1, "encoding":1,
                    "size":1,"python_indentation":1
                })
            );
            assert!(v.get("definitions").is_none());
        }
        let v = json(&alean(&d.0, &[&["at", "large.rs:1"], rev].concat()));
        assert_eq!(v["skipped"]["size"], 1);
    }
}

#[test]
fn bare_misses_report_skipped_paths() {
    let d = Dir::repo("bare-skips");
    d.write("only.swift", "struct Job { func onlyInSwift() {} }\n");
    d.write("ok.rs", "fn run() {}\n");
    let indents: String = (1..=384).map(|i| format!("{}x\n", " ".repeat(i))).collect();
    d.write("deep.py", indents);
    d.commit();

    for rev in [&[][..], &["--rev", "HEAD"]] {
        for verb in ["callers", "callees"] {
            let miss = |name: &str| {
                let out = alean(&d.0, &[&[verb, name], rev].concat());
                let v = json(&out);
                assert_eq!(out.status.code(), Some(3), "{v}");
                assert_eq!(v["reason"], "symbol-not-found", "{v}");
                v
            };
            let bare = miss("onlyInSwift");
            assert_eq!(bare["skipped"]["unsupported_language"], 1, "{bare}");
            assert_eq!(bare["skipped"]["python_indentation"], 1, "{bare}");
            assert_eq!(bare["skipped"], miss("Job.onlyInSwift")["skipped"]);

            let found = known(&d.0, &[&[verb, "run"], rev].concat());
            assert!(found.get("skipped").is_none(), "{found}");
        }
    }
}

/// A file that is nested too deep holds calls and definitions that no answer has. Every answer that
/// had to read it says so, also one that has no `skipped` otherwise.
#[test]
fn a_file_nested_too_deep_is_counted() {
    let d = Dir::repo("nested");
    d.write("near.js", "function near() { target(); }\n");
    d.write("target.js", "function target() { inner(); }\n");
    let base = d.commit();
    let deep = |links| {
        let chain = ".b(1)".repeat(links);
        format!("function deep() {{ x.target(1){chain}; }}\nfunction inner() {{}}\n")
    };
    let counted = |v: &Value| v["skipped"]["nesting"].clone();
    // The file is read as long as a query can follow it, and nothing is added to the answer.
    d.write("deep.js", deep(32_000));
    d.commit();
    let v = known(&d.0, &["callers", "target"]);
    assert_eq!(v["symbols"].as_array().unwrap().len(), 2, "{v}");
    assert!(v.get("skipped").is_none(), "{v}");
    let v = known(&d.0, &["callers", "target", "--calls"]);
    assert_eq!(v["skipped"].as_object().unwrap().len(), 5, "{v}");

    d.write("deep.js", deep(33_000));
    let chain = ".b(1)".repeat(33_000);
    d.write("macro.rs", format!("fn held() {{ m!(x{chain}); }}\n"));
    d.write("notes.txt", "text\n");
    let indents: String = (0..400).map(|i| format!("{}x\n", " ".repeat(i))).collect();
    d.write("deep.py", indents);
    d.commit();
    for rev in [&[][..], &["--rev", "HEAD"]] {
        let ask = |args: &[&str]| json(&alean(&d.0, &[args, rev].concat()));
        for (args, found) in [
            (&["callers", "target"][..], "near"),
            (&["callers", "target", "--calls"], "near"),
            (&["callers", "target", "--in", "target.js"], "near"),
        ] {
            let v = ask(args);
            assert_eq!(v["symbols"].as_array().unwrap().len(), 1, "{v}");
            assert_eq!(v["symbols"][0]["name"], found);
            assert_eq!(
                v["skipped"],
                serde_json::json!({
                    "unsupported_kind": 0, "unsupported_language": 1, "size": 0,
                    "encoding": 0, "python_indentation": 1, "nesting": 1
                }),
                "{args:?}"
            );
        }
        // `inner` is defined in the deep file only.
        let v = ask(&["callees", "target"]);
        assert_eq!((&v["status"], counted(&v)), (&"known".into(), 1.into()));
        for args in [["callers", "deep"], ["callees", "deep"]] {
            let v = ask(&args);
            assert_eq!(v["reason"], "symbol-not-found");
            assert_eq!(counted(&v), 1, "{v}");
        }
        let v = ask(&["at", "deep.js:1"]);
        assert_eq!(v["reason"], "file-not-read");
        assert_eq!(counted(&v), 1, "{v}");
        for (lines, unread) in [(&[][..], 2), (&["--changed-lines"], 1)] {
            let v = ask(&[&["pr-context", base.as_str()], lines].concat());
            assert_eq!(v["status"], "known", "{v}");
            assert_eq!(counted(&v), unread, "{v}");
            assert_eq!(v["skipped"]["python_indentation"], 1, "{v}");
        }
        // Deep in a macro only: the definitions are complete, the calls are not.
        let v = ask(&["at", "macro.rs:1"]);
        assert_eq!(v["symbols"][0]["name"], "held", "{v}");
        let v = ask(&["callees", "held", "--in", "macro.rs"]);
        assert_eq!((&v["defs"], counted(&v)), (&1.into(), 1.into()));
        // The deep file does not hold the name, so it is not parsed.
        let v = ask(&["callers", "near"]);
        assert!(v.get("skipped").is_none(), "{v}");
    }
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
            "staged.rs:1 fn staged",
            "untracked.rs:1 fn untracked"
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
fn worktree_pr_context_uses_disk_and_counts_skips() {
    let d = Dir::repo("disk-context");
    d.write(".gitignore", "*.ignored.rs\n");
    d.write("moved.rs", "fn moved() {}\n");
    d.write("removed.rs", "fn gone() {}\n");
    d.write("edit.rs", "fn same() {}\nfn old() {}\n");
    let base = d.commit();
    git(&d.0, &["mv", "moved.rs", "new name.rs"]);
    fs::remove_file(d.0.join("removed.rs")).unwrap();
    d.write("edit.rs", "fn same() {}\nfn staged() {}\n");
    d.write("added.rs", "fn added() {}\n");
    git(&d.0, &["add", "edit.rs", "added.rs"]);
    d.write("edit.rs", "fn same() {}\nfn disk() {}\n");
    d.write("새 파일\n.rs", "fn fresh() {}\n");
    d.write("secret.ignored.rs", "fn secret() {}\n");
    d.write("bad.rs", [255]);
    // macOS filesystems may reject invalid UTF-8 filenames.
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::ffi::OsStrExt;
        fs::write(
            d.0.join(std::ffi::OsStr::from_bytes(&[255])),
            "fn hidden() {}",
        )
        .unwrap();
    }
    d.write("huge.rs", vec![b' '; 8 * 1024 * 1024 + 1]);
    d.write("notes.txt", "text");
    d.write(
        "deep.py",
        (1..=384)
            .map(|i| format!("{}x\n", " ".repeat(i)))
            .collect::<String>(),
    );
    std::os::unix::fs::symlink("added.rs", d.0.join("link.rs")).unwrap();
    git(
        &d.0,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{base},sub"),
        ],
    );
    fs::create_dir(d.0.join("sub")).unwrap();
    let plain = known(&d.0, &["pr-context", "HEAD"]);
    let lines = known(&d.0, &["pr-context", "HEAD", "--changed-lines"]);
    assert_eq!(
        rows(&plain),
        [
            "added.rs:1 fn added",
            "edit.rs:1 fn same",
            "edit.rs:2 fn disk",
            "new name.rs:1 fn moved",
            "새 파일\n.rs:1 fn fresh"
        ]
    );
    assert_eq!(
        rows(&lines),
        [
            "added.rs:1-1 fn added",
            "edit.rs:2-2 fn disk",
            "새 파일\n.rs:1-1 fn fresh"
        ]
    );
    for v in [&plain, &lines] {
        assert_eq!(v["base"], base);
        assert_eq!(v["head"], base);
        assert_eq!(
            v["skipped"],
            serde_json::json!({
                "unsupported_kind": 2, "unsupported_language": 1, "size": 1,
                "encoding": 1 + usize::from(cfg!(target_os = "linux")), "python_indentation": 1
            })
        );
    }
    let pinned = known(
        &d.0,
        &["pr-context", "HEAD", "--changed-lines", "--rev", "HEAD"],
    );
    assert!(rows(&pinned).is_empty());
}

#[test]
fn changed_lines_spans() {
    let d = Dir::repo("spans");
    let siblings: String = (0..300)
        .map(|i| format!("fn f{i}() {{ a(); }}\n"))
        .collect();
    d.write("many.rs", &siblings);
    let base = d.commit();
    d.write("many.rs", siblings.replace("f89() { a", "f89() { b"));
    let head = d.commit();
    let old = known(&d.0, &["pr-context", &base, "--rev", &head]);
    assert_eq!(rows(&old).len(), 300);
    assert!(old["query"].get("scope").is_none());
    assert!(old.get("floor").is_none() && old.get("skipped").is_none());
    assert!(old["symbols"][0].get("end_line").is_none());

    let args = ["pr-context", &base, "--rev", &head, "--changed-lines"];
    let v = known(&d.0, &args);
    assert_eq!(rows(&v), ["many.rs:90-90 fn f89"]);
    assert_eq!(v["query"]["scope"], "changed-lines");
    assert_eq!(v["floor"], true);
    assert_eq!(v["head"], head);
    assert_eq!(v["base"], base);
    // A different checkout, staged files, attributes and diff settings cannot change the result.
    git(&d.0, &["checkout", "-q", &base]);
    d.write("many.rs", "fn dirty() {}\n");
    d.write(".gitattributes", "*.rs -diff\n");
    git(&d.0, &["add", "."]);
    git(&d.0, &["config", "diff.external", "false"]);
    git(&d.0, &["config", "diff.context", "200"]);
    git(&d.0, &["config", "core.bigFileThreshold", "1"]);
    assert_eq!(known(&d.0, &args), v);
    assert_eq!(
        fs::read_to_string(d.0.join("many.rs")).unwrap(),
        "fn dirty() {}\n"
    );
}

#[test]
fn changed_lines_paths() {
    let d = Dir::repo("line-paths");
    git(&d.0, &["config", "core.filemode", "true"]);
    d.write("mode.rs", "fn unchanged() {}\n");
    // Give the link and its replacement the same blob. Only the type changes.
    let link = d.0.join("type.rs");
    std::os::unix::fs::symlink("fn regular() {}", &link).unwrap();
    let nested = "fn outer() {\n fn inner() {\n  a();\n  b();\n  a();\n }\n}\nfn sibling() {}\n";
    d.write("한글 이름.rs", nested);
    d.write("gone.rs", "fn deleted() {}\n");
    d.write("old.rs", "fn same() {}\n");
    d.write("edit.rs", "fn kept() {}\nfn edited() { a(); }\n");
    d.write("less.rs", "fn less() {\n a();\n b();\n}\n");
    d.write("outside.js", "call();\nfunction untouched() {}\n");
    d.write("removed.txt", "removed");
    d.write("before.txt", "rename");
    let base = d.commit();
    fs::set_permissions(d.0.join("mode.rs"), fs::Permissions::from_mode(0o755)).unwrap();
    fs::remove_file(link).unwrap();
    d.write("type.rs", "fn regular() {}");
    d.write("한글 이름.rs", nested.replace("a();", "c();"));
    for name in ["gone.rs", "removed.txt", "edit.rs"] {
        fs::remove_file(d.0.join(name)).unwrap();
    }
    git(&d.0, &["mv", "before.txt", "after.txt"]);
    git(&d.0, &["mv", "old.rs", "renamed.rs"]);
    d.write("new name.rs", "fn kept() {}\nfn edited() { b(); }\n");
    d.write("added.rs", "fn z() {} fn a() {} fn a() {}");
    d.write("same.rs", "fn f() { fn f() {\n }\n}\n");
    d.write("less.rs", "fn less() {\n b();\n}\n");
    d.write("outside.js", "other();\nfunction untouched() {}\n");
    let head = d.commit();
    assert_eq!(
        git(
            &d.0,
            &[
                "diff",
                "--name-status",
                &base,
                &head,
                "--",
                "mode.rs",
                "type.rs"
            ]
        ),
        "M\tmode.rs\nT\ttype.rs"
    );
    let v = known(
        &d.0,
        &["--rev", &head, "pr-context", &base, "--changed-lines"],
    );
    assert_eq!(
        rows(&v),
        [
            "added.rs:1-1 fn a",
            "added.rs:1-1 fn z",
            "new name.rs:1-1 fn kept",
            "new name.rs:2-2 fn edited",
            "same.rs:1-2 fn f",
            "same.rs:1-3 fn f",
            "type.rs:1-1 fn regular",
            "한글 이름.rs:1-7 fn outer",
            "한글 이름.rs:2-6 fn inner",
        ]
    );
    assert_eq!(v["skipped"]["unsupported_language"], 0);
}

#[test]
fn changed_lines_old_blob_limit() {
    let d = Dir::repo("old-blob-limit");
    let limit = lean_core::MAX_FILE_BYTES as usize;
    let large = vec![b' '; limit + 1];
    d.write("large.rs", &large);
    d.write("at limit.rs", &large[..limit]);
    let base = d.commit();
    d.write("large.rs", "fn skipped() {}\n");
    d.write("at limit.rs", "fn included() {}\n");
    let head = d.commit();
    let args = ["pr-context", &base, "--rev", &head, "--changed-lines"];
    let v = known(&d.0, &args);
    assert_eq!(v["skipped"]["size"], 1);
    assert_eq!(rows(&v), ["at limit.rs:1-1 fn included"]);

    // A global pathspec setting conflicts with --literal-pathspecs on ls-tree.
    let out = command(BIN)
        .arg("facts")
        .args(args)
        .current_dir(&d.0)
        .env("PATH", common::git_only_path())
        .env("GIT_GLOB_PATHSPECS", "1")
        .output()
        .unwrap();
    assert_eq!(json(&out), v);
    assert!(out.status.success());
}

#[test]
fn changed_lines_skips() {
    let d = Dir::repo("line-skips");
    let base = d.commit();
    d.write("notes.txt", "text");
    d.write("bad.rs", [255]);
    d.write("huge.js", vec![b' '; 8 * 1024 * 1024 + 1]);
    std::os::unix::fs::symlink("ok.rs", d.0.join("link.rs")).unwrap();
    d.write("ok.rs", "fn found() {}\n");
    let deep: String = (1..=384).map(|i| format!("{}x\n", " ".repeat(i))).collect();
    d.write("deep.py", format!("def hidden(): pass\n{deep}"));
    let head = d.commit();
    let v = known(
        &d.0,
        &["pr-context", &base, "--rev", &head, "--changed-lines"],
    );
    assert_eq!(rows(&v), ["ok.rs:1-1 fn found"]);
    assert_eq!(
        v["skipped"],
        serde_json::json!({
            "unsupported_language": 1, "unsupported_kind": 1, "size": 1,
            "encoding": 1, "python_indentation": 1
        })
    );
}

#[test]
fn changed_lines_failures() {
    let d = Dir::repo("line-missing");
    d.write("file.rs", "fn before() {}\n");
    let base = d.commit();
    d.write("file.rs", "fn after() {}\n");
    let head = d.commit();
    let disk = known(&d.0, &["pr-context", &base, "--changed-lines"]);
    assert_eq!(
        disk,
        known(
            &d.0,
            &["pr-context", &base, "--rev", &head, "--changed-lines"]
        )
    );

    // Make the blobs available only via a local promisor. No object may be fetched.
    git(&d.0, &["config", "uploadpack.allowFilter", "true"]);
    let other = Dir::new("line-blobless");
    let url = format!("file://{}", d.0.display());
    git(
        &other.0,
        &[
            "clone",
            "-q",
            "--filter=blob:none",
            "--no-checkout",
            &url,
            ".",
        ],
    );
    git(&other.0, &["config", "protocol.file.allow", "always"]);
    let missing = || {
        let out = command("git")
            .current_dir(&other.0)
            .env("GIT_ALLOW_PROTOCOL", "")
            .env("GIT_NO_LAZY_FETCH", "1")
            .args(["rev-list", "--objects", "--all", "--missing=print"])
            .output()
            .unwrap();
        assert!(out.status.success());
        String::from_utf8(out.stdout).unwrap()
    };
    let before = missing();
    assert_eq!(before.lines().filter(|s| s.starts_with('?')).count(), 2);
    let args = ["pr-context", &base, "--rev", &head, "--changed-lines"];
    assert!(reason(&other.0, &args).starts_with("git-failed:"));
    assert_eq!(missing(), before);

    // The head is readable but the old side needed for its hunk is missing.
    let old = git(&d.0, &["rev-parse", &format!("{base}:file.rs")]);
    fs::remove_file(d.0.join(".git/objects").join(&old[..2]).join(&old[2..])).unwrap();
    assert!(reason(&d.0, &args).starts_with("git-failed:"));
}

#[test]
fn trait_signatures_and_typescript_property_functions_are_definitions() {
    let d = Dir::repo("trait-and-pair");
    d.write(
        "job.rs",
        "trait Task {\n    fn run(&self);\n}\nstruct Job;\nimpl Task for Job { fn run(&self) {} }\n",
    );
    d.write("table.ts", "export const table = { pairTs: () => 1 };\n");
    d.write("call.tsx", "function useTable() { table.pairTs(); }\n");
    d.commit();
    let at = known(&d.0, &["at", "job.rs:2"]);
    assert_eq!(
        rows(&at),
        ["job.rs:1-3 iface Task", "job.rs:2-2 method run"]
    );
    assert_eq!(at["symbols"][1]["owner"], "Task");
    assert_eq!(known(&d.0, &["callers", "run"])["defs"], 2);
    let callers = known(&d.0, &["callers", "pairTs"]);
    assert_eq!(rows(&callers), ["call.tsx:1 fn useTable ?"]);
    let callees = known(&d.0, &["callees", "useTable", "--rev", "HEAD"]);
    assert_eq!(rows(&callees), ["table.ts:1 fn pairTs ?"]);
}

#[test]
fn shell_edges_stay_in_their_language_on_disk_and_at_a_revision() {
    let d = Dir::repo("shell");
    d.write("lib.bash", "function shared { :; }\n");
    d.write("lib.rs", "fn shared() {}\nfn only_rust() {}\n");
    let base = d.commit();
    d.write("run.sh", "run-job() { shared; only_rust; }\n");
    let head = d.commit();
    for rev in [&[][..], &["--rev", head.as_str()]] {
        let query = |args: &[&str]| known(&d.0, &[args, rev].concat());
        assert_eq!(rows(&query(&["at", "run.sh:1"])), ["run.sh:1-1 fn run-job"]);
        let callers = query(&["callers", "shared", "--calls"]);
        assert_eq!(callers["defs"], 2);
        assert_eq!(callers["skipped"]["unsupported_language"], 0);
        assert_eq!(rows(&callers), ["run.sh:1 fn run-job"]);
        assert_eq!(
            rows(&query(&["callees", "run-job"])),
            ["lib.bash:1 fn shared"]
        );
        let changed = query(&["pr-context", &base, "--changed-lines"]);
        assert_eq!(changed["skipped"]["unsupported_language"], 0);
        assert_eq!(rows(&changed), ["run.sh:1-1 fn run-job"]);
        d.write("run.sh", "");
    }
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
fn callers_limit_only_ambiguous_rows() {
    let d = Dir::repo("callers-limit");
    d.write(
        "a.rs",
        "fn target() {}\nfn first() { x.target(); x.target(); }\n",
    );
    let mut middle = String::new();
    for i in 0..100 {
        middle.push_str(&format!("fn certain{i}() {{ target(); }}\n"));
        middle.push_str(&format!("fn maybe{i}() {{ x.target(); }}\n"));
    }
    d.write("b.rs", middle);
    d.write("z.rs", "fn last() { x.target(); target(); }\n");
    d.commit();

    let ask = |args: &[&str], omitted: usize| {
        let args = [&["callers", "target"], args].concat();
        let disk = alean(&d.0, &args);
        let rev = alean(&d.0, &[args, vec!["--rev", "HEAD"]].concat());
        assert!(disk.status.success() && rev.status.success());
        assert_eq!(disk.stdout, rev.stdout);
        assert_eq!(disk.stderr, rev.stderr);
        let v = json(&disk);
        if omitted == 0 {
            assert!(disk.stderr.is_empty());
            assert!(v.get("total").is_none() && v.get("has_more").is_none());
            assert_eq!(v.as_object().unwrap().len(), 10);
        } else {
            let note = String::from_utf8(disk.stderr).unwrap();
            assert!(note.contains(&format!("{omitted} ambiguous")) && note.contains("--all"));
            assert_eq!(v["total"], 202);
            assert_eq!(v["has_more"], true);
            assert_eq!(v.as_object().unwrap().len(), 12);
        }
        assert!(v.get("omitted").is_none());
        v
    };
    let all = ask(&["--all"], 0);
    let rows = all["symbols"].as_array().unwrap();
    assert_eq!(rows.len(), 202);
    assert_eq!(rows[0]["path"], "a.rs");
    assert_eq!(rows[201]["path"], "z.rs");
    assert_eq!(rows[201]["ambiguous"], false);
    for (i, row) in rows[1..201].iter().enumerate() {
        assert_eq!(row["path"], "b.rs");
        assert_eq!(row["line"], i + 1);
        assert_eq!(row["ambiguous"], i % 2 == 1);
    }
    assert_eq!(ask(&["--limit", "101"], 0), all);
    let mut expected = rows.clone();
    expected.remove(200);
    assert_eq!(ask(&[], 1)["symbols"].as_array().unwrap(), &expected);
    expected.retain(|r| r["ambiguous"] == false);
    assert_eq!(expected.len(), 101);
    assert_eq!(
        ask(&["--limit", "0"], 101)["symbols"].as_array().unwrap(),
        &expected
    );
    expected.insert(0, rows[0].clone());
    assert_eq!(
        ask(&["--limit", "1"], 100)["symbols"].as_array().unwrap(),
        &expected
    );

    // Exactly 100 ambiguous callers, plus 101 certain ones.
    d.write("a.rs", "fn target() {}\n");
    d.commit();
    assert_eq!(ask(&[], 0), ask(&["--all"], 0));
    assert_eq!(ask(&[], 0)["symbols"].as_array().unwrap().len(), 201);
}

#[test]
fn callers_calls_gives_the_lines_and_what_was_not_read() {
    let d = Dir::repo("callers-calls");
    let source = |test: &str| format!("export function allowed(n) {{\n  return {test};\n}}\n");
    let head = "import { allowed } from '../src/p.js';\n\n";
    d.write("src/p.js", source("n > 3"));
    d.write(
        "tests/p.test.js",
        format!(
            "{head}check(allowed(4));\ncheck(x.allowed(5));\ncheck(allowed(1), x.allowed(2));\n"
        ),
    );
    d.write("notes.txt", "allowed(1)\n");
    d.commit();
    let ask = |name: &str, args: &[&str]| {
        let args = [&["callers", name, "--calls"], args].concat();
        let disk = alean(&d.0, &args);
        let rev = alean(&d.0, &[args, vec!["--rev", "HEAD"]].concat());
        assert_eq!(disk.stdout, rev.stdout);
        let v = json(&disk);
        let code = if v["status"] == "known" { 0 } else { 3 };
        assert_eq!(disk.status.code(), Some(code));
        assert_eq!(rev.status.code(), Some(code));
        assert_eq!(v["skipped"]["unsupported_language"], 1, "{v}");
        v
    };

    // The place of a call at file scope, which survives an inverted body.
    let first = ask("allowed", &[]);
    assert_eq!(
        first["symbols"],
        serde_json::json!([{
            "name": "<file-scope>", "kind": "modscope", "path": "tests/p.test.js",
            "line": 1, "ambiguous": false,
            "calls": [
                { "line": 3, "ambiguous": false },
                { "line": 4, "ambiguous": true },
                { "line": 5, "ambiguous": false },
            ],
        }])
    );
    assert_eq!((&first["defs"], &first["floor"]), (&1.into(), &true.into()));
    d.write("src/p.js", source("n <= 3"));
    d.commit();
    assert_eq!(ask("allowed", &[])["symbols"], first["symbols"]);

    // Without the flag the answer keeps its fields.
    let mut plain = ask("allowed", &[]);
    plain.as_object_mut().unwrap().remove("skipped");
    let row = plain["symbols"][0].as_object_mut().unwrap();
    row.remove("calls");
    assert_eq!(known(&d.0, &["callers", "allowed"]), plain);

    // The named import still settles the plain calls after a second definition appears.
    d.write("src/q.js", source("true"));
    d.commit();
    let v = ask("allowed", &[]);
    assert_eq!(v["defs"], 2);
    assert_eq!(v["symbols"], first["symbols"]);
    // The owner and the definitions belong to a chosen definition.
    assert!(v.get("definitions").is_none() && v["symbols"][0].get("owner").is_none());
    assert_eq!(ask("allowed", &["--limit", "0"]), v);
    let v = ask("allowed", &["--in", "src/p.js"]);
    assert_eq!(v["definitions"].as_array().unwrap().len(), 1);
    // A chosen definition leaves out the calls whose receiver is unknown, as it always did.
    assert_eq!(v["symbols"][0]["calls"].as_array().unwrap().len(), 2);
    fs::remove_file(d.0.join("src/q.js")).unwrap();

    // Cut lines are counted, and --all gives them.
    d.write(
        "tests/p.test.js",
        format!("{head}{}", "allowed(4);\n".repeat(21)),
    );
    d.commit();
    let v = ask("allowed", &[]);
    let row = &v["symbols"][0];
    assert_eq!(row["calls"].as_array().unwrap().len(), 20);
    assert_eq!(row["calls"][19]["line"], 22);
    assert_eq!(row["calls_total"], 21);
    let v = ask("allowed", &["--all"]);
    let row = &v["symbols"][0];
    assert_eq!(row["calls"].as_array().unwrap().len(), 21);
    assert!(row.get("calls_total").is_none());

    // No call found is a known answer, a renamed definition is not.
    d.write("tests/p.test.js", format!("{head}check(true);\n"));
    d.commit();
    let v = ask("allowed", &[]);
    assert_eq!(v["symbols"], serde_json::json!([]));
    assert_eq!((&v["defs"], &v["floor"]), (&1.into(), &true.into()));
    assert!(v.get("has_more").is_none() && v.get("total").is_none());
    d.write("tests/p.test.js", format!("{head}check(allowed(4));\n"));
    d.write("src/p.js", source("n <= 3").replace("allowed", "permitted"));
    d.commit();
    let v = ask("allowed", &[]);
    assert_eq!(v["status"], "unknown");
    assert_eq!(v["reason"], "symbol-not-found");
    assert!(v.get("symbols").is_none() && v.get("floor").is_none());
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
fn symbol_miss_diagnostics() {
    let d = Dir::repo("miss-hint");
    d.write("defs.py", "def render(): pass\ndef lender(): pass\ndef tender(): pass\ndef sender(): pass\ndef vendor(): pass\ndef sender2(): pass\ndef vendor2(): pass\n");
    d.write(
        "other.py",
        "def y(): pass\ndef sender(): pass\nexternal()\n",
    );
    d.write("use.py", "external(); obj.external()\n");
    // A definitions-only search skips a file with the name only after a dot.
    d.write("more.py", "obj.external()\n");
    let head = d.commit();
    for verb in ["callers", "callees"] {
        for (name, count) in [("vender", 0), ("external", 4), ("nowhere", 0), ("x", 0)] {
            let disk = alean(&d.0, &[verb, name]);
            let rev = alean(&d.0, &[verb, name, "--rev", "HEAD"]);
            let similar = if name == "vender" {
                r#"
  "similar": [
    "lender",
    "render",
    "sender",
    "tender",
    "vendor"
  ],"#
            } else {
                ""
            };
            // Complete miss, including field order and final newline.
            let expected = format!(
                r#"{{
  "v": 1,
  "kind": "lean.facts",
  "query": {{
    "verb": "{verb}",
    "arg": "{name}"
  }},
  "status": "unknown",
  "reason": "symbol-not-found",{similar}
  "calls_by_name": {count},
  "root": {},
  "head": "{head}",
  "engine": "native {}",
  "skipped": {{
    "unsupported_language": 0,
    "unsupported_kind": 0,
    "size": 0,
    "encoding": 0,
    "python_indentation": 0
  }}
}}
"#,
                serde_json::to_string(&d.0).unwrap(),
                env!("CARGO_PKG_VERSION")
            );
            for out in [&disk, &rev] {
                assert_eq!(out.status.code(), Some(3));
                assert_eq!(std::str::from_utf8(&out.stdout).unwrap(), expected);
            }
            assert_eq!(disk.stderr, rev.stderr);
            let note = String::from_utf8(disk.stderr).unwrap();
            assert!(
                note.contains(&format!("at least {count} calls by name {name:?}")),
                "{note}"
            );
            if name == "vender" {
                assert!(
                    note.ends_with("\"lender\", \"render\", \"sender\", \"tender\", \"vendor\"\n"),
                    "{note}"
                );
            } else {
                assert!(!note.contains("similar"), "{note}");
            }
        }
        let qualified = alean(&d.0, &[verb, "Type.external"]);
        assert_eq!(json(&qualified)["calls_by_name"], 4);
        assert!(
            String::from_utf8(qualified.stderr)
                .unwrap()
                .contains("at least 4 calls by member name \"external\"")
        );
        let long = alean(&d.0, &[verb, &"x".repeat(1000)]);
        assert_eq!(long.status.code(), Some(3));
        let v = json(&long);
        assert_eq!(v["calls_by_name"], 0);
        assert!(v.get("similar").is_none() && v.get("similar_complete").is_none());
        assert!(long.stderr.len() < 180);
    }
}

/// The search for close names has 500 ms, too little to parse this file.
#[test]
fn an_unfinished_search_is_marked_in_the_answer() {
    let d = Dir::repo("miss-timeout");
    d.write("big.py", "def vendor(): pass\n".repeat(400_000));
    d.commit();
    for verb in ["callers", "callees"] {
        let out = alean(&d.0, &[verb, "vender"]);
        let v = json(&out);
        assert_eq!(v["reason"], "symbol-not-found");
        assert_eq!(v["similar_complete"], false, "{v}");
        assert!(v.get("similar").is_none(), "{v}");
        assert_eq!(v["calls_by_name"], 0);
        let note = String::from_utf8(out.stderr).unwrap();
        assert!(note.contains("ran out of time"), "{note}");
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
        let miss = json(&alean(&d.0, &[&["at", "a.rs:1"], rev].concat()));
        for absent in ["similar", "similar_complete", "calls_by_name"] {
            assert!(miss.get(absent).is_none(), "{miss}");
        }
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
        &["callers", "a", "--all", "--limit", "100"],
        &["callers", "a", "--limit", "-1"],
        &["callees", "a", "--limit", "1"],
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
            &["callers", "run", "--in", file],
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

#[test]
fn js_callers_settle_plain_calls_against_the_selected_tree() {
    let d = Dir::repo("js-callers");
    d.write("src/a.ts", "export function load() {}\nload();");
    d.write("src/other.ts", "export const load = () => {};\nload();");
    // A separate syntax error does not erase an intact direct export.
    d.write(
        "lib/index.jsx",
        "export function load() {}\nconst broken = ;",
    );
    for (file, code) in [
        ("exact.js", "import { load } from './a.ts'; load();"),
        ("alias.tsx", "import { load as get } from './a.js'; get();"),
        ("ext.mjs", "import { load } from '../src/./a'; load();"),
        ("other.js", "import { load } from './other.ts'; load();"),
        ("index.ts", "import { load } from '../lib'; load();"),
        ("maybe.ts", "import { load } from './missing'; load();"),
    ] {
        d.write(&format!("src/{file}"), code);
    }
    let rev = d.commit();
    let ask = |args: &[&str]| {
        let args = [&["callers", "load", "--calls"], args].concat();
        let disk = known(&d.0, &args);
        assert_eq!(disk, known(&d.0, &[args, vec!["--rev", &rev]].concat()));
        rows(&disk)
    };
    let confirmed = [
        "src/a.ts:1 modscope <file-scope>",
        "src/alias.tsx:1 modscope <file-scope>",
        "src/exact.js:1 modscope <file-scope>",
        "src/ext.mjs:1 modscope <file-scope>",
    ];
    assert_eq!(ask(&["--in", "src/a.ts", "--limit", "0"]), confirmed);
    let mut all = confirmed.to_vec();
    all.push("src/maybe.ts:1 modscope <file-scope> ?");
    assert_eq!(ask(&["--in", "src/a.ts"]), all);
    assert_eq!(
        ask(&["--in", "src/other.ts", "--limit", "0"]),
        [
            "src/other.js:1 modscope <file-scope>",
            "src/other.ts:1 modscope <file-scope>",
        ]
    );
    let bare = ask(&["--limit", "0"]);
    assert_eq!(bare.len(), 7);
    assert_eq!(bare[4], "src/index.ts:1 modscope <file-scope>");

    // A competing path need not contain the word being looked up.
    d.write("src/a.tsx", "export const unrelated = 1;");
    d.commit();
    let args = ["callers", "load", "--in", "src/a.ts", "--limit", "0"];
    assert_eq!(rows(&known(&d.0, &args)), [confirmed[0], confirmed[2]]);
    assert_eq!(
        rows(&known(&d.0, &[&args[..], &["--rev", &rev]].concat())),
        confirmed
    );
    d.write("src/a.js", "export function load() {}");
    d.commit();
    assert_eq!(
        rows(&known(
            &d.0,
            &["callers", "load", "--in", "src/a.js", "--limit", "0"]
        )),
        [confirmed[1]]
    );
}

#[test]
fn js_callers_keep_directory_imports_ambiguous_with_a_package_manifest() {
    let d = Dir::repo("js-package");
    d.write("src/pk/real.ts", "export function load() {}");
    d.write("src/pk/index.ts", "export function load() {}");
    d.write("src/use.ts", "import { load } from './pk'; load();");
    let before = d.commit();
    d.write("src/pk/package.json", r#"{"main":"./real.ts"}"#);
    d.commit();

    for file in ["src/pk/real.ts", "src/pk/index.ts"] {
        let args = ["callers", "load", "--in", file];
        let disk = known(&d.0, &args);
        assert_eq!(rows(&disk), ["src/use.ts:1 modscope <file-scope> ?"]);
        assert_eq!(known(&d.0, &[&args[..], &["--rev", "HEAD"]].concat()), disk);
    }
    let old = known(
        &d.0,
        &[
            "callers",
            "load",
            "--in",
            "src/pk/index.ts",
            "--rev",
            &before,
        ],
    );
    assert_eq!(rows(&old), ["src/use.ts:1 modscope <file-scope>"]);
}

#[test]
fn js_callers_keep_reassigned_names_ambiguous() {
    let d = Dir::repo("js-reassigned");
    d.write("a.ts", "export function load() {}");
    let cases = [
        ("assign.js", "load = real"),
        ("member.ts", "load = A.load"),
        ("object.js", "({ load } = A)"),
        ("nested.ts", "({ fn: [load] } = { fn: [real] })"),
        ("array.js", "[load = real] = []"),
        ("logical.ts", "load ||= real"),
        ("parens.js", "(load) = real"),
        ("loop.js", "for (load of [real]) {}"),
        ("cast.ts", "(<any>load) = real"),
        ("as.ts", "(load as any) = real"),
    ];
    for (file, assignment) in cases {
        d.write(
            file,
            format!(
                "import {{ load as real }} from './a'; import * as A from './a';\n\
             let load = function () {{ return 0 }}; {assignment};\n\
             export function f() {{ return load() }}"
            ),
        );
    }
    d.write("member.js", "function load() {} obj.load = other; load();");
    d.commit();
    let v = known(&d.0, &["callers", "load", "--in", "a.ts", "--calls"]);
    assert_eq!(rows(&v).len(), cases.len(), "{v}");
    for row in v["symbols"].as_array().unwrap() {
        assert_eq!(row["name"], "f", "{row}");
        assert_eq!(row["ambiguous"], true, "{row}");
        assert_eq!(row["calls"][0]["ambiguous"], true, "{row}");
    }
    assert_eq!(
        rows(&known(&d.0, &["callers", "load", "--limit", "0"])),
        ["member.js:1 modscope <file-scope>"]
    );
}

#[test]
fn js_callers_require_a_named_value_export_from_the_target() {
    let d = Dir::repo("js-exports");
    d.write("a.ts", "export function load() {}");
    d.write(
        "mix.js",
        "function load() { return 5 } const A = require('./a'); module.exports = { load: A.load };",
    );
    d.write("local.ts", "function load() {} export { load };");
    d.write(
        "inner.ts",
        "function load() {} export namespace N { function load() {} export { load }; }",
    );
    d.write("alias.ts", "function load() {} export { load as other };");
    d.write("default.ts", "export default function load() {}");
    d.write("type.ts", "function load() {} export type { load };");
    d.write("inline.ts", "function load() {} export { type load };");
    d.write(
        "changed.ts",
        "import {load as real} from './a'; export let load = () => 0; load = real;",
    );
    for name in [
        "mix", "local", "alias", "default", "type", "inline", "changed", "inner",
    ] {
        d.write(
            &format!("use-{name}.ts"),
            format!("import {{load}} from './{name}'; load();"),
        );
    }
    d.commit();
    let doubtful = [
        "use-alias.ts:1 modscope <file-scope> ?",
        "use-changed.ts:1 modscope <file-scope> ?",
        "use-default.ts:1 modscope <file-scope> ?",
        "use-inline.ts:1 modscope <file-scope> ?",
        "use-inner.ts:1 modscope <file-scope> ?",
        "use-mix.ts:1 modscope <file-scope> ?",
        "use-type.ts:1 modscope <file-scope> ?",
    ];
    for args in [&[][..], &["--rev", "HEAD"]] {
        for file in ["a.ts", "mix.js"] {
            let v = known(
                &d.0,
                &[&["callers", "load", "--in", file][..], args].concat(),
            );
            assert_eq!(rows(&v), doubtful);
        }
        let v = known(
            &d.0,
            &[
                &["callers", "load", "--in", "local.ts", "--limit", "0"][..],
                args,
            ]
            .concat(),
        );
        assert_eq!(rows(&v), ["use-local.ts:1 modscope <file-scope>"]);
    }
}

#[test]
fn js_callers_keep_doubtful_bindings() {
    let d = Dir::repo("js-doubt");
    d.write("a.ts", "export function load() {}");
    d.write("b.ts", "export function load() {}");
    d.write("barrel.ts", "export { load } from './b';");
    d.write("forward.ts", "function load() {} export {load} from './a';");
    d.write("star.ts", "function load() {} export * from './a';");
    d.write("nested.ts", "function outer() { function load() {} }");
    d.write("prop.ts", "const api = { load: () => {} };");
    let cases = [
        "import {load} from './b'; function f(load: any) {}",
        "import {load} from './a'; function f() { const load = x; }",
        "import {load} from './b'; function f() { function load() {} }",
        "import {load} from './b'; const f = load => 1;",
        "import {load} from './b'; const f = ({x: [load]}) => 1;",
        "import {load} from './b'; try {} catch ({load}) {}",
        "import {load} from './b'; for (const load of xs) {}",
        "import {load} from './b'; import {other as load} from './a';",
        "import {load} from './b'; import load from './a';",
        "import {load} from './b'; import * as load from './a';",
        "import {load} from './barrel';",
        "import {load} from './forward';",
        "import {load} from './star';",
        "import {load} from './b'; function f(...load: any[]) {}",
        "import {load} from './b'; function f(load = fallback) {}",
        "import {load} from './b'; const f = function load() {};",
        "import {load} from './b'; function f() { class load {} }",
        "import {load} from './b'; function f() { const {x: load} = obj; }",
        "import {load} from './b'; function f() { const {load = fallback} = obj; }",
        "import {load} from './nested';",
        "import {load} from './prop';",
        "import {load} from 'b';",
        "import load from './b';",
        "import type {load} from './b';",
        "import {type load} from './b';",
        "import {load} from './missing';",
        "import {load} from './b'; const broken = ;",
        "import {load} from '../b';",
        "const {load} = await import('./b');",
        "function load() {} function f(load: any) {}",
    ];
    for (i, setup) in cases.iter().enumerate() {
        d.write(&format!("case{i}.ts"), format!("{setup}\nload();"));
    }
    d.write("namespace.js", "import * as api from './b'; api.load();");
    d.write(
        "alias.js",
        "import {load as get} from './b'; function f(get) {} get();",
    );
    d.commit();
    for args in [&[][..], &["--in", "a.ts"]] {
        let v = known(&d.0, &[&["callers", "load", "--calls"][..], args].concat());
        let expected = cases.len() + 1 + usize::from(args.is_empty());
        assert_eq!(rows(&v).len(), expected, "{:?}", rows(&v));
        for row in v["symbols"].as_array().unwrap() {
            assert_eq!(row["ambiguous"], true, "{row}");
            assert_eq!(row["calls"][0]["ambiguous"], true, "{row}");
        }
    }
}

#[test]
fn explicit_import_aliases_settle_only_js_callers() {
    let d = Dir::repo("named-alias");
    d.write("lib.js", "export function taskJs() {}\n");
    d.write("lib.py", "def taskPy(): pass\n");
    d.write("run.ts", "import { taskJs as job } from './lib';\nfunction doTs() { job(); }\nfunction unrelated() { x.job(); }\n");
    d.write("types.ts", "import type { taskJs as T } from './lib';\nimport { type taskJs as U } from './lib';\nfunction nope() { T(); U(); }\n");
    d.write(
        "run.js",
        "import { taskJs as other } from './lib';\nfunction doJs() { other(); }\n",
    );
    d.write(
        "run.py",
        "from lib import taskPy as job\ndef doPy(): job()\ndef unrelated(): x.job()\n",
    );
    d.commit();
    for (name, callers) in [("taskJs", &["doJs", "doTs"][..]), ("taskPy", &["doPy"][..])] {
        let edges = known(&d.0, &["callers", name, "--calls", "--rev", "HEAD"]);
        let rows = edges["symbols"].as_array().unwrap();
        assert_eq!(rows.len(), callers.len(), "{edges}");
        for (row, caller) in rows.iter().zip(callers) {
            assert_eq!(row["name"], *caller);
            assert_eq!(row["ambiguous"], name == "taskPy");
            assert_eq!(row["calls"][0]["line"], 2);
            let direct = known(&d.0, &["callees", caller]);
            assert_eq!(direct["symbols"].as_array().unwrap().len(), 1, "{direct}");
            assert_eq!(direct["symbols"][0]["name"], name);
            assert_eq!(direct["symbols"][0]["ambiguous"], true);
        }
    }
}

#[test]
fn extensionless_shell_uses_the_selected_tree() {
    let d = Dir::repo("shebang");
    d.write("lib", "#!/bin/sh\nwork() { :; }\n");
    let base = d.commit();
    // These are regular non-executable files. Only the basename matters.
    d.write("bin.v1/task", "#!/usr/bin/env bash\r\nrun() { work; }\r\n");
    let head = d.commit();
    for rev in [&[][..], &["--rev", &head]] {
        let query = |args: &[&str]| known(&d.0, &[args, rev].concat());
        assert_eq!(
            rows(&query(&["at", "bin.v1/task:2"])),
            ["bin.v1/task:2-2 fn run"]
        );
        assert_eq!(rows(&query(&["callers", "work"])), ["bin.v1/task:2 fn run"]);
        assert_eq!(rows(&query(&["callees", "run"])), ["lib:2 fn work"]);
        let changed = query(&["pr-context", &base, "--changed-lines"]);
        assert_eq!(rows(&changed), ["bin.v1/task:2-2 fn run"]);
        assert_eq!(changed["skipped"]["unsupported_language"], 0);
        if rev.is_empty() {
            d.write("bin.v1/task", "#!/usr/bin/env python3\nrun() { work; }\n");
            assert_eq!(reason(&d.0, &["at", "bin.v1/task:2"]), "file-not-read");
        }
    }
}

#[test]
fn non_shell_or_ambiguous_shebangs_stay_unread() {
    let d = Dir::repo("shebang-skips");
    d.write("entry.py", "#!/bin/sh\ndef start(): pass\n");
    let skipped = [
        ("notes.txt", "#!/bin/bash"),
        (".profile", "#!/bin/sh"),
        ("later", "\n#!/bin/sh"),
        ("opts", "#!/usr/bin/env -S bash"),
        ("other", "#!/usr/bin/env zsh"),
        ("prefix", "#!/bin/shim"),
    ];
    for (path, first) in skipped {
        d.write(path, format!("{first}\nstart() {{ :; }}\n"));
    }
    std::os::unix::fs::symlink("entry.py", d.0.join("link")).unwrap();
    d.commit();
    for rev in [&[][..], &["--rev", "HEAD"]] {
        let v = known(&d.0, &[&["callers", "start", "--calls"], rev].concat());
        assert_eq!(v["defs"], 1);
        assert_eq!(v["skipped"]["unsupported_language"], skipped.len());
        assert_eq!(v["skipped"]["unsupported_kind"], 1);
    }
}

#[test]
fn extensions_follow_the_files_each_facts_query_reached() {
    let d = Dir::repo("extensions");
    d.write("known.rs", "fn entry() {}\n");
    d.write("notes.md", "before\n");
    let base = d.commit();
    d.write("one.test.swift", "one\n");
    d.write("two.swift", "two\n");
    d.write("more.MD", "after\n");
    d.write("dir.v1/README", "plain\n");
    d.write("dir.v1/script", "#!/bin/sh\nwork() { :; }\n");
    d.write("bad.rs", [255]);
    std::os::unix::fs::symlink("one.test.swift", d.0.join("link.swift")).unwrap();
    let head = d.commit();
    d.write("untracked.sql", "select 1;\n");
    d.write(".git/info/exclude", "*.ignored\n");
    d.write("hidden.ignored", "ignored\n");

    let check = |v: Value, expected: Value| {
        let total: u64 = expected
            .as_object()
            .unwrap()
            .values()
            .map(|n| n.as_u64().unwrap())
            .sum();
        assert_eq!(v["unsupported_extensions"], expected, "{v}");
        assert_eq!(v["skipped"]["unsupported_language"], total);
        assert!(v["skipped"].get("unsupported_extensions").is_none());
    };
    let all = serde_json::json!({".swift":2, ".md":1, ".MD":1, "(none)":1});
    for rev in [&[][..], &["--rev", &head]] {
        let query = |args: &[&str]| known(&d.0, &[args, rev].concat());
        let plain = query(&["callers", "entry"]);
        assert!(plain.get("unsupported_extensions").is_none());
        assert!(plain.get("skipped").is_none());
        check(query(&["callers", "entry", "--extensions"]), all.clone());
        let miss = alean(
            &d.0,
            &[&["callees", "absent", "--extensions"], rev].concat(),
        );
        assert_eq!(miss.status.code(), Some(3));
        assert_eq!(json(&miss)["reason"], "symbol-not-found");
        check(json(&miss), all.clone());
        check(
            query(&["at", "known.rs:1", "--extensions"]),
            serde_json::json!({}),
        );
        let unread = alean(
            &d.0,
            &[&["at", "two.swift:1", "--extensions"], rev].concat(),
        );
        assert_eq!(json(&unread)["reason"], "file-not-read");
        check(json(&unread), serde_json::json!({".swift":1}));
        let mut changed = serde_json::json!({".swift":2, ".MD":1, "(none)":1});
        if rev.is_empty() {
            changed[".sql"] = 1.into();
        }
        check(
            query(&["pr-context", &base, "--extensions"]),
            changed.clone(),
        );
        check(
            query(&["pr-context", &base, "--extensions", "--changed-lines"]),
            changed,
        );
    }
    let refused = alean(
        &d.0,
        &[
            "callers",
            "entry",
            "--rev",
            "missing-revision",
            "--extensions",
        ],
    );
    assert_eq!(refused.status.code(), Some(3));
    assert!(json(&refused).get("unsupported_extensions").is_none());
}

#[test]
fn python_stubs_add_definitions_and_can_make_calls_ambiguous() {
    let d = Dir::repo("python-stubs");
    d.write("api.py", "def task(): return 1\n");
    d.write("run.py", "def run(): task(); stub_only()\n");
    d.write("other.pyw", "def stub_only(): pass\n");
    let base = d.commit();
    d.write(
        "api.pyi",
        "def task() -> int: ...\ndef stub_only() -> None: ...\nclass Job:\n    def step(self) -> int: ...\n",
    );
    let head = d.commit();
    for rev in [&[][..], &["--rev", &head]] {
        let query = |args: &[&str]| known(&d.0, &[args, rev].concat());
        let at = query(&["at", "api.pyi:4"]);
        assert_eq!(rows(&at), ["api.pyi:3-4 cls Job", "api.pyi:4-4 fn step"]);
        assert_eq!(at["symbols"][1]["owner"], "Job");
        let callers = query(&["callers", "task", "--calls"]);
        assert_eq!(callers["defs"], 2);
        assert_eq!(rows(&callers), ["run.py:1 fn run ?"]);
        assert_eq!(callers["skipped"]["unsupported_language"], 1);
        assert_eq!(rows(&query(&["callers", "stub_only"])), ["run.py:1 fn run"]);
        assert_eq!(
            rows(&query(&["callees", "run"])),
            [
                "api.py:1 fn task ?",
                "api.pyi:1 fn task ?",
                "api.pyi:2 fn stub_only"
            ]
        );
        assert_eq!(
            rows(&query(&["pr-context", &base, "--changed-lines"])),
            [
                "api.pyi:1-1 fn task",
                "api.pyi:2-2 fn stub_only",
                "api.pyi:3-4 cls Job",
                "api.pyi:4-4 fn step"
            ]
        );
    }
}

#[test]
fn rust_imports_hint_at_original_names_for_plain_calls_only() {
    let d = Dir::repo("rust-renames");
    d.write("api.rs", "pub fn save() {}\npub fn load() {}\n");
    d.write("other.py", "def save(): pass\n");
    d.write("main.rs", "use crate::api::{save as write, load as read};\nfn run() { write(); read(); }\nfn ignore() { other.write(); other::read(); }\n");
    let rev = d.commit();
    for tree in [&[][..], &["--rev", &rev]] {
        let query = |args: &[&str]| known(&d.0, &[args, tree].concat());
        for name in ["save", "load"] {
            let callers = query(&["callers", name, "--in", "api.rs", "--calls"]);
            assert_eq!(rows(&callers), ["main.rs:2 fn run ?"]);
            assert_eq!(callers["symbols"][0]["calls"][0]["line"], 2);
        }
        assert_eq!(
            rows(&query(&["callees", "run"])),
            ["api.rs:1 fn save ?", "api.rs:2 fn load ?"]
        );
        if tree.is_empty() {
            d.write("main.rs", "");
        }
    }
}
