//! Every definition and call of one fixture per language, against a checked-in list.
//!
//! The lists hold what ripwire 0.7.1 answers for the same file; where the two differ, the
//! fixture's list starts with a `#` line that says so. `BLESS=1 cargo test -p lean-code`
//! writes the lists again: read the diff before you commit it.

use std::fmt::Write;
use std::path::Path;
use std::time::{Duration, Instant};

use lean_code::{File, Lang};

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
        let inside = c.inside.map_or("-", |i| &file.defs[i].name);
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
        if std::env::var_os("BLESS").is_some() {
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
    assert!(read(Lang::Go, "", true).defs.is_empty());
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
        myself.k(); self.x.l(); self::n(); m!(myself.o(), self.x.p(), self::q(), r /* x */ ());
    }";
    let ts = "this . a(); this\n.b(); this?.c(); this.x.k(); notthis.l();";
    let python = "self . a()\ncls.b()\n(self\n.c())\nself.x.k()\nmyself.l()\n";
    for (lang, src, own) in [
        (Lang::Rust, rust, "abcdeghij"),
        (Lang::Ts, ts, "abc"),
        (Lang::Python, python, "abc"),
    ] {
        let calls = read(lang, src, true).calls;
        let names = |own| -> String {
            let some = calls.iter().filter(|c| c.receiver && c.own == own);
            some.map(|c| c.name.as_str()).collect()
        };
        assert_eq!(names(true), own);
        let other = if lang == Lang::Rust { "klnopq" } else { "kl" };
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
    // The parser itself is slower than linear on far deeper text: the deadline stops it.
    let start = Instant::now();
    let until = start + Duration::from_millis(200);
    assert!(lean_code::read(Lang::Ts, &nest(1_000_000), true, until).is_none());
    assert!(start.elapsed() < Duration::from_secs(10));
}
