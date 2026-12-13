//! Read by tests/golden.rs, never compiled.
pub struct S { a: u8 }
struct Tuple(u8);
enum E { A, B(u8) }
union Un { a: u8 }
type Alias = u8;
trait Tr {
    fn required(&self);
    fn provided(&self) {}
    const TC: u8;
    type At;
}
impl Tr for S {
    fn required(&self) {}
    const TC: u8 = 1;
    type At = u8;
}
const C: u8 = 1;
static mut ST: u8 = 2;
const fn constant() {}
async fn later() {}
unsafe extern "C" fn foreign() {}
extern "C" {
    fn ext();
    static EXT: u8;
}
macro_rules! mac {
    () => {};
}
mod inline {
    fn in_mod() {}
    mod deep {
        fn in_deep() {}
    }
}
mod file;
fn outer() {
    fn nested() {}
    const LOCAL: u8 = 1;
    struct InFn;
    let closure = |x| x;
}
/// The line is the one of the item, not of its attributes.
#[test]
#[cfg(x)]
fn with_attributes() {}

fn a01() {}
fn a02() {}
fn a03() {}
fn a04() {}
fn a05() {}
fn a06() {}
fn a07() {}
fn a08() {}
fn a09() {}
fn a10() {}
fn a11() {}
fn a12() {}
fn a13() {}
fn a14() {}
struct A15(u8);
struct A16 { a: u8 }

fn u_plain() { a01(); }
fn u_method(x: X) { x.a02(); }
fn u_path() { m::a03(); }
fn u_trait_path() { <S as Tr>::a04(); }
fn u_turbofish() { a05::<u8>(); m::a05::<u8>(); }
fn u_turbofish_method(x: X) { x.a06::<u8>(); }
fn u_in_macro(x: X) { println!("{}", a07()); vec![x.a08(), m::a09()]; }
fn u_value() { run(a10); it.map(a10); }
fn u_closure() { let c = || a11(); }
fn u_parenthesised() { (a12)(); }
fn u_tuple() { A15(1); }
fn u_literal() { A16 { a: 1 }; }
fn u_macro() { mac!(); m::mac!(); }
const U_CONST: u8 = a13();
impl S {
    fn u_self(&self) { self.required(); Self::u_self(); self.x.a14(); }
}

#[cfg(not(any(unix, windows)))]
fn u_attribute() {}
fn u_turbofish_in_macro(x: X) {
    m!(a07::<u8>(), m::a09::<Vec<Vec<u8>>>(), x.a08::<(u8, u8)>());
    m!(Self::a09::<fn(u8) -> u8>(), a07::<T> /* note */ (), x < y > (1), Vec::<u8>::new());
}

fn m_nested(x: X) { assert_eq!(format!("{}", a07()), vec![a08()]); m! { mac!(a09()) } }
fn m_declares() { m! { #[cfg(a01())] fn made(a: u8) { a07() } struct Made(u8); fn other() {} } }
fn m_interpolates() { quote!(#f(1) $g(2)); m!(return a07(), &a08(), !a09()); }
fn m_words() { m! { for x in (1, 2) {} let f: Box<dyn Fn(u8)> = move (a07()); } }
fn m_patterns(v: V) {
    m!(match v {
        Some(a) | Ok(a) => a01(Some(1)),
        Tup { c: Some(d) } => {}
        Some(e) if a02(e) => { a03() }
        None => a04(),
    });
    m!(let Some(b) = a05(); if let Ok(c) = a06() { a07() }; for (i, Tup(j)) in a08() {});
    assert!(matches!(a09(), Some(Tup(_)) if a01()), "{}", a02());
}

// What a macro holds is read as code: an argument list, statements, `matches!` as a `match`.
fn r_code(x: X) {
    assert!(matches!(a01::<u8, u16>(), Pair(_)));
    matches! /* note */ (a02(), Pair(_) | Other(_) if a03(), );
    assert!(matches!(a04([1, 2], x), Pair(_, _)), "{}", a05());
    if cfg!(all(unix, not(test))) && m!(cfg!(any(unix)), all(x), not(x)) {}
    m!(|Pair(a), b| a06(a, b), (|Wrap(c): Wrap| c)(a07()), vec![a08(); 2]);
    m! { fn held(Wrap(a): Wrap) -> u8 { a09() } enum Held { Wrap(u8) } while let Wrap(_) = a01() {} }
}

// No code as a whole: names before brackets, and each bracket read on its own.
fn r_tokens(x: X) {
    json!({"a": a01(x), "b": [a02(), null], "c": {"d": x.a03(a04())}, "e": a05::<u8>()});
    quote! { impl #name { fn #made() { a06(); } } #(a07(#x);)* }
    select! { Wrap(m) = a08() => { a09(m) } _ = x.a10() => a11(), else => {} }
    m! { for Wrap(a) in a12() => a13(); on Wrap(_) => {} }
    m! { => enum Held { Wrap(u8) } struct Some(u8); fn held<T>(Wrap(a): Wrap) { a01() } a02() }
}
macro_rules! r_rules {
    ($(Wrap($x:expr)),*) => { $( a01($x); )* a02(); };
    (Wrap($x:expr) => $y:expr) => { match $x { Wrap(_) => a03($y) } };
}
enum FnItem { Fn(u8), FnMut(u8), FnOnce(u8) }
fn r_fn_item(f: &dyn Fn(u8)) { FnItem::Fn(1); m! { FnItem::FnMut(2) }; m! { => FnItem::FnOnce(3) } }
fn r_fn_types() { m! { => f: Box<dyn Fn(u8)>, g: impl for<'a> FnMut(&'a u8), h: &dyn std::ops::FnOnce(u8) } }
