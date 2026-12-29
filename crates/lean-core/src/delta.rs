//! `lean.delta/v1`: facts about two trees, including an optional disk snapshot.
//!
//! For committed ranges, three git calls: one `rev-parse`, one `diff --raw --numstat -z -M` and one
//! `cat-file --batch`. The work tree and the user's git configuration do not change the result:
//! the diff and the blob reads run against a scratch git directory that borrows only the
//! repository's object store (see [`Isolated`]).

mod manifests;
mod sql;
pub use sql::SqlDelta;

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::scan::{CommentReader, scan_path};
use crate::{MAX_FILE_BYTES, git_notes, git_reason};

/// The marker word `delta` compares.
pub const WORD: &str = "ponytail";
const BINARY_PROBE: usize = 8000;

/// Options that keep user configuration out of every git call `delta` makes.
const GIT_CONFIG: &[&str] = &[
    "-c",
    "core.quotePath=false",
    "-c",
    "color.ui=never",
    "-c",
    "diff.renames=true",
    "-c",
    "diff.renameLimit=0",
    "-c",
    "diff.relative=false",
    "-c",
    "diff.noprefix=false",
    "-c",
    "core.autocrlf=false",
    // GIT_GRAFT_FILE below would otherwise print a deprecation hint on every commit read.
    "-c",
    "advice.graftFileDeprecated=false",
];

/// A range `A..B`; an empty side is `HEAD`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Range {
    pub base: String,
    pub head: String,
}

/// Check only the range syntax. Git interprets the pattern up to the last
/// closing brace, so literal braces in the pattern need not balance.
fn side_ok(mut side: &str) -> bool {
    while let Some((prefix, search)) = side.rsplit_once("^{/") {
        let Some((_, suffix)) = search.rsplit_once('}') else {
            return false;
        };
        if suffix.contains("..") {
            return false;
        }
        side = prefix;
    }
    !side.contains("..")
}

/// Parse `A..B`. `A...B` and a value without `..` are refused.
pub fn parse_range(s: &str) -> Result<Range, String> {
    let mut splits = s.match_indices("..").filter_map(|(i, _)| {
        let (a, b) = (&s[..i], &s[i + 2..]);
        (side_ok(a) && side_ok(b)).then_some((a, b))
    });
    let Some((a, b)) = splits.next() else {
        return Err("expected a range A..B".into());
    };
    if a.ends_with('.') || b.starts_with('.') {
        return Err("A...B (a symmetric difference) is not supported; give A..B".into());
    }
    if splits.next().is_some() {
        return Err("expected a range A..B".into());
    }
    if a.starts_with(":/") || b.starts_with(":/") {
        return Err("a :/text side is not supported; give HEAD^{/text}".into());
    }
    let side = |x: &str| {
        if x.is_empty() {
            "HEAD".to_string()
        } else {
            x.to_string()
        }
    };
    Ok(Range {
        base: side(a),
        head: side(b),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Known,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Change {
    Added,
    Modified,
    Deleted,
    Renamed,
    Type,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FileChange {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_path: Option<String>,
    pub change: Change,
    pub added: Option<u64>,
    pub removed: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Dependency {
    pub manifest: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Unread {
    pub path: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Dependencies {
    pub added: Vec<Dependency>,
    pub removed: Vec<Dependency>,
    pub unread: Vec<Unread>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct MarkerChange {
    pub path: String,
    pub line: usize,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Markers {
    pub word: String,
    pub added: Vec<MarkerChange>,
    pub removed: Vec<MarkerChange>,
    pub unread: Vec<Unread>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Quality {
    pub status: Status,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Totals {
    pub files: usize,
    pub added: u64,
    pub removed: u64,
    pub new_files: usize,
}

/// The `lean.delta/v1` contract.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Delta {
    pub v: u32,
    pub kind: &'static str,
    pub status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub root: String,
    pub base: String,
    pub head: String,
    pub files: Vec<FileChange>,
    pub dependencies: Dependencies,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sql: Option<SqlDelta>,
    pub markers: Markers,
    pub quality: Quality,
    pub totals: Totals,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comments: Option<crate::Comments>,
    /// Extra lines from git (such as its suggested remedy), for stderr. Not in the contract.
    #[serde(skip)]
    pub notes: Vec<String>,
}

impl Delta {
    fn new(root: String, base: String, head: String, comments: bool) -> Self {
        Delta {
            v: 1,
            kind: "lean.delta",
            status: Status::Known,
            reason: None,
            root,
            base,
            head,
            files: Vec::new(),
            dependencies: Dependencies::default(),
            sql: None,
            markers: Markers {
                word: WORD.to_string(),
                added: Vec::new(),
                removed: Vec::new(),
                unread: Vec::new(),
            },
            quality: Quality {
                status: Status::Unknown,
                reason: "not-computed".into(),
            },
            totals: Totals::default(),
            comments: comments.then(crate::Comments::default),
            notes: Vec::new(),
        }
    }

    fn unknown(mut self, reason: String) -> Self {
        self.status = Status::Unknown;
        self.reason = Some(reason);
        self.files.clear();
        self.dependencies = Dependencies::default();
        self.sql = None;
        self.markers.added.clear();
        self.markers.removed.clear();
        self.markers.unread.clear();
        self.totals = Totals::default();
        self
    }

    fn git_failed(self, stderr: &str) -> Self {
        let notes = git_notes(stderr);
        let mut d = self.unknown(format!("git-failed: {}", git_reason(stderr)));
        d.notes = notes;
        d
    }
}

/// Only failures after starting git may be interpreted as revision or object errors.
#[derive(Debug)]
pub enum GitError {
    Spawn(std::io::Error),
    Failed(String),
}

/// A scratch, bare git directory that shares the repository's objects and nothing else: no
/// repository, global or system configuration, no attributes from the work tree,
/// `info/attributes`, `core.attributesFile` or the system, no replace refs and no lazy
/// fetch from a promisor remote. Removed on drop.
pub struct Isolated {
    dir: PathBuf,
    objects: PathBuf,
    /// The top of the work tree: the calls run there, so git itself resolves a relative
    /// (or quoted) entry of the inherited `GIT_ALTERNATE_OBJECT_DIRECTORIES`, which only
    /// locates objects. A bare `GIT_DIR` reads no attributes from the work tree.
    root: PathBuf,
}

fn scratch_error(e: std::io::Error) -> GitError {
    GitError::Failed(format!("scratch tree: {e}"))
}

impl Isolated {
    pub fn new(objects: &Path, format: &str, root: &Path) -> Result<Self, String> {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        // Absolute, since the calls run from the root: a relative TMPDIR would move it.
        let tmp = std::path::absolute(std::env::temp_dir())
            .map_err(|e| format!("scratch git dir: {e}"))?;
        let objects = std::path::absolute(objects).map_err(|e| format!("objects dir: {e}"))?;
        let dir = tmp.join(format!(
            "alean-delta-{}-{nanos}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        // The scratch object store may contain uncommitted file contents.
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .map_err(|e| format!("scratch git dir: {e}"))?;
        let iso = Isolated {
            dir,
            objects,
            root: root.to_path_buf(),
        };
        let config = if format == "sha1" {
            "[core]\n\trepositoryformatversion = 0\n\tbare = true\n".to_string()
        } else {
            format!(
                "[core]\n\trepositoryformatversion = 1\n\tbare = true\n[extensions]\n\tobjectformat = {format}\n"
            )
        };
        let made = std::fs::create_dir(iso.dir.join("objects"))
            .and_then(|_| std::fs::create_dir(iso.dir.join("refs")))
            .and_then(|_| std::fs::write(iso.dir.join("HEAD"), "ref: refs/heads/main\n"))
            .and_then(|_| std::fs::write(iso.dir.join("config"), config));
        made.map_err(|e| format!("scratch git dir: {e}"))?;
        Ok(iso)
    }

    fn command(&self) -> Command {
        let mut c = Command::new("git");
        without_user_config(&mut c);
        for k in [
            "GIT_ATTR_SOURCE",
            "GIT_WORK_TREE",
            "GIT_INDEX_FILE",
            "GIT_COMMON_DIR",
            "GIT_NAMESPACE",
            "GIT_REPLACE_REF_BASE",
            "GIT_EXTERNAL_DIFF",
            "GIT_DIFF_OPTS",
        ] {
            c.env_remove(k);
        }
        c.env("LC_ALL", "C")
            .env("GIT_DIR", &self.dir)
            .env("GIT_OBJECT_DIRECTORY", &self.objects)
            // The default attributes file is looked up under HOME and XDG_CONFIG_HOME, both
            // empty here.
            .env("HOME", &self.dir)
            .env("XDG_CONFIG_HOME", &self.dir)
            .env("GIT_ATTR_NOSYSTEM", "1")
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .env("GIT_GRAFT_FILE", NULL_DEVICE)
            .current_dir(&self.root)
            .args(GIT_CONFIG)
            .args(["-c", &format!("core.attributesFile={NULL_DEVICE}")])
            .args(["-c", "core.bigFileThreshold=512m"]);
        c
    }

    /// Capture into private files so a full pipe cannot block the deadline check.
    fn capture(
        &self,
        command: &mut Command,
        until: Instant,
        optional: bool,
    ) -> Result<Vec<u8>, GitError> {
        if Instant::now() >= until {
            return Err(GitError::Failed("work tree snapshot timed out".into()));
        }
        let stdout = self.dir.join("out");
        let stderr = self.dir.join("err");
        let mut child = command
            .stdout(std::fs::File::create(&stdout).map_err(scratch_error)?)
            .stderr(std::fs::File::create(&stderr).map_err(scratch_error)?)
            .spawn()
            .map_err(GitError::Spawn)?;
        let status = loop {
            if let Some(status) = child.try_wait().map_err(scratch_error)? {
                break status;
            }
            if Instant::now() >= until {
                let _ = child.kill();
                let _ = child.wait();
                return Err(GitError::Failed("work tree snapshot timed out".into()));
            }
            std::thread::sleep(Duration::from_millis(2));
        };
        let err = std::fs::read(stderr).map_err(scratch_error)?;
        if !err.is_empty() || !(status.success() || optional && status.code() == Some(1)) {
            return Err(GitError::Failed(if err.is_empty() {
                format!("snapshot command exited with {status}")
            } else {
                String::from_utf8_lossy(&err).into_owned()
            }));
        }
        std::fs::read(stdout).map_err(scratch_error)
    }

    // Use isolated configuration even when Git checks a racy stat match
    // against the file contents. No external clean filter may run.
    fn diff_files(
        &self,
        index: &OsStr,
        until: Instant,
    ) -> Result<BTreeMap<Vec<u8>, bool>, GitError> {
        let out = self.capture(
            self.command()
                .env("GIT_WORK_TREE", &self.root)
                .env("GIT_INDEX_FILE", index)
                .env("GIT_OPTIONAL_LOCKS", "0")
                .args([
                    "-c",
                    "core.bare=false",
                    "diff-files",
                    "-z",
                    "--name-status",
                    "--no-renames",
                    "--ignore-submodules=all",
                ]),
            until,
            false,
        )?;
        let mut files = BTreeMap::new();
        let mut records = out.split(|&b| b == 0).filter(|r| !r.is_empty());
        while let Some(status) = records.next() {
            let path = records
                .next()
                .ok_or_else(|| GitError::Failed("missing changed path".into()))?;
            files.insert(path.to_vec(), status == b"D");
        }
        Ok(files)
    }

    fn modified(&self, index: &OsStr, until: Instant) -> Result<BTreeMap<Vec<u8>, bool>, GitError> {
        let mut files = self.diff_files(index, until)?;
        if files.is_empty() {
            return Ok(files);
        }
        let mut names = Vec::new();
        for path in files.keys() {
            names.extend_from_slice(path);
            names.push(0);
        }
        let input = self.dir.join("names");
        std::fs::write(&input, names).map_err(scratch_error)?;
        let attrs = self.capture(
            self.command()
                .env("GIT_WORK_TREE", &self.root)
                .env("GIT_INDEX_FILE", index)
                .args([
                    "-c",
                    "core.bare=false",
                    "check-attr",
                    "-z",
                    "--stdin",
                    "filter",
                ])
                .stdin(std::fs::File::open(input).map_err(scratch_error)?),
            until,
            false,
        )?;
        let fields: Vec<_> = attrs.split(|&b| b == 0).collect();
        let filtered: Vec<_> = fields
            .as_chunks::<3>()
            .0
            .iter()
            .filter(|a| !matches!(a[2], b"unspecified" | b"unset"))
            .map(|a| a[0])
            .collect();
        if !filtered.is_empty() {
            // A freshly smudged file may have the same timestamp as the index.
            // Git then compares content even if all stat fields match. Without
            // the clean filter this is a false change. Ask Git for stat-only
            // changes using a later timestamp on a private index copy. Never
            // relax the racy check on ordinary files, including same-size edits.
            let copy = self.dir.join("stat-index");
            std::fs::copy(index, &copy).map_err(scratch_error)?;
            let later = std::time::SystemTime::now() + Duration::from_secs(2);
            std::fs::File::open(&copy)
                .and_then(|f| f.set_modified(later))
                .map_err(scratch_error)?;
            let stat = self.diff_files(copy.as_os_str(), until)?;
            for path in filtered {
                if !stat.contains_key(path) {
                    files.remove(path);
                } else if files.get(path) == Some(&false) {
                    // Raw smudged bytes cannot tell a touch from an edit.
                    // A deletion has no content to clean and remains knowable.
                    return Err(GitError::Failed(format!(
                        "cannot verify filtered file {:?} after a stat change. Run git status to refresh an unchanged file or git add to stage an edit",
                        OsStr::from_bytes(path)
                    )));
                }
            }
        }
        Ok(files)
    }

    /// Use index mode and blob for clean paths. Only changed and untracked paths
    /// need conversion and hashing. Return the tree and the nested repositories skipped.
    pub fn worktree(&mut self, until: Instant) -> Result<(String, usize), GitError> {
        let local = || {
            let mut c = local_git(&self.root);
            c.env("GIT_OPTIONAL_LOCKS", "0")
                .args(["-c", "core.fsmonitor=false"]);
            c
        };
        // Apply only checkout metadata settings to both diff-files and
        // update-index. Git normalizes boolean values. No checkout happens
        // here, so suppress round-trip warnings, not other diagnostics.
        let flags = self.capture(
            local().args([
                "config",
                "--bool",
                "--get-regexp",
                r"^core\.(filemode|symlinks|trustctime)$",
            ]),
            until,
            true,
        )?;
        let stat = self.capture(
            local().args(["config", "--get", "core.checkStat"]),
            until,
            true,
        )?;
        let mut settings = String::from("[core]\nsafecrlf = false\n");
        for line in String::from_utf8_lossy(&flags).lines() {
            let Some((key, value)) = line.strip_prefix("core.").and_then(|s| s.split_once(' '))
            else {
                return Err(GitError::Failed("invalid checkout setting".into()));
            };
            if !matches!(key, "filemode" | "symlinks" | "trustctime")
                || !matches!(value, "true" | "false")
            {
                return Err(GitError::Failed("unexpected checkout setting".into()));
            }
            settings.push_str(&format!("{key} = {value}\n"));
        }
        if stat.eq_ignore_ascii_case(b"minimal\n") {
            settings.push_str("checkStat = minimal\n");
        }
        std::fs::OpenOptions::new()
            .append(true)
            .open(self.dir.join("config"))
            .and_then(|mut config| config.write_all(settings.as_bytes()))
            .map_err(scratch_error)?;
        let mut excludes = std::ffi::OsString::from("core.excludesFile=");
        let value = self.capture(&mut excludes_query(&self.root), until, true)?;
        excludes.push(excludes_path(&value));
        let others = self.capture(
            local().arg("-c").arg(excludes).args([
                "ls-files",
                "-z",
                "--others",
                "--exclude-standard",
            ]),
            until,
            false,
        )?;
        let mut paths = Vec::new();
        let mut skipped = 0;
        let scratch = self.dir.canonicalize().map_err(scratch_error)?;
        let root = self.root.canonicalize().map_err(scratch_error)?;
        for path in others.split(|&b| b == 0).filter(|p| !p.is_empty()) {
            if root.join(OsStr::from_bytes(path)).starts_with(&scratch) {
                continue;
            }
            if path.ends_with(b"/") {
                skipped += 1;
                continue;
            }
            paths.extend_from_slice(path);
            paths.push(0);
        }

        let index = self.capture(
            local().args(["rev-parse", "--path-format=absolute", "--git-path", "index"]),
            until,
            false,
        )?;
        let index = OsStr::from_bytes(index.strip_suffix(b"\n").unwrap_or(&index));
        let modified = self.modified(index, until)?;
        for (path, deleted) in &modified {
            if !deleted {
                paths.extend_from_slice(path);
                paths.push(0);
            }
        }

        let tracked = self.capture(local().args(["ls-files", "--stage", "-z"]), until, false)?;
        let mut cached = Vec::new();
        for record in tracked.split(|&b| b == 0).filter(|r| !r.is_empty()) {
            let tab = record
                .iter()
                .position(|&b| b == b'\t')
                .ok_or_else(|| GitError::Failed("invalid staged path".into()))?;
            if !record[..tab].ends_with(b" 0") {
                return Err(GitError::Failed(
                    "unmerged index, resolve conflicts first".into(),
                ));
            }
            // Seed modified entries too: with fileMode off Git needs the old
            // index mode when updating content. Omit deletions before additions.
            if modified.get(&record[tab + 1..]) != Some(&true) {
                cached.extend_from_slice(record);
                cached.push(0);
            }
        }
        let autocrlf = self.capture(
            local().args(["config", "--get", "core.autocrlf"]),
            until,
            true,
        )?;
        let autocrlf = std::str::from_utf8(&autocrlf).unwrap_or("").trim();
        let autocrlf = if autocrlf.is_empty() {
            "false"
        } else {
            autocrlf
        };
        let source = std::mem::replace(&mut self.objects, self.dir.join("objects"));
        std::fs::create_dir(self.dir.join("info")).map_err(scratch_error)?;
        std::fs::write(self.dir.join("info/attributes"), b"* -filter\n").map_err(scratch_error)?;
        let input = self.dir.join("paths");
        for (data, args) in [
            (cached, &["-z", "--index-info"][..]),
            (paths, &["--add", "--remove", "-z", "--stdin"][..]),
        ] {
            if data.is_empty() {
                continue;
            }
            std::fs::write(&input, data).map_err(scratch_error)?;
            self.capture(
                self.command()
                    .env("GIT_WORK_TREE", &self.root)
                    .args([
                        "-c",
                        "core.bare=false",
                        "-c",
                        &format!("core.autocrlf={autocrlf}"),
                        "update-index",
                    ])
                    .args(args)
                    .stdin(std::fs::File::open(&input).map_err(scratch_error)?),
                until,
                false,
            )?;
        }
        // The cached blobs live in the original store. Attach it only after writes.
        let tree = self.capture(
            self.command().args(["write-tree", "--missing-ok"]),
            until,
            false,
        )?;
        let info = self.objects.join("info");
        std::fs::create_dir_all(&info).map_err(scratch_error)?;
        std::os::unix::fs::symlink(source, self.dir.join("source")).map_err(scratch_error)?;
        std::fs::write(info.join("alternates"), b"../source\n").map_err(scratch_error)?;
        let id = String::from_utf8_lossy(&tree).trim().to_owned();
        if !is_object_id(&id) {
            return Err(GitError::Failed("invalid work tree id".into()));
        }
        Ok((id, skipped))
    }

    pub fn run(&self, args: &[&str]) -> Result<Vec<u8>, GitError> {
        let out = self
            .command()
            .args(args)
            .output()
            .map_err(GitError::Spawn)?;
        if out.status.success() {
            Ok(out.stdout)
        } else {
            Err(GitError::Failed(
                String::from_utf8_lossy(&out.stderr).trim().to_string(),
            ))
        }
    }
}

impl Drop for Isolated {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[cfg(windows)]
const NULL_DEVICE: &str = "NUL";
#[cfg(not(windows))]
const NULL_DEVICE: &str = "/dev/null";

/// Keeps the user's git configuration out of `c`: no system or global file and no configuration
/// from the environment, so neither a setting nor an unreadable file or include there changes an
/// answer. The repository's own configuration still applies. None of the user's `safe.directory`
/// entries pass on: a repository owned by another user fails git's ownership check unless
/// `ALEAN_SAFE_DIRECTORY` lists it (#70, [`trusted_directories`]). A
/// bare repository is used only when named (`GIT_DIR`), whatever the user set, and a transport
/// policy of the user's configuration goes too, so no git transport is allowed: a lazy fetch from
/// a promisor remote cannot reach it. No `GIT_TRACE*` variable passes on either: a trace on stderr
/// quotes the arguments among git's own messages, which alean reads (#71).
pub(crate) fn without_user_config(c: &mut Command) -> &mut Command {
    // Before git 2.32 GIT_CONFIG_GLOBAL is ignored and the global file is looked up under
    // HOME and XDG_CONFIG_HOME; a path below the null device is no file.
    git_env_without_user_config(c)
        .env("HOME", NULL_DEVICE)
        .env("XDG_CONFIG_HOME", NULL_DEVICE)
}

/// [`without_user_config`] through the environment only, for a child that starts git itself
/// (the quality engine, #69). `HOME` and `XDG_CONFIG_HOME` stay, so git before 2.32, which
/// ignores `GIT_CONFIG_GLOBAL`, still reads the global file there.
pub fn git_env_without_user_config(c: &mut Command) -> &mut Command {
    with_config(c, &[])
}

/// The environment of the engine that `--quality` starts (#69): [`git_env_without_user_config`],
/// and the trees as alean's own reads see them: no replace refs or graft file, and no attributes
/// but the repository's own, since its `git archive` reads them and it keeps `HOME`.
pub fn engine_git_env(c: &mut Command) -> &mut Command {
    // A repository's `tar.umask` could make the trees the engine extracts read-only, and so
    // not removable after the run.
    let extra = [
        NO_REPLACE_REFS,
        ("core.attributesFile", NULL_DEVICE),
        ("tar.umask", "0022"),
    ];
    without_replacements(with_config(c, &extra))
        .env_remove("GIT_ATTR_SOURCE")
        .env("GIT_ATTR_NOSYSTEM", "1")
}

/// On some older git (reported for 2.39; 2.47 and later keep the variable) a repository's
/// `core.useReplaceRefs=true`, read after the environment, turns replace refs back on despite
/// `GIT_NO_REPLACE_OBJECTS`; a command-line entry wins over the repository's.
const NO_REPLACE_REFS: (&str, &str) = ("core.useReplaceRefs", "false");

/// No replace refs and no legacy graft file: the objects as committed. Pair it with
/// [`NO_REPLACE_REFS`].
fn without_replacements(c: &mut Command) -> &mut Command {
    c.env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_GRAFT_FILE", NULL_DEVICE)
        .env_remove("GIT_REPLACE_REF_BASE")
}

/// [`git_env_without_user_config`] with `extra` configuration entries after its own.
fn with_config<'a>(c: &'a mut Command, extra: &[(&str, &str)]) -> &'a mut Command {
    for k in ["GIT_CONFIG", "GIT_CONFIG_PARAMETERS"] {
        c.env_remove(k);
    }
    // The count below already hides the user's entries from git; a child that is not git gets
    // none either.
    for (k, _) in std::env::vars_os() {
        let b = k.as_encoded_bytes();
        if b.starts_with(b"GIT_TRACE")
            || b.starts_with(b"GIT_CONFIG_KEY_")
            || b.starts_with(b"GIT_CONFIG_VALUE_")
        {
            c.env_remove(k);
        }
    }
    c.env("GIT_CONFIG_NOSYSTEM", "1")
        // git 2.38 reads the system file for its ownership check despite GIT_CONFIG_NOSYSTEM.
        .env("GIT_CONFIG_SYSTEM", NULL_DEVICE)
        .env("GIT_CONFIG_GLOBAL", NULL_DEVICE)
        .env("GIT_NO_LAZY_FETCH", "1")
        // An empty allow list admits no transport, so a lazy fetch cannot reach a remote
        // even on a git too old to know GIT_NO_LAZY_FETCH (added in git 2.45).
        .env("GIT_ALLOW_PROTOCOL", "");
    // No bare repository found by discovery: its configuration (core.worktree) would apply.
    // Command-line scope like `-c`, and the count replaces any of the user's entries.
    let entries = [("safe.bareRepository", "explicit")];
    let mut n = 0;
    for (k, v) in entries.iter().chain(extra) {
        c.env(format!("GIT_CONFIG_KEY_{n}"), k)
            .env(format!("GIT_CONFIG_VALUE_{n}"), v);
        n += 1;
    }
    // The user's own trust, in the same scope; git honors it there from 2.38. The list itself
    // stays out of the child: beside its entries it would take the room of the environment twice.
    for dir in trusted_directories(std::env::var_os("ALEAN_SAFE_DIRECTORY").as_deref()) {
        c.env(format!("GIT_CONFIG_KEY_{n}"), "safe.directory")
            .env(format!("GIT_CONFIG_VALUE_{n}"), dir);
        n += 1;
    }
    c.env_remove("ALEAN_SAFE_DIRECTORY");
    c.env("GIT_CONFIG_COUNT", n.to_string())
}

/// The `safe.directory` entries of `ALEAN_SAFE_DIRECTORY` (#70), separated like `PATH`: each
/// absolute path, and `*` for every repository. A relative or empty entry is left out, since git
/// would resolve it against no fixed directory.
pub fn trusted_directories(var: Option<&std::ffi::OsStr>) -> Vec<PathBuf> {
    let Some(var) = var else { return Vec::new() };
    std::env::split_paths(var)
        .filter(|p| p.is_absolute() || p.as_os_str() == "*")
        .collect()
}

/// Whether the object store belongs to a partial clone: it holds promisor packs.
fn is_partial_clone(objects: &Path) -> bool {
    std::fs::read_dir(objects.join("pack")).is_ok_and(|rd| {
        rd.flatten()
            .any(|e| e.path().extension().is_some_and(|x| x == "promisor"))
    })
}

pub fn is_object_id(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Query only the effective user ignore path, with repository settings taking
/// precedence. Run under the caller's deadline after isolated repository discovery.
/// Exit 1 with no diagnostic means unset. Never pass this environment to a listing.
pub fn excludes_query(dir: &Path) -> Command {
    let mut c = Command::new("git");
    // Reset global ownership exceptions before with_config adds explicit trust.
    without_replacements(with_config(
        &mut c,
        &[NO_REPLACE_REFS, ("safe.directory", "")],
    ))
    .env("LC_ALL", "C")
    .env("GIT_OPTIONAL_LOCKS", "0")
    .arg("-C")
    .arg(dir)
    .args([
        "-c",
        "core.fsmonitor=false",
        "config",
        "-z",
        "--path",
        "--get",
        "core.excludesFile",
    ]);
    if let Some(file) = std::env::var_os("GIT_CONFIG_GLOBAL") {
        c.env("GIT_CONFIG_GLOBAL", file);
    } else {
        c.env_remove("GIT_CONFIG_GLOBAL");
    }
    c
}

/// Decode the NUL-terminated query result, or Git's default for an unset key.
/// Supply this path as core.excludesFile only to isolated work-tree listings.
pub fn excludes_path(stdout: &[u8]) -> PathBuf {
    if let Some(path) = stdout.strip_suffix(&[0]) {
        return PathBuf::from(OsStr::from_bytes(path));
    }
    let config_home = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|s| !s.is_empty())
                .map(|h| PathBuf::from(h).join(".config"))
        });
    config_home.map_or_else(|| PathBuf::from(NULL_DEVICE), |p| p.join("git/ignore"))
}

/// git in the user's repository: no replace refs and no user configuration (and so no lazy fetch
/// from a promisor remote), so it answers from the local, committed history only.
pub fn local_git(dir: &Path) -> Command {
    let mut c = Command::new("git");
    let (k, v) = NO_REPLACE_REFS;
    without_replacements(without_user_config(&mut c))
        .env("LC_ALL", "C")
        .args(["-c", &format!("{k}={v}")])
        .arg("-C")
        .arg(dir);
    c
}

/// The output of `git rev-parse`, stdout also when it failed: it prints each answer before it
/// reads the next argument.
fn rev_parse(dir: &Path, args: &[&str]) -> std::io::Result<(bool, Vec<u8>, String)> {
    let out = local_git(dir).args(GIT_CONFIG).args(args).output()?;
    let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
    Ok((out.status.success(), out.stdout, err))
}

/// One entry of `git diff --raw`.
#[derive(Debug, Clone)]
struct Raw {
    old_mode: String,
    new_mode: String,
    old_id: String,
    new_id: String,
    status: u8,
    path: String,
    old_path: Option<String>,
}

pub fn is_blob_mode(mode: &str) -> bool {
    mode == "100644" || mode == "100755"
}

/// Lines added and removed; `None` for a binary file.
type Counts = (Option<u64>, Option<u64>);

/// One side of a changed entry.
#[derive(Clone, Copy)]
enum Side<'a> {
    /// The entry does not exist on this side.
    Absent,
    Content(&'a [u8]),
    /// The entry exists but its content is not read: `symlink`, `submodule` or `too-large`.
    Unread(&'static str),
}

impl<'a> Side<'a> {
    fn text(self) -> Result<Option<&'a str>, &'static str> {
        match self {
            Self::Absent => Ok(None),
            Self::Unread(reason) => Err(reason),
            Self::Content(bytes) => {
                if let Some(reason) = unreadable(bytes) {
                    return Err(reason);
                }
                std::str::from_utf8(bytes)
                    .map(Some)
                    .map_err(|_| "not-utf-8")
            }
        }
    }
}

/// A manifest path with its old and new side.
type ManifestSides<'a> = Vec<(&'a str, Side<'a>, Side<'a>)>;

/// Blob content by object id; `None` for a blob over `MAX_FILE_BYTES`, which is not kept.
pub type Blobs = BTreeMap<String, Option<Vec<u8>>>;

/// Parse the `-z` output of `diff --raw --numstat`: raw records, then numstat records.
fn parse_diff(out: &[u8]) -> Result<(Vec<Raw>, Vec<Counts>), String> {
    let mut tok = out.split(|&b| b == 0).peekable();
    let text = |t: &[u8]| String::from_utf8_lossy(t).into_owned();
    let mut raws = Vec::new();
    let mut nums = Vec::new();
    while let Some(t) = tok.next() {
        if t.is_empty() {
            continue;
        }
        if t[0] == b':' {
            let head = text(&t[1..]);
            let f: Vec<&str> = head.split(' ').collect();
            if f.len() != 5 {
                return Err("unexpected raw diff record".into());
            }
            let status = f[4].as_bytes()[0];
            let first = text(tok.next().ok_or("raw record without a path")?);
            let (path, old_path) = if matches!(status, b'R' | b'C') {
                let second = text(tok.next().ok_or("rename without a new path")?);
                (second, Some(first))
            } else {
                (first, None)
            };
            raws.push(Raw {
                old_mode: f[0].into(),
                new_mode: f[1].into(),
                old_id: f[2].into(),
                new_id: f[3].into(),
                status,
                path,
                old_path,
            });
        } else {
            let line = text(t);
            let mut parts = line.splitn(3, '\t');
            let num = |s: Option<&str>| -> Result<Option<u64>, String> {
                match s {
                    Some("-") => Ok(None),
                    Some(n) => n.parse().map(Some).map_err(|_| "bad numstat count".into()),
                    None => Err("short numstat record".into()),
                }
            };
            let a = num(parts.next())?;
            let r = num(parts.next())?;
            if parts.next().unwrap_or("").is_empty() {
                // A rename: the old and the new path follow as their own tokens.
                tok.next();
                tok.next();
            }
            nums.push((a, r));
        }
    }
    if nums.len() != raws.len() {
        return Err("raw and numstat records do not match".into());
    }
    Ok((raws, nums))
}

/// Read blobs by object id through one `git cat-file --batch`. The request is written from
/// its own thread so neither pipe can fill while the other waits. A blob over
/// [`MAX_FILE_BYTES`] is `None`. Reading stops with an error at `until`.
pub fn read_blobs(
    git: &Isolated,
    ids: &BTreeSet<String>,
    until: Option<Instant>,
) -> Result<Blobs, GitError> {
    let mut out = BTreeMap::new();
    if ids.is_empty() {
        return Ok(out);
    }
    let mut child = git
        .command()
        .args(["cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(GitError::Spawn)?;
    let mut stdin = child.stdin.take().expect("piped stdin");
    let request: String = ids.iter().map(|id| format!("{id}\n")).collect();
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(request.as_bytes());
    });
    let mut stderr = child.stderr.take().expect("piped stderr");
    let err_reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = stderr.read_to_string(&mut s);
        s
    });
    let mut reader = BufReader::new(child.stdout.take().expect("piped stdout"));
    let mut failure = None;
    for id in ids {
        if until.is_some_and(|u| Instant::now() >= u) {
            failure = Some("the time limit was reached".to_string());
            break;
        }
        let mut header = String::new();
        if !matches!(reader.read_line(&mut header), Ok(n) if n > 0) {
            failure = Some("cat-file ended early".to_string());
            break;
        }
        let f: Vec<&str> = header.trim_end().split(' ').collect();
        if f.len() != 3 || f[0] != id || f[1] != "blob" {
            failure = Some(format!("cat-file did not return blob {id}"));
            break;
        }
        let Ok(size) = f[2].parse::<usize>() else {
            failure = Some("bad cat-file size".to_string());
            break;
        };
        if size as u64 > MAX_FILE_BYTES {
            // Drain it without keeping it: only its size matters.
            let want = size as u64 + 1;
            match std::io::copy(&mut (&mut reader).take(want), &mut std::io::sink()) {
                Ok(n) if n == want => {}
                Ok(_) => {
                    failure = Some("cat-file ended early".to_string());
                    break;
                }
                Err(e) => {
                    failure = Some(e.to_string());
                    break;
                }
            }
            out.insert(id.clone(), None);
            continue;
        }
        let mut buf = vec![0u8; size + 1];
        if let Err(e) = reader.read_exact(&mut buf) {
            failure = Some(e.to_string());
            break;
        }
        buf.pop();
        out.insert(id.clone(), Some(buf));
    }
    // Every failure above breaks out to here. Close our end of stdout first, so git exits
    // and a writer blocked on a full stdin returns.
    drop(reader);
    let _ = writer.join();
    let status = child.wait().map_err(|e| GitError::Failed(e.to_string()))?;
    let err = err_reader.join().unwrap_or_default();
    if let Some(f) = failure {
        return Err(GitError::Failed(if err.trim().is_empty() {
            f
        } else {
            err
        }));
    }
    if !status.success() {
        return Err(GitError::Failed(err));
    }
    Ok(out)
}

/// Why blob content cannot be scanned, as in the L1 ledger.
fn unreadable(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() as u64 > MAX_FILE_BYTES {
        Some("too-large")
    } else if bytes[..bytes.len().min(BINARY_PROBE)].contains(&0) {
        Some("binary")
    } else {
        None
    }
}

fn base_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Manifests that changed but are not read.
fn unsupported_manifest(name: &str) -> bool {
    name == "Gemfile"
        || name == "pom.xml"
        || name.starts_with("build.gradle")
        || (name.starts_with("requirements") && name.ends_with(".txt"))
}

fn supported_manifest(name: &str) -> bool {
    matches!(
        name,
        "Cargo.toml" | "package.json" | "pyproject.toml" | "go.mod" | "Package.swift"
    )
}

/// PEP 503 name normalization, applied to the name part of a requirement string.
fn pep508_name(req: &str) -> Option<String> {
    let name: String = req
        .trim()
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .collect();
    if name.is_empty() {
        return None;
    }
    let mut out = String::new();
    let mut sep = false;
    for c in name.chars() {
        if matches!(c, '-' | '_' | '.') {
            sep = true;
        } else {
            if sep && !out.is_empty() {
                out.push('-');
            }
            sep = false;
            out.push(c.to_ascii_lowercase());
        }
    }
    Some(out)
}

/// Dependency names declared in one manifest; `Err` when it does not parse.
fn manifest_names(name: &str, text: &str) -> Result<BTreeSet<String>, ()> {
    let mut names = BTreeSet::new();
    // A dependency field of the wrong type is unreadable, not empty.
    let bad = std::cell::Cell::new(false);
    match name {
        "go.mod" => return manifests::go_modules(text),
        "Package.swift" => return manifests::swift_packages(text),
        "Cargo.toml" => {
            let v: toml::Table = text.parse().map_err(|_| ())?;
            // `dev_dependencies` and `build_dependencies` are the legacy spellings Cargo still reads.
            const TABLES: [&str; 5] = [
                "dependencies",
                "dev-dependencies",
                "build-dependencies",
                "dev_dependencies",
                "build_dependencies",
            ];
            let mut add = |t: &toml::Table| {
                for k in TABLES {
                    match t.get(k) {
                        Some(toml::Value::Table(d)) => names.extend(d.keys().cloned()),
                        Some(_) => bad.set(true),
                        None => {}
                    }
                }
            };
            add(&v);
            match v.get("workspace") {
                Some(toml::Value::Table(w)) => add(w),
                Some(_) => bad.set(true),
                None => {}
            }
            match v.get("target") {
                Some(toml::Value::Table(targets)) => {
                    for t in targets.values() {
                        match t {
                            toml::Value::Table(t) => add(t),
                            _ => bad.set(true),
                        }
                    }
                }
                Some(_) => bad.set(true),
                None => {}
            }
        }
        "package.json" => {
            let v: serde_json::Value = serde_json::from_str(text).map_err(|_| ())?;
            if !v.is_object() {
                return Err(());
            }
            for k in [
                "dependencies",
                "devDependencies",
                "peerDependencies",
                "optionalDependencies",
            ] {
                match v.get(k) {
                    Some(serde_json::Value::Object(o)) => names.extend(o.keys().cloned()),
                    Some(_) => bad.set(true),
                    None => {}
                }
            }
        }
        "pyproject.toml" => {
            let v: toml::Table = text.parse().map_err(|_| ())?;
            let mut add_list = |l: &toml::Value| match l {
                toml::Value::Array(a) => {
                    for r in a {
                        match r {
                            toml::Value::String(r) => match pep508_name(r) {
                                Some(n) => {
                                    names.insert(n);
                                }
                                None => bad.set(true),
                            },
                            // A table entry (`{ include-group = ... }`) names no dependency.
                            toml::Value::Table(_) => {}
                            _ => bad.set(true),
                        }
                    }
                }
                _ => bad.set(true),
            };
            let mut tables = Vec::new();
            match v.get("project") {
                Some(toml::Value::Table(p)) => {
                    if let Some(d) = p.get("dependencies") {
                        add_list(d);
                    }
                    if let Some(o) = p.get("optional-dependencies") {
                        tables.push(o);
                    }
                }
                Some(_) => tables.push(&toml::Value::Boolean(false)),
                None => {}
            }
            if let Some(g) = v.get("dependency-groups") {
                tables.push(g);
            }
            for t in tables {
                match t {
                    toml::Value::Table(t) => t.values().for_each(&mut add_list),
                    _ => bad.set(true),
                }
            }
        }
        _ => return Err(()),
    }
    if bad.get() { Err(()) } else { Ok(names) }
}

/// Markers of one blob, as (line, text).
fn markers_of(
    bytes: &[u8],
    path: &str,
    reader: Option<CommentReader>,
    comments: &mut Option<crate::Comments>,
) -> Vec<(usize, String)> {
    let (hits, fallback) = scan_path(bytes, WORD, path, reader);
    let markers: Vec<_> = hits
        .into_iter()
        .filter_map(|h| h.marker.map(|t| (h.line, t)))
        .collect();
    if let Some(coverage) = comments
        && !markers.is_empty()
        && fallback
    {
        coverage.unsupported_files.insert(path.to_string());
    }
    markers
}

/// Markers whose text occurs more often in `a` than in `b`; the first ones by line.
fn excess(a: &[(usize, String)], b: &[(usize, String)], path: &str) -> Vec<MarkerChange> {
    let mut left: BTreeMap<&str, usize> = BTreeMap::new();
    for (_, t) in b {
        *left.entry(t.as_str()).or_default() += 1;
    }
    let mut out = Vec::new();
    for (line, t) in a {
        match left.get_mut(t.as_str()) {
            Some(n) if *n > 0 => *n -= 1,
            _ => out.push(MarkerChange {
                path: path.to_string(),
                line: *line,
                text: t.clone(),
            }),
        }
    }
    out
}

/// A failed read in a partial clone: name the cause and the next step, since `delta`
/// never fetches.
fn partial_hint(mut d: Delta, objects: &str, base: &str, head: &str) -> Delta {
    if is_partial_clone(Path::new(objects)) {
        d.notes.push(format!(
            "this is a partial clone and objects of the range are not local; alean does not \
             fetch. Fetch them first, for example: git -C '{}' diff --numstat {base} {head} >/dev/null",
            d.root.replace('\'', "'\\''")
        ));
    }
    d
}

/// Build `lean.delta/v1` for `range` in the repository containing `cwd`.
pub fn delta(cwd: &Path, range: &Range, comments: Option<CommentReader>) -> Delta {
    compare(cwd, range, comments, false)
}

pub fn worktree_delta(cwd: &Path, base: &str, comments: Option<CommentReader>) -> Delta {
    let range = Range {
        base: base.into(),
        head: base.into(),
    };
    let mut d = compare(cwd, &range, comments, true);
    d.head = "WORKTREE".into();
    d
}

fn compare(cwd: &Path, range: &Range, comments: Option<CommentReader>, worktree: bool) -> Delta {
    let cwd_s = cwd.to_string_lossy().into_owned();
    let empty = Delta::new(
        cwd_s,
        range.base.clone(),
        range.head.clone(),
        comments.is_some(),
    );
    let base_rev = format!("{}^{{commit}}", range.base);
    let head_rev = format!("{}^{{commit}}", range.head);
    // `--end-of-options` keeps a revision that starts with `-` from reading as an option, and
    // the final `--` an unresolved one with a wildcard from reading as a path.
    let (ok, parsed, e) = match rev_parse(
        cwd,
        &[
            "rev-parse",
            "--show-toplevel",
            "--path-format=absolute",
            "--git-path",
            "objects",
            "--show-object-format",
            "--end-of-options",
            &base_rev,
            &head_rev,
            "--",
        ],
    ) {
        Err(e) => return empty.unknown(crate::spawn_failure(&e)),
        Ok(r) => r,
    };
    // The root is also passed to quality as a path. A replacement character
    // could select a different repository or object store.
    let Ok(text) = std::str::from_utf8(&parsed) else {
        return empty.unknown(
            "git-failed: non-UTF-8 repository path, use a UTF-8 work tree and object directory"
                .into(),
        );
    };
    // Records end at LF alone: a path may hold a carriage return, which `lines` would drop.
    let lines: Vec<&str> = match text.strip_suffix('\n') {
        Some(t) => t.split('\n').collect(),
        None if text.is_empty() => Vec::new(),
        None => text.split('\n').collect(),
    };
    // git prints the repository's three lines and `--end-of-options` before it reads a revision,
    // so a failure after them is a revision's, named by how many revisions it printed after the
    // marker, counted from the end since a path may hold a newline. git's message is not read
    // for it: git may change or cut the quoted revision, and a search can quote any message
    // (#71).
    let marker = lines.iter().rposition(|l| *l == "--end-of-options");
    if !ok {
        if let Some(m) = marker.filter(|m| *m >= 3 && lines.len() - m <= 2) {
            let which = if lines.len() - m == 1 {
                &range.base
            } else {
                &range.head
            };
            // git's lines name the cause, such as an ambiguous short id and its candidates, or
            // a HEAD that is on no branch.
            let mut u = empty.unknown(format!("unknown-revision: {which}"));
            u.notes = e
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(str::to_string)
                .collect();
            return u;
        }
        if lines.is_empty() && crate::not_a_work_tree(&e) {
            return empty.unknown("not-a-git-work-tree".into());
        }
        return empty.git_failed(&e);
    }
    let [root, objects, format, "--end-of-options", base, head, "--"] = lines[..] else {
        return empty.unknown("git-failed: rev-parse returned unexpected output".into());
    };
    // A negated side (`^X`) resolves to `^<id>`, which `git diff` would read as a reversed range.
    for (side, id) in [(&range.base, base), (&range.head, head)] {
        if !is_object_id(id) {
            return empty.unknown(format!("unknown-revision: {side}"));
        }
    }
    let mut d = Delta::new(
        root.to_string(),
        base.to_string(),
        head.to_string(),
        comments.is_some(),
    );
    let mut git = match Isolated::new(Path::new(objects), format, Path::new(root)) {
        Ok(g) => g,
        Err(e) => return d.unknown(format!("git-failed: {e}")),
    };

    let snapshot;
    let head = if worktree {
        snapshot = match git.worktree(Instant::now() + Duration::from_secs(30)) {
            Ok((id, _)) => id,
            Err(GitError::Spawn(e)) => return d.unknown(crate::spawn_failure(&e)),
            Err(GitError::Failed(e)) => return d.git_failed(&e),
        };
        &snapshot
    } else {
        head
    };
    let diff = match git.run(&[
        "diff",
        "--raw",
        "--numstat",
        "-z",
        "-M",
        "--no-abbrev",
        "--no-ext-diff",
        "--no-textconv",
        "--no-color",
        "--no-relative",
        "--ignore-submodules=none",
        "--diff-algorithm=myers",
        base,
        head,
        "--",
    ]) {
        Err(GitError::Spawn(e)) => return d.unknown(crate::spawn_failure(&e)),
        Err(GitError::Failed(e)) if worktree => return d.git_failed(&e),
        Err(GitError::Failed(e)) => return partial_hint(d.git_failed(&e), objects, base, head),
        Ok(out) => out,
    };
    let (raws, nums) = match parse_diff(&diff) {
        Ok(p) => p,
        Err(e) => return d.unknown(format!("git-failed: {e}")),
    };

    // Which blobs are needed: both sides of every changed regular file, for markers and
    // manifests. Symlinks and submodules are not blobs to scan.
    let zero = |id: &str| id.bytes().all(|b| b == b'0');
    let mut ids = BTreeSet::new();
    for r in &raws {
        if is_blob_mode(&r.old_mode) && !zero(&r.old_id) {
            ids.insert(r.old_id.clone());
        }
        if is_blob_mode(&r.new_mode) && !zero(&r.new_id) {
            ids.insert(r.new_id.clone());
        }
    }
    let blobs = match read_blobs(&git, &ids, None) {
        Ok(b) => b,
        Err(GitError::Spawn(e)) => return d.unknown(crate::spawn_failure(&e)),
        Err(GitError::Failed(e)) if worktree => return d.git_failed(&e),
        Err(GitError::Failed(e)) => return partial_hint(d.git_failed(&e), objects, base, head),
    };
    let side = |mode: &str, id: &str| -> Side {
        if zero(id) {
            Side::Absent
        } else if is_blob_mode(mode) {
            match blobs.get(id) {
                Some(Some(b)) => Side::Content(b),
                Some(None) => Side::Unread("too-large"),
                None => Side::Unread("missing"),
            }
        } else if mode == "160000" {
            Side::Unread("submodule")
        } else {
            Side::Unread("symlink")
        }
    };
    // Markers read code only: a symlink or submodule side holds none.
    // A side that exists but is not read (a symlink, a submodule, an oversized blob) makes the
    // file's markers unread, so a file that becomes a symlink does not lose its markers
    // silently. An entry with no content on either side holds no markers and is skipped.
    fn marker_side(s: Side<'_>) -> Result<Option<&[u8]>, &'static str> {
        match s {
            Side::Absent => Ok(None),
            Side::Content(b) => match unreadable(b) {
                Some(r) => Err(r),
                None => Ok(Some(b)),
            },
            Side::Unread(r) => Err(r),
        }
    }
    let has_content = |s: &Side| matches!(s, Side::Content(_) | Side::Unread("too-large"));

    for (r, (added, removed)) in raws.iter().zip(&nums) {
        let change = match r.status {
            b'A' => Change::Added,
            b'D' => Change::Deleted,
            b'R' | b'C' => Change::Renamed,
            b'T' => Change::Type,
            _ => Change::Modified,
        };
        d.totals.files += 1;
        d.totals.added += added.unwrap_or(0);
        d.totals.removed += removed.unwrap_or(0);
        if change == Change::Added {
            d.totals.new_files += 1;
        }
        d.files.push(FileChange {
            path: r.path.clone(),
            old_path: r.old_path.clone(),
            change,
            added: *added,
            removed: *removed,
        });

        let old_path = r.old_path.as_deref().unwrap_or(&r.path);
        let old = side(&r.old_mode, &r.old_id);
        let new = side(&r.new_mode, &r.new_id);

        // Markers: the multiset of marker texts per file.
        let scan = has_content(&old) || has_content(&new);
        if scan {
            let mut markers = |side, path: &str| {
                marker_side(side).map(|content| {
                    content
                        .map(|b| markers_of(b, path, comments, &mut d.comments))
                        .unwrap_or_default()
                })
            };
            // Record coverage on both sides even if one is unreadable or texts cancel.
            match (markers(old, old_path), markers(new, &r.path)) {
                (Err(reason), _) | (_, Err(reason)) => d.markers.unread.push(Unread {
                    path: r.path.clone(),
                    reason: reason.into(),
                }),
                (Ok(before), Ok(after)) => {
                    d.markers.added.extend(excess(&after, &before, &r.path));
                    d.markers.removed.extend(excess(&before, &after, old_path));
                }
            }
        }

        if old_path.ends_with(".sql") || r.path.ends_with(".sql") {
            d.sql
                .get_or_insert_default()
                .compare(old_path, old, &r.path, new);
        }

        // Dependencies, compared per manifest path. Known manifests that are not read are
        // listed, so a reader knows a dependency change may hide there.
        for path in [old_path, r.path.as_str()] {
            if unsupported_manifest(base_name(path)) {
                d.dependencies.unread.push(Unread {
                    path: path.to_string(),
                    reason: "unsupported-manifest".into(),
                });
            }
        }
        let mut sides: ManifestSides = Vec::new();
        if old_path == r.path {
            sides.push((&r.path, old, new));
        } else {
            sides.push((old_path, old, Side::Absent));
            sides.push((&r.path, Side::Absent, new));
        }
        for (path, before, after) in sides {
            let name = base_name(path);
            if !supported_manifest(name) {
                continue;
            }
            let read = |side: Side| {
                let Some(text) = side.text()? else {
                    return Ok(BTreeSet::new());
                };
                manifest_names(name, text).map_err(|()| {
                    if name == "Package.swift" {
                        "unsupported-manifest"
                    } else {
                        "parse-error"
                    }
                })
            };
            match (read(before), read(after)) {
                (Ok(a), Ok(b)) => {
                    for n in b.difference(&a) {
                        d.dependencies.added.push(Dependency {
                            manifest: path.to_string(),
                            name: n.clone(),
                        });
                    }
                    for n in a.difference(&b) {
                        d.dependencies.removed.push(Dependency {
                            manifest: path.to_string(),
                            name: n.clone(),
                        });
                    }
                }
                (Err(reason), _) | (_, Err(reason)) => d.dependencies.unread.push(Unread {
                    path: path.to_string(),
                    reason: reason.into(),
                }),
            }
        }
    }

    d.files.sort_by(|a, b| a.path.cmp(&b.path));
    if let Some(sql) = &mut d.sql {
        sql.added.sort();
        sql.removed.sort();
        sql.unread.sort();
    }
    d.dependencies.added.sort();
    d.dependencies.removed.sort();
    d.dependencies.unread.sort();
    d.dependencies.unread.dedup();
    d.markers.added.sort();
    d.markers.removed.sort();
    d.markers.unread.sort();
    d.markers.unread.dedup();
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expired_worktree_deadline_refuses_the_snapshot() {
        let root = std::env::temp_dir();
        let mut git = Isolated::new(&root, "sha1", &root).unwrap();
        let result = git.worktree(Instant::now());
        assert!(matches!(result, Err(GitError::Failed(s)) if s.contains("timed out")));
    }

    #[cfg(unix)]
    #[test]
    fn only_absolute_entries_and_the_wildcard_are_trusted() {
        let got = trusted_directories(Some("/srv/a:rel::*:/srv/b/*:~/c".as_ref()));
        let want: Vec<PathBuf> = ["/srv/a", "*", "/srv/b/*"].map(PathBuf::from).into();
        assert_eq!(got, want);
        assert!(trusted_directories(None).is_empty());
    }

    #[test]
    fn git_before_2_32_finds_no_global_file() {
        let c = local_git(Path::new("."));
        let env: BTreeMap<_, _> = c.get_envs().collect();
        for k in [
            "HOME",
            "XDG_CONFIG_HOME",
            "GIT_CONFIG_GLOBAL",
            "GIT_CONFIG_SYSTEM",
        ] {
            let v = env.get(std::ffi::OsStr::new(k)).copied().flatten();
            assert_eq!(v, Some(std::ffi::OsStr::new(NULL_DEVICE)), "{k}");
        }
    }

    #[test]
    fn ranges() {
        assert_eq!(
            parse_range("a..b").unwrap(),
            Range {
                base: "a".into(),
                head: "b".into()
            }
        );
        assert_eq!(parse_range("a..").unwrap().head, "HEAD");
        assert_eq!(parse_range("..b").unwrap().base, "HEAD");
        assert!(parse_range("a...b").is_err());
        assert!(parse_range("a").is_err());
        assert!(parse_range("a..b..c").is_err());
    }

    #[test]
    fn diff_parsing_with_rename_and_binary() {
        let z = "0".repeat(40);
        let a = "a".repeat(40);
        let b = "b".repeat(40);
        let out = format!(
            ":100644 100644 {a} {b} M\0x.rs\0:100644 100644 {a} {a} R100\0old.rs\0new.rs\0:000000 100644 {z} {b} A\0img.png\0\
             3\t1\tx.rs\0\
             0\t0\t\0old.rs\0new.rs\0\
             -\t-\timg.png\0"
        );
        let (raws, nums) = parse_diff(out.as_bytes()).unwrap();
        assert_eq!(raws.len(), 3);
        assert_eq!(raws[1].path, "new.rs");
        assert_eq!(raws[1].old_path.as_deref(), Some("old.rs"));
        assert_eq!(
            nums,
            vec![(Some(3), Some(1)), (Some(0), Some(0)), (None, None)]
        );
    }

    #[test]
    fn manifests() {
        let cargo = "[dependencies]\nserde = \"1\"\n[dev-dependencies]\ntempfile = \"3\"\n\
                     [workspace.dependencies]\nclap = \"4\"\n[target.'cfg(unix)'.dependencies]\nlibc = \"0.2\"\n";
        let n = manifest_names("Cargo.toml", cargo).unwrap();
        assert_eq!(
            n.into_iter().collect::<Vec<_>>(),
            ["clap", "libc", "serde", "tempfile"]
        );
        let pkg = r#"{"dependencies":{"a":"1"},"devDependencies":{"b":"1"},"peerDependencies":{"c":"1"},"optionalDependencies":{"d":"1"},"scripts":{"e":"x"}}"#;
        assert_eq!(manifest_names("package.json", pkg).unwrap().len(), 4);
        let py = "[project]\ndependencies = [\"Requests>=2\", \"typing_extensions; python_version<'3.11'\"]\n\
                  [project.optional-dependencies]\ndev = [\"pytest\"]\n\
                  [dependency-groups]\nlint = [\"Ruff\", { include-group = \"dev\" }]\n";
        assert_eq!(
            manifest_names("pyproject.toml", py)
                .unwrap()
                .into_iter()
                .collect::<Vec<_>>(),
            ["pytest", "requests", "ruff", "typing-extensions"]
        );
        assert!(manifest_names("Cargo.toml", "[dependencies\n").is_err());
        // A dependency field of the wrong type is unreadable, not empty.
        assert!(manifest_names("package.json", r#"{"dependencies":[]}"#).is_err());
        assert!(manifest_names("Cargo.toml", "dependencies = 1\n").is_err());
        assert!(manifest_names("Cargo.toml", "workspace = 1\n").is_err());
        let legacy = "[dev_dependencies]\na = \"1\"\n[build_dependencies]\nb = \"1\"\n";
        assert_eq!(manifest_names("Cargo.toml", legacy).unwrap().len(), 2);
        assert!(manifest_names("pyproject.toml", "[project]\ndependencies = \"x\"\n").is_err());
        assert!(manifest_names("pyproject.toml", "dependency-groups = 1\n").is_err());
        assert!(manifest_names("pyproject.toml", "[project]\ndependencies = [1]\n").is_err());
    }

    #[test]
    fn marker_multiset() {
        let a = vec![(1, "x".to_string()), (5, "y".to_string())];
        let b = vec![(9, "y".to_string()), (2, "x".to_string())];
        assert!(excess(&a, &b, "f").is_empty());
        let c = vec![(1, "x".to_string()), (2, "x".to_string())];
        assert_eq!(excess(&c, &a[..1], "f").len(), 1);
    }
}
