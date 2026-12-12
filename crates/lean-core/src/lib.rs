//! Marker ledger: the marked shortcuts of a git work tree, as `lean.debt/v1` data.

pub mod scan;

use std::collections::BTreeMap;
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
    pub totals: Totals,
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
            totals: Totals::default(),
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

fn git(dir: &Path, args: &[&str]) -> std::io::Result<Option<Vec<u8>>> {
    let out = Command::new("git").arg("-C").arg(dir).args(args).output()?;
    Ok(out.status.success().then_some(out.stdout))
}

fn trim_nl(mut v: Vec<u8>) -> Vec<u8> {
    while v.last().is_some_and(|b| *b == b'\n' || *b == b'\r') {
        v.pop();
    }
    v
}

enum FileResult {
    Hits(Vec<scan::Hit>),
    Skip(&'static str),
}

fn scan_file(root: &Path, rel: &[u8], path: &str, word: &str) -> FileResult {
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
    FileResult::Hits(scan::scan_text(&bytes, word, scan::is_code_path(path)))
}

/// Build the ledger for the work tree containing `cwd`.
pub fn debt(cwd: &Path, opts: &Options) -> Ledger {
    let word = opts.marker.as_str();
    let cwd_s = cwd.to_string_lossy().into_owned();
    let top = match git(cwd, &["rev-parse", "--show-toplevel"]) {
        Err(_) => return Ledger::unknown(cwd_s, word, "git-not-found"),
        Ok(None) => return Ledger::unknown(cwd_s, word, "not-a-git-work-tree"),
        Ok(Some(t)) => trim_nl(t),
    };
    if top.is_empty() {
        return Ledger::unknown(cwd_s, word, "not-a-git-work-tree");
    }
    let root = PathBuf::from(OsStr::from_bytes(&top));
    let mut ledger = Ledger::new(root.to_string_lossy().into_owned(), word);
    ledger.head = git(&root, &["rev-parse", "-q", "--verify", "HEAD^{commit}"])
        .ok()
        .flatten()
        .map(|h| String::from_utf8_lossy(&trim_nl(h)).into_owned());
    let Ok(Some(list)) = git(&root, &["ls-files", "-z"]) else {
        return Ledger::unknown(ledger.root, word, "git-ls-files-failed");
    };
    let mut files: Vec<&[u8]> = list.split(|&b| b == 0).filter(|p| !p.is_empty()).collect();
    files.dedup(); // unmerged paths appear once per stage

    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .min(8);
    let chunk = files.len().div_ceil(threads).max(1);
    let results: Vec<(String, FileResult)> = std::thread::scope(|s| {
        let handles: Vec<_> = files
            .chunks(chunk)
            .map(|part| {
                let root = &root;
                s.spawn(move || {
                    part.iter()
                        .filter_map(|rel| {
                            let path = String::from_utf8_lossy(rel).into_owned();
                            match scan_file(root, rel, &path, word) {
                                FileResult::Hits(h) if h.is_empty() => None,
                                r => Some((path, r)),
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

    for (path, result) in results {
        match result {
            FileResult::Skip(reason) => ledger.skipped.push(Skipped {
                path,
                reason: reason.to_string(),
            }),
            FileResult::Hits(hits) => {
                ledger.totals.files += 1;
                for hit in hits {
                    match hit.marker {
                        Some(text) => ledger.markers.push(Marker {
                            path: path.clone(),
                            line: hit.line,
                            issues: scan::issue_refs(&text),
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
    if opts.age && ledger.head.is_some() {
        add_age(&root, &mut ledger.markers);
    }
    ledger
}

/// Fill `age` from `git blame` for every marker whose line it can attribute.
fn add_age(root: &Path, markers: &mut [Marker]) {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut by_path: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, m) in markers.iter().enumerate() {
        by_path.entry(m.path.clone()).or_default().push(i);
    }
    for (path, idxs) in by_path {
        let mut args = vec!["blame".to_string(), "--porcelain".to_string()];
        for &i in &idxs {
            args.push(format!("-L{0},{0}", markers[i].line));
        }
        args.push("--".to_string());
        args.push(path);
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let Ok(Some(out)) = git(root, &refs) else {
            continue;
        };
        let (lines, times) = parse_blame(&String::from_utf8_lossy(&out));
        for &i in &idxs {
            // An uncommitted line has the all-zero id: no commit, so no age.
            if let Some(commit) = lines.get(&markers[i].line)
                && commit.bytes().any(|b| b != b'0')
                && let Some(t) = times.get(commit)
            {
                markers[i].age = Some(Age {
                    commit: commit.clone(),
                    days: now.saturating_sub(*t) / 86_400,
                });
            }
        }
    }
}

type BlameLines = BTreeMap<usize, String>;
type BlameTimes = BTreeMap<String, u64>;

fn parse_blame(out: &str) -> (BlameLines, BlameTimes) {
    let mut lines = BTreeMap::new();
    let mut times = BTreeMap::new();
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
                lines.insert(final_line, current.clone());
            }
        } else if first == "committer-time"
            && let Some(t) = parts.next().and_then(|t| t.parse().ok())
        {
            times.insert(current.clone(), t);
        }
    }
    (lines, times)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blame_parse() {
        let sha = "a".repeat(40);
        let out = format!("{sha} 3 7 1\nauthor x\ncommitter-time 100\n\tline\n{sha} 4 9\n\tl\n");
        let (lines, times) = parse_blame(&out);
        assert_eq!(lines.get(&7), Some(&sha));
        assert_eq!(lines.get(&9), Some(&sha));
        assert_eq!(times.get(&sha), Some(&100));
        let long = "b".repeat(64);
        let (lines, _) = parse_blame(&format!("{long} 1 2 1\ncommitter-time 5\n"));
        assert_eq!(lines.get(&2), Some(&long));
    }
}
