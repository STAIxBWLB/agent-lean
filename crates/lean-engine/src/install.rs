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

/// An I/O failure with what was being done and where.
fn io<'a>(what: &'a str, path: &'a Path) -> impl FnOnce(std::io::Error) -> InstallError + 'a {
    move |e| InstallError::Io(format!("could not {what} {}: {e}", path.display()))
}

impl fmt::Display for InstallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InstallError::UnsupportedPlatform(p) => write!(f, "no pinned release for {p}"),
            InstallError::Download(e) => write!(f, "download failed: {e}"),
            InstallError::ArchiveMismatch { expected, actual } => {
                write!(
                    f,
                    "archive sha256 {actual} does not match the pin {expected}; nothing was \
                     installed. Run it again; if this repeats, check for a proxy that changes \
                     downloads"
                )
            }
            InstallError::Unpack(e) => write!(f, "unpacking failed: {e}"),
            InstallError::BinaryMismatch { expected, actual } => {
                write!(
                    f,
                    "binary sha256 {actual} does not match the pin {expected}, although the \
                     archive matched; nothing was installed. The pins of this alean build \
                     disagree: use another alean release"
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
        let err = String::from_utf8_lossy(&out.stderr);
        // A tool killed by a signal prints nothing.
        Err(match err.trim() {
            "" => format!("{tool} failed: {}", out.status),
            e => e.to_string(),
        })
    }
}

/// Move both files into place, or put back what was there. The binary goes last: its rename
/// replaces the old one in one step and nothing can fail after it.
fn place(
    bin: &Path,
    target: &Path,
    license: &Path,
    data_dir: &Path,
    staging: &Path,
) -> Result<(), InstallError> {
    let bin_dir = target.parent().expect("bin directory");
    let license_target = data_dir.join("LICENSE");
    let old_license = staging.join("LICENSE.old");
    let created_bin_dir = !bin_dir.exists();
    // A directory there is not ours to move: the rename below then fails and names it.
    let had_license = fs::symlink_metadata(&license_target).is_ok_and(|m| !m.is_dir());
    let placed = (|| {
        fs::create_dir_all(bin_dir).map_err(io("create", bin_dir))?;
        if had_license {
            fs::rename(&license_target, &old_license).map_err(io("replace", &license_target))?;
        }
        fs::rename(license, &license_target).map_err(io("write", &license_target))?;
        fs::rename(bin, target).map_err(io("write", target))
    })();
    if placed.is_err() {
        if had_license {
            let _ = fs::rename(&old_license, &license_target);
        } else if !license.exists() {
            let _ = fs::remove_file(&license_target);
        }
        if created_bin_dir {
            let _ = fs::remove_dir(bin_dir);
        }
    }
    placed
}

/// Install the engine for `platform` from `url` into `data_dir`; returns the binary's path.
/// A failure at any step leaves the data directory as it was.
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
    fs::create_dir_all(data_dir).map_err(io("create the data directory", data_dir))?;
    remove_stale_staging(data_dir);
    let mut staging = Staging {
        dir: data_dir.join(format!(".install-{}", std::process::id())),
        data_dir: data_dir.to_path_buf(),
        created_data_dir,
        done: false,
    };
    let _ = fs::remove_dir_all(&staging.dir);
    fs::create_dir(&staging.dir).map_err(io("create", &staging.dir))?;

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
    let actual = sha256_file(&archive).map_err(io("read", &archive))?;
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
    fs::create_dir(&unpack).map_err(io("create", &unpack))?;
    // GNU tar reads options from TAR_OPTIONS, and some of them run commands.
    run(Command::new("tar")
        .env_remove("TAR_OPTIONS")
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
    let actual = sha256_file(&bin).map_err(io("read", &bin))?;
    if actual != pin.binary_sha256 {
        return Err(InstallError::BinaryMismatch {
            expected: pin.binary_sha256.to_string(),
            actual,
        });
    }

    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755))
        .map_err(io("make executable", &bin))?;
    let target = installed_binary(data_dir);
    place(&bin, &target, &license, data_dir, &staging.dir)?;
    staging.done = true;
    if let Ok(meta) = fs::metadata(&target) {
        remember(Some(data_dir), &crate::identity(&meta), pin.binary_sha256);
    }
    Ok(target)
}
