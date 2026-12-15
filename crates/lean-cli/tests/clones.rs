//! Exercise both clone views in a plain directory with no Git or engine on PATH.
mod common;

use serde_json::Value;
use std::{fs, os::unix::fs::symlink, path::PathBuf, process::Output};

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
    assert_eq!(page["shown"], 1);
    assert_eq!(page["groups"][0], *pair);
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
    assert_eq!(report["files"], 0);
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
