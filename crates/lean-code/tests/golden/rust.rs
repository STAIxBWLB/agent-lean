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
