//! The process group is killed without looking up a `kill` program: this test binary runs
//! with an empty `PATH` of its own, so a lookup would find nothing.

use std::fs;
use std::process::Command;
use std::time::Duration;

use lean_engine::capture::{Limits, Outcome, QUALITY_LIMITS, capture};

#[test]
fn the_group_is_killed_with_no_kill_on_path() {
    let dir = std::env::temp_dir().join(format!("alean-kill-no-path-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let pidfile = dir.join("pid");
    // SAFETY: the only test in this binary, so no other thread reads the environment.
    unsafe { std::env::set_var("PATH", dir.join("empty")) };
    let mut cmd = Command::new("/bin/sh");
    cmd.arg("-c").arg(format!(
        "/bin/sleep 60 & echo $! > '{}'; exit 0",
        pidfile.display()
    ));
    let o = capture(
        cmd,
        Limits {
            time: Duration::from_millis(500),
            ..QUALITY_LIMITS
        },
    );
    assert_eq!(o, Outcome::Timeout);
    let pid = fs::read_to_string(&pidfile).unwrap();
    let pid = pid.trim().to_string();
    let gone = (0..50).any(|_| {
        std::thread::sleep(Duration::from_millis(20));
        let out = Command::new("/bin/ps")
            .args(["-o", "stat=", "-p", &pid])
            .output()
            .unwrap();
        let stat = String::from_utf8_lossy(&out.stdout);
        let stat = stat.trim();
        stat.is_empty() || stat.starts_with('Z')
    });
    let _ = fs::remove_dir_all(&dir);
    assert!(gone, "the grandchild {pid} is still running");
}
