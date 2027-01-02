// The types of expressions and patterns. Only the 97 in `mod open` can be left open, see tests/names.sh.
#![allow(unused, dead_code, clippy::all)]
#![feature(never_type, gen_blocks)]
use std::collections::BTreeMap;
use std::ops::{Add, AddAssign, Deref, Index, Mul, Neg, Not, Range, RangeInclusive, Shl};

pub struct Point<T> { pub x: T, pub y: T }
pub struct Pair<A, B = u8>(pub A, pub B);
pub struct Unit;
pub enum Shape<T> { Circle(T), Square { side: T, name: &'static str }, Nothing }
pub union Bits { int: u32, float: f32 }
pub trait Make { type Made; const SIZE: usize; fn make(&self) -> Self::Made; }
pub struct Wrap<T>(T);
impl<T> Deref for Wrap<T> { type Target = T; fn deref(&self) -> &T { &self.0 } }
impl<T: Add<Output = T>> Add for Point<T> { type Output = Point<T>; fn add(self, o: Self) -> Self { Point { x: self.x + o.x, y: self.y + o.y } } }
impl Mul<u8> for Point<u16> { type Output = Pair<u16>; fn mul(self, o: u8) -> Pair<u16> { Pair(self.x, o) } }
impl Mul<Unit> for Point<u16> { type Output = Unit; fn mul(self, _: Unit) -> Unit { Unit } }
impl<T: Neg> Neg for Wrap<T> { type Output = Wrap<T::Output>; fn neg(self) -> Self::Output { Wrap(-self.0) } }
impl Not for Unit { type Output = &'static str; fn not(self) -> &'static str { "no" } }
impl AddAssign<u8> for Unit { fn add_assign(&mut self, _: u8) {} }
impl Index<&str> for Unit { type Output = [u16]; fn index(&self, _: &str) -> &[u16] { &[1, 2] } }

const LIMIT: u64 = 1 << 40;
const NAME: &str = "name";
const MASKS: [u8; 3] = [1, 0x0F, b'a'];
static TABLE: &[(char, i8)] = &[('a', -1), ('b', 2)];
static FUNCTIONS: [fn(u8) -> u16; 2] = [widen, widen];

fn widen(x: u8) -> u16 { x as u16 }
fn same<T>(x: T) -> T { x }
fn first<A, B>(a: A, _: B) -> A { a }
fn none<T>() -> Option<T> { None }
fn fails(x: u8) -> Result<u32, String> { if x == 0 { return Err(loop {}); } Ok(x as u32) }
fn stops() -> ! { loop {} }

fn literals() {
    let a = 1;
    let b = 1.5;
    let c = 2u8;
    let d = 0xFFusize;
    let e = 1e3f32;
    let f: u16 = 7;
    let g = 'x';
    let h = b'x';
    let i = "text";
    let j = true;
    let k: f32 = 1.0;
    let l = 0b11;
    let m = l + c;
    let n = 1_000_i64;
    let o = (1, 2.0, "x", ());
    let p: (u8, f32) = (1, 2.0);
    let q = -1;
    let r: i8 = -q;
    let s = 0x1f32;
    let t = b'a' as char;
}

fn later() {
    // What they are is only known at the end.
    let a = 1;
    let b = a;
    let c: u64 = b;
    let d = none();
    let e: Option<i16> = d;
    let f = [1, 2, 3];
    let g: &[u8] = &f;
    let h = Point { x: 1, y: 2 };
    let i: Point<u32> = h;
    let j;
    j = 5u8;
    let k = same(3);
    first(k, 1u8) == 3i64;
}

fn operators(p: Point<u16>, q: Point<u16>, r: Point<u16>, w: Wrap<i8>, x: &u32, y: &mut f64) {
    let a = p + q;
    let b = a * 1;
    let c = r * Unit;
    let d = -w;
    let e = !Unit;
    let f = x + 1;
    let g = *x << 2;
    let h = 1 + x;
    let i = *y * 2.0 - 1.0;
    let j = f == g && !(i < 3.0) || h != 7;
    let k = !f & 0xFF | g ^ h;
    let l = 1u64 << 3u8;
    let m = l % 7;
    *y += 1.0;
    *y -= *x as f64;
    let mut n = Unit;
    n += 1;
    let mut o = 5;
    o <<= 1u8;
    o |= k;
    let s = 'a' < 'b';
    let t = "a" == NAME;
    let u = (1, 'a') == (2u8, 'b');
}

fn references(v: &mut Point<u8>, w: &Wrap<Wrap<Point<i32>>>, b: Box<Pair<char>>, p: *const u32) {
    let a = &v.x;
    let c = &mut v.y;
    *c = 3;
    let d = w.x;
    let e = &w.y;
    let f = b.0;
    let g = b.1;
    let h: &Point<i32> = w;
    let i: &[u8] = &[1, 2];
    let j: &[u8; 2] = &[1, 2];
    let k = &&1u8;
    let l = **k;
    let m = unsafe { *p };
    let n = &raw const m;
    let o: *const u8 = &l;
    let q = &*b;
    let s: &dyn std::fmt::Debug = &1;
    let t = &**w;
}

fn places(t: (u8, (char, &str)), a: [u16; 4], s: &[Pair<i8>], m: &Vec<u32>, b: Bits) {
    let c = t.0;
    let d = t.1.0;
    let (e, (f, g)) = t;
    let h = a[1];
    let i = &a[1..3];
    let j = s[0].0;
    let k = &s[..];
    let l = m[2];
    let n = &m[1..];
    let o = Unit["x"][0];
    let p = TABLE[1].1;
    let q = MASKS[2];
    let r = FUNCTIONS[0](1);
    let u = unsafe { b.float };
    let x = "text"[1..] == *"ext";
}

fn structs() {
    let a = Point { x: 1u8, y: 2 };
    let b = Point { x: 'a', ..Point { x: 'b', y: 'c' } };
    let x = 3i64;
    let c = Point { x, y: 4 };
    let d = Shape::Square { side: 1.5, name: "a" };
    let e = Shape::Circle(2u16);
    let f: Shape<char> = Shape::Nothing;
    let g = Shape::<i8>::Nothing;
    let h = Pair::<_, u16>(1u8, 2);
    let i = Pair { 0: 'a', 1: 2u8 };
    let j = Some(Unit);
    let k: Option<&dyn Fn(u8)> = None;
    let l = Box::<u8>::new;
    let m: Pair<bool> = Pair(true, 1);
}

fn flow(c: bool, n: Option<u8>, r: Result<u16, String>, z: &BTreeMap<u8, char>) -> Result<i64, String> {
    for (k, l) in z { let m = k; let o = l; }
    let a = if c { 1 } else { 2u8 };
    let b = if c { 1 } else { stops() };
    let d = match n { Some(x) => x, None => return Ok(1) };
    let e = match n { Some(x) if x > 1 => 'a', Some(1 | 2) => 'b', Some(_) | None => 'c' };
    let f = loop { if c { break 5i8; } else if d > 1 { break 6; } };
    let g = loop { if c { break; } };
    let h = 'out: { if c { break 'out 1; } 2u32 };
    let i = r?;
    let j = fails(1)? + 1;
    while c { continue; }
    while let Some(x) = n { let y = x; }
    for k in 0..3u8 { let l = k; }
    for k in [1, 2] { let l: u16 = k; }
    for k in TABLE { let l = k.1; }
    let p = { let q = 1u8; q };
    let s = { let q = 1u8; };
    let u: u8 = if c { return Err(loop {}) } else { 1 };
    let Some(v) = n else { return Ok(3) };
    let w = if let Some(x) = n && x > 1 { x } else { 0 };
    let x = unsafe { 1u16 };
    let y = if c { &[1u8, 2][..] } else { &[] };
    let z = { if c { return Ok(1); } else {}; };
    let aa = { 'a: { if c { break 'a; } return Ok(1); }; };
    let bb = { match c { true => return Ok(1), false => {} }; };
    Ok(j as i64)
}

fn ranges(a: u8) {
    let b = 0..a;
    let c = a..;
    let d = ..a;
    let e = ..;
    let f = 1..=a;
    let g = ..=a;
    let h: Range<u64> = 1..2;
}

fn patterns(p: &Point<u8>, s: &mut Shape<u16>, o: &Option<(u8, Point<char>)>, t: &[u8], a: [char; 3], n: &&str) {
    let Point { x, y } = p;
    let &Point { x: z, .. } = p;
    let Point { x: ref b, y: 0..=9 } = *p else { return };
    match s {
        Shape::Circle(c) => { let d = c; }
        Shape::Square { side, name: "a" } => { let d = side; }
        Shape::Square { name, .. } => { let d = name; }
        Shape::Nothing => {}
    }
    if let Some((c, Point { x: 'a', y })) = o { let d = c; let e = y; }
    if let Some((c, _)) = *o { let d = c; }
    if let [c, d] = t { let e = c; }
    if let [c, .., d] = t { let e = d; }
    if let [c, rest @ ..] = t { let e = rest; }
    let [c, d, _] = a;
    let whole @ (e, _) = (1u8, 2i8);
    let (g, .., h) = (1u8, 'a', 2.5f32, "x");
    match *n { NAME => 1, "other" => 2, _ => 3 };
    match 5u64 { LIMIT => 'a', 0..=3 => 'b', i => 'c' };
    let mut j = 1u8;
    let ref mut k = j;
    let Pair(l, ..) = Pair(1i8, 2u8);
    let (m, n): (u8, Option<char>) = (1, None);
    let _: u8 = 1;
}

fn calls(f: fn(u8, &[u16]) -> char, p: &Point<u8>) {
    let a = widen(1);
    let b = same(2u8);
    let c: u16 = same(3);
    let d = first('a', 1);
    let e = first::<u8, _>(1, 2.0);
    let g = f(1, &[1, 2]);
    let h = Some(1u8);
    let i = same(Some(same(4i8)));
    let j = Point::<u8> { x: same(1), y: 2 };
    let k: Box<u8>;
    let l = drop(1u8);
    let m = std::mem::size_of::<u8>();
    let n = std::mem::replace(&mut 1u16, 2);
    let o: Option<&[u8]> = Some(&[1, 2]);
    let q = std::cmp::max(1, 2u32);
}

fn casts(a: u8, b: &u8, c: f32) {
    let d = 1 as u64;
    let e = a as char;
    let f = b as *const u8;
    let g = f as usize;
    let h = (1 << 3) as u16;
    let i = c as i32;
    let k = -1 as i8;
    let l = (if a > 1 { 10 } else { 2 }) as usize;
    let m = { 3 } as u64;
    let n: i32 = 0xC000_u32 as _;
}

impl<T> Point<T> {
    fn own(&self, other: &Self) -> &T { let a = &self.x; let b = &other.y; a }
    fn take(self) -> (T, T) { let Self { x, y } = self; (x, y) }
    fn with<U>(x: U, y: U) -> Point<U> { let p = Point { x, y }; p }
}
impl<T> Pair<T, u8> { fn new(a: T) -> Self { let b = Self(a, 1); b } }
impl<T: Make<Made = u8>> Make for Wrap<T> {
    type Made = Option<T::Made>;
    const SIZE: usize = 8;
    fn make(&self) -> Self::Made { let a = &self.0; let b: Self::Made = Some(1); b }
}
fn generic<T: Add<u8, Output = char>, I: IntoIterator<Item = Pair<T>>>(t: T, i: I) {
    let a = t + 1;
    for x in i { let y = x.0; let z = y + x.1; }
}
async fn waits(a: u8) -> Option<u16> { let b = a; Some(1) }

// Which method or function a name stands for
mod members {
    use super::{Pair, Point, Shape, Wrap};
    use std::{any::Any, collections::HashMap, fmt::{Debug, Write as _}, rc::Rc};
    pub trait Order { fn by(&self) -> u8 { 1 } fn mine(self) -> i8 where Self: Sized { 1 } fn made() -> Self where Self: Sized; const KIND: u16; }
    pub struct Both(u8);
    impl Both {
        const LIMIT: &'static str = "a";
        fn by(&self) -> u16 { 1 }
        fn mine(&self) -> i16 { 1 }
        fn change(&mut self) -> char { 'a' }
        fn give(self: Rc<Self>) -> Rc<Self> { self }
        fn with<T>(&self, t: T) -> (T, u8) { (t, self.0) }
        fn new() -> Self { let a = Self(1); let b = Self::LIMIT; a }
    }
    impl Order for Both { fn made() -> Self { Self::new() } const KIND: u16 = 1; }
    impl Order for u32 { fn made() -> Self { 1 } const KIND: u16 = 1; }
    impl<T: Order> Order for Vec<T> { fn by(&self) -> u8 { let a = self[0].by(); a } fn made() -> Self { vec![T::made()] } const KIND: u16 = T::KIND; }
    impl Point<u8> { fn special(&self) -> char { 'a' } }
    impl Point<u16> { fn special(&self) -> bool { true } }
    impl<T> Shape<T> { fn empty() -> Self { let a = Self::Nothing; let Self::Nothing = a else { return Self::Circle(loop {}) }; Self::Nothing } }
    trait Hidden { fn hidden(&self) -> u8; }
    mod other {
        pub trait Unseen { fn by(&self) -> f32 { 1.0 } fn hidden(&self) -> f64 { 1.0 } }
        impl Unseen for super::Both {}
        impl Unseen for u32 {}
        impl Unseen for char {}
        pub trait Object { fn object(&self) -> u8; fn again(&self) -> char; }
        pub fn sees(c: char) { let a = c.hidden(); let b = 1u32.by(); }
    }
    impl Hidden for char { fn hidden(&self) -> u8 { 1 } }
    type Alias<T> = Pair<T, u16>;
    type Map = HashMap<u8, char>;

    impl other::Object for u8 { fn object(&self) -> u8 { let a = self.again(); let b = self.again_by(); *self } fn again(&self) -> char { 'a' } }
    trait Default_ { fn first() -> u16; fn second(&self) -> char { let a = Self::first(); 'a' } fn third(&self) { let a = self.second(); } }
    trait Shared { fn either(&self) -> u8 { 1 } fn again_by(&self) -> i8 { 1 } }
    trait Changing { fn either(&mut self) -> u16 { 1 } }
    impl Shared for u8 {}
    impl Changing for u8 {}
    fn in_order(mut a: u8, o: &dyn other::Object) { let b = a.either(); let c = o.object(); }

    fn order(b: Both, r: &Both, m: &mut Both, c: Rc<Both>, d: Box<Both>, v: Vec<u32>) {
        let e = b.by();
        let f = r.mine();
        let g = Both(1).mine();
        let h = m.change();
        let i = c.by();
        let j = d.with('a');
        let k = b.with::<i64>(1);
        let l = 1u32.by();
        let n = 2u32.mine();
        let o = v.by();
        let p = v.len();
        let q = v[0].by();
        let s = (&&v).by();
        let t = c.clone();
        let u = r.clone();
        let w = Order::by(&b);
        let x = <Both as Order>::by(&b);
        let y = Both::by(&b);
        let z = c.give();
    }
    fn paths() {
        let a = Both::new();
        let b = u32::MAX;
        let c = <u32>::made();
        let d = Both::KIND;
        let e: Both = Order::made();
        let f = Vec::<u32>::made();
        let g = Vec::with_capacity(1);
        let h: Vec<char> = g;
        let k = Map::new();
        let l = Map::default();
        let m = u8::from(true);
        let n = String::from("a");
        let o = <[u8]>::len(&[1, 2]);
        let p = str::len("a");
        let q = Option::Some(1u8);
        let r = Shape::<u8>::empty();
        let s: u64 = Default::default();
        let t = f64::from(1.5f32).sqrt();
        let u = Box::new([1u8, 2]) as Box<[u8]>;
        let v = Alias::<char> { 0: 'a', 1: 2 };
        let w = Both::LIMIT;
        match 3u32 { u32::MAX => 'a', _ => 'b' };
    }
    fn standard(s: &str, v: &mut Vec<u8>, a: [u16; 3], o: Option<&u8>, p: *const u8, q: *mut char) {
        let b = s.len();
        let c = s.to_string();
        let d = v.iter();
        let e = v.iter().next();
        let f = a.len();
        let g = a.iter().copied().max();
        let h = o.copied();
        let i = o.is_some();
        let j = s.chars().rev().next();
        let k = s.split(',').next().unwrap();
        let l = v.first_mut().unwrap();
        let m = unsafe { p.add(1) };
        let n = q.is_null();
        let r = c.as_str();
        let t = v.as_slice().to_vec();
        let u: u32 = 1u8.into();
        let w = a.into_iter().next();
        let x = (&a).into_iter().next();
        let y = 1.max(2u8);
        let z = s.parse::<u16>().ok();
        v.push(1);
        for i in 0..v.len() { let j = i; }
        for (i, c) in s.chars().enumerate() { let j = i; let k = c; }
        let aa = s.bytes().zip(0u32..).last();
        let bb = c.clone() + "a";
        let cc = s.as_bytes()[0].wrapping_add(1);
    }
    fn generic<T: Order + Clone, U: Iterator<Item = T> + ?Sized>(t: T, u: &mut U, w: Wrap<T>) -> Option<T> {
        let a = t.by();
        let b = T::KIND;
        let c = T::made();
        let d = u.next();
        let e = t.clone();
        let f = w.by();
        let g = u.next()?.by();
        let h = (&t).clone();
        let i = T::by(&t);
        d
    }
    fn objects(a: &dyn Any, d: &dyn Debug, i: &mut dyn Iterator<Item = u8>, b: Box<dyn Fn(u8) -> char>, s: &mut String) {
        let c = a.is::<u8>();
        let e = a.downcast_ref::<u16>();
        let f = i.next();
        let g = i.size_hint();
        let h = b.clone_it();
        let j = s.write_char('a').is_ok();
        let k = 'a'.hidden();
    }
    trait CloneIt { fn clone_it(&self) -> u8 { 1 } }
    impl CloneIt for dyn Fn(u8) -> char {}
}

fn closures_later(k: usize, s: Option<&String>) -> Option<usize> {
    let down = |mut n| {
        let mut c = 2 * n + 1;
        if c + 1 < k { c += 1; }
        n = c;
    };
    down(k);
    s.map(|a| a.len())
}

// Closures, functions as values, `async` and `dyn`
fn call_once<A, B, F: FnOnce(A) -> B>(f: F, a: A) -> B { f(a) }
fn call_mut(f: &mut dyn FnMut(u8) -> u16) -> u16 { f(1) }
fn call_where<F>(f: F) -> Vec<u64> where F: Fn(&str, u64) -> Option<u64> { f("a", 1).into_iter().collect() }
fn call_late<A, B>(f: impl FnOnce(A) -> B, a: A) -> B { f(a) }
fn call_two<A, B>(f: impl Fn(u8) -> A, g: impl Fn(char) -> B) -> (A, B) { (f(1), g('a')) }
fn call_swapped<F, G>(g: G, f: F) where F: Fn(u8) -> u8, G: Fn(char) -> bool {}
fn from_others() {
    call_swapped(|x| x == 'a', |y| y);
    let a = call_late(|x| x.len(), "a");
    let b = call_two(|x| x.is_ascii(), |y| y.is_ascii());
    let c = |x| x + 1;
    let d: Box<dyn Fn(u8) -> u8> = Box::new(c);
    let e = |x| x;
    let f: &dyn Fn(char) -> char = &e;
    let g = [|x: u64| 1, |x| x];
    let h = g[0](1);
    let i = |x| 1;
    let j = [i, |x: u8| 2u16];
}
fn closures(names: &[String], mut total: u64) -> Option<&String> {
    let a = |x: u8| x + 1;
    let b = a(1);
    let c = |x, y| -> u16 { if x { y } else { 2 } };
    let d = c(true, 3);
    let e = call_once(|x| x + 1, 5u16);
    let f = call_once(|(x, y)| [x, y], (1u64, 2));
    let g = call_where(|s, n| s.len().checked_add(1).map(|m| m as u64 + n));
    let mut h = |x: u8| { total += x as u64; x as u16 };
    let i = call_mut(&mut h);
    let j: Vec<usize> = names.iter().filter(|n| !n.is_empty()).map(|n| n.len()).collect();
    let k = names.iter().map(String::len).fold(0, |x, y| x + y);
    let l = names.iter().map(|n| (n.len(), n)).max_by_key(|&(n, _)| n);
    let m = call_once(u32::from, 1u8);
    let n = call_once(Some, 'a');
    let o: fn(u8) -> u8 = |x| x;
    let q = [|x: u8| x, |x: u8| x + 1][0](1);
    let mut sorted = names.to_vec();
    sorted.sort_by(|x, y| y.cmp(x));
    sorted.retain(|x| x.len() > 1);
    names.iter().find(|n| n.starts_with('a'))
}
fn boxes(n: u8) -> Box<dyn Fn(u8) -> u16> {
    let a: Box<dyn Fn(u32) -> u32> = Box::new(|x| x + 1);
    let b = a(1);
    let c: Vec<Box<dyn Fn(u8) -> u8>> = vec![Box::new(|x| x), Box::new(move |x| x + n)];
    let d = c.iter().map(|f| f(1)).sum::<u8>();
    let e: std::rc::Rc<dyn std::fmt::Debug> = std::rc::Rc::new(1);
    let f: Option<&[u8]> = Some(&[1, 2]);
    Box::new(move |x| (x + n).into())
}
fn adds(n: u32) -> impl Fn(u32) -> u32 + Clone { move |x| x + n }
fn evens(n: u32) -> impl Iterator<Item = (u32, bool)> { (0..n).map(|x| (x, x % 2 == 0)).filter(|x| x.1) }
fn uses_impl() {
    let a = adds(1)(2);
    for (b, c) in evens(3) { let d = b; }
}
async fn futures(s: &str) -> Result<usize, std::fmt::Error> {
    let a = waits(1).await;
    let b = async { if s.is_empty() { return Err(std::fmt::Error); } Ok(s.len()) };
    let c = b.await?;
    let d = async move { 1 };
    let e: u64 = d.await;
    Ok(c + 1)
}

// Built-in macros, and what is only known at the end of a body
struct Empty();
enum Empties { A(), B }
impl Empty { fn new() -> Self { Self() } }
struct Pinned<T>(T);
impl<T> Pinned<T> {
    fn get(self: std::pin::Pin<&mut Self>) -> u8 { 1 }
    fn twice(mut self: std::pin::Pin<&mut Self>) -> u8 { self.as_mut().get() + self.as_mut().get() }
}
fn to_float<T: Into<f32>>(t: T) -> f32 { t.into() }
fn late(x: &mut u8, y: *const u16, n: u8) {
    let a = (b"ab\n\x01\\", br#"a\n"#, c"a", b"a\
        b", b'a');
    let b = (cfg!(windows), line!(), stringify!(a b), concat!("a", 1), module_path!(), format_args!("{} {}", 1, n));
    let c = x as *mut _ as *const u8;
    let d = y as *const _;
    let e: *const u16 = d;
    let f = to_float(1.5);
    let g = match 1 { 1 => 2u8, -2..=-1 => 3, 7..9 | 10.. => 4, _ => 5 };
    let h = match 1.5 { 1.5f32 => 'a', _ => 'b' };
    let i = |x| match x { 0..=9 => 1, _ => 2 };
    i(1u16);
    let j = (Empties::A(), Empties::B, Empty());
    let k = match a.0 { b"ab\n\x01\\" => 1, _ => 2 };
    let l = if n == 1 { return } else { panic!() };
}

// What is not known must not lead to something wrong. Here it is what `gen` makes.
mod open {
    use super::*;
    fn functions(f: *const u8) {
        let r = (same(widen)) as fn(u8) -> u16;
        let a = f as *const _ as *const char;
        let mut made = gen { yield 1u8; };
        let d = made.next().unwrap();
        let g = 1 + d;
        let h = 2 == d;
        let i = 0 < d;
        let j: u64 = (1 << d) - 1;
        let k = (1, 2);
        let l = if h { k } else { (d, 3) };
        let mut m = 1;
        m |= 1 << d;
        m |= j;
        let n = |x| x + 1;
        n(d);
        let p = |x| 1 + x;
        p(d);
        let q = |mut x| { let y = 2 * x + 1; x = d; };
    }
    fn values(s: &Shape<u16>) {
        let mut a = gen { yield s; };
        match a.next().unwrap() { Shape::Square { name, .. } => { let b = name; } _ => {} }
        let mut c = gen { yield Some(Box::leak(Box::new(1u8))); };
        if let Some(d) = c.next().unwrap() { let e: &u8 = d; }
        let mut f = gen { yield [Unit]; };
        for g in &f.next().unwrap() { match g { Unit => {} } }
        let mut h = gen { yield (1, 'a'); };
        let i: (u64, char) = h.next().unwrap();
    }
    fn stops() { let a = { return; }; }
}
// Assignments to patterns
mod taken {
    struct At { x: u16, list: [u8; 2] }
    fn swap(mut a: u32, mut b: u32) -> u32 { (a, b) = (b, a % b); [a, b] = [1, 2]; a }
    fn late() -> (u8, i64) { let p; let q; (p, ..) = (1, "x", 2); (.., q) = ("y", 2.5f32, 3); (p, q) }
    fn nested(s: &mut At, v: &mut Vec<u64>) { let c; ((s.x, _), [v[0], ..], c, (v[1])) = ((1, 2), [3, 4, 5], 'c', 6); [s.list[1], _] = [7, 8]; _ = v.len(); _ = (1, c); }
    fn generic<T: Iterator>(mut i: T) -> Option<T::Item> { let (mut n, mut last) = (0, None); loop { let x = i.next(); if x.is_none() { return last } (n, last) = (n + 1, x); } }
    fn constant(x: u32) -> u32 { (const { 3 + 4 }) + x + const { let y = 5; y } }
    fn text(s: &str) -> u8 { match s.to_lowercase().as_ref() { "upper" => 1, "camel" | "kebab" => 2, _ => 3 } }
}
// Names in associated types
mod fronts {
    use std::{borrow::Cow, ops::Add};
    trait Unsigned { const U64: u64; const LEN: usize; fn new(x: u8) -> Self; type Next: Unsigned; }
    trait Sized2: Sized { type Size: Unsigned + Copy; type Seed: Default + AsMut<[u8]>; type List<T>: Default + Extend<T>;
        fn own() -> u64 { let n = Self::Size::U64; n * 2 + <Self::Size as Unsigned>::Next::U64 }
        fn seed(x: u64) -> Self::Seed { let mut seed = Self::Seed::default(); for c in seed.as_mut().chunks_exact_mut(4) { c[0] = 1; } seed }
        fn list() -> usize { let mut l = Self::List::<u16>::default(); l.extend([1, 2]); 3 + Self::Size::LEN }
    }
    struct Four; impl Unsigned for Four { const U64: u64 = 4; const LEN: usize = 4; fn new(_: u8) -> Self { Four } type Next = Four; }
    impl Clone for Four { fn clone(&self) -> Self { *self } } impl Copy for Four {}
    impl Sized2 for u8 { type Size = Four; type Seed = [u8; 4]; type List<T> = Vec<T>; fn own() -> u64 { let s = Self::Size::new(3); let t = Self::Seed::default(); Self::Size::U64 + t.len() as u64 } }
    fn param<T: Sized2, U: Add<Output = T>>(a: U, b: U) -> T::Size { let x = <U as Add>::Output::own() + T::Size::U64; let y = T::Size::new(9); let z = y; let _ = a + b; y }
    fn owned<C: ToOwned<Owned: Default>>() -> Cow<'static, C> { let o = C::Owned::default(); Cow::Owned(o) }
}
// Conversions of what is only known after solving
mod solved_first {
    use std::{io::{self, BufRead}, mem::ManuallyDrop, ops::Deref};
    struct NoDrop<T: ?Sized>(ManuallyDrop<T>);
    impl<T: ?Sized> Deref for NoDrop<T> { type Target = T; fn deref(&self) -> &Self::Target { &self.0 } }
    fn fill<R: BufRead>(mut r: R, drain: bool) -> io::Result<usize> { let input = if drain { &[] } else { r.fill_buf()? }; Ok(input.len()) }
    struct Id(u32); impl Id { fn as_usize(&self) -> usize { self.0 as usize } }
    struct Pattern<'a>(&'a [u8]);
    struct Patterns { by_id: Vec<Vec<u8>> }
    impl Patterns { unsafe fn at(&self, id: Id) -> Pattern<'_> { Pattern(self.by_id.get_unchecked(id.as_usize())) } }
    trait Core { type Item; type Results: AsRef<[Self::Item]> + Default; }
    struct Block<R: Core<Item = u32>> { results: R::Results, index: usize }
    impl<R: Core<Item = u32>> Block<R> { fn next(&mut self) -> u32 { let value = self.results.as_ref()[self.index]; self.index += 1; value } fn two(&self) -> u64 { let r = self.results.as_ref(); let x = u64::from(r[0]); x } }
}
// Variants of an enum of another crate after Self, and the size of types
mod others {
    use std::{cmp::Ordering, mem};
    trait Turn { fn turn(self) -> Self; fn from_option(x: Option<u8>) -> Self; }
    impl Turn for Ordering { fn turn(self) -> Self { match self { Self::Less => Self::Greater, Self::Equal => Self::Equal, Self::Greater => Self::Less } } fn from_option(_: Option<u8>) -> Self { Self::Less } }
    impl<T: Default> Turn for Option<T> { fn turn(self) -> Self { if let Self::Some(x) = self { Self::Some(x) } else { let y = Self::None; y } } fn from_option(x: Option<u8>) -> Self { Self::Some(T::default()) } }
    type Maybe = Option<u16>;
    fn alias() -> Maybe { let x = Maybe::Some(3); let y = Maybe::None; y.or(x) }
    fn sizes() -> usize { let a = [0u8; mem::size_of::<u64>() * 2]; let b = [1i8; size_of::<std::net::Ipv4Addr>()]; let c = [0; size_of::<std::ffi::c_int>()]; let d: [u32; 4] = c; a.len() + b.len() }
}
// Associated constants in types
mod widths {
    #[derive(Clone, Copy)]
    struct Tag(u8); impl Tag { const EMPTY: Tag = Tag(0xff); }
    struct Group(u8);
    impl Group { const WIDTH: usize = 4 * 4; const HALF: usize = Self::WIDTH / 2;
        fn list() -> &'static [Tag; Group::WIDTH] { struct Aligned { tags: [Tag; Group::WIDTH] } const ALL: Aligned = Aligned { tags: [Tag::EMPTY; Group::WIDTH] }; &ALL.tags }
        fn half(&self) -> [u8; Self::HALF] { let x = [self.0; Self::HALF]; x } }
    trait Long { const LONGEST: usize; const OTHER: usize = 7; }
    impl Long for u32 { const LONGEST: usize = 10; } impl Long for i32 { const LONGEST: usize = Self::OTHER + 4; }
    impl Long for Group { const LONGEST: usize = 99; } impl Group { const LONGEST: usize = 5; }
    struct Pair<T>(T);
    impl Pair<u8> { const SIZE: usize = 2; fn list(&self) -> [u8; Self::SIZE] { [1; Self::SIZE] } }
    impl Pair<u16> { const SIZE: usize = 3; fn list(&self) -> [u8; Self::SIZE] { let x = [1; Self::SIZE]; x } }
    trait Again { const LONGEST: usize; fn again() -> [u8; 5]; }
    impl Again for Group { const LONGEST: usize = 98; fn again() -> [u8; 5] { let x = [0; Self::LONGEST]; x } }
    fn digits() -> usize { let a = [0u8; u32::LONGEST]; let b: [u16; 5] = [1; Group::LONGEST]; a.len() + b.len() }
}
// Conversions to dyn in the arms of a match and in the last field of a struct, conditions about associated types of associated types, and <_>::name
mod tails {
    use std::sync::Arc; use std::fmt::Debug;
    mod d { use super::*; pub trait P: Debug + Send {} #[derive(Debug)] pub struct A(u8); #[derive(Debug)] pub struct B<T>(T); impl P for A {} impl<T: Debug + Send> P for B<T> {}
    pub enum Choice { A(A), B(B<u8>), C(u8) }
    pub fn new(c: Choice) -> Option<Arc<dyn P>> { let p: Arc<dyn P> = match c { Choice::A(p) => Arc::new(p), Choice::B(p) => Arc::new(p), Choice::C(_) => return None }; Some(p) } }
    pub trait Invert { type Output; fn invert(self) -> Self::Output; } pub trait TrimZ { type Output; fn trim_z(self) -> Self::Output; } pub trait Trim { type Output; fn trim(self) -> Self::Output; }
    impl<U: Invert> Trim for U where <U as Invert>::Output: TrimZ, <<U as Invert>::Output as TrimZ>::Output: Invert { type Output = <<<U as Invert>::Output as TrimZ>::Output as Invert>::Output; fn trim(self) -> Self::Output { self.invert().trim_z().invert() } }
    pub struct Punct<T, P> { inner: Vec<(T, P)>, last: Option<Box<T>> }
    pub struct Iter<'a, T: 'a> { inner: Box<NoDrop<dyn IterTrait<'a, T> + 'a>> }
    pub struct NoDrop<T: ?Sized>(std::mem::ManuallyDrop<T>); impl<T> NoDrop<T> { pub fn new(v: T) -> Self { NoDrop(std::mem::ManuallyDrop::new(v)) } }
    pub struct PrivateIter<'a, T: 'a, P: 'a> { inner: std::slice::Iter<'a, (T, P)>, last: std::option::IntoIter<&'a T> }
    pub trait IterTrait<'a, T: 'a>: Iterator<Item = &'a T> {} impl<'a, T, P> Iterator for PrivateIter<'a, T, P> { type Item = &'a T; fn next(&mut self) -> Option<&'a T> { None } } impl<'a, T, P> IterTrait<'a, T> for PrivateIter<'a, T, P> {}
    impl<T, P> Punct<T, P> { pub fn iter(&self) -> Iter<T> { Iter { inner: Box::new(NoDrop::new(PrivateIter { inner: self.inner.iter(), last: self.last.as_ref().map(Box::as_ref).into_iter() })) } } }
    pub fn red<I: Iterator>(i: I, op: impl Fn(I::Item, I::Item) -> I::Item) -> Option<I::Item> { fn opt<T>(op: impl Fn(T, T) -> T) -> impl Fn(Option<T>, T) -> Option<T> { move |a, b| match a { Some(a) => Some(op(a, b)), None => Some(b) } } i.fold(<_>::default(), opt(&op)) }
}
// Arguments of traits in paths, struct literals of associated types, casts to fn(_) -> _, and what is indexed before its elements are known
mod written {
    use std::sync::Arc; use std::collections::HashMap;
    pub trait Parser: Sized { fn parse_from<I, T>(itr: I) -> Self where I: IntoIterator<Item = T>, T: Into<String> + Clone; fn try_from2<I, T>(itr: I) -> Result<Self, u8> where I: IntoIterator<Item = T>, T: Into<String> + Clone; }
    impl<T: Parser> Parser for Box<T> { fn parse_from<I, It>(itr: I) -> Self where I: IntoIterator<Item = It>, It: Into<String> + Clone { Box::new(<T as Parser>::parse_from(itr)) } fn try_from2<I, It>(itr: I) -> Result<Self, u8> where I: IntoIterator<Item = It>, It: Into<String> + Clone { <T as Parser>::try_from2(itr).map(Self::new) } }
    pub fn arcs(p: &[String], v: &Vec<String>) -> usize { let a = Arc::from(p[0].as_str()); let b = Arc::from(v.as_slice()); take(&a, &b) }
    pub fn take(a: &Arc<str>, b: &Arc<[String]>) -> usize { a.len() + b.len() }
    pub fn stack(t: &[(u8, Vec<u8>)]) -> u8 { let mut stack = Vec::new(); let mut cur = Vec::new(); loop { let last = match stack.last() { Some((d, _)) => *d, None => 0u8 }; if let Some(frame) = stack.pop() { let (open, mut b): (u8, Vec<u8>) = frame; b.push(open); cur = b; } else { return last } stack.push((last, cur)); cur = Vec::new(); } }
    pub fn slices(bufs: &[&[u8]]) -> usize { let buf = bufs.iter().find(|b| !b.is_empty()).map_or(&[][..], |b| &**b); buf.len() }
    pub fn field_i(i: usize) -> String { i.to_string() }
    pub fn casts(fields: &[u8]) -> usize { let vars = (0..fields.len()).map(field_i as fn(_) -> _); vars.clone().zip(fields).count() }
    pub fn ids(s: &[u8]) -> u32 { const SIZE: usize = 4; let bytes = s[..SIZE].try_into().unwrap(); u32::from_ne_bytes(bytes) }
    pub fn contains(args: &[String], m: &HashMap<String, Vec<String>>) -> Vec<String> { let args = m.keys().filter(|k| !args.contains(k)).cloned().collect::<Vec<_>>(); m.values().flatten().filter(|n| !args.contains(n)).cloned().collect() }
    pub trait Dist<T> { fn sample(&self) -> T; fn iter(self, n: u8) -> std::iter::Once<T> where Self: Sized { std::iter::once(self.sample()) } }
    pub struct Uniform; impl Dist<char> for Uniform { fn sample(&self) -> char { 'a' } } impl Dist<u8> for Uniform { fn sample(&self) -> u8 { 1 } } impl<'a, T, D: Dist<T> + ?Sized> Dist<T> for &'a D { fn sample(&self) -> T { (**self).sample() } }
    impl Uniform { pub fn text(&self, s: &mut String) { s.extend(Dist::<char>::iter(self, 3).take(2)) } }
    pub struct Reader<T> { core: T, buffer: Vec<u8> } pub trait Open { type Reader; fn open(self) -> Self::Reader; } impl Open for u8 { type Reader = Reader<u8>; fn open(self) -> Self::Reader { let buffer = Default::default(); Self::Reader { core: self, buffer } } }
    pub fn ends<T>(me: &[T]) -> *const T { let begin = me.as_ptr(); let end = if size_of::<T>() == 0 { begin.cast::<u8>().wrapping_add(me.len()).cast() } else { begin.wrapping_add(me.len()) }; end }
    pub trait Pq: Sized { const N: u8; fn a() -> Self; fn b<I>(itr: I) -> Self; fn c<I>(self, itr: I) -> u8; }
    pub trait Qp<A, B = A> { fn one<I>(x: A, y: B, i: I) -> I; fn two(&self) -> (A, B); type Out; }
    impl Qp<u8> for char { fn one<I>(x: u8, y: u8, i: I) -> I { i } fn two(&self) -> (u8, u8) { (1, 2) } type Out = u8; } impl Qp<u16, u32> for char { fn one<I>(x: u16, y: u32, i: I) -> I { i } fn two(&self) -> (u16, u32) { (1, 2) } type Out = char; }
    pub fn paths<T: Pq>(t: T, u: T) -> char { let a = <T as Pq>::a(); let b = <T as Pq>::b(3u8); let c = <T as Pq>::b::<u16>(3); let d = <T as Pq>::c(t, 1i8); let e = Pq::c::<u32>(u, 1); let n = <T as Pq>::N + 1;
        let f = <char as Qp<u8>>::one(1, 2, 3i8); let g = <char as Qp<_, u32>>::one(1, 2, 'a'); let h = Qp::<u16, _>::two(&'a'); let i = <char as Qp<u16, u32>>::two(&g); let j = <char as Qp<u8>>::one::<char>(1, 2, 'a'); g }
    pub trait Make { type Made; type Kept; fn make(self) -> Self::Made; } pub struct Two<A, B> { a: A, b: B } impl<X: Clone> Make for Vec<X> { type Made = Two<Self, u8>; type Kept = (); fn make(self) -> Self::Made { let Self::Made { a, b: _ } = Self::Made { a: self.clone(), b: 1 }; Self::Made { b: 2, a } } }
}
macro_rules! from_to { ($a:literal, $b:expr) => { { let mut v = Vec::new(); for i in $a .. $b { v.push(i); } let w = ..$b; let x = $a..; v.len() } }; }
fn ranges_in_macros() { let a = from_to!(3, 5); let b = from_to!(-3, 2 + 2); }
#[derive(Default)]
enum Maybe<T> { #[default] Nothing, Something(T) }
struct NoDefault;
fn default_of_enums() { let a = Maybe::<NoDefault>::default(); let b: Maybe<NoDefault> = Default::default(); }
