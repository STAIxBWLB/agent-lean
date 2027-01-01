//! Definitions and call references from source text, one file at a time.

use std::collections::{HashMap, HashSet};
use std::ops::{ControlFlow, Range};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use tree_sitter::{
    Language, Node, ParseOptions, ParseState, Parser, Query, QueryCursor, QueryCursorOptions,
    QueryCursorState, StreamingIterator, Tree,
};

pub mod clones;
pub mod comments;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Lang {
    Rust,
    Ts,
    Tsx,
    Js,
    Python,
    Go,
    Shell,
}

/// The kind and name of the row that stands for code outside every definition.
pub const FILE_SCOPE: (&str, &str) = ("modscope", "<file-scope>");

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Def {
    pub name: String,
    /// The nearest enclosing type or module, including an impl or method receiver.
    pub owner: Option<String>,
    pub kind: &'static str,
    pub line: usize,
    pub end_line: usize,
    pub span: Range<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    /// The spelling at the call. File::imported gives a possible original name.
    pub name: String,
    pub receiver: bool,
    /// Called on the object itself: `this.f()`, `(this as T).f()`, `self.f()`, `Self::f()`.
    pub own: bool,
    /// A syntactic qualifier, or the declared type of a Go method receiver.
    pub qualifier: Option<String>,
    pub line: usize,
    /// The innermost definition around the call, as an index into `File::defs`.
    pub inside: Option<usize>,
}

#[derive(Debug, Default)]
pub struct File {
    /// In the order of their start, an outer definition before those it holds.
    pub defs: Vec<Def>,
    pub calls: Vec<Call>,
    // Multiple imports under the same local name are not resolved.
    imports: HashMap<String, Option<String>>,
    // None also counts a binding, so it prevents a later one from settling a call.
    bindings: HashMap<String, Option<Binding>>,
    // Top-level value definitions. Only named ES exports survive the binding pass.
    top_level: HashMap<String, bool>,
}

/// The only binding of a plain call in a JavaScript or TypeScript file.
#[derive(Debug)]
pub enum Binding {
    Local,
    Import(Arc<str>),
}

impl File {
    /// A top-level named import is a hint, since the name may be shadowed.
    pub fn imported(&self, call: &Call) -> Option<&str> {
        if call.receiver {
            return None;
        }
        self.imports.get(&call.name)?.as_deref()
    }

    fn alias(&mut self, alias: &str, original: &str) {
        if !alias.is_empty() && !original.is_empty() && alias != original {
            self.imports
                .entry(alias.to_owned())
                .and_modify(|old| *old = None)
                .or_insert_with(|| Some(original.to_owned()));
        }
    }

    /// The calling file must have just one binding, even across unrelated scopes.
    pub fn binding(&self, call: &Call) -> Option<&Binding> {
        if call.receiver {
            return None;
        }
        self.bindings.get(&call.name)?.as_ref()
    }

    /// Whether a named import can refer to this file's own top-level definition.
    pub fn import_target(&self, name: &str) -> bool {
        self.top_level.contains_key(name)
    }

    fn bind(&mut self, name: &str, binding: Option<Binding>) {
        self.bindings
            .entry(name.to_owned())
            .and_modify(|old| *old = None)
            .or_insert(binding);
    }

    // Count every binding, but only use a top-level named value import as evidence.
    fn js_import(&mut self, statement: Node, src: &str) {
        let value =
            statement.parent().is_some_and(|p| p.kind() == "program") && !js_type_only(statement);
        let source: Option<Arc<str>> = statement
            .child_by_field_name("source")
            .filter(|s| s.named_child_count() == 1)
            .and_then(|s| s.named_child(0))
            .filter(|s| s.kind() == "string_fragment")
            .map(|s| src[s.byte_range()].into());
        let mut left = vec![statement];
        let mut walk = statement.walk();
        while let Some(n) = left.pop() {
            match n.kind() {
                "import_statement"
                | "import_clause"
                | "named_imports"
                | "namespace_import"
                | "import_require_clause" => left.extend(n.named_children(&mut walk)),
                "identifier" => self.bind(&src[n.byte_range()], None),
                "import_specifier" => {
                    let Some(name) = n.child_by_field_name("name") else {
                        continue;
                    };
                    let local = n.child_by_field_name("alias").unwrap_or(name);
                    let alias = &src[local.byte_range()];
                    let original = &src[name.byte_range()];
                    let mut binding = None;
                    if value && name.kind() == "identifier" && !js_type_only(n) {
                        self.alias(alias, original);
                        if original != "default" {
                            binding = source.clone().map(Binding::Import);
                        }
                    }
                    self.bind(alias, binding);
                }
                _ => {}
            }
        }
    }

    fn js_bindings(&mut self, root: Node, src: &str, until: Instant) -> Result<(), Unread> {
        let mut walk = root.walk();
        let mut left = vec![root];
        let mut patterns = Vec::new();
        let mut uncertain = root.has_error();
        while let Some(node) = left.pop() {
            if late(until).is_break() {
                return Err(Unread::Late);
            }
            if node.kind() == "import_statement" {
                self.js_import(node, src);
                continue;
            }
            left.extend(node.named_children(&mut walk));
            let field = |name| node.child_by_field_name(name);
            let mut write = false;
            let target = match node.kind() {
                "export_specifier" => {
                    // Only `export { name }` exposes a local value under its own name.
                    if !root.has_error()
                        && field("alias").is_none()
                        && !js_type_only(node)
                        && let Some(statement) = node.parent().and_then(|clause| clause.parent())
                        && statement.kind() == "export_statement"
                        && statement.parent() == Some(root)
                        && statement.child_by_field_name("source").is_none()
                        && !js_type_only(statement)
                        && let Some(name) = field("name")
                        && let Some(exported) = self.top_level.get_mut(&src[name.byte_range()])
                    {
                        *exported = true;
                    }
                    continue;
                }
                "with_statement" => {
                    uncertain = true;
                    continue;
                }
                "import_alias" => node
                    .named_children(&mut walk)
                    .find(|n| n.kind() == "identifier"),
                "function_declaration"
                | "generator_function_declaration"
                | "class_declaration"
                | "abstract_class_declaration"
                | "enum_declaration"
                | "variable_declarator"
                | "class"
                | "function_expression"
                | "generator_function"
                | "function_signature"
                | "internal_module"
                | "module"
                | "interface_declaration"
                | "type_alias_declaration" => field("name"),
                "arrow_function" | "catch_clause" => field("parameter"),
                "assignment_expression"
                | "augmented_assignment_expression"
                | "for_in_statement" => {
                    write = field("kind").is_none();
                    field("left")
                }
                "update_expression" => {
                    write = true;
                    field("argument")
                }
                "formal_parameters" => Some(node),
                _ => continue,
            };
            // Follow binding patterns, never the key in {key: local} or a default value.
            patterns.extend(target);
            while let Some(p) = patterns.pop() {
                let p = if write { unwrapped(p, src) } else { p };
                match p.kind() {
                    "identifier" | "type_identifier" | "shorthand_property_identifier_pattern" => {
                        let name = &src[p.byte_range()];
                        // A write can replace the function a local call or an
                        // importer sees. A property write does not rebind its object.
                        if write {
                            self.top_level.remove(name);
                        }
                        self.bind(
                            name,
                            self.top_level.contains_key(name).then_some(Binding::Local),
                        );
                    }
                    "required_parameter" | "optional_parameter" => patterns.extend(
                        p.child_by_field_name("pattern")
                            .or_else(|| p.child_by_field_name("name")),
                    ),
                    "pair_pattern" => patterns.extend(p.child_by_field_name("value")),
                    "assignment_pattern" | "object_assignment_pattern" => {
                        patterns.extend(p.child_by_field_name("left"))
                    }
                    "formal_parameters" | "array_pattern" | "object_pattern" | "rest_pattern" => {
                        patterns.extend(p.named_children(&mut walk))
                    }
                    _ => {}
                }
            }
        }
        uncertain |= self.bindings.keys().any(|s| s.contains('\\'));
        if uncertain {
            self.bindings.clear();
        }
        // Local calls can use a private definition, incoming calls cannot.
        self.top_level.retain(|_, exported| *exported);
        Ok(())
    }
}

fn js_type_only(node: Node) -> bool {
    node.children(&mut node.walk()).any(|c| c.kind() == "type")
}

/// Whether a top-level value definition is directly exported.
fn js_top_level(mut node: Node) -> Option<bool> {
    match node.kind() {
        "variable_declarator" => node = node.parent()?,
        "function_declaration"
        | "generator_function_declaration"
        | "class_declaration"
        | "abstract_class_declaration"
        | "enum_declaration"
        | "lexical_declaration"
        | "variable_declaration" => {}
        _ => return None,
    }
    let parent = node.parent()?;
    match parent.kind() {
        "program" => Some(false),
        "export_statement" if !parent.has_error() && parent.parent()?.kind() == "program" => Some(
            !parent
                .children(&mut parent.walk())
                .any(|c| c.kind() == "default"),
        ),
        _ => None,
    }
}

impl Lang {
    /// The language whose code can call this one by name: TypeScript and JavaScript are one.
    pub fn family(self) -> Lang {
        match self {
            Lang::Tsx | Lang::Js => Lang::Ts,
            lang => lang,
        }
    }

    pub fn of(path: &str) -> Option<Lang> {
        Some(match path.rsplit_once('.')?.1 {
            "rs" => Lang::Rust,
            "ts" | "mts" | "cts" => Lang::Ts,
            "tsx" => Lang::Tsx,
            "js" | "mjs" | "cjs" | "jsx" => Lang::Js,
            "py" | "pyi" => Lang::Python,
            "go" => Lang::Go,
            "sh" | "bash" => Lang::Shell,
            _ => return None,
        })
    }

    /// Extensionless files need a second check against the actual source.
    pub fn candidate(path: &str) -> Option<Lang> {
        Self::of(path).or_else(|| {
            let name = path.rsplit('/').next()?;
            (!name.is_empty() && !name.contains('.')).then_some(Lang::Shell)
        })
    }

    /// Check the first line only, without resolving or executing an interpreter.
    pub fn accepts(self, path: &str, source: &str) -> bool {
        if self != Lang::Shell || Self::of(path).is_some() {
            return true;
        }
        let Some(line) = source.strip_prefix("#!").and_then(|s| s.lines().next()) else {
            return false;
        };
        if line.len() > 254 || line.contains(['\0', '\r']) {
            return false;
        }
        let mut words = line.split([' ', '\t']).filter(|s| !s.is_empty());
        match words.next() {
            Some("/bin/sh" | "/bin/bash" | "/usr/bin/sh" | "/usr/bin/bash") => {
                words.next().is_none_or(|flag| {
                    flag.starts_with('-')
                        && flag.len() > 1
                        && flag[1..].bytes().all(|c| c.is_ascii_alphabetic())
                        && words.next().is_none()
                })
            }
            Some("/usr/bin/env") => {
                matches!(words.next(), Some("sh" | "bash")) && words.next().is_none()
            }
            _ => false,
        }
    }

    fn compiled(self, calls: bool) -> &'static (Language, Query) {
        static TABLE: [OnceLock<(Language, Query)>; 14] = [const { OnceLock::new() }; 14];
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
                Lang::Shell => (
                    tree_sitter_bash::LANGUAGE.into(),
                    include_str!("../queries/shell.scm").into(),
                ),
            };
            let mut query = Query::new(&lang, &query).expect("the query fits its grammar");
            if !calls {
                for c in ["call", "member", "recv", "scoped", "object", "tokens", "of"] {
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
/// one `if` or `try` deep unless it names several. Directly in a class body a lambda is a `fn`,
/// and an annotated name and a member of an enumeration are a `var`. `enums` keeps which classes
/// are one, by node.
fn python_assignment(n: Node, kind: &str, src: &str, enums: &mut HashMap<usize, bool>) -> bool {
    fn up<'t>(n: Node<'t>, kinds: &[&str]) -> Option<Node<'t>> {
        n.parent().filter(|p| kinds.contains(&p.kind()))
    }
    let Some(statement) = up(n, &["expression_statement"]) else {
        return false; // the inner part of `a = b = 1`
    };
    let list = n
        .child_by_field_name("left")
        .is_some_and(|l| l.kind() == "pattern_list");
    if let Some(class) = up(statement, &["block"]).and_then(|b| up(b, &["class_definition"])) {
        let lambda = n
            .child_by_field_name("right")
            .is_some_and(|r| r.kind() == "lambda");
        let typed = n.child_by_field_name("type").is_some();
        let mut of_enum = || {
            *enums
                .entry(class.id())
                .or_insert_with(|| python_enum(class, src))
        };
        return (kind == "fn") == lambda && (lambda || typed || !list && of_enum());
    }
    let branch = [
        "elif_clause",
        "else_clause",
        "except_clause",
        "finally_clause",
    ];
    let outer = up(statement, &["block"])
        .and_then(|block| {
            let clause = up(block, &branch).unwrap_or(block);
            up(clause, &["if_statement", "try_statement"])
        })
        .filter(|_| !list)
        .unwrap_or(statement);
    kind == "var" && up(outer, &["module"]).is_some()
}

/// Python: whether a class names one of the enumeration types of the standard library or of Django
/// as a base.
fn python_enum(class: Node, src: &str) -> bool {
    let Some(bases) = class.child_by_field_name("superclasses") else {
        return false;
    };
    bases.named_children(&mut bases.walk()).any(|base| {
        let name = match base.kind() {
            "identifier" => Some(base),
            "attribute" => base.child_by_field_name("attribute"),
            _ => None,
        };
        name.is_some_and(|n| {
            matches!(
                &src[n.byte_range()],
                "Enum"
                    | "IntEnum"
                    | "StrEnum"
                    | "ReprEnum"
                    | "Flag"
                    | "IntFlag"
                    | "Choices"
                    | "IntegerChoices"
                    | "TextChoices"
            )
        })
    })
}

/// Python: what tells whether `raise X` names a class or a value: the names bound at module scope,
/// and by each function. Read in one walk over the file, however many `raise` it has.
struct Bindings<'s> {
    classes: HashSet<&'s str>,
    imports: HashSet<&'s str>,
    /// In the order of their start.
    functions: Vec<Function<'s>>,
}

struct Function<'s> {
    span: Range<usize>,
    /// The function around this one, as an index.
    outer: Option<usize>,
    names: HashSet<&'s str>,
}

impl<'s> Bindings<'s> {
    /// `None` when `until` passed.
    fn of(root: Node, src: &'s str, until: Instant) -> Option<Self> {
        let mut all = Bindings {
            classes: HashSet::new(),
            imports: HashSet::new(),
            functions: Vec::new(),
        };
        let mut walk = root.walk();
        let mut left = vec![root];
        while let Some(n) = left.pop() {
            if late(until).is_break() {
                return None;
            }
            match n.kind() {
                "module"
                | "if_statement"
                | "try_statement"
                | "block"
                | "elif_clause"
                | "else_clause"
                | "except_clause"
                | "finally_clause"
                | "decorated_definition" => {
                    left.extend(n.named_children(&mut walk));
                }
                "class_definition" => {
                    let name = n.child_by_field_name("name");
                    all.classes.extend(name.map(|n| &src[n.byte_range()]));
                }
                "import_statement" | "import_from_statement" => {
                    all.imports.extend(python_imported(n, src));
                }
                _ => {}
            }
        }
        // A node, the function it is in, whether that is also what a name here is bound in (not so
        // in the body of a class or lambda), and whether the node is a target.
        let mut left = vec![(root, None, false, false)];
        while let Some((n, function, mut binds, target)) = left.pop() {
            if late(until).is_break() {
                return None;
            }
            let mut bound = None;
            let mut all_bound = false;
            match n.kind() {
                "identifier" => {
                    if let Some(i) = function.filter(|_| binds && target) {
                        let of: &mut Function = &mut all.functions[i];
                        of.names.insert(&src[n.byte_range()]);
                    }
                    continue;
                }
                "function_definition" => {
                    all.functions.push(Function {
                        span: n.byte_range(),
                        outer: function,
                        names: HashSet::new(),
                    });
                    let inner = Some(all.functions.len() - 1);
                    let first = left.len();
                    for c in n.named_children(&mut walk) {
                        match c.kind() {
                            "parameters" => {
                                for p in c.named_children(&mut c.walk()) {
                                    let name = match p.kind() {
                                        "default_parameter" | "typed_default_parameter" => {
                                            p.child_by_field_name("name")
                                        }
                                        "typed_parameter" => p.named_child(0),
                                        _ => Some(p),
                                    };
                                    left.extend(name.map(|c| (c, inner, true, true)));
                                    // A default and a type are read outside the function.
                                    let mut parts = p.walk();
                                    let rest = p.named_children(&mut parts);
                                    let rest = rest.filter(|c| name != Some(p) && name != Some(*c));
                                    left.extend(rest.map(|c| (c, function, binds, false)));
                                }
                            }
                            "type" => left.push((c, function, binds, false)),
                            _ => left.push((c, inner, true, false)),
                        }
                    }
                    left[first..].reverse();
                    continue;
                }
                "class_definition" => binds = false,
                "lambda" => {
                    // Its defaults are read outside it.
                    let body = n.child_by_field_name("body");
                    left.extend(body.map(|c| (c, function, false, false)));
                    let parameters = n.child_by_field_name("parameters");
                    left.extend(parameters.map(|c| (c, function, binds, false)));
                    continue;
                }
                "import_statement" | "import_from_statement" => {
                    if let Some(i) = function.filter(|_| binds) {
                        let of: &mut Function = &mut all.functions[i];
                        of.names.extend(python_imported(n, src));
                    }
                    continue;
                }
                // Not `for_in_clause`: a comprehension keeps its targets to itself.
                "assignment" | "augmented_assignment" | "for_statement" => {
                    bound = n.child_by_field_name("left");
                }
                "named_expression" => bound = n.child_by_field_name("name"),
                "as_pattern" => {
                    bound = n.children(&mut walk).filter(|c| !c.is_extra()).last();
                }
                // `with a as (b, [c, *d])` has its targets as plain values.
                "as_pattern_target"
                | "pattern_list"
                | "tuple_pattern"
                | "list_pattern"
                | "list_splat_pattern"
                | "dictionary_splat_pattern"
                | "tuple"
                | "list"
                | "list_splat"
                | "parenthesized_expression" => all_bound = target,
                _ => {}
            }
            let first = left.len();
            left.extend(n.named_children(&mut walk).map(|c| {
                let target = all_bound || bound == Some(c);
                (c, function, binds, target)
            }));
            left[first..].reverse(); // the first child is next
        }
        Some(all)
    }

    /// Whether `name`, raised at `at`, is a class or, with `module`, a module: the file binds it at
    /// module scope, and no function around the place binds it again.
    fn outside(&self, name: &str, module: bool, at: usize) -> bool {
        if !self.imports.contains(name) && (module || !self.classes.contains(name)) {
            return false;
        }
        let mut next = self
            .functions
            .partition_point(|f| f.span.start <= at)
            .checked_sub(1);
        while let Some(f) = next.map(|i| &self.functions[i]) {
            if f.span.end > at && f.names.contains(name) {
                return false;
            }
            next = f.outer;
        }
        true
    }
}

/// Python: the names an import binds: `a` for `import a.b`, `c` for `import a.b as c`.
fn python_imported<'s>(import: Node, src: &'s str) -> Vec<&'s str> {
    let mut walk = import.walk();
    let names = import.children_by_field_name("name", &mut walk);
    names
        .filter_map(|n| n.child_by_field_name("alias").or(n.named_child(0)))
        .map(|n| &src[n.byte_range()])
        .collect()
}

/// How a call names its function: `f()`, `x.f()` or `self.f()`, the more specific last; `Never`
/// takes back what was found at the same place.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum How {
    Plain,
    Receiver,
    Own,
    Never,
}

/// A called name, by its place in the file.
#[derive(Clone)]
struct Found {
    at: Range<usize>,
    line: usize,
    how: How,
    qualifier: Option<String>,
}

/// A stretch of the file to read: all of it, or what the brackets of a Rust macro hold.
struct Piece {
    at: Range<usize>,
    row: usize,
    depth: usize,
    held: Held,
    /// The name these brackets follow. It is called only if they hold what a call can be given.
    call: Option<Found>,
}

/// What the brackets of a macro hold.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Held {
    /// Rust as far as anyone can tell.
    Code,
    /// Of `matches!`: an expression, then a pattern; of `assert_matches!` then also a message.
    Arm,
    /// Of `asm!`: operands such as `in(reg) f()`.
    Asm,
}

impl Held {
    /// What the macro of this name holds. `None`: only text to it, as in `cfg!(all(a, not(b)))`.
    fn by(name: &str) -> Option<Held> {
        Some(match name.strip_prefix("r#").unwrap_or(name) {
            "cfg" | "stringify" => return None,
            "asm" | "global_asm" | "naked_asm" => Held::Asm,
            name if name.ends_with("matches") => Held::Arm,
            _ => Held::Code,
        })
    }
}

/// A piece as a text of its own, with code put around it to make it a whole file.
struct Text {
    whole: String,
    before: usize,
    tree: Tree,
    /// Where in the piece the parts are that are to be read apart from this one.
    rest: Vec<Range<usize>>,
}

/// So many macros or brackets in one another are read as code, deeper ones as bare tokens: each
/// level reads what it holds again.
const DEPTH: usize = 8;

/// So many bytes are parsed at most to find the parts of one `matches!`, or `DEPTH` times what it
/// holds if that is more.
const ARM: usize = 16 * 1024;

impl Piece {
    /// What the brackets of `n`, a node of the text this piece is read as, hold.
    fn inner(&self, n: Node, before: usize, held: Held) -> Piece {
        let open = u32::from(n.kind() == "token_repetition"); // `$(...)*`
        let start = n.child(open).map_or(n.start_byte(), |c| c.end_byte());
        let end = (0..n.child_count())
            .rev()
            .take(3)
            .filter_map(|i| n.child(i))
            .find(|c| matches!(c.kind(), ")" | "]" | "}"))
            .map_or(n.end_byte(), |c| c.start_byte());
        Piece {
            at: self.place(start..end.max(start), before),
            row: self.row + n.start_position().row,
            depth: self.depth + 1,
            held,
            call: None,
        }
    }

    /// Where `at`, in the text this piece is read as, is in the file. A string left open runs on
    /// into the code put around the piece, and the parser's repair may take in what is before it, so
    /// both ends stay in the piece.
    fn place(&self, at: Range<usize>, before: usize) -> Range<usize> {
        let (from, to) = (self.at.start, self.at.end);
        let place = |i: usize| (from + i).saturating_sub(before).clamp(from, to);
        place(at.start)..place(at.end)
    }

    fn found(&self, n: Node, before: usize, how: How) -> Found {
        Found {
            at: self.place(n.byte_range(), before),
            line: self.row + n.start_position().row + 1,
            how,
            qualifier: None,
        }
    }
}

fn parse(parser: &mut Parser, src: &str, until: Instant) -> Option<Tree> {
    let mut check = |_: &ParseState| late(until);
    parser.parse_with_options(
        &mut |at, _| &src.as_bytes()[at..],
        None,
        Some(ParseOptions::new().progress_callback(&mut check)),
    )
}

/// Bash 0.25 can read the escaped apostrophe in `${rest#*\'}` as the start
/// of a string, losing the surrounding function. Retry once at identical
/// byte offsets. Keep the original tree unless every edit is in a pattern.
fn parse_source(lang: Lang, parser: &mut Parser, src: &str, until: Instant) -> Option<Tree> {
    let tree = parse(parser, src, until)?;
    const END: &str = r"\'}";
    if lang != Lang::Shell || !tree.root_node().has_error() || !src.contains(END) {
        return Some(tree);
    }
    let retry = parse(parser, &src.replace(END, r"\?}"), until)?;
    let root = retry.root_node();
    if root.has_error() {
        return Some(tree);
    }
    for (at, _) in src.match_indices(END) {
        if late(until).is_break() {
            return None;
        }
        if src[..at].ends_with('\\')
            || !root
                .named_descendant_for_byte_range(at, at + 2)
                .is_some_and(|n| {
                    n.kind() == "regex" && n.parent().is_some_and(|p| p.kind() == "expansion")
                })
        {
            return Some(tree);
        }
    }
    Some(retry)
}

fn late(until: Instant) -> ControlFlow<()> {
    if Instant::now() >= until {
        ControlFlow::Break(())
    } else {
        ControlFlow::Continue(())
    }
}

/// What a macro holds, with `start` and `end` put around it.
fn around(parser: &mut Parser, [start, held, end]: [&str; 3], until: Instant) -> Option<Text> {
    let whole = [start, held, end].concat();
    let tree = parse(parser, &whole, until)?;
    let before = start.len();
    Some(Text {
        whole,
        before,
        tree,
        rest: Vec::new(),
    })
}

/// What a macro holds, as bare tokens: a bracket of them. The line end is for a comment that a
/// file left unfinished ends with.
fn as_tokens(parser: &mut Parser, held: &str, until: Instant) -> Option<Text> {
    around(parser, ["fn f(){m!{", held, "\n}}"], until)
}

impl Text {
    /// The bracket `as_tokens` put around the tokens.
    fn bracket(&self) -> Option<Node<'_>> {
        let root = self.tree.root_node();
        root.descendant_for_byte_range(self.before - 1, self.before)?
            .parent()
    }
}

/// Whether a text begins with a key and a colon, as in `json!({"a": 1})`: a string, also behind
/// opening brackets, and then a ":". No expression or statement of Rust does.
fn keyed(held: &str) -> bool {
    let text = held.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '{' | '[' | '('));
    let Some(text) = text.strip_prefix('"') else {
        return false;
    };
    let mut escaped = false;
    let end = text.find(|c| {
        let closes = c == '"' && !escaped;
        escaped = c == '\\' && !escaped;
        closes
    });
    let after = end.map_or("", |at| text[at + 1..].trim_start());
    after.starts_with(':') && !after.starts_with("::")
}

/// What a macro holds, read as Rust: a list of expressions, statements, or for `matches!` the
/// pattern as an arm of a `match`, the value and the message left to be read apart. `None` when
/// `until` passed, `Some(None)` when it is no such code.
fn as_code(parser: &mut Parser, held: &str, by: Held, until: Instant) -> Option<Option<Text>> {
    let mut clean = |parts| {
        let text = around(parser, parts, until)?;
        Some((!text.tree.root_node().has_error()).then_some(text))
    };
    match by {
        // To find that out by parsing is slow, and the same for each macro and bracket in it.
        Held::Code if keyed(held) => return Some(None),
        Held::Code => {
            return match clean(["fn f(){[", held, "]}"])? {
                None => clean(["fn f(){", held, "}"]),
                list => Some(list),
            };
        }
        Held::Asm => return Some(None),
        Held::Arm => {}
    }
    let tokens = as_tokens(parser, held, until)?;
    // The commas outside all brackets, and where the last token ends that is no comma.
    let (mut commas, mut end) = (Vec::new(), 0);
    if let Some(bracket) = tokens.bracket() {
        let mut walk = bracket.walk();
        let last = tokens.before + held.len();
        // Where the parser repairs a string left open, this is no bracket but all there is.
        let children = bracket.children(&mut walk);
        let inside = children.skip_while(|n| n.start_byte() < tokens.before);
        for n in inside.take_while(|n| n.start_byte() < last) {
            if n.kind() == "," {
                commas.push(n.start_byte() - tokens.before);
            } else if !n.is_extra() {
                end = n.end_byte().min(last) - tokens.before;
            }
        }
    }
    commas.retain(|at| *at < end);
    // Only a parse tells a comma in the `<..>` of a type from one that ends something, so each is
    // tried, as far as `ARM` bytes go.
    let mut left = ARM.max(DEPTH * held.len());
    let mut to_try = |len: usize| {
        let fits = len <= left;
        left = left.saturating_sub(len);
        fits
    };
    // The value ends at the comma that leaves an expression before it ..
    let mut value = None;
    for at in commas.iter().copied() {
        if !to_try(at) {
            break;
        }
        let code = around(parser, ["fn f(){match (", &held[..at], "){}}"], until)?;
        if !code.tree.root_node().has_error() {
            value = Some(at);
            break;
        }
    }
    let Some(value) = value else {
        return Some(None);
    };
    // .. and the pattern at the end, or at a comma that a message follows.
    let after = commas.iter().copied().filter(|at| *at > value);
    let blank = |b: u8| if b == b'\n' { '\n' } else { ' ' };
    let blank: String = held[..=value].bytes().map(blank).collect();
    for to in [end].into_iter().chain(after) {
        if to < end && !to_try(to) {
            break;
        }
        let arm = blank.clone() + &held[value + 1..to];
        let mut text = around(parser, ["fn f(){match x{", &arm, "=>{}}}"], until)?;
        if !text.tree.root_node().has_error() {
            text.rest.push(0..value);
            text.rest.extend((to < end).then_some(to + 1..held.len()));
            return Some(Some(text));
        }
    }
    Some(None)
}

/// The `self` that a bracket holds, also behind `*` or `&` or under another type. Looks only so
/// many brackets deep, and at a type only so long: it is asked again for each bracket.
fn held_self<'t>(
    parser: &mut Parser,
    mut n: Node<'t>,
    src: &str,
    until: Instant,
) -> Option<Node<'t>> {
    for _ in 0..DEPTH {
        if n.kind() != "token_tree" {
            break;
        }
        let mut walk = n.walk();
        let mut inner = n
            .children(&mut walk)
            .filter(|c| !c.is_extra())
            .skip(1)
            .skip_while(|c| matches!(c.kind(), "*" | "&" | "&&" | "mutable_specifier"));
        let first = inner.next()?;
        let cast = match inner.next()?.kind() {
            ")" => false,
            "as" if n.byte_range().len() < 1024 => true,
            _ => return None,
        };
        if cast {
            // Where the type ends, only the grammar knows: `(self as i32 * 2)`.
            let code = around(parser, ["fn f(){", &src[n.byte_range()], "}"], until)?;
            let body = code.tree.root_node();
            let whole = code.before..code.before + n.byte_range().len();
            let held = body.descendant_for_byte_range(whole.start, whole.end)?;
            if body.has_error() || !itself(Lang::Rust, held, &code.whole) {
                return None;
            }
        }
        n = first;
    }
    (n.kind() == "self").then_some(n)
}

/// Rust: whether a macro is to give a pattern: `let p: Pat = parse_quote!(Some(_) | None)`, where
/// the same tokens could be an expression.
fn for_pattern(tokens: Node, src: &str) -> bool {
    let of = tokens.parent().and_then(|call| call.parent());
    let of = of.filter(|n| n.kind() == "let_declaration");
    of.and_then(|n| n.child_by_field_name("type"))
        .is_some_and(|n| {
            let name = src[n.byte_range()].trim_start_matches("Box<");
            name.trim_end_matches('>').rsplit("::").next() == Some("Pat")
        })
}

/// Rust: whether a name is one of a variant or a struct, going by its first letter.
fn constructor(name: &str) -> bool {
    name.trim_start_matches("r#")
        .starts_with(|c: char| c.is_uppercase())
}

/// Rust: whether a list holds a `_` where only a pattern does: `Some(_)`, `Ok(Vis::Public(_))`.
/// Looks only so many brackets deep: it is asked again for each bracket.
fn wild(list: Node, src: &str, depth: usize) -> bool {
    let mut walk = list.walk();
    depth > 0
        && list.named_children(&mut walk).any(|n| match n.kind() {
            "identifier" => &src[n.byte_range()] == "_",
            "tuple_expression" | "reference_expression" => wild(n, src, depth - 1),
            "call_expression" => {
                let of = n.child_by_field_name("function");
                let of = of.map(|f| f.child_by_field_name("name").unwrap_or(f));
                of.is_some_and(|f| constructor(&src[f.byte_range()]))
                    && n.child_by_field_name("arguments")
                        .is_some_and(|n| wild(n, src, depth - 1))
            }
            _ => false,
        })
}

/// Rust: the variants and structs that the left side of an assignment takes apart, as in
/// `(Wrap(n), _) = w`, which are patterns there.
fn taken_apart(assignee: Node) -> Vec<Node> {
    let (mut found, mut left) = (Vec::new(), vec![assignee]);
    while let Some(n) = left.pop() {
        match n.kind() {
            "call_expression" => {
                let of = n.child_by_field_name("function");
                let of = of.map(|f| f.child_by_field_name("function").unwrap_or(f));
                found.extend(of.map(|f| f.child_by_field_name("name").unwrap_or(f)));
                left.extend(n.child_by_field_name("arguments"));
            }
            "arguments"
            | "tuple_expression"
            | "array_expression"
            | "parenthesized_expression"
            | "struct_expression"
            | "field_initializer_list"
            | "field_initializer" => {
                left.extend(n.named_children(&mut n.walk()));
            }
            _ => {}
        }
    }
    found
}

/// Rust: the names that stand before a "(" in `tokens` itself, not in a bracket of it, and are no
/// part of a path. In a rule of a macro these are words: `(Rights($len:expr)) => ..`.
fn before_brackets(tokens: Node) -> Vec<Node> {
    let (mut found, mut left) = (Vec::new(), vec![tokens]);
    while let Some(n) = left.pop() {
        let mut last: [Option<Node>; 2] = [None; 2];
        for n in n.children(&mut n.walk()).filter(|n| !n.is_extra()) {
            let path = last[1].is_some_and(|n| matches!(n.kind(), "." | "::"));
            match n.kind() {
                "token_repetition_pattern" => left.push(n),
                "token_tree" | "token_tree_pattern"
                    if !path && n.child(0).is_some_and(|c| c.kind() == "(") =>
                {
                    found.extend(last[0].filter(rust_name));
                }
                _ => {}
            }
            last = [Some(n), last[0]];
        }
    }
    found
}

/// Rust: what a macro holds with the signs of interpolated names in paths left out:
/// `serde::#private::de`. `None` when others are in it, as they can stand for anything.
fn plain_paths(held: &str) -> Option<String> {
    let mut plain = held.to_string();
    for (at, sign) in held.match_indices(['$', '#']) {
        let name = &held[at + 1..];
        let rest = name.trim_start_matches(|c: char| c == '_' || c.is_alphanumeric());
        let path = held[..at].ends_with("::") || rest.starts_with("::");
        if !path || rest.len() == name.len() {
            return None;
        }
        plain.replace_range(at..at + sign.len(), " ");
    }
    Some(plain)
}

/// Rust: whether a token can be a name. The grammar has some names for keywords: `T::default()`.
fn rust_name(n: &Node) -> bool {
    matches!(n.kind(), "identifier" | "default" | "union" | "gen")
}

/// Rust: a keyword that a macro may have before a bracket, and that the grammar takes for a name
/// where it expects none.
fn rust_word(name: &str) -> bool {
    matches!(
        name,
        "as" | "async"
            | "await"
            | "become"
            | "box"
            | "break"
            | "const"
            | "continue"
            | "do"
            | "dyn"
            | "else"
            | "enum"
            | "extern"
            | "final"
            | "fn"
            | "for"
            | "if"
            | "impl"
            | "in"
            | "let"
            | "loop"
            | "match"
            | "mod"
            | "move"
            | "mut"
            | "pub"
            | "ref"
            | "return"
            | "static"
            | "struct"
            | "trait"
            | "type"
            | "unsafe"
            | "use"
            | "where"
            | "while"
            | "yield"
    )
}

/// Rust: in a macro `Fn(T)` and `ops::Fn(T)` are taken for the type; `Item::Fn(x)` is a call.
// ponytail: so a call of a function or variant of that name is missed there, as no syntax tells.
fn fn_trait(name: &str) -> bool {
    matches!(name, "Fn" | "FnMut" | "FnOnce")
}

/// Rust: the names before a "(" or "!" in what a macro holds and is no Rust code, such as
/// `json!({"a": f()})`. Left out are declarations, attributes, words the grammar takes for names,
/// interpolated names (`$f`, `#f`), what stands before `=`, `in` or `=>` as a pattern, and a name
/// where no expression can be: after `@`, before `->`, or beside another operand, as in
/// `select!(recv(r) -> v => f())` and `m!(Pair(0 1) Unit)`. What its brackets hold goes to `todo`,
/// to be tried as code again.
// ponytail: names only; a pattern or a variant that nothing of this gives away, as `B(Span)` in
// `m!((a, false, B(Span)))`, still counts as a call. Telling them apart needs the macro's rules.
fn token_calls(
    parser: &mut Parser,
    src: &str,
    piece: &Piece,
    rules: &HashMap<&str, HashSet<&str>>,
    until: Instant,
    found: &mut Vec<Found>,
    todo: &mut Vec<Piece>,
) -> Option<()> {
    let held = as_tokens(parser, &src[piece.at.clone()], until)?;
    let (whole, before) = (&held.whole, held.before);
    let Some(tokens) = held.bracket() else {
        return Some(());
    };
    let mut at = tokens.walk();
    at.goto_first_child();
    // The five tokens before this one, the nearest first. For `(*self)` and `<Self as T>` it is
    // the `self` in it.
    let mut last: [Option<Node>; 5] = [None; 5];
    // The name of `f::<T>`, or the `Self` of `<Self as T>`, and how many "<" are still open.
    let mut generic: Option<((Node, Option<How>), usize)> = None;
    // How much was found before what may prove to be a pattern, and whether that has ended.
    let (mut pattern, mut bound): (Option<(usize, usize)>, bool) = (None, false);
    // After `fn`, `struct` and `enum`: the next bracket holds parameters, fields or variants.
    let mut declares = false;
    // The name whose brackets just ended, and those of the brackets around this token.
    let (mut just, mut around): (Option<Found>, Vec<Option<Found>>) = (None, Vec::new());
    let text = |n: Option<Node>| n.map_or("", |n| &whole[n.byte_range()]);
    // The token `i` back, when it can name a function; no `How` for an interpolated name.
    let name = |last: &[Option<_>; 5], i: usize| {
        let (by, of) = (text(last[i + 1]), text(last.get(i + 2).copied().flatten()));
        let n: Node = last[i].filter(rust_name)?;
        // `$self` is whatever the macro is given.
        let given = matches!(text(last.get(i + 3).copied().flatten()), "$" | "#");
        let operand = last[i + 1].is_some_and(|n| match n.kind() {
            "token_tree" => by.ends_with(')') && piece.held != Held::Asm,
            kind => kind == "identifier" && !rust_word(by) && !matches!(of, "$" | "#"),
        });
        let how = match (of, by) {
            // `&'a (A, B)` names a lifetime.
            (_, "$" | "#" | "@" | "'") => None,
            _ if operand => None,
            ("self", ".") | ("Self", "::") if !given => Some(How::Own),
            (_, "." | "::") => Some(How::Receiver),
            _ => Some(How::Plain),
        };
        let path = matches!(by, "." | "::") && of != "ops";
        let fn_type = !path && fn_trait(text(last[i]));
        (!fn_type && !rust_word(text(last[i]))).then_some((n, how))
    };
    // Whether a bracket after this token holds what it is called with: all but a sign or keyword.
    let called = |n: Node| match text(Some(n)) {
        "?" | "await" => true,
        word => (n.is_named() || rust_name(&n)) && !rust_word(word),
    };
    while late(until).is_continue() {
        let n = at.node();
        let group = matches!(n.kind(), "token_tree" | "token_repetition");
        let mut enter = false;
        let mut stands_for = n;
        let mut call = None;
        if group && declares {
            declares = false;
        } else if group {
            let first = whole.as_bytes()[n.start_byte()];
            if text(last[0]) != "=>" {
                pattern = pattern.or(Some((found.len(), todo.len())));
            }
            let by_macro = (text(last[0]) == "!").then(|| name(&last, 1)).flatten();
            let turbofish = generic.filter(|(_, open)| *open == 0).map(|(call, _)| call);
            let by_name = || name(&last, 0).or(turbofish).filter(|_| first == b'(');
            let args = n;
            if let Some((n, how)) = by_macro.or_else(by_name) {
                let operand = piece.held == Held::Asm
                    && matches!(text(last[1]), "," | "=")
                    && matches!(
                        text(last[0]),
                        "out" | "lateout" | "inout" | "inlateout" | "options" | "clobber_abi"
                    );
                // `quote!(any(not(#a), #b))` makes the condition of a `cfg`, and calls nothing.
                let condition = by_macro.is_none()
                    && matches!(text(Some(n)), "all" | "any" | "not")
                    && text(Some(args)).contains(['#', '$']);
                if let Some(how) = how.filter(|_| !operand && !condition) {
                    found.push(piece.found(n, before, how));
                    call = by_macro
                        .is_none()
                        .then(|| piece.found(n, before, How::Never));
                }
            } else if first == b'(' && !last[0].is_some_and(called) {
                // Not what a call is given: `f(self).g()`, `x.0(self).g()`, `m!{}(self).g()`.
                stands_for = held_self(parser, n, whole, until).unwrap_or(n);
            }
            let known = by_macro.filter(|(_, how)| how.is_some()); // not `$cfg!(..)`
            let of = known.map_or("", |(n, _)| text(Some(n)));
            if let Some(words) = rules.get(of) {
                let words = before_brackets(n)
                    .into_iter()
                    .filter(|n| words.contains(text(Some(*n))));
                found.extend(words.map(|n| piece.found(n, before, How::Never)));
            }
            let attribute = first == b'['
                && (text(last[0]) == "#" || (text(last[0]), text(last[1])) == ("!", "#"));
            if let Some(held) = Held::by(of).filter(|_| !attribute) {
                enter = piece.depth >= DEPTH;
                if !enter {
                    // `tokio::fs::write(&str, Vec<u8>)` names a function all the same.
                    let plain = by_name().is_some_and(|(_, how)| how == Some(How::Plain));
                    let call = call.clone().filter(|_| plain);
                    todo.push(Piece {
                        call,
                        ..piece.inner(n, before, held)
                    });
                }
            }
        } else if !n.kind().ends_with("_comment") {
            let token = text(Some(n));
            let operand = n.kind() == "identifier" && !rust_word(token);
            if operand || token == "->" || n.kind().ends_with("_literal") {
                found.extend(just.take());
            }
            declares = token != ";" && (declares || matches!(token, "fn" | "struct" | "enum"));
            let block = text(last[0]).ends_with('}');
            let ends = match token {
                _ if piece.held == Held::Asm => false,
                "=" | "in" => true,
                "if" => !block,
                "=>" => !bound,
                _ => false,
            };
            if let Some((calls, pieces)) = pattern.filter(|_| ends) {
                found.truncate(calls);
                todo.truncate(pieces);
            }
            // A name goes on with a pattern only after one of these.
            let goes_on = |token| matches!(token, "|" | "::");
            if !goes_on(token) && (!rust_name(&n) || ends || !goes_on(text(last[0]))) {
                pattern = None;
            }
            bound = match token {
                "=" | "in" | "if" => true,
                "," | ";" | "=>" => false,
                _ => bound,
            };
        }
        if !n.kind().ends_with("_comment") {
            generic = match (generic, n.kind()) {
                // A comparison: `1 < Self::MAX`.
                (Some(((own, _), _)), kind)
                    if last[0] == Some(own) && !matches!(kind, "as" | ">" | ">>") =>
                {
                    None
                }
                (Some((call, open @ 1..)), kind) => {
                    let open = match kind {
                        "<" => open + 1,
                        "<<" => open + 2,
                        ">" => open - 1,
                        ">>" => open.saturating_sub(2),
                        _ => open,
                    };
                    if open == 0 && text(Some(call.0)) == "Self" {
                        stands_for = call.0;
                    }
                    Some((call, open))
                }
                (_, "<" | "<<") if text(last[0]) == "::" => {
                    name(&last, 1).map(|call| (call, n.kind().len()))
                }
                (_, "identifier") if text(Some(n)) == "Self" && text(last[0]) == "<" => {
                    // Not in `Vec<Self>`.
                    let alone = last[1].is_none_or(|n| !matches!(n.kind(), "identifier" | "::"));
                    alone.then_some(((n, Some(How::Own)), 1))
                }
                _ => None,
            };
            last = [Some(stands_for), last[0], last[1], last[2], last[3]];
            just = call;
        }
        if enter && at.goto_first_child() {
            around.push(just.take());
            continue;
        }
        while !at.goto_next_sibling() {
            if !at.goto_parent() || at.node() == tokens {
                return Some(());
            }
            just = around.pop().flatten();
        }
    }
    None
}

/// The JavaScript grammar does not know `<this.X />` and loses the class around it: the text with
/// a plain name of the same length there. `None` when it holds no such element.
fn this_as_a_name(src: &str) -> Option<String> {
    let mut named = String::new();
    let mut from = 0;
    for (open, _) in src.match_indices('<') {
        // ponytail: 1 KiB of spaces and comments around the name, or a file of `</*` takes forever.
        let near = &src[open + 1..src.floor_char_boundary(open + 1024)];
        let name = after_space(near);
        let name = after_space(name.strip_prefix('/').unwrap_or(name));
        let is_this = |rest| after_space(rest).starts_with('.');
        let at = open + 1 + near.len() - name.len();
        // Not in a comment of the name before.
        if open >= from && name.strip_prefix("this").is_some_and(is_this) {
            named.push_str(&src[from..at]);
            named.push_str("thIs");
            from = at + "this".len();
        }
    }
    (from > 0).then(|| named + &src[from..])
}

/// JavaScript: the text after the spaces and comments it begins with.
fn after_space(mut src: &str) -> &str {
    loop {
        src = src.trim_start();
        let end = if let Some(comment) = src.strip_prefix("/*") {
            comment.find("*/").map(|at| at + "/**/".len())
        } else if src.starts_with("//") {
            src.find(['\n', '\r', '\u{2028}', '\u{2029}'])
        } else {
            None
        };
        let Some(end) = end else { return src };
        src = &src[end..];
    }
}

/// What `x.f` or `x::f` consists of: the object or path, and the name if it can be one of a function,
/// so not that of `x.0`. Goes by their places: in `typeof a.b.c()` the field `property` of the outer
/// expression gives the name of the inner one.
fn member(n: Node) -> (Option<Node>, Option<Node>) {
    let mut walk = n.walk();
    let mut parts = n.named_children(&mut walk).filter(|c| !c.is_extra());
    let first = parts.next();
    let (object, name) = match parts.last() {
        None => (None, first), // `::f`
        last => (first, last),
    };
    let name = name.filter(|n| {
        matches!(
            n.kind(),
            "identifier"
                | "field_identifier"
                | "property_identifier"
                | "private_property_identifier"
        )
    });
    (object, name)
}

/// Go: the name or `x.f` that a call is of, also in brackets, with type arguments or with an index
/// that can be a type.
fn go_called<'t>(call: Node<'t>, src: &str) -> Option<Node<'t>> {
    let mut of = call.child_by_field_name("function")?;
    let mut walk = call.walk();
    match of.kind() {
        "parenthesized_expression" => {
            of = of.named_children(&mut walk).find(|c| !c.is_extra())?;
        }
        "index_expression" => {
            let index = of.child_by_field_name("index")?;
            of = of
                .child_by_field_name("operand")
                .filter(|_| go_type(index, src))?;
        }
        _ => {
            if let Some(types) = call.child_by_field_name("type_arguments") {
                types
                    .named_children(&mut walk)
                    .find(|t| t.kind() == "type_elem" && go_type(*t, src))?;
            }
        }
    }
    matches!(of.kind(), "identifier" | "selector_expression").then_some(of)
}

/// Go: whether what `f[i]()` has in the brackets can be a type, so that the call is one of `f`: a
/// name, also one that a package exports, behind `*` or in brackets, or what only a type has. A
/// plain name counts as a type: that `i` is a variable in `handlers[i]()` is for scopes to tell.
fn go_type(n: Node, src: &str) -> bool {
    let mut left = vec![n];
    while let Some(n) = left.pop() {
        let mut children = n.walk();
        let mut held = n.named_children(&mut children).filter(|c| !c.is_extra());
        if matches!(n.kind(), "generic_type" | "type_arguments") {
            left.extend(held); // `T[A]`, but also `cfg.order[i]`
            continue;
        }
        let inner = held.next();
        if n.kind() == "type_elem" && held.next().is_some() {
            return false; // `flags.Read | flags.Write`
        }
        let field = |name| n.child_by_field_name(name);
        let exported = |of: Option<Node>, name: Option<Node>| {
            let text = |n: Option<Node>| n.map_or("", |n| &src[n.byte_range()]);
            text(of) == "C" || text(name).starts_with(char::is_uppercase)
        };
        let is_type = match (n.kind(), inner) {
            ("identifier" | "type_identifier", _) => true,
            ("selector_expression", Some(of)) => {
                of.kind() == "identifier" && exported(Some(of), field("field"))
            }
            ("qualified_type", _) => exported(field("package"), field("name")),
            (
                "parenthesized_expression" | "parenthesized_type" | "pointer_type" | "type_elem",
                Some(inner),
            ) => {
                left.push(inner);
                true
            }
            ("unary_expression", Some(inner)) if n.child(0).is_some_and(|c| c.kind() == "*") => {
                left.push(inner);
                true
            }
            (kind, _) => kind.ends_with("_type"),
        };
        if !is_type {
            return false;
        }
    }
    true
}

/// Keep the final type name, ignoring paths, type arguments and indirection.
fn type_name(mut n: Node) -> Option<Node> {
    loop {
        n = match n.kind() {
            "identifier" | "type_identifier" | "field_identifier" | "property_identifier" => {
                return (!n.is_missing()).then_some(n);
            }
            "generic_type"
            | "generic_type_with_turbofish"
            | "reference_type"
            | "qualified_type"
            | "composite_literal" => n.child_by_field_name("type")?,
            "scoped_type_identifier" | "scoped_identifier" => n.child_by_field_name("name")?,
            "new_expression" => n.child_by_field_name("constructor")?,
            "call" => n.child_by_field_name("function")?,
            "pointer_type" => n.child_by_field_name("type").or_else(|| n.named_child(0))?,
            "parenthesized_expression" | "bracketed_type" => n.named_child(0)?,
            _ => return None,
        };
    }
}

fn go_receiver(method: Node) -> Option<Node> {
    let list = method.child_by_field_name("receiver")?;
    let mut cursor = list.walk();
    list.named_children(&mut cursor)
        .find(|n| n.kind() == "parameter_declaration")
}

/// Go: the method around `n`. It is right below the root, but for a file with errors. Going up
/// instead would start at the root for every step.
fn go_method<'t>(root: Node<'t>, n: Node<'t>) -> Option<Node<'t>> {
    let (mut found, mut around) = (None, root);
    while let Some(next) = around.child_with_descendant(n) {
        if next.kind() == "method_declaration" {
            found = Some(next);
        }
        if next == n || !next.has_error() {
            break;
        }
        around = next;
    }
    found
}

/// Whether `n` is a type or module that owns the definitions in it.
fn owns(n: Node) -> bool {
    matches!(
        n.kind(),
        "impl_item"
            | "method_declaration"
            | "class"
            | "class_declaration"
            | "abstract_class_declaration"
            | "class_definition"
            | "interface_declaration"
            | "enum_declaration"
            | "type_alias_declaration"
            | "type_spec"
            | "type_alias"
            | "struct_item"
            | "enum_item"
            | "trait_item"
            | "mod_item"
            | "internal_module"
            | "module"
    )
}

/// The name of what `owns` holds for. That of a Go method is the type of its receiver.
fn owner_name(n: Node, src: &str) -> Option<String> {
    let name = match n.kind() {
        "impl_item" => type_name(n.child_by_field_name("type")?),
        "method_declaration" => type_name(go_receiver(n)?.child_by_field_name("type")?),
        _ => n.child_by_field_name("name"),
    }?;
    let text = &src[name.byte_range()];
    // A TypeScript ambient module can have a quoted name.
    let text = if name.kind() == "string" {
        text.trim_matches(['\'', '"'])
    } else {
        text
    };
    (!text.is_empty()).then(|| text.to_owned())
}

/// The way from the root to the last definition, each node with the nearest one up to it that owns
/// definitions. The next definition mostly shares it, and going up from each would start at the
/// root for every step.
struct Owners<'t>(Vec<(Node<'t>, Option<Node<'t>>)>);

impl<'t> Owners<'t> {
    fn of(&mut self, root: Node<'t>, node: Node<'t>, src: &str) -> Option<String> {
        if node.kind() == "method_declaration" {
            return owner_name(node, src);
        }
        let at = node.byte_range();
        while self.0.last().is_some_and(|(n, _)| {
            let n = n.byte_range();
            n == at || n.start > at.start || n.end < at.end
        }) {
            self.0.pop();
        }
        if self.0.is_empty() {
            self.0.push((root, Some(root).filter(|n| owns(*n))));
        }
        while let Some((around, owner)) = self.0.last().copied() {
            match around.child_with_descendant(node) {
                Some(next) if next != node => {
                    self.0
                        .push((next, Some(next).filter(|n| owns(*n)).or(owner)));
                }
                _ => return owner_name(owner?, src),
            }
        }
        None
    }
}

/// Keep explicit names separate from the existing receiver/own classification.
/// A Go receiver's local name is declared on the method, not fixed by the language.
fn qualifier(lang: Lang, root: Node, object: Node, src: &str) -> Option<String> {
    let name = type_name(object)?;
    let text = &src[name.byte_range()];
    if lang == Lang::Go
        && name.kind() == "identifier"
        && let Some(method) = go_method(root, object)
    {
        let param = go_receiver(method)?.child_by_field_name("name");
        if param.is_some_and(|id| &src[id.byte_range()] == text) {
            return owner_name(method, src);
        }
    }
    Some(text.to_owned())
}

/// Strip parentheses and type assertions around a receiver or assignment target.
fn unwrapped<'a>(mut n: Node<'a>, src: &str) -> Node<'a> {
    loop {
        let mut children = n.walk();
        let mut inner = n.named_children(&mut children).filter(|c| !c.is_extra());
        let next = match n.kind() {
            "parenthesized_expression"
            | "non_null_expression"
            | "as_expression"
            | "satisfies_expression"
            | "type_cast_expression"
            | "bracketed_type"
            | "qualified_type" => inner.next(),
            "unary_expression" if src[n.start_byte()..].starts_with('*') => inner.last(),
            "type_assertion" | "reference_expression" => inner.last(),
            _ => None,
        };
        let Some(next) = next else { break };
        n = next;
    }
    n
}

/// Whether a call's receiver is the object itself, also in brackets, behind `*` or `&`, or under
/// another type: `(this as any).f()`.
fn itself(lang: Lang, n: Node, src: &str) -> bool {
    let n = unwrapped(n, src);
    match (lang, &src[n.byte_range()]) {
        (Lang::Rust, name) => matches!(name, "self" | "Self"),
        (Lang::Python, name) => matches!(name, "self" | "cls"),
        (Lang::Ts | Lang::Tsx | Lang::Js, name) => name == "this",
        (Lang::Go | Lang::Shell, _) => false,
    }
}

/// Python: whether the lines have so many different indents that the grammar's scanner could write
/// past its 1024 bytes of state, on which the process aborts. It holds two bytes, up to 255 open
/// strings and two bytes for each level, and a level is always wider than the one before it, so
/// there are no more levels than widths. Widths are counted as the scanner does, or too many.
// ponytail: goes when tree-sitter-python (0.25.0) checks for both bytes of a level.
pub fn too_many_indents(src: &str) -> bool {
    let mut widths = HashSet::new();
    let (mut width, mut at_start) = (0u16, true);
    let mut bytes = src.bytes().peekable();
    while let Some(c) = bytes.next() {
        match c {
            b' ' => width = width.wrapping_add(1),
            b'\t' => width = width.wrapping_add(8),
            // A NUL ends a comment for the scanner, which then counts on in the line.
            b'\n' | b'\r' | b'\x0c' | 0 => (width, at_start) = (0, true),
            // The next line goes on with the count.
            b'\\' if at_start => {
                bytes.next_if_eq(&b'\r');
                bytes.next_if_eq(&b'\n');
            }
            _ => {
                if at_start && width > 0 {
                    widths.insert(width);
                }
                at_start = false;
            }
        }
    }
    widths.len() > (1024 - 2 - 255) / 2
}

/// Why a file was not read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unread {
    /// Not to its end by the deadline.
    Late,
    /// Python with more than 383 different indents, which the grammar cannot hold.
    Indents,
    /// A tree deeper than `MAX_DEPTH`.
    Nesting,
}

/// The deepest tree a query is right about: its cursor keeps the depth where a match starts in 16
/// bits. Deeper down, matches are lost without a word, and the time grows out of proportion.
// ponytail: goes when tree-sitter (0.27.2) keeps `start_depth` in as many bits as `depth`.
const MAX_DEPTH: usize = u16::MAX as usize;

/// Refuse a tree that a query would not be right about.
fn shallow(tree: &Tree, until: Instant) -> Result<(), Unread> {
    // Counted here, since the cursor's own `depth` looks at every level again.
    let (mut walk, mut depth) = (tree.walk(), 0);
    loop {
        if late(until).is_break() {
            return Err(Unread::Late);
        }
        if depth > MAX_DEPTH {
            return Err(Unread::Nesting);
        }
        // Each level has a node of its own, and the count includes the node itself: with too few
        // nodes under it, nothing there is too deep.
        if depth + walk.node().descendant_count() > MAX_DEPTH + 1 && walk.goto_first_child() {
            depth += 1;
            continue;
        }
        while !walk.goto_next_sibling() {
            if !walk.goto_parent() {
                return Ok(());
            }
            depth -= 1;
        }
    }
}

/// Read one file, its calls only when asked. Syntax errors leave holes, never a failure. Sorting
/// the rows is not cut short: it ran up to half a second past `until` on 8 MiB of nothing but calls.
pub fn read(lang: Lang, src: &str, with_calls: bool, until: Instant) -> Result<File, Unread> {
    if lang == Lang::Python && too_many_indents(src) {
        return Err(Unread::Indents);
    }
    let (language, query) = lang.compiled(with_calls);
    let mut parser = Parser::new();
    parser.set_language(language).expect("a supported grammar");
    let mut file = parse_source(lang, &mut parser, src, until).ok_or(Unread::Late)?;
    if lang == Lang::Js
        && file.root_node().has_error()
        && let Some(named) = this_as_a_name(src)
    {
        file = parse(&mut parser, &named, until).ok_or(Unread::Late)?;
    }
    let names = query.capture_names();
    // (start of the name, definition)
    let mut defs: Vec<(usize, Def)> = Vec::new();
    let mut called: Vec<Found> = Vec::new();
    let mut result = File::default();
    let js = with_calls && lang.family() == Lang::Ts;
    let mut enums = HashMap::new();
    let mut bindings: Option<Bindings> = None;
    // Rust: the words in the rules of each macro that the file defines.
    let mut rules: HashMap<&str, HashSet<&str>> = HashMap::new();
    let mut cursor = QueryCursor::new();
    // What a macro holds has no syntax in the file's tree: it is read as a text of its own.
    let mut todo = vec![Piece {
        at: 0..src.len(),
        row: 0,
        depth: 0,
        held: Held::Code,
        call: None,
    }];
    while let Some(piece) = todo.pop() {
        if late(until).is_break() {
            return Err(Unread::Late);
        }
        let held = &src[piece.at.clone()];
        if piece.depth > 0 && piece.call.is_none() && !held.contains(['(', '!']) {
            continue; // no call in it
        }
        let text = match piece.depth {
            1..=DEPTH => as_code(&mut parser, held, piece.held, until).ok_or(Unread::Late)?,
            _ => None,
        };
        for part in text.iter().flat_map(|text| &text.rest) {
            todo.push(Piece {
                at: piece.at.start + part.start..piece.at.start + part.end,
                row: piece.row + held[..part.start].matches('\n').count(),
                depth: piece.depth,
                held: Held::Code,
                call: None,
            });
        }
        let (code, before, tree) = match &text {
            _ if piece.depth == 0 => (src, 0, &file),
            Some(text) => (text.whole.as_str(), text.before, &text.tree),
            None => {
                // With other `$` or `#` in it, it is no more than the pattern of some code.
                if let Some(call) = &piece.call
                    && let Some(plain) = plain_paths(held)
                    && (plain == held
                        || as_code(&mut parser, &plain, Held::Code, until)
                            .ok_or(Unread::Late)?
                            .is_none())
                {
                    called.push(call.clone());
                }
                let (found, todo) = (&mut called, &mut todo);
                token_calls(&mut parser, src, &piece, &rules, until, found, todo)
                    .ok_or(Unread::Late)?;
                continue;
            }
        };
        // `[..]` was put around a list.
        if let Some(call) = &piece.call
            && constructor(&src[call.at.clone()])
            && let Some(list) = tree
                .root_node()
                .descendant_for_byte_range(before - 1, before)
            && list.parent().is_some_and(|list| wild(list, code, DEPTH))
        {
            called.push(call.clone());
        }
        shallow(tree, until)?;
        let mut owners = Owners(Vec::new());
        let mut check = |_: &QueryCursorState| late(until);
        let mut matches = cursor.matches_with_options(
            query,
            tree.root_node(),
            code.as_bytes(),
            QueryCursorOptions::new().progress_callback(&mut check),
        );
        while let Some(m) = matches.next() {
            let (mut name, mut def) = (Vec::new(), None);
            let (mut call, mut object) = (None, None);
            let (mut tokens, mut of, mut path) = (None, "", None);
            let (mut made, mut rule, mut raise) = (None, "", false);
            for c in m.captures() {
                match names[c.index as usize] {
                    "binding" => {
                        let orig = if lang == Lang::Rust {
                            // A macro's tokens can be parsed as their own source file.
                            if piece.depth != 0
                                || !tree.root_node().child_with_descendant(c.node).is_some_and(
                                    |item| item.kind() == "use_declaration" && !item.has_error(),
                                )
                            {
                                continue;
                            }
                            c.node.child_by_field_name("path").and_then(type_name)
                        } else {
                            c.node.child_by_field_name("name")
                        };
                        if let Some(orig) = orig
                            && let Some(local) = c.node.child_by_field_name("alias")
                            && !local.is_missing()
                            && !orig.is_missing()
                        {
                            let original = &src[orig.byte_range()];
                            let alias = &src[local.byte_range()];
                            if lang == Lang::Rust && (alias == "_" || original == "_") {
                                continue;
                            }
                            result.alias(alias, original);
                        }
                    }
                    "name" => name.push(c.node),
                    "call" => call = Some((c.node, How::Plain)),
                    "recv" => call = Some((c.node, How::Receiver)),
                    "object" => object = Some(c.node),
                    "scoped" => path = c.node.child_by_field_name("path"),
                    "member" | "called" => {
                        let of = match names[c.index as usize] {
                            "called" => go_called(c.node, code),
                            _ => Some(c.node),
                        };
                        if let Some(n) = of.filter(|n| n.kind() == "identifier") {
                            call = Some((n, How::Plain));
                        } else if let Some(n) = of {
                            let (on, name) = member(n);
                            call = name.map(|n| (n, How::Receiver));
                            object = on;
                            if n.kind() == "scoped_identifier" {
                                path = on;
                                object = on.filter(|p| p.kind() != "self");
                            }
                        }
                    }
                    "raise" => raise = true,
                    "made" => made = Some(c.node),
                    "given" => {
                        let made = made.filter(|n| constructor(&code[n.byte_range()]));
                        if let Some(n) = made.filter(|_| wild(c.node, code, DEPTH)) {
                            called.push(piece.found(n, before, How::Never));
                        }
                    }
                    "assignee" => {
                        let names = taken_apart(c.node).into_iter();
                        called.extend(names.map(|n| piece.found(n, before, How::Never)));
                    }
                    "rule" if piece.depth == 0 => rule = &src[c.node.byte_range()],
                    "matcher" if piece.depth == 0 => {
                        let words = before_brackets(c.node).into_iter();
                        let words = words.map(|n| &src[n.byte_range()]);
                        rules.entry(rule).or_default().extend(words);
                    }
                    "rule" | "matcher" => {}
                    "tokens" => tokens = Some(c.node),
                    "of" => {
                        let last = c.node.child_by_field_name("name").unwrap_or(c.node);
                        of = &code[last.byte_range()];
                    }
                    helper if helper.starts_with('_') => {}
                    kind => def = Some((c.node, kind)),
                }
            }
            if let Some((n, _)) = call.filter(|_| raise) {
                let head = object.unwrap_or(n);
                let bindings = match &mut bindings {
                    Some(known) => known,
                    none => {
                        none.insert(Bindings::of(tree.root_node(), src, until).ok_or(Unread::Late)?)
                    }
                };
                if !bindings.outside(&src[head.byte_range()], object.is_some(), n.start_byte()) {
                    continue;
                }
            }
            if let Some((n, how)) = call {
                if piece.depth > 0 && fn_trait(&code[n.byte_range()]) {
                    let last = path.map(|p| p.child_by_field_name("name").unwrap_or(p));
                    if how == How::Plain || last.is_some_and(|l| &code[l.byte_range()] == "ops") {
                        continue;
                    }
                }
                let own = object.is_some_and(|o| itself(lang, o, code));
                let mut found = piece.found(n, before, if own { How::Own } else { how });
                if how == How::Receiver && !own {
                    let target = object.or(path);
                    let root = tree.root_node();
                    found.qualifier = target.and_then(|obj| qualifier(lang, root, obj, code));
                }
                called.push(found);
            }
            let tokens =
                tokens.filter(|n| !of.starts_with("parse_quote") || !for_pattern(*n, code));
            if let (Some(n), Some(held)) = (tokens, Held::by(of)) {
                if let Some(words) = rules.get(of) {
                    let words = before_brackets(n)
                        .into_iter()
                        .filter(|n| words.contains(&code[n.byte_range()]));
                    called.extend(words.map(|n| piece.found(n, before, How::Never)));
                }
                todo.push(piece.inner(n, before, held));
            }
            let Some((node, kind)) = def.filter(|_| piece.depth == 0) else {
                continue;
            };
            if lang == Lang::Python
                && node.kind() == "assignment"
                && !python_assignment(node, kind, src, &mut enums)
            {
                continue;
            }
            // A name the parser put in to repair the text is empty.
            for n in name.into_iter().filter(|n| !n.byte_range().is_empty()) {
                if js
                    && !node.has_error()
                    && let Some(direct) = js_top_level(node)
                {
                    result
                        .top_level
                        .insert(src[n.byte_range()].to_owned(), direct);
                }
                defs.push((
                    n.start_byte(),
                    Def {
                        name: src[n.byte_range()].to_string(),
                        owner: owners.of(tree.root_node(), node, src),
                        kind,
                        line: node.start_position().row + 1,
                        end_line: node.end_position().row + 1,
                        span: node.byte_range(),
                    },
                ));
            }
        }
    }
    if late(until).is_break() {
        return Err(Unread::Late); // the last query was cut short
    }
    defs.sort_by_key(|(at, d)| (*at, rank(d.kind)));
    defs.dedup_by_key(|(at, _)| *at);
    let mut defs: Vec<Def> = defs.into_iter().map(|(_, d)| d).collect();
    // Of several names for one value (`a, b = f()`) the last by name makes the call, as in the
    // engine.
    defs.sort_by(|a, b| {
        let outer_first = |d: &Def| (d.span.start, std::cmp::Reverse(d.span.end));
        (outer_first(a), &a.name).cmp(&(outer_first(b), &b.name))
    });

    let word = |c: &Found| lang == Lang::Rust && rust_word(&src[c.at.clone()]);
    called.retain(|c| !c.at.is_empty() && !word(c));
    called.sort_by_key(|c| (c.at.start, std::cmp::Reverse(c.how)));
    called.dedup_by_key(|c| c.at.start);
    called.retain(|c| c.how != How::Never);
    // Definitions nest, so a stack of the open ones gives the innermost.
    let (mut open, mut next): (Vec<usize>, usize) = (Vec::new(), 0);
    let calls = called
        .into_iter()
        .map(|call| {
            let at = call.at.start;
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
                name: src[call.at].to_string(),
                receiver: call.how != How::Plain,
                own: call.how == How::Own,
                qualifier: call.qualifier,
                line: call.line,
                inside: open.last().copied(),
            }
        })
        .collect();
    if late(until).is_break() {
        return Err(Unread::Late);
    }
    if js {
        result.js_bindings(file.root_node(), src, until)?;
    }
    result.defs = defs;
    result.calls = calls;
    Ok(result)
}
