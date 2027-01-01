//! `alean facts`: definitions and calls read from the source itself, always as `lean.facts/v1`
//! JSON. Edges are found by name, so every count is a lower bound.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ffi::OsStr;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use clap::{Args, Subcommand};
use lean_code::{Binding, Def, FILE_SCOPE, File, Lang, Unread, read};
use lean_core::delta::{GitError, Isolated, is_blob_mode, is_object_id, local_git, read_blobs};
use lean_core::{MAX_FILE_BYTES, git_reason, not_a_work_tree, refusal_note};
use serde::Serialize;

/// After this the answer is `truncated`.
const LIMIT: Duration = Duration::from_secs(30);
const THREADS: usize = 8;
/// `callees` leaves out the ambiguous rows of a called name that has more of them than this.
const AMBIGUOUS_ROWS: usize = 5;
/// `callers --calls` gives this many call lines of one row.
const CALL_LINES: usize = 20;

#[derive(Args)]
pub struct FactsArgs {
    /// The repository; the current directory by default.
    #[arg(long, global = true, value_name = "DIR")]
    root: Option<PathBuf>,
    /// Describe this commit instead of the files on disk.
    #[arg(long, global = true, value_name = "COMMIT", value_parser = check_value, allow_hyphen_values = true)]
    rev: Option<String>,
    /// Break down unsupported files by extension and include skipped counts.
    #[arg(long, global = true)]
    extensions: bool,
    #[command(subcommand)]
    verb: Verb,
}

#[derive(Subcommand)]
enum Verb {
    /// The definitions enclosing one line, outermost first.
    At {
        #[arg(value_name = "FILE:LINE", value_parser = parse_at, allow_hyphen_values = true)]
        at: Query,
    },
    /// The direct callers of a symbol.
    Callers {
        #[arg(value_name = "SYMBOL", value_parser = check_value, allow_hyphen_values = true)]
        symbol: String,
        /// Only definitions in this repository-relative file. Callers can be anywhere.
        #[arg(long = "in", value_name = "FILE", value_parser = parse_file, allow_hyphen_values = true)]
        file: Option<String>,
        /// Maximum ambiguous rows. Zero keeps only unambiguous callers.
        #[arg(long, value_name = "N", default_value_t = 100, conflicts_with = "all")]
        limit: usize,
        /// Include every ambiguous caller, and every line with --calls.
        #[arg(long)]
        all: bool,
        /// Add the lines of the calls to each row, at most 20, and the counts of files not read.
        #[arg(long)]
        calls: bool,
    },
    /// What a symbol calls directly.
    Callees {
        #[arg(value_name = "SYMBOL", value_parser = check_value, allow_hyphen_values = true)]
        symbol: String,
        /// Only the definitions of SYMBOL in this file, relative to the top directory.
        #[arg(long = "in", value_name = "FILE", value_parser = parse_file, allow_hyphen_values = true)]
        file: Option<String>,
        /// Every row, also for a called name that many definitions share.
        #[arg(long)]
        all: bool,
    },
    /// The symbols in the files changed since the merge base with BASE.
    PrContext {
        #[arg(value_name = "BASE", value_parser = check_value, allow_hyphen_values = true)]
        base: String,
        /// Only definitions spanning an added or replaced line on disk or at --rev.
        #[arg(long)]
        changed_lines: bool,
    },
}

/// What the caller asked.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Query {
    At {
        file: String,
        line: usize,
    },
    Callers {
        name: String,
        file: Option<String>,
        limit: usize,
        /// The most call lines of one row; none of them without `--calls`.
        calls: Option<usize>,
    },
    Callees {
        name: String,
        file: Option<String>,
        all: bool,
    },
    PrContext {
        base: String,
        changed_lines: bool,
    },
}

impl Query {
    fn view(&self) -> QueryView {
        let (verb, arg, file, scope) = match self {
            Query::At { file, line } => ("at", format!("{file}:{line}"), None, None),
            Query::Callers { name, file, .. } => ("callers", name.clone(), file.clone(), None),
            Query::Callees { name, file, .. } => ("callees", name.clone(), file.clone(), None),
            Query::PrContext {
                base,
                changed_lines,
            } => (
                "pr-context",
                base.clone(),
                None,
                changed_lines.then_some("changed-lines"),
            ),
        };
        QueryView {
            verb,
            arg,
            file,
            scope,
        }
    }
}

/// Split one owner only. Rust raw identifiers keep their r# prefix on either
/// side of the separator. A leading '#' belongs to a private JS method name.
fn qualified(name: &str) -> (Option<&str>, &str) {
    let first = name.strip_prefix("r#").unwrap_or(name);
    let Some(at) = first.find(['.', ':', '#']).filter(|&i| i > 0) else {
        return (None, name);
    };
    let (owner, suffix) = name.split_at(name.len() - first.len() + at);
    let Some(member) = suffix
        .strip_prefix("::")
        .or_else(|| suffix.strip_prefix(['.', '#']))
    else {
        return (None, name);
    };
    let word = member
        .strip_prefix("r#")
        .or_else(|| member.strip_prefix('#'))
        .unwrap_or(member);
    if word.is_empty() || word.contains(['.', ':', '#']) {
        return (None, name);
    }
    (Some(owner), member)
}

/// A value git could read as something else: empty, an option, or holding a control character.
fn unsafe_value(v: &str) -> bool {
    v.is_empty() || v.starts_with('-') || v.chars().any(char::is_control)
}

/// Parse `<file>:<line>`.
fn parse_at(s: &str) -> Result<Query, String> {
    let (file, line) = s.rsplit_once(':').ok_or("expected <file>:<line>")?;
    let line: u32 = line
        .parse()
        .ok()
        .filter(|l| *l > 0)
        .ok_or("the line must be a number from 1")?;
    Ok(Query::At {
        file: parse_file(file)?,
        line: line as usize,
    })
}

/// Parse a file relative to the root; it takes the spelling git has.
fn parse_file(file: &str) -> Result<String, String> {
    let parts: Option<Vec<&str>> = Path::new(file)
        .components()
        .filter(|c| *c != Component::CurDir)
        .map(|c| match c {
            Component::Normal(part) => part.to_str(),
            _ => None,
        })
        .collect();
    let file = parts.unwrap_or_default().join("/");
    if unsafe_value(&file) {
        let message = if file.is_empty() {
            "the file must be a path relative to the root, inside it"
        } else if file.starts_with('-') {
            "use a file path without a leading '-' ('./' is ignored)"
        } else {
            "use a file path without control characters"
        };
        return Err(message.into());
    }
    Ok(file)
}

/// Check a symbol, base or commit given by the caller.
fn check_value(v: &str) -> Result<String, String> {
    if unsafe_value(v) {
        return Err(format!(
            "'{}' is not accepted: empty, starting with '-' or holding a control character",
            v.escape_default()
        ));
    }
    Ok(v.to_string())
}

#[derive(Serialize)]
struct QueryView {
    verb: &'static str,
    arg: String,
    #[serde(rename = "in", skip_serializing_if = "Option::is_none")]
    file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    scope: Option<&'static str>,
}

pub(crate) type Extensions = BTreeMap<String, usize>;

pub(crate) fn count_extension(counts: &mut Option<Extensions>, path: &str) {
    if let Some(counts) = counts {
        let key = match Path::new(path).extension().and_then(OsStr::to_str) {
            Some(ext) if !ext.is_empty() => format!(".{ext}"),
            _ => "(none)".to_owned(),
        };
        *counts.entry(key).or_default() += 1;
    }
}

#[derive(Default, Serialize)]
struct Skipped {
    // Report separately because downstream readers validate the exact skipped keys.
    #[serde(skip)]
    extensions: Option<Extensions>,
    unsupported_language: usize,
    unsupported_kind: usize,
    size: usize,
    encoding: usize,
    python_indentation: usize,
    /// Left out at zero: agent-hub and agent-review take the keys above and no other.
    #[serde(skip_serializing_if = "is_zero")]
    nesting: usize,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

#[derive(Serialize)]
struct Symbol {
    name: String,
    kind: &'static str,
    path: String,
    line: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    end_line: Option<usize>,
    ambiguous: bool,
    /// Absent in the original bare-name and pr-context views, null at file scope.
    #[serde(skip_serializing_if = "Option::is_none")]
    owner: Option<Option<String>>,
    /// Only with `callers --calls`, in line order.
    #[serde(skip_serializing_if = "Option::is_none")]
    calls: Option<Vec<CallLine>>,
    /// How many lines there are, when `calls` does not hold them all.
    #[serde(skip_serializing_if = "Option::is_none")]
    calls_total: Option<usize>,
}

impl Symbol {
    /// One entry for a line, ambiguous only if every call on it is.
    fn call(&mut self, line: usize, ambiguous: bool) {
        let calls = self.calls.get_or_insert_default();
        match calls.binary_search_by_key(&line, |c| c.line) {
            Ok(i) => calls[i].ambiguous &= ambiguous,
            Err(i) => calls.insert(i, CallLine { line, ambiguous }),
        }
    }
}

#[derive(Serialize)]
struct CallLine {
    line: usize,
    ambiguous: bool,
}

#[derive(Serialize)]
struct Definition {
    path: String,
    line: usize,
    end_line: usize,
    owner: Option<String>,
    kind: &'static str,
}

/// A called name whose ambiguous rows are left out, and how many they are.
#[derive(Serialize)]
struct Omitted {
    name: String,
    defs: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Status {
    Known,
    Unknown,
}

/// The `lean.facts/v1` contract.
#[derive(Serialize)]
struct Facts {
    v: u32,
    kind: &'static str,
    query: QueryView,
    status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
    /// Only while the reason is `symbol-not-found`.
    #[serde(flatten)]
    hints: Option<MissHints>,
    root: String,
    /// The commit of the work tree, or the one `--rev` names.
    head: Option<String>,
    engine: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    symbols: Option<Vec<Symbol>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    omitted: Vec<Omitted>,
    #[serde(flatten)]
    overflow: Option<CallerOverflow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    defs: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    definitions: Option<Vec<Definition>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    floor: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    base: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    skipped: Option<Skipped>,
    #[serde(skip_serializing_if = "Option::is_none")]
    unsupported_extensions: Option<Extensions>,
}

/// What a miss of `callers` or `callees` also says on stderr.
#[derive(Debug, PartialEq, Serialize)]
struct MissHints {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    similar: Vec<String>,
    /// `false` when the search for close names ran out of time, absent otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    similar_complete: Option<bool>,
    calls_by_name: usize,
}

#[derive(Serialize)]
struct CallerOverflow {
    total: usize,
    has_more: bool,
}

impl Facts {
    fn limit_calls(&mut self, limit: usize) {
        for row in self.symbols.iter_mut().flatten() {
            if let Some(calls) = &mut row.calls
                && calls.len() > limit
            {
                row.calls_total = Some(calls.len());
                calls.truncate(limit);
            }
        }
    }

    fn limit_callers(&mut self, limit: usize) {
        let Some(rows) = &mut self.symbols else {
            return;
        };
        let total = rows.len();
        if total <= limit {
            return;
        }
        // Rows has already merged repeated calls and sorted by path and line.
        let mut ambiguous = 0;
        rows.retain(|row| {
            ambiguous += usize::from(row.ambiguous);
            !row.ambiguous || ambiguous <= limit
        });
        if rows.len() < total {
            self.overflow = Some(CallerOverflow {
                total,
                has_more: true,
            });
            diag!(
                "alean: left out {} ambiguous caller rows. Use --all to see every row.",
                total - rows.len()
            );
        }
    }
}

pub fn run(args: FactsArgs) -> ExitCode {
    let query = match args.verb {
        Verb::At { at } => at,
        Verb::Callers {
            symbol,
            file,
            limit,
            all,
            calls,
        } => Query::Callers {
            name: symbol,
            file,
            limit: if all { usize::MAX } else { limit },
            calls: calls.then_some(if all { usize::MAX } else { CALL_LINES }),
        },
        Verb::Callees { symbol, file, all } => Query::Callees {
            name: symbol,
            file,
            all,
        },
        Verb::PrContext {
            base,
            changed_lines,
        } => Query::PrContext {
            base,
            changed_lines,
        },
    };
    let dir = args
        .root
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let f = facts(
        &dir,
        &query,
        args.rev.as_deref(),
        args.extensions,
        Instant::now() + LIMIT,
    );
    let mut out = serde_json::to_string_pretty(&f).expect("facts serialize");
    out.push('\n');
    if std::io::stdout().write_all(out.as_bytes()).is_err() {
        return ExitCode::from(3);
    }
    match f.status {
        Status::Known => ExitCode::SUCCESS,
        Status::Unknown => ExitCode::from(3),
    }
}

fn facts(dir: &Path, query: &Query, rev: Option<&str>, extensions: bool, until: Instant) -> Facts {
    let mut f = pending(dir, query);
    let answered = answer(dir, query, rev, extensions, until, &mut f);
    let mut f = finish(f, answered, until);
    f.unsupported_extensions = f.skipped.as_mut().and_then(|s| s.extensions.take());
    if let Query::Callers { limit, calls, .. } = query {
        f.limit_callers(*limit);
        f.limit_calls(calls.unwrap_or_default());
    }
    f
}

fn pending(dir: &Path, query: &Query) -> Facts {
    Facts {
        v: 1,
        kind: "lean.facts",
        query: query.view(),
        status: Status::Unknown,
        reason: None,
        hints: None,
        root: dir.to_string_lossy().into_owned(),
        head: None,
        engine: concat!("native ", env!("CARGO_PKG_VERSION")),
        symbols: None,
        omitted: Vec::new(),
        overflow: None,
        defs: None,
        definitions: None,
        floor: None,
        base: None,
        skipped: None,
        unsupported_extensions: None,
    }
}

fn finish(mut f: Facts, mut answered: Result<Vec<Symbol>, String>, until: Instant) -> Facts {
    if Instant::now() >= until {
        // No answer past the limit, and any other failure, such as a reader cut short, is its effect.
        answered = Err(TRUNCATED.into());
    }
    match answered {
        Ok(symbols) => {
            f.status = Status::Known;
            f.symbols = Some(symbols);
        }
        Err(reason) => {
            // Only a completed lookup can account for the paths it skipped.
            if !matches!(reason.as_str(), NOT_FOUND | "file-not-read") {
                f.skipped = None;
            }
            if reason != NOT_FOUND {
                f.hints = None;
            }
            f.reason = Some(if f.query.scope.is_some() && reason.len() > 256 {
                "git-failed: check the revisions and local objects".into()
            } else {
                reason
            });
            f.definitions = None;
            (f.defs, f.floor) = (None, None);
            f.omitted.clear();
        }
    }
    f
}

const TRUNCATED: &str = "truncated";
const NOT_FOUND: &str = "symbol-not-found";

// lean.facts/v1 includes missing git under git-failed.
fn spawn_reason(e: std::io::Error) -> String {
    if e.kind() == std::io::ErrorKind::NotFound {
        "git-failed: git not found".into()
    } else {
        lean_core::spawn_failure(&e)
    }
}

fn diff_error(error: GitError) -> String {
    match error {
        GitError::Spawn(e) => spawn_reason(e),
        GitError::Failed(_) => DIFF_FAILED.into(),
    }
}

fn git_failed(error: GitError) -> String {
    let stderr = match error {
        GitError::Spawn(e) => return spawn_reason(e),
        GitError::Failed(stderr) => stderr,
    };
    if not_a_work_tree(&stderr) {
        return "not-a-git-work-tree".into();
    }
    let line = git_reason(&stderr);
    if let Some(note) = refusal_note(&line) {
        diag!("alean: {note}");
    }
    format!(
        "git-failed: {}",
        line.strip_prefix("fatal: ").unwrap_or(&line)
    )
}

/// git in the user's repository. It may not take the index lock to store refreshed file times.
fn git(dir: &Path, args: &[&str]) -> Result<Vec<u8>, GitError> {
    let out = local_git(dir)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args(args)
        .output()
        .map_err(GitError::Spawn)?;
    if out.status.success() {
        return Ok(out.stdout);
    }
    Err(GitError::Failed(
        String::from_utf8_lossy(&out.stderr).into_owned(),
    ))
}

/// The output without git's line end only: a path may end in whitespace.
fn line(out: &[u8]) -> &[u8] {
    out.strip_suffix(b"\n").unwrap_or(out)
}

fn commit(root: &Path, rev: &str) -> Result<String, String> {
    let spec = format!("{rev}^{{commit}}");
    let args = ["rev-parse", "--verify", "-q", "--end-of-options", &spec];
    object_id(root, &args, || format!("git-failed: {rev} is not a commit"))
}

fn object_id(
    root: &Path,
    args: &[&str],
    failure: impl FnOnce() -> String,
) -> Result<String, String> {
    match git(root, args) {
        Err(GitError::Spawn(e)) => return Err(spawn_reason(e)),
        Ok(out) => {
            let id = String::from_utf8_lossy(line(&out));
            if is_object_id(&id) {
                return Ok(id.into_owned());
            }
        }
        Err(GitError::Failed(_)) => {}
    }
    Err(failure())
}

/// Where the source comes from: the files on disk, or the blobs of a commit or temporary tree.
enum Tree {
    Disk,
    Snapshot { id: String, git: Isolated },
}

struct Source {
    path: String,
    lang: Lang,
    text: Arc<String>,
    /// Set when it was parsed and is nested too deep to be read.
    nested: AtomicBool,
}

enum Skip<'a> {
    Kind,
    Language(&'a str),
    Encoding,
    Size,
    Unreadable(String),
}

impl Skipped {
    fn unsupported(&mut self, path: &str) {
        self.unsupported_language += 1;
        count_extension(&mut self.extensions, path);
    }

    fn keep(&mut self, result: Result<Source, Skip<'_>>) -> Result<Option<Source>, String> {
        match result {
            Ok(source) => return Ok(Some(source)),
            Err(Skip::Kind) => self.unsupported_kind += 1,
            Err(Skip::Language(path)) => self.unsupported(path),
            Err(Skip::Encoding) => self.encoding += 1,
            Err(Skip::Size) => self.size += 1,
            Err(Skip::Unreadable(reason)) => return Err(reason),
        }
        Ok(None)
    }

    /// A bare lookup reports skips on a miss or when a file was nested too deep.
    fn of_lookup(mut self, shown: bool, sources: &[Source], defs: usize) -> Option<Self> {
        self.nesting = too_deep(sources);
        if !shown && defs > 0 && self.nesting == 0 {
            return None;
        }
        if !shown {
            self.python_indentation = sources.iter().filter(|s| s.indents()).count();
        }
        Some(self)
    }

    /// Count a file that the reader refused; `false` when it only ran out of time.
    fn refused(&mut self, why: Unread) -> bool {
        match why {
            Unread::Late => return false,
            Unread::Indents => self.python_indentation += 1,
            Unread::Nesting => self.nesting += 1,
        }
        true
    }
}

impl Tree {
    fn snapshot(root: &Path, id: Option<String>, until: Instant) -> Result<(Tree, usize), String> {
        let out = git(
            root,
            &[
                "rev-parse",
                "--path-format=absolute",
                "--show-object-format",
                "--git-path",
                "objects",
            ],
        )
        .map_err(git_failed)?;
        let at = out.iter().position(|b| *b == b'\n');
        let (format, objects) = out.split_at(at.ok_or("git-failed: no object format")?);
        let objects = Path::new(OsStr::from_bytes(line(&objects[1..])));
        let mut git = Isolated::new(objects, &String::from_utf8_lossy(format), root)
            .map_err(|e| format!("git-failed: {e}"))?;
        let (id, skipped) = match id {
            Some(id) => (id, 0),
            None => git.worktree(until).map_err(|error| {
                let reason = git_failed(error);
                // The changed-lines JSON caps long reasons. Keep the quoted
                // path and recovery instructions available on stderr.
                if reason.len() > 256
                    && reason.starts_with("git-failed: cannot verify filtered file ")
                {
                    diag!("alean: {reason}");
                }
                reason
            })?,
        };
        Ok((Tree::Snapshot { id, git }, skipped))
    }

    /// The readable source files, of `only` when it is given, in git's order.
    // ponytail: all of them are held in memory at once; stream them when a tree is too big for it.
    fn sources(
        &self,
        root: &Path,
        only: Option<&HashSet<Vec<u8>>>,
        mut listed: Option<&mut HashSet<String>>,
        until: Instant,
        skipped: &mut Skipped,
    ) -> Result<Vec<Source>, String> {
        let mut wanted = |p: &[u8]| {
            if p.is_empty() || only.is_some_and(|o| !o.contains(p)) {
                return false;
            }
            if let Some(paths) = &mut listed
                && let Ok(path) = std::str::from_utf8(p)
            {
                paths.insert(path.to_owned());
            }
            true
        };
        let mut sources = Vec::new();
        match self {
            Tree::Disk => {
                let list = git(root, &["ls-files", "-z"]).map_err(git_failed)?;
                let mut paths: Vec<_> = list.split(|b| *b == 0).filter(|p| wanted(p)).collect();
                paths.dedup(); // unmerged paths appear once per stage
                for result in each(&paths, until, |p| {
                    Some(
                        std::str::from_utf8(p)
                            .map_err(|_| Skip::Encoding)
                            .and_then(|path| on_disk(root, path)),
                    )
                })? {
                    sources.extend(skipped.keep(result)?);
                }
            }
            Tree::Snapshot { id, git } => {
                let list = git
                    .run(&["ls-tree", "-r", "-z", "--full-tree", id])
                    .map_err(git_failed)?;
                let mut files = Vec::new();
                for entry in list.split(|b| *b == 0).filter(|e| !e.is_empty()) {
                    let tab = entry.iter().position(|b| *b == b'\t');
                    let (meta, path) = entry.split_at(tab.ok_or("git-failed: bad tree entry")?);
                    let path = &path[1..];
                    if !wanted(path) {
                        continue;
                    }
                    let meta =
                        std::str::from_utf8(meta).map_err(|_| "git-failed: bad tree entry")?;
                    let mut meta = meta.split(' ');
                    let (Some(mode), Some(blob)) = (meta.next(), meta.nth(1)) else {
                        return Err("git-failed: bad tree entry".into());
                    };
                    if !is_blob_mode(mode) {
                        skipped.unsupported_kind += 1;
                        continue;
                    }
                    let Ok(path) = std::str::from_utf8(path) else {
                        skipped.encoding += 1;
                        continue;
                    };
                    let Some(lang) = Lang::candidate(path) else {
                        skipped.unsupported(path);
                        continue;
                    };
                    files.push((path, lang, blob));
                }
                let ids = files.iter().map(|f| f.2.to_owned()).collect();
                let blobs: HashMap<_, _> = read_blobs(git, &ids, Some(until))
                    .map_err(git_failed)?
                    .into_iter()
                    .map(|(id, b)| {
                        (
                            id,
                            b.map(|bytes| String::from_utf8(bytes).ok().map(Arc::new)),
                        )
                    })
                    .collect();
                for (path, lang, id) in files {
                    match blobs.get(id).ok_or("git-failed: missing blob")? {
                        None => skipped.size += 1,
                        Some(None) => skipped.encoding += 1,
                        Some(Some(text)) if !lang.accepts(path, text) => skipped.unsupported(path),
                        Some(Some(text)) => sources.push(Source {
                            path: path.to_owned(),
                            lang,
                            text: text.clone(),
                            nested: AtomicBool::new(false),
                        }),
                    }
                }
            }
        }
        Ok(sources)
    }

    /// NUL-delimited paths or raw records, with the query's rename policy.
    fn changed(&self, base: &str, options: &[&str]) -> Result<Vec<u8>, GitError> {
        let mut args = vec![
            "diff",
            "-z",
            "--no-relative",
            "--no-ext-diff",
            "--no-textconv",
        ];
        args.extend_from_slice(options);
        args.push(base);
        let Tree::Snapshot { id, git } = self else {
            return Err(GitError::Failed("missing comparison tree".into()));
        };
        args.extend([id, "--"]);
        git.run(&args)
    }

    /// Only additions, modifications and type changes have a head to inspect after exact
    /// renames are removed. Read names from raw records, never from quoted patch headers.
    fn changed_lines(
        &self,
        base: &str,
        until: Instant,
        mut skipped: Skipped,
    ) -> Result<(Vec<Symbol>, Skipped), String> {
        let Tree::Snapshot { git, .. } = self else {
            return Err("git-failed: missing comparison tree".into());
        };
        let raw = self
            .changed(
                base,
                &["--raw", "--no-abbrev", "-M100%", "--diff-filter=AMT"],
            )
            .map_err(diff_error)?;
        let mut files = head_files(&raw, &mut skipped)?;
        let ids = files.iter().map(|f| f.new.to_string()).collect();
        let blobs = read_blobs(git, &ids, Some(until)).map_err(diff_error)?;
        files.retain(|file| {
            if file.lang == Lang::Shell
                && let Some(Some(bytes)) = blobs.get(file.new)
                && let Ok(text) = std::str::from_utf8(bytes)
                && !file.lang.accepts(file.path, text)
            {
                skipped.unsupported(file.path);
                return false;
            }
            true
        });
        let old_sizes = old_blob_sizes(git, base, &files, until)?;
        // The rows of one file and what of it was skipped.
        let one = |file: &HeadFile<'_>| {
            let &HeadFile {
                path,
                lang,
                old,
                new,
            } = file;
            let (mut rows, mut skipped) = (Vec::new(), Skipped::default());
            let Some(blob) = blobs.get(new).ok_or(DIFF_FAILED)? else {
                skipped.size += 1;
                return Ok((rows, skipped));
            };
            let Ok(text) = std::str::from_utf8(blob) else {
                skipped.encoding += 1;
                return Ok((rows, skipped));
            };
            let lines = text.lines().count();
            let ranges = match old {
                None => vec![(1, lines)],
                Some(id) if id == new => return Ok((rows, skipped)), // executable bit only
                Some(id) => {
                    // The patch can contain the entire old blob as deleted lines.
                    let size = match old_sizes.get(id) {
                        Some(&size) => size,
                        None => {
                            let out = git.run(&["cat-file", "-s", id]).map_err(diff_error)?;
                            std::str::from_utf8(line(&out))
                                .ok()
                                .and_then(|s| s.parse().ok())
                                .ok_or(DIFF_FAILED)?
                        }
                    };
                    if size > MAX_FILE_BYTES {
                        skipped.size += 1;
                        return Ok((rows, skipped));
                    }
                    // ponytail: one git diff per file, as many at once as `each` has readers. Switch to
                    // one batched diff near the 30 s limit.
                    let patch = git
                        .run(&[
                            "diff",
                            "-M100%",
                            "--no-ext-diff",
                            "--no-textconv",
                            "--text",
                            "-U0",
                            id,
                            new,
                            "--",
                        ])
                        .map_err(diff_error)?;
                    head_ranges(&patch, lines)?
                }
            };
            if ranges.is_empty() {
                return Ok((rows, skipped));
            }
            let file = match read(lang, text, false, until) {
                Ok(file) => file,
                Err(why) => {
                    if !skipped.refused(why) {
                        return Err(TRUNCATED.to_string());
                    }
                    return Ok((rows, skipped));
                }
            };
            for d in file.defs {
                let first = ranges.partition_point(|&(_, end)| end < d.line);
                if ranges
                    .get(first)
                    .is_some_and(|&(start, _)| start <= d.end_line)
                {
                    rows.push((
                        (path.to_owned(), d.line, d.name.clone(), d.kind, d.end_line),
                        Symbol {
                            end_line: Some(d.end_line),
                            ..symbol(path, Some(&d), false)
                        },
                    ));
                }
            }
            Ok((rows, skipped))
        };
        let mut rows = BTreeMap::new();
        for (found, s) in each_or_error(&files, until, one)? {
            rows.extend(found);
            skipped.size += s.size;
            skipped.encoding += s.encoding;
            skipped.python_indentation += s.python_indentation;
            skipped.nesting += s.nesting;
        }
        Ok((rows.into_values().collect(), skipped))
    }
}

const DIFF_FAILED: &str = "git-failed: cannot read the diff, check the local objects";

struct HeadFile<'a> {
    path: &'a str,
    lang: Lang,
    old: Option<&'a str>,
    new: &'a str,
}

/// Ask the isolated base tree for sizes without reading the old contents. Modified
/// paths name both sides. Match by object id so the listing order does not matter.
fn old_blob_sizes(
    git: &Isolated,
    base: &str,
    files: &[HeadFile<'_>],
    until: Instant,
) -> Result<HashMap<String, u64>, String> {
    let paths: Vec<_> = files
        .iter()
        .filter(|f| f.old.is_some_and(|old| old != f.new))
        .map(|f| f.path)
        .collect();
    let mut sizes = HashMap::new();
    // Bound the argument list even for a range with thousands of paths.
    for batch in paths.chunks(128) {
        if Instant::now() >= until {
            return Err(TRUNCATED.into());
        }
        let mut args = vec![
            "--literal-pathspecs",
            "ls-tree",
            "-lz",
            "--full-tree",
            base,
            "--",
        ];
        args.extend_from_slice(batch);
        // Global pathspec settings can conflict with literal matching. Any uncached
        // size is checked by object id before diffing, independent of the file name.
        let list = match git.run(&args) {
            Ok(list) => list,
            Err(GitError::Failed(_)) => break,
            Err(GitError::Spawn(e)) => return Err(spawn_reason(e)),
        };
        for entry in list.split(|b| *b == 0).filter(|e| !e.is_empty()) {
            let tab = entry.iter().position(|b| *b == b'\t').ok_or(DIFF_FAILED)?;
            let meta = std::str::from_utf8(&entry[..tab]).map_err(|_| DIFF_FAILED)?;
            let mut fields = meta.split_ascii_whitespace();
            let id = fields.nth(2).ok_or(DIFF_FAILED)?;
            if let Some(size) = fields.next().and_then(|s| s.parse().ok()) {
                sizes.insert(id.to_owned(), size);
            }
        }
    }
    Ok(sizes)
}

fn head_files<'a>(raw: &'a [u8], skipped: &mut Skipped) -> Result<Vec<HeadFile<'a>>, String> {
    let mut files = Vec::new();
    let mut fields = raw.split_inclusive(|b| *b == 0);
    while let Some(meta) = fields.next() {
        let meta = std::str::from_utf8(meta.strip_suffix(&[0]).ok_or(DIFF_FAILED)?)
            .map_err(|_| DIFF_FAILED)?;
        let parts: Vec<_> = meta.split(' ').collect();
        let [_, mode, old, new, status] = parts[..] else {
            return Err(DIFF_FAILED.into());
        };
        let name = fields
            .next()
            .and_then(|n| n.strip_suffix(&[0]))
            .filter(|n| !n.is_empty())
            .ok_or(DIFF_FAILED)?;
        if !meta.starts_with(':')
            || !is_object_id(old)
            || !is_object_id(new)
            || !matches!(status, "A" | "M" | "T")
        {
            return Err(DIFF_FAILED.into());
        }
        if !is_blob_mode(mode) {
            skipped.unsupported_kind += 1;
            continue;
        }
        let Ok(path) = std::str::from_utf8(name) else {
            skipped.encoding += 1;
            continue;
        };
        let Some(lang) = Lang::candidate(path) else {
            skipped.unsupported(path);
            continue;
        };
        // A new regular file (including a rename with edits) is all new content.
        files.push(HeadFile {
            path,
            lang,
            old: (status == "M").then_some(old),
            new,
        });
    }
    Ok(files)
}

/// Convert a unified diff range to a zero-based half-open interval. For an empty
/// range git gives the preceding line number, which is already the right offset.
fn hunk_side(field: &[u8], sign: u8) -> Option<std::ops::Range<usize>> {
    let s = std::str::from_utf8(field.strip_prefix(&[sign])?).ok()?;
    let (start, count) = s.split_once(',').unwrap_or((s, "1"));
    if !start
        .bytes()
        .chain(count.bytes())
        .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let count = count.parse::<usize>().ok()?;
    let offset = start
        .parse::<usize>()
        .ok()?
        .checked_sub(usize::from(count != 0))?;
    Some(offset..offset.checked_add(count)?)
}

/// The inclusive head spans of a zero-context patch between different blobs. Only
/// hunk coordinates are text. The optional heading and old lines can be arbitrary bytes.
fn head_ranges(patch: &[u8], head_lines: usize) -> Result<Vec<(usize, usize)>, String> {
    let mut ranges = Vec::new();
    let mut previous = None;
    let mut remaining = (0, 0);
    for line in patch.split(|b| *b == b'\n') {
        if line.starts_with(b"@") {
            let mut fields = line.split(|b| *b == b' ');
            if remaining != (0, 0) || fields.next() != Some(&b"@@"[..]) {
                return Err(DIFF_FAILED.into());
            }
            let old = fields
                .next()
                .and_then(|s| hunk_side(s, b'-'))
                .ok_or(DIFF_FAILED)?;
            let new = fields
                .next()
                .and_then(|s| hunk_side(s, b'+'))
                .ok_or(DIFF_FAILED)?;
            let (before, after) = previous.unwrap_or((0, 0));
            if fields.next() != Some(&b"@@"[..])
                || old.start < before
                || new.start < after
                || old.start - before != new.start - after
                || new.end > head_lines
                || (old.is_empty() && new.is_empty())
            {
                return Err(DIFF_FAILED.into());
            }
            previous = Some((old.end, new.end));
            remaining = (old.len(), new.len());
            if !new.is_empty() {
                ranges.push((new.start + 1, new.end));
            }
        } else if previous.is_some() {
            match line.first() {
                Some(b'-') if remaining.0 > 0 => remaining.0 -= 1,
                Some(b'+') if remaining.1 > 0 => remaining.1 -= 1,
                Some(b'\\') | None => {} // no final newline marker or end of patch
                _ => return Err(DIFF_FAILED.into()),
            }
        }
    }
    if previous.is_none() || remaining != (0, 0) {
        return Err(DIFF_FAILED.into());
    }
    Ok(ranges)
}

/// A regular file below `root`, reached through no symlink: git does not look behind one. `None` is
/// a file that is gone or left out by a rule; one that is there and cannot be read is an error.
fn on_disk<'a>(root: &Path, path: &'a str) -> Result<Source, Skip<'a>> {
    use std::io::ErrorKind::{InvalidData, NotADirectory, NotFound};
    let failed = |e: std::io::Error| match e.kind() {
        NotFound | NotADirectory => Skip::Kind,
        InvalidData => Skip::Encoding,
        _ => Skip::Unreadable(format!("file-unreadable: {path}: {e}")),
    };
    let rel = Path::new(path);
    let full = root.join(rel);
    let meta = std::fs::symlink_metadata(&full).map_err(failed)?;
    if !meta.is_file()
        || rel
            .ancestors()
            .skip(1)
            .any(|d| d != Path::new("") && root.join(d).is_symlink())
    {
        return Err(Skip::Kind);
    }
    let lang = Lang::candidate(path).ok_or(Skip::Language(path))?;
    if meta.len() > MAX_FILE_BYTES {
        return Err(Skip::Size);
    }
    let text = std::fs::read_to_string(full).map_err(failed)?;
    if !lang.accepts(path, &text) {
        return Err(Skip::Language(path));
    }
    Ok(Source {
        path: path.to_owned(),
        lang,
        text: Arc::new(text),
        nested: AtomicBool::new(false),
    })
}

/// Run `f` over the items on a few threads; the results keep the order of the items.
pub(crate) fn each<'a, T: Sync, R: Send>(
    items: &'a [T],
    until: Instant,
    f: impl Fn(&'a T) -> Option<R> + Sync,
) -> Result<Vec<R>, String> {
    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let mut done: Vec<(usize, R)> = std::thread::scope(|s| {
        let workers: Vec<_> = (0..threads.min(THREADS).min(items.len()))
            .map(|_| {
                s.spawn(|| {
                    let mut out = Vec::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        match items.get(i) {
                            Some(item) if Instant::now() < until => {
                                out.extend(f(item).map(|r| (i, r)));
                            }
                            _ => return out,
                        }
                    }
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|w| w.join().expect("a reader thread panicked"))
            .collect()
    });
    if Instant::now() >= until {
        return Err(TRUNCATED.into());
    }
    done.sort_by_key(|(i, _)| *i);
    Ok(done.into_iter().map(|(_, r)| r).collect())
}

/// As `each`, for work that can fail: the first item that fails gives the error, as if they ran one
/// after another. Items after it are not started once it has failed.
fn each_or_error<T: Sync, R: Send>(
    items: &[T],
    until: Instant,
    f: impl Fn(&T) -> Result<R, String> + Sync,
) -> Result<Vec<R>, String> {
    let failed = AtomicUsize::new(usize::MAX);
    let numbered: Vec<(usize, &T)> = items.iter().enumerate().collect();
    let done = each(&numbered, until, |(i, item)| {
        if *i > failed.load(Ordering::Relaxed) {
            return None;
        }
        let result = f(item);
        if result.is_err() {
            failed.fetch_min(*i, Ordering::Relaxed);
        }
        Some(result)
    })?;
    done.into_iter().collect()
}

fn word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'$' || c >= 0x80
}

/// Whether the text holds one of `names` as a whole word. With `defs`, one right after a dot does
/// not count: only JavaScript defines a name there (`exports.x = ...`).
fn holds(text: &str, names: &HashSet<&str>, defs: bool) -> bool {
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if !word(b[i]) {
            i += 1;
            continue;
        }
        let at = i;
        while i < b.len() && word(b[i]) {
            i += 1;
        }
        if names.contains(&text[at..i]) && !(defs && at > 0 && b[at - 1] == b'.') {
            return true;
        }
    }
    false
}

/// A file that was read, with the family of its language.
type Read<'a> = (&'a str, Lang, File);

/// How many of the files parsed so far are nested too deep to be read.
fn too_deep(sources: &[Source]) -> usize {
    let nested = |s: &&Source| s.nested.load(Ordering::Relaxed);
    sources.iter().filter(nested).count()
}

impl Source {
    fn indents(&self) -> bool {
        self.lang == Lang::Python && lean_code::too_many_indents(&self.text)
    }

    fn parse(&self, calls: bool, until: Instant) -> Option<Read<'_>> {
        match read(self.lang, &self.text, calls, until) {
            Ok(file) => Some((self.path.as_str(), self.lang.family(), file)),
            Err(why) => {
                if why == Unread::Nesting {
                    self.nested.store(true, Ordering::Relaxed);
                }
                None
            }
        }
    }
}

/// Read the files that hold one of `names`; with `defs` their definitions only.
fn holding<'a>(
    sources: &'a [Source],
    names: &HashSet<&str>,
    defs: bool,
    until: Instant,
) -> Result<Vec<Read<'a>>, String> {
    // The last word of a name that is more than a word, such as `#x`.
    let words: HashSet<&str> = names
        .iter()
        .map(|n| {
            n.rsplit(|c: char| c.is_ascii() && !word(c as u8))
                .next()
                .unwrap_or(n)
        })
        .collect();
    each(sources, until, |s| {
        if !holds(&s.text, &words, defs && s.lang != Lang::Js) {
            return None;
        }
        s.parse(!defs, until)
    })
}

/// Resolve only against the listing, including skipped files and those without the
/// queried word. Never consult the checkout when looking at a revision.
fn relative_source<'a>(paths: &'a HashSet<String>, caller: &str, source: &str) -> Option<&'a str> {
    let mut parts = Path::new(source).components();
    if !matches!(parts.next(), Some(Component::CurDir | Component::ParentDir)) {
        return None;
    }
    let mut base = Path::new(caller).parent()?.to_path_buf();
    for component in Path::new(source).components() {
        match component {
            Component::Normal(part) => base.push(part),
            Component::CurDir => {}
            Component::ParentDir if base.pop() => {}
            _ => return None,
        }
    }
    let find = |p: &str| paths.get(p).map(String::as_str);
    let extensions = ["ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs"];
    let candidates = |stem: &str, suffixes: &[&str]| {
        let mut hits = suffixes
            .iter()
            .filter_map(|ext| find(&format!("{stem}.{ext}")));
        let first = hits.next();
        hits.next().is_none().then_some(first)
    };
    if !matches!(source.rsplit('/').next(), Some("" | "." | "..")) {
        let stem = base.to_str()?;
        if let Some(exact) = find(stem) {
            return Some(exact);
        }
        if let Some(ts) = stem.strip_suffix(".js") {
            return candidates(ts, &["ts", "tsx"])?;
        }
        if let Some(file) = candidates(stem, &extensions)? {
            return Some(file);
        }
    }
    if paths.contains(base.join("package.json").to_str()?) {
        return None;
    }
    candidates(base.join("index").to_str()?, &extensions)?
}

struct Lookup<'a> {
    owner: Option<&'a str>,
    name: &'a str,
    file: Option<&'a str>,
}

impl Lookup<'_> {
    fn matches(&self, path: &str, def: &Def) -> bool {
        def.name == self.name
            && self.file.is_none_or(|file| file == path)
            && self
                .owner
                .is_none_or(|owner| def.owner.as_deref() == Some(owner))
    }

    fn detailed(&self) -> bool {
        self.owner.is_some() || self.file.is_some()
    }
}

/// Keep the original key for bare queries. Two owners can have a method on the same line.
type RowKey = (String, usize, String, &'static str, Option<String>);

#[derive(Default)]
struct Rows {
    detailed: bool,
    entries: BTreeMap<RowKey, Symbol>,
}

impl Rows {
    fn add(&mut self, path: &str, def: Option<&Def>, ambiguous: bool) -> &mut Symbol {
        let mut row = symbol(path, def, ambiguous);
        let owner = if self.detailed {
            def.and_then(|d| d.owner.clone())
        } else {
            None
        };
        row.owner = self.detailed.then(|| owner.clone());
        self.entries
            .entry((
                row.path.clone(),
                row.line,
                row.name.clone(),
                row.kind,
                owner,
            ))
            .and_modify(|r| r.ambiguous &= ambiguous)
            .or_insert(row)
    }

    /// Take out the ambiguous rows of each name that has more than `AMBIGUOUS_ROWS` of them.
    fn omit(&mut self) -> Vec<Omitted> {
        let mut count: BTreeMap<String, usize> = BTreeMap::new();
        for r in self.entries.values().filter(|r| r.ambiguous) {
            *count.entry(r.name.clone()).or_default() += 1;
        }
        count.retain(|_, n| *n > AMBIGUOUS_ROWS);
        self.entries
            .retain(|_, r| !r.ambiguous || !count.contains_key(&r.name));
        let omitted = count.into_iter();
        omitted.map(|(name, defs)| Omitted { name, defs }).collect()
    }
}

/// The row of a definition, or of the file scope.
fn symbol(path: &str, def: Option<&Def>, ambiguous: bool) -> Symbol {
    Symbol {
        name: def.map_or(FILE_SCOPE.1, |d| &d.name).into(),
        kind: def.map_or(FILE_SCOPE.0, |d| d.kind),
        path: path.into(),
        line: def.map_or(1, |d| d.line),
        end_line: None,
        ambiguous,
        owner: None,
        calls: None,
        calls_total: None,
    }
}

// Levenshtein distance in characters. Keep the work and printed names bounded.
fn distance(a: &str, b: &str) -> Option<usize> {
    if a.len() > 64 || b.len() > 64 || a == b || b.chars().any(char::is_control) {
        return None;
    }
    let len = a.chars().count();
    let limit = match len {
        0 | 1 => return None,
        2..=4 => 1,
        _ => 2,
    };
    let n = b.chars().count();
    if len.abs_diff(n) > limit {
        return None;
    }
    let mut row: [usize; 65] = std::array::from_fn(|i| i);
    for x in a.chars() {
        let mut diagonal = row[0];
        row[0] += 1;
        for (j, y) in b.chars().enumerate() {
            let cost = (diagonal + usize::from(x != y)).min(1 + row[j].min(row[j + 1]));
            diagonal = std::mem::replace(&mut row[j + 1], cost);
        }
        if row[..=n].iter().all(|&v| v > limit) {
            return None;
        }
    }
    (row[n] <= limit).then_some(row[n])
}

fn miss_hint(
    lookup: &Lookup<'_>,
    sources: &[Source],
    files: Vec<Read<'_>>,
    until: Instant,
) -> MissHints {
    let deadline = Instant::now() + Duration::from_millis(500);
    let name = lookup.name;
    let calls = files
        .iter()
        .flat_map(|(_, _, f)| &f.calls)
        .filter(|c| c.name == name)
        .count();
    let part = if lookup.owner.is_some() {
        "member name"
    } else {
        "name"
    };
    let shown: String = name.chars().take(64).collect();
    let tail = if shown.len() < name.len() { "..." } else { "" };
    diag!(
        "alean: no matching definition. Found at least {calls} calls by {part} {shown:?}{tail} in the files read."
    );

    let mut hints = MissHints {
        similar: Vec::new(),
        similar_complete: None,
        calls_by_name: calls,
    };
    if name.len() > 64 || name.chars().count() < 2 || deadline >= until {
        return hints;
    }
    // A parser can overrun its cooperative deadline. Never join it on the
    // response path. Only this thread writes diagnostics.
    let parsed: HashMap<_, _> = files.into_iter().map(|(p, _, f)| (p, f)).collect();
    let texts: Vec<_> = sources
        .iter()
        .filter(|s| !parsed.contains_key(s.path.as_str()))
        .map(|s| (s.lang, Arc::clone(&s.text)))
        .collect();
    let name = name.to_owned();
    let files: Vec<_> = parsed.into_values().collect();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let defs = files.into_iter().flat_map(|f| f.defs);
        if let Some(names) = suggestions(&name, &texts, defs, deadline) {
            let _ = tx.send(names);
        }
    });
    // The sender is dropped without a message when the search itself runs out of time.
    let names = rx
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .ok();
    if let Some(note) = near_note(names.as_deref()) {
        diag!("alean: {note}");
    }
    match names {
        Some(names) => hints.similar = names,
        None => hints.similar_complete = Some(false),
    }
    hints
}

/// `None` is a search that did not finish: without a word on it the miss would read as if no
/// close name exists.
fn near_note(names: Option<&[String]>) -> Option<String> {
    match names {
        None => Some("the search for close names ran out of time, so some may exist.".into()),
        Some([]) => None,
        Some(names) => {
            let quoted: Vec<_> = names.iter().map(|n| format!("{n:?}")).collect();
            Some(format!("similar definitions: {}", quoted.join(", ")))
        }
    }
}

fn suggestions(
    name: &str,
    texts: &[(Lang, Arc<String>)],
    defs: impl Iterator<Item = Def>,
    deadline: Instant,
) -> Option<Vec<String>> {
    // A typo may have skipped every file in the exact lookup. Check each
    // distinct word once before asking the parser to confirm a definition.
    let mut near = HashMap::new();
    let mut candidates = Vec::new();
    for (lang, text) in texts {
        if Instant::now() >= deadline {
            return None;
        }
        if text
            .split(|c: char| c.is_ascii() && !word(c as u8) && c != '#')
            .any(|w| {
                !w.is_empty()
                    && w.len() <= 64
                    && *near.entry(w).or_insert_with(|| distance(name, w).is_some())
            })
        {
            candidates.push((*lang, text));
        }
    }
    let extra = each(&candidates, deadline, |(lang, text)| {
        Some(read(*lang, text, false, deadline).ok()?.defs)
    })
    .ok()?;
    let mut best = BTreeSet::new();
    for d in defs.chain(extra.into_iter().flatten()) {
        if Instant::now() >= deadline {
            return None;
        }
        if let Some(cost) = distance(name, &d.name) {
            best.insert((cost, d.name));
            if best.len() > 5 {
                best.pop_last();
            }
        }
    }
    Some(best.into_iter().map(|(_, n)| n).collect())
}

fn answer(
    dir: &Path,
    query: &Query,
    rev: Option<&str>,
    extensions: bool,
    until: Instant,
    f: &mut Facts,
) -> Result<Vec<Symbol>, String> {
    if let Query::At { file, .. } = query
        && let Some(lang) = Lang::of(file)
    {
        // Make the language's query ready while git runs: it is most of the time `at` takes.
        std::thread::spawn(move || read(lang, "", false, until));
    }
    // One run for both, since a start of git is a fifth of the time `at` may take. Without a
    // commit the second line is left out.
    let args = [
        "rev-parse",
        "--show-toplevel",
        "--revs-only",
        "HEAD^{commit}",
    ];
    let out = git(dir, &args).map_err(git_failed)?;
    let top = line(&out);
    let cut = top.iter().rposition(|b| *b == b'\n');
    let (top, head) = cut
        .and_then(|i| Some((&top[..i], std::str::from_utf8(&top[i + 1..]).ok()?)))
        .filter(|(_, id)| is_object_id(id))
        .map_or((top, None), |(top, id)| (top, Some(id)));
    let root = Path::new(OsStr::from_bytes(top));
    if root.as_os_str().is_empty() {
        return Err("not-a-git-work-tree".into());
    }
    f.root = root.to_string_lossy().into_owned();
    let tree = match rev {
        None => {
            f.head = head.map(str::to_string);
            Tree::Disk
        }
        Some(rev) => {
            let id = commit(root, rev)?;
            f.head = Some(id.clone());
            Tree::snapshot(root, Some(id), until)?.0
        }
    };
    let mut rows = Rows::default();
    let mut skipped = Skipped {
        extensions: extensions.then(Extensions::new),
        ..Skipped::default()
    };
    match query {
        Query::At { file, line } => {
            let skipped = f.skipped.insert(skipped);
            return at(root, &tree, file, *line, until, skipped);
        }
        Query::PrContext {
            base,
            changed_lines,
        } => {
            let head = f
                .head
                .as_deref()
                .ok_or("git-failed: HEAD is not a commit")?;
            let fork = object_id(root, &["merge-base", &commit(root, base)?, head], || {
                let head = rev.unwrap_or("HEAD");
                format!("git-failed: no merge base of {base} and {head}")
            })?;
            let (tree, nested) = match tree {
                Tree::Disk => Tree::snapshot(root, None, until)?,
                other => (other, 0),
            };
            if *changed_lines {
                let (spans, mut skipped) = tree.changed_lines(&fork, until, skipped)?;
                skipped.unsupported_kind += nested;
                f.base = Some(fork);
                f.floor = Some(true);
                f.skipped = Some(skipped);
                return Ok(spans);
            }
            let out = tree
                .changed(&fork, &["--name-only", "--no-renames"])
                .map_err(git_failed)?;
            let changed = out.split(|b| *b == 0).map(<[u8]>::to_vec).collect();
            f.base = Some(fork);
            let sources = tree.sources(root, Some(&changed), None, until, &mut skipped)?;
            let files = each(&sources, until, |s| s.parse(true, until))?;
            skipped.nesting = too_deep(&sources);
            if extensions || rev.is_none() || skipped.nesting > 0 {
                skipped.unsupported_kind += nested;
                skipped.python_indentation = sources.len() - files.len() - skipped.nesting;
                f.skipped = Some(skipped);
            }
            for (path, _, file) in &files {
                if file.calls.iter().any(|c| c.inside.is_none()) {
                    rows.add(path, None, false);
                }
                for d in &file.defs {
                    rows.add(path, Some(d), false);
                }
            }
        }
        Query::Callers { name, file, .. } | Query::Callees { name, file, .. } => {
            let (owner, name) = qualified(name);
            let lookup = Lookup {
                owner,
                name,
                file: file.as_deref(),
            };
            rows.detailed = lookup.detailed();
            let lines = matches!(query, Query::Callers { calls: Some(_), .. });
            let mut listed = HashSet::new();
            let resolve = matches!(query, Query::Callers { .. }) && owner.is_none();
            let mut sources = tree.sources(
                root,
                None,
                resolve.then_some(&mut listed),
                until,
                &mut skipped,
            )?;
            let shown = rows.detailed || lines || extensions;
            if shown {
                // Count a Python refusal once per path, even if a name filter would skip it
                // or the callee search would visit it a second time.
                sources.retain(|s| {
                    let skip = s.indents();
                    skipped.python_indentation += usize::from(skip);
                    !skip
                });
            }
            let from = match query {
                Query::Callees { file: Some(f), .. } => {
                    let at = sources.iter().position(|s| s.path == *f);
                    at.map_or(&[][..], |i| &sources[i..=i])
                }
                _ => &sources,
            };
            let names = HashSet::from([name]);
            let defs_only = matches!(query, Query::Callees { .. });
            let files = holding(from, &names, defs_only, until)?;
            let mut defining = HashSet::new();
            let mut counts = HashMap::<Lang, usize>::new();
            let mut matched = HashMap::<Lang, HashSet<Option<&str>>>::new();
            let mut definitions = Vec::new();
            let mut total = 0;
            for (path, lang, file) in &files {
                for d in file.defs.iter().filter(|d| d.name == name) {
                    *counts.entry(*lang).or_default() += 1;
                    if lookup.matches(path, d) {
                        if defs_only {
                            defining.insert(*path);
                        } else {
                            matched.entry(*lang).or_default().insert(d.owner.as_deref());
                        }
                        total += 1;
                        if rows.detailed {
                            definitions.push(Definition {
                                path: path.to_string(),
                                line: d.line,
                                end_line: d.end_line,
                                owner: d.owner.clone(),
                                kind: d.kind,
                            });
                        }
                    }
                }
            }
            if total == 0 {
                // The miss note counts calls even in files with no definition.
                let files = if defs_only {
                    drop(files);
                    holding(from, &names, false, until)?
                } else {
                    files
                };
                f.skipped = skipped.of_lookup(shown, &sources, total);
                f.hints = Some(miss_hint(&lookup, from, files, until));
                return Err(NOT_FOUND.into());
            }
            f.definitions = rows.detailed.then_some(definitions);
            (f.defs, f.floor) = (Some(total), Some(true));
            if let Query::Callees { all, .. } = query {
                drop(files);
                let selected: Vec<_> = from
                    .iter()
                    .filter(|s| defining.contains(s.path.as_str()))
                    .collect();
                let files = each(&selected, until, |s| s.parse(true, until))?;
                callees(&lookup, &sources, &files, until, &mut rows)?;
                if !all {
                    f.omitted = rows.omit();
                }
            } else {
                let import_targets: HashSet<_> = files
                    .iter()
                    .filter(|(_, _, file)| file.import_target(name))
                    .map(|(path, _, _)| *path)
                    .collect();
                for (path, lang, file) in &files {
                    let Some(owners) = matched.get(lang) else {
                        continue;
                    };
                    let mut targets = HashMap::new();
                    for c in &file.calls {
                        let imported = file.imported(c);
                        if c.name != name && (lookup.owner.is_some() || imported != Some(name)) {
                            continue;
                        }
                        let from = c.inside.map(|i| &file.defs[i]);
                        // A free function can match a plain call from any scope.
                        // An explicit receiver must still match a selected owner.
                        if lookup.detailed() && (c.receiver || !owners.contains(&None)) {
                            let target = if c.own || !c.receiver {
                                from.and_then(|d| d.owner.as_deref())
                            } else {
                                c.qualifier.as_deref()
                            };
                            if !target.is_some_and(|name| owners.contains(&Some(name))) {
                                continue;
                            }
                        }
                        let mut ambiguous = counts[lang] > 1 || c.receiver || imported.is_some();
                        if ambiguous
                            && resolve
                            && *lang == Lang::Ts
                            && imported.unwrap_or(&c.name) == name
                            && let Some(binding) = file.binding(c)
                        {
                            let target = targets.entry(&c.name).or_insert_with(|| match binding {
                                Binding::Local => Some(*path),
                                Binding::Import(source) => relative_source(&listed, path, source)
                                    .filter(|p| import_targets.contains(p)),
                            });
                            if let Some(target) = *target {
                                if lookup.file.is_some_and(|selected| selected != target) {
                                    continue;
                                }
                                ambiguous = false;
                            }
                        }
                        let row = rows.add(path, from, ambiguous);
                        if lines {
                            row.call(c.line, ambiguous);
                        }
                    }
                }
            }
            f.skipped = skipped.of_lookup(shown, &sources, total);
        }
    }
    Ok(rows.entries.into_values().collect())
}

fn at(
    root: &Path,
    tree: &Tree,
    file: &str,
    line: usize,
    until: Instant,
    skipped: &mut Skipped,
) -> Result<Vec<Symbol>, String> {
    let source = match tree {
        Tree::Disk => skipped.keep(on_disk(root, file))?,
        Tree::Snapshot { .. } => {
            let only = HashSet::from([file.as_bytes().to_vec()]);
            tree.sources(root, Some(&only), None, until, skipped)?.pop()
        }
    };
    let read = source.and_then(|s| {
        let file = read(s.lang, &s.text, false, until);
        file.map_err(|why| skipped.refused(why)).ok()
    });
    let chain: Vec<Symbol> = read
        .ok_or("file-not-read")?
        .defs
        .iter()
        .filter(|d| (d.line..=d.end_line).contains(&line))
        .map(|d| Symbol {
            end_line: Some(d.end_line),
            owner: Some(d.owner.clone()),
            ..symbol(file, Some(d), false)
        })
        .collect();
    if chain.is_empty() {
        return Err(NOT_FOUND.into());
    }
    Ok(chain)
}

/// The definitions that the calls inside `name` point at.
fn callees(
    lookup: &Lookup<'_>,
    sources: &[Source],
    files: &[Read],
    until: Instant,
    rows: &mut Rows,
) -> Result<(), String> {
    // Names to look for in every file of the language, and whether each call has a receiver.
    let mut elsewhere: HashMap<(Lang, &str, Option<&str>), bool> = HashMap::new();
    for (path, lang, file) in files {
        let mut named: HashMap<&str, Vec<&Def>> = HashMap::new();
        // Whether each definition is one of `name`, or inside one.
        let mut within = Vec::with_capacity(file.defs.len());
        let mut reach = 0;
        for d in &file.defs {
            named.entry(&d.name).or_default().push(d);
            if lookup.matches(path, d) {
                reach = reach.max(d.span.end);
            }
            within.push(d.span.end <= reach);
        }
        for c in file
            .calls
            .iter()
            .filter(|c| c.inside.is_some_and(|i| within[i]))
        {
            // The original name also occurs in the import, so the ordinary word
            // filter can find the importing file. Never infer an exact binding.
            let imported = file.imported(c);
            if let Some(original) = imported {
                elsewhere.entry((*lang, original, None)).or_insert(true);
            }
            // A receiver can name a method defined in a different file, even for Self.
            if lookup.owner.is_some()
                && c.receiver
                && let Some(target) = if c.own {
                    c.inside.and_then(|i| file.defs[i].owner.as_deref())
                } else {
                    c.qualifier.as_deref()
                }
            {
                elsewhere.insert((*lang, &c.name, Some(target)), true);
                continue;
            }
            // Without a receiver, or on the object itself, the file's own definition is meant.
            match named.get(c.name.as_str()) {
                Some(here) if !c.receiver || c.own => {
                    for d in here {
                        rows.add(
                            path,
                            Some(d),
                            here.len() > 1 || c.receiver || imported.is_some(),
                        );
                    }
                }
                _ => {
                    let only = elsewhere.entry((*lang, &c.name, None)).or_insert(true);
                    *only &= c.receiver || imported.is_some();
                }
            }
        }
    }
    let names = elsewhere.keys().map(|(_, name, _)| *name).collect();
    let files = holding(sources, &names, true, until)?;
    let mut count: HashMap<(Lang, &str), usize> = HashMap::new();
    for (_, lang, file) in &files {
        for d in &file.defs {
            *count.entry((*lang, &d.name)).or_default() += 1;
        }
    }
    for (path, lang, file) in &files {
        for d in &file.defs {
            let name = d.name.as_str();
            if let Some(receiver) = elsewhere
                .get(&(*lang, name, None))
                .or_else(|| elsewhere.get(&(*lang, name, d.owner.as_deref())))
            {
                rows.add(path, Some(d), *receiver || count[&(*lang, name)] > 1);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expired_suggestions_are_omitted() {
        let texts = [(Lang::Python, Arc::new("def publish(): pass".to_owned()))];
        assert_eq!(
            suggestions("publsih", &texts, std::iter::empty(), Instant::now()),
            None
        );
    }

    #[test]
    fn an_unfinished_search_is_not_silent() {
        assert!(near_note(None).unwrap().contains("ran out of time"));
        assert_eq!(near_note(Some(&[])), None);
        assert_eq!(
            near_note(Some(&["a".into(), "b\"c".into()])).unwrap(),
            "similar definitions: \"a\", \"b\\\"c\""
        );
    }

    #[test]
    fn suggestions_keep_the_raw_spelling() {
        let def = |name: &str| Def {
            name: name.into(),
            ..read(Lang::Python, "def f(): pass", false, Instant::now() + LIMIT)
                .unwrap()
                .defs
                .remove(0)
        };
        let deadline = Instant::now() + LIMIT;
        let names = suggestions("say", &[], [def("sa\"")].into_iter(), deadline);
        assert_eq!(names.unwrap(), ["sa\""]);
    }

    #[test]
    fn hints_need_time_and_a_final_miss() {
        let lookup = Lookup {
            owner: None,
            name: "publsih",
            file: None,
        };
        // Less than the 500 ms of a search is left, so none is made. One would find `publish`,
        // or say that it ran out of time.
        let sources = [Source {
            path: "a.py".into(),
            lang: Lang::Python,
            text: Arc::new("def publish(): pass\n".into()),
            nested: AtomicBool::new(false),
        }];
        let hints = miss_hint(&lookup, &sources, Vec::new(), Instant::now());
        let silent = MissHints {
            similar: Vec::new(),
            similar_complete: None,
            calls_by_name: 0,
        };
        assert_eq!(hints, silent);

        let query = Query::Callers {
            name: "publsih".into(),
            file: None,
            limit: 0,
            calls: None,
        };
        let miss = |until| {
            let mut f = pending(Path::new("."), &query);
            f.skipped = Some(Skipped::default());
            f.hints = Some(MissHints {
                similar: vec!["publish".into()],
                similar_complete: Some(false),
                calls_by_name: 2,
            });
            serde_json::to_value(finish(f, Err(NOT_FOUND.into()), until)).unwrap()
        };
        let v = miss(Instant::now() + LIMIT);
        assert!(v.get("skipped").is_some());
        assert_eq!(v["similar"], serde_json::json!(["publish"]));
        assert_eq!(v["similar_complete"], false);
        assert_eq!(v["calls_by_name"], 2);
        let v = miss(Instant::now());
        assert_eq!(v["reason"], TRUNCATED);
        for absent in ["similar", "similar_complete", "calls_by_name", "skipped"] {
            assert!(v.get(absent).is_none(), "{v}");
        }
    }

    #[test]
    fn near_names_are_bounded() {
        assert_eq!(distance("café", "cafe"), Some(1));
        assert_eq!(distance("abc", "acb"), None);
        assert_eq!(distance("ab", "ac"), Some(1));
        assert_eq!(distance("abcde", "acbde"), Some(2));
        assert_eq!(distance("x", "y"), None);
        assert_eq!(distance("abc", "abc"), None);
        assert_eq!(distance("abc", "xyz"), None);
        assert_eq!(distance("abc", "ab\n"), None);
        assert_eq!(distance(&"a".repeat(64), &"a".repeat(65)), None);
    }

    #[test]
    fn zero_context_ranges() {
        let patch = b"@@ -0,0 +1 @@\n+@@\n@@ -2 +2,0 @@\n-old\n@@ -4 +4,2 @@ heading\n-x\n+y\n+z\n";
        assert_eq!(head_ranges(patch, 5).unwrap(), [(1, 1), (4, 5)]);
        for bad in [
            "",
            "@@ -1 +0 @@\n-x\n+y\n",
            "@@ -1 +1,2 @@\n-x\n+y\n",
            "@@ -1 +1 @@\n-x\n+y\n@@ -1 +1 @@\n-x\n+y\n",
            "@@ -1 +1,18446744073709551616 @@\n",
            "@@ -1 +no @@\n",
            "@@ -4 +4 @@\n-x\n+y\n",
        ] {
            assert_eq!(head_ranges(bad.as_bytes(), 3).unwrap_err(), DIFF_FAILED);
        }
    }

    #[test]
    fn the_first_item_that_fails_gives_the_error() {
        let items: Vec<usize> = (0..1000).collect();
        let started = AtomicUsize::new(0);
        let far = Instant::now() + Duration::from_secs(60);
        // The later one fails while the earlier one is still at work.
        let result = each_or_error(&items, far, |i| {
            started.fetch_add(1, Ordering::Relaxed);
            std::thread::sleep(Duration::from_millis(if *i == 1 { 200 } else { 1 }));
            if matches!(i, 1 | 2) {
                return Err(format!("item {i}"));
            }
            Ok(*i)
        });
        assert_eq!(result, Err("item 1".to_string()));
        assert!(started.load(Ordering::Relaxed) < items.len());
        // Without a failure they keep their order, and past the limit there is no answer.
        assert_eq!(each_or_error(&items, far, |i| Ok(*i)), Ok(items.clone()));
        let late = each_or_error(&items, Instant::now(), |i| Ok(*i));
        assert_eq!(late, Err(TRUNCATED.to_string()));
        let near = Instant::now() + Duration::from_millis(20);
        let late = each_or_error(&items, near, |i| {
            std::thread::sleep(Duration::from_millis(5));
            Ok(*i)
        });
        assert_eq!(late, Err(TRUNCATED.to_string()));
    }

    #[test]
    fn changed_lines_deadline_discards_rows_and_skips() {
        let query = Query::PrContext {
            base: "base".into(),
            changed_lines: true,
        };
        let mut f = pending(Path::new("."), &query);
        f.floor = Some(true);
        f.skipped = Some(Skipped {
            python_indentation: 1,
            ..Skipped::default()
        });
        let rows = vec![symbol("a.rs", None, false)];
        let result = finish(f, Ok(rows), Instant::now());
        assert!(result.status == Status::Unknown);
        assert_eq!(result.reason.as_deref(), Some(TRUNCATED));
        assert!(result.symbols.is_none() && result.skipped.is_none() && result.floor.is_none());
        assert_eq!(result.query.scope, Some("changed-lines"));
    }

    #[test]
    fn at_arguments() {
        assert_eq!(
            parse_at("./src/a.rs:12"),
            Ok(Query::At {
                file: "src/a.rs".into(),
                line: 12
            })
        );
        assert!(parse_at("src/a.rs").is_err());
        assert!(parse_at("src/a.rs:0").is_err());
        assert!(parse_at("../a.rs:1").is_err());
        assert!(parse_at("/etc/passwd:1").is_err());
        assert!(parse_at("--x:1").is_err());
    }

    #[test]
    fn values() {
        assert!(check_value("loadConfig").is_ok());
        assert!(check_value("Type::method").is_ok());
        assert!(check_value("--mcp").is_err());
        assert!(check_value("").is_err());
        assert!(check_value("a\nb").is_err());
    }
}
