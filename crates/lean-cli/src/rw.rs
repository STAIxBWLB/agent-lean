//! `alean rw`: run the verified engine with the arguments unchanged.

use std::ffi::{OsStr, OsString};
use std::io::{IsTerminal, Write};
use std::os::unix::{ffi::OsStrExt, process::CommandExt};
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
    } else {
        (Verb::Slice, flag.strip_prefix("--slice=")?)
    };
    // A `:` makes a `uses` selector a location or a file-scoped name, which the server
    // reads differently; `slice` answers every form the same.
    if symbol.is_empty() || (verb == Verb::Uses && symbol.contains(':')) {
        return None;
    }
    Some((dir, verb, symbol))
}

/// Whether the repository's own git configuration makes one-shot write to stderr: a
/// `filter.*` driver or a `core.fsmonitor` hook at `local` or `worktree` scope. The
/// server's engine writes nothing there, so such a repository runs one-shot. A failure of
/// git other than "no match" counts as yes.
fn repo_config_speaks(dir: &Path) -> bool {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "config",
            "--show-scope",
            "--get-regexp",
            r"^(filter\.|core\.fsmonitor$)",
        ])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output();
    match out {
        Ok(o) if o.status.code() == Some(1) => false,
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout)
            .lines()
            .any(|l| l.starts_with("local\t") || l.starts_with("worktree\t")),
        _ => true,
    }
}

/// Check the repository guard before invoking `ask`: when no server exists, `ask` starts
/// one detached, so a guarded repository must never start or warm that server.
fn ask_if_repo_config_allows(
    root: &Path,
    verb: Verb,
    symbol: &str,
    ask: impl FnOnce(&Path, Verb, &str) -> Option<String>,
) -> Option<String> {
    if repo_config_speaks(root) {
        None
    } else {
        ask(root, verb, symbol)
    }
}

/// C-family CLI `uses` adds alias and function-like macro use sites that the MCP tool
/// does not. Treat any indexed C-family source as unsafe for a warm `uses` answer.
fn repo_has_c_family_sources(root: &Path) -> bool {
    const EXTENSIONS: &[&[u8]] = &[
        b"c", b"h", b"cc", b"cpp", b"cxx", b"c++", b"hh", b"hpp", b"hxx", b"h++", b"ixx", b"cppm",
        b"inl", b"ipp", b"tpp", b"txx", b"tcc", b"inc", b"m", b"mm", b"cu", b"cuh", b"metal",
    ];
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args([
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
            "-z",
        ])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output();
    match out {
        Ok(o) if o.status.success() => o.stdout.split(|b| *b == 0).any(|path| {
            let Some(ext) = Path::new(OsStr::from_bytes(path)).extension() else {
                return false;
            };
            EXTENSIONS
                .iter()
                .any(|candidate| ext.as_bytes().eq_ignore_ascii_case(candidate))
        }),
        _ => true,
    }
}

fn parity_safe_answer(
    root: &Path,
    verb: Verb,
    text: &str,
    canon: &str,
    given: &str,
) -> Option<String> {
    if verb == Verb::Uses && repo_has_c_family_sources(root) {
        return None;
    }
    restore_root(text, canon, given)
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
    let text = ask_if_repo_config_allows(&abs, verb, symbol, crate::serve::ask)?;
    parity_safe_answer(&abs, verb, &text, canon, dir)
}

/// The first element's start tag, skipping the legend comment and an optional XML
/// processing instruction. The server cannot return the engine's exit code, so its
/// `found="0"` marker means the answer must fall back to one-shot.
fn root_start_tag(text: &str) -> Option<&str> {
    let mut rest = text;
    loop {
        let start = rest.find('<')?;
        rest = &rest[start..];
        if rest.starts_with("<!--") {
            let end = rest.find("-->")? + 3;
            rest = &rest[end..];
            continue;
        }
        if rest.starts_with("<?") {
            let end = rest.find("?>")? + 2;
            rest = &rest[end..];
            continue;
        }
        if rest.starts_with("</") || rest.starts_with("<!") {
            return None;
        }
        let end = rest.find('>')?;
        return Some(&rest[..=end]);
    }
}

/// The server names the root by its canonical path; one-shot prints the directory as
/// given. Exactly one `root="<canonical>"` attribute is replaced, or the answer is dropped.
fn restore_root(text: &str, canon: &str, given: &str) -> Option<String> {
    let tag = root_start_tag(text)?;
    if tag.contains(" found=\"0\"") {
        return None;
    }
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

/// The pinned engine returns success for positive `uses` and `slice` answers even if
/// writing stdout fails. SIGPIPE is reset before this call, so a closed pipe still
/// terminates the process by signal while other write errors remain successful.
fn write_warm_answer(output: &mut impl Write, text: &str) -> ExitCode {
    let _ = output.write_all(text.as_bytes());
    ExitCode::SUCCESS
}

/// Run with `args` exactly as given after `rw`; `main` passes them without parsing.
pub fn run(args: Vec<OsString>) -> ExitCode {
    if let Some(flag) = lean_engine::refused_server_mode(&args) {
        eprintln!("alean: rw does not run ripwire's server modes ({flag})");
        return ExitCode::from(2);
    }
    let ctx = Context::from_env();
    let st = lean_engine::resolve(&PIN, &ctx);
    // Only with an engine one-shot would run: otherwise its refusal is the output.
    if let Some(text) = (st.status == Status::Verified)
        .then(|| warm(&args, &ctx))
        .flatten()
    {
        // A closed stdout ends the process by SIGPIPE, as it ends the engine.
        lean_serve::client::default_sigpipe();
        // The engine's own exit for a positive answer.
        return write_warm_answer(&mut std::io::stdout(), &text);
    }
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
            &[".", "--uses=src/a.rs:1"],
            &[".", "--uses=name:1"],
            &[".", "--uses=t.ts:Store.get"],
            &["--uses=f"],
            &[".", "--uses=f", "--limit=3"],
            &["--uses=f", "--slice=g"],
            &[".", "."],
        ] {
            assert_eq!(warm_query(&os(no)), None, "{no:?}");
        }
    }

    #[test]
    fn slice_keeps_a_colon_selector_warm() {
        assert_eq!(
            warm_query(&os(&[".", "--slice=src/a.rs:10"])),
            Some((".", Verb::Slice, "src/a.rs:10"))
        );
    }

    fn git(dir: &Path, args: &[&str]) {
        let ok = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "{args:?}");
    }

    #[test]
    fn a_local_filter_driver_or_fsmonitor_runs_one_shot() {
        let d = std::env::temp_dir().join(format!("alean-rwcfg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        git(&d, &["init", "-q"]);
        assert!(!repo_config_speaks(&d));
        git(&d, &["config", "filter.lfs.clean", "cat"]);
        assert!(repo_config_speaks(&d));
        let mut asked = false;
        assert_eq!(
            ask_if_repo_config_allows(&d, Verb::Uses, "f", |_, _, _| {
                asked = true;
                Some("server answer".into())
            }),
            None
        );
        assert!(!asked, "a guarded repository must not start a server");
        git(&d, &["config", "--unset", "filter.lfs.clean"]);
        git(&d, &["config", "core.fsmonitor", "true"]);
        assert!(repo_config_speaks(&d));
        // Not a repository: git fails, so one-shot.
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        assert!(repo_config_speaks(&d.join("missing")));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn uses_answers_with_c_family_sources_fall_back_to_one_shot() {
        let d = std::env::temp_dir().join(format!("alean-rw-c-family-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("src")).unwrap();
        git(&d, &["init", "-q"]);
        std::fs::write(
            d.join("src/aliases.hpp"),
            "#define CALL_TARGET() target()\nusing TargetAlias = decltype(target);\n",
        )
        .unwrap();

        let uses = r#"<uses root="/r/a"/>"#;
        let slice = r#"<slice root="/r/a"/>"#;
        assert!(repo_has_c_family_sources(&d));
        assert_eq!(parity_safe_answer(&d, Verb::Uses, uses, "/r/a", "."), None);
        assert_eq!(
            parity_safe_answer(&d, Verb::Slice, slice, "/r/a", ".").as_deref(),
            Some(r#"<slice root="."/>"#)
        );

        std::fs::remove_file(d.join("src/aliases.hpp")).unwrap();
        assert!(!repo_has_c_family_sources(&d));
        assert_eq!(
            parity_safe_answer(&d, Verb::Uses, uses, "/r/a", ".").as_deref(),
            Some(r#"<uses root="."/>"#)
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_closed_stdout_ends_a_warm_answer_by_sigpipe() {
        // Run in a child so the test process keeps its own disposition.
        if std::env::var_os("ALEAN_SIGPIPE_CHILD").is_some() {
            lean_serve::client::default_sigpipe();
            let mut out = std::io::stdout();
            loop {
                let _ = write_warm_answer(&mut out, "x");
                let _ = out.flush();
            }
        }
        use std::os::unix::process::ExitStatusExt;
        let mut c = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "rw::tests::a_closed_stdout_ends_a_warm_answer_by_sigpipe",
                "--nocapture",
            ])
            .env("ALEAN_SIGPIPE_CHILD", "1")
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        // Wait until the child writes, so the pipe closes while it writes the answer.
        let mut out = c.stdout.take().unwrap();
        let mut seen = Vec::new();
        while !seen.ends_with(b"xx") {
            let mut b = [0u8; 1];
            assert_eq!(std::io::Read::read(&mut out, &mut b).unwrap(), 1);
            seen.push(b[0]);
        }
        drop(out);
        let st = c.wait().unwrap();
        // SIGPIPE is 13 on Linux and macOS.
        assert_eq!(st.signal(), Some(13));
    }

    struct FailingWriter(std::io::ErrorKind);

    impl Write for FailingWriter {
        fn write(&mut self, _buf: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::new(
                self.0,
                "simulated non-signal stdout write error",
            ))
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn non_signal_stdout_errors_keep_the_engine_success_exit() {
        for kind in [std::io::ErrorKind::StorageFull, std::io::ErrorKind::Other] {
            assert_eq!(
                write_warm_answer(&mut FailingWriter(kind), "<uses root=\".\"/>"),
                ExitCode::SUCCESS
            );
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
    fn an_absent_symbol_answer_falls_back_to_one_shot() {
        for missing in [
            r#"<uses schema="ripwire.uses/v1" of="absent" found="0" root="/r/a"/>"#,
            r#"<slice schema="ripwire.slice/v1" sym="absent" found="0" root="/r/a"/>"#,
        ] {
            assert_eq!(restore_root(missing, "/r/a", "."), None);
        }

        let legend = "<!-- found=\"0\" is described here -->\n<uses schema=\"ripwire.uses/v1\" of=\"f\" root=\"/r/a\"/>";
        assert_eq!(
            restore_root(legend, "/r/a", ".").as_deref(),
            Some(
                "<!-- found=\"0\" is described here -->\n<uses schema=\"ripwire.uses/v1\" of=\"f\" root=\".\"/>"
            )
        );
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
