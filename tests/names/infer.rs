// The types of expressions and patterns. Only the 98 in `mod open` can be left open, see tests/names.sh.
#![allow(unused, dead_code, clippy::all)]
#![feature(never_type)]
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

// What is not known must not lead to something wrong.
mod open {
    use super::*;
    fn functions(f: *const u8) {
        let r = (same(widen)) as fn(u8) -> u16;
        let a = f as *const _ as *const char;
        let b = Vec::<u8>::new();
        let c = b.len() + 1;
        let d = |x: u8| x + 1;
        let e = d(1);
        let g = 1 + d(1);
        let h = 2 == d(1);
        let i = 0 < d(1);
        let n = 1 + Vec::<u8>::len(&b);
        let o = 1 <= Vec::<u8>::len(&b);
        let j: u64 = (1 << d(1)) - 1;
        let k = (1, 2);
        let l = if h { k } else { (d(1), 3) };
        let mut m = 1;
        m |= 1 << d(1);
        m |= j;
    }
    fn values(s: &Shape<u16>) {
        let a = |_: u8| s;
        match a(1) { Shape::Square { name, .. } => { let b = name; } _ => {} }
        let c = |_: u8| Some(Box::leak(Box::new(1u8)));
        if let Some(d) = c(1) { let e: &u8 = d; }
        let f = |_: u8| [Unit];
        for g in &f(1) { match g { Unit => {} } }
        let h = |_: u8| (1, 'a');
        let i: (u64, char) = h(1);
    }
    fn stops() { let a = { return; }; }
}
