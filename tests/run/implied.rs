// needs-unwind
// Comparisons that earlier branches decide, and ones that only look like it: the index or the length
// changes in between, or the numbers are compared as signed once and as unsigned the other time.
use std::hint::black_box;
use std::panic::{AssertUnwindSafe, catch_unwind};

fn quiet<T: std::fmt::Debug>(name: &str, f: impl FnOnce() -> T) {
    match catch_unwind(AssertUnwindSafe(f)) { Ok(x) => println!("{name}: {x:?}"), Err(e) => println!("{name}: panic {:?}", e.downcast_ref::<String>()) }
}

#[inline(never)]
fn sum(v: &[u32]) -> u32 { let (mut i, mut s) = (0, 0); while i < v.len() { s += v[i]; i += 1 } s }
#[inline(never)]
fn range(v: &[u32], n: usize) -> u32 { let mut s = 0; for i in 0..n { s = s * 3 + v[i] } s }
#[inline(never)]
fn before(v: &[u32]) -> u32 { let (mut i, mut s) = (0, 0u32); while i < v.len() { i += 1; s += v[i] } s }
#[inline(never)]
fn skips(v: &[u32], k: usize) -> u32 { let (mut i, mut s) = (0, 0u32); while i < v.len() { if v[i] % 3 == 0 { i += k } s += v[i]; i += 1 } s }
#[inline(never)]
fn shrinks(v: &mut Vec<u32>) -> u32 { let (mut i, mut s) = (0, 0); while i < v.len() { if i % 4 == 3 { v.pop(); v.pop(); } s += v[i]; i += 1 } s }
#[inline(never)]
fn inner(v: &[u32], n: usize) -> u32 {
    let (mut i, mut s) = (0usize, 0u32);
    while i < v.len() {
        let mut j = i;
        while j < n { s = s.wrapping_add(v[i] * 2); if j % 5 == 4 { i += 1 } j += 1 }
        i += 1;
    }
    s
}
#[inline(never)]
fn backwards(v: &[u32]) -> u32 { let mut s = 0; for i in (0..v.len()).rev() { s = s * 7 + v[i]; if i > 0 { s ^= v[i - 1] } } s }
#[inline(never)]
fn swapped(a: i32, b: i32) -> [bool; 8] {
    if a < b { [a < b, b > a, a <= b, b >= a, a == b, a != b, a >= b, b < a] }
    else if a == b { [(a as u32) < b as u32, (a as u32) <= b as u32, a >= b, a <= b, a != b, b == a, a > b, b > a] }
    else { [(a as u32) < b as u32, (a as u32) > b as u32, a == b, a != b, a > b, b >= a, (b as u32) <= a as u32, a <= b] }
}
#[inline(never)]
fn limits(x: i32) -> u32 {
    let u = x as u32;
    let mut r = 0;
    if x < 10 { r |= (x < 11) as u32 | ((x < 9) as u32) << 1 | ((x != 10) as u32) << 2 | ((x == 9) as u32) << 3 | ((u < 10) as u32) << 4 | ((x > 9) as u32) << 5 }
    if u < 10 { r |= ((x < 10) as u32) << 6 | ((x >= 0) as u32) << 7 | ((u < 200) as u32) << 8 | ((u == 10) as u32) << 9 }
    if u != 0 { r |= ((u > 0) as u32) << 10 | ((u >= 1) as u32) << 11 | ((u > 1) as u32) << 12 | ((x > 0) as u32) << 13 }
    if x != i32::MIN { r |= ((x > i32::MIN) as u32) << 14 | ((x >= i32::MIN + 2) as u32) << 15 }
    if u > u32::MAX - 1 { r |= ((u == u32::MAX) as u32) << 16 | ((x == -1) as u32) << 17 | ((x < 0) as u32) << 18 }
    if x == -7 { r |= ((u > 5) as u32) << 19 | ((x > -8) as u32) << 20 | ((u == 7) as u32) << 21 }
    if x >= 100 { if x <= 100 { r |= ((x == 100) as u32) << 22 } if x < 100 { r |= 1 << 23 } if x > 99 { r |= 1 << 24 } }
    r
}
#[inline(never)]
fn narrow(x: u8, y: i8) -> u32 {
    let mut r = 0;
    if x < 128 { r |= ((x as i8) >= 0) as u32 | ((x < 130) as u32) << 1 }
    if x >= 254 { r |= ((x != 0) as u32) << 2 | ((x == 255) as u32) << 3 | ((x > 253) as u32) << 4 }
    if y > 100 { r |= ((y > 99) as u32) << 5 | ((y as u8 > 100) as u32) << 6 | ((y == 127) as u32) << 7 }
    if y <= -128 { r |= ((y == -128) as u32) << 8 | ((y < -127) as u32) << 9 }
    r
}
// The copy of the variable is older than the branch.
#[inline(never)]
fn stale(v: &[u32], start: usize) -> u32 {
    let mut i = start;
    let mut s = 0;
    for _ in 0..4 { let old = i; i /= 2; if i < v.len() { s += v[i]; if old % 2 == 1 { s += v[old] } } }
    s
}
#[inline(never)]
fn queue(mut x: u64, v: &[u8]) -> u64 {
    let mut n = 0;
    while x != 0 { let low = x & 7; x >>= 3; if x != 0 { n += low } if (low as usize) < v.len() { n += v[low as usize] as u64 } else if low as usize >= v.len() { n += 100 } }
    n
}

fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    let v: Vec<u32> = (1..=10).collect();
    let v = black_box(v);
    quiet("sum", || sum(&v));
    for n in [0, 5, 10, 11] { quiet("range", || range(&v, n)) }
    quiet("before", || before(&v));
    for k in 0..9 { quiet("skips", || skips(&v, k)) }
    quiet("shrinks", || shrinks(&mut v.clone()));
    quiet("shrinks", || shrinks(&mut v[..4].to_vec()));
    for n in [3, 12, 40] { quiet("inner", || inner(&v, n)) }
    quiet("backwards", || backwards(&v));
    for a in [-5, 0, 5, i32::MIN, i32::MAX] { for b in [-5, 0, 7, i32::MIN] { println!("{a} {b} {:?}", swapped(black_box(a), black_box(b))) } }
    for x in [0, 1, 2, 8, 9, 10, 11, 99, 100, 101, -1, -2, -7, -8, i32::MIN, i32::MIN + 1, i32::MIN + 2, i32::MAX] { print!("{:x} ", limits(black_box(x))) }
    println!();
    for x in [0u8, 1, 127, 128, 129, 130, 253, 254, 255] { for y in [-128i8, -127, 0, 99, 100, 101, 127] { print!("{:x} ", narrow(black_box(x), black_box(y))) } }
    println!();
    for s in [0, 3, 9, 15, 19, 20, 21, 50] { quiet("stale", || stale(&v, s)) }
    for x in [0, 1, 7, 8, 0o7654321, u64::MAX] { println!("{}", queue(black_box(x), black_box(&[1, 2, 3, 4, 5]))) }
}
