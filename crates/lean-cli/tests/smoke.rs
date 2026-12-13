//! `scripts/smoke.sh`, which the release workflow runs on the released binary, on this build.

use std::process::Command;

#[test]
fn smoke_script() {
    let out = Command::new("sh")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../scripts/smoke.sh"
        ))
        .arg(env!("CARGO_BIN_EXE_alean"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
