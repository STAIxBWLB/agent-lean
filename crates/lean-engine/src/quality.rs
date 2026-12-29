//! The `quality` part of `lean.delta/v1`: the engine's quality report for a committed
//! range, checked, mapped and cached.
//!
//! The engine runs only as `--quality-delta=<base>..<head>` with two full commit hashes,
//! through the bounded run of [`crate::capture`]. The form without a range can rewrite a
//! baseline file in the work tree and is never built here.

use std::fs;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::capture::{Blocked, Limits, Outcome, capture};
use crate::{Context, PinTable, Status as EngineState, engine_command, resolve};

/// The version of the cached quality part; part of the cache key. v2: reports computed with
/// the engine's git and scratch directory kept apart from the user's (#69). v3: the report of
/// ripwire 0.7.3, where `coupling` keeps only new import cycles between areas (#95).
/// v4: preserve the languages each check left out (#150).
pub const CONTRACT: &str = "lean.delta.quality/v4";
/// The file the engine applies to its report; its content is part of the cache key.
pub const ACKS_FILE: &str = ".ripwire_quality_acks";
/// Most cache entries kept; the oldest are removed above it.
pub const MAX_ENTRIES: usize = 512;

/// Longest wait for the removal of directories that ended runs left.
const SWEEP_TIME: Duration = Duration::from_secs(1);

/// One finding the change made worse.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Row {
    pub kind: String,
    pub symbol: String,
    pub path: Option<String>,
    pub line: Option<u64>,
    pub was: Option<String>,
    pub now: Option<String>,
    /// `major` or `minor`.
    pub severity: String,
    /// `preexisting-worse`, `new-symbol` or `moved`.
    pub origin: String,
}

/// The engine's report, mapped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub engine: String,
    pub regressions: u64,
    pub gating: u64,
    pub minor: u64,
    pub rows: Vec<Row>,
    /// Language lists supplied by the engine. Absence says nothing about coverage.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unscanned_langs: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub api_unread: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub coupling_unread_for_lang: Vec<String>,
}

impl Report {
    fn valid_languages(&self) -> bool {
        self.unscanned_langs
            .iter()
            .chain(&self.api_unread)
            .chain(&self.coupling_unread_for_lang)
            .all(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase()))
    }
}

/// The `quality` part: known with the report, or unknown with a reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum Quality {
    Known {
        status: &'static str,
        cached: bool,
        #[serde(flatten)]
        report: Report,
    },
    Unknown {
        status: &'static str,
        reason: String,
    },
}

impl Quality {
    pub fn unknown(reason: impl Into<String>) -> Self {
        Quality::Unknown {
            status: "unknown",
            reason: reason.into(),
        }
    }

    fn known(report: Report, cached: bool) -> Self {
        Quality::Known {
            status: "known",
            cached,
            report,
        }
    }

    pub fn is_known(&self) -> bool {
        matches!(self, Quality::Known { .. })
    }
}

/// Where the cache lives and how the engine is found and bounded.
#[derive(Debug, Clone)]
pub struct Options {
    /// `None`: no cache (no usable directory).
    pub cache_dir: Option<PathBuf>,
    /// Run the engine on a miss; otherwise a miss is `not-computed`.
    pub compute: bool,
    pub limits: Limits,
}

/// `$XDG_CACHE_HOME/alean/delta` (absolute values only) or `~/.cache/alean/delta`.
pub fn cache_dir() -> Option<PathBuf> {
    if let Some(x) = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from)
        && x.is_absolute()
    {
        return Some(x.join("alean").join("delta"));
    }
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    home.is_absolute()
        .then(|| home.join(".cache").join("alean").join("delta"))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn is_hex_id(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The fields a cache entry is keyed by and carries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct KeyFields {
    contract: String,
    base: String,
    head: String,
    engine: String,
    /// sha256 of the acks file, or `absent`.
    acks: String,
}

impl KeyFields {
    fn key(&self) -> String {
        let text = format!(
            "{}\n{}\n{}\n{}\n{}\n",
            self.contract, self.base, self.head, self.engine, self.acks
        );
        hex(&Sha256::digest(text.as_bytes()))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Entry {
    key: String,
    fields: KeyFields,
    report: Report,
}

fn acks_hash(root: &Path) -> Result<String, String> {
    match fs::read(root.join(ACKS_FILE)) {
        Ok(b) => Ok(hex(&Sha256::digest(&b))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok("absent".into()),
        Err(e) => Err(format!("acks-unreadable: {}", e.kind())),
    }
}

/// A cached report for `fields`, checked; anything else is a miss.
fn read_cache(dir: &Path, fields: &KeyFields) -> Option<Report> {
    let key = fields.key();
    let text = fs::read(dir.join(format!("{key}.json"))).ok()?;
    let e: Entry = serde_json::from_slice(&text).ok()?;
    (e.key == key
        && e.fields == *fields
        && e.report.engine == fields.engine
        && consistent(&e.report))
    .then_some(e.report)
}

/// The checks `check_report` makes, applied again to a cached report.
fn consistent(r: &Report) -> bool {
    let minor = r.rows.iter().filter(|x| x.severity == "minor").count() as u64;
    r.rows.len() as u64 == r.regressions
        && minor == r.minor
        && r.gating <= r.regressions
        && r.valid_languages()
        && r.rows.iter().all(|x| {
            matches!(x.severity.as_str(), "major" | "minor")
                && matches!(
                    x.origin.as_str(),
                    "preexisting-worse" | "new-symbol" | "moved"
                )
                && !x.kind.is_empty()
                && !x.symbol.is_empty()
                && match (&x.path, x.line) {
                    (Some(p), Some(l)) => inside_relative(p) && l > 0,
                    (None, None) => true,
                    _ => false,
                }
        })
}

/// Store a report. Failures are ignored: a cache that cannot be written never fails delta.
fn write_cache(dir: &Path, fields: &KeyFields, report: &Report) {
    let _ = try_write_cache(dir, fields, report);
}

fn try_write_cache(dir: &Path, fields: &KeyFields, report: &Report) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    let key = fields.key();
    let entry = Entry {
        key: key.clone(),
        fields: fields.clone(),
        report: report.clone(),
    };
    let body = serde_json::to_vec(&entry).map_err(std::io::Error::other)?;
    let tmp = dir.join(format!(".{key}.{}.tmp", std::process::id()));
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    let written = f.write_all(&body).and_then(|()| f.sync_all());
    drop(f);
    if let Err(e) = written.and_then(|()| fs::rename(&tmp, dir.join(format!("{key}.json")))) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    prune(dir);
    Ok(())
}

/// Keep at most [`MAX_ENTRIES`] entries: the oldest by modification time go first. A
/// temporary file a killed run left behind is removed after an hour.
fn prune(dir: &Path) {
    if let Ok(rd) = fs::read_dir(dir) {
        let hour_ago = std::time::SystemTime::now() - Duration::from_secs(3600);
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "tmp")
                && e.metadata()
                    .and_then(|m| m.modified())
                    .is_ok_and(|t| t < hour_ago)
            {
                let _ = fs::remove_file(p);
            }
        }
    }
    let Ok(rd) = fs::read_dir(dir) else { return };
    let mut entries: Vec<(std::time::SystemTime, PathBuf)> = rd
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    if entries.len() <= MAX_ENTRIES {
        return;
    }
    entries.sort();
    let extra = entries.len() - MAX_ENTRIES;
    for (_, p) in entries.into_iter().take(extra) {
        let _ = fs::remove_file(p);
    }
}

fn inside_relative(p: &str) -> bool {
    !p.is_empty()
        && Path::new(p)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
}

/// Why a report is not used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// The engine answered with only some kinds (its memory guard); the value is its reason.
    Partial(String),
    /// The report failed a check.
    Unexpected,
}

/// Check and map the engine's report for `base..head`.
pub fn parse_report(
    stdout: &[u8],
    base: &str,
    head: &str,
    engine: &str,
) -> Result<Report, Refused> {
    let text = std::str::from_utf8(stdout).map_err(|_| Refused::Unexpected)?;
    let doc = roxmltree::Document::parse(text).map_err(|_| Refused::Unexpected)?;
    let r = doc.root_element();
    // A report the engine narrowed is never a full answer, whatever its counts say.
    // Per the pinned engine's legend each of these means that kinds or history were left out.
    // `memory_pressure`, `memory_need` and `kinds_next` only come with one of them. The others
    // are accepted: they describe the range (stale_tree, renames_window_truncated, churn), count
    // what makes no row (coupling_changes), or name languages a kind has no reader for
    // (unscanned_langs, on every range with Rust, api-unread, and coupling_unread_for_lang, whose
    // imports are not read), as docs/contracts.md says.
    // `ratchet_unread` and `ratchet_cut` limit only the history behind the `ratchet` facet of a
    // row, which makes no row and changes no severity.
    if [
        "kinds_skipped",
        "skipped_why",
        "ingest_scope",
        "memory_stop",
        "memory_skipped",
        "unread_history",
        "also_skipped",
        // Not partial to the engine, but it dropped the defect-shape scan of whole shell files,
        // and such a row can gate.
        "shell_cut",
    ]
    .iter()
    .any(|k| r.attribute(*k).is_some())
    {
        let why = r
            .attribute("skipped_why")
            .or_else(|| r.attribute("unread_history").map(|_| "unread-history"))
            .or_else(|| r.attribute("memory_stop").map(|_| "memory"))
            .or_else(|| r.attribute("also_skipped").map(|_| "also-skipped"))
            .or_else(|| r.attribute("shell_cut").map(|_| "shell-cut"))
            .unwrap_or("unstated");
        let why: String = why
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
            .take(32)
            .collect();
        return Err(Refused::Partial(if why.is_empty() {
            "unstated".into()
        } else {
            why
        }));
    }
    check_report(r, base, head, engine).ok_or(Refused::Unexpected)
}

fn check_report(r: roxmltree::Node, base: &str, head: &str, engine: &str) -> Option<Report> {
    if r.tag_name().name() != "quality-delta"
        || r.attribute("schema") != Some("ripwire.quality-delta/v1")
        || r.attribute("base_ref") != Some(base)
        || r.attribute("target_ref") != Some(head)
    {
        return None;
    }
    let num = |k: &str| -> Option<u64> { r.attribute(k)?.parse().ok() };
    let (regressions, gating, minor) = (num("regressions")?, num("gating")?, num("minor")?);
    let mut rows = Vec::new();
    let (mut seen_gating, mut seen_minor) = (0u64, 0u64);
    for c in r.children().filter(|c| c.is_element()) {
        match c.tag_name().name() {
            "r" => {}
            // Acked and stale-ack rows, what got better, and the report-only sections of 0.7.3
            // never count. `verdict` and `out-of-scope` belong to calls that are not made here.
            "sa" | "improved" | "namesakes" | "asserts" | "deps" => continue,
            _ => return None,
        }
        let symbol = c.attribute("sym").or_else(|| c.attribute("members"))?;
        let (path, line) = match c.attribute("p") {
            Some(p) => {
                let (path, line) = p.rsplit_once(':')?;
                let line: u64 = line.parse().ok().filter(|l| *l > 0)?;
                if !inside_relative(path) {
                    return None;
                }
                (Some(path.to_string()), Some(line))
            }
            None => (None, None),
        };
        let severity = match c.attribute("sev") {
            None => "major",
            Some("minor") => "minor",
            Some(_) => return None,
        };
        let origin = match c.attribute("origin") {
            None => "preexisting-worse",
            Some(o @ ("new-symbol" | "moved")) => o,
            Some(_) => return None,
        };
        match c.attribute("gating") {
            None | Some("0") => {}
            Some("1") => seen_gating += 1,
            Some(_) => return None,
        }
        if severity == "minor" {
            seen_minor += 1;
        }
        rows.push(Row {
            kind: c.attribute("kind")?.to_string(),
            symbol: symbol.to_string(),
            path,
            line,
            was: c.attribute("was").map(str::to_string),
            now: c.attribute("now").map(str::to_string),
            severity: severity.to_string(),
            origin: origin.to_string(),
        });
    }
    if rows.len() as u64 != regressions || seen_gating != gating || seen_minor != minor {
        return None;
    }
    rows.sort_by(|a, b| {
        (&a.path, a.line, &a.kind, &a.symbol).cmp(&(&b.path, b.line, &b.kind, &b.symbol))
    });
    let languages = |key: &str| {
        r.attribute(key)
            .map(|s| s.split(',').map(str::to_owned).collect::<Vec<_>>())
            .unwrap_or_default()
    };
    let report = Report {
        engine: engine.to_string(),
        regressions,
        gating,
        minor,
        rows,
        unscanned_langs: languages("unscanned_langs"),
        api_unread: languages("api-unread"),
        coupling_unread_for_lang: languages("coupling_unread_for_lang"),
    };
    report.valid_languages().then_some(report)
}

/// Linux exposes the PID namespace as a link to `pid:[<number>]`. Only accept that spelling.
#[cfg(any(target_os = "linux", test))]
fn namespace_suffix(link: &Path) -> Option<String> {
    let target = fs::read_link(link).ok()?;
    let ns = target.to_str()?.strip_prefix("pid:[")?.strip_suffix(']')?;
    let id = ns.parse::<u64>().ok()?;
    (id > 0 && id.to_string() == ns).then(|| format!("-{ns}"))
}

/// A new private directory under the system temporary directory, for one engine run. A name
/// left by an earlier process with the same id is skipped. The path is absolute: the engine
/// starts in the repository root, not where alean was started.
fn scratch_dir(tmp: &Path, suffix: Option<&str>) -> std::io::Result<PathBuf> {
    static RUN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let tmp = std::path::absolute(tmp)?;
    // kill(pid, 0) cannot rule out a live owner in another PID namespace. An unknown
    // namespace skips the sweep, while macOS uses the empty suffix for every run.
    if let Some(suffix) = suffix {
        sweep_bounded(tmp.clone(), suffix.to_owned());
    }
    let suffix = suffix.unwrap_or_default();
    let mut tries = 0;
    loop {
        let run = RUN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let name = format!("alean-quality-{}-{run}{suffix}", std::process::id());
        let dir = tmp.join(name);
        match fs::DirBuilder::new().mode(0o700).create(&dir) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && tries < 64 => tries += 1,
            r => return r.map(|()| dir),
        }
    }
}

/// The owner of a run directory in our PID namespace, if the whole name matches.
fn run_owner(name: &str, suffix: &str) -> Option<i32> {
    let name = name.strip_suffix(suffix)?;
    let (pid, run) = name.strip_prefix("alean-quality-")?.split_once('-')?;
    let (p, r): (i32, u64) = (pid.parse().ok()?, run.parse().ok()?);
    // The numbers as they are printed: no sign and no leading zero.
    (p > 0 && p.to_string() == pid && r.to_string() == run).then_some(p)
}

/// Whether no process has this id. Any other answer, as EPERM, means there may be one.
fn is_gone(pid: i32) -> bool {
    // SAFETY: signal 0 only asks whether the process exists; `pid` is above 0, so no group.
    let failed = unsafe { libc::kill(pid, 0) } != 0;
    failed && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
}

/// Remove the run directories in `tmp` whose alean was ended before it could (#129). What
/// cannot be removed, such as one an engine still writes to, is left for a later run.
fn sweep(tmp: &Path, until: Instant, suffix: &str) {
    // SAFETY: geteuid takes nothing and always succeeds.
    let user = unsafe { libc::geteuid() };
    let Ok(entries) = fs::read_dir(tmp) else {
        return;
    };
    for e in entries.flatten() {
        if Instant::now() >= until {
            return;
        }
        // The metadata of the entry itself: a symbolic link is not a directory here.
        if let Some(pid) = e
            .file_name()
            .to_str()
            .and_then(|name| run_owner(name, suffix))
            && e.metadata().is_ok_and(|m| m.is_dir() && m.uid() == user)
            && is_gone(pid)
        {
            let _ = fs::remove_dir_all(e.path());
        }
    }
}

/// Run [`sweep`] and wait for it at most [`SWEEP_TIME`]. After that it finishes the directory
/// it is at beside the engine, or leaves the rest when this process ends.
fn sweep_bounded(tmp: PathBuf, suffix: String) {
    let until = Instant::now() + SWEEP_TIME;
    let (done, wait) = mpsc::channel::<()>();
    let started = {
        // The thread may outlive the wait: signals stay with the thread that starts the engine.
        let _blocked = Blocked::new();
        std::thread::Builder::new().spawn(move || {
            sweep(&tmp, until, &suffix);
            drop(done);
        })
    };
    if started.is_ok() {
        let _ = wait.recv_timeout(SWEEP_TIME);
    }
}

/// The quality part for `base..head` (full hashes) in the repository at `root`: a checked
/// cached report, or, with `opts.compute`, a new engine run that is then cached.
pub fn quality(
    root: &Path,
    base: &str,
    head: &str,
    table: &PinTable,
    ctx: &Context,
    opts: &Options,
) -> Quality {
    if !is_hex_id(base) || !is_hex_id(head) {
        return Quality::unknown("not-computed");
    }
    let ctx = Context {
        cwd: root.to_path_buf(),
        ..ctx.clone()
    };
    // The key uses the compiled-in pin, so a cached report is read without the engine
    // present; the engine is resolved and verified only to compute.
    let Some(pin) = table.for_platform(&ctx.platform) else {
        return Quality::unknown(if opts.compute {
            "engine-missing"
        } else {
            "not-computed"
        });
    };
    let engine = pin.binary_sha256.to_string();
    let acks = match acks_hash(root) {
        Ok(a) => a,
        Err(e) => return Quality::unknown(e),
    };
    let fields = KeyFields {
        contract: CONTRACT.into(),
        base: base.into(),
        head: head.into(),
        engine: engine.clone(),
        acks,
    };
    if let Some(dir) = &opts.cache_dir
        && let Some(report) = read_cache(dir, &fields)
    {
        return Quality::known(report, true);
    }
    if !opts.compute {
        return Quality::unknown("not-computed");
    }
    let st = resolve(table, &ctx);
    if st.status != EngineState::Verified {
        return Quality::unknown("engine-missing");
    }
    let args = [
        std::ffi::OsString::from("."),
        format!("--quality-delta={base}..{head}").into(),
    ];
    let Some(mut cmd) = engine_command(&st, &args) else {
        return Quality::unknown("engine-missing");
    };
    // The engine starts git itself: the user's git configuration, replace refs and attributes
    // stay out of it, as out of alean's own git calls (#69).
    // The engine pipes `git archive` through tar: GNU tar's TAR_OPTIONS could drop files
    // from a tree, and bsdtar's reader options could decode its names otherwise, in a report
    // that would then be cached.
    lean_core::delta::engine_git_env(&mut cmd);
    for k in ["TAR_OPTIONS", "TAR_READER_OPTIONS", "TAR_WRITER_OPTIONS"] {
        cmd.env_remove(k);
    }
    // The engine's own variables go too: RIPWIRE_CACHE_DIR would win over the TMPDIR set below,
    // RIPWIRE_QUALITY_OFF drops rows without a word in the report, and the cache key holds none.
    // Only the memory limits stay: they protect the machine, and a run they cut is refused, by
    // the attributes `parse_report` knows or by its exit code.
    for (k, _) in std::env::vars_os() {
        if k.as_encoded_bytes().starts_with(b"RIPWIRE_")
            && k != "RIPWIRE_MAX_MEMORY"
            && k != "RIPWIRE_MEM_BUDGET_MB"
        {
            cmd.env_remove(k);
        }
    }
    cmd.current_dir(root);
    // The engine keeps its base snapshots under TMPDIR, where `alean rw` leaves its own, made
    // with the user's git settings: each run gets a TMPDIR of its own, removed after it (#69).
    // A closed stderr loses only the warning: the report is still written.
    let warn = |what: std::fmt::Arguments| {
        let _ = writeln!(std::io::stderr(), "alean: {what}");
    };
    #[cfg(target_os = "linux")]
    let suffix = namespace_suffix(Path::new("/proc/self/ns/pid"));
    #[cfg(not(target_os = "linux"))]
    let suffix = Some(String::new());
    let scratch = match scratch_dir(&std::env::temp_dir(), suffix.as_deref()) {
        Ok(dir) => dir,
        Err(e) => {
            warn(format_args!(
                "cannot create a directory for the engine under {} ({e}): check the space and permissions there",
                std::env::temp_dir().display()
            ));
            return Quality::unknown("engine-failed: not started");
        }
    };
    cmd.env("TMPDIR", &scratch);
    let outcome = capture(cmd, opts.limits);
    if let Err(e) = fs::remove_dir_all(&scratch) {
        warn(format_args!(
            "cannot remove {} ({e}): it may hold source files; check its permissions and remove it",
            scratch.display()
        ));
    }
    let (code, stdout) = match outcome {
        // 0: nothing gates; 2: something gates. Both are a report. 6 is a narrowed answer.
        Outcome::Exited {
            code: Some(c @ (0 | 2 | 6)),
            stdout,
            ..
        } => (c, stdout),
        Outcome::Exited { code: Some(c), .. } => {
            return Quality::unknown(format!("engine-failed: exit {c}"));
        }
        Outcome::Exited { code: None, .. } => return Quality::unknown("engine-failed: signal"),
        Outcome::Timeout => return Quality::unknown("engine-timeout"),
        Outcome::TooLarge => return Quality::unknown("engine-output-too-large"),
        Outcome::SpawnFailed(_) => return Quality::unknown("engine-failed: not started"),
    };
    let report = match (parse_report(&stdout, base, head, &engine), code) {
        (Err(Refused::Partial(why)), _) => {
            return Quality::unknown(format!("engine-partial: {why}"));
        }
        (_, 6) => return Quality::unknown("engine-failed: exit 6"),
        (Ok(r), _) => r,
        (Err(Refused::Unexpected), _) => return Quality::unknown("engine-output-unexpected"),
    };
    if let Some(dir) = &opts.cache_dir {
        write_cache(dir, &fields, &report);
    }
    Quality::known(report, false)
}

#[test]
fn unknown_namespace_skips_the_sweep() {
    let pid = std::process::id();
    let tmp = std::env::temp_dir().join(format!("alean-unknown-ns-{pid}"));
    fs::DirBuilder::new().mode(0o700).create(&tmp).unwrap();
    let link = tmp.join("pid");
    let mut owner = std::process::Command::new("true").spawn().unwrap();
    owner.wait().unwrap();
    let old = tmp.join(format!("alean-quality-{}-0", owner.id()));
    let tagged = tmp.join(format!("alean-quality-{}-0-42", owner.id()));
    fs::create_dir(&old).unwrap();
    fs::create_dir(&tagged).unwrap();

    // First the link is missing, then it has an unexpected target.
    for target in [None, Some("net:[42]"), Some("pid:[+42]"), Some("pid:[042]")] {
        if let Some(target) = target {
            std::os::unix::fs::symlink(target, &link).unwrap();
        }
        let suffix = namespace_suffix(&link);
        assert_eq!(suffix, None);
        let dir = scratch_dir(&tmp, suffix.as_deref()).unwrap();
        assert_eq!(
            run_owner(dir.file_name().unwrap().to_str().unwrap(), ""),
            Some(pid as i32)
        );
        assert!(old.is_dir() && tagged.is_dir());
        if target.is_some() {
            fs::remove_file(&link).unwrap();
        }
    }
    fs::remove_dir_all(tmp).unwrap();
}
