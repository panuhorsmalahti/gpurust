// Comparisons of tuples, enums and options, whose results go through several conversions before
// something branches on them.
use std::cmp::{Ordering, Reverse};
use std::collections::BinaryHeap;
use std::hint::black_box as bb;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind { A, B(u8), C { x: i16, y: u32 }, D(bool) }
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
struct Mixed { f: f32, i: i64 }

#[inline(never)]
fn all<T: PartialOrd>(a: &T, b: &T) -> (bool, bool, bool, bool, bool, bool, Option<Ordering>) { (a < b, a <= b, a > b, a >= b, a == b, a != b, a.partial_cmp(b)) }
#[inline(never)]
fn branches<T: PartialOrd>(a: T, b: T) -> u32 {
    let mut r = 0;
    if a < b { r += 1 } if a <= b { r += 10 } if a > b { r += 100 } if a >= b { r += 1000 }
    match a.partial_cmp(&b) { None => r += 10000, Some(Ordering::Less) => r += 20000, Some(Ordering::Equal) => r += 30000, Some(Ordering::Greater) => r += 40000 }
    r
}
#[inline(never)]
fn methods(a: i32, b: i32) -> [i32; 9] {
    let o = a.cmp(&b);
    [o.is_lt() as i32, o.is_le() as i32, o.is_gt() as i32, o.is_ge() as i32, o.is_eq() as i32, o.is_ne() as i32, o as i32, o.reverse() as i32, o.then(b.cmp(&3)) as i32]
}
#[inline(never)]
fn options(x: Option<u8>, y: Option<bool>, z: Option<Option<bool>>) -> u32 {
    let mut r = match x { None => 1, Some(0) => 2, Some(255) => 3, Some(_) => 4 };
    r = r * 10 + match y { None => 1, Some(false) => 2, Some(true) => 3 };
    r = r * 10 + match z { None => 1, Some(None) => 2, Some(Some(false)) => 3, Some(Some(true)) => 4 };
    r * 10 + (y.is_some() && z.is_some()) as u32 + y.unwrap_or(true) as u32 * 2 + z.flatten().map_or(0, |b| 4 + b as u32)
}
#[inline(never)]
fn numbers(x: u8, y: i8) -> u32 {
    let a = (x as u32).wrapping_sub(200); let b = (y as i64) + 3; let c = x.wrapping_add(250) ^ 7; let d = y as u8 as u32;
    let mut r = 0;
    if a == 0 { r |= 1 } if a == u32::MAX { r |= 2 } if b == 0 { r |= 4 } if b == 200 { r |= 8 } if c == 0 { r |= 16 } if c == 255 { r |= 32 }
    if d == 255 { r |= 64 } if d == 0xffff_ffff { r |= 128 } if (y as i32) < -5 { r |= 256 } if (y as i32) < 1000 { r |= 512 } if (x as u64) > 254 { r |= 1024 }
    if (y as i16 as u16) == 0xff80 { r |= 2048 } if (x as i8 as i32) == -1 { r |= 4096 }
    r
}
#[inline(never)]
fn signs(a: u32, b: u32) -> [u8; 8] {
    let s = (a > b) as i8 - (a < b) as i8;
    [(s == -1) as u8, (s < 0) as u8, (s <= 0) as u8, (s > -1) as u8, (s != 2) as u8, (s == -2) as u8, (s > 1) as u8, (s as u8 > 1) as u8]
}
#[inline(never)]
fn changed(mut a: u32, b: u32) -> u32 { let less = a < b; a = a.wrapping_mul(3); let n = less as u32 * 2; if n != 0 { a } else { a + n + 1 } }

fn main() {
    let f = [0.0f32, -0.0, 1.5, f32::NAN];
    for a in f { for b in f { for (i, j) in [(1, 1), (1, 2), (2, 1)] { let (x, y) = (Mixed { f: a, i }, Mixed { f: b, i: j }); print!("{:?}{} ", all(bb(&x), bb(&y)).6, branches(bb(x), bb(y))) } } }
    println!();
    let k = [Kind::A, Kind::B(0), Kind::B(200), Kind::C { x: -1, y: 7 }, Kind::C { x: -1, y: 8 }, Kind::C { x: 2, y: 0 }, Kind::D(false), Kind::D(true)];
    for a in k { for b in k { print!("{} {} ", branches(bb(a), bb(b)), branches(bb(Reverse((a, 1))), bb(Reverse((b, 2))))) } println!("{:?}", all(&a, bb(&Kind::B(200)))) }
    for a in [1u32, 2, u32::MAX] { for b in [1, 2, u32::MAX] { for c in [0usize, 5] { print!("{} ", branches(bb((Reverse(a), c, 'x')), bb((Reverse(b), 5, 'y')))) } print!("{:?} {} ", signs(bb(a), bb(b)), changed(bb(a), bb(b))) } }
    println!();
    for a in [-3, 3, 7] { for b in [-3, 3, 7] { println!("{:?} {}", methods(bb(a), bb(b)), branches(bb((a as i8, b as i128)), bb((b as i8, 3)))) } }
    for x in [None, Some(0), Some(7), Some(255)] { for y in [None, Some(false), Some(true)] { for z in [None, Some(None), Some(Some(false)), Some(Some(true))] { print!("{} ", options(bb(x), bb(y), bb(z))) } } }
    println!();
    for x in [0u8, 6, 13, 199, 200, 254, 255] { for y in [-128i8, -6, -5, -3, -1, 0, 127] { print!("{:x} ", numbers(bb(x), bb(y))) } }
    println!();
    let mut h = BinaryHeap::new();
    let mut x = 77u32;
    for i in 0..300usize { x = x.wrapping_mul(1103515245).wrapping_add(12345); h.push((Reverse(x >> 27), i ^ 5)); if i % 3 == 2 { print!("{:?} ", h.pop().unwrap().1) } }
    while let Some((Reverse(a), b)) = h.pop() { print!("{a}:{b} ") }
    println!();
}
