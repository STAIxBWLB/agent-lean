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
                Ok(Migration::default())
            }
        };
        let reason = match (read(old_path, old), read(path, new)) {
            (Ok(before), Ok(after)) => {
                self.added.extend(changes(path, &after.rows, &before.rows));
                self.removed
                    .extend(changes(old_path, &before.rows, &after.rows));
                if !before.partial && !after.partial {
                    return;
                }
                if before.rows.is_empty() && after.rows.is_empty() {
                    "unsupported-sql"
                } else {
                    "partial-sql"
                }
            }
            (Err(reason), _) | (_, Err(reason)) => reason,
        };
        self.unread.push(Unread {
            path: if path.ends_with(".sql") {
                path
            } else {
                old_path
            }
            .to_owned(),
            reason: reason.to_owned(),
        });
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

#[derive(Default)]
struct Migration {
    rows: Vec<Declaration>,
    partial: bool,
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
/// executable comments and dollar strings outside opaque function bodies.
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

/// Read PostgreSQL's tagged or untagged body as one token. Never split a
/// procedural block on semicolons or treat its internal DDL as a migration.
fn dollar_body(text: &str) -> Result<&str, ()> {
    let (tag, rest) = text[1..].split_once('$').ok_or(())?;
    if tag.len() > 63
        || tag.starts_with(|c: char| c.is_ascii_digit())
        || !tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Err(());
    }
    let delimiter = &text[..tag.len() + 2];
    let (_, tail) = rest.split_once(delimiter).ok_or(())?;
    Ok(&text[..text.len() - tail.len()])
}

/// Accept only statements with recognizable boundaries. Their contents do
/// not contribute rows. In particular a trigger with a BEGIN block is unsafe.
fn opaque(mut words: &[&str]) -> Result<bool, ()> {
    let valid = |ok: bool| ok.then_some(true).ok_or(());
    if take(&mut words, "INSERT") {
        if !take(&mut words, "INTO") {
            return Err(());
        }
        object_name(&mut words)?;
        if take(&mut words, "(") {
            let end = words.iter().position(|&w| w == ")").ok_or(())?;
            words = &words[end + 1..];
        }
        return valid(
            (take(&mut words, "VALUES") && words.first() == Some(&"(") && words.len() >= 3)
                || (take(&mut words, "SELECT") && !words.is_empty())
                || (take(&mut words, "DEFAULT") && take(&mut words, "VALUES") && words.is_empty()),
        );
    }
    if take(&mut words, "UPDATE") {
        object_name(&mut words)?;
        return valid(
            take(&mut words, "SET") && words.len() >= 3 && words[1..words.len() - 1].contains(&"="),
        );
    }
    if take(&mut words, "DELETE") {
        if !take(&mut words, "FROM") {
            return Err(());
        }
        object_name(&mut words)?;
        return valid(words.is_empty() || (take(&mut words, "WHERE") && !words.is_empty()));
    }
    if !take(&mut words, "CREATE") {
        return Ok(false);
    }
    let replace = take(&mut words, "OR");
    if replace && !take(&mut words, "REPLACE") {
        return Err(());
    }
    if !replace && take(&mut words, "SEQUENCE") {
        if take(&mut words, "IF") && !(take(&mut words, "NOT") && take(&mut words, "EXISTS")) {
            return Err(());
        }
        object_name(&mut words)?;
        return Ok(true);
    }
    if take(&mut words, "FUNCTION") {
        object_name(&mut words)?;
        let body = words.iter().position(|w| w.starts_with('$')).ok_or(())?;
        if words.first() != Some(&"(")
            || body < 5
            || !words[body - 1].eq_ignore_ascii_case("AS")
            || !words[..body]
                .iter()
                .any(|w| w.eq_ignore_ascii_case("RETURNS"))
        {
            return Err(());
        }
        words = &words[body + 1..];
        if take(&mut words, "LANGUAGE") {
            object_name(&mut words)?;
        }
        return valid(words.is_empty());
    }
    if take(&mut words, "TRIGGER") {
        object_name(&mut words)?;
        let execute = words
            .iter()
            .position(|w| w.eq_ignore_ascii_case("EXECUTE"))
            .ok_or(())?;
        if !words[..execute]
            .iter()
            .any(|w| w.eq_ignore_ascii_case("ON"))
        {
            return Err(());
        }
        words = &words[execute + 1..];
        if !(take(&mut words, "FUNCTION") || take(&mut words, "PROCEDURE")) {
            return Err(());
        }
        object_name(&mut words)?;
        return valid(words.first() == Some(&"(") && words.last() == Some(&")"));
    }
    Ok(false)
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
            if take(&mut words, "USING") {
                object_name(&mut words)?;
            }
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
    Ok(Some(Declaration {
        operation,
        kind,
        name,
        line,
        statement: tokens.join("\0"),
    }))
}

/// Common statement starts found inside another statement. Keep ON CONFLICT
/// DO UPDATE SET and trigger events distinct from UPDATE table SET.
fn missing_separator(tail: &[&str]) -> bool {
    tail.iter()
        .any(|w| w.eq_ignore_ascii_case("BEGIN") || w.eq_ignore_ascii_case("CREATE"))
        || tail.windows(2).any(|p| {
            (p[0].eq_ignore_ascii_case("INSERT") && p[1].eq_ignore_ascii_case("INTO"))
                || (p[0].eq_ignore_ascii_case("DELETE") && p[1].eq_ignore_ascii_case("FROM"))
                || (["ALTER", "DROP"]
                    .iter()
                    .any(|k| p[0].eq_ignore_ascii_case(k))
                    && ["TABLE", "INDEX", "VIEW", "TRIGGER", "SEQUENCE", "FUNCTION"]
                        .iter()
                        .any(|k| p[1].eq_ignore_ascii_case(k)))
        })
        || tail
            .windows(3)
            .any(|p| p[0].eq_ignore_ascii_case("UPDATE") && p[2].eq_ignore_ascii_case("SET"))
}

/// Refuse the whole file on ambiguous boundaries, including a missing
/// terminator before another declaration. Opaque statements share the budget.
fn declarations(mut text: &str) -> Result<Migration, ()> {
    if text.len() as u64 > crate::MAX_FILE_BYTES || text.contains('\0') {
        return Err(());
    }
    let mut migration = Migration::default();
    let mut statements = 0;
    let mut words: Vec<&str> = Vec::new();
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
            if !words.is_empty() {
                statements += 1;
                if statements > 4096 || missing_separator(&words[1..]) {
                    return Err(());
                }
                if opaque(&words)? {
                    migration.partial = true;
                } else if let Some(row) = declaration(&words, first)? {
                    migration.rows.push(row);
                }
            }
            words.clear();
            if text.is_empty() {
                return Ok(migration);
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
        let word = if text.starts_with('$')
            && words.last().is_some_and(|w| w.eq_ignore_ascii_case("AS"))
        {
            let mut header = &words[..];
            if !take(&mut header, "CREATE")
                || (take(&mut header, "OR") && !take(&mut header, "REPLACE"))
                || !take(&mut header, "FUNCTION")
            {
                return Err(());
            }
            dollar_body(text)?
        } else {
            token(text)?
        };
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
        let rows = declarations(sql).unwrap().rows;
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
        .unwrap()
        .rows;
        assert_eq!(rows[0].statement, rows[1].statement);
        assert_ne!(rows[0].statement, rows[2].statement);
    }

    #[test]
    fn postgres_index_methods_survive_a_mixed_migration() {
        let sql = "CREATE INDEX by_doc ON entries USING gin (document);";
        let pure = declarations(sql).unwrap();
        assert!(!pure.partial);
        let mixed = declarations(&format!("{sql} INSERT INTO entries VALUES ('hidden');")).unwrap();
        assert!(mixed.partial);
        assert_eq!(mixed.rows.len(), 1);
        assert_eq!(mixed.rows[0].name, "by_doc");
        assert_eq!(mixed.rows[0].statement, pure.rows[0].statement);
        assert!(declarations("CREATE INDEX by_doc ON entries USING (document);").is_err());
    }

    #[test]
    fn function_bodies_and_triggers_are_opaque() {
        for tag in ["$$", "$body_1$"] {
            let text = format!(
                "CREATE OR REPLACE FUNCTION log_it() RETURNS trigger AS {tag}\n\
                 BEGIN DELETE FROM t; DROP TABLE fake; RETURN NEW; END;\n\
                 {tag} LANGUAGE plpgsql;\n\
                 CREATE TRIGGER audit BEFORE INSERT ON jobs FOR EACH ROW EXECUTE FUNCTION log_it();\n\
                 CREATE SEQUENCE IF NOT EXISTS jobs_seq START WITH 1;\n\
                 CREATE TABLE ok(i int);"
            );
            let migration = declarations(&text).unwrap();
            assert!(migration.partial);
            assert_eq!(migration.rows.len(), 1);
            assert_eq!(migration.rows[0].name, "ok");
            assert_eq!(migration.rows[0].line, 6);
        }
    }

    #[test]
    fn partial_coverage_is_independent_of_the_number_of_changed_rows() {
        let mut delta = SqlDelta::default();
        let dml = Side::Content(b"INSERT INTO jobs VALUES (1);");
        let ddl = Side::Content(b"DROP VIEW v;");
        let mixed = Side::Content(b"DELETE FROM jobs; DROP VIEW v;");
        delta.compare("a.sql", ddl, "a.sql", mixed);
        delta.compare("b.sql", mixed, "b.sql", dml);
        delta.compare("c.sql", dml, "c.sql", ddl);
        assert_eq!(delta.unread.len(), 3);
        assert!(delta.unread.iter().all(|u| u.reason == "partial-sql"));
        assert_eq!(delta.removed.len(), 1);
        assert_eq!(delta.removed[0].path, "b.sql");
        assert_eq!(delta.added.len(), 1);
        assert_eq!(delta.added[0].path, "c.sql");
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
            "DROP VIEW v; INSERT INTO bad VALUES (",
            "DROP VIEW v; INSERT INTO bad VALUES (1) DROP TABLE fake;",
            "CREATE TABLE t(x) INSERT INTO t VALUES (1);",
            "CREATE TABLE t(x) UPDATE t SET x = 2;",
            "CREATE TABLE t(x) DELETE FROM t;",
            "DROP VIEW v; UPDATE t SET name=;",
            "DROP VIEW v; DELETE FROM t WHERE;",
            "DROP VIEW v; CREATE FUNCTION f() RETURNS void AS $bad$ DROP TABLE fake; $$;",
            "DROP VIEW v; CREATE TRIGGER tr AFTER INSERT ON t BEGIN DELETE FROM t; DROP TABLE fake; END;",
            "DROP VIEW v; CREATE FUNCTION f() RETURNS void BEGIN DROP TABLE fake; END;",
        ] {
            assert!(declarations(sql).is_err(), "{sql}");
        }
        assert!(declarations(&"DROP TABLE t;".repeat(4097)).is_err());
        assert!(declarations(&("DELETE FROM t;".repeat(4096) + "DROP TABLE t;")).is_err());
        assert!(
            declarations(
                &("DROP VIEW v; UPDATE t SET x = ".to_owned() + &"1+".repeat(33_000) + "2;")
            )
            .is_err()
        );
    }
}
