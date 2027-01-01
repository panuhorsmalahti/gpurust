// Functions that call themselves or are called from one place, rotations by constants, and comparisons
// whose result is used several times.
use std::hint::black_box;

fn fib(n: u32) -> u64 { if n < 2 { n as u64 } else { fib(n - 1) + fib(n - 2) } }
fn ackermann(m: u64, n: u64) -> u64 {
    if m == 0 { n + 1 } else if n == 0 { ackermann(m - 1, 1) } else { ackermann(m - 1, ackermann(m, n - 1)) }
}
fn even(n: u32) -> bool { n == 0 || odd(n - 1) }
fn odd(n: u32) -> bool { n != 0 && even(n - 1) }
// The address of a variable differs at every level.
fn levels(n: u32, outer: Option<&u32>, out: &mut Vec<u32>) {
    let mine = n * 3;
    if let Some(o) = outer { out.push(*o + mine); }
    if n > 0 { levels(n - 1, Some(&mine), out); }
    out.push(mine);
}
struct Loud(u32);
impl Drop for Loud { fn drop(&mut self) { print!("{} ", self.0); } }
fn drops(n: u32) -> u32 { let l = Loud(n); if n == 0 { return 1 } drops(n - 1) * 2 + l.0 }
enum Tree { Leaf(i64), Node(Box<Tree>, Box<Tree>) }
fn build(n: i64) -> Tree { if n < 2 { Tree::Leaf(n) } else { Tree::Node(Box::new(build(n / 2)), Box::new(build(n - n / 2 - 1))) } }
fn sum(t: &Tree) -> i64 { match t { Tree::Leaf(n) => *n, Tree::Node(a, b) => sum(a) * 3 - sum(b) + 1 } }

fn once(v: &[u32], k: u32) -> [u64; 4] {
    let mut r = [0u64; 4];
    for (i, x) in v.iter().enumerate() {
        r[0] = r[0].rotate_left(13) ^ *x as u64;
        r[1] = r[1].rotate_right(7).wrapping_add(x.rotate_left(5) as u64);
        r[2] ^= (x.rotate_right(k) as u64) << (i % 32);
        r[3] += (*x as u16).rotate_left(3) as u64 + (*x as u8).rotate_right(3) as u64;
        r[3] = r[3].rotate_left(0).rotate_left(64);
    }
    r
}

// Like a stable partition: each comparison chooses a place and counts.
#[inline(never)]
fn partition(v: &[u32], low: &mut [u32], high: &mut [u32], pivot: u32) -> (usize, usize, u32) {
    let (mut l, mut h, mut mixed) = (0, 0, 0u32);
    for &x in v {
        let less = x < pivot;
        let to = if less { low.as_mut_ptr() } else { high.as_mut_ptr() };
        let at = if less { l } else { h };
        unsafe { *to.add(at) = x }
        l += less as usize;
        h += !less as usize;
        mixed = mixed.wrapping_mul(3) + if less { 1 } else { 2 } + if x == pivot { 7 } else { 0 };
    }
    (l, h, mixed)
}
#[inline(never)]
fn scatter<T: Copy>(v: &mut [T], at: &[usize], x: [T; 9], spill: &mut [usize; 9]) {
    for (i, a) in at.iter().enumerate() {
        v[*a] = x[i % 9];
        v[*a + 1] = x[0];
        spill[i % 9] += *a;
    }
}

fn main() {
    println!("{} {} {} {}", fib(black_box(20)), ackermann(2, black_box(5)), even(black_box(77)), odd(black_box(77)));
    let mut out = vec![];
    levels(black_box(7), None, &mut out);
    println!("{out:?}");
    println!("{}", drops(black_box(9)));
    println!("{}", sum(&build(black_box(500))));
    let v: Vec<u32> = (0..100u32).map(|i| i.wrapping_mul(0x9E37_79B9) >> (i % 9)).collect();
    println!("{:?}", once(&v, black_box(9)));
    let (mut low, mut high) = ([0; 100], [0; 100]);
    let n = partition(&v, &mut low, &mut high, v[50]);
    println!("{n:?} {:?} {:?}", &low[..n.0], &high[..n.1]);
    let mut spill = [0; 9];
    let (mut a, mut b, mut c, mut d) = ([0u8; 20], [0u16; 20], [0.0f64; 20], [0u64; 20]);
    let at = [3, 0, 18, 7, 7, 12, 1, 15, 9, 4];
    scatter(&mut a, &at, [1, 2, 3, 4, 5, 6, 7, 8, 9], &mut spill);
    scatter(&mut b, &at, [1, 2, 3, 4, 5, 6, 7, 8, 9], &mut spill);
    scatter(&mut c, &at, [1.5, 2.5, 3.5, 4.5, 5.5, 6.5, 7.5, 8.5, 9.5], &mut spill);
    scatter(&mut d, &at, [1, 2, 3, 4, 5, 6, 7, 8, u64::MAX], &mut spill);
    println!("{a:?} {b:?} {c:?} {d:?} {spill:?}");
}
