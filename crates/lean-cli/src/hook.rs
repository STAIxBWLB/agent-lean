//! Claude Code hooks: bounded, offline injection of the fixed rules block.

use std::ffi::OsString;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::ValueEnum;
use serde::Serialize;

#[derive(clap::Args)]
pub struct Args {
    #[arg(value_enum)]
    pub event: Event,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "kebab-case")]
pub enum Event {
    SessionStart,
    SubagentStart,
}

impl Event {
    fn hook_name(self) -> &'static str {
        match self {
            Self::SessionStart => "SessionStart",
            Self::SubagentStart => "SubagentStart",
        }
    }
}

/// Parse hook arguments without clap so malformed hook invocations still exit successfully.
pub fn parse_event(args: &[OsString]) -> Option<Event> {
    if args.len() != 1 {
        return None;
    }
    match args[0].to_str()? {
        "session-start" => Some(Event::SessionStart),
        "subagent-start" => Some(Event::SubagentStart),
        _ => None,
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct HookOutput {
    hook_specific_output: HookSpecificOutput,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct HookSpecificOutput {
    hook_event_name: &'static str,
    additional_context: &'static str,
}

pub fn run(event: Event) -> ExitCode {
    let cwd = std::env::current_dir().ok();
    let root = cwd.as_deref().and_then(lean_engine::repo_root);
    let config_dir = std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from);
    let home = std::env::var_os("HOME").map(PathBuf::from);
    if !lean_core::rules::already_present(
        cwd.as_deref(),
        root.as_deref(),
        config_dir.as_deref(),
        home.as_deref(),
    ) {
        write_output(io::stdout().lock(), event);
    }
    ExitCode::SUCCESS
}

fn write_output(mut writer: impl Write, event: Event) {
    let output = HookOutput {
        hook_specific_output: HookSpecificOutput {
            hook_event_name: event.hook_name(),
            additional_context: lean_core::rules::rules_text(),
        },
    };
    if let Ok(bytes) = serde_json::to_vec(&output) {
        let _ = writer.write_all(&bytes);
        let _ = writer.write_all(b"\n");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;

    #[test]
    fn output_uses_the_hook_contract_and_exact_rules_text() {
        let mut bytes = Vec::new();
        write_output(&mut bytes, Event::SubagentStart);
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            value["hookSpecificOutput"]["hookEventName"],
            "SubagentStart"
        );
        assert_eq!(
            value["hookSpecificOutput"]["additionalContext"],
            lean_core::rules::rules_text()
        );
    }

    #[test]
    fn failed_stdout_is_ignored() {
        struct Closed;
        impl Write for Closed {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::ErrorKind::BrokenPipe.into())
            }

            fn flush(&mut self) -> io::Result<()> {
                Err(io::ErrorKind::BrokenPipe.into())
            }
        }
        write_output(Closed, Event::SessionStart);
    }
}
