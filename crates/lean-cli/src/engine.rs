//! `alean engine`: the pinned ripwire engine.

use std::io::Write;
use std::process::ExitCode;

use clap::{Args, Subcommand};
use lean_engine::{Context, EngineStatus, PIN, Reason, Status};

#[derive(Args)]
pub struct EngineArgs {
    #[command(subcommand)]
    command: EngineCommand,
}

#[derive(Subcommand)]
enum EngineCommand {
    /// Report whether a ripwire binary matching the pin was found, and why others were rejected.
    Status {
        /// Print the lean.engine/v1 JSON contract instead of text.
        #[arg(long)]
        json: bool,
    },
}

fn reason(r: Reason) -> &'static str {
    match r {
        Reason::HashMismatch => "hash-mismatch",
        Reason::InsideRepo => "inside-repo",
        Reason::UnsupportedPlatform => "unsupported-platform",
        Reason::NotFound => "not-found",
    }
}

fn text(st: &EngineStatus) -> String {
    let mut out = format!("ripwire {} for {}: ", st.pin.version, st.pin.platform);
    match (st.status, &st.path) {
        (Status::Verified, Some(p)) => out.push_str(&format!("verified at {p}\n")),
        (Status::Unsupported, _) => out.push_str("no release for this platform\n"),
        _ => out.push_str("missing\n"),
    }
    for r in &st.rejected {
        out.push_str(&format!("rejected {}  ({})\n", r.path, reason(r.reason)));
    }
    out
}

pub fn run(args: EngineArgs) -> ExitCode {
    match args.command {
        EngineCommand::Status { json } => {
            let st = lean_engine::resolve(&PIN, &Context::from_env());
            let out = if json {
                let mut s = serde_json::to_string_pretty(&st).expect("status serializes");
                s.push('\n');
                s
            } else {
                text(&st)
            };
            let mut stdout = std::io::stdout().lock();
            if let Err(e) = stdout
                .write_all(out.as_bytes())
                .and_then(|()| stdout.flush())
            {
                if e.kind() != std::io::ErrorKind::BrokenPipe {
                    eprintln!("alean: writing the status failed: {e}");
                }
                return ExitCode::from(3);
            }
            if st.status == Status::Verified {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(3)
            }
        }
    }
}
