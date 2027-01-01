// Where macro calls can be, and what they can become there, for tests/names.sh. It only has to compile.
#![allow(unused, deprecated, redundant_semicolons, unused_unsafe, semicolon_in_expressions_from_macros)]
use std::fmt::Debug;
type Pair<A, B> = (A, B);

macro_rules! nothing { ($($t:tt)*) => {}; }
macro_rules! value { ($e:expr) => { $e }; }
macro_rules! two { ($a:ident, $b:ident) => { let $a = 1; let $b = 2; }; }
macro_rules! inner { ($($t:tt)*) => { nothing!($($t)*) }; }
macro_rules! leave { ($e:expr) => { return Err($e); }; }
macro_rules! statement { ($s:stmt) => { $s }; }
macro_rules! declare { ($n:ident) => { let $n = 0u32; }; }
macro_rules! ty { ($t:ty) => { Vec<$t> }; (& $t:ty) => { &'static $t }; }
macro_rules! pat { ($p:pat) => { Some($p) }; ($a:pat, $b:pat) => { $a | $b }; }
macro_rules! negative { ($l:literal) => { $l }; }
macro_rules! bound { ($t:path, $name:ident) => { impl<T: $t> $name for T {} }; }
macro_rules! abi { ($a:literal, $($i:item)*) => { extern $a { $($i)* } }; }
macro_rules! items { ($($n:ident)*) => { $(fn $n() -> usize { value!(stringify!($n).len()) })* }; }
macro_rules! new { ($t:path) => { <$t>::default() }; }
macro_rules! block { ($b:block) => { if true $b else { } }; }
macro_rules! ended { ($e:expr) => { $e; }; }
macro_rules! op { ($a:expr, $o:tt, $b:expr) => { $a $o $b }; }

trait Takes<A> {}
trait Empty {}
bound!(Takes<Vec<u8>>, Empty);
abi!("C", fn abs(x: i32) -> i32; pub fn labs(x: i64) -> i64;);
items!(first second);
struct Holder;
impl Holder { items!(third); nothing!(); const X: u8 = value!(1 + 2); }
trait Has { items! { fourth } nothing! {} }

fn statements(x: u8) -> Result<u8, u8> {
    nothing!();
    nothing! { a b }
    inner!(c);
    inner! { c };
    two!(a, b);
    two! { c, d }
    statement!(let e = a + b);
    statement!(declare!(f));
    if x > 3 { leave!(x); }
    if x > 2 { leave! { x } }
    match x { 1 => { nothing!(); } 2 => value! { () }, _ => value!({ () }) }
    value!(x).max(1);
    value! { x }.max(1);
    let g = value!(a) + value!(b) * value!(c + d);
    let h = -value!(a) as i64;
    println!("{g} {} {name:?}", h, name = value!(x));
    Ok(value!(x))
}

fn types(a: ty!(u8), b: ty!(&str), c: ty!(ty!(Pair<u8, Vec<u16>>))) -> ty!(u8) {
    let d: ty!(_) = a.clone();
    d.iter().map(|x| -> u8 { value!(*x) }).collect::<ty!(u8)>()
}

fn patterns(a: Option<i32>, text: &str) -> i32 {
    let pat!(b) = a else { return negative!(-7) };
    match a { pat!(negative!(-3)) => 1, pat!(pat!(1, 2)) => 2, pat!(5..=7) => 3, _ => 0 };
    match text { concat!("a", 1, true) => 1, stringify!(b) => 2, _ => negative!(3) }
}

fn expressions() -> Result<i32, std::num::ParseIntError> {
    let a = r#try!("1".parse::<i32>());
    let b = [value!(1); value!(2)];
    let c: String = new!(String);
    block!({ nothing!(); });
    let d = op!(a, <<, 2) + op!(a, |, 3);
    let g = ended!(5) + 1;
    let e = vec![1, 2, 3].iter().map(|x| matches!(x, 1 | 2 if *x > 0)).count();
    assert!(a == 1, "{}", e);
    assert_eq!(a, 1);
    let f = format!(concat!("{}", "{:?}"), a, b);
    unsafe { std::arch::asm!("nop"); }
    Ok(value!("2".parse())?)
}

// Needs more room than what the GPU first tries
type Deep = Option<Option<Option<Option<Option<Option<Option<Option<Option<Option<Option<Option<Option<Option<Option<Option<Option<Option<Option<Option<Option<Option<Option<Option<Option<Option<u8>>>>>>>>>>>>>>>>>>>>>>>>>>;
fn main() {}
