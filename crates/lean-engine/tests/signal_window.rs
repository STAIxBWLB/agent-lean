//! A signal in the short times when the handler cannot act: before the engine's id is known,
//! and while the engine is reaped (#129). The program starts itself again as alean. It has no
//! test harness, whose main thread would take a signal meant for the thread of a test.

use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use lean_engine::capture::{QUALITY_LIMITS, capture};

fn start(mode: &str) -> Child {
    let mut cmd = Command::new(std::env::current_exe().unwrap());
    cmd.env("ALEAN_TEST_MODE", mode)
        .stdin(Stdio::null())
        .stdout(Stdio::piped());
    // SAFETY: signal is async-signal-safe. SIGTERM may be ignored where the tests are started.
    unsafe {
        cmd.pre_exec(|| {
            libc::signal(libc::SIGTERM, libc::SIG_DFL);
            Ok(())
        });
    }
    cmd.spawn().unwrap()
}

/// The new process signals alean before it starts its program, so before `spawn` returns.
fn early() {
    let out = File::options().write(true).open("/dev/fd/1").unwrap();
    let fd = out.as_raw_fd();
    let mut cmd = Command::new("sleep");
    cmd.arg("60");
    // SAFETY: getpid, write, getppid and kill are async-signal-safe.
    unsafe {
        cmd.pre_exec(move || {
            let pid = libc::getpid().to_ne_bytes();
            libc::write(fd, pid.as_ptr().cast(), pid.len());
            libc::kill(libc::getppid(), libc::SIGTERM);
            Ok(())
        });
    }
    capture(cmd, QUALITY_LIMITS);
}

fn alive(pid: i32) -> bool {
    let out = Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .unwrap();
    let stat = String::from_utf8_lossy(&out.stdout);
    !stat.trim().is_empty() && !stat.trim().starts_with('Z')
}

/// Waits for the end of `c`, which must be by SIGTERM and soon.
fn ended_by_sigterm(c: &mut Child) {
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(status) = c.try_wait().unwrap() {
            assert_eq!(status.signal(), Some(libc::SIGTERM), "{status:?}");
            return;
        }
        if Instant::now() >= until {
            let _ = c.kill();
            panic!("the signal was lost");
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn main() {
    match std::env::var("ALEAN_TEST_MODE").as_deref() {
        Ok("early") => return early(),
        Ok("busy") => {
            std::io::stdout().write_all(b"x").unwrap();
            std::io::stdout().flush().unwrap();
            loop {
                capture(Command::new("true"), QUALITY_LIMITS);
            }
        }
        _ => {}
    }

    let mut c = start("early");
    ended_by_sigterm(&mut c);
    let mut pid = [0; 4];
    c.stdout.take().unwrap().read_exact(&mut pid).unwrap();
    let pid = i32::from_ne_bytes(pid);
    let until = Instant::now() + Duration::from_secs(1);
    while alive(pid) {
        assert!(Instant::now() < until, "{pid} is still running");
        std::thread::sleep(Duration::from_millis(10));
    }

    // Many short runs, ended at different moments: the signal is never lost.
    for i in 0..40 {
        let mut c = start("busy");
        c.stdout.as_mut().unwrap().read_exact(&mut [0]).unwrap();
        std::thread::sleep(Duration::from_micros(500 * i));
        // SAFETY: kill(2) takes two integers; the process is not reaped yet.
        assert_eq!(unsafe { libc::kill(c.id() as i32, libc::SIGTERM) }, 0);
        ended_by_sigterm(&mut c);
    }
    println!("signal_window: ok");
}
