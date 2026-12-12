//! `install` against a local fixture archive with a test-only pin table (criterion 5).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use lean_engine::install::{InstallError, install};
use lean_engine::{PinTable, PlatformPin};
use sha2::{Digest, Sha256};

const BIN: &[u8] = b"#!/bin/sh\necho fake ripwire\n";

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let p = std::env::temp_dir().join(format!("alean-install-{}-{name}", std::process::id()));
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

fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

/// A fixture archive shaped like the upstream one, with extra files that must not be installed.
fn archive(dir: &Path) -> PathBuf {
    let root = dir.join("src").join("ripwire-9.9.9-test-os");
    fs::create_dir_all(root.join("skills")).unwrap();
    fs::create_dir_all(root.join("hooks")).unwrap();
    fs::write(root.join("ripwire"), BIN).unwrap();
    fs::write(root.join("LICENSE"), "MIT\n").unwrap();
    fs::write(root.join("README.md"), "readme\n").unwrap();
    fs::write(root.join("skills/SKILL.md"), "skill\n").unwrap();
    fs::write(root.join("hooks/hook.sh"), "hook\n").unwrap();
    let out = dir.join("ripwire-9.9.9-test-os.tar.gz");
    let st = Command::new("tar")
        .env_remove("TAR_OPTIONS")
        .arg("-czf")
        .arg(&out)
        .arg("-C")
        .arg(dir.join("src"))
        .arg("ripwire-9.9.9-test-os")
        .status()
        .unwrap();
    assert!(st.success());
    out
}

fn table(archive_sha: String, binary_sha: String) -> PinTable {
    PinTable {
        version: "9.9.9",
        platforms: Box::leak(Box::new([PlatformPin {
            platform: "test-os",
            archive_sha256: leak(archive_sha),
            binary_sha256: leak(binary_sha),
        }])),
    }
}

fn url(p: &Path) -> String {
    format!("file://{}", p.display())
}

fn listing(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            out.push(p.strip_prefix(dir).unwrap().display().to_string());
            if p.is_dir() {
                for sub in listing(&p) {
                    out.push(format!(
                        "{}/{sub}",
                        p.file_name().unwrap().to_string_lossy()
                    ));
                }
            }
        }
    }
    out.sort();
    out
}

#[test]
fn installs_only_the_binary_and_license() {
    let d = Dir::new("ok");
    let a = archive(&d.0);
    let t = table(hex(&fs::read(&a).unwrap()), hex(BIN));
    let data = d.0.join("data");
    let bin = install(&t, &url(&a), &data, "test-os").unwrap();
    assert_eq!(bin, data.join("bin/ripwire"));
    assert_eq!(fs::read(&bin).unwrap(), BIN);
    assert_eq!(
        listing(&data),
        vec!["LICENSE", "bin", "bin/ripwire", "verified"]
    );
    // The installed binary resolves as verified from its remembered identity.
    let st = lean_engine::resolve(
        &t,
        &lean_engine::Context {
            data_dir: Some(data.clone()),
            path_var: None,
            cwd: d.0.clone(),
            platform: "test-os".into(),
        },
    );
    assert_eq!(st.status, lean_engine::Status::Verified);
}

#[test]
fn wrong_archive_hash_leaves_nothing() {
    let d = Dir::new("bad-archive");
    let a = archive(&d.0);
    let t = table("0".repeat(64), hex(BIN));
    let data = d.0.join("data");
    let err = install(&t, &url(&a), &data, "test-os").unwrap_err();
    assert!(matches!(err, InstallError::ArchiveMismatch { .. }), "{err}");
    assert!(!data.exists(), "{:?}", listing(&data));
}

#[test]
fn wrong_binary_hash_leaves_nothing() {
    let d = Dir::new("bad-binary");
    let a = archive(&d.0);
    let t = table(hex(&fs::read(&a).unwrap()), "0".repeat(64));
    let data = d.0.join("data");
    let err = install(&t, &url(&a), &data, "test-os").unwrap_err();
    assert!(matches!(err, InstallError::BinaryMismatch { .. }), "{err}");
    assert!(!data.exists(), "{:?}", listing(&data));
}

#[test]
fn a_failed_install_keeps_an_existing_data_directory_as_it_was() {
    let d = Dir::new("existing");
    let a = archive(&d.0);
    let data = d.0.join("data");
    fs::create_dir_all(&data).unwrap();
    fs::write(data.join("keep"), "x").unwrap();
    let t = table(hex(&fs::read(&a).unwrap()), "0".repeat(64));
    assert!(install(&t, &url(&a), &data, "test-os").is_err());
    assert_eq!(listing(&data), vec!["keep"]);
}

#[test]
fn stale_staging_of_a_finished_process_is_removed() {
    let d = Dir::new("stale");
    let a = archive(&d.0);
    let data = d.0.join("data");
    // A process that has exited: its pid names a staging directory nobody owns.
    let mut child = Command::new("true").spawn().unwrap();
    let dead = child.id();
    child.wait().unwrap();
    fs::create_dir_all(data.join(format!(".install-{dead}"))).unwrap();
    fs::write(
        data.join(format!(".install-{dead}/archive.tar.gz")),
        "partial",
    )
    .unwrap();
    // A live process's staging directory stays.
    let other_live = Command::new("sleep").arg("5").spawn().unwrap();
    fs::create_dir_all(data.join(format!(".install-{}", other_live.id()))).unwrap();
    let t = table(hex(&fs::read(&a).unwrap()), hex(BIN));
    install(&t, &url(&a), &data, "test-os").unwrap();
    assert!(!data.join(format!(".install-{dead}")).exists());
    assert!(data.join(format!(".install-{}", other_live.id())).exists());
    let mut other_live = other_live;
    let _ = other_live.kill();
    let _ = other_live.wait();
}

#[test]
fn unsupported_platform_downloads_nothing() {
    let d = Dir::new("unsupported");
    let t = table("0".repeat(64), "0".repeat(64));
    let data = d.0.join("data");
    let err = install(&t, "file:///nonexistent", &data, "other-os").unwrap_err();
    assert!(matches!(err, InstallError::UnsupportedPlatform(_)));
    assert!(!data.exists());
}

#[test]
fn an_unusable_data_directory_is_named_in_the_error() {
    let d = Dir::new("unusable");
    let a = archive(&d.0);
    // A regular file where the data directory should be fails for every user, root included.
    let data = d.0.join("data");
    fs::write(&data, "not a directory").unwrap();
    let t = table(hex(&fs::read(&a).unwrap()), hex(BIN));
    let e = install(&t, &url(&a), &data, "test-os").unwrap_err();
    assert!(e.to_string().contains(data.to_str().unwrap()), "{e}");
}

#[test]
fn a_failure_while_placing_the_files_changes_nothing() {
    let d = Dir::new("place");
    let a = archive(&d.0);
    let t = table(hex(&fs::read(&a).unwrap()), hex(BIN));
    // A directory where a file belongs makes that rename fail.
    let fails_unchanged = |data: &Path| {
        let before = listing(data);
        install(&t, &url(&a), data, "test-os").unwrap_err();
        assert_eq!(listing(data), before);
    };

    let data = d.0.join("binary-blocked");
    fs::create_dir_all(data.join("bin/ripwire")).unwrap();
    fs::write(data.join("bin/ripwire/keep"), "keep").unwrap();
    fails_unchanged(&data);
    fs::write(data.join("LICENSE"), "old").unwrap();
    fails_unchanged(&data);
    assert_eq!(fs::read_to_string(data.join("LICENSE")).unwrap(), "old");

    let data = d.0.join("license-blocked");
    fs::create_dir_all(data.join("LICENSE")).unwrap();
    fs::write(data.join("LICENSE/keep"), "keep").unwrap();
    fails_unchanged(&data);
    assert!(!data.join("bin").exists());
}

/// Only GNU tar (the Linux CI leg) reads TAR_OPTIONS; there an unknown option makes it fail.
#[test]
fn tar_options_from_the_environment_are_ignored() {
    let out = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "installs_only_the_binary_and_license"])
        .env("TAR_OPTIONS", "--no-such-option")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}");
    assert!(stdout.contains("1 passed"), "{stdout}");
}
