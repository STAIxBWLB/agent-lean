//! Read a directory from disk, including untracked test helpers. In a git work tree, git says
//! which files are ignored; those are left out (#95).
use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use crate::facts::{Extensions, count_extension};
use clap::Args;
use lean_code::Lang;
use lean_code::clones::{Detector, Group, Report};
use lean_core::delta::{excludes_path, excludes_query, local_git};
use lean_core::{MAX_FILE_BYTES, git_reason, refusal_note};
use lean_engine::capture::{Limits, Outcome, capture};
use serde_json::json;

#[derive(Args)]
pub struct ClonesArgs {
    /// Directory to scan recursively. Skip symlinks in the tree.
    #[arg(default_value = ".")]
    dir: PathBuf,
    /// Print lean.clones/v1 JSON.
    #[arg(long)]
    json: bool,
    /// Show counts by unsupported extension in JSON or the table.
    #[arg(long)]
    extensions: bool,
    /// Show at most N groups, keeping full totals.
    #[arg(long, value_name = "N", default_value_t = 80)]
    limit: usize,
    /// Skip the first N groups.
    #[arg(long, value_name = "N", default_value_t = 0)]
    offset: usize,
}

#[derive(Default)]
struct Scan {
    files: usize,
    skipped: usize,
    unsupported_language: usize,
    extensions: Option<Extensions>,
    report: Report,
}

impl Scan {
    fn unsupported(&mut self, name: &str) {
        self.unsupported_language += 1;
        count_extension(&mut self.extensions, name);
    }
}

/// Most directory entries walked, or listed files looked at.
const ENTRIES: usize = 200_000;
/// Most bytes read from `git ls-files`.
const LIST_BYTES: usize = 64 * 1024 * 1024;
/// Most bytes kept of what git writes to stderr.
const STDERR_BYTES: usize = 64 * 1024;
/// Variables that would make git answer for another repository than the one around the
/// directory, as a hook inherits them, or read `:(top)` as part of a name.
const GIT_ELSEWHERE: [&str; 8] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_COMMON_DIR",
    "GIT_INDEX_FILE",
    "GIT_LITERAL_PATHSPECS",
    "GIT_GLOB_PATHSPECS",
    "GIT_NOGLOB_PATHSPECS",
    "GIT_ICASE_PATHSPECS",
];

/// Directories never read below the scan root, whether git lists them or not.
fn left_out(name: &OsStr) -> bool {
    matches!(
        name.to_str(),
        Some(".git" | ".worktrees" | "target" | "node_modules" | ".venv" | "__pycache__")
    )
}

/// Every regular file below `root`, relative to it.
fn walk(root: &Path, until: Instant) -> Result<Vec<PathBuf>, String> {
    let mut pending = vec![PathBuf::new()];
    let mut files = Vec::new();
    let mut budget = ENTRIES;
    while let Some(dir) = pending.pop() {
        let entries = fs::read_dir(root.join(&dir)).map_err(|_| "cannot read directory")?;
        for entry in entries {
            if budget == 0 || Instant::now() >= until {
                return Err("truncated".into());
            }
            budget -= 1;
            let entry = entry.map_err(|_| "cannot list directory")?;
            let ty = entry.file_type().map_err(|_| "cannot read file type")?;
            let path = dir.join(entry.file_name());
            if ty.is_dir() {
                if !left_out(&entry.file_name()) {
                    pending.push(path);
                }
            } else if ty.is_file() {
                files.push(path);
            }
        }
    }
    Ok(files)
}

enum Git {
    /// Exit 0: stdout and stderr.
    Done(Vec<u8>, Vec<u8>),
    /// Exit 1 without an error: the answer "no" of `git check-ignore`.
    No,
    /// No git to start, or `root` is in no work tree.
    Outside,
}

/// Whether git says that it found no work tree. A repository it found and cannot use, such as a
/// `.git` file that names a missing directory, is a failure instead.
fn outside(fatal: &str) -> bool {
    fatal.starts_with("fatal: not a git repository (or any")
        || fatal.starts_with("fatal: cannot use bare repository")
        || fatal == "fatal: this operation must be run in a work tree"
}

/// Whether macOS answered in place of git: its `git` only starts the one of the developer tools,
/// and exits 1 without them.
fn stub(message: &str) -> bool {
    message.starts_with("xcrun: error: ") || message.starts_with("xcode-select: ")
}

fn git<S: AsRef<OsStr>>(root: &Path, args: &[S], until: Instant) -> Result<Git, String> {
    let mut cmd = local_git(root);
    // The repository's fsmonitor may be a program: listing files must not start it.
    cmd.args(["-c", "core.fsmonitor=false"]).args(args);
    answer(cmd, until)
}

fn answer(mut cmd: Command, until: Instant) -> Result<Git, String> {
    for name in GIT_ELSEWHERE {
        cmd.env_remove(name);
    }
    cmd.env("GIT_OPTIONAL_LOCKS", "0");
    let limits = Limits {
        time: until.saturating_duration_since(Instant::now()),
        stdout_bytes: LIST_BYTES,
        stderr_bytes: STDERR_BYTES,
    };
    match capture(cmd, limits) {
        Outcome::Exited {
            code: Some(0),
            stdout,
            stderr,
        } => Ok(Git::Done(stdout, stderr)),
        Outcome::Exited { code, stderr, .. } => {
            let fatal = git_reason(&String::from_utf8_lossy(&stderr));
            if code == Some(1) && (fatal.is_empty() || fatal.starts_with("warning: ")) {
                return Ok(Git::No);
            }
            if outside(&fatal) || (code == Some(1) && stub(&fatal)) {
                return Ok(Git::Outside);
            }
            if let Some(note) = refusal_note(&fatal) {
                diag!("alean: {note}");
            }
            Err(match fatal.strip_prefix("fatal: ").unwrap_or(&fatal) {
                "" => "git-failed: no message".into(),
                why => format!("git-failed: {why}"),
            })
        }
        Outcome::Timeout | Outcome::TooLarge => Err("truncated".into()),
        Outcome::SpawnFailed(e) if e == io::ErrorKind::NotFound.to_string() => Ok(Git::Outside),
        Outcome::SpawnFailed(e) => Err(format!("git-failed: cannot start git: {e}")),
    }
}

/// The regular files below `root` that git tracks or does not ignore, relative to it. `None`
/// where the directory is walked: without git, outside a work tree, or if `root` is ignored.
fn listed(root: &Path, until: Instant) -> Result<Option<Vec<PathBuf>>, String> {
    let mut prefix = match git(root, &["rev-parse", "--show-prefix"], until)? {
        Git::Done(out, _) => out,
        Git::Outside => return Ok(None),
        Git::No => return Err("git-failed: no message".into()),
    };
    prefix.pop(); // the newline
    // Of the user's configuration only the ignore file counts, as for `git status`.
    let mut excludes = OsString::from("core.excludesFile=");
    excludes.push(match answer(excludes_query(root), until)? {
        Git::Done(out, _) => excludes_path(&out),
        Git::No => excludes_path(b""), // not set
        Git::Outside => return Ok(None),
    });
    let with_excludes = |args: &[&str]| {
        let mut all = vec![OsString::from("-c"), excludes.clone()];
        all.extend(args.iter().map(OsString::from));
        all
    };
    // The top of a work tree is never ignored. Any other directory is asked for by its path from
    // there: `.` would also match a rule for the contents alone, such as `*` or `/src/*`.
    if let Some(dir) = prefix.strip_suffix(b"/") {
        let path = OsString::from_vec([b":(top)", dir].concat());
        // --no-index: a tracked file in an ignored directory does not change that it is ignored.
        let mut args = with_excludes(&["check-ignore", "-q", "--no-index", "--"]);
        args.push(path);
        match git(root, &args, until)? {
            Git::No => {}
            Git::Done(..) | Git::Outside => return Ok(None),
        }
    }
    let args = with_excludes(&[
        "ls-files",
        "-z",
        "--cached",
        "--others",
        "--exclude-standard",
    ]);
    let list = match git(root, &args, until)? {
        Git::Done(list, warnings) => {
            unread(&warnings, &prefix)?;
            list
        }
        Git::Outside => return Ok(None),
        Git::No => return Err("git-failed: no message".into()),
    };
    let mut files = Vec::new();
    let mut plain = HashMap::new();
    let mut seen = HashSet::new();
    let mut budget = ENTRIES;
    for path in list.split(|b| *b == 0) {
        // A trailing slash marks a repository inside this one that is no submodule.
        if path.is_empty() || path.ends_with(b"/") {
            continue;
        }
        let path = Path::new(OsStr::from_bytes(path));
        let dir = path.parent().unwrap_or(Path::new(""));
        if dir.iter().any(left_out) {
            continue;
        }
        if budget == 0 || Instant::now() >= until {
            return Err("truncated".into());
        }
        budget -= 1;
        // Not read: a link, a submodule, a tracked file that is gone, or one behind a link.
        if plain_dir(root, dir, &mut plain)?
            && let Some(meta) = inspect(&root.join(path))?
            && meta.is_file()
        {
            // Git can track two names that the file system takes for one, as those that differ only
            // in case on macOS. A file with one link has one directory entry, so its inode seen
            // again is such a name.
            // ponytail: a hard-linked file under two spellings is read twice; telling a spelling
            // from a link would need its directory.
            if meta.nlink() == 1 && !seen.insert((meta.dev(), meta.ino())) {
                continue;
            }
            files.push(path.to_owned());
        }
    }
    files.dedup(); // an unmerged path is listed once per stage
    Ok(Some(files))
}

/// Fails if git warned that it could not read a directory or an ignore file: it leaves the
/// entries or the rules out and still exits 0. `prefix` is the scan root as git names it.
fn unread(stderr: &[u8], prefix: &[u8]) -> Result<(), String> {
    if stderr.len() >= STDERR_BYTES {
        return Err("git-failed: too many warnings".into());
    }
    let prefix = String::from_utf8_lossy(prefix);
    for line in String::from_utf8_lossy(stderr).lines() {
        if let Some(rest) = line.strip_prefix("warning: could not open directory '") {
            let dir = rest.rsplit_once("': ").map_or(rest, |(dir, _)| dir);
            let below = dir.strip_prefix(&*prefix).unwrap_or(dir);
            // The walk does not open these either.
            if !Path::new(below).iter().any(left_out) {
                return Err("cannot read directory".into());
            }
        } else if let Some(why) = line.strip_prefix("warning: unable to access ")
            // Git does not follow a linked .gitignore, by design.
            && !why.ends_with(": Too many levels of symbolic links")
        {
            return Err(format!("git-failed: unable to access {why}"));
        }
    }
    Ok(())
}

/// The metadata of an entry itself, a link not followed. `None`: there is none.
fn inspect(path: &Path) -> Result<Option<fs::Metadata>, String> {
    match path.symlink_metadata() {
        Ok(m) => Ok(Some(m)),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(None)
        }
        Err(_) => Err("cannot inspect source".into()),
    }
}

/// Whether every part of `dir` below `root` is a directory and no link.
fn plain_dir(root: &Path, dir: &Path, seen: &mut HashMap<PathBuf, bool>) -> Result<bool, String> {
    if dir.as_os_str().is_empty() {
        return Ok(true);
    }
    if let Some(&known) = seen.get(dir) {
        return Ok(known);
    }
    let plain = plain_dir(root, dir.parent().unwrap_or(Path::new("")), seen)?
        && inspect(&root.join(dir))?.is_some_and(|m| m.is_dir());
    seen.insert(dir.to_owned(), plain);
    Ok(plain)
}

type Parsed = (Detector, Result<(), &'static str>);

enum ReadError {
    Skipped,
    Unsupported,
    Failed(&'static str),
}

fn read_file(root: &Path, name: &str, lang: Lang, until: Instant) -> Result<Parsed, ReadError> {
    let path = root.join(name);
    let meta = path
        .symlink_metadata()
        .map_err(|_| ReadError::Failed("cannot inspect source"))?;
    if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
        return Err(ReadError::Skipped);
    }
    let src = match fs::read_to_string(path) {
        Ok(s) if !s.contains(char::from(0)) => s,
        Err(e) if e.kind() != io::ErrorKind::InvalidData => {
            return Err(ReadError::Failed("cannot read source"));
        }
        _ => return Err(ReadError::Skipped),
    };
    if !lang.accepts(name, &src) {
        return Err(ReadError::Unsupported);
    }
    let mut file = Detector::default();
    // The prefix may hit a cumulative limit before this file's own error.
    let status = file.add(name, lang, &src, until);
    Ok((file, status))
}

fn scan(root: &Path, extensions: bool) -> Result<Scan, String> {
    let until = Instant::now() + Duration::from_secs(30);
    let root: PathBuf = root.components().collect();
    if !root.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err("expected a readable directory".into());
    }
    let files = match listed(&root, until)? {
        Some(files) => files,
        None => walk(&root, until)?,
    };
    let mut sources = Vec::new();
    let mut scan = Scan {
        extensions: extensions.then(Extensions::new),
        ..Scan::default()
    };
    for path in files {
        let Some(name) = path.to_str() else {
            scan.skipped += 1;
            continue;
        };
        if let Some(lang) = Lang::candidate(name) {
            sources.push((name.to_owned(), lang));
        } else {
            scan.unsupported(name);
        }
    }
    sources.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    scan_sources(scan, &sources, until, |name, lang| {
        read_file(&root, name, lang, until)
    })
}

fn scan_sources(
    mut scan: Scan,
    sources: &[(String, Lang)],
    until: Instant,
    read: impl Fn(&str, Lang) -> Result<Parsed, ReadError> + Sync,
) -> Result<Scan, String> {
    let mut detector = Detector::default();
    // Bound read-ahead and commit errors and token numbers in path order.
    for batch in sources.chunks(64) {
        // each discards its output on timeout. Keep completed results so a
        // later timeout cannot hide a failure in the ordered prefix.
        let files: Vec<_> = batch
            .iter()
            .map(|source| (source, OnceLock::new()))
            .collect();
        let completed = crate::facts::each(&files, until, |((name, lang), slot)| {
            let _ = slot.get_or_init(|| read(name, *lang));
            None::<()>
        });
        for ((name, _), slot) in files {
            let (file, status) = match slot.into_inner().ok_or("truncated")? {
                Ok(parsed) => parsed,
                Err(ReadError::Skipped) => {
                    scan.skipped += 1;
                    continue;
                }
                Err(ReadError::Unsupported) => {
                    scan.unsupported(name);
                    continue;
                }
                Err(ReadError::Failed(reason)) => return Err(reason.into()),
            };
            detector.merge(file)?;
            status?;
            scan.files += 1;
        }
        completed?;
    }
    scan.report = detector.finish(until)?;
    Ok(scan)
}

const KIND: &str = "lean.clones";

fn printable(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_control() {
            out.extend(c.escape_default());
        } else {
            out.push(c);
        }
    }
    out
}

fn escape(text: &str) -> String {
    printable(text)
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn group_json(r: &Report, g: &Group) -> serde_json::Value {
    let members: Vec<_> = g
        .members
        .iter()
        .map(|&id| {
            let m = &r.members[id];
            json!({"path":m.path,"name":m.name,"line":m.line,"end_line":m.end_line})
        })
        .collect();
    json!({"type": if g.similarity.is_some() {3} else {2}, "gid":g.gid,
        "tokens":g.tokens, "similarity":g.similarity, "members":members})
}

fn render(out: &mut impl Write, args: &ClonesArgs, xml: bool, scan: &Scan) -> io::Result<()> {
    let r = &scan.report;
    let total = r.groups.len();
    let start = args.offset.min(total);
    let limit = if args.limit == 0 { 80 } else { args.limit };
    let end = start.saturating_add(limit).min(total);
    let page = &r.groups[start..end];
    let exact = r.groups.partition_point(|g| g.similarity.is_none());
    let near = total - exact;
    let pct = (1000.0 * r.dup_loc as f64 / r.total_loc.max(1) as f64).round() / 10.0;
    let capped = page.len() != total;
    let root = args.dir.to_string_lossy();
    if args.json {
        let groups: Vec<_> = page.iter().map(|g| group_json(r, g)).collect();
        let mut answer = json!({
            "kind":KIND,"v":1,"status":"known","floor":true,"root":root,
            "files":scan.files,"skipped":scan.skipped,
            "unsupported_language":scan.unsupported_language,"total_loc":r.total_loc,
            "dup_loc":r.dup_loc,"dup_pct":pct,"type2":exact,"type3":near,
            "type3_candidates":r.type3_candidates,"type3_compared":r.type3_compared,
            "type3_capped":r.type3_capped,"clone_groups":r.clusters,
            "total":total,"shown":page.len(),"capped":capped,"offset":start,
            "limit":limit,"has_more":end<total,"next_offset":end,"groups":groups
        });
        if let Some(counts) = &scan.extensions {
            answer["unsupported_extensions"] = json!(counts);
        }
        return writeln!(out, "{answer}");
    }
    if xml {
        writeln!(
            out,
            r#"<clones schema="{KIND}/v1" root="{}" groups="{exact}" type3="{near}" type3_capped="{}" clone_groups="{}" dup_loc="{}" total_loc="{}" dup_pct="{pct:.1}" total="{total}" shown="{}" capped="{}" offset="{start}" limit="{}" has_more="{}" next_offset="{end}" files="{}" skipped="{}" floor="1">"#,
            escape(&root),
            u8::from(r.type3_capped),
            r.clusters,
            r.dup_loc,
            r.total_loc,
            page.len(),
            u8::from(capped),
            limit,
            u8::from(end < total),
            scan.files,
            scan.skipped
        )?;
    }
    for g in page {
        let ty = if g.similarity.is_some() { 3 } else { 2 };
        if xml {
            write!(
                out,
                r#"<group type="{ty}" gid="{}" tokens="{}" n="{}""#,
                g.gid,
                g.tokens,
                g.members.len()
            )?;
            if let Some(score) = g.similarity {
                write!(out, r#" similarity="{score:.2}""#)?;
            }
            write!(out, ">")?;
        } else {
            write!(out, "Type {ty}  {} tokens", g.tokens)?;
            if let Some(score) = g.similarity {
                write!(out, "  {score:.0}% similar", score = score * 100.0)?;
            }
            writeln!(out)?;
        }
        for &id in &g.members {
            let m = &r.members[id];
            if xml {
                write!(
                    out,
                    r#"<f n="{}" p="{}:{}"/>"#,
                    escape(&m.name),
                    escape(&m.path),
                    m.line
                )?;
            } else {
                writeln!(
                    out,
                    "  {}:{}  {}",
                    printable(&m.path),
                    m.line,
                    printable(&m.name)
                )?;
            }
        }
        if xml {
            writeln!(out, "</group>")?;
        }
    }
    if xml {
        writeln!(out, "</clones>")
    } else {
        write!(
            out,
            "{} of {total} groups ({exact} exact, {near} near), {} of {} lines duplicated ({pct:.1}%), {} files, {} skipped",
            page.len(),
            r.dup_loc,
            r.total_loc,
            scan.files,
            scan.skipped
        )?;
        if scan.unsupported_language > 0 {
            write!(
                out,
                ", {} outside supported languages",
                scan.unsupported_language
            )?;
        }
        writeln!(out)?;
        if let Some(counts) = &scan.extensions {
            for (extension, count) in counts {
                writeln!(
                    out,
                    "  {} outside supported languages: {count}",
                    printable(extension)
                )?;
            }
        }
        if r.type3_capped {
            writeln!(
                out,
                "Near matches: compared {} of {} functions. Scan a smaller directory for more pairs.",
                r.type3_compared, r.type3_candidates
            )?;
        }
        Ok(())
    }
}

pub fn run(args: ClonesArgs, xml: bool) -> ExitCode {
    let mut out = io::stdout().lock();
    match scan(&args.dir, args.extensions) {
        Ok(scan) => match render(&mut out, &args, xml, &scan).and_then(|()| out.flush()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::from(3),
        },
        Err(reason) => {
            if args.json {
                let _ = writeln!(
                    out,
                    "{}",
                    json!({"kind":KIND,"v":1,"status":"unknown","reason":reason,
                        "root":args.dir.to_string_lossy()})
                );
            }
            let next = if reason.starts_with("git-failed") {
                "Check the repository with git status"
            } else {
                "Check the directory or narrow the scan"
            };
            diag!("alean: {}. {next}.", printable(&reason));
            ExitCode::from(3)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_later_deadline_does_not_mask_the_first_error() {
        let paths = [("a.py".into(), Lang::Python), ("b.rs".into(), Lang::Rust)];
        for first in [Some("cannot read source"), None] {
            let until = Instant::now() + Duration::from_millis(250);
            let result = scan_sources(Scan::default(), &paths, until, |name, _| {
                if name == "a.py" {
                    return Err(first.map_or(ReadError::Skipped, ReadError::Failed));
                }
                std::thread::sleep(until.saturating_duration_since(Instant::now()));
                Err(ReadError::Failed("truncated"))
            });
            assert_eq!(result.err().as_deref(), Some(first.unwrap_or("truncated")));
        }
    }

    #[test]
    fn the_deadline_covers_the_git_call() {
        // Never a walk instead: that answer would hold the ignored files.
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        assert_eq!(listed(root, Instant::now()), Err("truncated".into()));
    }

    #[test]
    fn only_a_missing_work_tree_is_outside() {
        for fatal in [
            "fatal: not a git repository (or any of the parent directories): .git",
            "fatal: not a git repository (or any parent up to mount point /mnt)",
            "fatal: cannot use bare repository '/r.git' (safe.bareRepository is 'explicit')",
            "fatal: this operation must be run in a work tree",
        ] {
            assert!(outside(fatal), "{fatal}");
        }
        for fatal in [
            "",
            "fatal: not a git repository: /gone/worktrees/x",
            "fatal: detected dubious ownership in repository at '/r'",
            "fatal: index file corrupt",
        ] {
            assert!(!outside(fatal), "{fatal}");
        }
    }
}
