//! Per-line marker scan. No language parsing: each line is classified on its own bytes.

/// Most bytes kept for a marker's text.
pub const TEXT_LIMIT: usize = 400;

/// One line that contains `<word>:`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    /// 1-based line number.
    pub line: usize,
    /// `Some(text)` for a marker, `None` for a mention.
    pub marker: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Leader {
    /// `//`, `///`, `//!`
    Line,
    /// `/*`, `/**`
    Block,
    /// a line-leading `*`
    Star,
    /// `#`
    Hash,
    /// `--`
    Dash,
    /// `<!--`
    Html,
}

/// Longest leader recognized right before the word (a run like `////` counts from its tail).
const MAX_LEADER: usize = 16;

fn is_ws(b: u8) -> bool {
    b == b' ' || b == b'\t'
}

/// Whether a path is a code file, where the second marker rule applies.
pub fn is_code_path(path: &str) -> bool {
    const PROSE: [&str; 8] = [
        ".md",
        ".markdown",
        ".mdx",
        ".rst",
        ".adoc",
        ".txt",
        ".json",
        ".jsonl",
    ];
    let name = path.rsplit('/').next().unwrap_or(path);
    let lower = name.to_ascii_lowercase();
    !PROSE.iter().any(|ext| lower.ends_with(ext))
}

/// The comment leader starting at `p`, with its length.
fn leader_at(line: &[u8], p: usize) -> Option<(usize, Leader)> {
    let rest = &line[p..];
    let run = |from: usize, b: u8| from + rest[from..].iter().take_while(|&&c| c == b).count();
    if rest.starts_with(b"<!--") {
        Some((4, Leader::Html))
    } else if rest.starts_with(b"/*") {
        Some((run(2, b'*'), Leader::Block))
    } else if rest.starts_with(b"//") {
        let n = run(2, b'/');
        let n = if rest.get(n) == Some(&b'!') { n + 1 } else { n };
        Some((n, Leader::Line))
    } else if rest.starts_with(b"#") {
        Some((run(1, b'#'), Leader::Hash))
    } else if rest.starts_with(b"--") {
        Some((run(2, b'-'), Leader::Dash))
    } else if rest.starts_with(b"*") && line[..p].iter().all(|&b| is_ws(b)) {
        Some((run(1, b'*'), Leader::Star))
    } else {
        None
    }
}

/// Rule 1: `<word>:` follows a leader with only whitespace between.
fn direct_leader(line: &[u8], idx: usize) -> Option<(usize, Leader)> {
    let mut end = idx;
    while end > 0 && is_ws(line[end - 1]) {
        end -= 1;
    }
    // A leader ends right before the word, so only starts close to `end` can match.
    (end.saturating_sub(MAX_LEADER)..end).find_map(|p| match leader_at(&line[..end], p) {
        Some((n, kind)) if p + n == end => Some((p, kind)),
        _ => None,
    })
}

/// Rule 2 (code files): the first leader at line start or after whitespace and followed by
/// whitespace opens a comment; returns its start, the leader end and where it closes on the line.
fn line_comment(line: &[u8]) -> Option<(usize, usize, Leader, Option<usize>)> {
    (0..line.len()).find_map(|p| {
        if p > 0 && !is_ws(line[p - 1]) {
            return None;
        }
        match leader_at(line, p) {
            Some((n, kind)) if line.get(p + n).is_some_and(|&b| is_ws(b)) => {
                let close = closer(kind).and_then(|c| find(line, c, p + n));
                Some((p, p + n, kind, close))
            }
            _ => None,
        }
    })
}

/// Whether `<word>:` at `idx` lies in that comment, preceded by whitespace.
fn earlier_leader(
    line: &[u8],
    idx: usize,
    comment: Option<(usize, usize, Leader, Option<usize>)>,
) -> Option<(usize, Leader)> {
    let (p, end, kind, close) = comment?;
    (idx > end && is_ws(line[idx - 1]) && close.is_none_or(|c| c >= idx)).then_some((p, kind))
}

fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    let first = needle[0];
    let mut i = from;
    while i + needle.len() <= hay.len() {
        let off = hay[i..].iter().position(|&b| b == first)?;
        i += off;
        if hay[i..].starts_with(needle) {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn trim(mut s: &[u8]) -> &[u8] {
    while let [b, rest @ ..] = s {
        if b.is_ascii_whitespace() {
            s = rest;
        } else {
            break;
        }
    }
    while let [rest @ .., b] = s {
        if b.is_ascii_whitespace() {
            s = rest;
        } else {
            break;
        }
    }
    s
}

fn strip_closer(s: &[u8]) -> &[u8] {
    let s = trim(s);
    let s = s
        .strip_suffix(b"*/")
        .or_else(|| s.strip_suffix(b"-->"))
        .unwrap_or(s);
    trim(s)
}

fn closer(kind: Leader) -> Option<&'static [u8]> {
    match kind {
        Leader::Block | Leader::Star => Some(b"*/"),
        Leader::Html => Some(b"-->"),
        _ => None,
    }
}

/// Text of one continuation line, or `None` when the comment block ends.
fn continuation(line: &[u8], kind: Leader, open: bool) -> Option<&[u8]> {
    let t = trim(line);
    if open {
        let close = closer(kind).unwrap_or(b"*/");
        if find(t, close, 0) == Some(0) {
            return None;
        }
        let t = t.strip_prefix(b"*").map(trim).unwrap_or(t);
        let t = match find(t, close, 0) {
            Some(i) => trim(&t[..i]),
            None => t,
        };
        return (!t.is_empty()).then_some(t);
    }
    if t.starts_with(b"*/") {
        return None;
    }
    let (n, k) = leader_at(t, 0)?;
    let same = match kind {
        Leader::Line => k == Leader::Line,
        Leader::Star => k == Leader::Star,
        Leader::Hash => k == Leader::Hash,
        Leader::Dash => k == Leader::Dash,
        _ => false,
    };
    if !same {
        return None;
    }
    let body = trim(&t[n..]);
    // A star line that closes the comment ends the text at the closer.
    let body = match (k, find(body, b"*/", 0)) {
        (Leader::Star, Some(i)) => trim(&body[..i]),
        _ => body,
    };
    (!body.is_empty()).then_some(body)
}

fn cap(mut text: String) -> String {
    if text.len() > TEXT_LIMIT {
        let mut end = TEXT_LIMIT;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text.truncate(text.trim_end().len());
    }
    text
}

/// Classify every line of `bytes` that contains `<word>:`.
pub fn scan_text(bytes: &[u8], word: &str, code: bool) -> Vec<Hit> {
    let mut needle = word.as_bytes().to_vec();
    needle.push(b':');
    if find(bytes, &needle, 0).is_none() {
        return Vec::new();
    }
    let lines: Vec<&[u8]> = bytes
        .split(|&b| b == b'\n')
        .map(|l| l.strip_suffix(b"\r").unwrap_or(l))
        .collect();
    let has = |l: &[u8]| find(l, &needle, 0).is_some();
    let mut hits = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let mut from = 0;
        let mut found = None;
        let mut any = false;
        let mut comment = None;
        while let Some(idx) = find(line, &needle, from) {
            any = true;
            let kind = direct_leader(line, idx).or_else(|| {
                if code {
                    let c = *comment.get_or_insert_with(|| line_comment(line));
                    earlier_leader(line, idx, c)
                } else {
                    None
                }
            });
            if let Some((pos, kind)) = kind {
                found = Some((idx, pos, kind));
                break;
            }
            from = idx + 1;
        }
        if !any {
            continue;
        }
        let Some((idx, pos, kind)) = found else {
            hits.push(Hit {
                line: i + 1,
                marker: None,
            });
            continue;
        };
        let rest = &line[idx + needle.len()..];
        // The text ends at a closer on the same line; such a comment has no continuation.
        let closed_at = closer(kind).and_then(|c| find(rest, c, 0));
        let rest = closed_at.map_or(rest, |i| &rest[..i]);
        let open = closed_at.is_none() && matches!(kind, Leader::Block | Leader::Html);
        let mut text = String::from_utf8_lossy(strip_closer(rest)).into_owned();
        // A comment after code on the same line has no continuation lines.
        let leading = line[..pos].iter().all(|&b| is_ws(b));
        let mut j = i + 1;
        while closed_at.is_none()
            && (leading || open)
            && text.len() < TEXT_LIMIT
            && j < lines.len()
            && !has(lines[j])
        {
            let Some(part) = continuation(lines[j], kind, open) else {
                break;
            };
            if !text.is_empty() {
                text.push(' ');
            }
            text.push_str(&String::from_utf8_lossy(part));
            if closer(kind).is_some_and(|c| find(lines[j], c, 0).is_some()) {
                break;
            }
            j += 1;
        }
        hits.push(Hit {
            line: i + 1,
            marker: Some(cap(text)),
        });
    }
    hits
}

/// Issue references in marker text: `#N` and `owner/repo#N`, in order, without repeats.
pub fn issue_refs(text: &str) -> Vec<String> {
    let b = text.as_bytes();
    let name = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'-' | b'/');
    let mut out: Vec<String> = Vec::new();
    for (i, &c) in b.iter().enumerate() {
        if c != b'#' {
            continue;
        }
        let digits = b[i + 1..].iter().take_while(|d| d.is_ascii_digit()).count();
        if digits == 0 {
            continue;
        }
        let end = i + 1 + digits;
        if b.get(end)
            .is_some_and(|&d| d.is_ascii_alphanumeric() || d == b'_')
        {
            continue;
        }
        let mut start = i;
        while start > 0 && name(b[start - 1]) {
            start -= 1;
        }
        let owner_repo = &text[start..i];
        let valid = owner_repo.is_empty() || {
            let mut parts = owner_repo.split('/');
            matches!((parts.next(), parts.next(), parts.next()),
                (Some(o), Some(r), None) if !o.is_empty() && !r.is_empty())
        };
        if valid {
            let r = text[start..end].to_string();
            if !out.contains(&r) {
                out.push(r);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(line: &str, code: bool) -> Option<String> {
        let hits = scan_text(line.as_bytes(), "ponytail", code);
        assert_eq!(hits.len(), 1, "{line}");
        hits[0].marker.clone()
    }

    #[test]
    fn direct_leaders_are_markers() {
        for l in [
            "// ponytail: a",
            "/// ponytail: a",
            "//! ponytail: a",
            "/* ponytail: a */",
            "/** ponytail: a */",
            "  * ponytail: a",
            "# ponytail: a",
            "-- ponytail: a",
            "<!-- ponytail: a -->",
            "x = 1  # ponytail: a",
        ] {
            assert_eq!(one(l, true).as_deref(), Some("a"), "{l}");
            assert_eq!(one(l, false).as_deref(), Some("a"), "{l}");
        }
    }

    #[test]
    fn later_in_a_code_comment() {
        let l = "/** What it does. ponytail: ceiling */";
        assert_eq!(one(l, true).as_deref(), Some("ceiling"));
        assert_eq!(one(l, false), None);
        assert_eq!(one("// see `ponytail:` here", true), None);
        assert_eq!(one("let s = \"ponytail: x\";", true), None);
        assert_eq!(one("x // y \"ponytail: q\"", true), None);
        assert_eq!(one("/* a */ ponytail: b", true), None);
    }

    #[test]
    fn continuation_and_stop() {
        let src = "// ponytail: one\n// two\n// ponytail: three\n// four\ncode\n";
        let hits = scan_text(src.as_bytes(), "ponytail", true);
        assert_eq!(hits[0].marker.as_deref(), Some("one two"));
        assert_eq!(hits[1].marker.as_deref(), Some("three four"));
        let block = "/* ponytail: a\n * b\n   c\n */\nx";
        assert_eq!(
            scan_text(block.as_bytes(), "ponytail", true)[0]
                .marker
                .as_deref(),
            Some("a b c")
        );
        let doc = "/**\n * ponytail: a\n * b\n */\n";
        assert_eq!(
            scan_text(doc.as_bytes(), "ponytail", true)[0]
                .marker
                .as_deref(),
            Some("a b")
        );
        let closing = "/**\n * ponytail: a\n * b */\nx";
        assert_eq!(
            scan_text(closing.as_bytes(), "ponytail", true)[0]
                .marker
                .as_deref(),
            Some("a b")
        );
    }

    #[test]
    fn long_line_stays_linear() {
        let line = "ponytail: ".repeat(20_000);
        let hits = scan_text(line.as_bytes(), "ponytail", true);
        assert_eq!(hits.len(), 1);
    }

    #[test]
    fn empty_marker_with_inline_closer() {
        for src in [
            "/* ponytail: */\n/* next */",
            "/* ponytail: */ code",
            "<!-- ponytail:-->",
            " * ponytail: */\n * x",
            "/** a. ponytail: */\n * x",
        ] {
            let hits = scan_text(src.as_bytes(), "ponytail", true);
            assert_eq!(hits[0].marker.as_deref(), Some(""), "{src:?}");
        }
    }

    #[test]
    fn issues() {
        assert_eq!(
            issue_refs("see #12, acme/tool#3 and x#4 and #5a, #12"),
            vec!["#12", "acme/tool#3"]
        );
    }
}
