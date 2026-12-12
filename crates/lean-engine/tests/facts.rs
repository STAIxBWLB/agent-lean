//! `alean facts` with fake engines and a test-only pin table (criterion 1): every reason,
//! an ambiguous row, a count that does not match its rows, a path outside the root and a
//! truncated answer; and the bounded run itself.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use lean_engine::capture::{FACTS_LIMITS, Limits, Outcome, capture};
use lean_engine::facts::{Facts, Query, Status, facts};
use lean_engine::{Context, PinTable, PlatformPin};
use sha2::{Digest, Sha256};

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let p = std::env::temp_dir().join(format!("alean-facts-{}-{name}", std::process::id()));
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
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "user.name=f",
            "-c",
            "user.email=f@example.invalid",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

/// A repository with two commits; returns (base, head).
fn repo(root: &Path) -> (String, String) {
    git(root, &["init", "-q"]);
    fs::write(root.join("a.rs"), "fn a() {}\n").unwrap();
    git(root, &["add", "-A"]);
    git(root, &["commit", "-qm", "one"]);
    let base = git(root, &["rev-parse", "HEAD"]);
    fs::write(root.join("a.rs"), "fn a() {}\nfn b() {}\n").unwrap();
    git(root, &["commit", "-qam", "two"]);
    (base, git(root, &["rev-parse", "HEAD"]))
}

/// A fake engine printing `stdout` and exiting with `code`, verified by a test pin, in a
/// directory outside the repository.
fn engine(tmp: &Path, script: &str) -> (PinTable, Context) {
    let bin = tmp.join("bin");
    fs::create_dir_all(&bin).unwrap();
    fs::write(bin.join("ripwire"), script).unwrap();
    fs::set_permissions(bin.join("ripwire"), fs::Permissions::from_mode(0o755)).unwrap();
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
        data_dir: Some(tmp.join("data")),
        path_var: Some(bin.into_os_string()),
        cwd: tmp.to_path_buf(),
        platform: "test-os".into(),
    };
    (table, ctx)
}

fn printing(stdout: &str, code: i32) -> String {
    format!("#!/bin/sh\ncat <<'ALEAN_EOF'\n{stdout}\nALEAN_EOF\nexit {code}\n")
}

struct Case {
    _tmp: Dir,
    root: PathBuf,
    base: String,
    table: PinTable,
    ctx: Context,
}

fn case(name: &str, script: impl FnOnce(&str) -> String) -> Case {
    let tmp = Dir::new(name);
    let root = tmp.0.join("repo");
    fs::create_dir_all(&root).unwrap();
    let (base, head) = repo(&root);
    // `@HEAD@` stands for the head commit as the engine abbreviates it.
    let (table, ctx) = engine(&tmp.0, &script(&base).replace("@HEAD@", &head[..9]));
    Case {
        _tmp: tmp,
        root,
        base,
        table,
        ctx,
    }
}

fn run(c: &Case, q: &Query) -> Facts {
    facts(&c.root, q, &c.table, &c.ctx, FACTS_LIMITS)
}

fn run_with(c: &Case, q: &Query, limits: Limits) -> Facts {
    facts(&c.root, q, &c.table, &c.ctx, limits)
}

const HEAD: &str = "<!-- ripwire callers schema=ripwire.callers/v1: legend -->";

fn callers(attrs: &str, body: &str) -> String {
    format!(
        "{HEAD}<callers schema=\"ripwire.callers/v1\" of=\"f\" root=\".\" {attrs}>{body}</callers>"
    )
}

const ONE_DEF: &str = "<def ix=\"1\" t=\"fn\" p=\"a.rs:1\"/>";

fn reason(f: &Facts) -> &str {
    f.reason.as_deref().unwrap_or("")
}

#[test]
fn callers_are_checked_sorted_and_marked_ambiguous() {
    let body = format!(
        "{ONE_DEF}<s t=\"fn\" n=\"zeta\" p=\"b/z.rs:9\" of_def=\"1\"/>\
         <s t=\"fn\" n=\"alpha\" p=\"a.rs:5\" via=\"name\" of_def=\"1~n\"/>\
         <dc in=\"x\" p=\"a.rs:2\" cands=\"1\" via=\"declined\"/>"
    );
    let c = case("callers", |_| {
        printing(
            &callers("defs=\"1\" count=\"2\" counts_floor=\"1\"", &body),
            0,
        )
    });
    let f = run(&c, &Query::Callers("f".into()));
    assert_eq!(f.status, Status::Known, "{f:?}");
    let s = f.symbols.as_ref().unwrap();
    assert_eq!(
        s.iter()
            .map(|s| (s.name.as_str(), s.ambiguous))
            .collect::<Vec<_>>(),
        [("alpha", true), ("zeta", false)]
    );
    assert_eq!((f.defs, f.floor), (Some(1), Some(true)));
    assert_eq!(f.engine.as_deref(), Some("9.9.9"));
    assert_eq!(f.head.as_deref().map(str::len), Some(40));
}

#[test]
fn two_definitions_make_every_row_ambiguous() {
    let body = "<def ix=\"1\" t=\"fn\" p=\"a.rs:1\"/><def ix=\"2\" t=\"fn\" p=\"b.rs:1\"/>\
                <s t=\"fn\" n=\"g\" p=\"a.rs:3\" of_def=\"1\"/>";
    let c = case("two-defs", |_| {
        printing(&callers("defs=\"2\" count=\"1\"", body), 0)
    });
    let f = run(&c, &Query::Callers("f".into()));
    assert_eq!(f.status, Status::Known);
    assert!(f.symbols.unwrap()[0].ambiguous);
    assert_eq!(f.floor, Some(false));
}

#[test]
fn definition_groups_may_be_partly_listed() {
    let row = "<s t=\"fn\" n=\"g\" p=\"a.rs:3\"/>";
    // One group, not listed.
    let c = case("groups-1", |_| {
        printing(&callers("defs=\"1\" count=\"1\"", row), 0)
    });
    assert_eq!(run(&c, &Query::Callers("f".into())).status, Status::Known);
    // Only the groups the rows name, as `defs_listed` says.
    let body = format!("{ONE_DEF}<def ix=\"1\" t=\"fn\" p=\"a.h:1\"/>{row}");
    let c = case("groups-listed", |_| {
        printing(
            &callers("defs=\"20\" defs_listed=\"1\" count=\"1\"", &body),
            0,
        )
    });
    assert_eq!(run(&c, &Query::Callers("f".into())).status, Status::Known);
    // A listing that matches neither.
    let c = case("groups-bad", |_| {
        printing(
            &callers("defs=\"3\" count=\"1\"", &format!("{ONE_DEF}{row}")),
            0,
        )
    });
    assert_eq!(
        reason(&run(&c, &Query::Callers("f".into()))),
        "engine-output-unexpected"
    );
}

#[test]
fn a_count_that_does_not_match_its_rows_is_unexpected() {
    let body = format!("{ONE_DEF}<s t=\"fn\" n=\"g\" p=\"a.rs:3\"/>");
    let c = case("count", |_| {
        printing(&callers("defs=\"1\" count=\"2\"", &body), 0)
    });
    let f = run(&c, &Query::Callers("f".into()));
    assert_eq!(reason(&f), "engine-output-unexpected");
    assert!(f.symbols.is_none());
}

#[test]
fn a_path_outside_the_root_is_unexpected() {
    for p in ["../x.rs:3", "/etc/x.rs:3", "a/../../x.rs:3"] {
        let body = format!("{ONE_DEF}<s t=\"fn\" n=\"g\" p=\"{p}\"/>");
        let c = case(&format!("outside-{}", p.len()), |_| {
            printing(&callers("defs=\"1\" count=\"1\"", &body), 0)
        });
        let f = run(&c, &Query::Callers("f".into()));
        assert_eq!(reason(&f), "engine-output-unexpected", "{p}");
    }
}

#[test]
fn other_checks_give_unexpected() {
    let ok = format!("{ONE_DEF}<s t=\"fn\" n=\"g\" p=\"a.rs:3\"/>");
    let cases = [
        // A different echoed name.
        callers("defs=\"1\" count=\"1\"", &ok).replace("of=\"f\"", "of=\"g\""),
        // Another schema.
        callers("defs=\"1\" count=\"1\"", &ok).replace("callers/v1\" of", "callers/v2\" of"),
        // Another root.
        callers("defs=\"1\" count=\"1\"", &ok).replace("root=\".\"", "root=\"/x\""),
        // No root at all.
        callers("defs=\"1\" count=\"1\"", &ok).replace("root=\".\"", ""),
        // A definition count that does not match.
        callers(
            "defs=\"1\" count=\"1\"",
            &format!("<def ix=\"2\" t=\"fn\" p=\"b.rs:1\"/>{ok}"),
        ),
        // Not XML.
        "not xml at all".to_string(),
        // A row without a line.
        callers(
            "defs=\"1\" count=\"1\"",
            &format!("{ONE_DEF}<s t=\"fn\" n=\"g\" p=\"a.rs\"/>"),
        ),
    ];
    for (i, out) in cases.iter().enumerate() {
        let c = case(&format!("other-{i}"), |_| printing(out, 0));
        let f = run(&c, &Query::Callers("f".into()));
        assert_eq!(reason(&f), "engine-output-unexpected", "case {i}");
    }
}

#[test]
fn a_paged_or_capped_answer_is_truncated() {
    let body = format!("{ONE_DEF}<s t=\"fn\" n=\"g\" p=\"a.rs:3\"/>");
    for attrs in [
        "defs=\"1\" count=\"1\" has_more=\"1\"",
        "defs=\"1\" count=\"1\" capped=\"1\"",
    ] {
        let c = case("truncated", |_| printing(&callers(attrs, &body), 0));
        let f = run(&c, &Query::Callers("f".into()));
        assert_eq!(reason(&f), "truncated", "{attrs}");
    }
}

#[test]
fn not_found_for_callers_and_at() {
    let c = case("not-found", |_| printing(&callers("found=\"0\"", ""), 1));
    assert_eq!(
        reason(&run(&c, &Query::Callers("f".into()))),
        "symbol-not-found"
    );
    // The engine's own not-found reply has no root attribute.
    let c = case("not-found-real", |_| {
        printing(
            "<!-- legend --><callers schema=\"ripwire.callers/v1\" of=\"f\" found=\"0\" near=\"g\"/>",
            1,
        )
    });
    assert_eq!(
        reason(&run(&c, &Query::Callers("f".into()))),
        "symbol-not-found"
    );
    let c = case("at-not-found", |_| {
        "#!/bin/sh\necho \"ripwire: the at flag's seed named no location (secret text)\" >&2\nexit 1\n"
            .to_string()
    });
    let f = run(
        &c,
        &Query::At {
            file: "a.rs".into(),
            line: 9,
        },
    );
    assert_eq!(reason(&f), "symbol-not-found");
    // The engine's text never reaches the result.
    assert!(!format!("{f:?}").contains("secret"));
}

#[test]
fn at_lists_the_chain_outermost_first() {
    let out = "<at schema=\"ripwire.at/v1\" p=\"a.rs\" l=\"2\" sym=\"inner\" chain=\"2\" root=\".\">\
               <s n=\"outer\" t=\"fn\" l=\"1\" el=\"9\"/><s n=\"inner\" t=\"fn\" l=\"2\" el=\"3\"/></at>";
    let c = case("at", |_| printing(out, 0));
    let f = run(
        &c,
        &Query::At {
            file: "a.rs".into(),
            line: 2,
        },
    );
    assert_eq!(f.status, Status::Known, "{f:?}");
    let s = f.symbols.unwrap();
    assert_eq!((s[0].name.as_str(), s[0].end_line), ("outer", Some(9)));
    assert_eq!(s[1].name, "inner");
    // An echoed line that is not the one asked for.
    let c = case("at-wrong", |_| {
        printing(&out.replace("l=\"2\" sym", "l=\"3\" sym"), 0)
    });
    let f = run(
        &c,
        &Query::At {
            file: "a.rs".into(),
            line: 2,
        },
    );
    assert_eq!(reason(&f), "engine-output-unexpected");
}

fn pr_context(base: &str, files: &str, attrs: &str) -> String {
    format!(
        "<!-- legend --><pr-context schema=\"ripwire.pr-context/v1\" base=\"{base}\" root=\".\" \
         anchor=\"merge-base\" direction=\"head-since-fork\" at=\"@HEAD@+dirty\" base_sha=\"{}\" trim_level=\"0\" truncated=\"none\" counts_floor=\"1\" {attrs}>{files}</pr-context>",
        &base[..9]
    )
}

const PR_FILE: &str = "<file p=\"a.rs\" symbols=\"2\"><impact dependents=\"1\" shown=\"1\" capped=\"1\"/>\
    <changed-symbols count=\"2\"><s t=\"fn\" n=\"b\" p=\"a.rs:2\"/><s t=\"fn\" n=\"a\" p=\"a.rs:1\"/></changed-symbols></file>\
    <file p=\"README.md\" symbols=\"1\"><changed-symbols count=\"1\" sections=\"1\"></changed-symbols></file>";

#[test]
fn pr_context_lists_every_changed_symbol() {
    let c = case("pr", |b| {
        printing(&pr_context(b, PR_FILE, "files=\"2\""), 0)
    });
    let f = run(&c, &Query::PrContext("HEAD~1".into()));
    assert_eq!(f.status, Status::Known, "{f:?}");
    assert_eq!(f.base.as_deref(), Some(c.base.as_str()));
    let names: Vec<_> = f.symbols.unwrap().iter().map(|s| s.name.clone()).collect();
    assert_eq!(names, ["a", "b"]);
}

#[test]
fn pr_context_checks() {
    let trimmed = PR_FILE.replace("<s t=\"fn\" n=\"a\" p=\"a.rs:1\"/>", "");
    type Make = Box<dyn Fn(&str) -> String>;
    let cases: [(&str, Make); 5] = [
        (
            "truncated",
            Box::new(|b| pr_context(b, PR_FILE, "files=\"2\" capped=\"1\"")),
        ),
        (
            "truncated",
            Box::new(move |b| {
                pr_context(b, &trimmed, "files=\"2\"")
                    .replace("truncated=\"none\"", "truncated=\"caller-lists\"")
            }),
        ),
        (
            "engine-output-unexpected",
            Box::new(|b| {
                pr_context(
                    b,
                    &PR_FILE.replace("<s t=\"fn\" n=\"a\" p=\"a.rs:1\"/>", ""),
                    "files=\"2\"",
                )
            }),
        ),
        (
            "engine-output-unexpected",
            Box::new(|b| pr_context(b, PR_FILE, "files=\"3\"")),
        ),
        (
            "engine-output-unexpected",
            Box::new(|b| {
                pr_context(
                    b,
                    &PR_FILE.replace("p=\"a.rs:2\"", "p=\"c.rs:2\""),
                    "files=\"2\"",
                )
            }),
        ),
    ];
    for (i, (want, out)) in cases.iter().enumerate() {
        let c = case(&format!("pr-{i}"), |b| printing(&out(b), 0));
        let f = run(&c, &Query::PrContext("HEAD~1".into()));
        assert_eq!(reason(&f), *want, "case {i}");
    }
    // Another HEAD, or another direction.
    for (name, from, to) in [
        ("pr-head", "at=\"@HEAD@+dirty\"", "at=\"0123456789\""),
        ("pr-direction", "head-since-fork", "head-since-ref-tip"),
    ] {
        let c = case(name, |b| {
            printing(&pr_context(b, PR_FILE, "files=\"2\"").replace(from, to), 0)
        });
        assert_eq!(
            reason(&run(&c, &Query::PrContext("HEAD~1".into()))),
            "engine-output-unexpected",
            "{name}"
        );
    }
    // A merge base the engine reports that is not git's.
    let c = case("pr-anchor", |b| {
        printing(
            &pr_context(b, PR_FILE, "files=\"2\"").replace(
                &format!("base_sha=\"{}\"", &b[..9]),
                "base_sha=\"000000000\"",
            ),
            0,
        )
    });
    assert_eq!(
        reason(&run(&c, &Query::PrContext("HEAD~1".into()))),
        "engine-output-unexpected"
    );
}

#[test]
fn engine_failures() {
    let c = case("failed", |_| {
        "#!/bin/sh\necho 'secret' >&2\nexit 7\n".to_string()
    });
    let f = run(&c, &Query::Callers("f".into()));
    assert_eq!(reason(&f), "engine-failed: exit 7");
    assert!(!format!("{f:?}").contains("secret"));

    let c = case("timeout", |_| "#!/bin/sh\nsleep 30\n".to_string());
    let limits = Limits {
        time: Duration::from_millis(300),
        ..FACTS_LIMITS
    };
    assert_eq!(
        reason(&run_with(&c, &Query::Callers("f".into()), limits)),
        "engine-timeout"
    );

    let c = case("large", |_| "#!/bin/sh\nyes aaaaaaaaaaaaaaaa\n".to_string());
    let limits = Limits {
        stdout_bytes: 1 << 16,
        ..FACTS_LIMITS
    };
    assert_eq!(
        reason(&run_with(&c, &Query::Callers("f".into()), limits)),
        "engine-output-too-large"
    );
}

#[test]
fn missing_engine_and_git_reasons() {
    let c = case("missing", |_| String::new());
    let other = PinTable {
        version: "9.9.9",
        platforms: &[],
    };
    let f = facts(
        &c.root,
        &Query::Callers("f".into()),
        &other,
        &c.ctx,
        FACTS_LIMITS,
    );
    assert_eq!(reason(&f), "engine-missing");
    assert_eq!(f.engine, None);

    let outside = Dir::new("not-a-repo");
    let f = facts(
        &outside.0,
        &Query::Callers("f".into()),
        &c.table,
        &c.ctx,
        FACTS_LIMITS,
    );
    assert_eq!(reason(&f), "not-a-git-work-tree");

    let f = run(&c, &Query::PrContext("no-such-ref".into()));
    assert!(reason(&f).starts_with("git-failed: "), "{f:?}");
}

#[test]
fn capture_drains_stderr_and_keeps_exit_codes() {
    // 1 MiB on stderr before any stdout: a run that did not drain it would hang.
    let mut cmd = Command::new("sh");
    cmd.args(["-c", "head -c 1048576 /dev/zero >&2; echo out; exit 4"]);
    match capture(cmd, FACTS_LIMITS) {
        Outcome::Exited {
            code,
            stdout,
            stderr,
        } => {
            assert_eq!(code, Some(4));
            assert_eq!(stdout, b"out\n");
            assert_eq!(stderr.len(), FACTS_LIMITS.stderr_bytes);
        }
        o => panic!("{o:?}"),
    }
}

/// Whether a process with this pid is still running (a zombie counts as gone).
fn alive(pid: &str) -> bool {
    let out = Command::new("ps")
        .args(["-o", "stat=", "-p", pid])
        .output()
        .unwrap();
    let stat = String::from_utf8_lossy(&out.stdout);
    let stat = stat.trim();
    !stat.is_empty() && !stat.starts_with('Z')
}

#[test]
fn a_grandchild_holding_the_pipe_is_killed() {
    let tmp = Dir::new("grandchild");
    let pidfile = tmp.0.join("pid");
    let mut cmd = Command::new("sh");
    cmd.arg("-c").arg(format!(
        "sleep 60 & echo $! > '{}'; exit 0",
        pidfile.display()
    ));
    let start = Instant::now();
    let o = capture(
        cmd,
        Limits {
            time: Duration::from_millis(500),
            ..FACTS_LIMITS
        },
    );
    assert_eq!(o, Outcome::Timeout);
    assert!(start.elapsed() < Duration::from_secs(5));
    let pid = fs::read_to_string(&pidfile).unwrap();
    let pid = pid.trim();
    let gone = (0..50).any(|_| {
        std::thread::sleep(Duration::from_millis(20));
        !alive(pid)
    });
    assert!(gone, "the grandchild {pid} is still running");
}

#[test]
fn capture_holds_little_beyond_the_output_limit() {
    // A fast writer and a slow consumer: the queue is bounded, so the run ends as soon as
    // the limit is passed, and quickly.
    let mut cmd = Command::new("sh");
    cmd.args(["-c", "head -c 104857600 /dev/zero"]);
    let start = Instant::now();
    let o = capture(
        cmd,
        Limits {
            stdout_bytes: 1 << 20,
            ..FACTS_LIMITS
        },
    );
    assert_eq!(o, Outcome::TooLarge);
    assert!(start.elapsed() < Duration::from_secs(5));
}

#[test]
fn an_answer_without_its_root_is_unexpected() {
    let at = "<at schema=\"ripwire.at/v1\" p=\"a.rs\" l=\"2\" sym=\"g\" chain=\"1\"><s n=\"g\" t=\"fn\" l=\"1\" el=\"3\"/></at>";
    let row = format!("{ONE_DEF}<s t=\"fn\" n=\"g\" p=\"a.rs:3\"/>");
    let edges = |tag: &str| {
        format!("<{tag} schema=\"ripwire.{tag}/v1\" of=\"f\" defs=\"1\" count=\"1\">{row}</{tag}>")
    };
    let queries = [
        (
            "noroot-at",
            at.to_string(),
            Query::At {
                file: "a.rs".into(),
                line: 2,
            },
        ),
        (
            "noroot-callers",
            edges("callers"),
            Query::Callers("f".into()),
        ),
        (
            "noroot-callees",
            edges("callees"),
            Query::Callees("f".into()),
        ),
    ];
    for (name, out, q) in queries {
        let c = case(name, |_| printing(&out, 0));
        assert_eq!(reason(&run(&c, &q)), "engine-output-unexpected", "{name}");
    }
    let c = case("noroot-pr", |b| {
        printing(
            &pr_context(b, PR_FILE, "files=\"2\"").replace(" root=\".\"", ""),
            0,
        )
    });
    assert_eq!(
        reason(&run(&c, &Query::PrContext("HEAD~1".into()))),
        "engine-output-unexpected"
    );
    // A not-found reply may leave the root out, but a root it names must be ".".
    let c = case("noroot-callees-nf", |_| {
        printing(
            "<callees schema=\"ripwire.callees/v1\" of=\"f\" found=\"0\"/>",
            1,
        )
    });
    assert_eq!(
        reason(&run(&c, &Query::Callees("f".into()))),
        "symbol-not-found"
    );
    let c = case("badroot-nf", |_| {
        printing(
            "<callers schema=\"ripwire.callers/v1\" of=\"f\" root=\"/x\" found=\"0\"/>",
            1,
        )
    });
    // Exit 1 with a reply that fails its check is the engine's failure, not a not-found.
    assert_eq!(
        reason(&run(&c, &Query::Callers("f".into()))),
        "engine-failed: exit 1"
    );
}
