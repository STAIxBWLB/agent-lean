// Each test file uses a part of this.
#![allow(dead_code)]

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

/// A command without the caller's git settings: a hook's `GIT_DIR` would send the git commands
/// of a test to the caller's repository.
pub fn command(program: impl AsRef<OsStr>) -> Command {
    let mut c = Command::new(program);
    for (name, _) in std::env::vars_os() {
        if name.as_encoded_bytes().starts_with(b"GIT_") {
            c.env_remove(name);
        }
    }
    // HOME too: git reads `.config/git/ignore` there whatever the configuration says.
    let empty = Path::new(env!("CARGO_TARGET_TMPDIR")).join("no-home");
    // The caller's trust would open the repositories a test expects git to refuse (#70).
    c.env_remove("ALEAN_SAFE_DIRECTORY");
    c.env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("XDG_CONFIG_HOME", &empty)
        .env("HOME", empty);
    c
}

/// The git on PATH. Absolute: a relative PATH entry gives a relative answer.
pub fn git_path() -> PathBuf {
    let out = command("sh")
        .args(["-c", "command -v git"])
        .output()
        .unwrap();
    std::path::absolute(String::from_utf8(out.stdout).unwrap().trim()).unwrap()
}

/// A PATH that holds git alone, so no `ripwire` on the person's PATH is found, even next to git.
pub fn git_only_path() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("git-only");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        std::os::unix::fs::symlink(git_path(), dir.join("git")).unwrap();
        dir
    })
}
