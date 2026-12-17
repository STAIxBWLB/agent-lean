//! `alean rw`: run the verified engine with the arguments unchanged.

use std::ffi::OsString;
use std::os::unix::process::CommandExt;
use std::process::ExitCode;

use clap::Args;
use lean_engine::{Context, EngineStatus, PIN, Status};

#[derive(Args)]
#[command(disable_help_flag = true)]
pub struct RwArgs {
    /// Arguments passed to ripwire unchanged.
    #[arg(trailing_var_arg = true, allow_hyphen_values = true, num_args = 0..)]
    pub args: Vec<OsString>,
}

/// Why no engine runs, and the next step that can help. `installs_inside_repo`: an installed
/// engine would be rejected too.
fn missing_message(
    st: &EngineStatus,
    installs_inside_repo: bool,
    data_dir_missing: bool,
) -> String {
    let mut out = format!(
        "alean: no verified ripwire {} for {}\n",
        st.pin.version, st.pin.platform
    );
    for r in &st.rejected {
        out.push_str(&format!(
            "alean:   rejected {} ({})\n",
            r.path,
            r.reason.as_str()
        ));
    }
    if st.status == Status::Unsupported {
        out.push_str("alean: ripwire has no pinned release for this platform\n");
    }
    if data_dir_missing {
        out.push_str("alean: no data directory: set HOME or an absolute XDG_DATA_HOME\n");
    } else if installs_inside_repo {
        out.push_str(
            "alean: the data directory is inside the current repository, and a binary there \
             is never used; run alean from outside it, or set XDG_DATA_HOME outside it\n",
        );
    } else if st.status != Status::Unsupported {
        out.push_str("alean: install it with: alean engine install\n");
    }
    out
}

/// Say on stderr why `st` has no engine to run and what to do about it.
pub fn explain_missing(st: &EngineStatus, ctx: &Context) {
    let msg = missing_message(
        st,
        lean_engine::installs_inside_repo(ctx),
        ctx.data_dir.is_none(),
    );
    // A failed write must not change the exit code (#72).
    let _ = std::io::Write::write_all(&mut std::io::stderr(), msg.as_bytes());
}

/// Run with `args` exactly as given after `rw`; `main` passes them without parsing.
pub fn run(args: Vec<OsString>) -> ExitCode {
    if let Some(flag) = lean_engine::refused_server_mode(&args) {
        diag!("alean: rw does not run ripwire's server modes ({flag})");
        return ExitCode::from(2);
    }
    let ctx = Context::from_env();
    let st = lean_engine::resolve(&PIN, &ctx);
    let Some(mut cmd) = lean_engine::engine_command(&st, &args) else {
        explain_missing(&st, &ctx);
        return ExitCode::from(3);
    };
    // exec replaces this process: output, exit code and signals are the engine's own.
    let err = cmd.exec();
    diag!("alean: could not run ripwire: {err}");
    ExitCode::from(3)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lean_engine::{PinView, Reason, Rejected};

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
    fn missing_engine_suggests_install_whatever_else_was_rejected() {
        let m = missing_message(
            &st(
                Status::Missing,
                &[
                    ("/d/bin/ripwire", Reason::NotFound),
                    ("/repo/tools/ripwire", Reason::InsideRepo),
                ],
            ),
            false,
            false,
        );
        assert!(m.contains("rejected /d/bin/ripwire (not-found)"), "{m}");
        assert!(
            m.contains("rejected /repo/tools/ripwire (inside-repo)"),
            "{m}"
        );
        assert!(m.contains("alean engine install"), "{m}");
    }

    #[test]
    fn unsupported_platform_does_not_suggest_install() {
        let m = missing_message(&st(Status::Unsupported, &[]), false, false);
        assert!(m.contains("no pinned release"), "{m}");
        assert!(!m.contains("engine install"), "{m}");
    }

    #[test]
    fn data_directory_inside_the_repository_does_not_suggest_install() {
        let m = missing_message(
            &st(
                Status::Missing,
                &[("/repo/d/bin/ripwire", Reason::NotFound)],
            ),
            true,
            false,
        );
        assert!(m.contains("XDG_DATA_HOME"), "{m}");
        assert!(!m.contains("engine install"), "{m}");
    }

    #[test]
    fn missing_data_directory_names_the_variables_to_set() {
        let m = missing_message(&st(Status::Missing, &[]), false, true);
        assert!(m.contains("set HOME or an absolute XDG_DATA_HOME"), "{m}");
        assert!(!m.contains("engine install"), "{m}");
    }
}
