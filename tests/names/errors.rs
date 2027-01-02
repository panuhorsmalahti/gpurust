// Each line with an error says which, and no others can have one.
#![feature(associated_const_underscore, negative_impls)]
use std::fmt::{self, Debug, Display};
use std::ops::{Add, Deref};

pub trait Shape { const SIDES: u32; const NAME: &'static str = ""; type Unit; fn area(&self, scale: u32) -> u32; fn new() -> Self where Self: Sized; fn twice(&self) -> u32 { self.area(2) } fn of<T>(t: T) {} }
pub struct Square(u32);
impl Shape for Square { const SIDES: u32 = 4; type Unit = u8; fn area(&self, scale: u32) -> u32 { self.0 * scale } fn new() -> Square { Square(1) } }
pub struct Few;
impl Shape for Few { //~ E0046
    const SIDES: u32 = 4;
    type Unit = u8;
    fn area(&self, scale: u32) -> u32 { scale }
}
pub struct Many;
impl Shape for Many {
    const SIDES: u32 = 4;
    const CORNERS: u32 = 4; //~ E0438
    type Unit = u8;
    type Other = u8; //~ E0437
    fn area(&self, scale: u32) -> u32 { scale }
    fn new() -> Many { Many }
    fn old() {} //~ E0407
}
pub struct Wrong;
impl Shape for Wrong {
    const SIDES: u32 = 4;
    type Unit = u8;
    fn area(&self) -> u32 { 1 } //~ E0050
    fn new(&self) -> Wrong { Wrong } //~ E0185
    fn twice() -> u32 { 1 } //~ E0186
    fn of<T, U>(t: T) {} //~ E0049
}
pub trait Kinds { const A: u32 = 1; type B; fn c() {} }
impl Kinds for u8 {
    type B = u8;
    fn A() {} //~ E0324
    const c: u32 = 1; //~ E0323
}

// Traits of other crates
impl Display for Few { fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { Ok(()) } }
impl Debug for Many {} //~ E0046
impl Iterator for Few { type Item = u8; fn next(&mut self) -> Option<u8> { None } fn size_hint(&self) -> (usize, Option<usize>) { (0, None) } }
impl Iterator for Many {
    type Item = u8;
    fn next(&mut self) -> Option<u8> { None }
    fn previous(&mut self) -> Option<u8> { None } //~ E0407
}

// Twice
impl Few {
    const _: () = ();
    const _: () = ();
    fn one() {}
    fn two() {}
    fn one() {} //~ E0592
}
impl Clone for Few {
    fn clone(&self) -> Few { Few }
    fn clone(&self) -> Few { Few } //~ E0201
}
pub struct Fields {
    a: u8,
    b: u8,
    a: u16, //~ E0124
}
pub enum Variants {
    A { a: u8, b: u8 },
    B {
        a: u8,
        a: u8, //~ E0124
    },
}

// Impls for what is not from this crate
pub trait Own<T> {}
impl<T> Own<T> for T {}
impl Display for Vec<u8> { fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { Ok(()) } } //~ E0117
impl From<Few> for Vec<u8> { fn from(f: Few) -> Vec<u8> { vec![] } }
impl Debug for Box<Few> { fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { Ok(()) } }
impl Add<Few> for u8 { type Output = u8; fn add(self, f: Few) -> u8 { self } }
impl<T> Add<T> for Box<T> { type Output = u8; fn add(self, t: T) -> u8 { 1 } } //~ E0210
impl<T> fmt::Binary for T { fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { Ok(()) } } //~ E0210
impl Vec<u8> { fn own() {} } //~ E0116
impl u8 { fn own() {} } //~ E0390
impl<T> T { fn all() {} } //~ E0118
impl dyn Own<u8> { fn own() {} }

// Parameters
pub struct Holds<T>(T);
impl<T> Holds<T> { fn a() {} }
impl<T, U> Holds<T> { fn b() {} } //~ E0207
impl<I, T> Own<u8> for Holds<I> where I: Iterator<Item = T> {}
impl<I: Iterator, T> Own<u16> for Holds<I> where T: Deref<Target = I> {} //~ E0207
impl<T> Own<u32> for <Holds<T> as Deref>::Target where Holds<T>: Deref {} //~ E0207

// How many arguments
pub struct Two<A, B = u8>(A, B);
pub type Short<A> = Two<A, A>;
pub fn fits(a: Two<u8>, b: Two<u8, u16>, c: Short<u8>, d: &dyn Iterator<Item = u8>, e: impl Own<u8> + Fn(u8) -> u8) {}
pub fn none(a: Two) {} //~ E0107
pub fn three(a: Two<u8, u8, u8>) {} //~ E0107
pub fn short(a: Short<u8, u8>) {} //~ E0107
pub fn bare(a: Vec) {} //~ E0107
pub fn bound<T: Own>(t: T) {} //~ E0107
pub fn iterates<T: Iterator<u8>>(t: T) {} //~ E0107
pub fn adds<T: Add>(t: T) {}

// Not used
pub struct Unused<T> { a: u8 } //~ E0392
pub struct Lived<'a, T>(T); //~ E0392
pub enum Chosen<T, U> { A(T), B } //~ E0392
pub struct Where<T>(u8) where T: Copy; //~ E0392
pub struct Through<T, I: Deref<Target = T>>(I::Target) where I: Own<T>;
pub struct Number<const N: usize>;
pub struct Marked<'a, T>(std::marker::PhantomData<&'a T>);

// Two impls for one type
pub trait Needs {}
impl Needs for u8 {}
pub trait Exact<T = u8> {}
impl<T> Exact<T> for Vec<T> {}
impl Exact<u8> for Vec<u8> {} //~ E0119
impl Exact<u16> for Vec<u8> {}
pub trait Every {}
impl<T: Needs> Every for T {}
impl Every for u8 {} //~ E0119
impl Every for u16 {}
impl Every for Square {}
pub trait Later {}
impl<T> Later for T where T: Iterator<Item = u8> {}
impl Later for Many {} //~ E0119
impl Later for Cloned {}
impl Later for Square {}
impl Later for Vec<u32> {} //~ E0119
pub struct Cloned;
impl Iterator for Cloned { type Item = u16; fn next(&mut self) -> Option<u16> { None } }
pub trait Pairs {}
impl<A: Needs> Pairs for (A, u8) {}
impl<B: Needs> Pairs for (u8, B) {} //~ E0119
pub trait Sides {}
impl<A: Needs> Sides for (A, u8) {}
impl<B: Needs> Sides for (u16, B) {}
impl Two<u8, u8> {
    fn here() {}
    fn twice() {} //~ E0592
}
impl Two<u8, u16> { fn here() {} }
impl<T> Two<u8, T> where T: Clone { fn twice() {} }
impl<T> !Send for Holds<T> {}
unsafe impl<T> Send for Holds<T> {} //~ E0751

fn main() {}
