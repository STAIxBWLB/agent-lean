//! Per-line marker rules, optionally restricted to comments.

/// Most bytes kept for a marker's text.
pub const TEXT_LIMIT: usize = 400;

/// One line that contains `<word>:`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    /// 1-based line number.
    pub line: usize,
    /// `Some(text)` for a marker, `None` for a mention.
    pub marker: Option<String>,
    /// Issue references in the marker text.
    pub issues: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Leader {
    /// `//`, `///` or `//!`: each form is its own comment block.
    Line(LineForm),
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

/// The form of a `//` comment; a change of form ends a marker's text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LineForm {
    Plain,
    Doc,
    InnerDoc,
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
/// Index of the first non-whitespace byte: the only place a line-leading `*` can stand.
fn lead(line: &[u8]) -> usize {
    line.iter().take_while(|&&b| is_ws(b)).count()
}

/// The comment leader starting at `p`; `lead` is [`lead`] of the line, computed once.
fn leader_at(line: &[u8], p: usize, lead: usize) -> Option<(usize, Leader)> {
    let rest = &line[p..];
    let run = |from: usize, b: u8| from + rest[from..].iter().take_while(|&&c| c == b).count();
    if rest.starts_with(b"<!--") {
        Some((4, Leader::Html))
    } else if rest.starts_with(b"/*") {
        Some((run(2, b'*'), Leader::Block))
    } else if rest.starts_with(b"//") {
        let n = run(2, b'/');
        // Only `//!` is an inner doc comment; `///!` is a `///` comment, its `!` part of the
        // leader so that a marker right after it is still a direct one.
        let bang = rest.get(n) == Some(&b'!');
        if n == 2 && bang {
            Some((n + 1, Leader::Line(LineForm::InnerDoc)))
        } else if n == 3 {
            Some((n + usize::from(bang), Leader::Line(LineForm::Doc)))
        } else {
            Some((n, Leader::Line(LineForm::Plain)))
        }
    } else if rest.starts_with(b"#") {
        Some((run(1, b'#'), Leader::Hash))
    } else if rest.starts_with(b"--") {
        Some((run(2, b'-'), Leader::Dash))
    } else if rest.starts_with(b"*") && p == lead {
        Some((run(1, b'*'), Leader::Star))
    } else {
        None
    }
}

/// Rule 1: `<word>:` follows a leader with only whitespace between.
fn direct_leader(line: &[u8], idx: usize, line_lead: usize) -> Option<(usize, Leader)> {
    let mut end = idx;
    while end > 0 && is_ws(line[end - 1]) {
        end -= 1;
    }
    // A leader ends right before the word, so only starts close to `end` can match.
    let first = line_lead.min(end);
    let window = end.saturating_sub(MAX_LEADER);
    // A leader starts at the beginning of its run: `///` is not `//` at offset 1. A run longer
    // than the window counts from its tail, and the `/` before a `/*` is not part of a run.
    let mid_run = |p: usize, kind: Leader| {
        p > window
            && line[p - 1] == line[p]
            && matches!(kind, Leader::Line(_) | Leader::Hash | Leader::Dash)
    };
    (window..end).find_map(|p| match leader_at(&line[..end], p, first) {
        Some((n, kind)) if p + n == end && !mid_run(p, kind) => Some((p, kind)),
        _ => None,
    })
}

/// A comment on one line: start, leader end, kind, and where it closes on the line.
type Comment = (usize, usize, Leader, Option<usize>);

/// Rule 2 (code files): comments that open at line start or after whitespace with a leader
/// followed by whitespace. After a comment closes on the line, the search goes on behind it.
fn line_comments(line: &[u8]) -> Vec<Comment> {
    let first = lead(line);
    let mut out = Vec::new();
    let mut p = 0;
    while p < line.len() {
        // Only a boundary can open a comment; checking it first keeps long runs linear.
        if p > 0 && !is_ws(line[p - 1]) {
            p += 1;
            continue;
        }
        match leader_at(line, p, first) {
            Some((n, kind)) if line.get(p + n).is_some_and(|&b| is_ws(b)) => {
                let close = closer(kind).and_then(|c| find_closer(line, c, p + n));
                out.push((p, p + n, kind, close));
                match close {
                    Some(c) => p = c + closer(kind).map_or(0, <[u8]>::len),
                    None => break,
                }
            }
            _ => p += 1,
        }
    }
    out
}

/// Whether `<word>:` at `idx` lies in one of those comments, preceded by whitespace.
fn earlier_leader(line: &[u8], idx: usize, comments: &[Comment]) -> Option<(usize, Leader)> {
    if !is_ws(line[idx - 1]) {
        return None;
    }
    comments
        .iter()
        .find(|&&(_, end, _, close)| idx > end && close.is_none_or(|c| c >= idx))
        .map(|&(p, _, kind, _)| (p, kind))
}

/// Start of a closer at or after `from`; for `*/` the whole star run (`**/`) counts.
fn find_closer(hay: &[u8], close: &[u8], from: usize) -> Option<usize> {
    let mut i = find(hay, close, from)?;
    if close == b"*/" {
        while i > from && hay[i - 1] == b'*' {
            i -= 1;
        }
    }
    Some(i)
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
    let body = if open {
        let close = closer(kind).unwrap_or(b"*/");
        let t = match find_closer(t, close, 0) {
            Some(0) => return None,
            Some(i) => &t[..i],
            None => t,
        };
        trim(t.strip_prefix(b"*").unwrap_or(t))
    } else {
        let (n, k) = leader_at(t, 0, 0)?;
        let same = match kind {
            Leader::Line(form) => k == Leader::Line(form),
            Leader::Star => k == Leader::Star,
            Leader::Hash => k == Leader::Hash,
            Leader::Dash => k == Leader::Dash,
            _ => false,
        };
        if !same {
            return None;
        }
        if k == Leader::Star {
            // ` */` or ` **/` ends the block; ` * b */` keeps `b`.
            match find_closer(t, b"*/", 0) {
                Some(0) => return None,
                Some(i) => trim(&t[n.min(i)..i]),
                None => trim(&t[n..]),
            }
        } else {
            trim(&t[n..])
        }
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

/// Where the marker on a line starts: the word, the leader position and its kind.
type Found = (usize, usize, Leader);

fn classify(line: &[u8], needle: &[u8], code: bool) -> Option<Option<Found>> {
    let mut from = 0;
    let mut any = false;
    let mut comments = None;
    let mut line_lead = None;
    while let Some(idx) = find(line, needle, from) {
        any = true;
        let kind =
            direct_leader(line, idx, *line_lead.get_or_insert_with(|| lead(line))).or_else(|| {
                if code && idx > 0 {
                    let c = comments.get_or_insert_with(|| line_comments(line));
                    earlier_leader(line, idx, c)
                } else {
                    None
                }
            });
        if let Some((pos, kind)) = kind {
            return Some(Some((idx, pos, kind)));
        }
        from = idx + 1;
    }
    any.then_some(None)
}

/// Visit whole block comments and consecutive lines of // comments. Keep
/// delimiters for the line rules, but never pass surrounding code as text.
fn rust_comments(bytes: &[u8], mut visit: impl FnMut(usize, usize)) {
    let mut i = 0;
    while i < bytes.len() {
        let start = i;
        match bytes[i] {
            b'/' if bytes[i..].starts_with(b"//") => {
                loop {
                    i = find(bytes, b"\n", i).unwrap_or(bytes.len());
                    if i == bytes.len() {
                        break;
                    }
                    let next = i + 1 + lead(&bytes[i + 1..]);
                    if !bytes[next..].starts_with(b"//") {
                        break;
                    }
                    i = next;
                }
                visit(start, i);
            }
            b'/' if bytes[i..].starts_with(b"/*") => {
                i += 2;
                let mut depth = 1;
                while i < bytes.len() && depth > 0 {
                    if bytes[i..].starts_with(b"/*") {
                        depth += 1;
                        i += 2;
                    } else if bytes[i..].starts_with(b"*/") {
                        depth -= 1;
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
                // Exclude the outer closer even if an inner line leader
                // (for example //) supplies the marker.
                let mut end = i;
                if depth == 0 {
                    end -= 1;
                    while end > start + 2 && bytes[end - 1] == b'*' {
                        end -= 1;
                    }
                }
                visit(start, end);
            }
            // A quote inside a character or byte character cannot open a string.
            // Do not search ahead for a closing apostrophe across a lifetime.
            b'\'' => {
                let body = &bytes[i + 1..];
                let len = match body {
                    [b'\\', b'x', _, _, ..] => 4,
                    [b'\\', b'u', b'{', tail @ ..] => {
                        let digits = tail
                            .iter()
                            .take_while(|&&b| b.is_ascii_hexdigit() || b == b'_')
                            .count();
                        if tail.get(digits) != Some(&b'}') {
                            i += 1;
                            continue;
                        }
                        4 + digits
                    }
                    [b'\\', _, ..] => 2,
                    [first, ..] if (2..=4).contains(&first.leading_ones()) => {
                        first.leading_ones() as usize
                    }
                    _ => 1,
                };
                i += if body.get(len) == Some(&b'\'') {
                    len + 2
                } else {
                    1
                };
            }
            b'"' => {
                // Includes byte and C strings, whose prefix is consumed below.
                i += 1;
                while i < bytes.len() {
                    match bytes[i] {
                        b'\\' => i += 2,
                        b'"' => {
                            i += 1;
                            break;
                        }
                        _ => i += 1,
                    }
                }
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' | 128..=255 => {
                i += 1;
                while i < bytes.len()
                    && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] >= 128)
                {
                    i += 1;
                }
                if !matches!(&bytes[start..i], b"r" | b"br" | b"cr") {
                    continue;
                }
                let hashes = i;
                while bytes.get(i) == Some(&b'#') {
                    i += 1;
                }
                if bytes.get(i) != Some(&b'"') {
                    continue; // identifier, including r#name
                }
                let suffix = &bytes[hashes..i];
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'"' && bytes[i + 1..].starts_with(suffix) {
                        i += 1 + suffix.len();
                        break;
                    }
                    i += 1;
                }
            }
            _ => i += 1,
        }
    }
}

/// Supplied by the CLI to keep syntax grammars out of the ledger crate.
pub type CommentReader = fn(&str, &[u8]) -> Option<Vec<std::ops::Range<usize>>>;

/// The flag records fallback on this particular file, including a failed parse.
pub(crate) fn scan_path(
    bytes: &[u8],
    word: &str,
    path: &str,
    comments: Option<CommentReader>,
) -> (Vec<Hit>, bool) {
    let Some(reader) = comments else {
        return (scan_text(bytes, word, is_code_path(path)), false);
    };
    let needle = format!("{word}:");
    let mut hits: Vec<_> = bytes
        .split(|&b| b == b'\n')
        .enumerate()
        .filter(|(_, line)| find(line, needle.as_bytes(), 0).is_some())
        .map(|(i, _)| Hit {
            line: i + 1,
            marker: None,
            issues: Vec::new(),
        })
        .collect();
    if hits.is_empty() {
        return (hits, false);
    }

    // Promote only the first accepted occurrence per physical line. A literal
    // before the comment remains invisible to the leader and continuation rules.
    let mut cursor = 0;
    let mut line_offset = 0;
    let mut index = 0;
    let mut visit = |start: usize, end: usize| {
        if find(&bytes[start..end], needle.as_bytes(), 0).is_none() {
            return;
        }
        line_offset += bytes[cursor..start].iter().filter(|&&b| b == b'\n').count();
        cursor = start;
        let inline = bytes[..start]
            .iter()
            .rev()
            .find(|&&b| !is_ws(b))
            .is_some_and(|&b| b != b'\n');
        // Preserve whether code and whitespace precede this leader without
        // copying an arbitrarily long prefix for every comment on the line.
        let prefixed;
        let mut comment = &bytes[start..end];
        if inline {
            let prefix: &[u8] = if is_ws(bytes[start - 1]) { b"; " } else { b";" };
            prefixed = [prefix, comment].concat();
            comment = &prefixed;
        }
        for mut hit in scan_text(comment, word, true) {
            if hit.marker.is_none() {
                continue;
            }
            hit.line += line_offset;
            while index < hits.len() && hits[index].line < hit.line {
                index += 1;
            }
            if let Some(slot) = hits.get_mut(index)
                && slot.line == hit.line
                && slot.marker.is_none()
            {
                *slot = hit;
            }
        }
    };
    if path.ends_with(".rs") {
        rust_comments(bytes, visit);
    } else if let Some(spans) = reader(path, bytes) {
        for span in spans {
            let comment = &bytes[span.clone()];
            let mut end = span.end;
            if comment.starts_with(b"/*") && comment.ends_with(b"*/") {
                end -= 1;
                while end > span.start + 2 && bytes[end - 1] == b'*' {
                    end -= 1;
                }
            }
            visit(span.start, end);
        }
    } else {
        return (scan_text(bytes, word, is_code_path(path)), true);
    }
    (hits, false)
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
    let classes: Vec<Option<Option<Found>>> =
        lines.iter().map(|l| classify(l, &needle, code)).collect();
    let mut hits = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let Some(class) = classes[i] else {
            continue;
        };
        let Some((idx, pos, kind)) = class else {
            hits.push(Hit {
                line: i + 1,
                marker: None,
                issues: Vec::new(),
            });
            continue;
        };
        let rest = &line[idx + needle.len()..];
        // The text ends at a closer on the same line; such a comment has no continuation.
        let closed_at = closer(kind).and_then(|c| find_closer(rest, c, 0));
        let rest = closed_at.map_or(rest, |i| &rest[..i]);
        let open = closed_at.is_none() && matches!(kind, Leader::Block | Leader::Html);
        let mut text = String::from_utf8_lossy(trim(rest)).into_owned();
        // A comment after code on the same line has no continuation lines.
        let leading = line[..pos].iter().all(|&b| is_ws(b));
        let mut j = i + 1;
        // Only a following marker ends the text; a mention is part of it.
        while closed_at.is_none()
            && (leading || open)
            && text.len() < TEXT_LIMIT
            && j < lines.len()
            && !matches!(classes[j], Some(Some(_)))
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
        // References come from the whole text, so a cut never shortens a number.
        let full = issue_refs(&text);
        let text = cap(text);
        let issues = issue_refs(&text)
            .into_iter()
            .filter(|r| full.contains(r))
            .collect();
        hits.push(Hit {
            line: i + 1,
            marker: Some(text),
            issues,
        });
    }
    hits
}

fn owner_repo_valid(s: &str) -> bool {
    let mut parts = s.split('/');
    matches!((parts.next(), parts.next(), parts.next()),
        (Some(o), Some(r), None) if !o.is_empty() && !r.is_empty())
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
        // `12/#13` or `20-#24`: a separator before `#` still leaves a plain `#N`.
        let plain = i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_');
        let start = if plain && !owner_repo_valid(owner_repo) {
            i
        } else {
            start
        };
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

    fn rust_hits(bytes: &[u8]) -> Vec<Hit> {
        scan_path(bytes, "tag", "sample.rs", Some(|_, _| unreachable!())).0
    }

    #[test]
    fn rust_literals_are_mentions_and_comments_survive() {
        let src = r####"let s = "escaped \" // tag: string";
let multi = "begin
// tag: still string
end"; // tag: after
let raw = r###" "## // tag: raw
/* tag: raw too */ "###;
let b = br#" " // tag: bytes "#;
let c = cr#" " // tag: raw C "#;
let bytes = b"// tag: bytes";
let c = c"/* tag: C */";
let quote = '"'; // tag: char
let q = b'\''; // tag: byte
fn f<'a>(r#type: &'a str) {} // tag: lifetime
/* outer /* tag: nested */ end */ let s = "// tag: fake";
/* outer /* inside */ // tag: still inside */ let x = 1;
let x = 1;/* tag: first */ /* tag: last */
"####;
        let hits = rust_hits(src.as_bytes());
        let markers: Vec<_> = hits
            .iter()
            .filter_map(|h| h.marker.as_deref().map(|m| (h.line, m)))
            .collect();
        assert_eq!(hits.len(), 15);
        assert_eq!(
            markers,
            [
                (4, "after"),
                (11, "char"),
                (12, "byte"),
                (13, "lifetime"),
                (14, "nested"),
                (15, "still inside"),
                (16, "first")
            ]
        );
    }

    #[test]
    fn adjacent_char_literals_do_not_hide_empty_comments() {
        for code in [
            r#"let a = ['\x41','"'];"#,
            r#"let a = ['\u{41}','"'];"#,
            r#"let a = ['é','"'];"#,
            r#"matches!(c, 'é'|'"');"#,
            r#"let a = ['é', '"'];"#,
            r#"let a = ['한','"'];"#,
            r#"let a = ['🦀','"'];"#,
            r#"let a = [b'\x41',b'"'];"#,
        ] {
            let src = format!("{code}\n// tag:\nlet s = \"// tag: lit\";\n");
            let hits = rust_hits(src.as_bytes());
            assert_eq!(hits.len(), 2, "{code}");
            assert_eq!(
                (hits[0].line, hits[0].marker.as_deref()),
                (2, Some("")),
                "{code}"
            );
            assert_eq!((hits[1].line, &hits[1].marker), (3, &None), "{code}");
        }
    }

    #[test]
    fn rust_comment_boundaries_on_incomplete_or_non_utf8_input() {
        for prefix in ["let s = \"", "let r = r########\"", "let b = br#\""] {
            let src = format!("{prefix}{}// tag: example", "x".repeat(100_000));
            assert_eq!(rust_hits(src.as_bytes())[0].marker, None);
        }
        let mut bytes = vec![255];
        bytes.extend_from_slice(b" // tag: inline\r\n/* tag: open\r\n * next #23");
        let hits = rust_hits(&bytes);
        assert_eq!(hits[0].marker.as_deref(), Some("inline"));
        assert_eq!(hits[1].marker.as_deref(), Some("open next #23"));
        assert_eq!(hits[1].issues, ["#23"]);
        let deep = format!("{} tag: nested", "/*".repeat(50_000));
        assert_eq!(
            rust_hits(deep.as_bytes())[0].marker.as_deref(),
            Some("nested")
        );
    }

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
        for &run in b"-#/" {
            let mut line = b"x ponytail: ".to_vec();
            line.extend(std::iter::repeat_n(run, 200_000));
            let start = std::time::Instant::now();
            let hits = scan_text(&line, "ponytail", true);
            assert_eq!(hits.len(), 1);
            assert!(start.elapsed().as_secs() < 2, "run of {}", run as char);
        }
        // Spaces, then many `*x ` words: the line-leading `*` check must not rescan the prefix.
        let n = 80_000;
        let mut line = " ".repeat(n);
        line.push_str(&"*x ".repeat(n));
        line.push_str("ponytail: a");
        let start = std::time::Instant::now();
        assert_eq!(scan_text(line.as_bytes(), "ponytail", true).len(), 1);
        assert!(start.elapsed().as_millis() < 500, "{:?}", start.elapsed());
        // Spaces, then many non-marker occurrences: the leading blanks are counted once.
        let mut line = " ".repeat(n);
        line.push_str(&"x ponytail:".repeat(n));
        let start = std::time::Instant::now();
        assert_eq!(scan_text(line.as_bytes(), "ponytail", false).len(), 1);
        assert!(start.elapsed().as_millis() < 500, "{:?}", start.elapsed());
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

    /// Leader kinds crossed with closers, empty and non-empty text, same-line and next-line closing.
    #[test]
    fn closer_table() {
        let cases: &[(&str, Option<&str>)] = &[
            ("/* ponytail: */", Some("")),
            ("/* ponytail: **/", Some("")),
            ("/* ponytail: a */ code();", Some("a")),
            ("/* ponytail: a **/", Some("a")),
            ("{/* ponytail: */}", Some("")),
            ("/** ponytail:\n **/", Some("")),
            ("/** ponytail: a\n * b **/", Some("a b")),
            ("/** ponytail: a\n */", Some("a")),
            ("/**\n * ponytail:\n **/", Some("")),
            ("/**\n * ponytail:\n */", Some("")),
            ("/**\n * ponytail: a\n * b **/\nx", Some("a b")),
            ("/**\n * ponytail: a */\n * stray", Some("a")),
            ("<!-- ponytail: -->", Some("")),
            ("<!-- ponytail: a --> tail", Some("a")),
            ("<!-- ponytail: a\n b -->", Some("a b")),
            ("<!-- ponytail:\n-->", Some("")),
            ("// ponytail:", Some("")),
            ("// ponytail: a\n// b", Some("a b")),
            ("# ponytail:\n# b", Some("b")),
            ("-- ponytail: a\n-- b", Some("a b")),
            (
                "f(a, /* b */ c); // note. ponytail: ceiling",
                Some("ceiling"),
            ),
            (
                "let x: /* T */ u8 = 1; // cached. ponytail: no eviction",
                Some("no eviction"),
            ),
            ("/* a */ ponytail: b", None),
            ("x /* a */ y /* b */ ponytail: c", None),
        ];
        for (src, want) in cases {
            let hits = scan_text(src.as_bytes(), "ponytail", true);
            assert_eq!(hits[0].marker.as_deref(), *want, "{src:?}");
        }
    }

    #[test]
    fn mention_inside_text_does_not_end_it() {
        let src = "// ponytail: ceiling\n// the `ponytail:` word\n// upgrade in #12\n";
        let hits = scan_text(src.as_bytes(), "ponytail", true);
        assert_eq!(hits.len(), 2);
        assert_eq!(
            hits[0].marker.as_deref(),
            Some("ceiling the `ponytail:` word upgrade in #12")
        );
        assert_eq!(hits[0].issues, vec!["#12"]);
        assert_eq!(hits[1].marker, None);
    }

    #[test]
    fn line_comment_form_change_ends_the_text() {
        let src = "// ponytail:\n/// Returns the cache, see #9\nfn f() {}\n";
        let hit = &scan_text(src.as_bytes(), "ponytail", true)[0];
        assert_eq!(hit.marker.as_deref(), Some(""));
        assert!(hit.issues.is_empty());
        let src = "/// ponytail: a\n/// b\n// c\n";
        assert_eq!(
            scan_text(src.as_bytes(), "ponytail", true)[0]
                .marker
                .as_deref(),
            Some("a b")
        );
        let src = "///! ponytail: a\n///! b\n";
        assert_eq!(
            scan_text(src.as_bytes(), "ponytail", true)[0]
                .marker
                .as_deref(),
            Some("a b")
        );
        let src = "## ponytail: a\n## b\n";
        assert_eq!(
            scan_text(src.as_bytes(), "ponytail", true)[0]
                .marker
                .as_deref(),
            Some("a b")
        );
        let src = "//! ponytail: a\n///! b\n";
        assert_eq!(
            scan_text(src.as_bytes(), "ponytail", true)[0]
                .marker
                .as_deref(),
            Some("a")
        );
    }

    #[test]
    fn a_block_after_a_slash_and_a_long_run_are_direct_leaders() {
        for src in [
            "//* ponytail: a".to_string(),
            format!("{} ponytail: a", "/".repeat(20)),
            format!("{}ponytail: a", "#".repeat(20)),
        ] {
            let hit = &scan_text(src.as_bytes(), "ponytail", false)[0];
            assert_eq!(hit.marker.as_deref(), Some("a"), "{src}");
        }
    }

    #[test]
    fn issues() {
        assert_eq!(
            issue_refs("see #12, acme/tool#3 and x#4 and #5a, #12"),
            vec!["#12", "acme/tool#3"]
        );
        assert_eq!(
            issue_refs("#12/#13 and #20-#24"),
            vec!["#12", "#13", "#20", "#24"]
        );
        let long = format!("{} #1234", "x".repeat(TEXT_LIMIT - 4));
        let src = format!("// ponytail: {long}");
        let hit = &scan_text(src.as_bytes(), "ponytail", true)[0];
        assert!(hit.issues.is_empty(), "{:?}", hit.issues);
    }
}
