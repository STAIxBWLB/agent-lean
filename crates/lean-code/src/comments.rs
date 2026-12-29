//! Syntax-aware comment spans for the optional marker scan.

use super::{Lang, late, parse_source, shallow, too_many_indents};
use std::ops::Range;
use std::time::{Duration, Instant};
use tree_sitter::Parser;

/// Keep delimiters and group consecutive line comments for marker continuations.
/// `None` means no reliable scan. Rust already has a dedicated lexical scanner.
pub fn ranges(path: &str, bytes: &[u8]) -> Option<Vec<Range<usize>>> {
    let lang = Lang::candidate(path)?;
    if lang == Lang::Rust || bytes.len() > 8 * 1024 * 1024 || bytes.contains(&0) {
        return None;
    }
    let until = Instant::now() + Duration::from_secs(30);
    let src = std::str::from_utf8(bytes).ok()?;
    if !lang.accepts(path, src) || (lang == Lang::Python && too_many_indents(src)) {
        return None;
    }
    let mut parser = Parser::new();
    parser.set_language(&lang.compiled(false).0).ok()?;
    let tree = parse_source(lang, &mut parser, src, until)?;
    if tree.root_node().has_error() {
        return None;
    }
    shallow(&tree, until).ok()?;

    let mut spans: Vec<Range<usize>> = Vec::new();
    let mut walk = tree.walk();
    loop {
        if late(until).is_break() {
            return None;
        }
        let node = walk.node();
        if matches!(node.kind(), "comment" | "html_comment") {
            let span = node.byte_range();
            let line = |s: &[u8]| s.starts_with(b"//") || s.starts_with(b"#");
            if let Some(prev) = spans.last_mut()
                && line(&bytes[prev.clone()])
                && line(&bytes[span.clone()])
                && adjacent(&bytes[prev.end..span.start])
            {
                prev.end = span.end;
            } else {
                spans.push(span);
            }
        } else if walk.goto_first_child() {
            continue;
        }
        while !walk.goto_next_sibling() {
            if !walk.goto_parent() {
                return late(until).is_continue().then_some(spans);
            }
        }
    }
}

fn adjacent(gap: &[u8]) -> bool {
    match gap {
        [b'\r', b'\n', rest @ ..] | [b'\n', rest @ ..] => {
            rest.iter().all(|b| matches!(b, b' ' | b'\t'))
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn comments<'a>(path: &str, text: &'a str) -> Vec<&'a str> {
        ranges(path, text.as_bytes())
            .unwrap()
            .into_iter()
            .map(|span| &text[span])
            .collect()
    }

    #[test]
    fn literals_and_comments_on_the_same_line() {
        for (path, text, expected) in [
            (
                "a.js",
                "const s = `// tag: example`; // tag: real",
                "// tag: real",
            ),
            (
                "a.ts",
                "const s: string = '/* tag: x */'; /* tag: y */",
                "/* tag: y */",
            ),
            (
                "a.tsx",
                "const x = <i>// tag: x</i>; // tag: y",
                "// tag: y",
            ),
            (
                "a.go",
                "package p\nvar s = `// tag: x` /* tag: y */\n",
                "/* tag: y */",
            ),
            ("a.py", "s = '''# tag: 예시'''  # tag: 실제", "# tag: 실제"),
            ("a.sh", "echo '# tag: example' # tag: real", "# tag: real"),
            (
                "a.bash",
                "cat <<'END'\n# tag: example\nEND\n# tag: real\n",
                "# tag: real",
            ),
        ] {
            assert_eq!(comments(path, text), [expected], "{path}");
        }
        assert_eq!(
            comments("tool.sh", r"work() { rest=${rest#*\'}; next; } # tag: real"),
            ["# tag: real"]
        );
        assert!(comments("a.py", "s = '# tag: example'").is_empty());
    }

    #[test]
    fn only_adjacent_lines_share_a_span() {
        assert_eq!(
            comments(
                "a.js",
                "// one\r\n  // two\n\n// three\n/* four\n */ /* five */"
            ),
            [
                "// one\r\n  // two",
                "// three",
                "/* four\n */",
                "/* five */"
            ]
        );
        assert_eq!(
            comments("a.py", "# one\n\t# two\nx = 1 # three"),
            ["# one\n\t# two", "# three"]
        );
    }

    #[test]
    fn unreliable_input_has_no_partial_answer() {
        assert_eq!(ranges("a.rs", b"// rust"), None);
        assert_eq!(ranges("a.swift", b"// unsupported"), None);
        assert_eq!(ranges("a.js", b"// valid\nconst = ;"), None);
        assert_eq!(ranges("a.py", &[255]), None);
        assert_eq!(ranges("a.sh", b"# a\0b"), None);
        let indents: String = (1..=384)
            .map(|i| format!("{}# a\n", " ".repeat(i)))
            .collect();
        assert_eq!(ranges("a.py", indents.as_bytes()), None);
    }
}
