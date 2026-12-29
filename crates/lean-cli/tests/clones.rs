//! Exercise both clone views in a plain directory with no Git or engine on PATH, and what is
//! read in a git work tree (#95).
mod common;

use serde_json::Value;
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::Output,
};

use common::{git_only_path, git_path};

struct Dir(PathBuf);

impl Dir {
    fn new(case: &str) -> Self {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("clones-{case}-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        fs::create_dir(dir.join("test")).unwrap();
        Self(dir)
    }

    fn run(&self, args: &[&str], code: i32) -> Output {
        let out = common::command(env!("CARGO_BIN_EXE_alean"))
            .current_dir(&self.0)
            .env("PATH", "")
            .args(args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(code), "{out:?}");
        out
    }

    /// Runs git in `dir` below the fixture.
    fn git(&self, dir: &str, args: &[&str]) {
        let out = common::command(git_path())
            .arg("-C")
            .arg(self.0.join(dir))
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
    }

    /// Writes a file with one function body, the same in every file.
    fn copy(&self, path: &str) {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            path,
            format!("function f(x) {{ {} }}", "ping(1);".repeat(12)),
        )
        .unwrap();
    }

    /// `clones dir --json` with git, and nothing else, on PATH.
    fn clones(&self, dir: &str, code: i32) -> Value {
        let out = common::command(env!("CARGO_BIN_EXE_alean"))
            .current_dir(&self.0)
            .env("PATH", git_only_path())
            .args(["clones", dir, "--json"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(code), "{out:?}");
        serde_json::from_slice(&out.stdout).unwrap()
    }

    fn json(&self) -> Value {
        serde_json::from_slice(&self.run(&["clones", "test", "--json"], 0).stdout).unwrap()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn directory_first_and_native_views_match() {
    let d = Dir::new("views");
    let test = d.0.join("test");
    let a = format!(
        "function alpha(x) {{ {} return x; }}",
        "x += 1;\n".repeat(7)
    );
    let b = format!(
        "function beta(y) {{ /* note */ {} return y; }}",
        "y += 99; ".repeat(7)
    );
    fs::write(test.join("a & b.ts"), &a).unwrap();
    fs::create_dir(test.join("nested")).unwrap();
    fs::write(test.join("nested/b.js"), &b).unwrap();
    fs::write(d.0.join("outside.ts"), &a).unwrap();
    symlink(d.0.join("outside.ts"), test.join("alias.ts")).unwrap();
    symlink(&d.0, test.join("loop")).unwrap();
    let out = d.json();
    assert_eq!(out["kind"], "lean.clones");
    assert_eq!(out["total"], 1);
    assert_eq!(out["files"], 2);
    let group = &out["groups"][0];
    assert_eq!(group["type"], 2);
    assert_eq!(group["tokens"], 40);
    assert_eq!(group["members"][0]["name"], "alpha");
    assert_eq!(group["members"][1]["path"], "nested/b.js");
    assert_eq!(out["dup_loc"], 1);
    let raw = d.run(&["test", "--clones", "--json"], 0).stdout;
    assert_eq!(raw, d.run(&["clones", "test", "--json"], 0).stdout);
    let xml = String::from_utf8(d.run(&["test", "--clones"], 0).stdout).unwrap();
    assert!(xml.contains(r#"<group type="2""#));
    assert!(xml.contains(r#"p="a &amp; b.ts:1""#));
    assert!(!xml.contains("return"));
    let human = String::from_utf8(d.run(&["clones", "test"], 0).stdout).unwrap();
    assert!(human.contains("nested/b.js:1") && human.contains("beta"));
}

#[test]
fn named_function_expressions_count_each_body_once() {
    let d = Dir::new("expressions");
    let path = d.0.join("test/expressions.js");
    let expr = format!("function inner() {{ {} }}", "ping(1);".repeat(12));
    for source in [
        format!("const outer = {expr}"),
        format!("const outer = {expr};"),
        format!("const obj = {{ outer: {expr} }};"),
        format!("class C {{ outer = {expr}; }}"),
    ] {
        fs::write(&path, &source).unwrap();
        let report = d.json();
        assert_eq!(report["total"], 0, "{source}: {report}");
        assert_eq!(report["total_loc"], 1);
        assert_eq!(report["dup_loc"], 0);
    }

    // Two distinct bodies on one line still form a real clone group.
    fs::write(
        &path,
        format!("const first = {expr}; const second = {expr};"),
    )
    .unwrap();
    let report = d.json();
    assert_eq!(report["total"], 1);
    assert_eq!(report["type2"], 1);
    assert_eq!(report["total_loc"], 2);
    assert_eq!(report["dup_loc"], 1);
    let members = report["groups"][0]["members"].as_array().unwrap();
    assert_eq!(members.len(), 2);
    assert_eq!(members[0]["name"], "first");
    assert_eq!(members[1]["name"], "second");
}

#[test]
fn near_pair_uses_one_representative_and_paging_preserves_totals() {
    let d = Dir::new("near");
    let body = "put(a, 2);".repeat(10);
    let src = format!("fn a() {{ {body} }}\nfn b() {{ {body} }}\nfn c() {{ verify(); {body} }}");
    fs::write(d.0.join("test/a.rs"), src).unwrap();
    let full = d.json();
    assert_eq!(full["total"], 2);
    assert_eq!(full["type3_candidates"], 2);
    assert_eq!(full["type3_compared"], 2);
    assert_eq!(full["type3_capped"], false);
    let pair = &full["groups"][1];
    assert_eq!(pair["type"], 3);
    assert!(pair["similarity"].as_f64().unwrap() > 0.9);
    assert_eq!(pair["gid"], full["groups"][0]["gid"]);
    assert_eq!(full["dup_loc"], 2);
    let page: Value = serde_json::from_slice(
        &d.run(
            &["test", "--clones", "--json", "--limit=1", "--offset=1"],
            0,
        )
        .stdout,
    )
    .unwrap();
    assert_eq!(page["total"], 2);
    assert_eq!(page["type3_compared"], 2);
    assert_eq!(page["type3_candidates"], 2);
    assert_eq!(page["shown"], 1);
    assert_eq!(page["groups"][0], *pair);
}

#[test]
fn capped_table_and_json_show_the_same_progress() {
    let d = Dir::new("progress");
    // Two long bodies exhaust the word budget on their first comparison.
    let text = "x ".repeat(100_000);
    let src = format!("function a() {{return `{text}`;}}\nfunction b() {{return `{text}x `;}}");
    fs::write(d.0.join("test/long.js"), src).unwrap();
    let args = ["clones", "test", "--json"];
    let bytes = d.run(&args, 0).stdout;
    assert_eq!(bytes, d.run(&args, 0).stdout);
    let report: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(report["type3_capped"], true);
    assert_eq!(report["type3_compared"], 1);
    assert_eq!(report["type3_candidates"], 2);
    let out = d.run(&["clones", "test"], 0);
    assert!(
        String::from_utf8(out.stdout)
            .unwrap()
            .contains("compared 1 of 2 functions")
    );
}

#[test]
fn first_error_follows_path_order() {
    let d = Dir::new("ordered-errors");
    let locked = d.0.join("test/b.rs");
    fs::write(&locked, "").unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read(&locked).is_ok() {
        return; // root reads everything
    }
    let deep: String = (1..=384).map(|i| format!("{}x\n", " ".repeat(i))).collect();
    fs::write(d.0.join("test/a.py"), deep).unwrap();
    let reason = || {
        let out = d.run(&["clones", "test", "--json"], 3);
        serde_json::from_slice::<Value>(&out.stdout).unwrap()["reason"].clone()
    };
    assert_eq!(reason(), "python-indent-limit");
    fs::rename(d.0.join("test/a.py"), d.0.join("test/c.py")).unwrap();
    assert_eq!(reason(), "cannot read source");
}

#[test]
fn a_file_nested_too_deep_ends_the_scan() {
    let d = Dir::new("nested");
    let chain = ".b(1)".repeat(33_000);
    fs::write(d.0.join("test/a.js"), format!("x(1){chain};\n")).unwrap();
    let out = d.run(&["clones", "test", "--json"], 3);
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["status"], "unknown");
    assert_eq!(v["reason"], "nesting-limit");
    assert!(v.get("groups").is_none(), "{v}");
}

#[test]
fn empty_short_unrelated_and_missing_are_distinct() {
    let d = Dir::new("negative");
    assert_eq!(d.json()["total"], 0);
    fs::write(d.0.join("test/x.ts"), format!(
        "function a() {{ {} }} function b() {{ {} }} function c() {{ {} }} function d() {{ {} }}",
        "x();".repeat(9), "x();".repeat(9), "run(3);".repeat(12), "if (x) break;".repeat(13)
    )).unwrap();
    assert_eq!(d.json()["total"], 0);
    let missing = d.run(&["clones", "missing", "--json"], 3);
    assert_eq!(
        missing.stdout,
        d.run(&["missing", "--clones", "--json"], 3).stdout
    );
    let report: Value = serde_json::from_slice(&missing.stdout).unwrap();
    assert_eq!(report["status"], "unknown");
    assert_eq!(report["root"], "missing");
    assert!(report["reason"].is_string());
    d.run(&["clones", "test", "--limit=no"], 2);
}

#[cfg(target_os = "linux")]
#[test]
fn unwritable_output_exits_3() {
    let d = Dir::new("full");
    for args in [
        &["clones", "test"][..],
        &["clones", "test", "--json"],
        &["test", "--clones"],
    ] {
        let status = common::command(env!("CARGO_BIN_EXE_alean"))
            .current_dir(&d.0)
            .env("PATH", "")
            .args(args)
            .stdout(
                fs::OpenOptions::new()
                    .write(true)
                    .open("/dev/full")
                    .unwrap(),
            )
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(3), "{args:?}");
    }
}

#[test]
fn supported_grammars_handle_named_functions_and_methods() {
    let d = Dir::new("grammars");
    for (ext, template, statement) in [
        ("rs", "impl S { fn NAME() { BODY } }", "crate::run(42);"),
        ("go", "package p\nfunc NAME() { BODY }", "work(1);"),
        ("py", "def NAME():\n    BODY", "ping(1)\n    "),
        ("ts", "class A { NAME() { BODY } }", "ping(1);"),
        ("tsx", "const NAME = () => { BODY };", "ping(1);"),
        ("js", "function NAME() { BODY }", "ping(1);"),
        ("sh", "NAME() { BODY }", "ping one two three; "),
        ("bash", "function NAME { BODY }", "ping one two three; "),
    ] {
        let text = template.replace("BODY", &statement.repeat(12));
        let path = d.0.join(format!("test/code.{ext}"));
        fs::write(
            &path,
            format!(
                "{}\n{}",
                text.replace("NAME", "first"),
                text.replace("NAME", "second")
            ),
        )
        .unwrap();
        let report = d.json();
        assert_eq!(report["type2"], 1, "{ext}: {report}");
        assert_eq!(report["groups"][0]["members"].as_array().unwrap().len(), 2);
        fs::remove_file(path).unwrap();
    }
}

#[test]
fn files_skipped_by_rule_are_visible() {
    let d = Dir::new("skip");
    let test = d.0.join("test");
    fs::write(test.join("binary.ts"), [0, 1, 2]).unwrap();
    fs::write(test.join("encoding.rs"), [255]).unwrap();
    fs::File::create(test.join("large.go"))
        .unwrap()
        .set_len(lean_core::MAX_FILE_BYTES + 1)
        .unwrap();
    fs::create_dir(test.join("node_modules")).unwrap();
    fs::write(test.join("node_modules/dep.js"), "function f() {}").unwrap();
    let report = d.json();
    assert_eq!(report["skipped"], 3);
    assert_eq!(report["unsupported_language"], 0);
    assert_eq!(report["files"], 0);
}

#[test]
fn unsupported_languages_count_only_files_reached_by_the_scan() {
    let d = Dir::new("languages");
    let test = d.0.join("test");
    fs::write(test.join("build.sh"), "build() { :; }\n").unwrap();
    let xml = d.run(&["test", "--clones"], 0).stdout;
    let summary = || String::from_utf8(d.run(&["clones", "test"], 0).stdout).unwrap();
    assert!(summary().ends_with("0 skipped\n"));

    fs::write(test.join("job.swift"), "func run() {}\n").unwrap();
    fs::write(test.join("README"), "notes\n").unwrap();
    fs::create_dir(test.join("target")).unwrap();
    fs::write(test.join("target/generated.swift"), "").unwrap();
    symlink("job.swift", test.join("alias.swift")).unwrap();
    let walked = d.json();
    assert_eq!(walked["files"], 1);
    assert_eq!(walked["skipped"], 0);
    assert_eq!(walked["unsupported_language"], 2);
    assert!(summary().ends_with("0 skipped, 2 outside supported languages\n"));
    assert_eq!(d.run(&["test", "--clones"], 0).stdout, xml);

    d.git("", &["init", "-q"]);
    d.git("", &["add", "test"]);
    fs::write(d.0.join(".gitignore"), "*.swift\n").unwrap();
    fs::write(test.join("ignored.swift"), "").unwrap();
    assert_eq!(d.clones("test", 0), walked);
}

#[test]
fn template_interpolations_are_code_and_short_bodies_stay_out() {
    let d = Dir::new("template");
    let body = "x += 1;".repeat(6);
    let template = "run(`job-${value + 1}`);".repeat(6);
    let text = format!(
        "function short(x) {{ {body} x = 1; return x; }}
         function small(x) {{ {body} x = 1; return x; }}
         const one = () => {{ {template} }};
         const two = () => {{ {template} }};
         const three = () => {{ {} }};",
        template.replace("value + 1", "test ? left : right")
    );
    fs::write(d.0.join("test/example.ts"), text).unwrap();
    let report = d.json();
    assert_eq!(report["type2"], 1);
    let members = report["groups"][0]["members"].as_array().unwrap();
    assert_eq!(members.len(), 2);
    assert_eq!(members[0]["name"], "one");
    assert_eq!(members[1]["name"], "two");
    assert_eq!(report["type3_capped"], false);
}

#[test]
fn a_link_is_not_a_scan_root() {
    let d = Dir::new("link");
    symlink("test", d.0.join("alias")).unwrap();
    d.run(&["alias/", "--clones"], 3);
}

#[test]
fn declaration_comments_and_literal_values_do_not_change_groups() {
    let d = Dir::new("syntax");
    let body = "x+=1;".repeat(7);
    let source = format!(
        "const first = () => {{ {body} x; }};
         const second = () => {{ {body} x; }} /* note */ ;
         function small() {{ {} }}
         function large() {{ {} }}",
        "ping('x');".repeat(10),
        "send('long value');".repeat(10)
    );
    fs::write(d.0.join("test/a.ts"), source).unwrap();
    let r = d.json();
    assert_eq!(r["type2"], 2);
    assert_eq!(r["groups"][1]["tokens"], 40);
    d.run(&["--json", "--clones"], 2);
}

/// The files of the one group a report has.
fn members(report: &Value) -> Vec<&str> {
    assert_eq!(report["total"], 1, "{report}");
    let members = report["groups"][0]["members"].as_array().unwrap();
    assert_eq!(report["files"], members.len());
    members
        .iter()
        .map(|m| m["path"].as_str().unwrap())
        .collect()
}

#[test]
fn a_work_tree_is_read_without_what_git_ignores() {
    let d = Dir::new("ignored");
    d.git("", &["init", "-q"]);
    fs::write(d.0.join(".gitignore"), "/copies/\n*.gen.ts\n").unwrap();
    d.copy("tracked.ts");
    d.git("", &["add", "."]);
    // Names that git quotes without -z.
    d.copy("test/new \"file\"\n\u{e9}.ts");
    d.copy("copies/checkout/a.ts");
    d.copy("b.gen.ts");
    let report = d.clones(".", 0);
    assert_eq!(
        members(&report),
        ["test/new \"file\"\n\u{e9}.ts", "tracked.ts"]
    );
    assert_eq!(report["skipped"], 0);

    // Without git the same tree is walked.
    let out = d.run(&["clones", ".", "--json"], 0).stdout;
    let walked: Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(
        members(&walked),
        [
            "b.gen.ts",
            "copies/checkout/a.ts",
            "test/new \"file\"\n\u{e9}.ts",
            "tracked.ts"
        ]
    );
    // Outside a work tree too. The ignored target directory of this repository is around it.
    fs::remove_dir_all(d.0.join(".git")).unwrap();
    assert_eq!(d.clones(".", 0), walked);
}

#[test]
fn a_named_ignored_directory_is_walked() {
    let d = Dir::new("named");
    d.git("", &["init", "-q"]);
    fs::write(d.0.join(".gitignore"), "/copies/\n").unwrap();
    d.copy("copies/deep/a.ts");
    d.copy("copies/deep/b.ts");
    assert_eq!(members(&d.clones("copies", 0)), ["deep/a.ts", "deep/b.ts"]);
    assert_eq!(members(&d.clones("copies/deep", 0)), ["a.ts", "b.ts"]);
    // A tracked file there does not hide the others.
    d.git("", &["add", "-f", "copies/deep/a.ts"]);
    assert_eq!(members(&d.clones("copies", 0)), ["deep/a.ts", "deep/b.ts"]);
}

#[test]
fn a_directory_below_the_root_gives_paths_relative_to_it() {
    let d = Dir::new("below");
    d.git("", &["init", "-q"]);
    fs::write(d.0.join(".gitignore"), "*.gen.ts\n").unwrap();
    d.copy("outside.ts");
    d.copy("target/src/a.ts");
    d.copy("target/src/in/b.ts");
    d.copy("target/src/in/c.gen.ts");
    d.git("", &["add", "target/src/a.ts"]);
    // A fixed name above the directory does not count.
    assert_eq!(members(&d.clones("target/src", 0)), ["a.ts", "in/b.ts"]);
}

#[test]
fn links_submodules_missing_files_and_fixed_names_are_not_read() {
    let d = Dir::new("special");
    d.git("", &["init", "-q"]);
    for path in ["a.ts", "b.ts", "gone.ts", "moved/c.ts", "target/d.ts"] {
        d.copy(path);
    }
    symlink("a.ts", d.0.join("link.ts")).unwrap();
    // One repository recorded as a submodule, one that is only there.
    for (dir, file) in [("sub", "sub/e.ts"), ("nested", "nested/f.ts")] {
        d.copy(file);
        d.git(dir, &["init", "-q"]);
        d.git(dir, &["add", "."]);
        d.git(dir, &["commit", "-qm", "x"]);
    }
    let tracked = ["a.ts", "gone.ts", "moved", "target", "link.ts", "sub"];
    d.git("", &[&["add"][..], &tracked].concat());
    fs::remove_file(d.0.join("gone.ts")).unwrap();
    // The parent of a tracked file is now a link to a directory that has the file.
    fs::rename(d.0.join("moved"), d.0.join("target/moved")).unwrap();
    symlink("target/moved", d.0.join("moved")).unwrap();
    let report = d.clones(".", 0);
    assert_eq!(members(&report), ["a.ts", "b.ts"]);
    assert_eq!(report["skipped"], 0);
    assert_eq!(report["unsupported_language"], 0);
    // Named, a submodule is a work tree of its own.
    assert_eq!(d.clones("sub", 0)["files"], 1);
}

#[test]
fn an_unmerged_file_is_read_once() {
    let d = Dir::new("unmerged");
    d.git("", &["init", "-q"]);
    d.git("", &["commit", "-qm", "base", "--allow-empty"]);
    d.git("", &["checkout", "-qb", "one"]);
    d.copy("a.ts");
    d.git("", &["add", "a.ts"]);
    d.git("", &["commit", "-qm", "one"]);
    d.git("", &["checkout", "-q", "-b", "two", "HEAD~"]);
    fs::write(d.0.join("a.ts"), "function g() {}").unwrap();
    d.git("", &["add", "a.ts"]);
    d.git("", &["commit", "-qm", "two"]);
    let merge = common::command(git_path())
        .current_dir(&d.0)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["merge", "-q", "one"])
        .output()
        .unwrap();
    assert_eq!(merge.status.code(), Some(1), "{merge:?}");
    assert_eq!(d.clones(".", 0)["files"], 1);
}

#[test]
fn a_git_that_fails_is_unknown_and_never_a_walk() {
    let d = Dir::new("failing");
    d.git("", &["init", "-q"]);
    d.copy("a.ts");
    fs::write(d.0.join(".git/index"), "no index").unwrap();
    // A repository that is named and gone, as after `git worktree prune`.
    d.copy("test/b.ts");
    fs::write(d.0.join("test/.git"), "gitdir: /nonexistent/worktrees/x\n").unwrap();
    for dir in [".", "test"] {
        let report = d.clones(dir, 3);
        assert_eq!(report["status"], "unknown");
        assert_eq!(report["root"], dir);
        let reason = report["reason"].as_str().unwrap();
        assert!(reason.starts_with("git-failed: "), "{reason}");
        assert_eq!(report.as_object().unwrap().len(), 5, "{report}");
    }
}

#[test]
fn the_ignore_file_of_the_user_counts_and_no_other_setting() {
    let d = Dir::new("user");
    d.git("", &["init", "-q"]);
    d.copy("a.ts");
    d.copy("b.mine.ts");
    d.copy("mine/c.ts");
    let rules = "*.mine.ts\n/mine/\n";
    let ran = d.0.join("ran");
    let monitor = d.0.join("monitor.helper");
    program(&monitor, &format!(": > '{}'", ran.display()));
    fs::create_dir_all(d.0.join("home/.config/git")).unwrap();
    fs::write(d.0.join("home/rules"), rules).unwrap();
    let files = |dir: &str, config: Option<&str>| {
        let mut c = common::command(env!("CARGO_BIN_EXE_alean"));
        c.current_dir(&d.0)
            .env("PATH", git_only_path())
            .env("HOME", d.0.join("home"))
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("GIT_CONFIG_GLOBAL")
            .args(["clones", dir, "--json"]);
        if let Some(text) = config {
            fs::write(d.0.join("home/config"), text).unwrap();
            c.env("GIT_CONFIG_GLOBAL", d.0.join("home/config"));
        }
        let out = c.output().unwrap();
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        match report["status"].as_str() {
            Some("known") => Ok(report["files"].as_u64().unwrap()),
            _ => Err(report["reason"].as_str().unwrap().to_owned()),
        }
    };
    assert_eq!(files(".", None), Ok(3));
    let config = format!(
        "[core]\n\texcludesFile = ~/rules\n\tfsmonitor = {}\n",
        monitor.display()
    );
    assert_eq!(files(".", Some(&config)), Ok(1));
    assert!(!ran.exists());
    // A directory that only the user ignores is walked when named.
    assert_eq!(files("mine", Some(&config)), Ok(1));
    // Git's default place.
    fs::write(d.0.join("home/.config/git/ignore"), rules).unwrap();
    assert_eq!(files(".", None), Ok(1));
    // A setting of the repository wins, as in git.
    d.git("", &["config", "core.excludesFile", "/dev/null"]);
    assert_eq!(files(".", Some(&config)), Ok(3));
    d.git("", &["config", "--unset", "core.excludesFile"]);
    // A configuration that git cannot read is no empty one.
    let reason = files(".", Some("[core\n")).unwrap_err();
    assert!(reason.starts_with("git-failed: bad config"), "{reason}");
}

#[test]
fn a_rule_for_the_contents_does_not_make_the_directory_ignored() {
    // An allowlist at the top.
    let d = Dir::new("allowlist");
    d.git("", &["init", "-q"]);
    fs::write(d.0.join(".gitignore"), "*\n!*/\n!*.ts\n").unwrap();
    d.copy("a.ts");
    d.copy("src/b.ts");
    d.copy("src/ignored.js");
    assert_eq!(members(&d.clones(".", 0)), ["a.ts", "src/b.ts"]);
    assert_eq!(d.clones("src", 0)["files"], 1);

    // One inside the directory, and a rule above it for its contents.
    let d = Dir::new("contents");
    d.git("", &["init", "-q"]);
    fs::write(d.0.join(".gitignore"), "/src/*\n!/src/app/\n").unwrap();
    d.copy("src/app/a.ts");
    d.copy("src/app/b.ts");
    d.copy("src/copies/c.ts");
    assert_eq!(members(&d.clones("src", 0)), ["app/a.ts", "app/b.ts"]);
    // What the rule does name is still walked when asked for.
    assert_eq!(d.clones("src/copies", 0)["files"], 1);
    d.copy("own/a.ts");
    d.copy("own/b.js");
    fs::write(d.0.join("own/.gitignore"), "*\n!*.ts\n").unwrap();
    assert_eq!(d.clones("own", 0)["files"], 1);
}

#[test]
fn what_git_cannot_read_is_unknown() {
    let d = Dir::new("unreadable");
    d.git("", &["init", "-q"]);
    d.copy("a.ts");
    d.copy("new/locked/b.ts");
    d.copy("rules/c.ts");
    fs::write(d.0.join("rules/.gitignore"), "*.js\n").unwrap();
    d.copy("node_modules/d.ts");
    let mode = |path: &str, mode| {
        fs::set_permissions(d.0.join(path), fs::Permissions::from_mode(mode)).unwrap();
    };
    mode("new/locked", 0);
    if fs::read_dir(d.0.join("new/locked")).is_ok() {
        mode("new/locked", 0o755);
        return; // root reads everything
    }
    let top = d.clones(".", 3);
    let below = d.clones("new", 3);
    mode("new/locked", 0o755);
    assert_eq!(top["reason"], "cannot read directory");
    assert_eq!(below["reason"], "cannot read directory");

    mode("rules/.gitignore", 0);
    let rules = d.clones(".", 3);
    mode("rules/.gitignore", 0o644);
    let reason = rules["reason"].as_str().unwrap();
    assert!(
        reason.starts_with("git-failed: unable to access 'rules/.gitignore'"),
        "{reason}"
    );

    // A directory that is never read may be unreadable, and a linked .gitignore holds no rules.
    mode("node_modules", 0);
    symlink("../rules/.gitignore", d.0.join("new/.gitignore")).unwrap();
    let known = d.clones(".", 0);
    let linked = d.clones("new", 0);
    mode("node_modules", 0o755);
    assert_eq!(known["files"], 3);
    assert_eq!(linked["files"], 1);
}

#[test]
fn the_repository_of_a_hook_does_not_count() {
    let d = Dir::new("hook");
    d.git("", &["init", "-q"]);
    fs::write(d.0.join(".gitignore"), "/test/copies/\n").unwrap();
    d.copy("test/a.ts");
    d.copy("test/copies/b.ts");
    let git_dir = d.0.join(".git");
    for (name, value) in [
        ("GIT_DIR", git_dir.as_os_str()),
        ("GIT_DIR", ".git".as_ref()),
        ("GIT_INDEX_FILE", "/nonexistent/dir/index".as_ref()),
        ("GIT_LITERAL_PATHSPECS", "1".as_ref()),
    ] {
        for (dir, files) in [("test", 1), ("test/copies", 1)] {
            let out = common::command(env!("CARGO_BIN_EXE_alean"))
                .current_dir(&d.0)
                .env("PATH", git_only_path())
                .env(name, value)
                .args(["clones", dir, "--json"])
                .output()
                .unwrap();
            let report: Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(report["files"], files, "{name}={value:?} {dir}: {report}");
        }
    }
}

/// Tracks `names`, whatever is on disk.
fn track(d: &Dir, names: &[&str]) {
    for name in names {
        let entry = format!("100644,{},{name}", "0".repeat(39) + "1");
        let add = [
            "update-index",
            "--add",
            "--info-only",
            "--cacheinfo",
            &entry,
        ];
        d.git("", &[&["-c", "core.ignorecase=false"][..], &add].concat());
    }
}

#[test]
fn one_file_under_two_names_is_read_once() {
    let d = Dir::new("case");
    d.git("", &["init", "-q"]);
    d.copy("Src/A.ts");
    let names = ["Src/A.ts", "Src/a.ts", "src/A.ts"];
    track(&d, &names);
    if d.0.join("Src/a.ts").exists() {
        // A file with a body of its own does not match itself.
        let report = d.clones(".", 0);
        assert_eq!(report["files"], 1);
        assert_eq!(report["total"], 0, "{report}");
    } else {
        // Where case counts these are three files.
        d.copy("Src/a.ts");
        d.copy("src/A.ts");
        assert_eq!(members(&d.clones(".", 0)), names);
    }
}

#[test]
fn hard_links_are_files_of_their_own() {
    let d = Dir::new("links");
    d.git("", &["init", "-q"]);
    d.copy("a.ts");
    fs::hard_link(d.0.join("a.ts"), d.0.join("b.ts")).unwrap();
    d.git("", &["add", "a.ts"]);
    assert_eq!(members(&d.clones(".", 0)), ["a.ts", "b.ts"]);
}

/// Writes a program that runs `script`, from a child: a descriptor open here could leak into
/// another test's child (#42).
fn program(path: &Path, script: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let write = "printf '#!/bin/sh\\n%s\\n' \"$2\" > \"$1\" && chmod 755 \"$1\"";
    let out = common::command("/bin/sh")
        .args(["-c", write, "sh"])
        .arg(path)
        .arg(script)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
}

/// `clones --json` with a `git` on PATH that runs `script`.
fn with_fake_git(d: &Dir, script: &str) -> Output {
    program(&d.0.join("bin/git"), script);
    common::command(env!("CARGO_BIN_EXE_alean"))
        .current_dir(&d.0)
        .env("PATH", d.0.join("bin"))
        .args(["clones", "--json"])
        .output()
        .unwrap()
}

#[test]
fn the_git_of_macos_without_developer_tools_is_no_git() {
    let d = Dir::new("stub");
    d.copy("a.ts");
    for message in [
        "xcrun: error: invalid active developer path (/Library/Developer/CommandLineTools)",
        "xcode-select: note: No developer tools were found, requesting install.",
    ] {
        let out = with_fake_git(&d, &format!("echo '{message}' >&2; exit 1"));
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["files"], 2); // a.ts and the shell stub in bin/git
    }
    // Any other failure stays one.
    let out = with_fake_git(&d, "echo 'error: xcrun: error: no' >&2; exit 1");
    assert_eq!(out.status.code(), Some(3), "{out:?}");
}

#[test]
fn the_monitor_of_the_repository_is_not_started() {
    let d = Dir::new("monitor");
    d.git("", &["init", "-q"]);
    d.copy("a.ts");
    d.git("", &["add", "."]);
    let ran = d.0.join("ran");
    let monitor = d.0.join("monitor.helper");
    // A builtin: only git is on PATH.
    program(&monitor, &format!(": > '{}'", ran.display()));
    d.git("", &["config", "core.fsmonitor", monitor.to_str().unwrap()]);
    d.git("", &["ls-files", "--others"]);
    assert!(ran.exists(), "this git does not start the monitor");
    fs::remove_file(&ran).unwrap();
    assert_eq!(d.clones(".", 0)["files"], 1);
    assert!(!ran.exists());
}

#[test]
fn a_second_name_is_one_by_the_rules_of_the_file_system() {
    let d = Dir::new("fold");
    d.git("", &["init", "-q"]);
    d.copy("Stra\u{df}e.ts");
    d.copy("Foo.ts");
    if !d.0.join("FOO.ts").exists() || !d.0.join("STRASSE.ts").exists() {
        return; // this file system does not fold names so
    }
    // Neither tracked name of the second file is the one on disk.
    d.git("", &["config", "core.ignorecase", "true"]);
    track(&d, &["Stra\u{df}e.ts", "STRASSE.ts", "FOO.ts", "foo.ts"]);
    let report = d.clones(".", 0);
    assert_eq!(report["files"], 2);
    assert_eq!(members(&report), ["FOO.ts", "STRASSE.ts"]);
}

/// `alean clones` starts git through the same bounded run as the engine of `delta --quality`,
/// whose pin admits no fake: ending alean ends that program too (#129).
#[test]
fn ending_alean_ends_the_program_it_runs() {
    use std::os::unix::process::ExitStatusExt;
    let d = Dir::new("ended");
    let pidfile = d.0.join("pid");
    fs::create_dir(d.0.join("bin")).unwrap();
    let git = d.0.join("bin/git");
    // Written by a child, so no other test's child inherits a writable descriptor (#42).
    let script = format!(
        "#!/bin/sh\necho $$ > '{}'\nexec /bin/sleep 60\n",
        pidfile.display()
    );
    let wrote = std::process::Command::new("/bin/sh")
        .args(["-c", "printf %s \"$2\" > \"$1\" && chmod 755 \"$1\"", "sh"])
        .arg(&git)
        .arg(script)
        .status()
        .unwrap();
    assert!(wrote.success());
    let mut alean = common::command(env!("CARGO_BIN_EXE_alean"))
        .current_dir(&d.0)
        .env("PATH", d.0.join("bin"))
        .args(["clones", ".", "--json"])
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let nap = || std::thread::sleep(std::time::Duration::from_millis(20));
    let pid = (0..500)
        .find_map(|_| {
            nap();
            let s = fs::read_to_string(&pidfile).ok()?;
            s.ends_with('\n').then(|| s.trim().to_string())
        })
        .expect("git was started");
    let sent = std::process::Command::new("/bin/sh")
        .args(["-c", "kill -TERM \"$1\"", "sh", &alean.id().to_string()])
        .status()
        .unwrap();
    assert!(sent.success());
    assert_eq!(alean.wait().unwrap().signal(), Some(15));
    let gone = (0..50).any(|_| {
        nap();
        let out = std::process::Command::new("ps")
            .args(["-o", "stat=", "-p", &pid])
            .output()
            .unwrap();
        let stat = String::from_utf8_lossy(&out.stdout);
        stat.trim().is_empty() || stat.trim().starts_with('Z')
    });
    assert!(gone, "{pid} is still running");
}

#[test]
fn extensionless_shell_clones_require_an_unambiguous_first_line() {
    let d = Dir::new("shebang");
    for (file, line) in [
        ("build", "#!/bin/sh"),
        ("deploy", "#!/usr/bin/env bash\r"),
        ("later", "\n#!/bin/bash"),
        ("python", "#!/usr/bin/env python3"),
        ("other.txt", "#!/bin/sh"),
    ] {
        let body = "ping one two three; ".repeat(12);
        fs::write(
            d.0.join("test").join(file),
            format!("{line}\nworker() {{ {body}}}\n"),
        )
        .unwrap();
    }
    symlink("build", d.0.join("test/link")).unwrap();
    let plain = d.json();
    assert_eq!(members(&plain), ["build", "deploy"]);
    assert_eq!(plain["unsupported_language"], 3);
    assert_eq!(plain["skipped"], 0);
    d.git("", &["init", "-q"]);
    d.git("", &["add", "test"]);
    assert_eq!(d.clones("test", 0), plain);
}

#[test]
fn extension_counts_are_opt_in_and_respect_the_clone_scan() {
    let d = Dir::new("extensions");
    let args = ["clones", "test", "--extensions", "--json"];
    let plain = || serde_json::from_slice::<Value>(&d.run(&args, 0).stdout).unwrap();
    d.copy("test/ok.ts");
    assert_eq!(plain()["unsupported_extensions"], serde_json::json!({}));
    for path in [
        "a.swift",
        "b.spec.swift",
        "notes.md",
        "book.MD",
        "dir.v1/README",
        "target/skip.swift",
    ] {
        d.copy(&format!("test/{path}"));
    }
    symlink("a.swift", d.0.join("test/link.swift")).unwrap();
    fs::write(d.0.join("test/bad.rs"), [255]).unwrap();
    assert!(d.json().get("unsupported_extensions").is_none());
    assert_eq!(
        d.run(&["test", "--clones", "--extensions"], 0).stdout,
        d.run(&["test", "--clones"], 0).stdout
    );
    let report = plain();
    assert_eq!(
        report["unsupported_extensions"],
        serde_json::json!({
            ".swift": 2, ".md": 1, ".MD": 1, "(none)": 1
        })
    );
    assert_eq!(report["unsupported_language"], 5);
    assert_eq!(report["skipped"], 1);
    let table = String::from_utf8(d.run(&args[..3], 0).stdout).unwrap();
    for label in [".swift", ".md", ".MD", "(none)"] {
        assert!(table.contains(label), "{table}");
    }

    d.git("", &["init", "-q"]);
    d.git("", &["add", "test"]);
    fs::write(d.0.join(".gitignore"), "*.swift\n").unwrap();
    d.copy("test/ignored.swift");
    let output = common::command(env!("CARGO_BIN_EXE_alean"))
        .current_dir(&d.0)
        .env("PATH", git_only_path())
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stdout).unwrap(),
        report
    );
}

#[test]
fn python_stubs_are_scanned_with_the_python_clone_threshold() {
    let d = Dir::new("python-stubs");
    let test = d.0.join("test");
    for file in ["one.pyi", "two.pyi", "ignored.pyw"] {
        fs::write(test.join(file), "def task() -> int: ...\n").unwrap();
    }
    let report = d.json();
    assert_eq!(report["files"], 2);
    assert_eq!(report["unsupported_language"], 1);
    assert_eq!(report["total"], 0);
    let long = format!("def task():\n{}", "    ping(1)\n".repeat(12));
    for file in ["one.pyi", "two.pyi"] {
        fs::write(test.join(file), &long).unwrap();
    }
    assert_eq!(members(&d.json()), ["one.pyi", "two.pyi"]);
}
