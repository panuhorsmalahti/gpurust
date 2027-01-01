// needs-unwind
// Loops with a small, known number of rounds: nested, with breaks and returns, counting in steps, over
// arrays, and with the address of something in each round.
use std::hint::black_box;
use std::panic::{AssertUnwindSafe, catch_unwind};

#[inline(never)]
fn product(a: &[[f64; 3]; 3], b: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut r = [[0.0; 3]; 3];
    for i in 0..3 { for j in 0..3 { for k in 0..3 { r[i][j] += a[i][k] * b[k][j] } } }
    r
}
#[inline(never)]
fn from_fn(x: u32) -> [u32; 5] { std::array::from_fn(|i| x.wrapping_mul(i as u32 + 1).rotate_left(i as u32)) }
#[inline(never)]
fn steps(x: u64) -> [u64; 7] {
    let mut r = [x; 7];
    let mut i = 1; while i < 7 { r[i] = r[i - 1] * 3 + i as u64; i += 2 }
    for i in (0..6).step_by(2) { r[i] ^= i as u64 }
    for i in (1..5).rev() { r[i] += r[i + 1] }
    let mut i = 250u8; while i != 2 { r[(i % 7) as usize] += i as u64; i = i.wrapping_add(4); }
    let mut i = -3i32; while i <= 3 { r[(i + 3) as usize] += (i * 5) as u64 & 0xff; i += 3 }
    r
}
#[inline(never)]
fn find(v: &[i32; 6], x: i32) -> Option<usize> { for i in 0..6 { if v[i] == x { return Some(i) } } None }
#[inline(never)]
fn breaks(v: &[i32; 6], limit: i32) -> (i32, usize) {
    let (mut s, mut last) = (0, 99);
    for (i, x) in v.iter().enumerate() { if *x < 0 { continue } s += x; last = i; if s > limit { break } }
    (s, last)
}
#[inline(never)]
fn counter_after(v: &[i32; 6]) -> usize { let mut i = 0; while i < 6 { if v[i] > 4 { break } i += 1 } i }
#[inline(never)]
fn nested(n: u32) -> u32 {
    let mut r = 1u32;
    for a in 0..n { for b in 0..3 { let t = a * 4 + b; for c in 0..2 { r = r.wrapping_mul(31).wrapping_add(t + c); if r % 11 == 0 { r += 1; break } } r ^= b } r ^= a }
    r
}
struct Note<'a>(u32, &'a std::cell::RefCell<Vec<u32>>);
impl Drop for Note<'_> { fn drop(&mut self) { self.1.borrow_mut().push(self.0) } }
#[inline(never)]
fn drops(bad: u32, log: &std::cell::RefCell<Vec<u32>>) { for i in 0..4 { let _n = Note(i, log); if i == bad { panic!("round {i}") } log.borrow_mut().push(10 + i) } }
#[inline(never)]
fn keep<'a>(x: &'a mut u32, all: &mut Vec<*const u32>) { *x += 1; all.push(x) }
#[inline(never)]
fn addresses() -> u32 { let mut s = 0; let mut all = vec![]; for i in 0..3 { let mut local = i * 7; keep(&mut local, &mut all); s = s * 10 + local } s + all.len() as u32 }
// The start is known, but something else changes the counter.
#[inline(never)]
fn odd(k: u32) -> u32 { let (mut i, mut r) = (0u32, 0u32); while i < 6 { r = r * 2 + i; if r == k { i += 2 } i += 1 } r }
#[inline(never)]
fn restarts(n: u32) -> u32 { let (mut i, mut r, mut n) = (0u32, 0u32, n); loop { while i < 4 { r = r.wrapping_mul(5) + i; i += 1 } if n == 0 { return r } n -= 1; i = n % 3 } }
#[inline(never)]
fn forever(v: &mut [u8; 4]) -> u32 { let mut i = 0usize; let mut n = 0; while i < 4 { n += 1; if v[i] == 0 { i += 1 } else { v[i] -= 1 } if n > 50 { break } } n }

fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    let a = [[1.0, 2.0, 3.0], [0.5, -1.0, 4.0], [7.0, 0.0, 1.5]];
    println!("{:?}", product(black_box(&a), &product(&a, black_box(&a))));
    println!("{:?} {:?} {:?}", from_fn(black_box(77)), steps(black_box(1)), steps(black_box(1 << 40)));
    let v = black_box([3, -1, 4, 1, -5, 9]);
    for x in [3, 9, 1, 8] { print!("{:?} {:?} ", find(&v, black_box(x)), breaks(&v, x)) }
    println!("{} {}", counter_after(&v), counter_after(&[0; 6]));
    for n in 0..6 { print!("{} {} {} ", nested(black_box(n)), odd(n), restarts(n)) }
    println!();
    for bad in 0..5 { let log = Default::default(); let r = catch_unwind(AssertUnwindSafe(|| drops(black_box(bad), &log))).is_err(); println!("{r} {:?}", log.borrow()) }
    println!("{} {} {}", addresses(), forever(&mut [1, 0, 3, 2]), forever(&mut [9, 9, 99, 9]));
    let (mut x, mut y) = ((1u32, 2u64), (3u32, 4u64));
    std::mem::swap(black_box(&mut x), black_box(&mut y));
    let mut w = [[1u16; 9], [2; 9]];
    let (p, q) = w.split_at_mut(1);
    p[0][..7].swap_with_slice(&mut q[0][2..]);
    println!("{x:?} {y:?} {w:?}");
}
