// needs-unwind
// LLVM's version crashes, on Windows always and on Linux with -O3.
// Tail calls between functions with different numbers of arguments, which the callee removes.
#![feature(explicit_tail_calls, rust_tail_cc)]
#![allow(incomplete_features)]

struct Loud(u64);
impl Drop for Loud {
    fn drop(&mut self) { println!("drop {}", self.0) }
}

#[inline(never)]
extern "tail" fn many(a: u64, b: u64, c: u64, d: u64, e: u64, f: u64, g: u64, h: u64, i: u64, j: f64, k: u64, n: u64) -> u64 {
    let s = a + 2 * b + 3 * c + 4 * d + 5 * e + 6 * f + 7 * g + 8 * h + 9 * i + j as u64 + 11 * k;
    if n == 0 { return s }
    become few(s % 1000, n - 1)
}

#[inline(never)]
extern "tail" fn few(a: u64, n: u64) -> u64 {
    let local = std::hint::black_box([a; 5]);
    if n == 77 { panic!("at {}", a) }
    become many(a, a + 1, a + 2, a + 3, local[4], a + 5, a + 6, a + 7, a + 8, a as f64 + 0.5, a + 10, n)
}

#[inline(never)]
extern "tail" fn some(a: u64, b: u64, c: u64, d: u64, e: u64, f: u64, g: u64, h: u64) -> u64 {
    let next: extern "tail" fn(u64, u64) -> u64 = std::hint::black_box(few);
    become next(a ^ b ^ c ^ d ^ e ^ f ^ g ^ h, 3)
}

fn main() {
    println!("{}", few(3, 0));
    println!("{}", few(5, 76));
    let mut total = 0;
    for i in 0..50 {
        // Arguments that the callee removed must not shift this frame.
        let guard = [i; 4];
        total += many(i, 1, 2, 3, 4, 5, 6, 7, 8, 9.0, 10, i % 7) + some(i, 2, 3, 4, 5, 6, 7, 8) + guard[(i % 4) as usize];
    }
    println!("{total}");
    let caught = std::panic::catch_unwind(|| {
        let _loud = Loud(1);
        few(1, 90)
    });
    println!("{}", caught.is_err());
    println!("{}", some(9, 8, 7, 6, 5, 4, 3, 2));
}
