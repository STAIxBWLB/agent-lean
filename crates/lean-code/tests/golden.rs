//! Every definition and call of one fixture per language, against a checked-in list.
//!
//! The lists hold what ripwire 0.7.3 answers for the same file, but for Python property reads,
//! which are no call here; where else the two differ, the fixture's list starts with a `#` line that says so. `BLESS=1 cargo test -p lean-code`
//! writes the lists again: read the diff before you commit it.

use std::fmt::Write;
use std::path::Path;
use std::time::{Duration, Instant};

use lean_code::{FILE_SCOPE, File, Lang, Unread};

fn read(lang: Lang, src: &str, with_calls: bool) -> File {
    let until = Instant::now() + Duration::from_secs(60);
    lean_code::read(lang, src, with_calls, until).expect("read in time")
}

fn listing(lang: Lang, src: &str) -> String {
    let file = read(lang, src, true);
    let mut out = String::new();
    for d in &file.defs {
        write!(out, "def {}-{} {} {}", d.line, d.end_line, d.kind, d.name).unwrap();
        if let Some(owner) = &d.owner {
            write!(out, " in {owner}").unwrap();
        }
        out.push('\n');
    }
    for c in &file.calls {
        let how = match (c.own, c.receiver) {
            (true, _) => "own",
            (_, true) => "recv",
            _ => "plain",
        };
        let inside = c.inside.map(|i| file.defs[i].name.clone());
        let inside = inside.unwrap_or_else(|| format!("{} {}", FILE_SCOPE.0, FILE_SCOPE.1));
        writeln!(out, "call {} {how} {} in {inside}", c.line, c.name).unwrap();
    }
    out
}

#[test]
fn every_fixture_matches_its_list() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden");
    for name in [
        "rust.rs",
        "typescript.ts",
        "tsx.tsx",
        "javascript.js",
        "python.py",
        "go.go",
        "shell.sh",
    ] {
        let src = std::fs::read_to_string(dir.join(name)).unwrap();
        let lang = Lang::of(name).unwrap();
        let got = listing(lang, &src);
        let list = dir.join(format!("{name}.txt"));
        let old = std::fs::read_to_string(&list).unwrap_or_default();
        let notes: String = old
            .split_inclusive('\n')
            .filter(|l| l.starts_with('#'))
            .collect();
        if std::env::var("BLESS").is_ok_and(|v| v == "1") {
            std::fs::write(&list, format!("{notes}{got}")).unwrap();
        } else {
            assert_eq!(old, format!("{notes}{got}"), "{name}");
        }
        // Without the calls the definitions stay the same.
        assert_eq!(
            read(lang, &src, false).defs,
            read(lang, &src, true).defs,
            "{name}"
        );
        assert!(read(lang, &src, false).calls.is_empty(), "{name}");
    }
}

#[test]
fn the_extension_names_the_language() {
    for (path, lang) in [
        ("a/b.rs", Lang::Rust),
        ("b.ts", Lang::Ts),
        ("b.mts", Lang::Ts),
        ("b.cts", Lang::Ts),
        ("b.d.ts", Lang::Ts),
        ("b.tsx", Lang::Tsx),
        ("b.js", Lang::Js),
        ("b.mjs", Lang::Js),
        ("b.cjs", Lang::Js),
        ("b.jsx", Lang::Js),
        ("b.py", Lang::Python),
        ("b.pyi", Lang::Python),
        ("b.go", Lang::Go),
        ("b.sh", Lang::Shell),
        ("b.bash", Lang::Shell),
    ] {
        assert_eq!(Lang::of(path), Some(lang), "{path}");
    }
    for path in [
        "rs", "Makefile", "a.zsh", "a.pyw", "a.swift", "a.rs/b", "a.RS", "a.",
    ] {
        assert_eq!(Lang::of(path), None, "{path}");
    }
}

#[test]
fn extensionless_shell_requires_an_explicit_interpreter() {
    let script = |path, text: &str| Lang::candidate(path).filter(|l| l.accepts(path, text));
    for header in [
        "#!/bin/sh",
        "#! /usr/bin/bash -eu",
        "#!/usr/bin/env bash\r\n",
        "#!/usr/bin/env\tsh",
    ] {
        assert_eq!(script("dir.with.dots/tool", header), Some(Lang::Shell));
    }
    for header in [
        "",
        "sh",
        "x\n#!/bin/bash",
        "#!/usr/bin/env zsh",
        "#!/bin/shadow",
        "#!/usr/bin/env bash -e",
        "#!/usr/bin/env -S bash",
        "#!/bin/bash run",
        "#!/bin/sh\0",
    ] {
        assert_eq!(script("tool", header), None, "{header}");
    }
    assert_eq!(
        script("tool", &format!("#!/bin/sh{}", " ".repeat(256))),
        None
    );
    assert_eq!(script("tool.py", "#!/bin/sh"), Some(Lang::Python));
    assert_eq!(script("tool.txt", "#!/bin/sh"), None);
    assert_eq!(script(".profile", "#!/bin/sh"), None);
    assert_eq!(script("tool.sh", ""), Some(Lang::Shell));
}

#[test]
fn shell_recovers_after_errors_and_handles_truncated_input() {
    let broken = "before() { :; }\n)\nafter() { :; }\n";
    let file = read(Lang::Shell, broken, true);
    for expected in ["before", "after"] {
        assert!(file.defs.iter().any(|d| d.name == expected));
    }
    for src in [
        "cat <<",
        "cat <<'END'\ntext",
        "a() { echo $(b",
        "한글=1\n$(¿",
    ] {
        read(Lang::Shell, src, true);
    }
}

#[test]
fn shell_handles_mixed_utf8_and_cut_here_documents() {
    let alphabet: Vec<_> = "한글🙂abc_<>$(){}[]#|&'\"=;\n ".chars().collect();
    let mut state = 147u32;
    for size in 0..128 {
        let mut text = String::from("cat <<END\n");
        for _ in 0..size {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            text.push(alphabet[state as usize % alphabet.len()]);
        }
        read(Lang::Shell, &text, true);
        read(Lang::Shell, text.trim_start_matches("cat <<END\n"), false);
    }
}

#[test]
fn shell_checks_nesting_before_querying_a_long_list() {
    let src = "ok && ".repeat(65_536) + "done_now";
    let until = Instant::now() + Duration::from_secs(30);
    assert_eq!(
        lean_code::read(Lang::Shell, &src, true, until).err(),
        Some(Unread::Nesting)
    );
}

#[test]
fn a_syntax_error_leaves_the_rest() {
    let src = "fn before() { one(); }\nlet = ) ;\n\nfn after() { two(); }\n";
    let file = read(Lang::Rust, src, true);
    let names: Vec<&str> = file.defs.iter().map(|d| d.name.as_str()).collect();
    assert!(
        names.contains(&"before") && names.contains(&"after"),
        "{names:?}"
    );
    let src = "class A { r() { return <this.F>x</this.F>; } }\nclass B { s() {} }\n";
    assert_eq!(read(Lang::Js, src, true).defs.len(), 4);
    let src =
        "class A { r() { return < // x\n this // y\n .F>x()</this.F>; } }\nclass B { s() {} }\n";
    let file = read(Lang::Js, src, true);
    assert_eq!((file.defs.len(), file.calls.len()), (4, 1));
    assert!(read(Lang::Go, "", true).defs.is_empty());
    // A comment that never ends, in what a macro holds.
    read(Lang::Rust, "m!($r#(>}.$t/*1)", true);
    // Macros cut off at any place, as in a file someone is still writing.
    for src in [
        "fn f() { matches!(x() // TODO\n}",
        "fn f() { matches!(x(), \"a, b\", r#\"c\"#) }",
        "fn f() { m!(=> x() /* a */, matches!(y() /* b */, Some(_)), [z('c')] // d\n) }",
    ] {
        for to in 0..=src.len() {
            read(Lang::Rust, &src[..to], true);
        }
    }
    // Names that are not ASCII, and a file that is not code at all.
    assert_eq!(
        read(Lang::Python, "def 이름(): 호출()\n", true).calls[0].name,
        "호출"
    );
    read(Lang::Ts, "\u{0}\u{1}((((((\n\"", true);
    // The parser repairs these with a name of no length: that is no definition and no call.
    for (lang, src) in [
        (Lang::Ts, "class X { () { one(); } }\nthis.();\nnew ();\n"),
        (Lang::Rust, "fn () { one(); }\nfn f() { self.(); }\n"),
        (Lang::Python, "def (): one()\nself.()\n"),
        (
            Lang::Go,
            "package p\nfunc () { one() }\nfunc f() { s.() }\n",
        ),
    ] {
        let file = read(lang, src, true);
        assert!(file.defs.iter().all(|d| !d.name.is_empty()), "{lang:?}");
        assert!(file.calls.iter().all(|c| !c.name.is_empty()), "{lang:?}");
        assert!(file.calls.iter().any(|c| c.name == "one"), "{lang:?}");
    }
}

#[test]
fn a_call_on_the_object_itself_in_any_layout() {
    let rust = "fn f(&self) {
        self . a(); self\n.b(); Self :: c(); self./* x */d(); self.e::<T>(); Self::g::<T>();
        m!(self . h(), Self::i(), self\n.j /* ( */ ());
        (self).r(); (*self).s(); (&mut *self).t(); <Self as T>::u(); (self as &dyn T).v();
        myself.k(); (-self).x(); (&self.x).y(); self.x.l(); self::n(); m!(myself.o(), self.x.p(), self::q(), r /* x */ ());
    }";
    let ts = "this . a(); this\n.b(); this?.c(); (this as any).d(); (<any>this).e(); this!.f();
        ((this /* x */) satisfies T).g(); new (this as any).H(); this.x.k(); notthis.l();
        (this.x as any).m(); self.n();";
    let js = "(this).a(); (/* x */ this).b(); (this.x).k(); (this, x).l();";
    let tsx = "<this.A b={(this.c)()} />; <x.K />;";
    let python = "self . a()\ncls.b()\n(self\n.c())\n(self).d()\n(self.x).m()\nthis.n()\nself.x.k()\nmyself.l()\n";
    for (lang, src, [own, other]) in [
        (Lang::Rust, rust, ["abcdeghijrstuv", "kxylnopq"]),
        (Lang::Ts, ts, ["abcdefgH", "klmn"]),
        (Lang::Js, js, ["ab", "kl"]),
        (Lang::Tsx, tsx, ["A", "K"]),
        (Lang::Python, python, ["abcd", "mnkl"]),
    ] {
        let calls = read(lang, src, true).calls;
        let names = |own| -> String {
            let some = calls.iter().filter(|c| c.receiver && c.own == own);
            some.map(|c| c.name.as_str()).collect()
        };
        assert_eq!(names(true), own);
        assert_eq!(names(false), other);
        assert!(lang != Lang::Rust || calls.iter().any(|c| c.name == "r" && !c.receiver));
    }
}

#[test]
fn deep_nesting_ends_in_time() {
    let nest = |n: usize| format!("{}{}", "a(".repeat(n), ")".repeat(n));
    // Linear: a walk up from each token would take minutes here.
    let file = read(
        Lang::Rust,
        &format!("fn f() {{ m!({}); }}", nest(20_000)),
        true,
    );
    assert_eq!(file.calls.len(), 20_001);
    // The same for brackets only, in what is no code.
    let brackets = format!("{}f(){}", "(".repeat(50_000), ")".repeat(50_000));
    let file = read(
        Lang::Rust,
        &format!("fn g() {{ m!(=> {brackets}); }}"),
        true,
    );
    assert_eq!(file.calls.len(), 2);
    // The parser itself is slower than linear on far deeper text: the deadline stops it.
    let start = Instant::now();
    let until = start + Duration::from_millis(200);
    let end = lean_code::read(Lang::Ts, &nest(1_000_000), true, until);
    assert_eq!(end.err(), Some(Unread::Late));
    assert!(start.elapsed() < Duration::from_secs(10));
}

/// The grammar's scanner aborts the process when its state, two bytes for each indent and one for
/// each open string, runs over: here from 511 indents with an odd number of strings.
#[test]
fn python_with_more_indents_than_the_grammar_holds_is_not_read() {
    let nested = |levels: usize, strings: usize, space: &str| {
        let ifs: String = (0..levels)
            .map(|i| format!("{}if x:\n", space.repeat(i)))
            .collect();
        let held = format!("{}1{}", "f'{".repeat(strings), "}'".repeat(strings));
        let src = format!("def h(): pass\n{ifs}{}g({held})\n", space.repeat(levels));
        let until = Instant::now() + Duration::from_secs(60);
        lean_code::read(Lang::Python, &src, true, until)
    };
    for strings in [0, 1, 2, 255, 300] {
        let file = nested(383, strings, " ").expect("as many as it holds");
        assert!(file.defs.iter().any(|d| d.name == "h"), "{strings}");
        for (levels, space) in [(384, " "), (511, " "), (600, "\t"), (512, "\\\n ")] {
            let refused = nested(levels, strings, space).err();
            assert_eq!(refused, Some(Unread::Indents), "{levels}");
        }
    }
}

/// The names of the calls, in order.
fn called(lang: Lang, src: &str) -> String {
    let calls = read(lang, src, true).calls;
    let names: Vec<&str> = calls.iter().map(|c| c.name.as_str()).collect();
    names.join(" ")
}

#[test]
fn a_macro_gives_its_calls_and_no_patterns() {
    for (held, calls) in [
        ("cfg!(all(unix, not(test)))", "cfg"),
        (
            "assert_matches!(a(), P(_), \"\", 2 > 1, 1, 2, 3, 4, 5, 6, 7, 8, 9, b())",
            "assert_matches a b",
        ),
        (
            "assert_matches!(2 > a::<A, B, C, D, E, F, G, H, I, J>(), P(x) if x < 1, \"\", b())",
            "assert_matches a b",
        ),
        ("core::cfg!(all(unix, not(test)))", "cfg"),
        ("m!(a(), std :: cfg!(any(unix)))", "m a cfg"),
        ("json!({\"a\": core::cfg!(any(unix))})", "json cfg"),
        ("core::r#cfg!(all(unix, not(test)))", "r#cfg"),
        ("json!({\"a\": r#cfg!(any(unix))})", "json r#cfg"),
        ("::core::stringify!(a())", "stringify"),
        ("m!(std::stringify!(a()), b())", "m stringify b"),
        ("json!({\"a\": stringify!(a())})", "json stringify"),
        ("r#matches!(a(), P(_))", "r#matches a"),
        (
            "m!(in (x)); m!(; y as (T, U), in (x), dyn Fn(T)); m!(Fn(T), a())",
            "m m m a",
        ),
        (
            "Fn(1); I::FnMut(2); m!(I::Fn(a()), x.FnOnce(3)); m!(; I::Fn(a()), b: &dyn std::ops::Fn(T))",
            "Fn FnMut m Fn a FnOnce m Fn a",
        ),
        (
            "m!(std::ops::Fn(T)); m!(ops::FnMut(T), core :: ops /**/ :: FnOnce(T)); m!(I::Fn(1), a::I::Fn::<T>(2))",
            "m m m Fn Fn",
        ),
        ("json!({\"a\": r#matches!(a(), P(_))})", "json r#matches a"),
        (
            "cfg_if! { if #[cfg(x)] { a(); } else if #[cfg(y)] { b(); } else { c(); } }",
            "cfg_if a b c",
        ),
        ("core::arch::asm!(\"\", options(nomem, nostack))", "asm"),
        (
            "asm!(\"\", in(reg) a(), x = out(reg) y, inout(\"x\") b(c()) => _, clobber_abi(\"C\"))",
            "asm a b c",
        ),
        ("matches!(a(), P(_), /* P(_), */)", "matches a"),
        ("matches!(a(), P(_) // , P(_)\n)", "matches a"),
        ("matches!(a(\"1,2,3,4,5,6,7,8,9\"), P(_))", "matches a"),
        ("matches!(S { v: v }.v, P(_))", "matches"),
        (
            "m!(=> T::default(), T::default::<U>(), a.union(b), gen(1))",
            "m default default union gen",
        ),
        (
            "m!(=> union(x) => 1, union(x) | default(x) if a() => b())",
            "m a b",
        ),
        (
            "assert_matches!(S { v: a() }.b(), P(x) if c(x), \"\", d())",
            "assert_matches a b c d",
        ),
        (
            "m!(=> $cfg!(a()), cfg!(b()), $(matches!(S { v: c() }, P(_)))*)",
            "m a cfg matches c",
        ),
        (
            "matches!(a::<A, B, C, D, E, F, G, H, I, J>(), P(_),)",
            "matches a",
        ),
        (
            "core::matches!(/* , */ a(), P(_, _) | P(_) if b(),)",
            "matches a b",
        ),
        ("matches!(a(), P(_) if b::<A, B>())", "matches a b"),
        ("m!(matches!(a(), P(_),/**/), b())", "m matches a b"),
        (
            "assert_matches!(a::<A, B>(), P(_, x) | Q(_),\n\"{} {}\",\nb(), m!(c()),)",
            "assert_matches a b m c",
        ),
        (
            "assert_matches!(a(), P(x) if b(), \"\")",
            "assert_matches a b",
        ),
        ("assert_matches!(a(), P(x) => b(x))", "assert_matches a b"),
        (
            "matches!(if a::<A, B, C, D, E, F, G, H, I>() < b { c() } else { d() }, P(_))",
            "matches a c d",
        ),
        (
            "assert_matches!(if a::<A, B, C, D, E, F, G, H, I>() < b && c < d { e() } else { f() }, P(_), \"\", g())",
            "assert_matches a e f g",
        ),
        (
            "assert_matches!(a::<A, B, C, D, E, F, G, H, I, J>(), P(_), \"{}\", b::<A, B>())",
            "assert_matches a b",
        ),
        (
            "assert_matches!(<A as T<B, C, D, E, F, G<H, I, J>>>::a(), P(_), \"\")",
            "assert_matches a",
        ),
        (
            "assert_matches!(1 < a::<A, B, C, D, E, F, G, H, I, J>(), P(x) if x > b::<A, B>(), \"\", c())",
            "assert_matches a b c",
        ),
        (
            "json!({\"a\": std::matches!(a(), P(_),/**/)})",
            "json matches a",
        ),
    ] {
        assert_eq!(
            called(Lang::Rust, &format!("fn f() {{ {held}; }}")),
            calls,
            "{held}"
        );
    }
}

/// A text that begins with a key is not tried as code. The calls in it, and in code that begins with
/// a string, are found all the same.
#[test]
fn a_macro_that_begins_with_a_string_gives_its_calls() {
    for (held, calls) in [
        ("{\"a\": a()}", "2 a"),
        ("\"a\": a(), \"b\": x.b()", "2 a, 2 b"),
        ("{\"a\" /* x */ : a()}", "2 a"),
        (
            "{\n\"a\": 1,\n\"b\": {\"c\": a(),\n\"d\": [b(1)]}}",
            "4 a, 5 b",
        ),
        ("[{\"a\": a()},\n{\"a\": x::b(c())}]", "2 a, 3 b, 3 c"),
        ("[[{\"a\": vec![a(), {b()}]}]]", "2 vec, 2 a, 2 b"),
        (
            "{\"a\": matches!(a(), P(_)), \"b\": json!({\"c\": b()})}",
            "2 matches, 2 a, 2 json, 2 b",
        ),
        ("{\"a\": |x| { let y = a(x);\ny.b() }}", "2 a, 3 b"),
        (r#"{"a\"b": a()}"#, "2 a"),
        (r#"{"a\": \"b": a()}"#, "2 a"),
        (r#"{"a\\": a()}"#, "2 a"),
        (r#"{"a\\\"": a(), "b": b()}"#, "2 a, 2 b"),
        ("{\"\": a()}", "2 a"),
        ("{\"a::b\": a::b()}", "2 b"),
        // This is code.
        ("\"a\", a()", "2 a"),
        ("\"a: {}\", a()", "2 a"),
        ("\"a\".len()", "2 len"),
        ("(\"a\", a()), [\"b\", b()]", "2 a, 2 b"),
        ("{ \"a\".b(); c() }", "2 b, 2 c"),
        ("\"a\"; a()", "2 a"),
        // And this is neither.
        ("\"a\" => a()", "2 a"),
        ("\"a\" => a(), \"b\" => Some(_)", "2 a"),
        ("\"a\"::b()", "2 b"),
        ("r\"a\": a()", "2 a"),
        ("/* x */ \"a\": a()", "2 a"),
        ("a: b(), \"c\": d()", "2 b, 2 d"),
        ("1: a()", "2 a"),
    ] {
        let src = format!("fn before() {{}}\nfn f() {{ m!({held}); }}\nfn after() {{}}\n");
        let file = read(Lang::Rust, &src, true);
        let mut found = Vec::new();
        for c in &file.calls {
            assert_eq!(c.inside.map(|i| file.defs[i].name.as_str()), Some("f"));
            found.push(format!("{} {}", c.line, c.name));
        }
        assert_eq!(found.join(", "), format!("2 m, {calls}"), "{held}");
    }
    // A string that is never closed, wherever the text ends.
    let src = "fn f() { m!({\"a\": a(), \"b: b()}); }\nfn g() { c(); }\n";
    assert_eq!(called(Lang::Rust, src), "m a b c");
    assert_eq!(called(Lang::Rust, "fn f() { m!({\"a: a()}); }\n"), "m a");
    for (to, _) in src.char_indices() {
        read(Lang::Rust, &src[..to], true);
    }
}

#[test]
fn a_name_in_a_macro_where_no_expression_can_be() {
    let deep = format!(
        "m!(=> {}recv(a()) -> x => b(){})",
        "[".repeat(12),
        "]".repeat(12)
    );
    for (held, calls) in [
        (
            "select! { recv(r()) -> v => f(v), send(s, g()) /* x */ -> _ => { h() } }",
            "select r f g h",
        ),
        ("m!(=> recv(), x.recv(), recv)", "m recv recv"),
        (&deep, "m a b"),
        ("m! { @case (a()) $b, @list::of(c()), d() }", "m a of c d"),
        ("m!(Kind; Ptr(0) Ref(0 1) Unit Last(0))", "m"),
        ("m!(=> a() as T, b() else, c(), d())", "m a b c d"),
        ("m!(=> one(repeats: 1, with: a()), two(b()))", "m a two b"),
        ("m!(=> Getter(Span, Option<String>))", "m"),
        ("m!(tokio::fs::write(&str, Vec<u8>): Send)", "m write"),
        (
            "m!(=> f($($ty,)* 1), g(#a #b), $x h(), #x i())",
            "m f g h i",
        ),
        ("m!(=> #(#a)* f(), $($b)* g())", "m f g"),
        ("asm!(\"\", in(reg) f(), out(reg) g() => _)", "asm f g"),
        ("let p: Pat = parse_quote!(Some(_) | None)", "parse_quote"),
        (
            "let p: Box<syn::Pat> = syn::parse_quote!(Some(false) | None)",
            "parse_quote",
        ),
        ("let e: Expr = parse_quote!(a() | b)", "parse_quote a"),
        (
            "parse2(quote!(Some(_)), quote!(Some(value)))",
            "parse2 quote quote Some",
        ),
        (
            "m!(\"a\", Ok(Vis::Public(_)), Pair((a(), &_), 1), f(_), Ok(g(_)), Some(|_| h()))",
            "m a f Ok g Some h",
        ),
        (
            "m!(=> Some(_), Ok(V::P(_)), f(_), Some(a(_)))",
            "m f Some a",
        ),
        ("(a, Some(_)) = b()", "b"),
        ("(Wrap(n), _) = b(); P { x: Wrap(n) } = c()", "b c"),
        ("Wrap(n) = w; f(x)[i] = g(); Wrap(n)", "f g Wrap"),
        (
            "quote!(__other(_serde::#private::de::Content<'de>),)",
            "quote",
        ),
        (
            "quote!(_serde::#private::Ok(__Field::__other(__value)))",
            "quote Ok __other",
        ),
        ("quote!(f(#(#args),*), g(#x), #y::h(1))", "quote f g h"),
        ("quote!(any(not(#a), #b)); m!(all(a()))", "quote m all a"),
        ("m!(=> any(h(), b()), &'a (A, B), f())", "m any h b f"),
        (
            "macro_rules! space { ($(Rights($len:expr)),*) => { 1 } } space!(Rights(s.len()), Rights(1)); core::space!(Rights(s.len()))",
            "space len space len",
        ),
        (
            "macro_rules! space { ($(Rights($len:expr)),*) => { 1 } } m!(=> space!(Rights(s.len()))); Rights(1)",
            "m space len Rights",
        ),
    ] {
        assert_eq!(
            called(Lang::Rust, &format!("fn f() {{ {held}; }}")),
            calls,
            "{held}"
        );
    }
}

#[test]
fn the_object_itself_where_a_macro_holds_no_code() {
    let own = "(self).a(), (*self).b(), (&mut *self).c(), (self as &dyn T).d(), ((*self)).e(),
        (*self /* x */).f::<T>(), !(*self).g(), <Self as T>::h(), <Self>::i(), <Self as A<B>>::j(),
        x > (*self).k(), (self as *const T).l(), (self as &T<U>).m(), ((self as A) as B).n(),
        (*self as <T as U>::V).o(),
        return (self).p(), if (self).q() {}, &mut (self).r(), self.s(), Self::t(),
        self.u::<T>(), Self::v::<T>()";
    let other = "(*other).a(), (&self.x).b(), f(self).c(), (self, x).d(), <T as Self>::e(),
        x[0](self).f(), m!(self).g(), f::<T>(self).h(), (self as T + 1).i(), (-self).j(),
        <T<Self> as U>::k(), (*self).x.l(), f(x)(self).m(), <Vec<Self>>::n(),
        1 < Self::X && f::<T>(), <T>::o(), (self as i32 * 2).p(), (self as i32 & 1).q(),
        (self as u8 == 1).r(), (self as T).x.s(), (*self as i32 << 2).t(), #g(self).u(), $g(self).v(), #g::<T>(self).w(),
        x.0(self).x(), x.0.1(self).y(), m!{}(self).z(), {x}(self).a(), (self)(self).b(),
        x.await(self).c(), u8(self).d(), self(self).e(), x.union(self).p(), default(self).q(),
        $self.f(), #self.g(), $Self::h(), #Self::i::<T>(), $self.j::<T>(), <$Self as T>::k(),
        <#Self>::l(), ($self).m(), (*#self).n(), ($self as T).o()";
    for (held, is_own, names) in [
        (own, true, "abcdefghijklmnopqrstuv"),
        (
            other,
            false,
            "abcdefghijklmnopqrstuvwxyzabcdeunionpqfghijklmno",
        ),
    ] {
        let src = format!("fn f(&self) {{ json!({{\"x\": [=> {held}]}}); }}");
        let file = read(Lang::Rust, &src, true);
        let calls = file.calls.iter().filter(|c| c.receiver);
        let (mut got, mut wrong) = (String::new(), Vec::new());
        for c in calls {
            got.push_str(&c.name);
            if c.own != is_own {
                wrong.push(&c.name);
            }
        }
        assert_eq!(got, names);
        assert!(wrong.is_empty(), "{wrong:?}");
    }
}

#[test]
fn a_type_argument_in_a_macro_may_begin_with_a_path() {
    for held in [
        "convert::<<Self as Trait>::Item>(self).g()",
        "convert::< <Self as Trait>::Item >(self).g()",
        "convert::<<<Self as A>::B as C>::D>(self).g()",
    ] {
        let src = format!("fn f(&self) {{ json!({{\"item\": {held}}}); }}");
        assert_eq!(called(Lang::Rust, &src), "json convert g", "{held}");
        let own = read(Lang::Rust, &src, true).calls.iter().any(|c| c.own);
        assert!(!own, "{held}");
    }
}

#[test]
fn an_index_is_a_type_argument_only_when_it_can_be_a_type() {
    for (index, is_type) in [
        ("T", true),
        ("p.T", true),
        ("*T", true),
        ("**p.T", true),
        ("(T)", true),
        ("*(T)", true),
        ("(*p.T)", true),
        ("* /* x */ T", true),
        ("*ptr()", false),
        ("(*ptr())", false),
        ("next().index", false),
        ("a.b.c", false),
        ("(next())", false),
        ("*next().index", false),
        ("-i", false),
        ("*&i", false),
        ("k.id", false),
        ("*k.id", false),
        ("(k.id)", false),
        ("k.Read | k.Write", false),
        ("C.int", true),
        ("p.T, int", true),
        ("[]p.T", true),
        ("map[string]p.T", true),
        ("/* x */ p.T", true),
        ("/* x */ k.id", false),
        ("p.T[A]", true),
        ("T[p.A]", true),
        ("*p.T[map[string]A, B]", true),
        ("cfg.order[i]", false),
        ("order[cfg.i]", false),
        ("*p.T[cfg.order[i]]", false),
        ("0", false),
        // Also where `i` is a variable: telling that needs scopes.
        ("i", true),
    ] {
        let src = format!("package p\nfunc a() {{ one[{index}](); p.two[{index}]() }}\n");
        let calls = called(Lang::Go, &src);
        assert_eq!(calls.contains("one"), is_type, "{index}: {calls}");
        assert_eq!(calls.contains("two"), is_type, "{index}: {calls}");
    }
}

#[test]
fn an_element_of_this_costs_javascript_no_definition() {
    let rest = "
exports.a = () => one();
module.exports.b = function () {};
T.prototype.c = function () {};
var d = function () {};
var E1 = 1;
x = { f: () => two() };
x = class G { h = () => {}; #i = () => {}; j() {} };
class K { l = function () {}; static m() {} }
function* n() {}
o = a < b > (c);
";
    let plain = read(Lang::Js, rest, true);
    let names: String = plain.defs.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(names, "abcdE1fGh#ijKlmn");
    assert_eq!(plain.calls.len(), 2);
    for first in [
        "for (; n<this.limit;);",
        "// <this.X />",
        "'<this.X>';",
        "o = () => <this.X />;",
        "o = () => <this.X a={1}>b</this.X>;",
        "o = () => < this\t.X a={1}>b</ this.X>;",
        "o = () => <this /* note */.X>foo()</this.X>;",
        "o = () => </* <this.Y> */this/**/ /* < */.X>foo()</ /**/ this /**/ .X>;",
    ] {
        let file = read(Lang::Js, &format!("{first}{rest}"), true);
        let of = |f: &File| -> Vec<(String, &str, usize)> {
            let defs = f.defs.iter();
            defs.map(|d| (d.name.clone(), d.kind, d.line)).collect()
        };
        assert_eq!(of(&file), of(&plain), "{first}");
        let calls = |f: &File| f.calls.iter().filter(|c| !c.receiver).count();
        assert_eq!(calls(&file), calls(&plain), "{first}");
        let element = file.calls.iter().any(|c| c.name == "X" && c.own);
        assert_eq!(element, first.starts_with('o'), "{first}");
    }
}

#[test]
fn many_small_macros_end_in_time() {
    let src = format!("fn f() {{ {} }}", "m!(f());".repeat(40_000));
    // Parsing the file is a small part of the time; each macro alone is too short for the parser
    // to look at the clock.
    let start = Instant::now();
    assert_eq!(read(Lang::Rust, &src, true).calls.len(), 80_000);
    let full = start.elapsed();
    let start = Instant::now();
    let end = lean_code::read(Lang::Rust, &src, true, start + full / 2);
    assert_eq!(end.err(), Some(Unread::Late));
    assert!(
        start.elapsed() < full * 4 / 5,
        "{:?} {full:?}",
        start.elapsed()
    );
}

#[test]
fn a_wide_python_class_is_read_in_time() {
    let list = |item: &str, by: &str| {
        let items: Vec<String> = (0..10_000).map(|i| format!("{item}{i}")).collect();
        items.join(by)
    };
    let fields = list("x = ", "\n    ");
    let plain = format!("class A({}):\n    {fields}\n", list("B", ", "));
    // Looking through the bases once per field takes minutes.
    assert_eq!(read(Lang::Python, &plain, true).defs.len(), 1);
    let members = format!("class A({}, Enum):\n    {fields}\n", list("B", ", "));
    assert_eq!(read(Lang::Python, &members, true).defs.len(), 10_001);
}

/// A chain nests to the left, and arguments to the right. A pattern of a call that waits for what
/// comes after either, or a climb to the root from each call, takes a minute here.
#[test]
fn a_long_chain_or_nest_of_calls_ends_in_time() {
    const LINKS: usize = 20_000;
    let mut wrong = Vec::new();
    let go = ("package p\nfunc (x *T) m() { ", " }\n");
    let rust = ("fn f() { ", "; }\n");
    // What is before, one link, what is in the middle, what closes the link, and what is after.
    let chain =
        |(before, after): (&'static str, &'static str), link| (before, "x", link, "", after);
    let nest = |(before, after): (&'static str, &'static str), open| (before, open, "", ")", after);
    for (lang, (before, open, link, close, after), wanted) in [
        (Lang::Ts, chain(("", ";\n"), ".b(1)"), LINKS),
        (Lang::Tsx, chain(("", ";\n"), ".b(1)"), LINKS),
        (Lang::Js, chain(("", ";\n"), ".b(1)"), LINKS),
        (Lang::Python, chain(("", "\n"), ".b(1)"), LINKS),
        (Lang::Rust, chain(rust, ".b(1)"), LINKS),
        (Lang::Go, chain(go, ".b(1)"), LINKS),
        (Lang::Go, chain((go.0, ".c[T](1) }\n"), ".b(1)"), LINKS + 1),
        (Lang::Ts, chain(("", ";\n"), ".b<T>(1)"), LINKS),
        (Lang::Rust, chain(rust, ".b::<T>(1)"), LINKS),
        // The grammar takes the first link for a conversion to a type `x.b[T]`.
        (Lang::Go, chain(go, ".b[T](1)"), LINKS - 1),
        // Each function has to find what owns it.
        (Lang::Js, chain(("", ";\n"), ".b(function g() {})"), LINKS),
        (Lang::Rust, nest(rust, "a::b("), LINKS),
        (Lang::Go, nest(go, "x.b("), LINKS),
    ] {
        let src = if link.is_empty() {
            format!(
                "{before}{}1{}{after}",
                open.repeat(LINKS),
                close.repeat(LINKS)
            )
        } else {
            format!("{before}{open}{}{after}", link.repeat(LINKS))
        };
        let start = Instant::now();
        let file = lean_code::read(lang, &src, true, start + Duration::from_secs(5));
        // The calls, and the callbacks, each a definition of its own.
        let found = file.map(|f| {
            let callbacks = f.defs.iter().filter(|d| d.name == "g").count();
            (f.calls.len(), callbacks)
        });
        let callbacks = if link.contains(" g()") { LINKS } else { 0 };
        if found != Ok((wanted, callbacks)) {
            let took = start.elapsed();
            wrong.push(format!("{lang:?} {open}{link} {found:?} in {took:?}"));
        }
    }
    assert!(wrong.is_empty(), "late or a wrong count: {wrong:?}");
}

/// The query cursor loses what starts deeper than 16 bits can count. The root is at depth 0, and
/// the grammars give a chain two levels for each link, or three with type arguments.
#[test]
fn a_tree_deeper_than_a_query_can_follow_is_not_read() {
    let read = |lang, src: &str, calls| {
        lean_code::read(lang, src, calls, Instant::now() + Duration::from_secs(60))
    };
    let deep = Some(Unread::Nesting);
    for (lang, before, link, after, most) in [
        (Lang::Js, "", ".b(1)", ";\n", 32_765),
        (Lang::Python, "", ".b(1)", "\n", 32_765),
        (Lang::Go, "package p\nfunc f() { ", ".b(1)", " }\n", 32_764),
        (Lang::Rust, "fn f() { ", ".b::<T>(1)", "; }\n", 21_843),
        // What a macro holds is a tree of its own.
        (Lang::Rust, "fn f() { m!(", ".b(1)", "); }\n", 32_764),
    ] {
        let chain = |links| format!("{before}x.target(1){}{after}", link.repeat(links));
        let file = read(lang, &chain(most), true).expect("within the depth");
        assert_eq!(
            file.calls.len(),
            most + 1 + usize::from(before.contains("m!")),
            "{lang:?}"
        );
        assert!(file.calls.iter().any(|c| c.name == "target"), "{lang:?}");
        assert_eq!(
            read(lang, &chain(most + 1), true).err(),
            deep,
            "{lang:?} {link}"
        );
        // No definition is read from a macro, so without calls such a file is complete.
        let defs = read(lang, &chain(most + 1), false);
        if before.contains("m!") {
            assert_eq!(defs.expect("no tree of the macro").defs.len(), 1);
        } else {
            assert_eq!(defs.err(), deep, "{lang:?} {link}");
        }
    }
    // Definitions are lost in the same way.
    let nest = |n| {
        format!(
            "{}function deep() {{}}{}",
            "x(function g() {".repeat(n),
            "})".repeat(n)
        )
    };
    let defs = read(Lang::Js, &nest(13_106), false)
        .expect("within the depth")
        .defs;
    assert_eq!(defs.len(), 13_107);
    assert_eq!(read(Lang::Js, &nest(13_107), false).err(), deep);
}

/// The engine differs in some of these: to it a name that an inner function binds is bound in the
/// outer one too, and the names in `with e as (a, b)` are not bound.
#[test]
fn a_bare_raise_is_a_call_only_of_what_the_module_binds() {
    let module = "import mod, pkg.sub, pkg.other as alias
from errs import Imported, Long as Short
class Local(Exception): pass
@dec
class Decorated(Exception): pass
if one:
    from errs import InIf
elif two:
    pass
else:
    class InElse(Exception): pass
try:
    from errs import InTry
except ImportError:
    if two:
        class InExcept(Exception): pass
for x in y:
    class InFor(Exception): pass
";
    for name in [
        "Local",
        "Local from e",
        "Imported",
        "Short",
        "Decorated",
        "InIf",
        "InElse",
        "InTry",
        "InExcept",
        "mod.X",
        "mod.X from e",
        "pkg.X",
        "alias.X",
    ] {
        let src = format!("{module}def f(e):\n    raise {name}\n");
        let last = name.split(' ').next().unwrap().rsplit('.').next().unwrap();
        assert_eq!(called(Lang::Python, &src), last, "{name}");
    }
    for name in [
        "",
        "e",
        "ValueError",
        "Long",
        "InFor",
        "sub.X",
        "other.X",
        "errs.X",
        "Local.X",
        "self.X",
        "self.mod.X",
        "x[0]",
        "e from Local",
    ] {
        let src = format!("{module}def f(self, e):\n    raise {name}\n");
        assert_eq!(called(Lang::Python, &src), "", "{name}");
    }
    // What a function binds is a value there, also in the functions it holds.
    for (args, line) in [
        ("Local", "pass"),
        ("Local: T", "pass"),
        ("Local=None", "pass"),
        ("Local: T = None", "pass"),
        ("*Local", "pass"),
        ("*Local: T", "pass"),
        ("**Local", "pass"),
        ("*, Local", "pass"),
        ("", "Local = e"),
        ("", "Local: T = e"),
        ("", "a = Local = e"),
        ("", "Local += e"),
        ("", "a, (Local, b) = e"),
        ("", "[a, *Local] = e"),
        ("", "for Local in e: pass"),
        ("", "for a, Local in e: pass"),
        ("", "with e as Local: pass"),
        ("", "with e as (a, [b, *Local]): pass"),
        ("", "if (Local := e): pass"),
    ] {
        for raise in ["raise Local", "def g():\n        raise Local"] {
            let src = format!("{module}def f({args}):\n    {line}\n    {raise}\n");
            assert_eq!(called(Lang::Python, &src), "", "{args} {line} {raise}");
        }
    }
    for (body, calls) in [
        (
            "def f():\n    try: pass\n    except E as Local:\n        raise Local",
            "",
        ),
        ("def f():\n    raise Local\n    Local = e", ""),
        ("def f(mod):\n    raise mod.X", ""),
        ("def f():\n    from errs import Lazy\n    raise Lazy", ""),
        ("def f():\n    class Inner: pass\n    raise Inner", ""),
        // None of these binds the name in a function around the `raise`.
        ("raise Local", "Local"),
        ("class C:\n    def m(self):\n        raise Local", "Local"),
        ("def g(Local): pass\ndef f():\n    raise Local", "Local"),
        ("def f():\n    def g(Local): pass\n    raise Local", "Local"),
        (
            "def f():\n    class C:\n        Local = e\n    raise Local",
            "Local",
        ),
        (
            "def f():\n    e.Local = e[Local] = 1\n    raise Local",
            "Local",
        ),
        (
            "def f(a: Local, b=Local):\n    a = Local\n    raise Local",
            "Local",
        ),
        (
            "def f():\n    g = lambda Local, *a: a\n    raise Local",
            "Local",
        ),
        (
            "def f():\n    with e[Local] as a: pass\n    raise Local",
            "Local",
        ),
        ("def f():\n    raise Local()", "Local"),
    ] {
        let src = format!("{module}{body}\n");
        assert_eq!(called(Lang::Python, &src), calls, "{body}");
    }
    let src = "import mod\ndef f(): raise mod.X\n";
    let call = &read(Lang::Python, src, true).calls[0];
    assert!(call.receiver && !call.own);
    assert_eq!(call.qualifier.as_deref(), Some("mod"));
}

/// The engine takes the target of a comprehension and any walrus for bindings of each function
/// around them, and does not look at imports in a function.
#[test]
fn a_bare_raise_follows_the_scopes_of_python() {
    let module = "import mod\nfrom errs import E\nclass Local(Exception): pass\n";
    let mut wrong = Vec::new();
    for (body, calls) in [
        // The target of a comprehension is bound in it alone.
        ("[Local for Local in xs]\n    raise Local", "Local"),
        ("{Local for Local in xs}\n    raise Local", "Local"),
        ("{Local: 1 for Local in xs}\n    raise Local", "Local"),
        ("a = (Local for Local in xs)\n    raise Local", "Local"),
        (
            "[a for a, (Local, *E) in xs for mod in a]\n    raise Local\n    raise E\n    raise mod.X",
            "Local E X",
        ),
        // A walrus in one is bound in the function around it.
        ("[(Local := a) for a in xs]\n    raise Local", ""),
        ("[a for a in xs if (Local := a)]\n    raise Local", ""),
        (
            "[[(Local := b) for b in a] for a in xs]\n    raise Local",
            "",
        ),
        // One in a lambda is bound there, but for its defaults.
        ("a = lambda: (Local := e)\n    raise Local", "Local"),
        (
            "a = lambda: [(Local := b) for b in xs]\n    raise Local",
            "Local",
        ),
        (
            "a = lambda Local, E=1, *mod: 1\n    raise Local\n    raise E\n    raise mod.X",
            "Local E X",
        ),
        ("a = lambda b=(Local := e): b\n    raise Local", ""),
        (
            "a = lambda: lambda b=(Local := e): b\n    raise Local",
            "Local",
        ),
        // Defaults and decorators are outside the function they are of.
        ("def g(a=(Local := e)): pass\n    raise Local", ""),
        ("def g(a: T = (Local := e)): pass\n    raise Local", ""),
        ("def g(a=(Local := e)): raise E\n    raise Local", "E"),
        ("@dec[(Local := e)]\n    def g(): pass\n    raise Local", ""),
        ("def g(a=Local, *, b: Local = 1): raise Local", "Local"),
        (
            "def g(Local=(E := e)): raise Local\n    raise Local",
            "Local",
        ),
        // An import binds as an assignment does.
        ("import Local\n    raise Local", ""),
        ("import Local.sub\n    raise Local", ""),
        ("import sub.Local\n    raise Local", "Local"),
        ("import sub as Local\n    raise Local", ""),
        ("from errs import E\n    raise E", ""),
        ("from values import saved as E\n    raise E", ""),
        ("from values import E as saved\n    raise E", "E"),
        ("from values import (a, saved as E)\n    raise E", ""),
        ("raise E\n    if a:\n        from errs import E", ""),
        ("from values import saved as E\n    def g(): raise E", ""),
        ("def g(): from errs import E\n    raise E", "E"),
        ("import other as mod\n    raise mod.X", ""),
        ("import mod.sub\n    raise mod.X", ""),
        ("from pkg import mod\n    raise mod.X", ""),
    ] {
        let got = called(
            Lang::Python,
            &format!("{module}def f(e, xs):\n    {body}\n"),
        );
        if got != calls {
            wrong.push(format!("{body:?} gives {got:?}, not {calls:?}"));
        }
    }
    // Here the default is in no function.
    let src = format!("{module}def f(a=(Local := e)):\n    raise Local\n");
    if called(Lang::Python, &src) != "Local" {
        wrong.push(src);
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn many_bare_raises_are_read_in_time() {
    let raises = |what: &str| {
        let body = format!("    if x: raise {what}\n").repeat(10_000);
        format!("class E(Exception): pass\ndef f(x):\n{body}")
    };
    let time = |src: &str| {
        let start = Instant::now();
        assert_eq!(read(Lang::Python, src, true).calls.len(), 10_000);
        start.elapsed()
    };
    // Looking through the function once per `raise` takes minutes.
    let (bare, call) = (time(&raises("E")), time(&raises("E()")));
    assert!(
        bare < call * 5 + Duration::from_secs(1),
        "{bare:?} {call:?}"
    );
    let mixed = "    [E for E in x]\n    if x: raise E\n".repeat(10_000);
    time(&format!("class E(Exception): pass\ndef f(x):\n{mixed}"));
    // The same for as many functions, and for as many names.
    let functions = "def f(x):\n    raise E\n".repeat(10_000);
    time(&format!("class E(Exception): pass\n{functions}"));
    let names = |line: &str| -> String {
        let lines = (0..10_000).map(|i| line.replace('#', &i.to_string()));
        lines.collect()
    };
    let (imports, uses) = (names("import e#\n"), names("    if x: raise e#\n"));
    time(&format!("{imports}def f(x):\n{uses}"));
}

/// A line for every definition and call pattern of the queries in ripwire 0.7.3, with what it
/// finds there. Left out are its patterns for imports, routes, base classes
/// and trait implementations, and in Python those for `assert`
/// (a call of `assert`, which nothing can define), `x[k]`, `self.x = ..` (not in its map),
/// and the read of a property: by name alone it would be a call of everything with that name.
#[test]
fn the_patterns_of_the_engine() {
    type Rows = &'static [(&'static str, &'static str)];
    let table: &[(&[Lang], Rows)] = &[
        (
            &[Lang::Rust],
            &[
                ("struct S;", "cls:S"),
                ("enum E {}", "cls:E"),
                ("union U { a: u8 }", "cls:U"),
                ("type A = u8;", "cls:A"),
                ("impl S { fn m() {} }", "method:m"),
                ("fn f() {}", "fn:f"),
                ("trait T {}", "iface:T"),
                ("trait T { fn m(&self); }", "iface:T method:m"),
                ("extern \"C\" { fn f(); }", ""),
                ("mod m {}", "other:m"),
                ("macro_rules! m { () => {} }", "macro:m"),
                ("const A: u8 = 1;", "var:A"),
                ("impl S { const A: u8 = 1; }", "var:A"),
                ("static A: u8 = 1;", "var:A"),
                ("mod m { static A: u8 = 1; }", "var:A other:m"),
                ("fn f() { t() }", "fn:f >t"),
                ("fn f() { o.t() }", "fn:f >t"),
                ("fn f() { o::t() }", "fn:f >t"),
                ("fn f() { t::<u8>() }", "fn:f >t"),
                ("fn f() { o::t::<u8>() }", "fn:f >t"),
                ("fn f() { o.t::<u8>() }", "fn:f >t"),
                ("fn f() { t!() }", "fn:f >t"),
                ("fn f() { o::t!() }", "fn:f >t"),
            ],
        ),
        (
            &[Lang::Go],
            &[
                ("func f() {}", "fn:f"),
                ("func (c C) m() {}", "method:m"),
                ("type I interface{ m() }", "iface:I method:m"),
                ("type D string", "type:D"),
                ("type F func()", "functype:F"),
                ("type A = string", "alias:A"),
                ("type S struct{}", "struct:S"),
                ("var a = 1", "var:a"),
                ("var (\n\ta = 1\n\tb = 2\n)", "var:a var:b"),
                ("const c = 1", "var:c"),
                ("func f() { t() }", "fn:f >t"),
                ("func f() { (t)() }", "fn:f >t"),
                ("func f() { o.t() }", "fn:f >t"),
                ("func f() { (o.t)() }", "fn:f >t"),
            ],
        ),
        (
            &[Lang::Python],
            &[
                ("A = 1", "var:A"),
                ("a = 1", "var:a"),
                ("class C: pass", "cls:C"),
                ("def f(): pass", "fn:f"),
                ("class C:\n    a: int = 1", "cls:C var:a"),
                ("class C(Enum):\n    A = 1", "var:A cls:C"),
                ("class C:\n    a = 1", "cls:C"),
                ("class C:\n    a = lambda: 1", "cls:C fn:a"),
                ("if x:\n    A = 1", "var:A"),
                ("if x: pass\nelif y:\n    A = 1", "var:A"),
                ("if x: pass\nelse:\n    A = 1", "var:A"),
                ("try:\n    A = 1\nexcept E: pass", "var:A"),
                ("try: pass\nexcept E:\n    A = 1", "var:A"),
                ("try: pass\nexcept E: pass\nelse:\n    A = 1", "var:A"),
                ("try: pass\nfinally:\n    A = 1", "var:A"),
                ("A, B = 1, 2", "var:A var:B"),
                ("def f(): t()", "fn:f >t"),
                ("def f(): o.t()", "fn:f >t"),
                ("import t\ndef f(): raise t", "fn:f >t"),
                ("import o\ndef f(): raise o.t", "fn:f >t"),
                ("import t\ndef f(): raise t()", "fn:f >t"),
                ("def f(): raise t", "fn:f"),
                ("def f(): return o.t", "fn:f"),
                (
                    "class C:\n    def m(self):\n        self.x = 1",
                    "cls:C fn:m",
                ),
            ],
        ),
        (
            &[Lang::Js, Lang::Ts, Lang::Tsx],
            &[
                ("function f() {}", "fn:f"),
                ("function* f() {}", "fn:f"),
                ("class C {}", "cls:C"),
                ("class C { m() {} }", "cls:C method:m"),
                ("class C { #m() {} }", "method:#m cls:C"),
                ("class C { m = () => {} }", "cls:C method:m"),
                ("class C { #m = function () {} }", "method:#m cls:C"),
                ("const f = () => {}", "fn:f"),
                ("let f = function () {}", "fn:f"),
                ("const g = function* () {}", "fn:g"),
                ("let g = function* () {}", "fn:g"),
                ("const g = async function* () { t() }", "fn:g >t"),
                ("const G2 = function* () {}", "fn:G2"),
                ("export const GEN = function* () {}", "fn:GEN"),
                ("o = { f: () => {} }", "fn:f"),
                ("o = { f: function () {} }", "fn:f"),
                ("o = { g: function* () {} }", ""),
                ("class C { g = function* () {} }", "cls:C"),
                ("const MAX = 1", "var:MAX"),
                ("export const MAX = 1", "var:MAX"),
                (
                    "const Sub = Base.extend(\"Sub\", { m() {} })",
                    "cls:Sub method:m >extend",
                ),
                (
                    "var Sub = Base.extend(\"Sub\", { m() {} })",
                    "cls:Sub method:m >extend",
                ),
                (
                    "const Sub = Base.extend(\"Other\", { m() {} })",
                    "method:m >extend",
                ),
                (
                    "const Sub = Base.extend(\"Sub\\nOther\", { m() {} })",
                    "method:m >extend",
                ),
                (
                    "const Sub = Base.extend(\"Other\\nSub\", { m() {} })",
                    "method:m >extend",
                ),
                ("const both = merge.extend({}, Sub)", ">extend"),
                ("const Sub = Base.make(\"Sub\")", ">make"),
                ("const Sub = Base.extend(\"Sub\", { m: 1 })", ">extend"),
                ("function f() { t() }", "fn:f >t"),
                ("function f() { o.t() }", "fn:f >t"),
                ("class C { m() { this.#t() } }", "cls:C method:m >#t"),
                ("function f() { new t() }", "fn:f >t"),
                ("function f() { new o.t() }", "fn:f >t"),
            ],
        ),
        (
            &[Lang::Ts, Lang::Tsx],
            &[
                ("abstract class C {}", "cls:C"),
                ("interface I {}", "iface:I"),
                ("enum E { A }", "cls:E"),
                ("type A = string", "struct:A"),
                ("abstract class C { abstract m(): void }", "cls:C method:m"),
                ("const f = (() => {}) as F", "fn:f"),
                ("const f = (() => {}) satisfies F", "fn:f"),
                ("const g = (function* () {}) as F", "fn:g"),
                ("const g = (function* () {}) satisfies F", "fn:g"),
                ("var g = function* () {}", ""),
                ("function f(): void", "fn:f"),
                ("interface I { m(): void }", "iface:I method:m"),
                ("async function f() { await t<T>() }", "fn:f >t"),
                ("async function f() { await o.t<T>() }", "fn:f >t"),
                (
                    "class C { async m() { await this.#t<T>() } }",
                    "cls:C method:m >#t",
                ),
                ("function f() { !t<T>() }", "fn:f >t"),
                ("function f() { !o.t<T>() }", "fn:f >t"),
                ("class C { m() { !this.#t<T>() } }", "cls:C method:m >#t"),
                ("type A = typeof o.p.t()", "struct:A >t"),
                ("async function f() { !await t<T>() }", "fn:f >t"),
                ("async function f() { !await o.t<T>() }", "fn:f >t"),
                ("async function f() { await await t<T>() }", "fn:f >t"),
                ("async function f() { await await o.t<T>() }", "fn:f >t"),
            ],
        ),
        (
            &[Lang::Js, Lang::Tsx],
            &[
                ("function f() { return <T /> }", "fn:f >T"),
                ("function f() { return <o.T /> }", "fn:f >T"),
                ("function f() { return <T></T> }", "fn:f >T"),
                ("function f() { return <o.T></o.T> }", "fn:f >T"),
            ],
        ),
        (
            &[Lang::Js],
            &[
                ("(function f() {})", "fn:f"),
                ("(class C {})", "cls:C"),
                ("var f = () => {}", "fn:f"),
                ("var g = function* () {}", "fn:g"),
                ("exports.g = function* () {}", ""),
                ("module.exports.g = function* () {}", ""),
                ("module.exports = function* () {}", ""),
                ("C.prototype.g = function* () {}", ""),
                ("exports.f = () => {}", "fn:f"),
                ("module.exports.f = function () {}", "fn:f"),
                ("const t = module.exports = () => {}", "fn:exports"),
                ("module.exports = function g() {}", "fn:g"),
                ("other.exports = () => {}", ""),
                ("C.prototype.m = function () {}", "method:m"),
                ("var MAX = 1", "var:MAX"),
                ("export var MAX = 1", "var:MAX"),
                ("export var MAX = 1, MIN = () => {}", "var:MAX fn:MIN"),
                ("export var small = 1", ""),
                ("exports.f = function g() {}", "fn:g"),
            ],
        ),
    ];
    for (langs, rows) in table {
        for (lang, (src, wanted)) in langs.iter().flat_map(|l| rows.iter().map(move |r| (*l, r))) {
            let package = if lang == Lang::Go { "package p\n" } else { "" };
            let file = read(lang, &format!("{package}{src}\n"), true);
            let defs = file.defs.iter().map(|d| format!("{}:{}", d.kind, d.name));
            let calls = file.calls.iter().map(|c| format!(">{}", c.name));
            let mut found: Vec<String> = defs.chain(calls).collect();
            let mut wanted: Vec<&str> = wanted.split_whitespace().collect();
            found.sort();
            wanted.sort();
            assert_eq!(found, wanted, "{lang:?} {src}");
        }
    }
}
