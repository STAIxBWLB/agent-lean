// Each test file uses a part of this.
#![allow(dead_code)]

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

/// A command without the caller's `GIT_*` variables: a hook's `GIT_DIR` would send the git
/// commands of a test to the caller's repository.
pub fn command(program: impl AsRef<OsStr>) -> Command {
    let mut c = Command::new(program);
    for (name, _) in std::env::vars_os() {
        if name.as_encoded_bytes().starts_with(b"GIT_") {
            c.env_remove(name);
        }
    }
    c
}

/// A PATH that holds git alone, so no `ripwire` on the person's PATH is found, even next to git.
pub fn git_only_path() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let out = command("sh")
            .args(["-c", "command -v git"])
            .output()
            .unwrap();
        // A relative PATH entry gives a relative answer, which a link would read from its place.
        let git = std::path::absolute(String::from_utf8(out.stdout).unwrap().trim()).unwrap();
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("git-only");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        std::os::unix::fs::symlink(git, dir.join("git")).unwrap();
        dir
    })
}
