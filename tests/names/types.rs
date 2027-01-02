// Types in signatures, as `gpurust-resolve` compares them with rustc's.
#![feature(min_specialization)]
#![allow(dead_code, unused, bare_trait_objects, ambiguous_associated_items)]
use std::{collections::HashMap, fmt::{self, Debug, Display}, future::Future, io, ops::{Add, Deref, Fn}};

// Aliases with parameters and defaults, also those of other crates
type Pair<A, B = A> = (A, B);
type Nested<T> = Pair<Pair<T>, Vec<T>>;
type Result2<T, E = io::Error> = Result<T, E>;
struct Uses<T: ?Sized, const N: usize = 3, U = Option<Box<T>>> { a: Nested<u8>, b: Box<T>, c: [U; N], d: [u8; 4], e: HashMap<u8, io::Result<U>> }
struct Tuple<'a>(pub &'a mut Uses<str>, Uses<[u8], 0x1_0>, pub(crate) Uses<u8, { 5 }, *const u8>, Uses<u8, { 1 + 1 }>);
struct Signed<const A: i8, const B: bool, const C: char, const D: u64>;
fn constants<const N: usize>(a: Signed<-4, true, 'x', 7>, b: Signed<{ -4 }, false, '\n', 0xffff_ffff_ffff>, c: [u8; N], d: [u8; { N }], e: [u8; usize::MAX],
    f: Signed<0, true, '\u{1F_600}', 0b101>, g: Signed<{ -0x1 }, false, 'ä', 0o17>, h: Signed<1, { true }, '\x41', 1_0u64>, i: Signed<1, true, '\'', 9>, j: Signed<1, true, '€', 4294967295>) {}
enum Kinds<T> where T: Iterator { A(T::Item), B { x: <T as Iterator>::Item, y: Option<Box<Kinds<T>>> }, C }
union Both { a: u8, b: std::mem::ManuallyDrop<String> }

// Associated types: from bounds of bounds, with parameters, through `Self`
trait Base<T = Self> { type Out; type Kept<'a, X: ?Sized>: Iterator<Item = X> where Self: 'a, X: 'a + Sized; fn base(&self, t: T) -> Self::Out; }
trait Middle<A, B>: Base<(B, A)> + Display { fn middle(self: Box<Self>, x: Self::Out) -> Option<<Self as Base<(B, A)>>::Out>; }
trait Top: Middle<u8, [Self; 2]> + Sized { const TOP: Self::Out; fn top<I: Iterator>(self, i: I) -> (I::Item, Self::Out) where I::Item: Deref, <I::Item as Deref>::Target: Sized; }
fn through<T: Top, U>(t: T, a: T::Out, b: <U>::Out) -> T::Kept<'static, u8> where U: Base<u16> { loop {} }
fn sugar<F, R>(f: F, g: fn(u8, name: &str) -> F::Output, h: Box<dyn Fn(u8) -> R + Send>, i: &dyn FnOnce()) where F: FnOnce(u8) -> R {}

// A bound of one method is not one of others, and the trait of an impl is no bound.
trait Named { type Name; }
trait Other { type Name; }
trait Third { type Name; }
impl<S> Third for S where S: Named { type Name = S::Name; }
trait Method: Clone { fn method(&self) where Self: Other; }
trait Both2: Method + Named {}
fn both<T: Both2>(t: T::Name) {}
struct Wrap<T>(T);
impl<T> Wrap<T> { fn one(t: T) -> T::Name where T: Named { loop {} } fn two(t: T) -> T::Name where T: Other { loop {} } fn same(self: &Self, x: &mut Self) -> Self { loop {} } }
impl<T> Named for Wrap<T> where T: Other { type Name = T::Name; }
impl<T: Other> Other for &T { type Name = (T::Name, <T as Other>::Name); }
impl Other for u8 { type Name = Wrap<Self>; }
impl Base for i32 { type Out = u8; type Kept<'a, X: 'a> = std::vec::IntoIter<X>; fn base(&self, t: Self) -> Self::Out { 0 } }

// Objects: what is written, and what traits say
trait Gives<T>: Iterator<Item = Vec<T>> { }
trait Passes<T>: Gives<Option<T>> + Send {}
trait Renamed: Iterator<Item = <u8 as Other>::Name> {}
fn given(a: &dyn Renamed<Item = Wrap<u8>>, b: &dyn names_dep::Fixed<i8>, c: &dyn names_dep::Fixed<i8, Item = (i8, u16)>, d: names_dep::Shown, e: names_dep::Shown<'_, [u8; 2], 7>) {}
fn objects(a: &dyn Gives<u8>, b: Box<dyn Passes<u8> + Sync>, c: &dyn Iterator<Item = u8>, d: &mut (dyn DoubleEndedIterator<Item = Pair<u8>> + 'static), e: Box<dyn Debug>) {}
impl dyn Gives<u8> { fn of(&self) -> &Self { self } }
impl Named for dyn Display + Send { type Name = Box<Self>; }

// `impl Trait`, where those inside of others come first
fn made<T>(a: impl Iterator<Item = impl Into<T>>, b: (impl Debug, T), c: &impl Fn(u8) -> u8) -> Result2<impl Debug, String> { Ok(0) }
async fn waits(x: &str) -> u8 { 0 }
trait Returns { fn give(&self, x: impl Debug) -> impl Iterator<Item = u8>; }
impl Returns for u8 { fn give(&self, x: impl Debug) -> impl Iterator<Item = u8> { 0..1u8 } }

// Conditions
trait Needs<T: ?Sized>: Sized where T: Debug, Self::Out: Clone + Into<Box<T>> { type Out: PartialEq<Self::Out> + IntoIterator<Item = Self>; type More<A: Copy>: From<A> + ?Sized where A: Add<Output = Self::Out>; }
fn inner<T: Iterator<Item: std::clone::Clone + Iterator<Item: Debug + Deref<Target = u8>>>, U>(t: T) where U: Base<Out: for<'a> Add<&'a U, Output: Debug>> {}
fn outer<T, F>(f: F) -> impl Iterator<Item: Debug> + Clone where for<'a> &'a T: Add<&'a T, Output = T>, F: Fn(&T, Pair<u8>) -> Option<T>, Vec<T>: Into<[T; 3]>, [F]: ToOwned, for<'a> fn(&'a T): Copy { vec![0].into_iter() }
fn middle<T: Middle<u8, i8, Out = u16>, G: for<'a> Base<Kept<'a, u8> = std::vec::IntoIter<u8>>>(x: impl Base<Out = impl Copy> + Top<Out = u8>) where T: Sized, G: FnOnce() {}
impl<T, U: Base<T>> Base<(T,)> for Vec<U> where Self: Clone, U::Out: Default { type Out = (); type Kept<'a, X: 'a> = std::vec::IntoIter<X> where Self: 'a; fn base(&self, t: (T,)) {} }

// Functions
unsafe extern "C" { fn outside(x: *const u8, ...) -> !; safe fn harmless(); static VALUE: u32; }
extern "C" fn called(f: extern "system" fn(u8), g: unsafe extern "C" fn(*mut u8, ...) -> i32) {}
unsafe fn not_safe(f: for<'a> unsafe fn(&'a u8) -> &'a u8) {}
const LIST: &[(&str, fn() -> Pair<u8>)] = &[];
static TEXT: &'static [[u8; 2]] = &[];

// Types that macros write
macro_rules! made { ($t:ty) => { Vec<$t> }; }
trait Generic<T> {}
struct Generic2<T>(T);
macro_rules! traits { ($p:path) => { impl $p for u8 {} }; }
traits!(Generic<Pair<u8>>);
macro_rules! fields { ($name:ident, $t:ty, $p:path, $n:expr) => { struct $name { a: $t, b: &'static $t, c: [$t; $n], d: Option<$p>, e: made!($t) } } }
fields!(Made, (u8, Box<dyn Debug + Send>), Generic2<u8>, 2);
fn main() { struct Inside<T>(T); impl<T> Inside<T> { fn inner(self) -> Pair<T, Self> { loop {} } } }

// Which types have which traits. Every type in a signature is checked for many of them.
mod solving {
    use std::{cell::*, collections::*, fmt, marker::*, ops::*, pin::Pin, rc::Rc, sync::*};
    #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
    pub struct All<T>(T);
    /// Documentation in between
    #[derive(Clone, std::fmt::Debug)]
    #[allow(dead_code)]
    #[derive(PartialEq)]
    pub enum Tree<T, I: Iterator> { Leaf(T), Next(Option<I::Item>), Both(Box<Tree<T, I>>, Vec<Self>) }
    #[derive(Copy, Clone)]
    pub struct Sizes<const N: usize, T: ?Sized>(PhantomData<T>, [u8; N]);
    pub struct Tail<T: ?Sized> { _a: u8, _b: T }
    pub struct Node { _next: Option<Box<Node>>, _up: *const Node }
    pub struct Safe(#[allow(dead_code)] *const u8);
    unsafe impl Send for Safe {}
    unsafe impl<T: Sync> Sync for Mine<T> where Vec<T>: Clone {}
    pub struct Mine<T>(Cell<T>);
    pub struct Stays(#[allow(dead_code)] PhantomPinned);
    macro_rules! made { ($(#[$a:meta])* $n:ident) => { $(#[$a])* pub struct $n(u8); } }
    made! { #[derive(Clone)] #[derive(Debug)] Made }
    impl<T: fmt::Debug> fmt::Display for Tail<T> where T: Clone { fn fmt(&self, _: &mut fmt::Formatter) -> fmt::Result { Ok(()) } }
    impl<T: Deref> Deref for Mine<T> where T::Target: Sized { type Target = T::Target; fn deref(&self) -> &T::Target { loop {} } }
    impl<T, U> Iterator for Tree<T, U> where U: Iterator<Item = T>, T: IntoIterator { type Item = (T::Item, <U as IntoIterator>::IntoIter); fn next(&mut self) -> Option<Self::Item> { None } }
    impl<T> From<All<T>> for Made { fn from(_: All<T>) -> Made { Made(0) } }
    pub trait Needs: Iterator<Item: Copy> + Clone { type Out: ?Sized + fmt::Debug; type Sure: Default + Into<Self::Out> where Self::Out: Sized; fn a(&self, _: &Self::Out, _: Self::Item, _: Vec<Self>) where Self: Sized {} }
    pub trait Plain { fn plain(&self) {} }
    pub trait Value { fn by_value(self); }
    pub struct Special<T>(Vec<T>);
    impl<T> Default for Special<T> { default fn default() -> Self { Special(vec![]) } }
    impl Default for Special<u8> { fn default() -> Self { Special(vec![1]) } }
    pub fn special(_: Special<u8>, _: Special<u16>, _: Tree<u8, std::iter::Empty<Safe>>) {}
    pub fn derived(_: All<u8>, _: All<String>, _: All<f32>, _: Tree<u8, std::vec::IntoIter<u8>>, _: Tree<[u8; 2], std::vec::IntoIter<[u8; 2]>>, _: Made, _: Sizes<3, str>) {}
    pub fn params<T, U: ?Sized, V: Copy + Ord, I: Iterator<Item = V>>(_: T, _: &U, _: V, _: I, _: I::Item, _: Box<U>, _: All<V>, _: Tree<T, I>, _: *const T, _: *const U, _: Sizes<1, U>) {}
    pub fn assoc<N: Needs, M>(_: N::Out, _: &N::Sure, _: <N as Iterator>::Item, _: M::Kept<'static>) where N::Out: Sized + Clone, M: Gives<Kept<'static> = u8> {}
    pub trait Gives { type Kept<'a>: Clone; }
    pub fn automatic(_: Node, _: Safe, _: Mine<u8>, _: Mine<Rc<u8>>, _: Stays, _: Pin<Box<Stays>>, _: Arc<Mutex<Cell<u8>>>, _: MutexGuard<'_, u8>, _: &RefCell<u8>, _: Mine<&&u8>, _: Mine<Rc<String>>) {}
    pub fn objects(_: &dyn Plain, _: Box<dyn fmt::Debug + Send>, _: Box<dyn Iterator<Item = u8> + Sync>, _: Rc<dyn Fn(u8) -> u8>, _: &mut dyn DoubleEndedIterator<Item = String>, _: Box<dyn std::error::Error + Send + Sync>) {}
    pub fn others(_: (), _: (u8, String), _: &(u8, [u8]), _: fn(u8) -> Rc<u8>, _: unsafe extern "C" fn(), _: !, _: [String; 4], _: &[Rc<u8>], _: BTreeMap<String, Vec<Option<u8>>>, _: HashMap<u8, Rc<str>>, _: &mut str, _: &Tail<[u8]>, _: Tail<u8>) {}
    pub fn bounds<T>(_: Tail<T>, _: Vec<T>, _: &T) where Tail<T>: Copy, for<'a> &'a T: IntoIterator<Item = &'a u8>, Vec<T>: Into<String> {}
}

// What is known of types behind `impl Trait` and `async fn`
mod opaque {
    use std::{fmt::{Debug, Display}, future::Future, ops::Deref};
    pub fn one() -> impl Iterator<Item = u8> + Clone { 0..3 }
    pub fn nested<T: Clone>(t: T) -> Option<impl Iterator<Item = impl Debug + Copy> + use<T>> { let _ = t; Some([1, 2].into_iter()) }
    pub fn both<T: Ord, U>(t: T, _: U) -> (impl Into<String>, impl Deref<Target = T>) { ("", Box::new(t)) }
    pub fn unsized_() -> Box<impl Display + ?Sized> { let b: Box<str> = "".into(); b }
    pub async fn later<T: Debug>(t: T, _: impl Copy) -> Vec<T> { vec![t] }
    pub async fn nothing() {}
    pub struct Holds<T>(T);
    impl<T: Clone> Holds<T> {
        pub fn all<'a>(&'a self) -> impl DoubleEndedIterator<Item = &'a T> + 'a { std::iter::once(&self.0) }
        pub async fn wait(&self, _: u8) -> Result<T, String> { Ok(self.0.clone()) }
        pub fn future(self) -> impl Future<Output = Option<T>> + Send where T: Send { async move { Some(self.0) } }
    }
    pub fn item_clone() -> std::iter::Peekable<impl Iterator<Item: Clone> + Clone> { [1u8].into_iter().peekable() }
    // A cycle with an ordinary trait in it is not allowed, even if it starts at an automatic one.
    pub struct Auto<T>(*const T);
    pub struct Ordinary<T>(T);
    unsafe impl<T> Send for Auto<T> where Ordinary<T>: Clone {}
    impl<T> Clone for Ordinary<T> where Auto<T>: Send { fn clone(&self) -> Self { loop {} } }
    pub fn cycle(_: Auto<u8>, _: Ordinary<u8>, _: (Auto<u8>, Ordinary<u8>)) {}
}
// Constants in types are evaluated, except for `SAME` and the eight in `later`.
mod values {
    use names_dep::WIDTH;
    pub const A: usize = 4;
    const B: usize = 2 * A + 1;
    const C: usize = (B - 1) / 2 << 3;
    const D: u32 = 7;
    const MINUS: i32 = 3 - 5;
    const BIG: u64 = 1 << 40;
    const SAME: usize = { const B: usize = 100; B + A };
    mod inner { pub const E: usize = { super::B % 4 }; }
    pub struct Arrays { a: [u8; A], b: [[u8; B]; 2 + 1], c: [u8; C], d: [u8; D as usize], e: [u8; inner::E | 8], f: [u8; 1 + 2 * 3], g: [u8; (1 + 2) * 3], h: [u8; 0xFF & 0x1F ^ 1], i: [u8; SAME] }
    pub struct Sizes { a: [u8; size_of::<u32>() + 1], b: [u8; std::mem::size_of::<std::ffi::c_int>()] }
    pub struct Foreign { a: [u8; WIDTH], b: [u8; names_dep::WIDTH * 2], c: [u8; names_dep::NARROW as usize] }
    pub struct Order { a: [u8; 100 - 10 - 1], b: [u8; 100 / 10 / 2], c: [u8; 1 << 2 + 1], d: [u8; 64 >> 2 >> 1], e: [u8; 7 & 3 | 8 ^ 1], f: [u8; 17 % 7 * 2], g: [u8; 0b101 + 0o17 + 1_0usize], h: [u8; (BIG >> 39) as usize], i: [u8; true as usize] }
    pub struct Number<const X: usize, const Y: i32 = { -3 }>;
    pub fn arguments(_: Number<A>, _: Number<{ B + 1 }, -2>, _: Number<{ WIDTH }, { MINUS }>, _: Number<{ A - 4 }, { 2 + -5 }>) {}
    impl Number<{ A * A }, 0> { fn own(&self) -> [u8; A * A] { [0; A * 4] } }
    pub fn bodies<const Z: usize>() -> [u8; Z] {
        let (a, b) = ([0u8; B], [1u16; 3 * A]);
        let c: Number<{ A * 2 }, 5> = Number;
        let d: [u8; C] = [0; WIDTH * 2];
        let e = [a, a];
        let f = Number::<{ A + 1 }, 1>;
        for x in b {}
        [0u8; Z]
    }
}
mod later {
    const fn twice(x: usize) -> usize { x * 2 }
    trait Size { const SIZE: usize; }
    impl Size for u8 { const SIZE: usize = 3; }
    pub struct Later { a: [u8; align_of::<u32>()], b: [u8; twice(4)], c: [u8; <u8 as Size>::SIZE], d: [u8; usize::BITS as usize], e: [u8; !0 & 7], f: [u8; 300usize as u8 as usize], g: [u8; if true { 1 } else { 2 }],
        h: [u8; "four".len()] }
}
