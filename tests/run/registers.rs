// Values in registers: pairs, results passed between operations, variables that live at different
// times or through loops, and wide results next to narrow ones.
use std::hint::black_box as bb;

fn wide(a: u128, b: u128) -> (u128, bool, u32) {
    let (s, o) = a.overflowing_add(b);
    let (d, p) = a.overflowing_sub(b);
    let (m, q) = a.overflowing_mul(b);
    (s ^ d ^ m, o ^ p, q as u32)
}

fn rotate(mut a: u64, mut b: u64, mut c: u64, n: u32) -> (u64, u64, u64) {
    for i in 0..n {
        let t = a;
        a = b ^ i as u64;
        b = c.wrapping_mul(3);
        c = t;
    }
    (a, b, c)
}

// `late` is set at the end of an iteration and read at the start of the next one.
fn carried(v: &[u8]) -> (u32, u32) {
    let (mut late, mut sum) = (7u32, 0u32);
    for &x in v {
        sum = sum.wrapping_mul(31) ^ late;
        let (y, z) = (x as u32 + 1, x as i8 as i32 as u32);
        if y % 3 == 0 { continue; }
        late = y.wrapping_add(z);
    }
    (late, sum)
}

fn swap(p: (u8, u32)) -> (u32, u8) { (p.1, p.0) }

fn many(a: i32) -> i64 {
    let (b, c, d, e) = (a + 1, a * 2, a - 3, a ^ 4);
    let (f, g, h, i) = (b - c, d * e, c - a, e + d);
    let (j, k, l) = (f.abs(), g.rotate_left(3), h.max(i));
    let all = [a, b, c, d, e, f, g, h, i, j, k, l];
    all.iter().map(|&x| x as i64).sum::<i64>() * (l as i64 - j as i64) + k as i64
}

fn main() {
    println!("{:?}", wide(bb(u128::MAX - 5), bb(9)));
    println!("{:?}", wide(bb(5), bb(1 << 90)));
    println!("{:?}", rotate(bb(1), bb(2), bb(3), bb(1000)));
    println!("{:?}", carried(bb(&[1, 200, 3, 255, 128, 77, 2, 5, 8])));
    println!("{:?} {}", swap(bb((3, 70000))), many(bb(12)));
    let (mut lo, mut n) = (0i8, 0);
    while let Some(x) = lo.checked_add(bb(9)) { lo = x; n += 1; }
    println!("{lo} {n} {:?} {:?}", bb(250u8).checked_mul(2), bb(-7i16).checked_rem(0));
}
