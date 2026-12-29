//! Marker ledger: the marked shortcuts of a git work tree, as `lean.debt/v1` data.

pub mod delta;
pub mod rules;
pub mod scan;

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

/// Files larger than this are skipped.
pub const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;
/// Bytes inspected for a NUL to decide a file is binary (git's own heuristic).
const BINARY_PROBE: usize = 8000;

/// What to scan for.
#[derive(Debug, Clone)]
pub struct Options {
    pub marker: String,
    pub age: bool,
    pub comments: Option<scan::CommentReader>,
}

/// Paths with line-rule markers for which comment filtering was unavailable.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Comments {
    pub unsupported_files: BTreeSet<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Known,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Age {
    pub commit: String,
    pub days: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Marker {
    pub path: String,
    pub line: usize,
    pub text: String,
    pub issues: Vec<String>,
    pub empty: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub age: Option<Age>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Mention {
    pub path: String,
    pub line: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Skipped {
    pub path: String,
    pub reason: String,
}

/// A marker `--age` could not date, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AgeUnknown {
    pub path: String,
    pub line: usize,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Totals {
    pub markers: usize,
    pub mentions: usize,
    pub empty: usize,
    /// Files with at least one marker or mention.
    pub files: usize,
}

/// The `lean.debt/v1` contract.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Ledger {
    pub v: u32,
    pub kind: &'static str,
    pub status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub root: String,
    pub head: Option<String>,
    pub marker: String,
    pub markers: Vec<Marker>,
    pub mentions: Vec<Mention>,
    pub skipped: Vec<Skipped>,
    /// With `--age`: markers without an age, with the reason. Absent otherwise.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub age_unknown: Vec<AgeUnknown>,
    pub totals: Totals,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comments: Option<Comments>,
    /// Extra lines from git (for example the remedy it suggests), for stderr. Not in the contract.
    #[serde(skip)]
    pub notes: Vec<String>,
}

impl Ledger {
    fn new(root: String, marker: &str) -> Self {
        Ledger {
            v: 1,
            kind: "lean.debt",
            status: Status::Known,
            reason: None,
            root,
            head: None,
            marker: marker.to_string(),
            markers: Vec::new(),
            mentions: Vec::new(),
            skipped: Vec::new(),
            age_unknown: Vec::new(),
            notes: Vec::new(),
            totals: Totals::default(),
            comments: None,
        }
    }

    /// Unknown because git failed: git's reason line, its other lines kept as notes.
    fn git_failed(root: String, marker: &str, stderr: &str) -> Self {
        Ledger {
            notes: git_notes(stderr),
            ..Ledger::unknown(root, marker, &format!("git-failed: {}", git_reason(stderr)))
        }
    }

    fn unknown(root: String, marker: &str, reason: &str) -> Self {
        Ledger {
            status: Status::Unknown,
            reason: Some(reason.to_string()),
            ..Ledger::new(root, marker)
        }
    }
}

/// Run git without the user's configuration; `Err(stderr)` when it exits non-zero.
pub(crate) fn git_full<S: AsRef<OsStr>>(
    dir: &Path,
    args: &[S],
) -> std::io::Result<Result<Vec<u8>, String>> {
    // Untranslated messages, so the not-a-repository check does not depend on the locale.
    let mut c = Command::new("git");
    let out = delta::without_user_config(&mut c)
        .env("LC_ALL", "C")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()?;
    Ok(if out.status.success() {
        Ok(out.stdout)
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    })
}

/// git's reason line: the `fatal:` (or `error:`) line, else the first non-empty line.
pub fn git_reason(stderr: &str) -> String {
    let lines = || stderr.lines().map(str::trim).filter(|l| !l.is_empty());
    lines()
        .find(|l| l.starts_with("fatal:"))
        .or_else(|| lines().find(|l| l.starts_with("error:")))
        .or_else(|| lines().next())
        .unwrap_or("")
        .to_string()
}

/// Whether git failed for want of a work tree, by the start of its first fatal line, so a quoted
/// argument with the same words is not taken for it (#71). git checks for the repository before
/// it reads an argument, so this is its first fatal line.
pub fn not_a_work_tree(stderr: &str) -> bool {
    git_reason(stderr).strip_prefix("fatal: ").is_some_and(|f| {
        f.starts_with("not a git repository") || f == "this operation must be run in a work tree"
    })
}

/// What to do about a repository owned by another user.
pub const OWNER_NOTE: &str = "alean reads no safe.directory entry of git's configuration: list \
the repository in ALEAN_SAFE_DIRECTORY (git 2.38 or later), run alean as its owner, or use a \
clone of your own";

/// What to do about a bare repository found by discovery.
pub const BARE_NOTE: &str = "alean opens a bare repository only when named, whatever \
safe.bareRepository says: run it in the work tree, or give that to facts --root";

/// alean's own remedy for git's refusal in `reason`, where git's (a configuration change) does
/// not reach alean.
pub fn refusal_note(reason: &str) -> Option<&'static str> {
    let fatal = reason.strip_prefix("fatal: ")?;
    if fatal.starts_with("detected dubious ownership") || fatal.starts_with("unsafe repository") {
        Some(OWNER_NOTE)
    } else if fatal.starts_with("cannot use bare repository") {
        Some(BARE_NOTE)
    } else {
        None
    }
}

/// git's other lines, such as the remedy it suggests, or alean's own (see [`refusal_note`]).
pub(crate) fn git_notes(stderr: &str) -> Vec<String> {
    let reason = git_reason(stderr);
    if let Some(note) = refusal_note(&reason) {
        return vec![note.to_string()];
    }
    stderr
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && *l != reason)
        .map(str::to_string)
        .collect()
}

fn trim_nl(mut v: Vec<u8>) -> Vec<u8> {
    // Git adds one LF. Any preceding CR or LF belongs to the value.
    if v.last() == Some(&b'\n') {
        v.pop();
    }
    v
}

enum FileResult {
    Hits(Vec<scan::Hit>, bool),
    Skip(&'static str),
}

fn scan_file(root: &Path, rel: &[u8], path: &str, opts: &Options) -> FileResult {
    let full = root.join(OsStr::from_bytes(rel));
    let meta = match std::fs::symlink_metadata(&full) {
        Ok(m) => m,
        Err(_) => return FileResult::Skip("missing"),
    };
    if meta.file_type().is_symlink() {
        return FileResult::Skip("symlink");
    }
    if meta.is_dir() {
        return FileResult::Skip("submodule");
    }
    if meta.len() > MAX_FILE_BYTES {
        return FileResult::Skip("too-large");
    }
    let bytes = match std::fs::read(&full) {
        Ok(b) => b,
        Err(_) => return FileResult::Skip("unreadable"),
    };
    if bytes[..bytes.len().min(BINARY_PROBE)].contains(&0) {
        return FileResult::Skip("binary");
    }
    let (hits, fallback) = scan::scan_path(&bytes, &opts.marker, path, opts.comments);
    FileResult::Hits(hits, fallback)
}

/// The reason for a git that could not be started: `git-not-found` when there is none, else
/// the system's error, such as an environment too large for it (#70).
pub fn spawn_failure(e: &std::io::Error) -> String {
    if e.kind() == std::io::ErrorKind::NotFound {
        "git-not-found".into()
    } else {
        format!("git-failed: cannot start git: {e}")
    }
}

/// Build the ledger for the work tree containing `cwd`.
pub fn debt(cwd: &Path, opts: &Options) -> Ledger {
    let mut ledger = read_ledger(cwd, opts);
    if opts.comments.is_some() {
        ledger.comments.get_or_insert_with(Comments::default);
    }
    ledger
}

fn read_ledger(cwd: &Path, opts: &Options) -> Ledger {
    let word = opts.marker.as_str();
    let cwd_s = cwd.to_string_lossy().into_owned();
    let top = match git_full(cwd, &["rev-parse", "--show-toplevel"]) {
        Err(e) => return Ledger::unknown(cwd_s, word, &spawn_failure(&e)),
        Ok(Err(e)) if not_a_work_tree(&e) => {
            return Ledger::unknown(cwd_s, word, "not-a-git-work-tree");
        }
        // Any other failure (dubious ownership, a broken config) is stated with git's message.
        Ok(Err(e)) => return Ledger::git_failed(cwd_s, word, &e),
        Ok(Ok(t)) => trim_nl(t),
    };
    if top.is_empty() {
        return Ledger::unknown(cwd_s, word, "not-a-git-work-tree");
    }
    let root = PathBuf::from(OsStr::from_bytes(&top));
    let mut ledger = Ledger::new(root.to_string_lossy().into_owned(), word);
    ledger.head = match git_full(&root, &["rev-parse", "--verify", "HEAD^{commit}"]) {
        Ok(Ok(h)) => Some(String::from_utf8_lossy(&trim_nl(h)).into_owned()),
        // Only an unborn branch has no commits; any other failure is stated, never guessed.
        Ok(Err(e)) => match unborn(&root) {
            Ok(true) => None,
            Ok(false) => return Ledger::git_failed(ledger.root, word, &e),
            Err(io) => return Ledger::unknown(ledger.root, word, &spawn_failure(&io)),
        },
        Err(e) => return Ledger::unknown(ledger.root, word, &spawn_failure(&e)),
    };
    let list = match git_full(&root, &["ls-files", "-z"]) {
        Ok(Ok(list)) => list,
        Ok(Err(e)) => return Ledger::git_failed(ledger.root, word, &e),
        Err(e) => return Ledger::unknown(ledger.root, word, &spawn_failure(&e)),
    };
    let mut files: Vec<&[u8]> = list.split(|&b| b == 0).filter(|p| !p.is_empty()).collect();
    files.dedup(); // unmerged paths appear once per stage

    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .min(8);
    let chunk = files.len().div_ceil(threads).max(1);
    let results: Vec<(String, &[u8], FileResult)> = std::thread::scope(|s| {
        let handles: Vec<_> = files
            .chunks(chunk)
            .map(|part| {
                let root = &root;
                s.spawn(move || {
                    part.iter()
                        .filter_map(|rel| {
                            let path = String::from_utf8_lossy(rel).into_owned();
                            match scan_file(root, rel, &path, opts) {
                                FileResult::Hits(h, _) if h.is_empty() => None,
                                r => Some((path, *rel, r)),
                            }
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().expect("scan thread panicked"))
            .collect()
    });

    let mut raw: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    for (path, rel, result) in results {
        match result {
            FileResult::Skip(reason) => ledger.skipped.push(Skipped {
                path,
                reason: reason.to_string(),
            }),
            FileResult::Hits(hits, fallback) => {
                if fallback && hits.iter().any(|h| h.marker.is_some()) {
                    ledger
                        .comments
                        .get_or_insert_with(Comments::default)
                        .unsupported_files
                        .insert(path.clone());
                }
                ledger.totals.files += 1;
                raw.insert(path.clone(), rel.to_vec());
                for hit in hits {
                    match hit.marker {
                        Some(text) => ledger.markers.push(Marker {
                            path: path.clone(),
                            line: hit.line,
                            issues: hit.issues,
                            empty: text.is_empty(),
                            text,
                            age: None,
                        }),
                        None => ledger.mentions.push(Mention {
                            path: path.clone(),
                            line: hit.line,
                        }),
                    }
                }
            }
        }
    }
    ledger
        .markers
        .sort_by(|a, b| (&a.path, a.line).cmp(&(&b.path, b.line)));
    ledger
        .mentions
        .sort_by(|a, b| (&a.path, a.line).cmp(&(&b.path, b.line)));
    ledger.skipped.sort_by(|a, b| a.path.cmp(&b.path));
    ledger.totals.markers = ledger.markers.len();
    ledger.totals.mentions = ledger.mentions.len();
    ledger.totals.empty = ledger.markers.iter().filter(|m| m.empty).count();
    if opts.age {
        ledger.age_unknown = add_age(&root, &raw, &mut ledger.markers, ledger.head.is_some());
    }
    ledger
}

/// HEAD names a branch whose ref does not exist yet: a repository without commits.
fn unborn(root: &Path) -> std::io::Result<bool> {
    let Ok(name) = git_full(root, &["symbolic-ref", "-q", "HEAD"])? else {
        return Ok(false);
    };
    let name = String::from_utf8_lossy(&trim_nl(name)).into_owned();
    // for-each-ref matches by prefix (`refs/heads/a` also lists `refs/heads/a/b`), so look
    // for the exact name: the branch is unborn only when no line names it.
    let refs = git_full(root, &["for-each-ref", "--format=%(refname)", &name])?;
    Ok(refs.is_ok_and(|out| !String::from_utf8_lossy(&out).lines().any(|l| l == name)))
}

/// Fill `age` from `git blame` and return the markers it could not date, with the reason.
fn add_age(
    root: &Path,
    raw: &BTreeMap<String, Vec<u8>>,
    markers: &mut [Marker],
    has_head: bool,
) -> Vec<AgeUnknown> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // blame marks a root commit as boundary too; only a shallow clone's boundary is a guess.
    let shallow = if !has_head || markers.is_empty() {
        Ok(false)
    } else {
        match git_full(root, &["rev-parse", "--is-shallow-repository"]) {
            Ok(Ok(o)) => Ok(o.starts_with(b"true")),
            Ok(Err(e)) => Err(format!("git-failed: {}", git_reason(&e))),
            Err(e) => Err(spawn_failure(&e)),
        }
    };
    let mut unknown = Vec::new();
    let mut by_path: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, m) in markers.iter().enumerate() {
        by_path.entry(m.path.clone()).or_default().push(i);
    }
    for (path, idxs) in by_path {
        let lines_of: Vec<usize> = idxs.iter().map(|&i| markers[i].line).collect();
        let mut miss = |line: usize, reason: String| {
            unknown.push(AgeUnknown {
                path: path.clone(),
                line,
                reason,
            })
        };
        if !has_head {
            lines_of.iter().for_each(|&l| miss(l, "no-commits".into()));
            continue;
        }
        let shallow = match &shallow {
            Ok(s) => *s,
            Err(e) => {
                lines_of.iter().for_each(|&l| miss(l, e.clone()));
                continue;
            }
        };
        // showRoot=true would drop the boundary line that marks a shallow clone's edge.
        let mut args: Vec<std::ffi::OsString> = vec![
            "-c".into(),
            "blame.showRoot=false".into(),
            "blame".into(),
            "--porcelain".into(),
        ];
        for &i in &idxs {
            args.push(format!("-L{0},{0}", markers[i].line).into());
        }
        args.push("--".into());
        args.push(OsStr::from_bytes(&raw[&path]).to_os_string());
        let out = match git_full(root, &args) {
            Ok(Ok(out)) => out,
            failed => {
                let e = match failed {
                    Ok(Err(msg)) => format!("blame-failed: {}", git_reason(&msg)),
                    Err(io) => spawn_failure(&io),
                    Ok(Ok(_)) => unreachable!(),
                };
                lines_of.iter().for_each(|&l| miss(l, e.clone()));
                continue;
            }
        };
        let blame = parse_blame(&String::from_utf8_lossy(&out));
        for &i in &idxs {
            let Some(commit) = blame.lines.get(&markers[i].line) else {
                miss(markers[i].line, "not-attributed".into());
                continue;
            };
            if commit.bytes().all(|b| b == b'0') {
                miss(markers[i].line, "uncommitted".into());
            } else if shallow && blame.boundary.contains(commit) {
                // In a shallow clone the boundary commit is not where the line began.
                miss(markers[i].line, "shallow-boundary".into());
            } else if let Some(t) = blame.times.get(commit) {
                markers[i].age = Some(Age {
                    commit: commit.clone(),
                    days: now.saturating_sub(*t) / 86_400,
                });
            } else {
                miss(markers[i].line, "not-attributed".into());
            }
        }
    }
    unknown
}

#[derive(Default)]
struct Blame {
    lines: BTreeMap<usize, String>,
    times: BTreeMap<String, u64>,
    boundary: std::collections::BTreeSet<String>,
}

fn parse_blame(out: &str) -> Blame {
    let mut b = Blame::default();
    let mut current = String::new();
    for l in out.lines() {
        if l.starts_with('\t') {
            continue;
        }
        let mut parts = l.split(' ');
        let first = parts.next().unwrap_or("");
        // 40 digits for SHA-1 repositories, 64 for SHA-256.
        if matches!(first.len(), 40 | 64) && first.bytes().all(|b| b.is_ascii_hexdigit()) {
            current = first.to_string();
            if let Some(final_line) = parts.nth(1).and_then(|n| n.parse().ok()) {
                b.lines.insert(final_line, current.clone());
            }
        } else if first == "boundary" {
            b.boundary.insert(current.clone());
        } else if first == "committer-time"
            && let Some(t) = parts.next().and_then(|t| t.parse().ok())
        {
            b.times.insert(current.clone(), t);
        }
    }
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_git_that_cannot_start_for_another_reason_is_not_missing() {
        let missing = std::io::Error::from(std::io::ErrorKind::NotFound);
        assert_eq!(spawn_failure(&missing), "git-not-found");
        // E2BIG: an environment too large for the system (#70).
        let large = std::io::Error::from_raw_os_error(7);
        let r = spawn_failure(&large);
        assert!(r.starts_with("git-failed: cannot start git: "), "{r}");
    }

    #[test]
    fn a_refusal_note_for_git_refusals_only() {
        let owner = "fatal: detected dubious ownership in repository at '/r'";
        assert_eq!(refusal_note(owner), Some(OWNER_NOTE));
        let old = "fatal: unsafe repository ('/r' is owned by someone else)";
        assert_eq!(refusal_note(old), Some(OWNER_NOTE));
        let bare = "fatal: cannot use bare repository '/r' (safe.bareRepository is 'explicit')";
        assert_eq!(refusal_note(bare), Some(BARE_NOTE));
        // A revision that quotes the words is no refusal.
        let search = "fatal: ambiguous argument 'HEAD^{/fix dubious ownership}': unknown revision";
        assert_eq!(refusal_note(search), None);
    }

    #[test]
    fn a_failure_is_named_by_the_start_of_the_fatal_line() {
        assert!(not_a_work_tree(
            "fatal: not a git repository (or any of the parent directories): .git"
        ));
        assert!(not_a_work_tree(
            "fatal: this operation must be run in a work tree"
        ));
        // A quoted argument with the same words, on a later line.
        let search = "fatal: bad revision 'HEAD^{/fix\n\nfatal: not a git repository}'";
        assert!(!not_a_work_tree(search));
        let owner = "fatal: detected dubious ownership in repository at '/r/not a git repository'";
        assert!(!not_a_work_tree(owner));
    }

    #[test]
    fn git_reason_takes_the_fatal_line() {
        let e = "warning: x\nfatal: detected dubious ownership in repository at '/r'\nTo add an exception for this directory, call:\n\n\tgit config --global --add safe.directory /r";
        assert_eq!(
            git_reason(e),
            "fatal: detected dubious ownership in repository at '/r'"
        );
        let notes = git_notes(e);
        assert!(
            notes.iter().any(|l| l.contains("safe.directory")),
            "{notes:?}"
        );
        assert!(!notes.iter().any(|l| l.starts_with("fatal:")));
    }

    #[test]
    fn blame_parse() {
        let sha = "a".repeat(40);
        let out = format!("{sha} 3 7 1\nauthor x\ncommitter-time 100\n\tline\n{sha} 4 9\n\tl\n");
        let b = parse_blame(&out);
        assert_eq!(b.lines.get(&7), Some(&sha));
        assert_eq!(b.lines.get(&9), Some(&sha));
        assert_eq!(b.times.get(&sha), Some(&100));
        assert!(b.boundary.is_empty());
        let long = "b".repeat(64);
        let b = parse_blame(&format!("{long} 1 2 1\ncommitter-time 5\nboundary\n"));
        assert_eq!(b.lines.get(&2), Some(&long));
        assert!(b.boundary.contains(&long));
    }
}
