//! Ending alean during a run ends the engine, and a later run removes the directories of ended
//! processes (#129). alean is played by this test binary started again (`helper`), so a signal
//! can be sent to it alone. Only processes started here are signalled, by pid.

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use lean_engine::capture::{Outcome, QUALITY_LIMITS, capture};
use lean_engine::quality::{Options, quality};
use lean_engine::{Context, PinTable, PlatformPin};
use sha2::{Digest, Sha256};

const BASE: &str = "1111111111111111111111111111111111111111";
const HEAD: &str = "2222222222222222222222222222222222222222";
const ENDING: [i32; 3] = [libc::SIGINT, libc::SIGTERM, libc::SIGHUP];
const MODE: &str = "ALEAN_TEST_MODE";
const DIR: &str = "ALEAN_TEST_DIR";

/// Starts a group and tells the test about it, then outlives every wait of the tests.
const SLEEPS: &str = "sleep 60 & echo $! > \"$ALEAN_TEST_DIR/child\"\n\
    echo copy > \"$TMPDIR/source\"\necho $$ > \"$ALEAN_TEST_DIR/engine\"\nwait\n";

struct Dir(PathBuf);

impl Dir {
    /// A fixture whose engine runs `body`. Its `tmp` is the temporary directory of the runs.
    fn new(name: &str, body: &str) -> Self {
        let p = std::env::temp_dir().join(format!("alean-signals-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        for d in ["repo", "bin", "tmp"] {
            fs::create_dir_all(p.join(d)).unwrap();
        }
        let d = Dir(p.canonicalize().unwrap());
        d.engine(body);
        d
    }

    /// Written by a child shell, so no other test's child inherits a writable descriptor (#42).
    fn engine(&self, body: &str) {
        let ok = Command::new("/bin/sh")
            .args([
                "-c",
                "printf '#!/bin/sh\\n%s' \"$2\" > \"$1\" && chmod 755 \"$1\"",
                "sh",
            ])
            .arg(self.0.join("bin/ripwire"))
            .arg(body)
            .status()
            .unwrap();
        assert!(ok.success());
    }

    fn tmp(&self) -> PathBuf {
        self.0.join("tmp")
    }

    fn left(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.tmp())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    /// Waits for a file with a full line in it and returns that line.
    fn line(&self, name: &str) -> String {
        let until = Instant::now() + Duration::from_secs(20);
        loop {
            if let Ok(s) = fs::read_to_string(self.0.join(name))
                && s.ends_with('\n')
            {
                return s.trim().to_string();
            }
            assert!(Instant::now() < until, "no {name}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Starts the helper with default actions for the three signals, except `ignored`, and with
    /// only `blocked` in its signal mask.
    fn start(&self, mode: &str, ignored: Option<i32>, blocked: Option<i32>) -> Child {
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.args(["--exact", "helper", "--nocapture"])
            .env(MODE, mode)
            .env(DIR, &self.0)
            .env("TMPDIR", self.tmp())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .process_group(0);
        // SAFETY: the closure only makes async-signal-safe calls on its own values.
        unsafe {
            cmd.pre_exec(move || {
                for s in ENDING {
                    let action = if ignored == Some(s) {
                        libc::SIG_IGN
                    } else {
                        libc::SIG_DFL
                    };
                    libc::signal(s, action);
                }
                let mut set: libc::sigset_t = std::mem::zeroed();
                libc::sigemptyset(&mut set);
                if let Some(s) = blocked {
                    libc::sigaddset(&mut set, s);
                }
                libc::sigprocmask(libc::SIG_SETMASK, &set, std::ptr::null_mut());
                Ok(())
            });
        }
        cmd.spawn().unwrap()
    }

    /// One whole run; returns the quality part it got.
    fn run(&self) -> String {
        let mut c = self.start("quality", None, None);
        assert!(c.wait().unwrap().success());
        self.line("result")
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn good() -> String {
    format!(
        "echo '<quality-delta schema=\"ripwire.quality-delta/v1\" base_ref=\"{BASE}\" \
         target_ref=\"{HEAD}\" regressions=\"0\" gating=\"0\" minor=\"0\"></quality-delta>'\n"
    )
}

fn send(pid: i32, sig: i32) {
    // SAFETY: kill(2) takes two integers. The process was started by this test and is not
    // reaped yet.
    assert_eq!(unsafe { libc::kill(pid, sig) }, 0);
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

fn assert_gone(pids: &[String]) {
    let until = Instant::now() + Duration::from_secs(1);
    while pids.iter().any(|p| alive(p)) {
        assert!(Instant::now() < until, "still running: {pids:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The pid of a process that has ended.
fn ended() -> u32 {
    let mut c = Command::new("true").spawn().unwrap();
    c.wait().unwrap();
    c.id()
}

// The test and the helper it starts share a PID namespace.
#[cfg(target_os = "linux")]
fn pid_namespace() -> u64 {
    let link = fs::read_link("/proc/self/ns/pid").unwrap();
    let target = link.to_str().unwrap();
    let number = target
        .strip_prefix("pid:[")
        .unwrap()
        .strip_suffix(']')
        .unwrap();
    number.parse().unwrap()
}

fn run_name(pid: u32, run: u64) -> String {
    #[cfg(target_os = "linux")]
    let suffix = format!("-{}", pid_namespace());
    #[cfg(not(target_os = "linux"))]
    let suffix = "";
    format!("alean-quality-{pid}-{run}{suffix}")
}

/// Which of the watched signals are blocked and ignored in this thread and process.
fn signal_state() -> String {
    let mut out = String::new();
    for s in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP, libc::SIGUSR1] {
        // SAFETY: both calls only read the present state into local values.
        let (blocked, action) = unsafe {
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::pthread_sigmask(libc::SIG_BLOCK, std::ptr::null(), &mut set);
            let mut act: libc::sigaction = std::mem::zeroed();
            libc::sigaction(s, std::ptr::null(), &mut act);
            (libc::sigismember(&set, s) == 1, act.sa_sigaction)
        };
        let action = match action {
            libc::SIG_DFL => "default",
            libc::SIG_IGN => "ignored",
            _ => "handler",
        };
        out.push_str(&format!("{s}:{blocked}:{action} "));
    }
    out + "\n"
}

/// Not a test of its own: what the other tests start as alean.
#[test]
fn helper() {
    let Ok(mode) = std::env::var(MODE) else {
        return;
    };
    let dir = PathBuf::from(std::env::var_os(DIR).unwrap());
    match mode.as_str() {
        "quality" => {
            let q = run_quality(&dir);
            fs::write(dir.join("result"), q + "\n").unwrap();
        }
        "state" => fs::write(dir.join("in-engine"), signal_state()).unwrap(),
        "capture" => {
            let mut cmd = Command::new(std::env::current_exe().unwrap());
            cmd.args(["--exact", "helper"]).env(MODE, "state");
            let o = capture(cmd, QUALITY_LIMITS);
            assert!(matches!(o, Outcome::Exited { code: Some(0), .. }), "{o:?}");
            fs::write(dir.join("after"), signal_state()).unwrap();
        }
        m => panic!("unknown mode {m}"),
    }
}

fn run_quality(dir: &Path) -> String {
    let sha: String = Sha256::digest(fs::read(dir.join("bin/ripwire")).unwrap())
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
        data_dir: None,
        path_var: Some(dir.join("bin").into_os_string()),
        cwd: dir.join("repo"),
        platform: "test-os".into(),
    };
    let opts = Options {
        cache_dir: Some(dir.join("cache")),
        compute: true,
        limits: QUALITY_LIMITS,
    };
    let q = quality(&dir.join("repo"), BASE, HEAD, &table, &ctx, &opts);
    serde_json::to_string(&q).unwrap()
}

#[test]
fn a_signal_to_alean_alone_ends_the_engine_and_its_child() {
    for sig in ENDING {
        let d = Dir::new(&format!("alone-{sig}"), SLEEPS);
        let mut c = d.start("quality", None, None);
        let pids = [d.line("engine"), d.line("child")];
        send(c.id() as i32, sig);
        assert_eq!(c.wait().unwrap().signal(), Some(sig));
        assert_gone(&pids);
    }
}

/// As agent-hub ends a call: SIGTERM to alean's group, SIGKILL 50 ms later. By its code it
/// does the same to the engine's group, since that leads a group of its own.
#[test]
fn the_next_run_removes_what_an_ended_run_left() {
    for both in [false, true] {
        let d = Dir::new(&format!("next-{both}"), SLEEPS);
        let mut c = d.start("quality", None, None);
        let pids = [d.line("engine"), d.line("child")];
        let alean = -(c.id() as i32);
        let engine = both.then(|| -pids[0].parse::<i32>().unwrap());
        for sig in [libc::SIGTERM, libc::SIGKILL] {
            for group in [Some(alean), engine].into_iter().flatten() {
                // Fails where the group has already ended.
                // SAFETY: kill(2) takes two integers; both groups were started by this test.
                unsafe { libc::kill(group, sig) };
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(c.wait().unwrap().signal(), Some(libc::SIGTERM));
        assert_gone(&pids);
        assert_eq!(d.left(), [run_name(c.id(), 0)]);
        d.engine(&good());
        assert!(d.run().contains("\"known\""));
        assert_eq!(d.left(), Vec::<String>::new());
    }
}

#[cfg(target_os = "linux")]
#[test]
fn only_ended_runs_in_our_pid_namespace_are_removed() {
    let d = Dir::new("namespace", &good());
    let dead = ended();
    let ns = pid_namespace();
    let old = format!("alean-quality-{dead}-0");
    for name in [
        old.clone(),
        format!("{old}-{}", ns + 1),
        format!("{old}-0{ns}"),
        format!("{old}-+{ns}"),
        format!("{old}-{ns}-1"),
    ] {
        fs::create_dir(d.tmp().join(name)).unwrap();
    }
    let kept = d.left();
    fs::create_dir(d.tmp().join(run_name(dead, 0))).unwrap();
    assert!(d.run().contains("\"cached\":false"));
    assert_eq!(d.left(), kept);
}

#[test]
fn only_real_directories_of_ended_processes_are_removed() {
    let d = Dir::new("kept", &good());
    let dead = ended();
    let target = d.0.join("target");
    fs::create_dir(&target).unwrap();
    fs::write(target.join("f"), "x").unwrap();
    symlink(&target, d.tmp().join(run_name(dead, 1))).unwrap();
    fs::write(d.tmp().join(run_name(dead, 2)), "x").unwrap();
    fs::create_dir(d.tmp().join(run_name(std::process::id(), 0))).unwrap();
    for name in [
        "alean-quality-git-1-0".into(),
        "alean-quality-1".into(),
        "alean-quality-x-0".into(),
        "alean-quality-0-0".into(),
        format!("alean-quality-{dead}"),
        format!("alean-quality-{dead}-"),
        format!("alean-quality-{dead}-x"),
        format!("alean-quality-{dead}-0-0"),
        format!("alean-quality-+{dead}-0"),
        format!("alean-quality-0{dead}-0"),
        "alean-quality-99999999999-0".into(),
    ] {
        #[cfg(target_os = "linux")]
        let name = format!("{name}-{}", pid_namespace());
        fs::create_dir(d.tmp().join(name)).unwrap();
    }
    let kept = d.left();
    let left = d.tmp().join(run_name(dead, 0));
    fs::create_dir_all(left.join("a/b")).unwrap();
    fs::write(left.join("a/b/f"), "x").unwrap();
    symlink(&target, left.join("a/link")).unwrap();
    assert!(d.run().contains("\"cached\":false"));
    assert_eq!(d.left(), kept);
    assert!(target.join("f").exists());

    // A cache hit starts no engine and no sweep.
    fs::create_dir(&left).unwrap();
    assert!(d.run().contains("\"cached\":true"));
    assert!(left.exists());
}

#[test]
fn a_directory_that_cannot_be_removed_changes_nothing() {
    let d = Dir::new("stuck", &good());
    let left = d.tmp().join(run_name(ended(), 0));
    fs::create_dir_all(left.join("a")).unwrap();
    fs::set_permissions(&left, fs::Permissions::from_mode(0o500)).unwrap();
    let got = d.run();
    if left.exists() {
        fs::set_permissions(&left, fs::Permissions::from_mode(0o700)).unwrap();
    }
    assert!(got.contains("\"known\""), "{got}");
}

#[test]
fn a_run_leaves_the_directory_of_another_run_alone() {
    let wait = "echo $$ > \"$ALEAN_TEST_DIR/engine\"\n\
        while [ ! -e \"$ALEAN_TEST_DIR/go\" ]; do sleep 0.02; done\n\
        [ -d \"$TMPDIR\" ] || exit 9\n";
    let a = Dir::new("two-a", &format!("{wait}{}", good()));
    let b = Dir::new("two-b", &good());
    // Both use the temporary directory of `a`.
    fs::remove_dir(b.tmp()).unwrap();
    symlink(a.tmp(), b.tmp()).unwrap();
    let mut first = a.start("quality", None, None);
    a.line("engine");
    assert!(b.run().contains("\"known\""));
    assert_eq!(a.left(), [run_name(first.id(), 0)]);
    fs::write(a.0.join("go"), "").unwrap();
    assert!(first.wait().unwrap().success());
    assert!(a.line("result").contains("\"known\""));
    assert_eq!(a.left(), Vec::<String>::new());
}

#[test]
fn an_ignored_signal_stays_ignored_and_the_mask_is_inherited() {
    let d = Dir::new("state", &good());
    let mut c = d.start("capture", Some(libc::SIGHUP), Some(libc::SIGUSR1));
    assert!(c.wait().unwrap().success());
    let want = format!(
        "{}:false:default {}:false:default {}:false:ignored {}:true:default",
        libc::SIGINT,
        libc::SIGTERM,
        libc::SIGHUP,
        libc::SIGUSR1
    );
    assert_eq!(d.line("in-engine"), want);
    assert_eq!(d.line("after"), want);

    // An ignored signal during a run does not end it.
    let wait = "echo $$ > \"$ALEAN_TEST_DIR/engine\"\n\
        while [ ! -e \"$ALEAN_TEST_DIR/go\" ]; do sleep 0.02; done\n";
    d.engine(&format!("{wait}{}", good()));
    let mut c = d.start("quality", Some(libc::SIGHUP), None);
    d.line("engine");
    send(c.id() as i32, libc::SIGHUP);
    std::thread::sleep(Duration::from_millis(100));
    fs::write(d.0.join("go"), "").unwrap();
    assert!(c.wait().unwrap().success());
    assert!(d.line("result").contains("\"known\""));
}
