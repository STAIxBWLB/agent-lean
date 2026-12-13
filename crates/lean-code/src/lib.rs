//! Definitions and call references from source text, one file at a time.

use std::ops::{ControlFlow, Range};
use std::sync::OnceLock;
use std::time::Instant;

use tree_sitter::{
    Language, Node, ParseOptions, ParseState, Parser, Query, QueryCursor, QueryCursorOptions,
    QueryCursorState, StreamingIterator,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Rust,
    Ts,
    Tsx,
    Js,
    Python,
    Go,
}

/// The kind and name of the row that stands for code outside every definition.
pub const FILE_SCOPE: (&str, &str) = ("modscope", "<file-scope>");

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Def {
    pub name: String,
    pub kind: &'static str,
    pub line: usize,
    pub end_line: usize,
    pub span: Range<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub name: String,
    pub receiver: bool,
    /// Called on the object itself: `this.f()`, `self.f()`, `Self::f()`.
    pub own: bool,
    pub line: usize,
    /// The innermost definition around the call, as an index into `File::defs`.
    pub inside: Option<usize>,
}

#[derive(Debug, Default)]
pub struct File {
    /// In the order of their start, an outer definition before those it holds.
    pub defs: Vec<Def>,
    pub calls: Vec<Call>,
}

impl Lang {
    pub fn of(path: &str) -> Option<Lang> {
        Some(match path.rsplit_once('.')?.1 {
            "rs" => Lang::Rust,
            "ts" | "mts" | "cts" => Lang::Ts,
            "tsx" => Lang::Tsx,
            "js" | "mjs" | "cjs" | "jsx" => Lang::Js,
            "py" => Lang::Python,
            "go" => Lang::Go,
            _ => return None,
        })
    }

    fn compiled(self, calls: bool) -> &'static (Language, Query) {
        static TABLE: [OnceLock<(Language, Query)>; 12] = [const { OnceLock::new() }; 12];
        TABLE[self as usize * 2 + usize::from(calls)].get_or_init(|| {
            let ecma = include_str!("../queries/ecma.scm");
            let ts = include_str!("../queries/typescript.scm");
            let jsx = include_str!("../queries/jsx.scm");
            let (lang, query): (Language, String) = match self {
                Lang::Rust => (
                    tree_sitter_rust::LANGUAGE.into(),
                    include_str!("../queries/rust.scm").into(),
                ),
                Lang::Ts => (
                    tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
                    [ecma, ts].concat(),
                ),
                Lang::Tsx => (
                    tree_sitter_typescript::LANGUAGE_TSX.into(),
                    [ecma, ts, jsx].concat(),
                ),
                Lang::Js => (
                    tree_sitter_javascript::LANGUAGE.into(),
                    [ecma, include_str!("../queries/javascript.scm"), jsx].concat(),
                ),
                Lang::Python => (
                    tree_sitter_python::LANGUAGE.into(),
                    include_str!("../queries/python.scm").into(),
                ),
                Lang::Go => (
                    tree_sitter_go::LANGUAGE.into(),
                    include_str!("../queries/go.scm").into(),
                ),
            };
            let mut query = Query::new(&lang, &query).expect("the query fits its grammar");
            if !calls {
                for c in ["call", "recv", "own", "tokens"] {
                    query.disable_capture(c);
                }
                for i in 0..query.pattern_count() {
                    if !query
                        .capture_quantifiers(i)
                        .iter()
                        .zip(query.capture_names())
                        .any(|(q, n)| *n == "name" && *q != tree_sitter::CaptureQuantifier::Zero)
                    {
                        query.disable_pattern(i);
                    }
                }
            }
            (lang, query)
        })
    }
}

/// Which capture wins when several match one name: the more specific first.
fn rank(kind: &str) -> u8 {
    match kind {
        "method" => 0,
        "var" | "type" => 2,
        _ => 1,
    }
}

/// Python: whether an assignment is a definition of this kind. At file scope it is a `var`, also
/// one `if` or `try` deep unless it names several. Directly in a class body a lambda is a `fn`
/// and an annotated name a `var`.
fn python_assignment(n: Node, kind: &str) -> bool {
    fn up<'t>(n: Node<'t>, kinds: &[&str]) -> Option<Node<'t>> {
        n.parent().filter(|p| kinds.contains(&p.kind()))
    }
    let Some(statement) = up(n, &["expression_statement"]) else {
        return false; // the inner part of `a = b = 1`
    };
    if up(statement, &["block"])
        .and_then(|b| up(b, &["class_definition"]))
        .is_some()
    {
        let lambda = n
            .child_by_field_name("right")
            .is_some_and(|r| r.kind() == "lambda");
        let typed = n.child_by_field_name("type").is_some();
        return (kind == "fn") == lambda && (lambda || typed);
    }
    let branch = [
        "elif_clause",
        "else_clause",
        "except_clause",
        "finally_clause",
    ];
    let list = n
        .child_by_field_name("left")
        .is_some_and(|l| l.kind() == "pattern_list");
    let outer = up(statement, &["block"])
        .and_then(|block| {
            let clause = up(block, &branch).unwrap_or(block);
            up(clause, &["if_statement", "try_statement"])
        })
        .filter(|_| !list)
        .unwrap_or(statement);
    kind == "var" && up(outer, &["module"]).is_some()
}

/// How a call names its function: `f()`, `x.f()` or `self.f()`, the more specific last.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum How {
    Plain,
    Receiver,
    Own,
}

/// Rust: the names before a "(" among a macro's tokens. A cursor keeps this linear: a query on
/// `token_tree`, or a step to a parent, costs more with every level of nesting.
fn token_calls<'t>(tokens: Node<'t>, src: &str, until: Instant, found: &mut Vec<(Node<'t>, How)>) {
    let mut at = tokens.walk();
    // The four tokens before this one, the nearest first.
    let mut last: [Option<Node>; 4] = [None; 4];
    // The name of `f::<T>` and how many "<" are still open.
    let mut generic: Option<(Node, How, usize)> = None;
    let text = |n: Option<Node>| n.map_or("", |n| &src[n.byte_range()]);
    let how = |of, by| match (text(of), text(by)) {
        ("self", ".") | ("Self", "::") => How::Own,
        (_, "." | "::") => How::Receiver,
        _ => How::Plain,
    };
    let named = |n: &Node| n.kind() == "identifier";
    while Instant::now() < until {
        let n = at.node();
        // A comment can hold tokens of its own.
        let comment = n.kind().ends_with("_comment");
        if !comment && at.goto_first_child() {
            continue;
        }
        if !comment {
            if n.kind() == "(" {
                if let Some(name) = last[0].filter(named) {
                    found.push((name, how(last[2], last[1])));
                } else if let Some((name, how, 0)) = generic {
                    found.push((name, how));
                }
            }
            generic = match (generic, n.kind()) {
                (Some((name, how, open @ 1..)), kind) => {
                    let open = match kind {
                        "<" => open + 1,
                        ">" => open - 1,
                        ">>" => open.saturating_sub(2),
                        _ => open,
                    };
                    Some((name, how, open))
                }
                (_, "<") if text(last[0]) == "::" => last[1]
                    .filter(named)
                    .map(|name| (name, how(last[3], last[2]), 1)),
                _ => None,
            };
            last = [Some(n), last[0], last[1], last[2]];
        }
        while !at.goto_next_sibling() {
            if !at.goto_parent() {
                return;
            }
        }
    }
}

/// Read one file, its calls only when asked. Syntax errors leave holes, never a failure; `None`
/// means the file was not read to its end by `until`. Sorting the rows is not cut short: it ran
/// at most 0.35 s past `until` on 8 MiB of nothing but calls.
pub fn read(lang: Lang, src: &str, with_calls: bool, until: Instant) -> Option<File> {
    let (language, query) = lang.compiled(with_calls);
    let mut parser = Parser::new();
    parser.set_language(language).expect("a supported grammar");
    let check = || {
        if Instant::now() >= until {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    };
    let mut parsing = |_: &ParseState| check();
    let tree = parser.parse_with_options(
        &mut |at, _| &src.as_bytes()[at..],
        None,
        Some(ParseOptions::new().progress_callback(&mut parsing)),
    )?;
    let names = query.capture_names();
    let text = |n: Node| src[n.byte_range()].to_string();
    // (start of the name, definition)
    let mut defs: Vec<(usize, Def)> = Vec::new();
    let mut called: Vec<(Node, How)> = Vec::new();
    let mut cursor = QueryCursor::new();
    let mut querying = |_: &QueryCursorState| check();
    let mut matches = cursor.matches_with_options(
        query,
        tree.root_node(),
        src.as_bytes(),
        QueryCursorOptions::new().progress_callback(&mut querying),
    );
    while let Some(m) = matches.next() {
        let (mut name, mut def) = (Vec::new(), None);
        for c in m.captures() {
            match names[c.index as usize] {
                "name" => name.push(c.node),
                "call" => called.push((c.node, How::Plain)),
                "recv" => called.push((c.node, How::Receiver)),
                "own" => called.push((c.node, How::Own)),
                "tokens" => token_calls(c.node, src, until, &mut called),
                helper if helper.starts_with('_') => {}
                kind => def = Some((c.node, kind)),
            }
        }
        let Some((node, kind)) = def else { continue };
        if lang == Lang::Python && node.kind() == "assignment" && !python_assignment(node, kind) {
            continue;
        }
        for n in name {
            defs.push((
                n.start_byte(),
                Def {
                    name: text(n),
                    kind,
                    line: node.start_position().row + 1,
                    end_line: node.end_position().row + 1,
                    span: node.byte_range(),
                },
            ));
        }
    }
    defs.sort_by_key(|(at, d)| (*at, rank(d.kind)));
    defs.dedup_by_key(|(at, _)| *at);
    let mut defs: Vec<Def> = defs.into_iter().map(|(_, d)| d).collect();
    defs.sort_by_key(|d| (d.span.start, std::cmp::Reverse(d.span.end)));

    called.sort_by_key(|(n, how)| (n.start_byte(), std::cmp::Reverse(*how)));
    called.dedup_by_key(|(n, _)| n.start_byte());
    // Definitions nest, so a stack of the open ones gives the innermost.
    let (mut open, mut next): (Vec<usize>, usize) = (Vec::new(), 0);
    let calls = called
        .into_iter()
        .map(|(n, how)| {
            let at = n.start_byte();
            while next < defs.len() && defs[next].span.start <= at {
                while open
                    .last()
                    .is_some_and(|o| defs[*o].span.end <= defs[next].span.start)
                {
                    open.pop();
                }
                open.push(next);
                next += 1;
            }
            while open.last().is_some_and(|o| defs[*o].span.end <= at) {
                open.pop();
            }
            Call {
                name: text(n),
                receiver: how != How::Plain,
                own: how == How::Own,
                line: n.start_position().row + 1,
                inside: open.last().copied(),
            }
        })
        .collect();
    // Also late when the query was cut short.
    (Instant::now() < until).then_some(File { defs, calls })
}
