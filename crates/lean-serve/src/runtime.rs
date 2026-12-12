//! The runtime directory, the socket and lock paths. The directory checks follow
//! `suite-mux/src/socket.rs` in agent-suite (MIT, same owner).

use std::{
    fs, io,
    os::unix::{
        ffi::OsStrExt,
        fs::{DirBuilderExt, MetadataExt, PermissionsExt},
    },
    path::{Path, PathBuf},
};

use crate::peercred::effective_uid;

/// Where one server version lives: `<data dir>/run/alean-<version>-<pin12>.{sock,lock}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    pub dir: PathBuf,
    pub socket: PathBuf,
    pub lock: PathBuf,
}

impl Paths {
    /// The paths for this `alean` version and engine pin, or `None` when the socket path is
    /// too long for a Unix socket (the caller then runs one-shot) or a name part is unusable.
    pub fn new(data_dir: &Path, version: &str, pin_sha256: &str) -> Option<Self> {
        let pin = pin_sha256.get(..12)?;
        let ok = |s: &str| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
        };
        if !ok(version) || !pin.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let dir = data_dir.join("run");
        let name = format!("alean-{version}-{pin}");
        let socket = dir.join(format!("{name}.sock"));
        if !fits_sockaddr(&socket) {
            return None;
        }
        Some(Paths {
            lock: dir.join(format!("{name}.lock")),
            dir,
            socket,
        })
    }
}

fn fits_sockaddr(path: &Path) -> bool {
    // SAFETY: sockaddr_un is a plain C struct for which zero is valid.
    let address: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    let bytes = path.as_os_str().as_bytes();
    bytes.len() < address.sun_path.len() && !bytes.contains(&0)
}

fn refused(path: &Path, why: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!("runtime directory {}: {why}", path.display()),
    )
}

/// Check an existing runtime directory: a real directory (not a symbolic link), owned by
/// this user, with no group or other access.
pub fn check_dir(dir: &Path) -> io::Result<()> {
    let m = fs::symlink_metadata(dir)?;
    if m.file_type().is_symlink() {
        return Err(refused(dir, "is a symbolic link"));
    }
    if !m.is_dir() {
        return Err(refused(dir, "is not a directory"));
    }
    if m.uid() != effective_uid() {
        return Err(refused(dir, "is owned by another user"));
    }
    if m.mode() & 0o077 != 0 {
        return Err(refused(dir, "is open to group or others"));
    }
    Ok(())
}

/// Create the runtime directory (mode 0700) when missing, then check it.
pub fn ensure_dir(dir: &Path) -> io::Result<()> {
    if let Some(parent) = dir.parent() {
        fs::create_dir_all(parent)?;
    }
    match fs::DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    check_dir(dir)
}
