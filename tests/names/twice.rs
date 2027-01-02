// Errors that rustc finds before those in errors.rs
// The same name twice
pub fn same<T, T>(t: T) {} //~ E0403
pub fn lives<'a, 'a>(t: &'a u8) {} //~ E0403
pub struct Two<A, B>(A, B);
impl<T> Two<T, T> { fn inner<T>(t: T) {} fn other<U>(u: U) {} } //~ E0403
pub fn params(a: u8, (b, c): (u8, u8), a: u8) {} //~ E0415
pub fn one_param((a, a): (u8, u8)) {} //~ E0415
pub fn patterns(x: (u8, u8), y: Result<u8, u8>) {
    let (a, a) = x; //~ E0416
    let (b, c) = x;
    let (b, _) = (c, b);
    match y { Ok(d) | Err(d) => {} }
    match x { (e, 1) | (1, e) => {} (f, f) => {} } //~ E0416
    let g = |h: u8, i: u8| h;
    let j = |k: u8, k: u8| 1; //~ E0415
}
macro_rules! both { ($a:ident) => { let (l, $a) = (1, 2); } }
pub fn from_macro() { both!(l); }

fn main() {}
