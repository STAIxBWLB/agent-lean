//! Compare static migration statements without evaluating SQL.

use super::{Side, Unread};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct SqlDelta {
    pub added: Vec<Change>,
    pub removed: Vec<Change>,
    pub unread: Vec<Unread>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Change {
    pub path: String,
    pub line: usize,
    pub operation: String,
    pub kind: String,
    pub name: String,
}

impl SqlDelta {
    pub(super) fn compare(&mut self, old_path: &str, old: Side, path: &str, new: Side) {
        let read = |path: &str, side: Side| {
            if path.ends_with(".sql")
                && let Some(text) = side.text()?
            {
                declarations(text).map_err(|()| "unsupported-sql")
            } else {
                Ok(Vec::new())
            }
        };
        match (read(old_path, old), read(path, new)) {
            (Ok(before), Ok(after)) => {
                self.added.extend(changes(path, &after, &before));
                self.removed.extend(changes(old_path, &before, &after));
            }
            (Err(reason), _) | (_, Err(reason)) => self.unread.push(Unread {
                path: if path.ends_with(".sql") {
                    path
                } else {
                    old_path
                }
                .to_owned(),
                reason: reason.to_owned(),
            }),
        }
    }
}

fn changes(path: &str, rows: &[Declaration], other: &[Declaration]) -> Vec<Change> {
    let mut counts = BTreeMap::new();
    for row in other {
        *counts.entry(&row.statement).or_insert(0usize) += 1;
    }
    rows.iter()
        .filter_map(|r| {
            if let Some(n) = counts.get_mut(&r.statement)
                && *n > 0
            {
                *n -= 1;
                return None;
            }
            Some(Change {
                path: path.to_owned(),
                line: r.line,
                operation: r.operation.clone(),
                kind: r.kind.clone(),
                name: r.name.clone(),
            })
        })
        .collect()
}

struct Declaration {
    pub operation: String,
    pub kind: String,
    pub name: String,
    pub line: usize,
    // For comparison only. The statement can contain literal data.
    pub statement: String,
}

/// Read one token. Quotes escape by doubling. Reject dialect-dependent escapes,
/// dollar strings and executable comments rather than interpreting their contents.
fn token(text: &str) -> Result<&str, ()> {
    let bytes = text.as_bytes();
    let len = match bytes[0] {
        b'\'' | b'"' | b'`' | b'[' => {
            let end = if bytes[0] == b'[' { b']' } else { bytes[0] };
            let mut i = 1;
            loop {
                let b = *bytes.get(i).ok_or(())?;
                i += 1;
                if b == b'\\' {
                    return Err(());
                }
                if b == end {
                    if bytes.get(i) != Some(&end) {
                        break i;
                    }
                    i += 1;
                }
            }
        }
        b'$' | b'#' | b'\\' => return Err(()),
        b if b.is_ascii_alphanumeric() || b == b'_' => bytes
            .iter()
            .take_while(|c| c.is_ascii_alphanumeric() || **c == b'_')
            .count(),
        _ => 1,
    };
    text.get(..len).ok_or(())
}

fn take(words: &mut &[&str], keyword: &str) -> bool {
    if words
        .first()
        .is_some_and(|s| s.eq_ignore_ascii_case(keyword))
    {
        *words = &words[1..];
        true
    } else {
        false
    }
}

fn object_name(words: &mut &[&str]) -> Result<String, ()> {
    let mut result = String::new();
    loop {
        let id = words.first().ok_or(())?;
        match id.as_bytes()[0] {
            b'"' | b'`' | b'[' if id.len() > 2 && !id.contains(char::is_control) => {}
            c if c.is_ascii_alphabetic() || c == b'_' => {}
            _ => return Err(()),
        }
        if result.len() + id.len() > 1024 {
            return Err(());
        }
        result.push_str(id);
        *words = &words[1..];
        if !take(words, ".") {
            return Ok(result);
        }
        result.push('.');
    }
}

/// Read declaration headers. Parenthesized bodies are balanced but their
/// expressions are opaque. Keep the entire token sequence to catch body edits.
fn declaration(tokens: &[&str], line: usize) -> Result<Option<Declaration>, ()> {
    let mut words = tokens;
    if take(&mut words, "BEGIN") || take(&mut words, "COMMIT") || take(&mut words, "END") {
        if tokens[0].eq_ignore_ascii_case("BEGIN") {
            take(&mut words, "IMMEDIATE");
        }
        take(&mut words, "TRANSACTION");
        return words.is_empty().then_some(None).ok_or(());
    }
    let operation = words.first().ok_or(())?.to_ascii_lowercase();
    words = &words[1..];
    let create = operation == "create";
    let unique = create && take(&mut words, "UNIQUE");
    let replace = create && take(&mut words, "OR");
    if replace && !take(&mut words, "REPLACE") {
        return Err(());
    }
    let kind = words.first().ok_or(())?.to_ascii_lowercase();
    words = &words[1..];
    if !matches!(kind.as_str(), "table" | "view" | "index")
        || (unique && kind != "index")
        || (replace && kind != "view")
    {
        return Err(());
    }
    if take(&mut words, "IF")
        && ((create && !take(&mut words, "NOT")) || !take(&mut words, "EXISTS"))
    {
        return Err(());
    }
    let name = object_name(&mut words)?;
    match operation.as_str() {
        "drop" => {
            if !take(&mut words, "CASCADE") {
                take(&mut words, "RESTRICT");
            }
            if !words.is_empty() {
                return Err(());
            }
        }
        "create" if kind == "index" => {
            if !take(&mut words, "ON") {
                return Err(());
            }
            object_name(&mut words)?;
            if words.first() != Some(&"(") || words.len() < 3 {
                return Err(());
            }
        }
        "create" if kind == "table" && words.first() == Some(&"(") && words.len() >= 3 => {}
        "create" if take(&mut words, "AS") && !words.is_empty() => {}
        "alter"
            if words.len() >= 2
                && matches!(
                    words[0].to_ascii_lowercase().as_str(),
                    "add"
                        | "drop"
                        | "rename"
                        | "alter"
                        | "set"
                        | "owner"
                        | "enable"
                        | "disable"
                        | "as"
                ) => {}
        _ => return Err(()),
    }
    if words.windows(2).any(|pair| {
        ["CREATE", "ALTER", "DROP"]
            .iter()
            .any(|k| pair[0].eq_ignore_ascii_case(k))
            && ["TABLE", "INDEX", "VIEW", "UNIQUE"]
                .iter()
                .any(|k| pair[1].eq_ignore_ascii_case(k))
    }) {
        return Err(());
    }
    Ok(Some(Declaration {
        operation,
        kind,
        name,
        line,
        statement: tokens.join("\0"),
    }))
}

/// Refuse the whole file if a statement cannot be accounted for. Limit both
/// per-statement scratch memory and the number of rows a file can produce.
fn declarations(mut text: &str) -> Result<Vec<Declaration>, ()> {
    if text.len() as u64 > crate::MAX_FILE_BYTES || text.contains('\0') {
        return Err(());
    }
    let mut rows = Vec::new();
    let mut words = Vec::new();
    let (mut line, mut first, mut depth) = (1, 1, 0usize);
    loop {
        let before = text;
        text = text.trim_start();
        line += before[..before.len() - text.len()].matches('\n').count();
        if let Some(rest) = text.strip_prefix("--") {
            text = &rest[rest.find(['\r', '\n']).unwrap_or(rest.len())..];
            continue;
        }
        if let Some(rest) = text.strip_prefix("/*") {
            let (body, tail) = rest.split_once("*/").ok_or(())?;
            if body.starts_with('!') || body.contains("/*") {
                return Err(());
            }
            line += body.matches('\n').count();
            text = tail;
            continue;
        }
        if text.is_empty() || text.starts_with(';') {
            if depth != 0 {
                return Err(());
            }
            if !words.is_empty()
                && let Some(row) = declaration(&words, first)?
            {
                if rows.len() >= 4096 {
                    return Err(());
                }
                rows.push(row);
            }
            words.clear();
            if text.is_empty() {
                return Ok(rows);
            }
            text = &text[1..];
            continue;
        }
        if words.is_empty() {
            first = line;
        }
        if words.len() >= 65_536 {
            return Err(());
        }
        let word = token(text)?;
        match word {
            "(" => depth += 1,
            ")" => depth = depth.checked_sub(1).ok_or(())?,
            _ => {}
        }
        words.push(word);
        line += word.matches('\n').count();
        text = &text[word.len()..];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoted_names_comments_and_literals_keep_statement_boundaries() {
        let sql = r#"BEGIN IMMEDIATE;
-- DROP TABLE hidden;
 /* CREATE TABLE
    hidden (a); */
 CrEaTe TABLE IF NOT EXISTS app."a""b" (id INT, val TEXT DEFAULT 'it''s; DROP TABLE fake;');
 CREATE UNIQUE INDEX IF NOT EXISTS idx ON app."a""b" (id);
 ALTER TABLE [job] ADD COLUMN done INT;
 CREATE OR REPLACE VIEW v AS SELECT '/*;*/';
 DROP VIEW IF EXISTS v;
 COMMIT;"#;
        let rows = declarations(sql).unwrap();
        let headers: Vec<_> = rows
            .iter()
            .map(|r| {
                (
                    r.operation.as_str(),
                    r.kind.as_str(),
                    r.name.as_str(),
                    r.line,
                )
            })
            .collect();
        assert_eq!(
            headers,
            [
                ("create", "table", "app.\"a\"\"b\"", 5),
                ("create", "index", "idx", 6),
                ("alter", "table", "[job]", 7),
                ("create", "view", "v", 8),
                ("drop", "view", "v", 9),
            ]
        );
    }

    #[test]
    fn body_changes_survive_but_comments_and_spacing_do_not() {
        let rows = declarations(
            "CREATE TABLE t(i int); CREATE TABLE t /* x */ ( i int ); CREATE TABLE t(i text)",
        )
        .unwrap();
        assert_eq!(rows[0].statement, rows[1].statement);
        assert_ne!(rows[0].statement, rows[2].statement);
    }

    #[test]
    fn unsupported_statements_and_cut_input_refuse_the_whole_file() {
        for sql in [
            "DROP TABLE t; SELECT 1;",
            "DROP TABLE t, other",
            "CREATE INDEX x ON t",
            "CREATE VIEW v AS $$DROP TABLE x;$$",
            "DROP VIEW \"cut",
            "DROP TABLE t; /*",
            "CREATE TABLE t(x",
            "DROP TABLE IF NOT EXISTS t",
            "CREATE TRIGGER t",
            "CREATE TABLE a(x) DROP TABLE b",
            "CREATE OR TABLE a(x)",
        ] {
            assert!(declarations(sql).is_err(), "{sql}");
        }
        assert!(declarations(&"DROP TABLE t;".repeat(4097)).is_err());
    }
}
