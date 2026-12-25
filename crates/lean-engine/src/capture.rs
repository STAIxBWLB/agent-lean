//! One bounded engine run: a time limit and a byte limit on stdout, stderr drained so it
//! cannot block, and the whole process group killed and reaped when a limit is passed. A
//! signal that ends alean during the run ends that group first (#129).

use std::io::Read;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError, mpsc};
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

/// The limits of a quality run: 30 s and 8 MiB.
pub const QUALITY_LIMITS: Limits = Limits {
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
        libc::kill(-pgid, libc::SIGKILL);
    }
}

/// The signals that end alean and, during a run, the engine's group with it.
const ENDING: [libc::c_int; 3] = [libc::SIGINT, libc::SIGTERM, libc::SIGHUP];

/// The process group of the active run, for [`end_engine`]; 0 when there is none.
static ENGINE: AtomicI32 = AtomicI32::new(0);

/// Held during a run: there is one [`ENGINE`], so runs in one process take turns.
static ACTIVE: Mutex<()> = Mutex::new(());

/// Kill the engine's group, then end this process by the same signal. The signal is blocked
/// while its handler runs, so the raised one is delivered on return, with the default action.
extern "C" fn end_engine(sig: libc::c_int) {
    let pgid = ENGINE.load(Ordering::SeqCst);
    // SAFETY: an atomic load, kill, signal and raise are all async-signal-safe. The group is
    // the engine's: `ENGINE` is cleared, with the signals blocked, when the engine is reaped.
    unsafe {
        if pgid > 1 {
            libc::kill(-pgid, libc::SIGKILL);
        }
        libc::signal(sig, libc::SIG_DFL);
        libc::raise(sig);
    }
}

/// [`ENDING`] blocked in this thread, and in threads it starts, until dropped.
pub(crate) struct Blocked {
    former: libc::sigset_t,
}

impl Blocked {
    pub(crate) fn new() -> Self {
        // SAFETY: the sets are plain values of this frame, initialized before they are read.
        unsafe {
            let mut set: libc::sigset_t = std::mem::zeroed();
            let mut former: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            for s in ENDING {
                libc::sigaddset(&mut set, s);
            }
            libc::pthread_sigmask(libc::SIG_BLOCK, &set, &mut former);
            Blocked { former }
        }
    }
}

impl Drop for Blocked {
    fn drop(&mut self) {
        // SAFETY: `former` is the mask this thread had.
        unsafe {
            libc::pthread_sigmask(libc::SIG_SETMASK, &self.former, std::ptr::null_mut());
        }
    }
}

/// [`end_engine`] installed for the signals that are not ignored; dropping it restores the
/// former actions.
struct Handlers {
    former: [Option<libc::sigaction>; ENDING.len()],
    _active: MutexGuard<'static, ()>,
}

impl Handlers {
    fn install() -> Self {
        let active = ACTIVE.lock().unwrap_or_else(PoisonError::into_inner);
        let former = ENDING.map(|s| {
            // SAFETY: the structures are plain values of this frame; the handler has the
            // signature that an action without SA_SIGINFO takes.
            unsafe {
                let mut old: libc::sigaction = std::mem::zeroed();
                if libc::sigaction(s, std::ptr::null(), &mut old) != 0
                    || old.sa_sigaction == libc::SIG_IGN
                {
                    return None;
                }
                let mut new: libc::sigaction = std::mem::zeroed();
                new.sa_sigaction = end_engine as extern "C" fn(libc::c_int) as libc::sighandler_t;
                new.sa_flags = libc::SA_RESTART;
                libc::sigemptyset(&mut new.sa_mask);
                for other in ENDING {
                    libc::sigaddset(&mut new.sa_mask, other);
                }
                (libc::sigaction(s, &new, std::ptr::null_mut()) == 0).then_some(old)
            }
        });
        Handlers {
            former,
            _active: active,
        }
    }

    /// Start `cmd` with the signals blocked until its group is known to the handler. A signal
    /// of that time is delivered when `blocked` is dropped.
    fn spawn(&self, cmd: &mut Command, blocked: &Blocked) -> std::io::Result<Child> {
        let caught = self.former.map(|f| f.is_some());
        let mask = blocked.former;
        // The engine must not inherit the blocked signals. Before they are unblocked in the new
        // process, the handler goes: there it would end nothing but that process.
        // SAFETY: signal and pthread_sigmask are async-signal-safe and the closure uses only
        // values it owns.
        unsafe {
            cmd.pre_exec(move || {
                for (s, caught) in ENDING.into_iter().zip(caught) {
                    if caught {
                        libc::signal(s, libc::SIG_DFL);
                    }
                }
                libc::pthread_sigmask(libc::SIG_SETMASK, &mask, std::ptr::null_mut());
                Ok(())
            });
        }
        let child = cmd.spawn()?;
        ENGINE.store(i32::try_from(child.id()).unwrap_or(0), Ordering::SeqCst);
        Ok(child)
    }
}

impl Drop for Handlers {
    fn drop(&mut self) {
        let _blocked = Blocked::new();
        ENGINE.store(0, Ordering::SeqCst);
        for (s, old) in ENDING.into_iter().zip(&self.former) {
            if let Some(old) = old {
                // SAFETY: `old` is the action that sigaction returned for this signal.
                unsafe { libc::sigaction(s, old, std::ptr::null_mut()) };
            }
        }
    }
}

/// `try_wait` that also clears [`ENGINE`]: once the engine is reaped its id can be reused, so
/// the handler must not run in between.
fn try_reap(child: &mut Child) -> std::io::Result<Option<ExitStatus>> {
    let _blocked = Blocked::new();
    let status = child.try_wait()?;
    if status.is_some() {
        ENGINE.store(0, Ordering::SeqCst);
    }
    Ok(status)
}

/// Run `cmd` with stdin closed, in its own process group, within `limits`. SIGINT, SIGTERM and
/// SIGHUP, where not ignored, end that group before they end this process. That holds from the
/// start of the engine on only if no other thread can take these signals: alean calls this
/// while it has no other threads.
pub fn capture(mut cmd: Command, limits: Limits) -> Outcome {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    let handlers = Handlers::install();
    let blocked = Blocked::new();
    let mut child = match handlers.spawn(&mut cmd, &blocked) {
        Ok(c) => c,
        Err(e) => return Outcome::SpawnFailed(e.kind().to_string()),
    };
    let pid = child.id();
    // A bounded queue: a reader waits while the consumer checks the byte limit, so at most
    // a few chunks beyond the limit are ever held.
    let (tx, rx) = mpsc::sync_channel(4);
    pump(child.stdout.take().expect("piped stdout"), tx.clone(), true);
    pump(child.stderr.take().expect("piped stderr"), tx, false);
    // The readers were started with the signals blocked, so the handler never runs in them.
    drop(blocked);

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
            match try_reap(&mut child) {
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
        while let Ok(None) = try_reap(&mut child) {
            thread::sleep(Duration::from_millis(1));
        }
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
