//! `delta --quality` with fake engines and a test-only pin table (criterion 4): exit codes,
//! limits, a malformed report, and the cache.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::Duration;

use lean_engine::capture::{Limits, QUALITY_LIMITS};
use lean_engine::quality::{Options, Quality, Refused, Report, parse_report, quality};
use lean_engine::{Context, PinTable, PlatformPin};
use sha2::{Digest, Sha256};

const BASE: &str = "1111111111111111111111111111111111111111";
const HEAD: &str = "2222222222222222222222222222222222222222";

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let p = std::env::temp_dir().join(format!("alean-quality-{}-{name}", std::process::id()));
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

fn report(rows: &str, attrs: &str) -> String {
    format!(
        "<!-- legend --><quality-delta schema=\"ripwire.quality-delta/v1\" base_ref=\"{BASE}\" \
         target_ref=\"{HEAD}\" {attrs}>{rows}</quality-delta>"
    )
}

const ROWS: &str = "<r kind=\"complexity\" sym=\"f\" was=\"20\" now=\"21\" bar=\"15\" sev=\"minor\" p=\"src/a.rs:3\"/>\
    <r kind=\"duplication\" members=\"a | b\" p=\"src/b.rs:9\" gating=\"1\"/>\
    <r kind=\"coupling\" sym=\"src/c.rs\" was=\"1\" now=\"2\" sev=\"minor\" origin=\"new-symbol\" at=\"file\"/>\
    <sa kind=\"duplication\" key=\"0\" why=\"finding-gone\"/>\
    <improved n=\"1\" more=\"0\"><i kind=\"complexity\" sym=\"g\" was=\"9\" now=\"3\"/></improved>";

fn good() -> String {
    report(ROWS, "regressions=\"3\" gating=\"1\" minor=\"2\"")
}

/// A fake engine that counts its runs in `runs` and prints `out` with exit `code`.
struct Setup {
    tmp: Dir,
    root: PathBuf,
    table: PinTable,
    ctx: Context,
    runs: PathBuf,
}

fn setup(name: &str, out: &str, code: i32) -> Setup {
    setup_script(
        name,
        &format!("cat <<'ALEAN_EOF'\n{out}\nALEAN_EOF\nexit {code}\n"),
    )
}

/// Writes an executable test file from a child shell, so this process never holds a writable
/// descriptor on it. A descriptor held here leaks into any child another test thread forks in
/// that moment, and running the file while such a child lives fails with ETXTBSY (#42).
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

fn setup_script(name: &str, body: &str) -> Setup {
    let tmp = Dir::new(name);
    let root = tmp.0.join("repo");
    fs::create_dir_all(&root).unwrap();
    let runs = tmp.0.join("runs");
    let script = format!("#!/bin/sh\necho run >> '{}'\n{body}", runs.display());
    let bin = tmp.0.join("bin");
    fs::create_dir_all(&bin).unwrap();
    write_exec(&bin.join("ripwire"), script.as_bytes());
    let sha: String = Sha256::digest(script.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let table = PinTable {
        version: "9.9.9",
        platforms: Box::leak(Box::new([PlatformPin {
            platform: "test-os",
            archive_sha256: "unused",
            binary_sha256: Box::leak(sha.into_boxed_str()),
        }])),
    };
    let ctx = Context {
        data_dir: Some(tmp.0.join("data")),
        path_var: Some(bin.into_os_string()),
        cwd: root.clone(),
        platform: "test-os".into(),
    };
    Setup {
        tmp,
        root,
        table,
        ctx,
        runs,
    }
}

impl Setup {
    fn opts(&self, compute: bool) -> Options {
        Options {
            cache_dir: Some(self.tmp.0.join("cache")),
            compute,
            limits: QUALITY_LIMITS,
        }
    }

    fn run(&self, compute: bool) -> Quality {
        let q = quality(
            &self.root,
            BASE,
            HEAD,
            &self.table,
            &self.ctx,
            &self.opts(compute),
        );
        self.explain(&q);
        q
    }

    /// The product names a fake engine that did not start without its system error; start
    /// the same file again here and print that error, so a failed run shows the cause.
    fn explain(&self, q: &Quality) {
        if reason(q) != "engine-failed: not started" {
            return;
        }
        let script = PathBuf::from(self.ctx.path_var.as_ref().unwrap()).join("ripwire");
        match std::process::Command::new(&script).output() {
            Ok(_) => eprintln!("fake engine {} starts on a second try", script.display()),
            Err(e) => eprintln!("fake engine {} does not start: {e:?}", script.display()),
        }
    }

    fn runs(&self) -> usize {
        fs::read_to_string(&self.runs).map_or(0, |s| s.lines().count())
    }
}

fn reason(q: &Quality) -> String {
    match q {
        Quality::Unknown { reason, .. } => reason.clone(),
        Quality::Known { .. } => "known".into(),
    }
}

fn cached(q: &Quality) -> Option<bool> {
    match q {
        Quality::Known { cached, .. } => Some(*cached),
        Quality::Unknown { .. } => None,
    }
}

#[test]
fn exit_0_and_2_are_both_a_report() {
    for code in [0, 2] {
        let s = setup(&format!("exit-{code}"), &good(), code);
        let q = s.run(true);
        let Quality::Known { report, cached, .. } = &q else {
            panic!("{q:?}");
        };
        assert!(!cached);
        assert_eq!((report.regressions, report.gating, report.minor), (3, 1, 2));
        assert_eq!(report.rows.len(), 3);
        let dup = report
            .rows
            .iter()
            .find(|r| r.kind == "duplication")
            .unwrap();
        assert_eq!(
            (dup.symbol.as_str(), dup.severity.as_str()),
            ("a | b", "major")
        );
        assert_eq!(dup.origin, "preexisting-worse");
        let file = report.rows.iter().find(|r| r.kind == "coupling").unwrap();
        assert_eq!(
            (file.path.as_deref(), file.origin.as_str()),
            (None, "new-symbol")
        );
        assert_eq!(report.engine.len(), 64);
    }
}

#[test]
fn other_outcomes_are_unknown_and_not_cached() {
    let s = setup("exit-1", &good(), 1);
    assert_eq!(reason(&s.run(true)), "engine-failed: exit 1");
    let slow = setup_script("timeout", "sleep 5\n");
    let opts = Options {
        limits: Limits {
            time: Duration::from_millis(300),
            ..QUALITY_LIMITS
        },
        ..slow.opts(true)
    };
    let q = quality(&slow.root, BASE, HEAD, &slow.table, &slow.ctx, &opts);
    slow.explain(&q);
    assert_eq!(reason(&q), "engine-timeout");
    // Nothing was cached: a cached read finds no entry.
    assert_eq!(reason(&slow.run(false)), "not-computed");

    for (name, out) in [
        ("malformed", "not xml".to_string()),
        ("wrong-range", good().replace(HEAD, BASE)),
        (
            "wrong-count",
            report(ROWS, "regressions=\"4\" gating=\"1\" minor=\"2\""),
        ),
        (
            "wrong-gating",
            report(ROWS, "regressions=\"3\" gating=\"0\" minor=\"2\""),
        ),
        ("outside", good().replace("src/a.rs:3", "../a.rs:3")),
        (
            "schema",
            good().replace("quality-delta/v1", "quality-delta/v2"),
        ),
    ] {
        let s = setup(name, &out, 0);
        assert_eq!(reason(&s.run(true)), "engine-output-unexpected", "{name}");
        assert_eq!(reason(&s.run(false)), "not-computed", "{name}");
    }
}

#[test]
fn a_cached_report_is_used_without_starting_the_engine() {
    let s = setup("hit", &good(), 2);
    assert_eq!(reason(&s.run(false)), "not-computed");
    assert_eq!(s.runs(), 0);
    assert_eq!(cached(&s.run(true)), Some(false));
    assert_eq!(s.runs(), 1);
    // Without and with --quality, the second answer comes from the cache.
    assert_eq!(cached(&s.run(false)), Some(true));
    assert_eq!(cached(&s.run(true)), Some(true));
    assert_eq!(s.runs(), 1);
    // The entry is private to the user.
    let dir = s.tmp.0.join("cache");
    let entry = fs::read_dir(&dir).unwrap().flatten().next().unwrap().path();
    assert_eq!(
        fs::metadata(&entry).unwrap().permissions().mode() & 0o777,
        0o600
    );
}

#[test]
fn unread_languages_survive_a_cache_hit() {
    let xml = good().replace(
        "regressions=",
        r#"unscanned_langs="rs,ts" api-unread="proto" coupling_unread_for_lang="go,swift" regressions="#,
    );
    let s = setup("languages", &xml, 0);
    for compute in [true, false] {
        let q = serde_json::to_value(s.run(compute)).unwrap();
        assert_eq!(q["cached"], !compute);
        assert_eq!(q["unscanned_langs"], serde_json::json!(["rs", "ts"]));
        assert_eq!(q["api_unread"], serde_json::json!(["proto"]));
        assert_eq!(
            q["coupling_unread_for_lang"],
            serde_json::json!(["go", "swift"])
        );
    }
    assert_eq!(s.runs(), 1);
    let dir = s.tmp.0.join("cache");
    let file = fs::read_dir(dir).unwrap().next().unwrap().unwrap().path();
    let mut entry: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    entry["report"]["api_unread"] = serde_json::json!(["bad\ncode"]);
    fs::write(file, entry.to_string()).unwrap();
    assert_eq!(reason(&s.run(false)), "not-computed");
}

#[test]
fn missing_language_lists_are_omitted_and_malformed_codes_refused() {
    let plain = serde_json::to_value(parse(&good()).unwrap()).unwrap();
    for key in ["unscanned_langs", "api_unread", "coupling_unread_for_lang"] {
        assert!(plain.get(key).is_none());
    }
    for attr in [
        r#"unscanned_langs="rs,,ts""#,
        r#"api-unread="""#,
        r#"coupling_unread_for_lang="go, bad""#,
    ] {
        let xml = good().replace("regressions=", &format!("{attr} regressions="));
        assert_eq!(parse(&xml), Err(Refused::Unexpected));
    }
    let xml = good().replace("regressions=", r#"unscanned_langs="unknown" regressions="#);
    assert_eq!(parse(&xml).unwrap().unscanned_langs, ["unknown"]);
}

#[test]
fn a_changed_acks_file_another_engine_or_a_damaged_entry_is_a_miss() {
    let s = setup("miss", &good(), 0);
    s.run(true);
    assert_eq!(cached(&s.run(false)), Some(true));

    // The acks file the engine applies changes the key.
    fs::write(s.root.join(".ripwire_quality_acks"), "x\n").unwrap();
    assert_eq!(reason(&s.run(false)), "not-computed");
    fs::remove_file(s.root.join(".ripwire_quality_acks")).unwrap();
    assert_eq!(cached(&s.run(false)), Some(true));

    // Another engine hash: the same cache directory under a different pin.
    let other = setup("miss-other", &good().replace("bar=\"15\"", "bar=\"16\""), 0);
    let opts = s.opts(false);
    let q = quality(&s.root, BASE, HEAD, &other.table, &other.ctx, &opts);
    assert_eq!(reason(&q), "not-computed");

    // A damaged entry.
    let dir = s.tmp.0.join("cache");
    for e in fs::read_dir(&dir).unwrap().flatten() {
        fs::write(e.path(), b"{\"key\":").unwrap();
    }
    assert_eq!(reason(&s.run(false)), "not-computed");
    // An entry whose fields do not match its key.
    s.run(true);
    for e in fs::read_dir(&dir).unwrap().flatten() {
        let t = fs::read_to_string(e.path())
            .unwrap()
            .replace(BASE, "3333333333333333333333333333333333333333");
        fs::write(e.path(), t).unwrap();
    }
    assert_eq!(reason(&s.run(false)), "not-computed");
}

#[test]
fn a_report_cached_under_an_older_contract_is_not_read() {
    older_contract_is_a_miss("v1-entry", "lean.delta.quality/v1");
    older_contract_is_a_miss("v2-entry", "lean.delta.quality/v2");
    older_contract_is_a_miss("v3-entry", "lean.delta.quality/v3");
}

fn older_contract_is_a_miss(case: &str, old: &str) {
    // The key as that version wrote it. The contract is spelled out, not taken from `CONTRACT`:
    // the test must fail when that is set back (#79).
    let key = |contract: &str, fields: &serde_json::Value| -> String {
        let f = |k: &str| fields[k].as_str().unwrap().to_string();
        let text = format!(
            "{contract}\n{}\n{}\n{}\n{}\n",
            f("base"),
            f("head"),
            f("engine"),
            f("acks")
        );
        Sha256::digest(text.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    };
    let s = setup(case, &good(), 0);

    // An entry of this engine and range, written to another directory by the current writer.
    let other = Options {
        cache_dir: Some(s.tmp.0.join("other-cache")),
        ..s.opts(true)
    };
    let q = quality(&s.root, BASE, HEAD, &s.table, &s.ctx, &other);
    s.explain(&q);
    assert_eq!(cached(&q), Some(false));
    let written = fs::read_dir(other.cache_dir.unwrap())
        .unwrap()
        .flatten()
        .next()
        .unwrap()
        .path();
    let mut entry: serde_json::Value =
        serde_json::from_slice(&fs::read(&written).unwrap()).unwrap();
    // `key` is the product's recipe, so the old entry below lies where that version looked for it.
    let contract = entry["fields"]["contract"].as_str().unwrap().to_string();
    assert_eq!(entry["key"], key(&contract, &entry["fields"]));

    // The same entry under the old one: only the contract, and with it the key, differs.
    let old_key = key(old, &entry["fields"]);
    entry["fields"]["contract"] = old.into();
    entry["key"] = old_key.clone().into();
    let cache = s.tmp.0.join("cache");
    fs::create_dir_all(&cache).unwrap();
    fs::write(cache.join(format!("{old_key}.json")), entry.to_string()).unwrap();

    let before = s.runs();
    assert_eq!(reason(&s.run(false)), "not-computed");
    assert_eq!(s.runs(), before);
    assert_eq!(cached(&s.run(true)), Some(false));
    assert_eq!(s.runs(), before + 1);
    assert_eq!(cached(&s.run(false)), Some(true));
    assert_eq!(s.runs(), before + 1);
}

#[test]
fn a_cache_that_cannot_be_written_does_not_fail() {
    let s = setup("readonly", &good(), 0);
    let blocker = s.tmp.0.join("not-a-dir");
    fs::write(&blocker, "").unwrap();
    let opts = Options {
        cache_dir: Some(blocker.join("cache")),
        ..s.opts(true)
    };
    let q = quality(&s.root, BASE, HEAD, &s.table, &s.ctx, &opts);
    assert_eq!(cached(&q), Some(false));
}

#[test]
fn without_a_verified_engine() {
    let s = setup("no-engine", &good(), 0);
    let none = PinTable {
        version: "9.9.9",
        platforms: &[],
    };
    let q = quality(&s.root, BASE, HEAD, &none, &s.ctx, &s.opts(true));
    assert_eq!(reason(&q), "engine-missing");
    let q = quality(&s.root, BASE, HEAD, &none, &s.ctx, &s.opts(false));
    assert_eq!(reason(&q), "not-computed");
}

#[test]
fn the_engine_only_ever_gets_a_full_range() {
    let s = setup("args", &good(), 0);
    let q = quality(&s.root, "HEAD", HEAD, &s.table, &s.ctx, &s.opts(true));
    assert_eq!(reason(&q), "not-computed");
    assert_eq!(s.runs(), 0);
}

#[test]
fn a_narrowed_report_is_never_known_or_cached() {
    let partial = good().replace(
        "regressions=",
        "kinds_skipped=\"duplication\" skipped_why=\"memory\" ingest_scope=\"changed-files\" regressions=",
    );
    for code in [2, 6, 0] {
        let s = setup(&format!("partial-{code}"), &partial, code);
        assert_eq!(
            reason(&s.run(true)),
            "engine-partial: memory",
            "exit {code}"
        );
        assert_eq!(reason(&s.run(false)), "not-computed", "exit {code}");
    }
    // Any one of the three marks is enough.
    let s = setup(
        "partial-scope",
        &good().replace(
            "regressions=",
            "ingest_scope=\"changed-files\" regressions=",
        ),
        2,
    );
    assert_eq!(reason(&s.run(true)), "engine-partial: unstated");
    // Exit 6 without a narrowed report is a failure.
    let s = setup("exit-6", &good(), 6);
    assert_eq!(reason(&s.run(true)), "engine-failed: exit 6");
}

#[test]
fn an_unknown_element_is_still_refused() {
    let s = setup(
        "unknown-element",
        &good().replace("<improved", "<other/><improved"),
        0,
    );
    assert_eq!(reason(&s.run(true)), "engine-output-unexpected");
}

#[test]
fn a_cached_report_is_shown_without_the_engine() {
    let s = setup("cache-no-engine", &good(), 2);
    assert_eq!(reason(&s.run(true)), "known");
    fs::remove_file(s.tmp.0.join("bin/ripwire")).unwrap();
    let q = s.run(false);
    assert_eq!(cached(&q), Some(true), "{q:?}");
    assert_eq!(reason(&s.run(true)), "known");
    assert_eq!(s.runs(), 1);
}

#[test]
fn unread_history_is_a_narrowed_report() {
    let s = setup(
        "unread-history",
        &good().replace("regressions=", "unread_history=\"3\" regressions="),
        2,
    );
    assert_eq!(reason(&s.run(true)), "engine-partial: unread-history");
    assert_eq!(reason(&s.run(false)), "not-computed");
    let s = setup(
        "unread-history-6",
        &good().replace("regressions=", "unread_history=\"renames\" regressions="),
        6,
    );
    assert_eq!(reason(&s.run(true)), "engine-partial: unread-history");
    assert_eq!(reason(&s.run(false)), "not-computed");
}

#[test]
fn every_partial_mark_is_refused_and_harmless_marks_are_not() {
    for (i, (mark, why)) in [
        ("memory_stop=\"parse\"", "memory"),
        ("memory_skipped=\"duplication\"", "unstated"),
        ("also_skipped=\"stale-acks\"", "also-skipped"),
        ("shell_cut=\"1\"", "shell-cut"),
    ]
    .into_iter()
    .enumerate()
    {
        let s = setup(
            &format!("mark-{i}"),
            &good().replace("regressions=", &format!("{mark} regressions=")),
            2,
        );
        assert_eq!(
            reason(&s.run(true)),
            format!("engine-partial: {why}"),
            "{mark}"
        );
        assert_eq!(reason(&s.run(false)), "not-computed", "{mark}");
    }
    let s = setup(
        "harmless-marks",
        &good().replace(
            "regressions=",
            "stale_tree=\"1\" renames_window_truncated=\"1\" churn=\"unavailable\" regressions=",
        ),
        2,
    );
    assert_eq!(reason(&s.run(true)), "known");
}

#[test]
fn computing_without_engine_or_entry_is_engine_missing() {
    let s = setup("no-engine-no-entry", &good(), 2);
    fs::remove_file(s.tmp.0.join("bin/ripwire")).unwrap();
    assert_eq!(reason(&s.run(true)), "engine-missing");
    assert_eq!(reason(&s.run(false)), "not-computed");
}

#[test]
fn a_cache_entry_that_fails_the_report_checks_is_a_miss() {
    let s = setup("cache-damaged-valid-json", &good(), 2);
    assert_eq!(reason(&s.run(true)), "known");
    let dir = s.tmp.0.join("cache");
    for e in fs::read_dir(&dir).unwrap().flatten() {
        let p = e.path();
        let t = fs::read_to_string(&p).unwrap();
        let mut v: serde_json::Value = serde_json::from_str(&t).unwrap();
        v["report"]["regressions"] = serde_json::json!(999);
        fs::write(&p, v.to_string()).unwrap();
    }
    assert_eq!(reason(&s.run(false)), "not-computed");
}

/// Reports of the pinned engine for three ranges of this repository, as it printed them.
const RECORDED: [&str; 3] = [
    include_str!("fixtures/quality-0.7.3-74cad2a..70b2e04.xml"),
    include_str!("fixtures/quality-0.7.3-9a9070e..74cad2a.xml"),
    include_str!("fixtures/quality-0.7.3-4dacbdd..9a9070e.xml"),
];

fn parse(text: &str) -> Result<Report, Refused> {
    let id = |name: &str| {
        let rest = text.split_once(&format!(" {name}=\"")).unwrap().1;
        rest[..40].to_string()
    };
    parse_report(text.as_bytes(), &id("base_ref"), &id("target_ref"), "e")
}

#[test]
fn recorded_reports_of_the_pinned_engine_are_read() {
    let counts = RECORDED.map(|text| {
        let r = parse(text).unwrap();
        assert_eq!(r.unscanned_langs, ["rs"]);
        (r.regressions, r.gating, r.minor, r.rows.len())
    });
    assert_eq!(counts, [(4, 1, 0, 4), (16, 3, 5, 16), (16, 2, 10, 16)]);
    // The recordings hold the new root count and two of the new sections.
    assert!(RECORDED[0].contains(" coupling_changes=\"19\""));
    assert!(RECORDED[1].contains("<namesakes ") && RECORDED[1].contains("<ta "));
}

/// `text` with `new` before the closing tag of the report.
fn with_element(text: &str, new: &str) -> String {
    let (head, tail) = text.rsplit_once("</quality-delta>").unwrap();
    format!("{head}{new}</quality-delta>{tail}")
}

#[test]
fn report_only_sections_are_skipped_and_other_elements_refused() {
    for text in RECORDED {
        let plain = parse(text).unwrap();
        for section in [
            "<deps n=\"1\"><dep change=\"add\" pkg=\"x\" now=\"1\" p=\"Cargo.toml:9\" table=\"dependencies\"/></deps>",
            "<namesakes new_fns=\"1\" n=\"1\" expected=\"0.0\"><nn sym=\"f\"/></namesakes>",
        ] {
            assert_eq!(
                parse(&with_element(text, section)).as_ref(),
                Ok(&plain),
                "{section}"
            );
        }
        for element in [
            "<invented/>",
            "<verdict v=\"pass\"/>",
            "<out-of-scope n=\"0\"></out-of-scope>",
            "<ta p=\"a.rs:1\"/>",
        ] {
            let got = parse(&with_element(text, element));
            assert_eq!(got, Err(Refused::Unexpected), "{element}");
        }
    }
}

#[test]
fn every_narrowing_attribute_is_refused() {
    for (attr, why) in [
        ("kinds_skipped=\"duplication\"", "unstated"),
        ("skipped_why=\"selector,memory\"", "selectormemory"),
        ("ingest_scope=\"changed-files\"", "unstated"),
        ("memory_stop=\"crawl\"", "memory"),
        ("memory_skipped=\"duplication\"", "unstated"),
        ("unread_history=\"churn-tree\"", "unread-history"),
        ("also_skipped=\"stale-acks\"", "also-skipped"),
        ("shell_cut=\"1\"", "shell-cut"),
    ] {
        for text in RECORDED {
            let narrowed = text.replacen(" regressions=\"", &format!(" {attr} regressions=\""), 1);
            assert_ne!(narrowed, text);
            assert_eq!(
                parse(&narrowed),
                Err(Refused::Partial(why.into())),
                "{attr}"
            );
        }
    }
}
