//! The bounded engine run: stderr drained, the whole process group ended at a limit, and little
//! held beyond the output limit.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use lean_engine::capture::{Limits, Outcome, QUALITY_LIMITS, capture};

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let p = std::env::temp_dir().join(format!("alean-capture-{}-{name}", std::process::id()));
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

#[test]
fn capture_drains_stderr_and_keeps_exit_codes() {
    // 1 MiB on stderr before any stdout: a run that did not drain it would hang.
    let mut cmd = Command::new("sh");
    cmd.args(["-c", "head -c 1048576 /dev/zero >&2; echo out; exit 4"]);
    match capture(cmd, QUALITY_LIMITS) {
        Outcome::Exited {
            code,
            stdout,
            stderr,
        } => {
            assert_eq!(code, Some(4));
            assert_eq!(stdout, b"out\n");
            assert_eq!(stderr.len(), QUALITY_LIMITS.stderr_bytes);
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
            ..QUALITY_LIMITS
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
            ..QUALITY_LIMITS
        },
    );
    assert_eq!(o, Outcome::TooLarge);
    assert!(start.elapsed() < Duration::from_secs(5));
}
