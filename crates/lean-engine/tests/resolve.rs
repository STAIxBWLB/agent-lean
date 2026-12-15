//! Resolution with a fake engine and a test-only pin table (criterion 4).

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use lean_engine::{Context, PinTable, PlatformPin, Reason, Status, resolve};
use sha2::{Digest, Sha256};

const FAKE: &[u8] = b"#!/bin/sh\necho fake ripwire\n";

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let p = std::env::temp_dir().join(format!("alean-engine-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        Dir(p.canonicalize().unwrap())
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn hex(bytes: &[u8]) -> &'static str {
    let h: String = Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Box::leak(h.into_boxed_str())
}

/// A pin table for this machine's platform whose binary hash is the fake engine's.
fn table(platform: &str) -> PinTable {
    let p: &'static str = Box::leak(platform.to_string().into_boxed_str());
    let platforms = Box::leak(Box::new([PlatformPin {
        platform: p,
        archive_sha256: hex(b"archive"),
        binary_sha256: hex(FAKE),
    }]));
    PinTable {
        version: "9.9.9-test",
        platforms,
    }
}

/// Writes an executable test file from a child shell, so this process never holds a writable
/// descriptor on it. A descriptor held here leaks into any child another test thread forks in
/// that moment, and running the file while such a child lives fails with ETXTBSY (#42).
fn write_exec(path: &std::path::Path, bytes: &[u8]) {
    use std::io::Write;
    let mut child = std::process::Command::new("/bin/sh")
        .args(["-c", "cat > \"$1\" && chmod 755 \"$1\"", "sh"])
        .arg(path)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(bytes).unwrap();
    assert!(
        child.wait().unwrap().success(),
        "writing {}",
        path.display()
    );
}

fn put(dir: &Path, bytes: &[u8]) -> PathBuf {
    fs::create_dir_all(dir).unwrap();
    let p = dir.join("ripwire");
    write_exec(&p, bytes);
    p
}

fn ctx(root: &Path, path_dirs: &[&Path], cwd: &Path) -> Context {
    Context {
        data_dir: Some(root.join("data")),
        path_var: Some(std::env::join_paths(path_dirs).unwrap()),
        cwd: cwd.to_path_buf(),
        platform: "test-os".into(),
    }
}

#[test]
fn matching_binary_on_path_is_used() {
    let d = Dir::new("match");
    let bin = d.0.join("bin");
    put(&bin, FAKE);
    let st = resolve(&table("test-os"), &ctx(&d.0, &[&bin], &d.0));
    assert_eq!(st.status, Status::Verified);
    assert_eq!(
        st.path.as_deref(),
        Some(bin.join("ripwire").to_str().unwrap())
    );
    // The empty data directory is listed as not found, before the PATH match.
    assert_eq!(st.rejected.len(), 1);
    assert_eq!(st.rejected[0].reason, Reason::NotFound);
}

#[test]
fn data_directory_comes_first() {
    let d = Dir::new("data-first");
    let bin = d.0.join("bin");
    put(&bin, FAKE);
    put(&d.0.join("data/bin"), FAKE);
    let st = resolve(&table("test-os"), &ctx(&d.0, &[&bin], &d.0));
    assert_eq!(st.status, Status::Verified);
    assert!(st.path.unwrap().ends_with("data/bin/ripwire"));
    assert!(st.rejected.is_empty());
}

#[test]
fn mismatching_binary_is_rejected() {
    let d = Dir::new("mismatch");
    let bin = d.0.join("bin");
    put(&bin, b"something else");
    let st = resolve(&table("test-os"), &ctx(&d.0, &[&bin], &d.0));
    assert_eq!(st.status, Status::Missing);
    assert_eq!(
        st.rejected
            .iter()
            .find(|r| r.reason != Reason::NotFound)
            .unwrap()
            .reason,
        Reason::HashMismatch
    );
}

#[test]
fn matching_binary_inside_the_repository_is_rejected() {
    let d = Dir::new("inside");
    let repo = d.0.join("repo");
    fs::create_dir_all(repo.join(".git")).unwrap();
    let inner = repo.join("tools");
    put(&inner, FAKE);
    let st = resolve(&table("test-os"), &ctx(&d.0, &[&inner], &repo));
    assert_eq!(st.status, Status::Missing);
    assert_eq!(
        st.rejected
            .iter()
            .find(|r| r.reason != Reason::NotFound)
            .unwrap()
            .reason,
        Reason::InsideRepo
    );

    // Reached through a symlink from outside: rejected by the resolved path.
    let outside = d.0.join("outside");
    fs::create_dir_all(&outside).unwrap();
    symlink(inner.join("ripwire"), outside.join("ripwire")).unwrap();
    let st = resolve(&table("test-os"), &ctx(&d.0, &[&outside], &repo));
    assert_eq!(st.status, Status::Missing);
    let r = st
        .rejected
        .iter()
        .find(|r| r.reason != Reason::NotFound)
        .unwrap();
    assert_eq!(r.reason, Reason::InsideRepo);
    assert_eq!(r.path, outside.join("ripwire").to_str().unwrap());

    // A relative PATH entry naming the repository is rejected by the name given.
    let st = resolve(&table("test-os"), &ctx(&d.0, &[Path::new("tools")], &repo));
    assert_eq!(
        st.rejected
            .iter()
            .find(|r| r.reason != Reason::NotFound)
            .unwrap()
            .reason,
        Reason::InsideRepo
    );
}

#[test]
fn changed_binary_at_a_remembered_path_is_hashed_again() {
    let d = Dir::new("changed");
    let bin = d.0.join("bin");
    let p = put(&bin, FAKE);
    let c = ctx(&d.0, &[&bin], &d.0);
    assert_eq!(resolve(&table("test-os"), &c).status, Status::Verified);
    assert!(
        d.0.join("data/verified").exists(),
        "verification remembered"
    );
    assert_eq!(resolve(&table("test-os"), &c).status, Status::Verified);

    // Same length, same mtime restored: only the content (and ctime) differ.
    let mtime = fs::metadata(&p).unwrap().modified().unwrap();
    let mut other = FAKE.to_vec();
    *other.last_mut().unwrap() = b'\t';
    std::thread::sleep(Duration::from_millis(20));
    write_exec(&p, &other);
    // A read-only descriptor sets the time too, and leaks nothing writable.
    fs::File::open(&p).unwrap().set_modified(mtime).unwrap();
    assert_eq!(fs::metadata(&p).unwrap().modified().unwrap(), mtime);
    let st = resolve(&table("test-os"), &c);
    assert_eq!(st.status, Status::Missing);
    assert_eq!(
        st.rejected
            .iter()
            .find(|r| r.reason != Reason::NotFound)
            .unwrap()
            .reason,
        Reason::HashMismatch
    );
    let _ = SystemTime::now();
}

#[test]
fn rejections_are_sorted_by_path_whatever_the_path_order() {
    let d = Dir::new("sorted");
    let one = d.0.join("pbin1");
    let two = d.0.join("pbin2");
    put(&one, b"one");
    put(&two, b"two");
    let st = resolve(&table("test-os"), &ctx(&d.0, &[&two, &one], &d.0));
    let paths: Vec<&str> = st.rejected.iter().map(|r| r.path.as_str()).collect();
    let mut sorted = paths.clone();
    sorted.sort();
    assert_eq!(paths, sorted);
    assert_eq!(paths.len(), 3);
}

#[test]
fn unsupported_platform() {
    let d = Dir::new("unsupported");
    let bin = d.0.join("bin");
    put(&bin, FAKE);
    let st = resolve(&table("other-os"), &ctx(&d.0, &[&bin], &d.0));
    assert_eq!(st.status, Status::Unsupported);
    assert_eq!(
        st.rejected
            .iter()
            .find(|r| r.reason != Reason::NotFound)
            .unwrap()
            .reason,
        Reason::UnsupportedPlatform
    );
}

#[test]
fn install_target_inside_the_repository_is_recognized_before_it_exists() {
    let d = Dir::new("target");
    let repo = d.0.join("repo");
    fs::create_dir_all(repo.join(".git")).unwrap();
    let mut c = ctx(&d.0, &[], &repo);
    c.data_dir = Some(d.0.join("data"));
    assert!(!lean_engine::installs_inside_repo(&c));
    c.data_dir = Some(repo.join("data"));
    assert!(lean_engine::installs_inside_repo(&c));
    // Through a symlink outside the repository that leads into it.
    symlink(&repo, d.0.join("link")).unwrap();
    c.data_dir = Some(d.0.join("link/data"));
    assert!(lean_engine::installs_inside_repo(&c));
}
