// What optimized builds do with small functions, structs, pairs and loops.
use std::hint::black_box as bb;

#[derive(Copy, Clone, Debug, PartialEq, Default)]
struct V { a: u8, b: u64, c: (u32, u16), d: f64 }

trait Shape { fn area(&self) -> f64; fn twice(&self) -> f64 { self.area() * 2.0 } }
struct Sq(f64);
struct Re(f64, f64);
impl Shape for Sq { fn area(&self) -> f64 { self.0 * self.0 } }
impl Shape for Re { fn area(&self) -> f64 { self.0 * self.1 } }

// Inlined into a caller whose frame then spans several pages.
fn big(x: u8) -> u64 { let a = [x; 9000]; bb(&a).iter().map(|x| *x as u64).sum() }
fn bigger(x: u8) -> u64 { let a = [x as u64; 5000]; let r = bb(&a); r[0] + r[4999] + big(x) }
fn deep(n: u32, x: u8) -> u64 { if n == 0 { 0 } else { bigger(x) + deep(n - 1, x) } }

fn make(a: u8, b: u64) -> V { V { a, b, c: (a as u32 * 3, b as u16), d: b as f64 / 4.0 } }
fn change(v: &mut V, by: u64) { v.b += by; v.c.1 ^= by as u16; std::mem::swap(&mut v.c.0, &mut (by as u32)); }
fn pick(v: &V, first: bool) -> Option<&u64> { if first { Some(&v.b) } else { None } }

fn swap_loop(mut a: u64, mut b: u64, n: u32) -> (u64, u64) { for _ in 0..n { (a, b) = (b, a.wrapping_add(b)); } (a, b) }
fn old_and_new(n: u32) -> Vec<(u32, u32)> {
    let (mut v, mut last) = (vec![], 7);
    for i in 0..n { let before = last; last = i * i; if i % 2 == 0 { v.push((before, last)); } }
    v
}
fn nested(n: usize) -> u64 {
    let (mut t, mut keep) = (0u64, 1u64);
    for i in 0..n { let k = keep; for j in i..n { t += (i ^ j) as u64 * k; if j % 5 == 4 { continue } keep = t | 1; } if t % 7 == 3 { break } }
    t ^ keep
}
fn wide(a: u128, b: u128) -> (u128, bool, bool) {
    let (s, o) = a.overflowing_add(b);
    let (d, p) = a.overflowing_sub(b);
    (s ^ d, o, p)
}
fn parts(x: u64) -> u32 { let b = x.to_le_bytes(); u32::from_le_bytes([b[7], b[0], b[3], b[1]]) }
fn overlap(x: [u8; 12]) -> (u32, u64) {
    unsafe { (std::ptr::read_unaligned(x.as_ptr().add(3).cast()), std::ptr::read_unaligned(x.as_ptr().add(2).cast())) }
}
fn volatile() -> u32 {
    let mut x = 1u32;
    let p = &raw mut x;
    unsafe { for i in 0..5 { p.write_volatile(p.read_volatile() * 2 + i); } p.read_volatile() }
}
fn sorted(mut v: Vec<(u32, i8)>) -> Vec<(u32, i8)> { v.sort_by(|x, y| y.1.cmp(&x.1).then(x.0.cmp(&y.0))); v }
fn casts(x: i8) -> (u64, i64, u16, i32) { let y = x; (y as u64, y as i64, y as u8 as u16, (y as i32) >> 3) }

struct Count<'a>(&'a std::cell::Cell<u32>);
impl Drop for Count<'_> { fn drop(&mut self) { self.0.set(self.0.get() + 1); } }
fn drops(n: u32) -> u32 {
    let c = std::cell::Cell::new(0);
    for i in 0..n { let _a = Count(&c); if i == 3 { continue } let _b = Count(&c); if i == 6 { break } }
    c.get()
}

fn moves(a: &mut [u16; 5], b: &mut [u16; 5], i: usize) -> u16 {
    std::mem::swap(a, b);
    a.swap(i, 4);
    unsafe { std::ptr::copy(a.as_ptr(), a.as_mut_ptr().add(1), 3) };
    a[1] + std::mem::replace(&mut b[i], 9)
}
fn main() {
    println!("{} {}", deep(bb(5), bb(3)), bigger(bb(1)));
    let mut v = make(bb(200), bb(70000));
    change(&mut v, bb(9));
    let w = V { a: 1, ..v };
    println!("{v:?} {w:?} {} {:?} {:?}", v == w, pick(&v, bb(true)), pick(&w, bb(false)));
    let s: [&dyn Shape; 2] = [&Sq(bb(3.0)), &Re(bb(2.0), 5.0)];
    println!("{} {}", s.iter().map(|s| s.twice()).sum::<f64>(), Sq(bb(1.5)).twice());
    println!("{:?} {:?} {}", swap_loop(1, 2, bb(50)), old_and_new(bb(9)), nested(bb(40)));
    println!("{:?} {:?}", wide(bb(u128::MAX - 5), bb(77)), wide(bb(5), bb(1 << 100)));
    println!("{:#x} {:x?} {}", parts(bb(0x1122334455667788)), overlap(bb([1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12])), volatile());
    println!("{:?}", sorted((0..60).map(|i| (i * 7 % 31, (i * 13 % 9) as i8 - 4)).collect()));
    println!("{:?} {:?} {}", casts(bb(-7)), casts(bb(7)), drops(bb(10)));
    let (mut a, mut b) = ([1, 2, 3, 4, 5], [10, 20, 30, 40, 50]);
    println!("{} {a:?} {b:?}", moves(&mut a, &mut b, bb(2)));
}
