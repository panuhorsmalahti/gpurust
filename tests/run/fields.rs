// needs-unwind
// Loops that read and write the same field through a reference in every round, with calls in between that
// change it, panic, or leave it alone.
use std::cell::Cell;
use std::collections::VecDeque;
use std::hint::black_box;
use std::panic::{AssertUnwindSafe, catch_unwind};

#[derive(Debug, Clone, PartialEq)]
struct Counter { total: u64, step: u32, small: i8, rate: f64, on: bool, list: Vec<u32>, pair: (u32, u32) }

#[inline(never)]
fn bump(c: &mut Counter, by: u64) -> u64 { c.total = c.total.wrapping_mul(3) ^ by; c.small = c.small.wrapping_add(1); c.total & 7 }
#[inline(never)]
fn look(c: &Counter) -> u64 { c.total + c.step as u64 }
#[inline(never)]
fn fail(c: &mut Counter, at: u32) { c.step += 10; if c.step > at { panic!("step {}", c.step) } }

#[inline(never)]
fn plain(c: &mut Counter, n: u32) {
    for i in 0..n {
        c.total += i as u64;
        if i % 5 == 0 { c.step ^= i }
        if c.total % 7 == 3 { c.small = -5 }
        c.small = c.small.wrapping_sub(3);
        c.rate = c.rate * 0.5 + c.total as f64;
        c.on = !c.on;
    }
}
#[inline(never)]
fn calls(c: &mut Counter, n: u32) -> u64 {
    let mut r = 0;
    for i in 0..n {
        c.total += c.step as u64 + 1;
        if i % 4 == 1 { r += bump(c, i as u64) }
        if i % 3 == 1 { r += look(c) }
        r = r.wrapping_mul(5) + c.total + c.small as u64;
        c.step += 1;
    }
    r
}
#[inline(never)]
fn nested(c: &mut Counter, n: u32) -> u64 {
    let mut r = 0u64;
    for i in 0..n {
        c.step += i;
        for j in 0..i % 6 { c.total += (c.step * j) as u64; r += c.total; if j == 4 { r ^= bump(c, 1) } }
        // Half of a field, and both together
        c.pair.0 += 1;
        let p = c.pair;
        r += p.0 as u64 * 3 + p.1 as u64;
        c.pair = (p.1 + 1, p.0);
    }
    r
}
#[inline(never)]
fn panics(c: &mut Counter, at: u32) { loop { c.total += 1; fail(c, at); c.step += 1; c.list.push(c.step) } }
#[inline(never)]
fn never(c: &mut Counter, n: u32) -> u64 { let mut r = 1; let mut i = 0; while i < n { r += c.total; c.total = r; i += 1 } r }
#[inline(never)]
fn shared(a: &Cell<u32>, b: &Cell<u32>, n: u32) -> u32 { let mut r = 0; for i in 0..n { a.set(a.get() + 1); b.set(b.get() * 2); r += a.get() + i } r }
#[inline(never)]
fn pointers(a: *mut u32, b: *mut u32, n: u32) -> u32 { let mut r = 0; for _ in 0..n { unsafe { *a += 1; *b += *a; r += *a } } r }
#[inline(never)]
fn queue(q: &mut VecDeque<u32>, n: u32) -> u64 {
    let mut s = 0u64;
    for i in 0..n {
        let x = q.pop_front().unwrap();
        s = s.wrapping_mul(31) + x as u64;
        q.push_back(x ^ i);
        if i % 3 == 0 { q.push_back(i) }
    }
    s
}

fn main() {
    let new = || Counter { total: 5, step: 2, small: 120, rate: 1.0, on: true, list: vec![], pair: (1, 9) };
    for n in [0, 1, 2, 30] {
        let mut c = new();
        plain(&mut c, black_box(n));
        println!("{c:?}");
        let r = calls(&mut c, black_box(n)); println!("{r} {c:?}");
        let r = nested(&mut c, black_box(n)); println!("{r} {c:?}");
        let r = never(&mut c, black_box(n)); println!("{r} {c:?}");
    }
    let mut c = new();
    let r = catch_unwind(AssertUnwindSafe(|| panics(&mut c, black_box(70)))).is_err(); println!("{r} {c:?}");
    let (a, b) = (Cell::new(3), Cell::new(1));
    println!("{} {} {}", shared(&a, &b, 5), shared(&a, &a, 4), a.get() + b.get());
    let (mut x, mut y) = (1, 2);
    println!("{} {}", pointers(&mut x, &mut y, 5), pointers(&raw mut x, &raw mut x, 5));
    println!("{x} {y}");
    let mut q: VecDeque<u32> = (0..7).collect();
    let r = queue(&mut q, black_box(40)); println!("{r} {q:?}");
}
