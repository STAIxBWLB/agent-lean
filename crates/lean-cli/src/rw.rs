//! `alean rw`: run the verified engine with the arguments unchanged.

use std::ffi::OsString;
use std::io::{IsTerminal, Write};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::ExitCode;

use clap::Args;
use lean_engine::{Context, EngineStatus, PIN, Status};
use lean_serve::Verb;

#[derive(Args)]
#[command(disable_help_flag = true)]
pub struct RwArgs {
    /// Arguments passed to ripwire unchanged.
    #[arg(trailing_var_arg = true, allow_hyphen_values = true, num_args = 0..)]
    pub args: Vec<OsString>,
}

/// Why no engine runs, and the next step that can help. `installs_inside_repo`: an installed
/// engine would be rejected too.
fn missing_message(st: &EngineStatus, installs_inside_repo: bool) -> String {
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
    } else if installs_inside_repo {
        out.push_str(
            "alean: the data directory is inside the current repository, and a binary there \
             is never used; run alean from outside it, or set XDG_DATA_HOME outside it\n",
        );
    } else {
        out.push_str("alean: install it with: alean engine install\n");
    }
    out
}

/// Characters that would need escaping in an XML attribute; such a directory runs one-shot.
fn plain(s: &str) -> bool {
    !s.contains(['&', '<', '>', '"', '\''])
}

/// The directory and the server verb of `rw DIR --uses=SYM` or `rw DIR --slice=SYM`, in
/// either order: the only forms that ask the server.
fn warm_query(args: &[OsString]) -> Option<(&str, Verb, &str)> {
    let [a, b] = args else { return None };
    let (a, b) = (a.to_str()?, b.to_str()?);
    let (dir, flag) = if a.starts_with('-') { (b, a) } else { (a, b) };
    if dir.is_empty() || dir.starts_with('-') {
        return None;
    }
    let (verb, symbol) = if let Some(s) = flag.strip_prefix("--uses=") {
        (Verb::Uses, s)
    } else if let Some(s) = flag.strip_prefix("--slice=") {
        (Verb::Slice, s)
    } else {
        return None;
    };
    (!symbol.is_empty()).then_some((dir, verb, symbol))
}

/// The server's answer with the directory put back as it was given, or `None` to run
/// one-shot. Asked only when every condition of the contract holds: two arguments, a
/// directory and `--uses=` or `--slice=`; stdout not a terminal; no `RIPWIRE_*` variable;
/// `ALEAN_SERVER` not `off`.
fn warm(args: &[OsString], ctx: &Context) -> Option<String> {
    let (dir, verb, symbol) = warm_query(args)?;
    if std::io::stdout().is_terminal() || !crate::serve::allowed() || !plain(dir) {
        return None;
    }
    let given = Path::new(dir);
    if !given.is_dir() {
        return None;
    }
    let abs = ctx.cwd.join(given);
    let canon = std::fs::canonicalize(&abs).ok()?;
    let canon = canon.to_str().filter(|c| plain(c))?;
    let text = crate::serve::ask(&abs, verb, symbol)?;
    restore_root(&text, canon, dir)
}

/// The server names the root by its canonical path; one-shot prints the directory as
/// given. Exactly one `root="<canonical>"` attribute is replaced, or the answer is dropped.
fn restore_root(text: &str, canon: &str, given: &str) -> Option<String> {
    let attr = format!(" root=\"{canon}\"");
    let mut at = text.match_indices(&attr);
    let (i, _) = at.next()?;
    if at.next().is_some() {
        return None;
    }
    Some(format!(
        "{} root=\"{given}\"{}",
        &text[..i],
        &text[i + attr.len()..]
    ))
}

/// Run with `args` exactly as given after `rw`; `main` passes them without parsing.
pub fn run(args: Vec<OsString>) -> ExitCode {
    if let Some(flag) = lean_engine::refused_server_mode(&args) {
        eprintln!("alean: rw does not run ripwire's server modes ({flag})");
        return ExitCode::from(2);
    }
    let ctx = Context::from_env();
    if let Some(text) = warm(&args, &ctx) {
        // The engine's own exit for a positive answer.
        return match std::io::stdout().write_all(text.as_bytes()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::from(3),
        };
    }
    let st = lean_engine::resolve(&PIN, &ctx);
    let Some(mut cmd) = lean_engine::engine_command(&st, &args) else {
        eprint!(
            "{}",
            missing_message(&st, lean_engine::installs_inside_repo(&ctx))
        );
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

    fn os(v: &[&str]) -> Vec<OsString> {
        v.iter().map(OsString::from).collect()
    }

    #[test]
    fn only_a_directory_and_uses_or_slice_ask_the_server() {
        assert_eq!(
            warm_query(&os(&[".", "--uses=f"])),
            Some((".", Verb::Uses, "f"))
        );
        assert_eq!(
            warm_query(&os(&["--slice=a.b", "src"])),
            Some(("src", Verb::Slice, "a.b"))
        );
        for no in [
            &[".", "--impact=f"][..],
            &[".", "--callers=f"],
            &[".", "--affected=f"],
            &[".", "--whereis=f"],
            &[".", "--uses="],
            &["--uses=f"],
            &[".", "--uses=f", "--limit=3"],
            &["--uses=f", "--slice=g"],
            &[".", "."],
        ] {
            assert_eq!(warm_query(&os(no)), None, "{no:?}");
        }
    }

    #[test]
    fn the_root_attribute_gets_the_given_directory_back() {
        let t = r#"<!-- root=: x --><uses of="f" root="/r/a" count="1"><u p="a:1"/></uses>"#;
        assert_eq!(
            restore_root(t, "/r/a", ".").unwrap(),
            r#"<!-- root=: x --><uses of="f" root="." count="1"><u p="a:1"/></uses>"#
        );
        assert_eq!(restore_root(t, "/r/b", "."), None);
        let twice = r#"<uses root="/r/a"><x root="/r/a"/></uses>"#;
        assert_eq!(restore_root(twice, "/r/a", "."), None);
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
        let m = missing_message(&st(Status::Unsupported, &[]), false);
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
        );
        assert!(m.contains("XDG_DATA_HOME"), "{m}");
        assert!(!m.contains("engine install"), "{m}");
    }
}
