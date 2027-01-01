// Loads and stores whose address is a sum, for every size and number type, with few and with many
// variables in use; and arithmetic by powers of two.
use std::hint::black_box;

macro_rules! sizes {
    ($($name:ident $t:ty),*) => { $(
        #[inline(never)]
        fn $name(a: &[$t], b: &mut [$t], n: usize) -> $t {
            let mut last = a[0];
            for i in 0..n {
                let v = a[n - 1 - i];
                b[i] = v;
                last = b[i / 2];
                if i % 3 == 0 { b[i] = 7 as $t }
            }
            last
        }
    )* };
}
sizes!(bytes u8, shorts i16, ints u32, longs i64, singles f32, doubles f64);

macro_rules! check {
    ($($name:ident $t:ty),*) => { $(
        let a: Vec<$t> = (0..40).map(|x| (x * 3) as $t).collect();
        let mut b = vec![0 as $t; 40];
        let last = $name(&a, &mut b, black_box(40));
        println!("{} {:?} {:?}", stringify!($name), last, b);
    )* };
}

/// More variables in use than there are registers.
#[inline(never)]
fn crowded(v: &mut [u64], w: &mut [f64], n: usize) -> (u64, f64) {
    let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h) = (1u64, 2u64, 3u64, 4u64, 5u64, 6u64, 7u64, 8u64);
    let (mut p, mut q, mut r, mut s, mut t, mut u) = (1.0, 2.0, 3.0, 4.0, 5.0, 6.0);
    for i in 0..n {
        for j in 0..n {
            a += v[i * n + j]; b ^= a; c += b >> 3; d ^= c; e += d & 0xff; f ^= e; g += f; h ^= g;
            v[j * n + i] = h & 0xffff;
            p += w[i * n + j]; q += p * 0.5; r += q * 0.25; s += r - p; t += s * 0.125; u += t * 0.0625;
            w[j * n + i] = u - p;
        }
        u *= 0.001; t *= 0.001; s *= 0.001; r *= 0.001; q *= 0.001;
    }
    (a ^ b ^ c ^ d ^ e ^ f ^ g ^ h, p + q + r + s + t + u)
}

/// The base and index change around the uses of their sum.
#[inline(never)]
unsafe fn moving(mut p: *mut u32, mut i: usize) -> [u32; 4] {
    unsafe {
        let at = p.add(i);
        i += 1;
        let x = *at;
        p = p.add(2);
        *at = x + 100;
        let y = *p.add(i);
        *at += y;
        [x, y, *at, *p.add(i - 1)]
    }
}

#[inline(never)]
fn same(v: &[u8], i: usize) -> u8 { unsafe { *v.as_ptr().add(i + i) } }

/// One shifted number in two addresses
#[inline(never)]
unsafe fn shared(p: *mut u64, q: *mut u64, i: usize) -> u64 {
    unsafe {
        let k = i << 3;
        let (x, y) = (p.byte_add(k), q.byte_add(k));
        let (a, b) = (*x, *y);
        *x = b;
        *y = a + 1;
        a * 10 + b
    }
}

#[inline(never)]
fn powers(a: u32, b: i32, c: u64, d: i64, e: u8, f: i16) -> String {
    format!("{} {} {} {} {} {} {} {} {} {} {} {} {} {} {}", a / 1, a / 8, a % 16, a / 0x8000_0000, a % 0x8000_0000, b / 8, b % 8, b.wrapping_mul(16),
        c / (1 << 40), c % (1 << 40), c.wrapping_mul(1 << 63), d / 4, d.wrapping_mul(1 << 33), e / 2 + e % 4, f / 2)
}

#[inline(never)]
fn distance(a: &[[u16; 3]], b: &[u64], i: usize, j: usize) -> (isize, isize) {
    unsafe { (a.as_ptr().add(i).offset_from(a.as_ptr().add(j)), b.as_ptr().add(i).offset_from(b.as_ptr().add(j))) }
}

/// Results in registers that are also operands.
#[inline(never)]
fn in_place(mut a: u64, mut b: u64, mut c: u32, n: u32) -> (u64, u64, u32) {
    for i in 0..n {
        a = b - (a & 0xfff);
        b = a + b;
        b = a ^ b;
        b = b - 5;
        c = c.wrapping_mul(c).wrapping_add(i);
        a = a.wrapping_add(c as u64) >> 1;
        b = (b >> 1) | 0x10000;
    }
    (a, b, c)
}

/// Floats in registers across conversions, which need some themselves.
#[inline(never)]
fn convert(v: &[f64]) -> (f64, u64, i32, u8) {
    let (mut sum, mut whole, mut small, mut tiny, mut k, mut m) = (0.0, 0u64, 0i32, 0u8, 1.5, 2.5);
    for &x in v {
        whole = whole.wrapping_add((x * k) as u64);
        small = small.wrapping_add((x * m) as i32);
        tiny ^= (x - k) as u8;
        sum += x * m - k;
        k += 0.5;
        m -= 0.25;
    }
    (sum, whole, small, tiny)
}

fn main() {
    check!(bytes u8, shorts i16, ints u32, longs i64, singles f32, doubles f64);
    let (mut v, mut w): (Vec<u64>, Vec<f64>) = ((0..64).collect(), (0..64).map(|x| x as f64).collect());
    println!("{:?} {} {}", crowded(&mut v, &mut w, 8), v[63], w[63]);
    let mut v = [1, 2, 3, 4, 5, 6, 7, 8];
    println!("{:?} {:?}", unsafe { moving(v.as_mut_ptr(), black_box(1)) }, v);
    println!("{}", same(&[1, 2, 3, 4, 5, 6, 7], black_box(3)));
    let (mut v, mut w) = ([1u64, 2, 3], [4u64, 5, 6]);
    println!("{} {:?} {:?}", unsafe { shared(v.as_mut_ptr(), w.as_mut_ptr(), black_box(2)) }, v, w);
    for (a, b) in [(u32::MAX, i32::MIN), (123456789, -123456789), (17, 17), (0, -1)] {
        println!("{}", powers(a, b, (a as u64) << 20 | 99, (b as i64) << 20 | 5, a as u8, b as i16));
    }
    println!("{:?} {:?}", distance(&[[0; 3]; 9], &[0; 9], 2, 8), distance(&[[0; 3]; 9], &[0; 9], 8, 1));
    println!("{:?}", in_place(1, 1 << 40, 3, 20));
    println!("{:?}", convert(&[1.0, 2.5, -3.0, 1e18, 300.0, f64::NAN, 1e300]));
}
