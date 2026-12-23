//! `alean rw` refusals and the missing-engine path, against the compiled-in pin.

use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_alean");

fn rw(args: &[&str]) -> Output {
    // Its own private directory: an engine and a verification record that another user left
    // under a guessable name would be run.
    let dir = private_dir("missing");
    let out = Command::new(BIN)
        .arg("rw")
        .args(args)
        .env("XDG_DATA_HOME", dir.join("data"))
        .env("PATH", dir.join("empty"))
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    out
}

#[test]
fn server_modes_are_refused() {
    for a in [
        "--mcp",
        "--lsp",
        "--listen",
        "--listen=127.0.0.1:9",
        "--mcp=x",
    ] {
        let out = rw(&[".", a]);
        assert_eq!(out.status.code(), Some(2), "{a}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("server modes"),
            "{a}"
        );
    }
}

#[test]
fn without_a_verified_engine_it_prints_the_install_command() {
    let out = rw(&[".", "--top-k=5"]);
    assert_eq!(out.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&out.stderr).contains("alean engine install"));
    assert!(out.stdout.is_empty());
}

#[test]
fn without_a_data_directory_it_names_the_variables_to_set() {
    let dir = private_dir("no-data");
    let out = Command::new(BIN)
        .args(["rw", "."])
        .current_dir(&dir)
        .env_clear()
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(out.status.code(), Some(3));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("set HOME or an absolute XDG_DATA_HOME"),
        "{stderr}"
    );
    assert!(!stderr.contains("alean engine install"), "{stderr}");
    assert!(out.stdout.is_empty());
}

#[test]
fn help_goes_to_the_engine_not_to_alean() {
    // --help is an engine argument: without an engine this is the missing-engine path.
    assert_eq!(rw(&["--help"]).status.code(), Some(3));
}

#[test]
fn a_leading_double_dash_is_passed_on() {
    // `--` ends the options, so `--mcp` after it is an engine argument, not a server mode:
    // the run reaches the missing-engine path instead of the refusal.
    assert_eq!(rw(&["--", "--mcp"]).status.code(), Some(3));
}

/// Writes a test file from a child shell, so this process never holds a writable descriptor on
/// it, which would make running the file fail with ETXTBSY (#42).
fn write_exec(path: &Path, bytes: &[u8], mode: &str) {
    let mut child = Command::new("/bin/sh")
        .args(["-c", "cat > \"$1\" && chmod \"$2\" \"$1\"", "sh"])
        .arg(path)
        .arg(mode)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(bytes).unwrap();
    assert!(
        child.wait().unwrap().success(),
        "writing {}",
        path.display()
    );
}

/// A new directory only this user can enter. A path that exists, whoever made it, is neither
/// used nor removed: the tests run a file from here, and the temporary directory may be shared.
fn private_dir(name: &str) -> PathBuf {
    // TMPDIR may be relative. `alean` ignores a relative XDG_DATA_HOME and would then look for
    // the engine under the real HOME. Resolved, as a `..` left in the path can make it look
    // like one inside this repository.
    let tmp = std::env::temp_dir().canonicalize().unwrap();
    for n in 0..64 {
        let dir = tmp.join(format!("alean-rw-{name}-{}-{n}", std::process::id()));
        match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => return dir,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => panic!("creating {}: {e}", dir.display()),
        }
    }
    panic!("no free name for {name} in {}", tmp.display());
}

/// A temporary `XDG_DATA_HOME` whose installed engine is `bytes`. The file is recorded as
/// verified against the compiled-in pin, as `alean` records an engine it has hashed, so the
/// whole binary reaches its exec without the real engine. `None` where no engine is pinned.
fn data_home_with_engine(name: &str, bytes: &[u8], mode: &str) -> Option<PathBuf> {
    let pin = lean_engine::PIN.for_platform(&lean_engine::current_platform())?;
    let home = private_dir(name);
    let data = home.join("alean");
    let engine = lean_engine::installed_binary(&data);
    std::fs::create_dir_all(engine.parent().unwrap()).unwrap();
    write_exec(&engine, bytes, mode);
    let m = std::fs::metadata(&engine).unwrap();
    std::fs::write(
        data.join("verified"),
        format!(
            "{} {} {} {} {}.{} {}.{}\n",
            pin.binary_sha256,
            m.dev(),
            m.ino(),
            m.size(),
            m.mtime(),
            m.mtime_nsec(),
            m.ctime(),
            m.ctime_nsec()
        ),
    )
    .unwrap();
    Some(home)
}

fn rw_with_data_home(home: &Path) -> Command {
    let mut cmd = Command::new(BIN);
    cmd.args(["rw", "."])
        .current_dir(home)
        .env("XDG_DATA_HOME", home)
        .env("PATH", home.join("empty"));
    cmd
}

#[test]
fn a_failed_exec_exits_3_when_stderr_has_no_reader() {
    // Not executable, even for root: exec fails with EACCES, as on a noexec mount.
    let Some(home) = data_home_with_engine("failed-exec", b"#!/bin/sh\nexit 0\n", "644") else {
        return;
    };
    // With a reader: the run reaches the failed exec and says so.
    let read = rw_with_data_home(&home).output().unwrap();
    // Without one: the same exit code, and no end by SIGPIPE (#77).
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let unread = rw_with_data_home(&home).stderr(writer).status().unwrap();
    let _ = std::fs::remove_dir_all(&home);
    let stderr = String::from_utf8_lossy(&read.stderr);
    assert!(stderr.contains("could not run ripwire"), "{stderr}");
    assert_eq!(read.status.code(), Some(3));
    assert_eq!(unread.code(), Some(3), "{unread}");
}

#[test]
fn the_engine_starts_with_the_default_sigpipe_disposition() {
    // A shell cannot undo a signal ignored at its start: with SIGPIPE ignored this exits 0.
    let script = b"#!/bin/sh\nkill -PIPE $$\nexit 0\n";
    let Some(home) = data_home_with_engine("sigpipe-default", script, "755") else {
        return;
    };
    let out = rw_with_data_home(&home).output().unwrap();
    let _ = std::fs::remove_dir_all(&home);
    // 13 is SIGPIPE on macOS and Linux.
    assert_eq!(out.status.signal(), Some(13), "{out:?}");
}
