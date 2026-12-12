//! `alean rw`: run the verified engine with the arguments unchanged.

use std::ffi::OsString;
use std::os::unix::process::CommandExt;
use std::process::ExitCode;

use clap::Args;
use lean_engine::{Context, EngineStatus, PIN, Reason, Status};

#[derive(Args)]
#[command(disable_help_flag = true)]
pub struct RwArgs {
    /// Arguments passed to ripwire unchanged.
    #[arg(trailing_var_arg = true, allow_hyphen_values = true, num_args = 0..)]
    pub args: Vec<OsString>,
}

/// Run with `args` exactly as given after `rw`; `main` passes them without parsing.
fn reason(r: Reason) -> &'static str {
    match r {
        Reason::HashMismatch => "hash-mismatch",
        Reason::InsideRepo => "inside-repo",
        Reason::UnsupportedPlatform => "unsupported-platform",
        Reason::NotFound => "not-found",
    }
}

/// Why no engine runs, and the next step that can help.
fn missing_message(st: &EngineStatus) -> String {
    let mut out = format!(
        "alean: no verified ripwire {} for {}\n",
        st.pin.version, st.pin.platform
    );
    for r in &st.rejected {
        out.push_str(&format!(
            "alean:   rejected {} ({})\n",
            r.path,
            reason(r.reason)
        ));
    }
    if st.status == Status::Unsupported {
        out.push_str("alean: ripwire has no pinned release for this platform\n");
    } else if st.rejected.iter().any(|r| r.reason == Reason::InsideRepo) {
        // Installing again would be rejected the same way.
        out.push_str(
            "alean: a binary inside the current repository is never used; \
             run alean from outside it, or keep the data directory outside it\n",
        );
    } else {
        out.push_str("alean: install it with: alean engine install\n");
    }
    out
}

pub fn run(args: Vec<OsString>) -> ExitCode {
    if let Some(flag) = lean_engine::refused_server_mode(&args) {
        eprintln!("alean: rw does not run ripwire's server modes ({flag})");
        return ExitCode::from(2);
    }
    let st = lean_engine::resolve(&PIN, &Context::from_env());
    let Some(mut cmd) = lean_engine::engine_command(&st, &args) else {
        eprint!("{}", missing_message(&st));
        return ExitCode::from(3);
    };
    // exec replaces this process: output, exit code and signals are the engine's own.
    let err = cmd.exec();
    eprintln!("alean: could not run ripwire: {err}");
    ExitCode::from(3)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lean_engine::{PinView, Rejected};

    fn st(status: Status, rejected: &[(&str, Reason)]) -> EngineStatus {
        EngineStatus {
            v: 1,
            kind: "lean.engine",
            pin: PinView {
                version: "0.7.1".into(),
                platform: "macos-x64".into(),
            },
            status,
            path: None,
            rejected: rejected
                .iter()
                .map(|(p, r)| Rejected {
                    path: (*p).into(),
                    reason: *r,
                })
                .collect(),
            resolved: None,
        }
    }

    #[test]
    fn plain_missing_suggests_install() {
        let m = missing_message(&st(
            Status::Missing,
            &[("/d/bin/ripwire", Reason::NotFound)],
        ));
        assert!(m.contains("rejected /d/bin/ripwire (not-found)"), "{m}");
        assert!(m.contains("alean engine install"), "{m}");
    }

    #[test]
    fn unsupported_platform_does_not_suggest_install() {
        let m = missing_message(&st(Status::Unsupported, &[]));
        assert!(m.contains("no pinned release"), "{m}");
        assert!(!m.contains("engine install"), "{m}");
    }

    #[test]
    fn inside_repo_does_not_suggest_install() {
        let m = missing_message(&st(
            Status::Missing,
            &[("/home/u/.local/share/alean/bin/ripwire", Reason::InsideRepo)],
        ));
        assert!(m.contains("(inside-repo)"), "{m}");
        assert!(!m.contains("engine install"), "{m}");
    }
}
