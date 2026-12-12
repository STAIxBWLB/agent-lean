//! The client side: ask the server, start it when absent. Anything but a reply from a
//! server of this user is `None`, and the caller runs one-shot.

use std::os::unix::process::CommandExt;
use std::{
    io::{self, BufReader, Write},
    os::unix::net::UnixStream,
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};

use crate::{
    peercred::{effective_uid, peer_uid},
    proto::{Control, MAX_REPLY, Op, Reply, Request, VERSION, line, read_line},
    runtime::{Paths, check_dir},
};

/// How long a client waits for an answer before it runs one-shot.
pub const ANSWER_WAIT: Duration = Duration::from_secs(2);

/// Why no reply came.
#[derive(Debug)]
pub enum NoReply {
    /// Nothing listens on the socket (or it does not exist).
    NoServer,
    /// The runtime directory or the peer failed a check.
    Refused(String),
    /// The server did not answer in time or sent something unreadable.
    Failed(String),
}

fn connect(paths: &Paths) -> Result<UnixStream, NoReply> {
    match check_dir(&paths.dir) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(NoReply::NoServer),
        Err(e) => return Err(NoReply::Refused(e.to_string())),
    }
    let s = UnixStream::connect(&paths.socket).map_err(|e| match e.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused => NoReply::NoServer,
        _ => NoReply::Failed(e.kind().to_string()),
    })?;
    match peer_uid(&s) {
        Ok(uid) if uid == effective_uid() => Ok(s),
        Ok(_) => Err(NoReply::Refused("the server runs as another user".into())),
        Err(e) => Err(NoReply::Refused(e.to_string())),
    }
}

fn exchange(paths: &Paths, msg: &[u8], wait: Duration) -> Result<Reply, NoReply> {
    let s = connect(paths)?;
    let fail = |e: io::Error| NoReply::Failed(e.kind().to_string());
    s.set_write_timeout(Some(wait)).map_err(fail)?;
    s.set_read_timeout(Some(wait)).map_err(fail)?;
    (&s).write_all(msg).map_err(fail)?;
    let mut r = BufReader::new(&s);
    match read_line(&mut r, MAX_REPLY) {
        Ok(Some(l)) => serde_json::from_slice(&l).map_err(|_| NoReply::Failed("bad reply".into())),
        Ok(None) => Err(NoReply::Failed("no reply".into())),
        Err(e) => Err(fail(e)),
    }
}

/// Ask one query; waits at most `wait` (the contract uses [`ANSWER_WAIT`]).
pub fn ask(paths: &Paths, req: &Request, wait: Duration) -> Result<Reply, NoReply> {
    exchange(paths, &line(req), wait)
}

pub fn status(paths: &Paths) -> Result<Reply, NoReply> {
    exchange(
        paths,
        &line(&Control {
            v: VERSION,
            op: Op::Status,
        }),
        Duration::from_secs(5),
    )
}

pub fn stop(paths: &Paths) -> Result<Reply, NoReply> {
    exchange(
        paths,
        &line(&Control {
            v: VERSION,
            op: Op::Stop,
        }),
        Duration::from_secs(5),
    )
}

/// Put SIGPIPE back to its default action, so that writing to a closed stdout ends the
/// process by the signal, as the engine run one-shot does. Rust ignores it at startup.
pub fn default_sigpipe() {
    // SAFETY: setting a signal disposition to SIG_DFL has no handler to race with.
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
}

/// Start `<exe> serve` detached: its own process group, no terminal, stdio closed. The
/// caller does not wait for it.
pub fn start_detached(exe: &Path) -> io::Result<()> {
    let mut child = Command::new(exe)
        .arg("serve")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()?;
    // Reap it whenever it ends, so it is not left as a zombie of a long-lived caller.
    std::thread::spawn(move || child.wait());
    Ok(())
}
