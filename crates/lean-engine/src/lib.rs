//! The pinned ripwire engine: pin table, resolution and remembered verification.
//!
//! Nothing outside the compiled-in [`PIN`] selects a binary: no environment variable, flag
//! or file names another engine or pin. The data directory and `PATH` are only searched.

pub mod capture;
pub mod install;
pub mod quality;

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use serde::Serialize;
use sha2::{Digest, Sha256};

/// One platform's release: the sha256 of the upstream archive and of the `ripwire` binary in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlatformPin {
    pub platform: &'static str,
    pub archive_sha256: &'static str,
    pub binary_sha256: &'static str,
}

/// A ripwire version and its per-platform hashes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PinTable {
    pub version: &'static str,
    pub platforms: &'static [PlatformPin],
}

impl PinTable {
    /// The entry for `platform`, if the release has one.
    pub fn for_platform(&self, platform: &str) -> Option<&PlatformPin> {
        self.platforms.iter().find(|p| p.platform == platform)
    }
}

/// The pin: ripwire v0.7.3 (2026-12-22). Archive hashes are the upstream `.sha256` assets;
/// binary hashes are `shasum -a 256` of the unpacked `ripwire`.
pub const PIN: PinTable = PinTable {
    version: "0.7.3",
    platforms: &[
        PlatformPin {
            platform: "macos-arm64",
            archive_sha256: "ebccac0f083dd370c7c9c4262363a5963757f98a2a3bbb8b08688c702eac1d8e",
            binary_sha256: "f2bb57e3db774963ae19f93d2010de628bd5c7b85fa357ae30c990e8a32fa520",
        },
        PlatformPin {
            platform: "linux-x64",
            archive_sha256: "96d9d14467af645f0d1183a19b52b71292d02b59e28fbcac1cd6c508c07df14b",
            binary_sha256: "fa9454424e177803bf2832e2922c829cdb6d4e4ad92ec5496b847decc42e974d",
        },
        PlatformPin {
            platform: "linux-arm64",
            archive_sha256: "9530adc7252e69f49323eb5ba2d32a3dcf520a3a7a1aea7b5293edaaeb0480ea",
            binary_sha256: "e6a5b210a7d0d2c2a178e29e9b3ef55c249c8a6fff94e999aebc8375bf79802a",
        },
    ],
};

/// This machine's platform in the upstream asset naming (`macos-arm64`, `linux-x64`, ...).
pub fn current_platform() -> String {
    let os = std::env::consts::OS;
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        other => other,
    };
    format!("{os}-{arch}")
}

/// `$XDG_DATA_HOME/alean` (absolute values only) or `~/.local/share/alean`.
pub fn data_dir() -> Option<PathBuf> {
    if let Some(x) = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from)
        && x.is_absolute()
    {
        return Some(x.join("alean"));
    }
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    home.is_absolute()
        .then(|| home.join(".local").join("share").join("alean"))
}

/// Where `engine install` puts the binary inside the data directory.
pub fn installed_binary(data_dir: &Path) -> PathBuf {
    data_dir.join("bin").join("ripwire")
}

/// Where a candidate is searched from.
#[derive(Debug, Clone)]
pub struct Context {
    pub data_dir: Option<PathBuf>,
    pub path_var: Option<OsString>,
    pub cwd: PathBuf,
    pub platform: String,
}

impl Context {
    pub fn from_env() -> Self {
        Context {
            data_dir: data_dir(),
            path_var: std::env::var_os("PATH"),
            cwd: std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/")),
            platform: current_platform(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Verified,
    Missing,
    Unsupported,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Reason {
    HashMismatch,
    InsideRepo,
    UnsupportedPlatform,
    NotFound,
}

impl Reason {
    /// The word the contract uses.
    pub fn as_str(self) -> &'static str {
        match self {
            Reason::HashMismatch => "hash-mismatch",
            Reason::InsideRepo => "inside-repo",
            Reason::UnsupportedPlatform => "unsupported-platform",
            Reason::NotFound => "not-found",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Rejected {
    pub path: String,
    pub reason: Reason,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PinView {
    pub version: String,
    pub platform: String,
}

/// The `lean.engine/v1` contract.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EngineStatus {
    pub v: u32,
    pub kind: &'static str,
    pub pin: PinView,
    pub status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub rejected: Vec<Rejected>,
    /// The verified binary with symlinks resolved: what a caller executes. Not in the contract.
    #[serde(skip)]
    pub resolved: Option<PathBuf>,
}

/// Root of the git work tree containing `dir`, found without running git.
pub fn repo_root(dir: &Path) -> Option<PathBuf> {
    dir.ancestors()
        .find(|d| fs::symlink_metadata(d.join(".git")).is_ok())
        .map(Path::to_path_buf)
}

fn absolute(p: &Path, cwd: &Path) -> PathBuf {
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        cwd.join(p)
    }
}

/// Inside the repository by the name given or by the resolved path.
fn inside(given: &Path, real: &Path, root: &Path) -> bool {
    let real_root = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    given.starts_with(root)
        || given.starts_with(&real_root)
        || real.starts_with(root)
        || real.starts_with(&real_root)
}

/// Whether `engine install` would put the binary inside the current repository, where it
/// would be rejected.
pub fn installs_inside_repo(ctx: &Context) -> bool {
    let (Some(data), Some(root)) = (&ctx.data_dir, repo_root(&ctx.cwd)) else {
        return false;
    };
    let bin = data.join("bin");
    // Not installed yet: the nearest existing directory tells where it would go.
    let real = bin
        .ancestors()
        .find_map(|a| fs::canonicalize(a).ok())
        .unwrap_or_else(|| bin.clone());
    inside(&bin, &real, &root)
}

pub(crate) fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut f = fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// The identity a verification is remembered under: device, inode, size, mtime and ctime.
/// ctime is added to the spec's tuple so a file rewritten with its old mtime restored
/// is still hashed again.
pub(crate) fn identity(m: &fs::Metadata) -> String {
    format!(
        "{} {} {} {}.{} {}.{}",
        m.dev(),
        m.ino(),
        m.size(),
        m.mtime(),
        m.mtime_nsec(),
        m.ctime(),
        m.ctime_nsec()
    )
}

fn memory_file(data_dir: &Path) -> PathBuf {
    data_dir.join("verified")
}

/// Whether `binary_sha256` was verified for this exact file identity before.
fn remembered(data_dir: Option<&Path>, id: &str, binary_sha256: &str) -> bool {
    let Some(d) = data_dir else { return false };
    let Ok(text) = fs::read_to_string(memory_file(d)) else {
        return false;
    };
    let want = format!("{binary_sha256} {id}");
    text.lines().any(|l| l == want)
}

pub(crate) fn remember(data_dir: Option<&Path>, id: &str, binary_sha256: &str) {
    let Some(d) = data_dir else { return };
    if fs::create_dir_all(d).is_err() {
        return;
    }
    let path = memory_file(d);
    let mut text = fs::read_to_string(&path).unwrap_or_default();
    // Keep the file small: one line per binary hash is enough for the pinned engine.
    text = text
        .lines()
        .filter(|l| !l.starts_with(binary_sha256))
        .map(|l| format!("{l}\n"))
        .collect();
    text.push_str(&format!("{binary_sha256} {id}\n"));
    let tmp = d.join("verified.tmp");
    if fs::write(&tmp, text).is_ok() {
        let _ = fs::rename(&tmp, &path);
    }
}

/// Candidates in order: the data-directory binary, then `ripwire` in each `PATH` entry.
fn candidates(ctx: &Context) -> Vec<(PathBuf, bool)> {
    let mut out = Vec::new();
    if let Some(d) = &ctx.data_dir {
        out.push((installed_binary(d), true));
    }
    if let Some(p) = &ctx.path_var {
        for dir in std::env::split_paths(p) {
            let dir = if dir.as_os_str().is_empty() {
                PathBuf::from(".")
            } else {
                dir
            };
            out.push((dir.join("ripwire"), false));
        }
    }
    out
}

/// Find the first candidate whose sha256 matches `table` for `ctx.platform`.
pub fn resolve(table: &PinTable, ctx: &Context) -> EngineStatus {
    let pin = table.for_platform(&ctx.platform);
    let mut st = EngineStatus {
        v: 1,
        kind: "lean.engine",
        pin: PinView {
            version: table.version.to_string(),
            platform: ctx.platform.clone(),
        },
        status: if pin.is_some() {
            Status::Missing
        } else {
            Status::Unsupported
        },
        path: None,
        rejected: Vec::new(),
        resolved: None,
    };
    let root = repo_root(&ctx.cwd);
    let mut seen: Vec<PathBuf> = Vec::new();
    for (cand, is_data) in candidates(ctx) {
        let given = absolute(&cand, &ctx.cwd);
        let shown = given.to_string_lossy().into_owned();
        let Some(meta) = fs::metadata(&given).ok().filter(|m| m.is_file()) else {
            if is_data {
                st.rejected.push(Rejected {
                    path: shown,
                    reason: Reason::NotFound,
                });
            }
            continue;
        };
        let real = fs::canonicalize(&given).unwrap_or_else(|_| given.clone());
        if seen.contains(&real) {
            continue;
        }
        seen.push(real.clone());
        let reject = |st: &mut EngineStatus, reason| {
            st.rejected.push(Rejected {
                path: shown.clone(),
                reason,
            })
        };
        if root.as_deref().is_some_and(|r| inside(&given, &real, r)) {
            reject(&mut st, Reason::InsideRepo);
            continue;
        }
        let Some(pin) = pin else {
            reject(&mut st, Reason::UnsupportedPlatform);
            continue;
        };
        let id = identity(&meta);
        let data = ctx.data_dir.as_deref();
        let ok = remembered(data, &id, pin.binary_sha256)
            || match sha256_file(&real) {
                Ok(h) if h == pin.binary_sha256 => {
                    remember(data, &id, pin.binary_sha256);
                    true
                }
                _ => false,
            };
        if !ok {
            reject(&mut st, Reason::HashMismatch);
            continue;
        }
        st.status = Status::Verified;
        st.path = Some(shown);
        st.resolved = Some(real);
        break;
    }
    // The search order chose the engine; the contract lists rejections sorted by path.
    st.rejected.sort_by(|a, b| a.path.cmp(&b.path));
    st
}

/// `alean` runs the engine one-shot only; `rw` refuses these modes in any spelling
/// (`--mcp` or `--mcp=value`) before a `--` that ends the options.
pub fn refused_server_mode(args: &[OsString]) -> Option<&'static str> {
    for arg in args {
        let a = arg.as_encoded_bytes();
        if a == b"--" {
            break;
        }
        for flag in ["--mcp", "--lsp", "--listen"] {
            let f = flag.as_bytes();
            if a == f || (a.starts_with(f) && a.get(f.len()) == Some(&b'=')) {
                return Some(flag);
            }
        }
    }
    None
}

/// The command that runs the verified engine with `args` unchanged, or `None` when no
/// verified engine was found. The caller runs it with inherited stdio, or execs it.
pub fn engine_command(st: &EngineStatus, args: &[OsString]) -> Option<std::process::Command> {
    let bin = st
        .resolved
        .as_ref()
        .filter(|_| st.status == Status::Verified)?;
    let mut cmd = std::process::Command::new(bin);
    cmd.args(
        args.iter()
            .map(OsString::as_os_str)
            .collect::<Vec<&OsStr>>(),
    );
    Some(cmd)
}

/// Replace this process with `cmd`; returns only when the exec fails. The standard library
/// resets `SIGPIPE` to its default before the exec, so the engine starts with it, and leaves it
/// so on failure. It is ignored again here, or the caller's diagnostic to a pipe without a
/// reader would end the process before its exit code (#77).
pub fn exec_engine(cmd: &mut std::process::Command) -> std::io::Error {
    let err = std::os::unix::process::CommandExt::exec(cmd);
    // SAFETY: SIG_IGN installs no handler, and SIGPIPE is a valid signal.
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_IGN) };
    err
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_modes_are_refused_in_any_spelling() {
        let v = |a: &[&str]| a.iter().map(OsString::from).collect::<Vec<_>>();
        assert_eq!(refused_server_mode(&v(&["--mcp"])), Some("--mcp"));
        assert_eq!(
            refused_server_mode(&v(&[".", "--lsp=stdio"])),
            Some("--lsp")
        );
        assert_eq!(refused_server_mode(&v(&["--listen=:9"])), Some("--listen"));
        assert_eq!(refused_server_mode(&v(&[".", "--top-k=5"])), None);
        assert_eq!(refused_server_mode(&v(&["--mcpx"])), None);
        assert_eq!(refused_server_mode(&v(&["--", "--mcp"])), None);
    }

    #[test]
    fn pin_covers_three_platforms() {
        for p in ["macos-arm64", "linux-x64", "linux-arm64"] {
            let e = PIN.for_platform(p).unwrap();
            assert_eq!(e.archive_sha256.len(), 64);
            assert_eq!(e.binary_sha256.len(), 64);
        }
    }
}
