// Types in signatures, as `gpurust-resolve` compares them with rustc's.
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
