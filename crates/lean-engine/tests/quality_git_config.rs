//! The quality engine runs without the user's git configuration, replace refs and attributes,
//! and with a scratch directory of its own (#69). Each case runs the engine from a child process of this test binary that gets the
//! case's environment, so this process never changes its own.
#![cfg(unix)]

use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use lean_engine::capture::QUALITY_LIMITS;
use lean_engine::quality::{Options, Quality, quality};
use lean_engine::{Context, PinTable, PlatformPin};
use sha2::{Digest, Sha256};

const BASE: &str = "1111111111111111111111111111111111111111";
const HEAD: &str = "2222222222222222222222222222222222222222";

/// In a child: the directory of the parent's fixture.
const CHILD: &str = "ALEAN_TEST_QUALITY_FIXTURE";

/// For the fake engine: the `safe.directory` entries it expects after alean's own four,
/// separated by spaces.
const TRUST: &str = "ALEAN_TEST_TRUST";

/// A command without the caller's git settings and files: an inherited `GIT_DIR` would send the
/// fixture's git commands, and the engine's, to the caller's repository, and the caller's system
/// and home files could fail or change them. Its home is the empty `home` of the fixture, and its
/// `TMPDIR` the fixture's `tmp`, which holds a file as the scratch directory of `alean rw` would.
fn clean(program: impl AsRef<std::ffi::OsStr>, tmp: &Path) -> Command {
    let mut c = Command::new(program);
    for (name, _) in std::env::vars_os() {
        if name.as_encoded_bytes().starts_with(b"GIT_") {
            c.env_remove(name);
        }
    }
    c.env("HOME", tmp.join("home"))
        .env("XDG_CONFIG_HOME", tmp.join("home/.config"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env_remove("TAR_OPTIONS")
        .env_remove("TAR_READER_OPTIONS")
        // Each entry would be one more of the count the fake engine checks; the trust case
        // sets it.
        .env_remove("ALEAN_SAFE_DIRECTORY")
        .env_remove("RIPWIRE_CACHE_DIR")
        .env_remove("RIPWIRE_QUALITY_OFF")
        .env_remove("RIPWIRE_X")
        // The memory limits pass on; the fake engine checks both.
        .env("RIPWIRE_MAX_MEMORY", "1G")
        .env("RIPWIRE_MEM_BUDGET_MB", "900")
        .env_remove(TRUST)
        .env("TMPDIR", tmp.join("tmp"));
    c
}

fn git(tmp: &Path, dir: &Path, args: &[&str]) -> Vec<u8> {
    let out = clean("git", tmp)
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?}: {out:?}");
    out.stdout
}

/// A fresh directory: never one, or a link, that is already there, which stays untouched.
struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        for n in 0.. {
            let leaf = format!("alean-quality-git-{}-{n}", std::process::id());
            let p = std::env::temp_dir().join(leaf);
            match fs::create_dir(&p) {
                Ok(()) => return Dir(p.canonicalize().unwrap()),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("{}: {e}", p.display()),
            }
        }
        unreachable!()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A case: its name, its environment and what a run with it and nothing kept out exits with.
type Case = (&'static str, Vec<(&'static str, OsString)>, i32);

/// What the fake engine exits with when git read a setting, an entry past the count reached it,
/// an attribute dropped the file from `git archive`, a replacement changed the file, or the
/// engine shares a scratch directory, or `git archive` writes read-only files; none is
/// an exit that alean reads as a report.
const SETTING: i32 = 1;
const ATTRIBUTE: i32 = 3;
const REPLACEMENT: i32 = 4;
const ENTRY: i32 = 5;
const SCRATCH: i32 = 7;
const MODE: i32 = 8;
/// A variable of the engine itself reached it.
const ENGINE: i32 = 9;

/// Every way the user's configuration and attributes reach git, each with what the engine run
/// with it and nothing kept out exits with. The fixture's replacement fails a run with none.
fn cases(tmp: &Path) -> Vec<Case> {
    let pairs = |p: &[(&'static str, &str)]| p.iter().map(|(k, v)| (*k, v.into())).collect();
    let mut cases = vec![
        ("no user configuration", Vec::new(), REPLACEMENT),
        (
            "GIT_CONFIG_GLOBAL",
            vec![("GIT_CONFIG_GLOBAL", tmp.join("gitconfig").into())],
            SETTING,
        ),
        (
            "GIT_CONFIG_PARAMETERS",
            pairs(&[("GIT_CONFIG_PARAMETERS", "'core.abbrev'='bogus'")]),
            SETTING,
        ),
        // A count of five: the four entries the isolation replaces, and one past them.
        (
            "GIT_CONFIG_COUNT",
            pairs(&[
                ("GIT_CONFIG_COUNT", "5"),
                ("GIT_CONFIG_KEY_0", "user.name"),
                ("GIT_CONFIG_VALUE_0", "t"),
                ("GIT_CONFIG_KEY_1", "user.email"),
                ("GIT_CONFIG_VALUE_1", "t@t"),
                ("GIT_CONFIG_KEY_2", "user.signingKey"),
                ("GIT_CONFIG_VALUE_2", "t"),
                ("GIT_CONFIG_KEY_3", "user.signingKey"),
                ("GIT_CONFIG_VALUE_3", "t"),
                ("GIT_CONFIG_KEY_4", "core.abbrev"),
                ("GIT_CONFIG_VALUE_4", "bogus"),
            ]),
            SETTING,
        ),
        (
            "GIT_CONFIG_KEY_0",
            pairs(&[
                ("GIT_CONFIG_COUNT", "1"),
                ("GIT_CONFIG_KEY_0", "core.abbrev"),
                ("GIT_CONFIG_VALUE_0", "bogus"),
            ]),
            SETTING,
        ),
        // The default attributes file, under the home the engine keeps.
        (
            "XDG_CONFIG_HOME/git/attributes",
            vec![("XDG_CONFIG_HOME", tmp.join("xdg").into())],
            ATTRIBUTE,
        ),
        (
            "GIT_ATTR_SOURCE",
            pairs(&[("GIT_ATTR_SOURCE", "refs/heads/none")]),
            ATTRIBUTE,
        ),
        // The engine would keep its snapshots there, not under the TMPDIR of the run.
        (
            "RIPWIRE_CACHE_DIR",
            vec![("RIPWIRE_CACHE_DIR", tmp.join("tmp").into())],
            ENGINE,
        ),
        // It would leave rows out and not say so.
        (
            "RIPWIRE_QUALITY_OFF",
            pairs(&[("RIPWIRE_QUALITY_OFF", "super-linear")]),
            ENGINE,
        ),
        // Any other of its variables, also one of a later release.
        ("RIPWIRE_X", pairs(&[("RIPWIRE_X", "1")]), ENGINE),
    ];
    if let Some(repo) = tmp.join("repo").to_str() {
        // A repository of another owner that the user trusts (#70): its entries follow alean's
        // own, and git refuses it without them.
        cases.push((
            "ALEAN_SAFE_DIRECTORY",
            pairs(&[
                ("GIT_TEST_ASSUME_DIFFERENT_OWNER", "1"),
                ("ALEAN_SAFE_DIRECTORY", &format!("/nonexistent:{repo}")),
                (TRUST, &format!("/nonexistent {repo}")),
            ]),
            SETTING,
        ));
    } else {
        eprintln!("skipped ALEAN_SAFE_DIRECTORY: non-UTF-8 fixture path");
    }
    cases
}

#[test]
fn an_uncached_report_ignores_the_users_git_configuration() {
    let tmp = Dir::new();
    let root = tmp.0.join("repo");
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(tmp.0.join("home/.config")).unwrap();
    fs::create_dir_all(tmp.0.join("tmp/ripwire")).unwrap();
    let t = &tmp.0;
    git(t, &root, &["init", "-q"]);
    fs::write(root.join("f"), "original\n").unwrap();
    git(t, &root, &["add", "f"]);
    git(t, &root, &["commit", "-q", "-m", "x"]);
    // A replacement of the file's blob, which git uses unless told not to.
    fs::write(t.join("replaced"), "replaced\n").unwrap();
    let replaced = git(t, &root, &["hash-object", "-w", "../replaced"]);
    let original = git(t, &root, &["rev-parse", "HEAD:f"]);
    let id = |b: Vec<u8>| String::from_utf8(b).unwrap().trim().to_string();
    git(t, &root, &["replace", &id(original), &id(replaced)]);
    // On some older git this setting, read after the environment, overrides
    // GIT_NO_REPLACE_OBJECTS (reported for 2.39; 2.47 and later keep the variable).
    git(t, &root, &["config", "core.useReplaceRefs", "true"]);
    // A repository setting that would make the archived files read-only.
    git(t, &root, &["config", "tar.umask", "0222"]);
    fs::create_dir(root.join("sub")).unwrap();
    fs::write(t.join("gitconfig"), "[core]\n\tabbrev = bogus\n").unwrap();
    fs::create_dir_all(t.join("xdg/git")).unwrap();
    fs::write(t.join("xdg/git/attributes"), "f export-ignore\n").unwrap();

    // A fake engine that starts git itself, as the real one does, and reports only if git
    // read no bogus setting, no entry past the count reached it, `git archive` kept the file,
    // the file is the one committed and writable, and its TMPDIR is an empty directory, where
    // it leaves a `ripwire` entry. It writes down the TMPDIR it got.
    let report = format!(
        "<quality-delta schema=\"ripwire.quality-delta/v1\" base_ref=\"{BASE}\" \
         target_ref=\"{HEAD}\" regressions=\"0\" gating=\"0\" minor=\"0\"></quality-delta>"
    );
    let script = format!(
        "#!/bin/sh\n[ \"$GIT_ATTR_NOSYSTEM\" = 1 ] || exit {ATTRIBUTE}\n\
         [ -z \"${{TAR_OPTIONS+set}}${{TAR_READER_OPTIONS+set}}\" ] || exit {ATTRIBUTE}\n\
         env | grep -a '^RIPWIRE_' | grep -Eaqv '^RIPWIRE_(MAX_MEMORY|MEM_BUDGET_MB)=' && exit {ENGINE}\n\
         [ \"$RIPWIRE_MAX_MEMORY$RIPWIRE_MEM_BUDGET_MB\" = 1G900 ] || exit {ENGINE}\n\
         git rev-parse --short HEAD >/dev/null || exit {SETTING}\n\
         [ -z \"${{ALEAN_SAFE_DIRECTORY+set}}\" ] || exit {ENTRY}\n\
         n=4; for d in ${TRUST}; do\n\
         eval \"k=\\$GIT_CONFIG_KEY_$n v=\\$GIT_CONFIG_VALUE_$n\"\n\
         [ \"$k\" = safe.directory ] && [ \"$v\" = \"$d\" ] || exit {ENTRY}; n=$((n + 1)); done\n\
         eval \"[ -z \\\"\\${{GIT_CONFIG_KEY_$n+set}}\\${{GIT_CONFIG_VALUE_$n+set}}\\\" ]\" || exit {ENTRY}\n\
         git archive HEAD | tar -tf - | grep -qx f || exit {ATTRIBUTE}\n\
         [ \"$(git cat-file -p HEAD:f)\" = original ] || exit {REPLACEMENT}\n\
         git archive HEAD | tar -tvf - | grep -q '^-rw-r--r--' || exit {MODE}\n\
         printf '%s' \"$TMPDIR\" > ../scratch\n\
         ls -A \"$TMPDIR\" > ../listing || exit {SCRATCH}\n\
         [ -s ../listing ] && exit {SCRATCH}\n\
         mkdir \"$TMPDIR/ripwire\" || exit {SCRATCH}\n\
         cat <<'ALEAN_EOF'\n{report}\nALEAN_EOF\n"
    );
    let bin = tmp.0.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let engine = bin.join("ripwire");
    // Written from a child shell, so no writable descriptor of it is held here (#42).
    let st = Command::new("/bin/sh")
        .args([
            "-c",
            "printf '%s' \"$2\" > \"$1\" && chmod 755 \"$1\"",
            "sh",
        ])
        .arg(&engine)
        .arg(&script)
        .status()
        .unwrap();
    assert!(st.success());

    for (how, env, fails) in cases(t) {
        // The case reaches git when nothing keeps it out, so it can fail.
        let plain = clean(&engine, t)
            .current_dir(&root)
            .envs(env.iter().map(|(k, v)| (k, v)))
            .output()
            .unwrap();
        // git before 2.32 ignores GIT_CONFIG_GLOBAL, and before 2.41 GIT_ATTR_SOURCE: the
        // replacement fails the run first. The README documents the first limit.
        if plain.status.code() == Some(REPLACEMENT)
            && ["GIT_CONFIG_GLOBAL", "GIT_ATTR_SOURCE"].contains(&how)
        {
            eprintln!("skipped {how}: this git ignores it");
            continue;
        }
        if how == "ALEAN_SAFE_DIRECTORY" && !trust_testable(t, &root) {
            eprintln!(
                "skipped {how}: this git has no ownership check to test, or ignores a \
                       command-line safe.directory, or the fixture's path cannot be listed"
            );
            continue;
        }
        assert_eq!(plain.status.code(), Some(fails), "{how}: {plain:?}");
        let exe = std::env::current_exe().unwrap();
        // Started below the repository root with a relative TMPDIR, which names the fixture's
        // `tmp` from there only.
        let out = clean(exe, t)
            .current_dir(root.join("sub"))
            .env("TMPDIR", "../../tmp")
            // The fixture's git reads no system attributes; the engine must not either.
            .env("GIT_ATTR_NOSYSTEM", "0")
            // GNU tar would drop the file; the engine must not get this.
            .env("TAR_OPTIONS", "--exclude=f")
            .env("TAR_READER_OPTIONS", "tar:hdrcharset=ISO-8859-1")
            .args(["--exact", "engine_run_of_a_case", "--nocapture"])
            .env(CHILD, &tmp.0)
            .envs(env.iter().map(|(k, v)| (k, v)))
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success() && stdout.contains("1 passed"),
            "{how}: {out:?}"
        );
        // The engine's scratch directory is gone after the run.
        let scratch = PathBuf::from(OsString::from_vec(fs::read(t.join("scratch")).unwrap()));
        let parent = scratch.parent().unwrap().canonicalize().unwrap();
        assert!(
            parent == t.join("tmp") && !scratch.exists(),
            "{how}: {scratch:?}"
        );
        fs::remove_file(t.join("scratch")).unwrap();
    }
}

/// Whether git refuses the fixture as another owner's (2.35.2) and a command-line
/// `safe.directory` opens it again (2.38), and its path holds no separator of either list.
fn trust_testable(tmp: &Path, root: &Path) -> bool {
    let run = |entry: Option<String>| {
        let mut c = clean("git", tmp);
        if let Some(e) = entry {
            c.args(["-c", &e]);
        }
        c.current_dir(root)
            .env("GIT_TEST_ASSUME_DIFFERENT_OWNER", "1")
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap()
            .status
            .success()
    };
    let path = root.to_str().unwrap();
    !path.contains([':', ' ', '\t', '\n'])
        && !run(None)
        && run(Some(format!("safe.directory={path}")))
}

/// The engine run of one case, in a child that the test above starts; nothing on its own.
#[test]
fn engine_run_of_a_case() {
    let Some(tmp) = std::env::var_os(CHILD).map(PathBuf::from) else {
        return;
    };
    let root = tmp.join("repo");
    let bin = tmp.join("bin");
    let sha: String = Sha256::digest(fs::read(bin.join("ripwire")).unwrap())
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
    // Found as installed under the fixture, by its path: a PATH list would split a fixture
    // directory that holds a colon.
    let ctx = Context {
        data_dir: Some(tmp.clone()),
        path_var: None,
        cwd: root.clone(),
        platform: "test-os".into(),
    };
    // No cache: every run starts the engine.
    let opts = Options {
        cache_dir: None,
        compute: true,
        limits: QUALITY_LIMITS,
    };
    match quality(&root, BASE, HEAD, &table, &ctx, &opts) {
        Quality::Known { cached, .. } => assert!(!cached),
        Quality::Unknown { reason, .. } => panic!("{reason}"),
    }
}

#[test]
fn non_utf8_fixture_keeps_all_cases_except_trust() {
    let tmp = PathBuf::from(OsString::from_vec(vec![255]));
    let names = |p: &Path| cases(p).into_iter().map(|c| c.0).collect::<Vec<_>>();
    let mut expected = names(Path::new("fixture"));
    expected.retain(|name| *name != "ALEAN_SAFE_DIRECTORY");
    assert_eq!(names(&tmp), expected);
}

// Linux permits a non-UTF-8 directory on disk. Exercise the child and fake engine too.
#[cfg(target_os = "linux")]
#[test]
fn quality_runs_under_non_utf8_tmpdir() {
    let parent = Dir::new();
    let tmp = parent.0.join(OsString::from_vec(vec![255]));
    fs::create_dir(&tmp).unwrap();
    let out = Command::new(std::env::current_exe().unwrap())
        .env("TMPDIR", tmp)
        .args([
            "--exact",
            "an_uncached_report_ignores_the_users_git_configuration",
            "--nocapture",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success() && String::from_utf8_lossy(&out.stdout).contains("1 passed"),
        "{out:?}"
    );
}
