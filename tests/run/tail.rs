// Guaranteed tail calls: deep recursion in constant stack space, with arguments of every kind.
#![feature(explicit_tail_calls)]
#![allow(incomplete_features)]
use std::hint::black_box as bb;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Big([u64; 6]);

fn count(n: u64, acc: u64) -> u64 {
    if n == 0 { return acc; }
    become count(n - 1, acc.wrapping_mul(3) + n)
}
fn even(n: u32) -> bool { if n == 0 { true } else { become odd(n - 1) } }
fn odd(n: u32) -> bool { if n == 0 { false } else { become even(n - 1) } }

// Arguments in memory change places on every call, and so do the ones on the stack.
fn swap(n: u32, a: Big, b: Big, c: u64, d: u64, e: f64, f: u64, g: u64, h: f32) -> (Big, u64) {
    if n == 0 { return (Big([a.0[0], b.0[1], c, d, f, g]), (e as f32 * h) as u64); }
    become swap(n - 1, Big([b.0[0] + 1; 6]), a, d, c, e + 1.0, g, f, h)
}

fn machine(code: &[u8], at: usize, x: i64) -> i64 {
    type Op = fn(&[u8], usize, i64) -> i64;
    fn inc(code: &[u8], at: usize, x: i64) -> i64 { become machine(code, at, x + 1) }
    fn double(code: &[u8], at: usize, x: i64) -> i64 { become machine(code, at, x * 2 % 1_000_003) }
    fn end(_: &[u8], _: usize, x: i64) -> i64 { x }
    const OPS: [Op; 3] = [end, inc, double];
    let op = OPS[code[at] as usize];
    become op(code, at + 1, x)
}

fn main() {
    println!("{}", count(bb(3_000_000), 1));
    println!("{} {}", even(bb(2_000_001)), odd(bb(2_000_001)));
    println!("{:?}", swap(bb(1_000_001), Big([1, 2, 3, 4, 5, 6]), Big([7; 6]), 10, 20, 0.5, 30, 40, 2.0));
    let mut code: Vec<u8> = (0..1_000_000).map(|i| 1 + (i % 3 == 0) as u8).collect();
    code.push(0);
    println!("{}", machine(&code, 0, 1));
}
