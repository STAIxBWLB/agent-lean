//! The engine command passes arguments, output and exit code through unchanged (criterion 6).

use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use lean_engine::{Context, PinTable, PlatformPin, Status, engine_command, resolve};
use sha2::{Digest, Sha256};

const FAKE: &[u8] = b"#!/bin/sh\nprintf 'out:%s|' \"$@\"\necho err >&2\nexit 7\n";

#[test]
fn engine_output_and_exit_code_are_unchanged() {
    let dir: PathBuf = std::env::temp_dir().join(format!("alean-engine-rw-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let bin = dir.join("bin");
    fs::create_dir_all(&bin).unwrap();
    fs::write(bin.join("ripwire"), FAKE).unwrap();
    fs::set_permissions(bin.join("ripwire"), fs::Permissions::from_mode(0o755)).unwrap();
    let sha: String = Sha256::digest(FAKE)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let table = PinTable {
        version: "9.9.9",
        platforms: Box::leak(Box::new([PlatformPin {
            platform: "test-os",
            archive_sha256: "unused",
            binary_sha256: Box::leak(sha.into_boxed_str()),
        }])),
    };
    let ctx = Context {
        data_dir: Some(dir.join("data")),
        path_var: Some(bin.clone().into_os_string()),
        cwd: dir.clone(),
        platform: "test-os".into(),
    };
    let st = resolve(&table, &ctx);
    assert_eq!(st.status, Status::Verified);
    let args: Vec<OsString> = ["--", ".", "--top-k=5", "a b"]
        .iter()
        .map(OsString::from)
        .collect();
    let out = engine_command(&st, &args).unwrap().output().unwrap();
    assert_eq!(out.status.code(), Some(7));
    assert_eq!(out.stdout, b"out:--|out:.|out:--top-k=5|out:a b|");
    assert_eq!(out.stderr, b"err\n");
    let _ = fs::remove_dir_all(&dir);
}
