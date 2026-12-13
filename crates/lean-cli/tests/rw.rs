//! `alean rw` refusals and the missing-engine path, against the compiled-in pin.

use std::process::{Command, Output};

const BIN: &str = env!("CARGO_BIN_EXE_alean");

fn rw(args: &[&str]) -> Output {
    let dir = std::env::temp_dir().join(format!("alean-rw-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let out = Command::new(BIN)
        .arg("rw")
        .args(args)
        .env("XDG_DATA_HOME", dir.join("data"))
        .env("PATH", dir.join("empty"))
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    out
}

#[test]
fn server_modes_are_refused() {
    for a in [
        "--mcp",
        "--lsp",
        "--listen",
        "--listen=127.0.0.1:9",
        "--mcp=x",
    ] {
        let out = rw(&[".", a]);
        assert_eq!(out.status.code(), Some(2), "{a}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("server modes"),
            "{a}"
        );
    }
}

#[test]
fn without_a_verified_engine_it_prints_the_install_command() {
    let out = rw(&[".", "--top-k=5"]);
    assert_eq!(out.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&out.stderr).contains("alean engine install"));
    assert!(out.stdout.is_empty());
}

#[test]
fn without_a_data_directory_it_names_the_variables_to_set() {
    let dir = std::env::temp_dir().join(format!("alean-rw-no-data-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let out = Command::new(BIN)
        .args(["rw", "."])
        .current_dir(&dir)
        .env_clear()
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(out.status.code(), Some(3));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("set HOME or an absolute XDG_DATA_HOME"),
        "{stderr}"
    );
    assert!(!stderr.contains("alean engine install"), "{stderr}");
    assert!(out.stdout.is_empty());
}

#[test]
fn help_goes_to_the_engine_not_to_alean() {
    // --help is an engine argument: without an engine this is the missing-engine path.
    assert_eq!(rw(&["--help"]).status.code(), Some(3));
}

#[test]
fn a_leading_double_dash_is_passed_on() {
    // `--` ends the options, so `--mcp` after it is an engine argument, not a server mode:
    // the run reaches the missing-engine path instead of the refusal.
    assert_eq!(rw(&["--", "--mcp"]).status.code(), Some(3));
}
