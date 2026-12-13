//! The agent rules block and the bounded instruction-file check used by hooks.

use std::fs::{self, OpenOptions};
use std::io::Read;
use std::path::Path;

use std::os::unix::fs::OpenOptionsExt;

/// Maximum size of an instruction file the hook will inspect.
pub const MAX_INSTRUCTION_BYTES: u64 = 1024 * 1024;

const HEADER_LINE: &[u8] = b"## agent-lean rules";

/// The text printed by `alean block` and injected by the Claude hooks.
pub const RULES_TEXT: &str = "## agent-lean rules\n\nBefore writing code, read the code the change touches, then stop at the first step that holds:\n1. Not needed for this request: skip it and say so.\n2. Already in this repository: reuse it. `alean facts callers <symbol>` shows how it is used.\n3. In the standard library, the platform or an installed dependency: use it.\n4. Otherwise write the least code that works, in the fewest files.\n\n- Fix a bug at its cause, in the place every caller goes through.\n- No abstraction, option or dependency the request does not need.\n- Never cut input checks at trust boundaries, data-loss handling, security, accessibility or anything asked for.\n- Mark a deliberate shortcut with a `ponytail:` comment that names its limit and the upgrade path.\n- Leave one runnable check for logic that can break.\n\nSkills: `use` (code facts), `review` (a diff), `audit` (the repository).\n";

/// The exact rules text shared by `alean block` and the hooks.
pub fn rules_text() -> &'static str {
    RULES_TEXT
}

/// Whether bytes contain the marker as a complete text line.
pub fn has_rules_block(bytes: &[u8]) -> bool {
    bytes.split(|b| *b == b'\n').any(|line| {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        line == HEADER_LINE
    })
}

/// Check the current directory, its parents through `repo_root`, and Claude's global files.
/// `repo_root` must be the existing repository-root result from lean-engine; without one only
/// the current directory is checked. This function never returns paths or file content.
pub fn already_present(
    cwd: Option<&Path>,
    repo_root: Option<&Path>,
    claude_config_dir: Option<&Path>,
    home: Option<&Path>,
) -> bool {
    let mut files = Vec::new();
    if let Some(cwd) = cwd {
        let root = repo_root.filter(|root| cwd.starts_with(root));
        for dir in cwd.ancestors() {
            files.push(dir.join("AGENTS.md"));
            files.push(dir.join("CLAUDE.md"));
            if root.is_none_or(|root| dir == root) {
                break;
            }
        }
    }
    if let Some(config) = claude_config_dir {
        files.push(config.join("CLAUDE.md"));
    }
    if let Some(home) = home {
        files.push(home.join(".claude").join("CLAUDE.md"));
    }
    files.iter().any(|path| instruction_file_has_block(path))
}

fn instruction_file_has_block(path: &Path) -> bool {
    let Ok(path_meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if !path_meta.file_type().is_file() || path_meta.len() > MAX_INSTRUCTION_BYTES {
        return false;
    }

    let Ok(mut file) = OpenOptions::new()
        .read(true)
        .custom_flags(O_NONBLOCK)
        .open(path)
    else {
        return false;
    };
    let Ok(opened_meta) = file.metadata() else {
        return false;
    };
    if !opened_meta.is_file() || opened_meta.len() > MAX_INSTRUCTION_BYTES {
        return false;
    }

    let mut bytes = Vec::with_capacity(opened_meta.len() as usize);
    if (&mut file)
        .take(MAX_INSTRUCTION_BYTES)
        .read_to_end(&mut bytes)
        .is_err()
    {
        return false;
    }
    let Ok(final_meta) = file.metadata() else {
        return false;
    };
    if !final_meta.is_file() || final_meta.len() > MAX_INSTRUCTION_BYTES {
        return false;
    }
    has_rules_block(&bytes)
}

// `OpenOptionsExt::custom_flags` needs the platform's O_NONBLOCK constant to avoid FIFO opens.
#[cfg(any(target_os = "linux", target_os = "android"))]
const O_NONBLOCK: i32 = 0o4000;

#[cfg(any(
    target_os = "macos",
    target_os = "ios",
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd",
    target_os = "dragonfly"
))]
const O_NONBLOCK: i32 = 0x0004;

#[cfg(not(any(
    target_os = "linux",
    target_os = "android",
    target_os = "macos",
    target_os = "ios",
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd",
    target_os = "dragonfly"
)))]
const O_NONBLOCK: i32 = 0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_text_fits_the_budget_and_starts_with_the_header() {
        assert!(RULES_TEXT.len() <= 1024);
        assert!(RULES_TEXT.ends_with('\n'));
        assert_eq!(RULES_TEXT.lines().next(), Some("## agent-lean rules"));
        assert_eq!(RULES_TEXT.len(), 878);
    }

    #[test]
    fn marker_must_be_a_complete_line() {
        assert!(has_rules_block(b"before\n## agent-lean rules\nafter\n"));
        assert!(has_rules_block(b"## agent-lean rules\r\n"));
        assert!(!has_rules_block(b"prefix ## agent-lean rules\n"));
        assert!(!has_rules_block(b"## agent-lean rules extra\n"));
    }

    #[test]
    fn outside_a_repository_only_checks_the_current_directory() {
        let base = std::env::temp_dir().join(format!("alean-rules-core-{}", std::process::id()));
        let child = base.join("child");
        fs::create_dir_all(&child).unwrap();
        fs::write(base.join("AGENTS.md"), RULES_TEXT).unwrap();
        assert!(!already_present(Some(&child), None, None, None));
        fs::write(child.join("CLAUDE.md"), RULES_TEXT).unwrap();
        assert!(already_present(Some(&child), None, None, None));
        fs::remove_dir_all(base).unwrap();
    }
}
