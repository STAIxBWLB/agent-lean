//! `engine install`: download the pinned archive, check it, unpack the binary and LICENSE.

use std::fmt;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::{PinTable, installed_binary, remember, sha256_file};

/// Upstream releases of the engine.
pub const RELEASES: &str = "https://github.com/redhat-et/ripwire/releases/download";

/// Name of the directory inside the upstream archive.
fn archive_root(table: &PinTable, platform: &str) -> String {
    format!("ripwire-{}-{platform}", table.version)
}

/// The upstream release archive for `platform`.
pub fn archive_url(table: &PinTable, platform: &str) -> String {
    format!(
        "{RELEASES}/v{0}/{1}.tar.gz",
        table.version,
        archive_root(table, platform)
    )
}

#[derive(Debug)]
pub enum InstallError {
    UnsupportedPlatform(String),
    Download(String),
    ArchiveMismatch { expected: String, actual: String },
    Unpack(String),
    BinaryMismatch { expected: String, actual: String },
    Io(String),
}

impl fmt::Display for InstallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InstallError::UnsupportedPlatform(p) => write!(f, "no pinned release for {p}"),
            InstallError::Download(e) => write!(f, "download failed: {e}"),
            InstallError::ArchiveMismatch { expected, actual } => {
                write!(
                    f,
                    "archive sha256 {actual} does not match the pin {expected}"
                )
            }
            InstallError::Unpack(e) => write!(f, "unpacking failed: {e}"),
            InstallError::BinaryMismatch { expected, actual } => {
                write!(
                    f,
                    "binary sha256 {actual} does not match the pin {expected}"
                )
            }
            InstallError::Io(e) => write!(f, "{e}"),
        }
    }
}

/// Removes the staging directory, and the data directory itself when this install created
/// it, unless the install completed.
struct Staging {
    dir: PathBuf,
    data_dir: PathBuf,
    created_data_dir: bool,
    done: bool,
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
        if !self.done && self.created_data_dir {
            let _ = fs::remove_dir(&self.data_dir);
        }
    }
}

/// Remove `.install-<pid>` directories left by an install that was killed. One whose
/// process still exists (or cannot be checked) is left alone.
fn remove_stale_staging(data_dir: &Path) {
    let Ok(entries) = fs::read_dir(data_dir) else {
        return;
    };
    for e in entries.flatten() {
        let name = e.file_name();
        let Some(pid) = name
            .to_str()
            .and_then(|n| n.strip_prefix(".install-"))
            .and_then(|p| p.parse::<u32>().ok())
        else {
            continue;
        };
        if pid == std::process::id() {
            continue;
        }
        let gone = Command::new("kill")
            .args(["-0", &pid.to_string()])
            .output()
            .is_ok_and(|o| {
                !o.status.success()
                    && String::from_utf8_lossy(&o.stderr).contains("No such process")
            });
        if gone {
            let _ = fs::remove_dir_all(e.path());
        }
    }
}

fn run(cmd: &mut Command) -> Result<(), String> {
    let tool = cmd.get_program().to_string_lossy().into_owned();
    let out = cmd
        .output()
        .map_err(|e| format!("could not run {tool} (needed on PATH): {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// Install the engine for `platform` from `url` into `data_dir`; returns the binary's path.
/// A hash mismatch at either step leaves the data directory as it was.
pub fn install(
    table: &PinTable,
    url: &str,
    data_dir: &Path,
    platform: &str,
) -> Result<PathBuf, InstallError> {
    let pin = table
        .for_platform(platform)
        .ok_or_else(|| InstallError::UnsupportedPlatform(platform.to_string()))?;
    let created_data_dir = !data_dir.exists();
    fs::create_dir_all(data_dir).map_err(|e| InstallError::Io(e.to_string()))?;
    remove_stale_staging(data_dir);
    let mut staging = Staging {
        dir: data_dir.join(format!(".install-{}", std::process::id())),
        data_dir: data_dir.to_path_buf(),
        created_data_dir,
        done: false,
    };
    let _ = fs::remove_dir_all(&staging.dir);
    fs::create_dir(&staging.dir).map_err(|e| InstallError::Io(e.to_string()))?;

    // ponytail: download and unpack through the system curl and tar, so the binary carries
    // no TLS stack or archive code; the ceiling is a platform without them, and the upgrade
    // path is an in-process HTTP client and tar reader behind the same hash checks.
    let archive = staging.dir.join("archive.tar.gz");
    // `-q` must come first: it keeps the user's ~/.curlrc from changing the download.
    run(Command::new("curl")
        .arg("-q")
        .args(["--fail", "--silent", "--show-error", "--location"])
        .args(["--proto", "=https,file", "--output"])
        .arg(&archive)
        .arg(url))
    .map_err(InstallError::Download)?;
    let actual = sha256_file(&archive).map_err(|e| InstallError::Io(e.to_string()))?;
    if actual != pin.archive_sha256 {
        return Err(InstallError::ArchiveMismatch {
            expected: pin.archive_sha256.to_string(),
            actual,
        });
    }

    // Only the two named members are extracted, so no other entry (absolute or `..` paths,
    // skills, hook scripts) is ever written.
    let root = archive_root(table, platform);
    let unpack = staging.dir.join("unpack");
    fs::create_dir(&unpack).map_err(|e| InstallError::Io(e.to_string()))?;
    run(Command::new("tar")
        .arg("-xzf")
        .arg(&archive)
        .arg("-C")
        .arg(&unpack)
        .arg(format!("{root}/ripwire"))
        .arg(format!("{root}/LICENSE")))
    .map_err(InstallError::Unpack)?;
    let bin = unpack.join(&root).join("ripwire");
    let license = unpack.join(&root).join("LICENSE");
    for p in [&bin, &license] {
        let regular = fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_file());
        if !regular {
            return Err(InstallError::Unpack(format!(
                "{} is not a regular file in the archive",
                p.file_name().unwrap_or_default().to_string_lossy()
            )));
        }
    }
    let actual = sha256_file(&bin).map_err(|e| InstallError::Io(e.to_string()))?;
    if actual != pin.binary_sha256 {
        return Err(InstallError::BinaryMismatch {
            expected: pin.binary_sha256.to_string(),
            actual,
        });
    }

    let io = |e: std::io::Error| InstallError::Io(e.to_string());
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).map_err(io)?;
    let target = installed_binary(data_dir);
    fs::create_dir_all(target.parent().expect("bin directory")).map_err(io)?;
    // Same file system: each rename replaces the old file in one step.
    fs::rename(&license, data_dir.join("LICENSE")).map_err(io)?;
    fs::rename(&bin, &target).map_err(io)?;
    staging.done = true;
    if let Ok(meta) = fs::metadata(&target) {
        remember(Some(data_dir), &crate::identity(&meta), pin.binary_sha256);
    }
    Ok(target)
}
