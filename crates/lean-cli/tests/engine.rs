//! `alean engine status` against the compiled-in pin, with controlled PATH and data directory.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

const BIN: &str = env!("CARGO_BIN_EXE_alean");

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let p =
            std::env::temp_dir().join(format!("alean-engine-cli-{}-{name}", std::process::id()));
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

fn status(d: &Dir, path: &str) -> Output {
    Command::new(BIN)
        .args(["engine", "status", "--json"])
        .current_dir(&d.0)
        .env("XDG_DATA_HOME", d.0.join("data"))
        .env("PATH", path)
        .output()
        .unwrap()
}

#[test]
fn missing_engine_reports_the_pin_and_exits_3() {
    let d = Dir::new("missing");
    let out = status(&d, d.0.join("empty").to_str().unwrap());
    assert_eq!(out.status.code(), Some(3));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["v"], 1);
    assert_eq!(v["kind"], "lean.engine");
    assert_eq!(v["pin"]["version"], "0.7.3");
    assert!(v.get("path").is_none());
    assert_eq!(v["rejected"][0]["reason"], "not-found");
    assert!(
        v["rejected"][0]["path"]
            .as_str()
            .unwrap()
            .ends_with("data/alean/bin/ripwire")
    );
    let supported = ["macos-arm64", "linux-x64", "linux-arm64"];
    let platform = v["pin"]["platform"].as_str().unwrap();
    let want = if supported.contains(&platform) {
        "missing"
    } else {
        "unsupported"
    };
    assert_eq!(v["status"], want);
}

#[test]
fn another_ripwire_on_path_is_a_hash_mismatch() {
    let d = Dir::new("mismatch");
    let bin = d.0.join("bin");
    fs::create_dir_all(&bin).unwrap();
    fs::write(bin.join("ripwire"), "#!/bin/sh\necho 0.6.9\n").unwrap();
    let out = status(&d, bin.to_str().unwrap());
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    if v["status"] == "unsupported" {
        return;
    }
    assert_eq!(v["status"], "missing");
    let want = bin.join("ripwire");
    let hit = v["rejected"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["path"] == want.to_str().unwrap())
        .unwrap()
        .clone();
    assert_eq!(hit["reason"], "hash-mismatch");
}
