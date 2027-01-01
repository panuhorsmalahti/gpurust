// Macros that are hard to match or to write, for tests/macros.sh. It only has to compile.
#![allow(unused, clippy::all)]

macro_rules! list { ($($x:expr),* $(,)?) => { [$($x * 2),*] }; }
macro_rules! nested { ($($name:ident { $($key:ident : $value:expr),* })*) => { $(mod $name { $(pub const $key: u32 = $value;)* })* }; }
macro_rules! together { ($($a:ident)*; $($b:expr),*) => { $(let $a = $b;)* }; }
macro_rules! twice { ($($a:ident),*; $($t:ty),*) => { $(struct $a($t);)* }; }
macro_rules! outer { ($p:path, $($x:expr),+) => { ($($p($x)),+) }; }
macro_rules! rules {
    (@sum) => { 0 };
    (@sum $x:tt $($rest:tt)*) => { $x + rules!(@sum $($rest)*) };
    (=> $x:expr) => { $x };
    (= > $x:expr) => { $x - 1 };
    ($x:ident = $y:literal) => { $y };
    ($x:ident == $y:literal) => { $y + 1 };
    (- $x:literal) => { $x };
    ($l:lifetime $b:block) => { $l: loop { $b; break $l } };
    ($x:expr; $y:expr) => { $x + $y };
}
macro_rules! items { ($($(#[$m:meta])* $v:vis fn $n:ident($($a:ident: $t:ty),*) $(-> $r:ty)? $b:block)*) => { $($(#[$m])* $v fn $n($($a: $t),*) $(-> $r)? $b)* }; }
macro_rules! one_item { ($i:item) => { $i }; ($i:item $($rest:tt)+) => { $i one_item!{$($rest)+} }; }
macro_rules! patterns { ($e:expr, $($p:pat => $v:expr),+ $(,)?) => { match $e { $($p => $v,)+ } }; }
macro_rules! no_or { ($e:expr, $($p:pat_param)|+) => { match $e { $($p)|+ => true, _ => false } }; }
macro_rules! statements { ($($s:stmt;)*) => { $($s;)* }; }
macro_rules! optional { ($(a $x:ident)? $(b)?) => { [$(stringify!($x))?] as [&str; 0 $(+ stringify!($x).len())?] }; }
macro_rules! plus { ($($x:ident)++ end) => { 0 $(+ $x)+ }; }
macro_rules! arrows { ($($x:expr =>)* @) => { [$($x),*] }; }
macro_rules! make { ($name:ident $d:tt) => { macro_rules! $name { ($d($d x:tt)*) => { [$d($d x),*] }; } }; }
macro_rules! dollar { ($) => { 1 }; ($($t:tt)*) => { 2 }; }
macro_rules! bits { ($($(#[$m:meta])* $n:ident = $v:expr;)*) => { $($(#[$m])* const $n: u32 = $v;)* }; }

macro_rules! choose {
    (: : $x:tt) => { 1 };
    (:: $x:tt) => { 2 };
    (one $($x:literal)+) => { [$($x),+] };
    (one) => { 3 };
    (two $($x:literal)?) => { 4 };
    (two $x:literal $y:literal) => { 5 };
    (or $p:pat) => { matches!(1, $p) };
    (
        /// rustc ignores this.
        docs
    ) => { 6 };
}

// What variables stand for is passed on, as one thing.
macro_rules! pass { ($e:expr, $t:ty, $p:path, $b:block, $l:literal, $i:ident, $q:pat) => { pass_on!($e, $t, $p, $b, $l, $i, $q) }; }
macro_rules! pass_on {
    ($e:literal, $($rest:tt)*) => { 1 };
    ($e:expr, $t:ty, $p:path, $b:block, $l:literal, $i:ident, $q:pat) => {{
        let $i: $t = $e * 2;
        let x = <$t as $p>::clone(&$i);
        match x { $q => $b, _ if x == $l => 2, _ => 3 }
    }};
}
macro_rules! bound { ($t:ty) => { bound!(impl $t); }; (impl $t:ty) => { type Bound = $t; }; }
macro_rules! labels { ($l:lifetime $($b:block)?) => { 1 }; ($($l:lifetime)+) => { 2 }; }
macro_rules! many { ($($l:lifetime)* $($b:block)*) => { 1 }; }
macro_rules! as_path { ($t:ty) => { as_path!(@ $t) }; (@ $p:path) => { <$p>::MAX }; }
macro_rules! scoped { () => { 1 }; }
macro_rules! whole { ($($i:item)*) => { $($i)* }; }
macro_rules! shown { ($v:vis $s:ident) => { whole! { $v struct $s; $v const N: u8 = 1; } }; }
macro_rules! define { ($n:ident) => { macro_rules! $n { ($x:expr) => { $crate::inner!($x + 1) }; } }; }
#[macro_export] macro_rules! inner { ($x:expr) => { $x }; }
define!(made);
bound! { u8 }
mod shown { shown!(pub(crate) A); }
#[macro_use] mod used { macro_rules! from_used { () => { 1 }; } macro_rules! hidden { () => { 1 }; } macro_rules! hidden { () => { 2 }; } }

nested! { one { A: 1, B: { 2 } } two {} three { C: 1 << 3 } }
twice! { S1, S2; u8, Vec<u8> }
items! {
    /// Documentation with "quotes" and #"marks"#
    #[inline] pub fn f(a: u8, b: Vec<Vec<u8>>) -> u8 { a }
    /** More */ pub(crate) fn g() {}
    pub(in crate) fn h(x: fn(u8) -> u8) -> impl Fn() -> u8 { move || x(1) }
}
one_item! { struct T<A: Fn() -> u8>(A) where A: Clone; }
one_item! { #[derive(Clone)] enum U { A } const X: u8 = 1; impl U { fn f(&self) {} } use std::fmt; }
bits! { /// first
    FIRST = 1; /// second
    /// line
    #[allow(dead_code)] SECOND = FIRST | 2; }
make!(tokens $);

fn main() {
    let a = list![1 + 1, if true { 2 } else { 3 }, [1, 2][0],];
    let b = list![1];
    together! { x y z; 1, "a,b", |p: u8, q: u8| p + q }
    let c = outer!(std::option::Option::<u8>::Some, 1, 2 << 1);
    let d = rules!(@sum 1 2 3) + rules!(=> 1) + rules!(x = 1) + rules!(x == 2) + rules!(- 1) + rules!(1 + 1; 2 as u8 as i32);
    rules!('a { let x = 1; });
    let e = patterns!(5u8, 0 | 1 => "low", 2..=4 => "middle", _ => "high",);
    let f = no_or!(Some(1), None | Some(2) | Some(_));
    statements! { let a = 1; drop(a + 1); fn inner() {}; if a == 1 {}; }
    let g: [&str; 1] = optional!(a x b);
    let (p, q) = (1, 2);
    let h = plus!(p q p + end);
    let i = arrows!(1 => 2 + 3 => p => @);
    let j = tokens!(1 2 3);
    let k = dollar!(a >>= b..=c :: d ... <- e);
    let m = (choose!(:: a), choose!(: : a), choose!(one), choose!(one 1 2), choose!(two), choose!(two 1 2), choose!(or | 1 | 2), choose!(docs));
    let n = (pass!(1 + 2, u8, Clone, { 1 }, 7, y, 0 | 1), pass!(1, u8, Clone, { 1 }, 7, y, 0 | 1), labels!('a), labels!('a {}), made!(2), from_used!(), hidden!());
    let o = (many!('a 'b {} {}), as_path!(u8));
    { macro_rules! scoped { () => { 2 }; } scoped!(); }
    scoped!();
    { macro_rules! from_used { () => { 3 }; } from_used!(); }
    println!("{a:?} {} {:?}", b[0], vec![c; 2]);
    assert!(d > 1, "{d}");
    assert_eq!(e, "high");
    let l = matches!(Some(1), Some(x) if x > 0);
    write!(String::new(), "{}", 1).unwrap();
    thread_local! { static A: u8 = const { 1 }; static B: Vec<u8> = Vec::new(); }
}
use std::fmt::Write;
