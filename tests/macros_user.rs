// Uses macros of tests/macros_dep.rs, for tests/macros.sh. It only has to compile.
#![feature(decl_macro)]
#![allow(unused, ambiguous_glob_imports)]
use macros_dep::{made_one, old_pattern};
macro_rules! same_name { () => { 2 }; }
pub macro newer($x:expr, $($y:tt)*) { $x + newer_rules!($($y)*) }
macro newer_rules { () => { 1 }, ($x:expr) => { { let y = $x; y } } }
mod paths { macro_rules! inside { () => { 3 }; } pub(crate) use inside; pub mod deep { pub(crate) use super::inside; } }
mod included { include!("modules/included.rs"); }
mod own { macro_rules! made_two { () => { "own" }; } pub(crate) use made_two; }
fn main() {
    let a = macros_dep::outer!(1, 2 + 3);
    let b = (same_name!(), macros_dep::calls_same_name!(), ::macros_dep::same_name!());
    let c = old_pattern!(1 | 2).len();
    let d = (made_one!(), macros_dep::made_two!());
    let e = newer!(1, 2) + newer!(1,);
    let f = paths::inside!() + crate::paths::deep::inside!() + self::paths::inside!();
    let p = std::ptr::addr_of!(e);
    let g = included::A;
    assert!(a[0] == 2 && b == (2, 1, 1), "{c}");
    let v = std::vec![1; 2];
    macros_dep::check!(a[0] == 2);
    println!("{} {:?}", vec![1].len(), { macro_rules! within { () => { vec![2] }; } within!() });
    if a[1] == 0 { unreachable!("zero {}", std::concat!("a", 1)) }
    let h = (macros_dep::matches!(1), own::made_two!());
    macro_rules! again { () => { 1 }; }
    let i = again!();
    macro_rules! again { () => { 2 }; }
    let j = again!();
}
