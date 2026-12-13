use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

/// A PATH that holds git alone, so no `ripwire` on the person's PATH is found, even next to git.
pub fn git_only_path() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let out = Command::new("sh")
            .args(["-c", "command -v git"])
            .output()
            .unwrap();
        let git = String::from_utf8(out.stdout).unwrap();
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("git-only");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        std::os::unix::fs::symlink(git.trim(), dir.join("git")).unwrap();
        dir
    })
}
