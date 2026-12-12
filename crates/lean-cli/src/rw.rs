//! `alean rw`: run the verified engine with the arguments unchanged.

use std::ffi::OsString;
use std::os::unix::process::CommandExt;
use std::process::ExitCode;

use clap::Args;
use lean_engine::{Context, PIN};

#[derive(Args)]
#[command(disable_help_flag = true)]
pub struct RwArgs {
    /// Arguments passed to ripwire unchanged.
    #[arg(trailing_var_arg = true, allow_hyphen_values = true, num_args = 0..)]
    pub args: Vec<OsString>,
}

/// Run with `args` exactly as given after `rw`; `main` passes them without parsing.
pub fn run(args: Vec<OsString>) -> ExitCode {
    if let Some(flag) = lean_engine::refused_server_mode(&args) {
        eprintln!("alean: rw does not run ripwire's server modes ({flag})");
        return ExitCode::from(2);
    }
    let st = lean_engine::resolve(&PIN, &Context::from_env());
    let Some(mut cmd) = lean_engine::engine_command(&st, &args) else {
        eprintln!(
            "alean: no verified ripwire {} for {}; install it with: alean engine install",
            PIN.version, st.pin.platform
        );
        return ExitCode::from(3);
    };
    // exec replaces this process: output, exit code and signals are the engine's own.
    let err = cmd.exec();
    eprintln!("alean: could not run ripwire: {err}");
    ExitCode::from(3)
}
