//! `alean serve`, `serve status`, `serve stop` as processes (criterion 6): two servers that
//! start at once over a stale socket, 100 times, leave exactly one running; after
//! `kill -9` the next one starts without cleanup.

use std::{
    fs,
    path::PathBuf,
    process::{Child, Command, Output},
    thread,
    time::{Duration, Instant},
};

const BIN: &str = env!("CARGO_BIN_EXE_alean");

struct Home(PathBuf);

impl Home {
    /// A short data home: a Unix socket path must stay under about 100 bytes.
    fn new(name: &str) -> Self {
        let p = PathBuf::from(format!("/tmp/alc-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        Home(p)
    }

    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(BIN);
        c.args(args)
            .env("XDG_DATA_HOME", &self.0)
            .env("PATH", "/usr/bin:/bin")
            .current_dir(&self.0);
        c
    }

    fn run(&self, args: &[&str]) -> Output {
        self.cmd(args).output().unwrap()
    }

    fn serve(&self) -> Child {
        self.cmd(&["serve"]).spawn().unwrap()
    }

    fn run_dir(&self) -> PathBuf {
        self.0.join("alean").join("run")
    }

    fn socket(&self) -> Option<PathBuf> {
        fs::read_dir(self.run_dir())
            .ok()?
            .flatten()
            .map(|e| e.path())
            .find(|p| p.extension().is_some_and(|x| x == "sock"))
    }

    fn running(&self) -> bool {
        let o = self.run(&["serve", "status", "--json"]);
        let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
        v["running"] == true
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = self.run(&["serve", "stop"]);
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn wait_until(mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(15);
    while !f() {
        assert!(Instant::now() < end, "timed out");
        thread::sleep(Duration::from_millis(10));
    }
}

fn exited(c: &mut Child) -> Option<i32> {
    c.try_wait().unwrap().map(|s| s.code().unwrap_or(-1))
}

#[test]
fn status_and_stop_without_a_server() {
    let h = Home::new("none");
    let o = h.run(&["serve", "status", "--json"]);
    assert_eq!(o.status.code(), Some(0));
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["kind"], "lean.serve");
    assert_eq!(v["running"], false);
    assert_eq!(v["engines"], serde_json::json!([]));
    let o = h.run(&["serve", "stop"]);
    assert_eq!(o.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&o.stdout), "no server running\n");
}

#[test]
fn two_servers_at_once_over_a_stale_socket_leave_exactly_one() {
    let h = Home::new("race");
    for round in 0..100 {
        let (mut a, mut b) = (h.serve(), h.serve());
        // The loser exits 0 at once; the winner keeps running.
        let mut loser = None;
        wait_until(|| {
            loser = match (exited(&mut a), exited(&mut b)) {
                (Some(c), None) => Some((c, 'a')),
                (None, Some(c)) => Some((c, 'b')),
                (Some(x), Some(y)) => panic!("round {round}: both exited ({x}, {y})"),
                (None, None) => None,
            };
            loser.is_some()
        });
        let (code, which) = loser.unwrap();
        assert_eq!(code, 0, "round {round}");
        let mut winner = if which == 'a' { b } else { a };
        wait_until(|| h.running());
        thread::sleep(Duration::from_millis(20));
        assert_eq!(exited(&mut winner), None, "round {round}");
        // kill -9: the socket stays behind for the next round.
        winner.kill().unwrap();
        winner.wait().unwrap();
        assert!(h.socket().is_some(), "round {round}");
    }
}

#[test]
fn the_runtime_directory_is_private_and_a_symlink_is_refused() {
    let h = Home::new("dir");
    let mut s = h.serve();
    wait_until(|| h.running());
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let m = fs::symlink_metadata(h.run_dir()).unwrap();
    assert_eq!(m.mode() & 0o777, 0o700);
    let sock = fs::symlink_metadata(h.socket().unwrap()).unwrap();
    assert_eq!(sock.permissions().mode() & 0o777, 0o600);
    assert_eq!(
        String::from_utf8_lossy(&h.run(&["serve", "stop"]).stdout),
        "server stopping\n"
    );
    s.wait().unwrap();
    // A run directory replaced by a symbolic link: the server refuses to start.
    fs::remove_dir_all(h.run_dir()).unwrap();
    let elsewhere = h.0.join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    fs::set_permissions(&elsewhere, fs::Permissions::from_mode(0o700)).unwrap();
    std::os::unix::fs::symlink(&elsewhere, h.run_dir()).unwrap();
    let o = h.run(&["serve"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&o.stderr).contains("symbolic link"),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    assert!(fs::read_dir(&elsewhere).unwrap().next().is_none());
    let o = h.run(&["serve", "status"]);
    assert_eq!(o.status.code(), Some(1));
}
