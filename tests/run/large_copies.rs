// Large values that are filled, copied through temporaries, and moved within overlapping memory.
use std::hint::black_box;

#[derive(Clone, Copy, PartialEq, Debug)]
struct Big([u64; 40]);

fn sum(b: &Big) -> u64 { b.0.iter().sum() }

#[inline(never)]
fn zeroed() -> Vec<[u8; 5000]> { vec![unsafe { std::mem::zeroed() }] }

#[inline(never)]
fn filled(n: usize) -> Box<[u8; 300]> {
    let mut a = [7u8; 300];
    if n > 3 { a[n] = 1 }
    Box::new(a)
}

/// The places overlap if `by` is small.
#[inline(never)]
unsafe fn shift(p: *mut u64, by: usize) {
    unsafe { let v = (p as *const Big).read(); (p.add(by) as *mut Big).write(v) }
}

#[inline(never)]
fn swap(a: &mut Big, b: &mut Big) { let t = *a; *a = *b; *b = t }

#[inline(never)]
fn rotate(v: &mut [Big]) { let t = v[0]; for i in 1..v.len() { v[i - 1] = v[i] } let n = v.len(); v[n - 1] = t }

#[inline(never)]
fn changed(a: &mut Big, out: &mut Big) { let old = *a; a.0[3] = 1000; *out = old }

#[inline(never)]
fn within(mut a: [u8; 256]) -> [u8; 256] { a.copy_within(10..200, 30); a }

/// Both sides of these moves are in the same variable, forwards and backwards.
#[inline(never)]
fn overlap() -> ([u8; 200], [u8; 200], [u8; 60]) {
    let mut a: [u8; 200] = black_box(std::array::from_fn(|i| i as u8));
    let (mut b, mut c) = (a, [0u8; 60]);
    c.copy_from_slice(&a[..60]);
    unsafe {
        let p = a.as_mut_ptr();
        std::ptr::copy(p, p.add(1), 150);
        let p = b.as_mut_ptr();
        std::ptr::copy(p.add(1), p, 150);
        let p = c.as_mut_ptr();
        std::ptr::copy(p, p.add(1), 50);
    }
    (a, b, c)
}

/// One side is a variable, the other a pointer into it.
#[inline(never)]
fn into_own(from: usize) -> [u8; 200] {
    let mut a: [u8; 200] = std::array::from_fn(|i| i as u8);
    unsafe {
        let p = a.as_mut_ptr();
        let q = black_box(p).add(from);
        std::ptr::copy(q, p.add(8), 50);
        std::ptr::copy(p.add(20), q, 120);
    }
    a
}

#[repr(align(1024))]
struct Aligned(&'static str, [u8; 90]);

/// Without the copies, no variable needs the large alignment.
#[inline(never)]
fn aligned(s: &'static str) -> Box<Aligned> { let b = [3; 90]; Box::new(Aligned(s, b)) }

#[inline(never)]
fn part() -> ([u8; 100], u32) { let mut x = ([0xA5u8; 100], 5); x.0[99] = 2; x }

fn main() {
    let z = zeroed();
    println!("{} {}", z.len(), z[0].iter().map(|x| *x as u32).sum::<u32>());
    println!("{:?}", filled(black_box(5)).iter().map(|x| *x as u32).sum::<u32>());
    let mut m: Vec<u64> = (0..100).collect();
    unsafe { shift(m.as_mut_ptr(), 3); shift(m.as_mut_ptr().add(20), 41) }
    println!("{m:?}");
    let (mut a, mut b) = (Big([1; 40]), Big([2; 40]));
    b.0[5] = 9;
    swap(&mut a, &mut b);
    println!("{} {}", sum(&a), sum(&b));
    changed(&mut a, &mut b);
    println!("{} {}", sum(&a), sum(&b));
    let mut v = [a, b, Big([3; 40])];
    rotate(black_box(&mut v));
    println!("{:?}", v.iter().map(sum).collect::<Vec<_>>());
    println!("{:?}", &within(std::array::from_fn(|i| i as u8))[..]);
    println!("{:?}\n{:?}", overlap(), into_own(black_box(3)));
    let a = aligned(black_box("aligned"));
    println!("{} {} {}", a.0, a.1[89], &raw const *a as usize % 1024);
    let p = part();
    println!("{} {}", p.0.iter().map(|x| *x as u32).sum::<u32>(), p.1);
}
