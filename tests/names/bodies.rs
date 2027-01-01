// What names in bodies stand for. tests/names.sh compares each of them with rustc.
#![feature(closure_lifetime_binder)]
#![allow(dead_code, unused, non_upper_case_globals, non_camel_case_types, non_local_definitions)]
use std::{str, u8};
const LIMIT: i32 = 3;
static COUNT: i32 = 4;
const fn three() -> i32 { 3 }
struct Unit;
struct Pair(i32, i32);
struct Named<T, const N: usize> { list: [T; N], next: Option<Box<Self>> }
enum Shape { Dot, Line(i32), Box { side: i32 } }
use Shape::{Dot, Line};
trait Area { const SIDES: i32; type Unit; fn area(&self) -> i32 { Self::SIDES * self.twice() } fn twice(&self) -> i32; fn none(unused: i32); }
impl Area for Pair { const SIDES: i32 = 4; type Unit = i32; fn twice(&self) -> i32 { let Self(a, b) = self; a + b + <Self as Area>::SIDES } fn none(a: i32) { Self(a, a); } }
impl<T: Copy, const N: usize> Named<T, N> {
    fn first(self: &Self) -> T { let k = N - N; self.list[k] }
    fn of<U>(list: [T; N], u: U) -> Self { fn inner<T>(t: T) -> T { let u: T = t; u } inner(u); Named { list, next: None } }
}
mod other { pub struct Unit; pub const LIMIT: i32 = 9; pub mod deep { pub fn up() -> i32 { super::LIMIT + self::own() + super::super::LIMIT } fn own() -> i32 { crate::other::LIMIT } } }

fn shadows(a: i32, (b, mut c): (i32, i32)) -> i32 {
    let a = a + b;
    let a = { let b = a; let a = b + c; a };
    { let c = a; }
    let d = |b: i32, c| -> i32 { let a = b + c; a };
    let e = |x| x + a;
    c += d(a, b) + e(c);
    let Some(f) = Some(a) else { let f = b; return f };
    for a in a..c { c = a; }
    for (LIMIT | _) in [LIMIT] {}
    f + a
}
fn patterns(s: Shape, t: Option<(i32, i32)>) -> i32 {
    let n = match s {
        Dot => LIMIT,
        Line(LIMIT) => 1,
        Line(x) | Shape::Box { side: x } if x > LIMIT => x,
        Line(ref three) => *three,
        Shape::Box { side } => side,
    };
    let m = match t { Some((n, 1)) | Some((1, n)) => n, Some((n, m)) if let Some(k) = Some(m) && k > n => k + m + n, whole @ Some((a, ..)) => a, None => n };
    match m { LIMIT => 0, other::LIMIT => 1, three => three }
}
fn chains(x: Option<Option<i32>>) -> i32 {
    if let Some(x) = x && let Some(y) = x && y > 1 { x.unwrap() + y } else if let Some(x) = x { let y = x; 0 } else { x.is_some() as i32 };
    while let Some(x) = x && let Some(x) = x { return x }
    x.map_or(0, |x| x.map_or(1, |x| x))
}
fn blocks() -> i32 {
    let value = 1;
    let r = {
        let before = value + LIMIT;
        const value: i32 = 2;
        const LIMIT: i32 = 5;
        struct Pair(i32);
        fn three() -> i32 { LIMIT }
        let p = Pair(value);
        let (value | _) = three();
        value + before
    };
    let Pair(a, b) = Pair(value, three());
    { use other::*; LIMIT; Unit; u8::MAX; deep::up(); }
    a + b + r
}
fn labels() {
    'a: loop {
        'b: for x in 0..3 { if x > 1 { break 'a } else { continue 'b } }
        'a: while true { break 'a }
        let v = 'c: { if true { break 'c 1 } 2 };
    }
}
fn types<T: Area<Unit = U>, U, const N: usize>(t: &T) -> <T as Area>::Unit where T::Unit: Default, [U; N]: Sized {
    type Alias<T> = Option<T>;
    let a: Alias<U> = Alias::<U>::None;
    let n = <[u8]>::len(&[const { 1 }; N]) + u8::MAX as usize + str::len("") + <u8>::MAX as usize;
    let f: fn(a: U, U) -> Named<U, N>;
    let g: Named<U, 3>;
    let h: [i32; LIMIT as usize];
    T::SIDES + <T>::SIDES + <T as Area>::SIDES;
    U::default()
}

// Variables and labels of macros are their own.
macro_rules! own { ($e:expr) => {{ let x = 10; x + $e }}; }
macro_rules! given { ($x:ident, $e:expr) => { let $x = $e; let y = $x; }; }
macro_rules! jump { ($l:lifetime) => { 'a: loop { if true { break $l } break 'a } }; }
macro_rules! nested { ($d:tt $x:ident) => { let $x = 1; macro_rules! again { ($d e:expr) => {{ let y = $x; let $x = y + $d e; $x + y }}; } }; }
macro_rules! maker { ($n:ident, $e:expr) => { macro_rules! $n { () => { $e }; } }; }
macro_rules! names { ($($a:ident)*) => { $( let $a = 1; let x = $a; )* }; }
macro_rules! two { ($d:tt $a:ident, $b:ident) => { macro_rules! both { ($d $a:ident, $d $b:ident) => { $d $a - $d $b }; } }; }
macro_rules! two_same { ($d:tt $a:ident) => { two!($d $a, a); }; }
two_same!($ a);
macro_rules! bodies { ($($n:ident $b:block)*) => { $( fn $n(x: i32) -> i32 $b )* }; }
bodies! { five { 5 } six { let x = 6; x } }
macro_rules! method { ($self:ident, $b:expr) => { fn get(&$self) -> i32 { $b } }; }
impl Unit { method!(self, { let s = self; s.six() }); fn six(&self) -> i32 { 6 } }
fn hygiene() -> i32 {
    let x = 1;
    let y = 2;
    let a = own!(x) + own!(own!(y));
    given!(x, x + y);
    macro_rules! outer { () => { x }; }
    let x = y;
    let b = outer!() + x;
    { let x = 7; outer!(); macro_rules! outer { () => { x }; } let x = 8; outer!(); }
    'a: loop { jump!('a); }
    nested!($ y);
    let c = again!(y) + again!(x);
    maker!(older, x); let x = 3; maker!(newer, x);
    older!() + newer!();
    names!(p q x);
    let [d, e] = [3, 4];
    a + b + c + x + both!(d, e)
}
// Lifetimes and bounds
struct Text<'a, 'b: 'a, T: ?Sized + 'a = str> { a: &'a T, b: &'b T, c: &'static str }
trait Reads<'a> { type Out<'b> where Self: 'b; fn read<'c>(&'c self, x: &'a u8) -> Self::Out<'c>; }
impl<'a, 'b, T: Clone> Reads<'a> for Text<'a, 'b, T> { type Out<'x> = &'x T where Self: 'x; fn read<'c>(&'c self, x: &'a u8) -> &'c T { let y: &'c T = self.a; y } }
fn binders<'a, T: for<'x> Fn(&'x u8) -> &'x u8 + Copy, U>(t: T, u: &'a U) -> impl Fn(&'a u8) + use<'a, T, U>
where for<'x> &'x U: Clone + PartialEq<&'x U>, U: std::fmt::Debug + for<'y> Reads<'y>, 'a: 'a, for<'z> T: Fn(&'z u8) -> &'z u8,
{
    let f: for<'x, 'y> fn(&'x u8, &'y u8) -> &'x u8 = |x, _| x;
    let d: &dyn for<'x> Fn(&'x u8) -> Option<&'x u8> = &|x| Some(x);
    let c = for<'x> |x: &'x u8| -> &'x u8 { x };
    let b: Box<dyn Iterator<Item = &'a u8> + Send + 'a>;
    fn inner<'a>(x: &'a u8) -> &'a u8 { x }
    |_| ()
}
macro_rules! traits { ($t:ty, $($l:lifetime)*) => { impl<$($l)*> Clone for Life<$($l)*> where $t: Copy { fn clone(&self) -> Self { loop {} } } }; }
struct Life<'a>(&'a u8);
traits!(u8, 'a);
fn main() { shadows(1, (2, 3)); hygiene(); }
