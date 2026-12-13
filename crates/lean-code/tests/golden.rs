//! Every definition and call of one fixture per language, against a checked-in list.
//!
//! The lists hold what ripwire 0.7.1 answers for the same file; where the two differ, the
//! fixture's list starts with a `#` line that says so. `BLESS=1 cargo test -p lean-code`
//! writes the lists again: read the diff before you commit it.

use std::fmt::Write;
use std::path::Path;
use std::time::{Duration, Instant};

use lean_code::{FILE_SCOPE, File, Lang};

fn read(lang: Lang, src: &str, with_calls: bool) -> File {
    let until = Instant::now() + Duration::from_secs(60);
    lean_code::read(lang, src, with_calls, until).expect("read in time")
}

fn listing(lang: Lang, src: &str) -> String {
    let file = read(lang, src, true);
    let mut out = String::new();
    for d in &file.defs {
        writeln!(out, "def {}-{} {} {}", d.line, d.end_line, d.kind, d.name).unwrap();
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
            continue;
        }
        assert_eq!(old, format!("{notes}{got}"), "{name}");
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
        ("b.go", Lang::Go),
    ] {
        assert_eq!(Lang::of(path), Some(lang), "{path}");
    }
    for path in ["rs", "Makefile", "a.sh", "a.rs/b", "a.RS", "a."] {
        assert_eq!(Lang::of(path), None, "{path}");
    }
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
    assert!(lean_code::read(Lang::Ts, &nest(1_000_000), true, until).is_none());
    assert!(start.elapsed() < Duration::from_secs(10));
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
        ("C.int", true),
        ("p.T, int", true),
        ("[]p.T", true),
        ("map[string]p.T", true),
        ("/* x */ p.T", true),
        ("/* x */ k.id", false),
        ("0", false),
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
    assert!(end.is_none());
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
