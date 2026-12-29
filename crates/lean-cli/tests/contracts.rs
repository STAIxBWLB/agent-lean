//! The field tables in docs/contracts.md are scoped to each JSON kind and parent path.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use lean_engine::quality::{Quality, parse_report};
use lean_engine::{Context, PIN, PinTable, PlatformPin, Status, resolve};
use serde_json::Value;

mod common;

fn documented_fields(kind: &str) -> HashSet<&'static str> {
    let (_, table) = include_str!("../../../docs/contracts.md")
        .split("\n## ")
        .filter_map(|section| section.split_once('\n'))
        .find(|(heading, _)| *heading == kind)
        .unwrap_or_else(|| panic!("missing reference for {kind}"));
    table
        .lines()
        .filter_map(|line| {
            line.strip_prefix("| `")?
                .split_once("` |")
                .map(|(key, _)| key)
        })
        .collect()
}

fn check_fields(value: &Value, path: &str, fields: &HashSet<&str>) {
    match value {
        Value::Object(obj) => {
            for (key, child) in obj {
                let field = if path.is_empty() {
                    key.clone()
                } else {
                    format!("{path}.{key}")
                };
                assert!(
                    fields.contains(field.as_str()),
                    "undocumented field {field}"
                );
                check_fields(child, &field, fields);
            }
        }
        Value::Array(items) => {
            for item in items {
                check_fields(item, &format!("{path}[]"), fields);
            }
        }
        _ => {}
    }
}

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn check(dir: &Path, args: &[&str], status: &str, code: i32) -> Value {
    let out = common::command(env!("CARGO_BIN_EXE_alean"))
        .current_dir(dir)
        .args(args)
        .env("GIT_CEILING_DIRECTORIES", dir.parent().unwrap())
        .env("PATH", common::git_only_path())
        .env("XDG_CACHE_HOME", dir.join("cache"))
        .env("XDG_DATA_HOME", dir.join("data"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(code), "{args:?}: {out:?}");
    let value: Value = serde_json::from_slice(&out.stdout).unwrap();
    let kind = format!("lean.{}", args[0]);
    assert_eq!(value["kind"], kind);
    assert_eq!(value["v"], 1);
    assert_eq!(value["status"], status, "{args:?}");
    check_fields(&value, "", &documented_fields(&kind));
    value
}

#[test]
fn json_contracts() {
    let root = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("alean-contracts-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let dir = Dir(root);
    let root = &dir.0;
    let run = |args: &[&str], status: &str, code| check(root, args, status, code);
    run(&["debt", "--json"], "unknown", 3);
    run(&["clones", "missing", "--json"], "unknown", 3);
    let status = if PIN.for_platform(&lean_engine::current_platform()).is_some() {
        "missing"
    } else {
        "unsupported"
    };
    run(&["engine", "status", "--json"], status, 3);
    engine_fields(root);

    let git = |args: &[&str]| {
        let out = common::command("git")
            .current_dir(root)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "-c",
                "core.hooksPath=",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    git(&["init", "-q"]);
    let write = |name: &str, text: &str| fs::write(root.join(name), text).unwrap();
    let marker = "ponytail";
    write("migration.sql", "CREATE TABLE jobs(id int);");
    write("old.rs", include_str!("golden/repo/other.rs"));
    write("notes.rs", &format!("// {marker}: old\n"));
    write("Cargo.toml", "[dependencies]\nold = '1'\n");
    git(&["add", "."]);
    git(&["commit", "-qm", "base"]);

    fs::rename(root.join("old.rs"), root.join("other.rs")).unwrap();
    write("main.rs", include_str!("golden/repo/main.rs"));
    // Two definitions in other.rs plus four here trigger the callees omission list.
    write("more.rs", &"fn shared() {}\n".repeat(4));
    write("notes.rs", &format!("// {marker}: new\n"));
    write("Cargo.toml", "[dependencies]\nnew = '1'\n");
    write("migration.sql", "DROP TABLE jobs;");
    write("mixed.sql", "SELECT 1;");
    write("go.mod", "module x\n");
    write("binary", "\0");
    let body = "ping(1);\n".repeat(12);
    write(
        "clones.rs",
        &format!("fn a() {{ {body} }}\nfn b() {{ {body} }}"),
    );
    git(&["add", "."]);
    git(&["commit", "-qm", "head"]);

    run(&["facts", "at", "main.rs:4"], "known", 0);
    run(&["facts", "callers", "remote"], "known", 0);
    run(
        &["facts", "callers", "Job.step", "--in", "main.rs"],
        "known",
        0,
    );
    run(&["facts", "callees", "Missing.run"], "unknown", 3);
    run(&["facts", "callers", "missing"], "unknown", 3);
    let callees = run(&["facts", "callees", "run", "--in", "main.rs"], "known", 0);
    assert_eq!(callees["omitted"][0]["name"], "shared");
    let plain = ["facts", "pr-context", "HEAD^", "--rev", "HEAD"];
    let scoped = [
        "facts",
        "pr-context",
        "HEAD^",
        "--rev",
        "HEAD",
        "--changed-lines",
    ];
    let base = git(&["rev-parse", "HEAD^"]);
    assert_eq!(run(&plain, "known", 0)["base"], base);
    assert_eq!(run(&scoped, "known", 0)["base"], base);
    for args in [
        vec!["debt", "--json"],
        vec!["delta", "HEAD^..HEAD", "--json"],
    ] {
        let plain = run(&args, "known", 0);
        assert!(plain.get("comments").is_none());
        let mut flagged = args;
        flagged.push("--comments");
        let mut value = run(&flagged, "known", 0);
        assert_eq!(
            value.as_object_mut().unwrap().remove("comments"),
            Some(serde_json::json!({"unsupported_files":[]}))
        );
        assert_eq!(value, plain);
    }
    run(&["delta", "HEAD^..HEAD", "--quality", "--json"], "known", 3);
    run(&["delta", "missing..HEAD", "--json"], "unknown", 3);
    let clones = run(&["clones", "--json"], "known", 0);
    assert_eq!(clones["groups"][0]["members"][0]["name"], "a");

    write(
        "notes.rs",
        &format!("// {marker}: new\n// {marker}: pending\n"),
    );
    write("mention.txt", &format!("see {marker}: here\n"));
    git(&["add", "mention.txt"]);
    let debt = run(&["debt", "--json", "--age"], "known", 0);
    assert!(debt["markers"][0]["age"].is_object());
    assert_eq!(debt["age_unknown"][0]["reason"], "uncommitted");

    // The merge base and paths still resolve, but reading the changed source fails.
    let blob = git(&["rev-parse", "HEAD:main.rs"]);
    fs::remove_file(root.join(".git/objects").join(&blob[..2]).join(&blob[2..])).unwrap();
    assert_eq!(run(&plain, "unknown", 3)["base"], base);
    let failed = run(&scoped, "unknown", 3);
    assert_eq!(failed["query"]["scope"], "changed-lines");
    assert_eq!(failed["head"], git(&["rev-parse", "HEAD"]));
    assert!(
        failed["reason"]
            .as_str()
            .unwrap()
            .starts_with("git-failed:")
    );
    assert!(failed.get("base").is_none());

    for fixture in [
        include_str!("fixtures/debt.json"),
        include_str!("fixtures/delta.json"),
    ] {
        let value: Value = serde_json::from_str(fixture).unwrap();
        check_fields(
            &value,
            "",
            &documented_fields(value["kind"].as_str().unwrap()),
        );
    }
}

// Exercise both successful serializers offline, without installing or executing an engine.
fn engine_fields(root: &Path) {
    const TEST_PIN: PinTable = PinTable {
        version: "test",
        platforms: &[PlatformPin {
            platform: "test",
            archive_sha256: "unused",
            binary_sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        }],
    };
    let candidate = root.join("ripwire");
    fs::write(&candidate, b"abc").unwrap();
    let ctx = Context {
        cwd: root.to_owned(),
        data_dir: None,
        path_var: Some(root.as_os_str().to_owned()),
        platform: "test".into(),
    };
    let engine = resolve(&TEST_PIN, &ctx);
    fs::remove_file(candidate).unwrap();
    assert_eq!(engine.status, Status::Verified);
    check_fields(
        &serde_json::to_value(engine).unwrap(),
        "",
        &documented_fields("lean.engine"),
    );

    let xml = br#"<quality-delta schema="ripwire.quality-delta/v1" base_ref="a" target_ref="b"
        regressions="1" gating="0" minor="0" unscanned_langs="rs,go" api-unread="proto" coupling_unread_for_lang="go"><r kind="size" sym="f" p="main.rs:4"/></quality-delta>"#;
    let quality = Quality::Known {
        status: "known",
        cached: true,
        report: parse_report(xml, "a", "b", TEST_PIN.platforms[0].binary_sha256).unwrap(),
    };
    check_fields(
        &serde_json::to_value(quality).unwrap(),
        "quality",
        &documented_fields("lean.delta"),
    );
}
