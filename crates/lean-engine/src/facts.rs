//! `lean.facts/v1`: checked facts from one bounded engine run.
//!
//! Every field read from the engine is checked: the schema name, the echoed argument,
//! counts against rows, and paths relative and inside the root. A failed check is
//! `engine-output-unexpected`, never a partial answer. Raw engine output never appears in
//! a result or an error.

use std::ffi::OsString;
use std::path::{Component, Path};
use std::process::Command;

use serde::Serialize;

use crate::capture::{Limits, Outcome, capture};
use crate::{Context, PinTable, engine_command, resolve};

/// What the caller asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Query {
    At { file: String, line: u32 },
    Callers(String),
    Callees(String),
    PrContext(String),
}

impl Query {
    pub fn verb(&self) -> &'static str {
        match self {
            Query::At { .. } => "at",
            Query::Callers(_) => "callers",
            Query::Callees(_) => "callees",
            Query::PrContext(_) => "pr-context",
        }
    }

    pub fn arg(&self) -> String {
        match self {
            Query::At { file, line } => format!("{file}:{line}"),
            Query::Callers(s) | Query::Callees(s) | Query::PrContext(s) => s.clone(),
        }
    }
}

/// A value the engine could read as something else: empty, an option, or holding a
/// control character.
fn unsafe_value(v: &str) -> bool {
    v.is_empty() || v.starts_with('-') || v.chars().any(char::is_control)
}

/// A path relative to the root that stays inside it.
fn inside_relative(p: &str) -> bool {
    !p.is_empty()
        && Path::new(p)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
}

/// Parse `<file>:<line>`; the file is relative to the root, a leading `./` is dropped.
pub fn parse_at(s: &str) -> Result<Query, String> {
    let (file, line) = s.rsplit_once(':').ok_or("expected <file>:<line>")?;
    let line: u32 = line
        .parse()
        .ok()
        .filter(|l| *l > 0)
        .ok_or("the line must be a number from 1")?;
    let mut file = file;
    while let Some(rest) = file.strip_prefix("./") {
        file = rest;
    }
    if unsafe_value(file) || !inside_relative(file) {
        return Err("the file must be a path relative to the root, inside it".into());
    }
    Ok(Query::At {
        file: file.to_string(),
        line,
    })
}

/// Check a symbol or base value given by the caller.
pub fn check_value(v: &str) -> Result<String, String> {
    if unsafe_value(v) {
        return Err(format!(
            "'{}' is not accepted: empty, starting with '-' or holding a control character",
            v.escape_default()
        ));
    }
    Ok(v.to_string())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QueryView {
    pub verb: &'static str,
    pub arg: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Symbol {
    pub name: String,
    pub kind: String,
    pub path: String,
    pub line: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_line: Option<u64>,
    pub ambiguous: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Known,
    Unknown,
}

/// The `lean.facts/v1` contract.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Facts {
    pub v: u32,
    pub kind: &'static str,
    pub query: QueryView,
    pub status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub root: String,
    pub head: Option<String>,
    pub engine: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub symbols: Option<Vec<Symbol>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub defs: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub floor: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
}

impl Facts {
    fn new(query: &Query, root: String) -> Self {
        Facts {
            v: 1,
            kind: "lean.facts",
            query: QueryView {
                verb: query.verb(),
                arg: query.arg(),
            },
            status: Status::Unknown,
            reason: None,
            root,
            head: None,
            engine: None,
            symbols: None,
            defs: None,
            floor: None,
            base: None,
        }
    }

    fn unknown(mut self, reason: impl Into<String>) -> Self {
        self.status = Status::Unknown;
        self.reason = Some(reason.into());
        self.symbols = None;
        self.defs = None;
        self.floor = None;
        self
    }
}

/// The parsed answer, before it is joined with the run's context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub symbols: Vec<Symbol>,
    pub defs: Option<u64>,
    pub floor: Option<bool>,
}

/// Why an answer is not given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    NotFound,
    Truncated,
    Unexpected,
}

impl Refusal {
    pub fn as_str(&self) -> &'static str {
        match self {
            Refusal::NotFound => "symbol-not-found",
            Refusal::Truncated => "truncated",
            Refusal::Unexpected => "engine-output-unexpected",
        }
    }
}

/// Rows sorted by path, line, name.
fn sort_rows(rows: &mut [Symbol]) {
    rows.sort_by(|a, b| {
        (&a.path, a.line, &a.name, &a.kind).cmp(&(&b.path, b.line, &b.name, &b.kind))
    });
}

type Node<'a, 'i> = roxmltree::Node<'a, 'i>;

fn attr<'a>(n: Node<'a, '_>, k: &str) -> Result<&'a str, Refusal> {
    n.attribute(k).ok_or(Refusal::Unexpected)
}

fn num(n: Node, k: &str) -> Result<u64, Refusal> {
    attr(n, k)?.parse().map_err(|_| Refusal::Unexpected)
}

fn opt_num(n: Node, k: &str) -> Result<Option<u64>, Refusal> {
    n.attribute(k)
        .map(|v| v.parse().map_err(|_| Refusal::Unexpected))
        .transpose()
}

fn flag(n: Node, k: &str) -> Result<bool, Refusal> {
    match n.attribute(k) {
        None | Some("0") => Ok(false),
        Some("1") => Ok(true),
        Some(_) => Err(Refusal::Unexpected),
    }
}

/// `path:line`, with the path relative and inside the root.
fn path_line(v: &str) -> Result<(String, u64), Refusal> {
    let (p, l) = v.rsplit_once(':').ok_or(Refusal::Unexpected)?;
    let l: u64 = l.parse().map_err(|_| Refusal::Unexpected)?;
    if l == 0 || !inside_relative(p) {
        return Err(Refusal::Unexpected);
    }
    Ok((p.to_string(), l))
}

fn elements<'a, 'i>(n: Node<'a, 'i>, tag: &str) -> impl Iterator<Item = Node<'a, 'i>> {
    let tag = tag.to_string();
    n.children()
        .filter(move |c| c.is_element() && c.tag_name().name() == tag)
}

/// The engine's root element, checked for its name, schema and root.
fn root_element<'a, 'i>(
    doc: &'a roxmltree::Document<'i>,
    tag: &str,
) -> Result<Node<'a, 'i>, Refusal> {
    let r = doc.root_element();
    if r.tag_name().name() != tag
        || r.attribute("schema") != Some(&format!("ripwire.{tag}/v1"))
        // Every answer names its root as "."; only a callers or callees not-found reply may
        // leave it out.
        || !r.attribute("root").map_or(
            matches!(tag, "callers" | "callees") && r.attribute("found") == Some("0"),
            |v| v == ".",
        )
    {
        return Err(Refusal::Unexpected);
    }
    Ok(r)
}

fn parse_doc(stdout: &[u8]) -> Result<roxmltree::Document<'_>, Refusal> {
    let text = std::str::from_utf8(stdout).map_err(|_| Refusal::Unexpected)?;
    roxmltree::Document::parse(text).map_err(|_| Refusal::Unexpected)
}

/// Check and read the engine's answer to `query`. `exit` is the engine's exit code.
/// `base` is the resolved base for `pr-context`, which the engine echoes.
pub fn parse(query: &Query, exit: i32, stdout: &[u8], stderr: &[u8]) -> Result<Answer, Refusal> {
    match query {
        Query::At { file, line } => parse_at_answer(file, *line, exit, stdout, stderr),
        Query::Callers(s) => parse_edges("callers", s, exit, stdout),
        Query::Callees(s) => parse_edges("callees", s, exit, stdout),
        Query::PrContext(base) => parse_pr_context(base, exit, stdout),
    }
}

fn parse_at_answer(
    file: &str,
    line: u32,
    exit: i32,
    stdout: &[u8],
    stderr: &[u8],
) -> Result<Answer, Refusal> {
    if exit == 1 && stdout.is_empty() {
        // The engine names no location on stderr; its text is matched, never copied.
        let err = String::from_utf8_lossy(stderr);
        return Err(if err.contains("named no location") {
            Refusal::NotFound
        } else {
            Refusal::Unexpected
        });
    }
    if exit != 0 {
        return Err(Refusal::Unexpected);
    }
    let doc = parse_doc(stdout)?;
    let r = root_element(&doc, "at")?;
    if attr(r, "p")? != file || num(r, "l")? != u64::from(line) {
        return Err(Refusal::Unexpected);
    }
    let rows: Vec<Node> = elements(r, "s").collect();
    if num(r, "chain")? != rows.len() as u64 || rows.is_empty() {
        return Err(Refusal::Unexpected);
    }
    let mut symbols = Vec::new();
    for s in &rows {
        let (l, el) = (num(*s, "l")?, num(*s, "el")?);
        if l == 0 || el < l || u64::from(line) < l || u64::from(line) > el {
            return Err(Refusal::Unexpected);
        }
        symbols.push(Symbol {
            path: file.to_string(),
            line: l,
            name: attr(*s, "n")?.to_string(),
            kind: attr(*s, "t")?.to_string(),
            end_line: Some(el),
            ambiguous: false,
        });
    }
    // The innermost definition is the one the engine names.
    if attr(r, "sym")? != symbols.last().map(|s| s.name.as_str()).unwrap_or("") {
        return Err(Refusal::Unexpected);
    }
    // Outermost first, as the engine lists them.
    Ok(Answer {
        symbols,
        defs: None,
        floor: None,
    })
}

fn parse_edges(tag: &str, symbol: &str, exit: i32, stdout: &[u8]) -> Result<Answer, Refusal> {
    let doc = parse_doc(stdout)?;
    let r = root_element(&doc, tag)?;
    if attr(r, "of")? != symbol {
        return Err(Refusal::Unexpected);
    }
    if r.attribute("found") == Some("0") {
        return if exit == 1 && elements(r, "s").next().is_none() {
            Err(Refusal::NotFound)
        } else {
            Err(Refusal::Unexpected)
        };
    }
    if exit != 0 {
        return Err(Refusal::Unexpected);
    }
    if flag(r, "has_more")? || flag(r, "capped")? {
        return Err(Refusal::Truncated);
    }
    // `defs` counts definition groups; a group is listed as one or more <def> with one
    // `ix`. A single group may go unlisted, and above 16 groups only `defs_listed` of
    // them (those the rows name) are. Neither drops a row.
    let defs = num(r, "defs")?;
    let mut groups = std::collections::BTreeSet::new();
    for d in elements(r, "def") {
        groups.insert(num(d, "ix")?);
    }
    let listed = groups.len() as u64;
    let groups_ok = match opt_num(r, "defs_listed")? {
        Some(n) => n == listed && n <= defs,
        None => listed == defs || (listed == 0 && defs == 1),
    };
    if defs == 0 || !groups_ok || groups.iter().any(|ix| *ix == 0 || *ix > defs) {
        return Err(Refusal::Unexpected);
    }
    let rows: Vec<Node> = elements(r, "s").collect();
    if num(r, "count")? != rows.len() as u64 {
        return Err(Refusal::Unexpected);
    }
    let mut symbols = Vec::new();
    for s in rows {
        let (path, line) = path_line(attr(s, "p")?)?;
        let by_name = s.attribute("via") == Some("name")
            || s.attribute("of_def")
                .is_some_and(|d| d.split(' ').any(|k| k.ends_with("~n")));
        symbols.push(Symbol {
            path,
            line,
            name: attr(s, "n")?.to_string(),
            kind: attr(s, "t")?.to_string(),
            end_line: None,
            ambiguous: by_name || defs > 1,
        });
    }
    sort_rows(&mut symbols);
    Ok(Answer {
        symbols,
        defs: Some(defs),
        floor: Some(flag(r, "counts_floor")?),
    })
}

/// Check and read the warm server's answer to `callers` or `callees`, the engine's JSON
/// text from `find_referencing_symbols` (its `calledBy` rows) or `find_symbol` (its `calls`
/// rows), into the same [`Answer`] that [`parse`] gives for the one-shot XML. `root` is the
/// canonical root the server was asked for, which the answer echoes. Anything else, a
/// paged or capped answer included, is a refusal, and the caller runs one-shot.
pub fn parse_server(query: &Query, root: &Path, text: &str) -> Result<Answer, Refusal> {
    use serde_json::Value;
    let (symbol, rows_key) = match query {
        Query::Callers(s) => (s, "calledBy"),
        Query::Callees(s) => (s, "calls"),
        _ => return Err(Refusal::Unexpected),
    };
    let v: Value = serde_json::from_str(text).map_err(|_| Refusal::Unexpected)?;
    let o = v.as_object().ok_or(Refusal::Unexpected)?;
    let get_u = |k: &str| o.get(k).and_then(Value::as_u64).ok_or(Refusal::Unexpected);
    let get_b = |k: &str| match o.get(k) {
        None => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(Refusal::Unexpected),
    };
    if o.get("root").and_then(Value::as_str) != root.to_str() {
        return Err(Refusal::Unexpected);
    }
    // The echoed definition carries the leaf name of the selector asked.
    let name = o
        .get("symbol")
        .and_then(|s| s.get("name"))
        .and_then(Value::as_str)
        .ok_or(Refusal::Unexpected)?;
    let leaf_ok = symbol == name
        || symbol.strip_suffix(name).is_some_and(|head| {
            !name.is_empty()
                && head
                    .chars()
                    .last()
                    .is_some_and(|c| !(c.is_alphanumeric() || c == '_'))
        });
    if !leaf_ok {
        return Err(Refusal::Unexpected);
    }
    // find_symbol counts its callees; find_referencing_symbols has no `count_of`.
    let count_of = o.get("count_of").and_then(Value::as_str);
    if count_of != (rows_key == "calls").then_some("calls") {
        return Err(Refusal::Unexpected);
    }
    if get_b("capped")? || get_b("has_more")? {
        return Err(Refusal::Truncated);
    }
    let defs = get_u("defs")?;
    let mut groups = std::collections::BTreeSet::new();
    match o.get("def_table") {
        None => {}
        Some(Value::Array(t)) => {
            for d in t {
                groups.insert(
                    d.get("ix")
                        .and_then(Value::as_u64)
                        .ok_or(Refusal::Unexpected)?,
                );
            }
        }
        Some(_) => return Err(Refusal::Unexpected),
    }
    let listed = groups.len() as u64;
    let groups_ok = match o.get("defs_listed") {
        Some(n) => n.as_u64() == Some(listed) && listed <= defs,
        None => listed == defs || (listed == 0 && defs == 1),
    };
    if defs == 0 || !groups_ok || groups.iter().any(|ix| *ix == 0 || *ix > defs) {
        return Err(Refusal::Unexpected);
    }
    let rows: &[Value] = match o.get(rows_key) {
        None => &[],
        Some(Value::Array(a)) => a,
        Some(_) => return Err(Refusal::Unexpected),
    };
    if get_u("count")? != rows.len() as u64 {
        return Err(Refusal::Unexpected);
    }
    let mut symbols = Vec::new();
    for r in rows {
        let field = |k: &str| r.get(k).and_then(Value::as_str).ok_or(Refusal::Unexpected);
        let path = field("file")?;
        let line = r
            .get("line")
            .and_then(Value::as_u64)
            .ok_or(Refusal::Unexpected)?;
        if line == 0 || !inside_relative(path) {
            return Err(Refusal::Unexpected);
        }
        let by_name = match r.get("via") {
            None => false,
            Some(Value::String(v)) => v == "name",
            Some(_) => return Err(Refusal::Unexpected),
        } || match r.get("of_def") {
            None => false,
            Some(Value::Array(ds)) => {
                let mut by = false;
                for d in ds {
                    by |= d.as_str().ok_or(Refusal::Unexpected)?.ends_with("~n");
                }
                by
            }
            Some(_) => return Err(Refusal::Unexpected),
        };
        symbols.push(Symbol {
            path: path.to_string(),
            line,
            name: field("name")?.to_string(),
            kind: field("kind")?.to_string(),
            end_line: None,
            ambiguous: by_name || defs > 1,
        });
    }
    sort_rows(&mut symbols);
    Ok(Answer {
        symbols,
        defs: Some(defs),
        floor: Some(get_b("counts_floor")?),
    })
}

fn parse_pr_context(base: &str, exit: i32, stdout: &[u8]) -> Result<Answer, Refusal> {
    if exit != 0 {
        return Err(Refusal::Unexpected);
    }
    let doc = parse_doc(stdout)?;
    let r = root_element(&doc, "pr-context")?;
    if attr(r, "base")? != base {
        return Err(Refusal::Unexpected);
    }
    let cut = r.attribute("truncated").filter(|t| *t != "none");
    if flag(r, "capped")?
        || cut.is_some_and(|t| t.contains("budget-floor-exceeded"))
        || num(r, "trim_level")? >= 4
    {
        return Err(Refusal::Truncated);
    }
    let files: Vec<Node> = elements(r, "file").collect();
    if num(r, "files")? != files.len() as u64 {
        return Err(Refusal::Unexpected);
    }
    let mut symbols = Vec::new();
    for f in files {
        let p = attr(f, "p")?;
        if !inside_relative(p) {
            return Err(Refusal::Unexpected);
        }
        let mut sections = elements(f, "changed-symbols");
        let (Some(cs), None) = (sections.next(), sections.next()) else {
            return Err(Refusal::Unexpected);
        };
        if flag(cs, "capped")? {
            return Err(Refusal::Truncated);
        }
        let want = num(cs, "count")?
            .checked_sub(opt_num(cs, "sections")?.unwrap_or(0))
            .ok_or(Refusal::Unexpected)?;
        let rows: Vec<Node> = elements(cs, "s").collect();
        if rows.len() as u64 != want {
            // A trimmed answer may drop rows; an untrimmed one may not.
            return Err(if cut.is_some() {
                Refusal::Truncated
            } else {
                Refusal::Unexpected
            });
        }
        for s in rows {
            let (path, line) = path_line(attr(s, "p")?)?;
            if path != p {
                return Err(Refusal::Unexpected);
            }
            symbols.push(Symbol {
                path,
                line,
                name: attr(s, "n")?.to_string(),
                kind: attr(s, "t")?.to_string(),
                end_line: None,
                ambiguous: false,
            });
        }
    }
    sort_rows(&mut symbols);
    Ok(Answer {
        symbols,
        defs: None,
        floor: Some(flag(r, "counts_floor")?),
    })
}

/// A small git runner: untranslated messages, no lazy fetch and no transport at all.
fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .env("LC_ALL", "C")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .map_err(|e| format!("git-not-found: {}", e.kind()))?;
    if out.status.success() {
        // Only git's line end is removed: a path may end in whitespace.
        let text = String::from_utf8_lossy(&out.stdout);
        let text = text.strip_suffix('\n').unwrap_or(&text);
        Ok(text.strip_suffix('\r').unwrap_or(text).to_string())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// git's `fatal:` line, else its first line.
fn git_message(stderr: &str) -> String {
    let lines = || stderr.lines().map(str::trim).filter(|l| !l.is_empty());
    let line = lines()
        .find(|l| l.starts_with("fatal:"))
        .or_else(|| lines().next())
        .unwrap_or("");
    line.strip_prefix("fatal: ").unwrap_or(line).to_string()
}

fn is_hex_id(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Answer `query` for the repository containing `dir`, with the engine `table` pins and
/// `ctx` finds, within `limits`.
pub fn facts(dir: &Path, query: &Query, table: &PinTable, ctx: &Context, limits: Limits) -> Facts {
    facts_via(dir, query, table, ctx, limits, |_| None)
}

/// [`facts`], asking `warm` first for `callers` and `callees`. `warm` gets the canonical
/// root and returns the warm server's answer text, or `None`. Only a text that passes
/// [`parse_server`] is used; anything else runs the engine one-shot, so both paths give
/// the same `lean.facts/v1`.
pub fn facts_via(
    dir: &Path,
    query: &Query,
    table: &PinTable,
    ctx: &Context,
    limits: Limits,
    warm: impl FnOnce(&Path) -> Option<String>,
) -> Facts {
    let shown_dir = dir.to_string_lossy().into_owned();
    let empty = Facts::new(query, shown_dir);
    let root = match git(dir, &["rev-parse", "--show-toplevel"]) {
        Ok(r) => r,
        Err(e) if e.starts_with("git-not-found") => {
            return empty.unknown("git-failed: git not found");
        }
        Err(e) if e.contains("not a git repository") => {
            return empty.unknown("not-a-git-work-tree");
        }
        Err(e) => return empty.unknown(format!("git-failed: {}", git_message(&e))),
    };
    if root.is_empty() {
        return empty.unknown("not-a-git-work-tree");
    }
    let root_path = Path::new(&root).to_path_buf();
    let mut f = Facts::new(query, root.clone());
    f.head = git(
        &root_path,
        &["rev-parse", "--verify", "-q", "HEAD^{commit}"],
    )
    .ok()
    .filter(|h| is_hex_id(h));

    // pr-context: the base as a full hash and the merge base it is compared against.
    let mut engine_query = query.clone();
    if let Query::PrContext(base) = query {
        let rev = format!("{base}^{{commit}}");
        let full = match git(
            &root_path,
            &["rev-parse", "--verify", "--end-of-options", &rev],
        ) {
            Ok(h) if is_hex_id(&h) => h,
            Ok(_) => return f.unknown(format!("git-failed: {base} is not a commit")),
            Err(e) => return f.unknown(format!("git-failed: {}", git_message(&e))),
        };
        let Some(head) = f.head.clone() else {
            return f.unknown("git-failed: HEAD is not a commit");
        };
        let mb = match git(&root_path, &["merge-base", &full, &head]) {
            Ok(h) if is_hex_id(&h) => h,
            Ok(_) | Err(_) => {
                return f.unknown(format!("git-failed: no merge base of {base} and HEAD"));
            }
        };
        f.base = Some(mb);
        engine_query = Query::PrContext(full);
    }

    let ctx = Context {
        cwd: root_path.clone(),
        ..ctx.clone()
    };
    let st = resolve(table, &ctx);
    let mut args: Vec<OsString> = vec![".".into()];
    match &engine_query {
        Query::At { file, line } => args.push(format!("--at={file}:{line}").into()),
        Query::Callers(s) => {
            args.push(format!("--callers={s}").into());
            args.push("--limit=1000000".into());
        }
        Query::Callees(s) => {
            args.push(format!("--callees={s}").into());
            args.push("--limit=1000000".into());
        }
        Query::PrContext(b) => {
            args.push(format!("--pr-context={b}").into());
            args.push("--token-budget=1M".into());
        }
    }
    let Some(mut cmd) = engine_command(&st, &args) else {
        return f.unknown("engine-missing");
    };
    f.engine = Some(table.version.to_string());
    if matches!(engine_query, Query::Callers(_) | Query::Callees(_)) {
        let answer = std::fs::canonicalize(&root_path).ok().and_then(|canon| {
            warm(&canon).and_then(|text| parse_server(&engine_query, &canon, &text).ok())
        });
        if let Some(a) = answer {
            f.status = Status::Known;
            f.symbols = Some(a.symbols);
            f.defs = a.defs;
            f.floor = a.floor;
            return f;
        }
    }
    cmd.current_dir(&root_path);
    let (code, stdout, stderr) = match capture(cmd, limits) {
        Outcome::Exited {
            code,
            stdout,
            stderr,
        } => (code, stdout, stderr),
        Outcome::Timeout => return f.unknown("engine-timeout"),
        Outcome::TooLarge => return f.unknown("engine-output-too-large"),
        Outcome::SpawnFailed(_) => return f.unknown("engine-failed: not started"),
    };
    let Some(code) = code else {
        return f.unknown("engine-failed: signal");
    };
    // Exit 1 is the engine's answer for a name or location it did not find.
    if code != 0 && code != 1 {
        return f.unknown(format!("engine-failed: exit {code}"));
    }
    let answer = match parse(&engine_query, code, &stdout, &stderr) {
        Ok(a) => a,
        Err(Refusal::Unexpected) if code == 1 => {
            return f.unknown("engine-failed: exit 1");
        }
        Err(r) => return f.unknown(r.as_str()),
    };
    // pr-context: the engine's merge base and HEAD must be the ones git gave, and it must
    // have compared HEAD with the fork point.
    if let (Query::PrContext(_), Some(mb), Some(head)) = (&engine_query, &f.base, &f.head) {
        let doc = parse_doc(&stdout).ok();
        let prefix = |v: Option<&str>, full: &str| {
            v.map(|v| v.split('+').next().unwrap_or(""))
                .is_some_and(|s| {
                    s.len() >= 7 && s.bytes().all(|b| b.is_ascii_hexdigit()) && full.starts_with(s)
                })
        };
        let anchored = doc.as_ref().is_some_and(|d| {
            let r = d.root_element();
            r.attribute("anchor") == Some("merge-base")
                && r.attribute("direction") == Some("head-since-fork")
                && prefix(r.attribute("base_sha"), mb)
                && prefix(r.attribute("at"), head)
        });
        if !anchored {
            return f.unknown("engine-output-unexpected");
        }
    }
    f.status = Status::Known;
    f.symbols = Some(answer.symbols);
    f.defs = answer.defs;
    f.floor = answer.floor;
    if matches!(engine_query, Query::PrContext(_)) {
        f.floor = None;
    }
    f
}

#[cfg(test)]
mod tests {
    use super::*;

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
