//! One bounded engine run: a time limit and a byte limit on stdout, stderr drained so it
//! cannot block, and the whole process group killed and reaped when a limit is passed.

use std::io::Read;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

/// The limits of one run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub time: Duration,
    /// Most bytes of stdout kept; one more ends the run.
    pub stdout_bytes: usize,
    /// Most bytes of stderr kept; the rest is read and dropped.
    pub stderr_bytes: usize,
}

/// The limits of `alean facts`: 30 s and 8 MiB.
pub const FACTS_LIMITS: Limits = Limits {
    time: Duration::from_secs(30),
    stdout_bytes: 8 * 1024 * 1024,
    stderr_bytes: 64 * 1024,
};

/// How a run ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The engine exited and closed its output. `code` is `None` when a signal ended it.
    Exited {
        code: Option<i32>,
        stdout: Vec<u8>,
        stderr: Vec<u8>,
    },
    /// The time limit passed; the process group was killed.
    Timeout,
    /// Stdout passed its limit; the process group was killed.
    TooLarge,
    /// The engine could not be started.
    SpawnFailed(String),
}

enum Chunk {
    Out(Vec<u8>),
    Err(Vec<u8>),
    OutEnd,
    ErrEnd,
}

fn pump(mut r: impl Read + Send + 'static, tx: mpsc::SyncSender<Chunk>, out: bool) {
    thread::spawn(move || {
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            match r.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let c = buf[..n].to_vec();
                    let sent = tx.send(if out { Chunk::Out(c) } else { Chunk::Err(c) });
                    if sent.is_err() {
                        return;
                    }
                }
            }
        }
        let _ = tx.send(if out { Chunk::OutEnd } else { Chunk::ErrEnd });
    });
}

unsafe extern "C" {
    /// POSIX `kill(2)` from the C library std already links; no program is looked up.
    fn kill(pid: i32, sig: i32) -> i32;
}

const SIGKILL: i32 = 9;

/// Kill the engine's process group, so a grandchild holding the pipes ends too.
fn kill_group(pid: u32) {
    let Ok(pgid) = i32::try_from(pid) else { return };
    if pgid <= 1 {
        return;
    }
    // SAFETY: kill(2) takes two integers and touches no memory of this process. A negative
    // pid names the process group the child leads (`process_group(0)`); the child is not
    // reaped yet, so that group id cannot belong to anyone else.
    unsafe {
        kill(-pgid, SIGKILL);
    }
}

/// Run `cmd` with stdin closed, in its own process group, within `limits`.
pub fn capture(mut cmd: Command, limits: Limits) -> Outcome {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return Outcome::SpawnFailed(e.kind().to_string()),
    };
    let pid = child.id();
    // A bounded queue: a reader waits while the consumer checks the byte limit, so at most
    // a few chunks beyond the limit are ever held.
    let (tx, rx) = mpsc::sync_channel(4);
    pump(child.stdout.take().expect("piped stdout"), tx.clone(), true);
    pump(child.stderr.take().expect("piped stderr"), tx, false);

    let deadline = Instant::now() + limits.time;
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let (mut out_open, mut err_open) = (true, true);
    let mut failed = None;
    while out_open || err_open {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(Chunk::Out(c)) => {
                if stdout.len() + c.len() > limits.stdout_bytes {
                    failed = Some(Outcome::TooLarge);
                    break;
                }
                stdout.extend_from_slice(&c);
            }
            Ok(Chunk::Err(c)) => {
                let room = limits.stderr_bytes.saturating_sub(stderr.len());
                stderr.extend_from_slice(&c[..c.len().min(room)]);
            }
            Ok(Chunk::OutEnd) => out_open = false,
            Ok(Chunk::ErrEnd) => err_open = false,
            Err(_) => {
                failed = Some(Outcome::Timeout);
                break;
            }
        }
    }
    // Both pipes are closed, so the engine is exiting; it still gets the rest of the time.
    let status = if failed.is_none() {
        loop {
            match child.try_wait() {
                Ok(Some(s)) => break Some(s),
                Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(2)),
                _ => {
                    failed = Some(Outcome::Timeout);
                    break None;
                }
            }
        }
    } else {
        None
    };
    if let Some(f) = failed {
        // The child is not reaped yet, so its pid (and group id) cannot have been reused.
        kill_group(pid);
        let _ = child.kill();
        let _ = child.wait();
        // The readers end when the group's last writer is gone; they are not waited for.
        return f;
    }
    let status = status.expect("status when no limit was passed");
    Outcome::Exited {
        code: status.code(),
        stdout,
        stderr,
    }
}
