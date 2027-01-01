// Division by constants, which needs no division instruction, and tests of numbers made from bools.
use std::hint::black_box;

macro_rules! by {
    ($h:ident $t:ty, $x:expr; $($d:literal)*) => { $( { let d: $t = $d; let x: $t = $x; let (q, r) = (x / d, x % d);
        // The same with a divisor that the compiler does not know
        assert_eq!((q, r), (x / black_box(d), x % black_box(d)), "{} by {}", x, d);
        $h = $h.wrapping_mul(31).wrapping_add(q as u64).wrapping_mul(31).wrapping_add(r as u64); } )* };
}
macro_rules! all {
    ($name:ident $t:ty: $($d:literal)*) => {
        #[inline(never)]
        fn $name(extra: &[u64]) -> u64 {
            let mut h = 0u64;
            let mut numbers: Vec<$t> = vec![0, 1, 2, 3, 99, 100, 101, <$t>::MAX, <$t>::MAX - 1, <$t>::MAX / 2, <$t>::MAX / 2 + 1, <$t>::MIN, <$t>::MIN + 1];
            numbers.extend(extra.iter().map(|x| *x as $t));
            $( { let d: $t = $d; for k in [1, 2, 3, 1000, 65537] { let m = d.wrapping_mul(k as $t); numbers.extend([m, m.wrapping_sub(1), m.wrapping_add(1)]); } } )*
            for x in numbers { by!(h $t, x; $($d)*); }
            h
        }
    };
}
all!(u64s u64: 2 3 5 6 7 9 10 11 13 14 25 100 625 641 1000 5003 10000 65535 65536 65537 1000000007 4294967295 4294967296 4294967297 6700417 9223372036854775807 9223372036854775808 9223372036854775809 18446744073709551615);
all!(i64s i64: 2 3 4 5 6 7 9 10 11 13 16 25 100 625 1000 5003 65536 1000000007 4294967295 4294967296 4294967297 4611686018427387904 4611686018427387905 9223372036854775807);
all!(u32s u32: 2 3 5 6 7 9 10 11 13 14 25 100 625 641 1000 5003 65535 65536 65537 1000000007 2147483647 2147483648 2147483649 4294967295);
all!(i32s i32: 2 3 4 5 6 7 9 10 11 13 16 25 100 625 1000 5003 65536 1000000007 1073741824 1073741825 2147483647);
all!(u16s u16: 2 3 5 7 10 13 100 255 256 1000 32767 32768 65535);
all!(i16s i16: 2 3 5 7 8 10 13 100 255 256 1000 16384 32767);
all!(u8s u8: 2 3 5 7 10 13 100 127 128 255);
all!(i8s i8: 2 3 5 7 8 10 13 64 100 127);

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind { A(u32), B, C(u8) }

#[inline(never)]
fn options(v: &[Option<std::num::NonZeroU64>], k: &[Kind]) -> u64 {
    let mut r = 0u64;
    for (i, x) in v.iter().enumerate() {
        r = r.wrapping_mul(7) + match x { Some(y) => y.get(), None => 1 };
        if x.is_some() == (i % 2 == 0) { r += 1 }
        r += (x.is_none() as u64) << (i % 3);
    }
    for (x, y) in k.iter().zip(k.iter().skip(1)) {
        r = r.wrapping_mul(5) + match (x, y) { (Kind::A(a), Kind::B) => *a as u64, (Kind::B, _) => 2, (Kind::C(c), Kind::A(3)) => *c as u64 + 9, _ => 0 };
        if x != y { r ^= 77 }
    }
    r
}

#[inline(never)]
fn choose(a: u64, b: i32, c: u8, d: u16, x: f64) -> [u64; 12] {
    let small = if a == 0 { 0 } else { 1u64 };
    let inverse = if a == 0 { 1u32 } else { 0 };
    let keep = if a != 7 { a } else { 7 };
    let bool1 = (b < 5) as u32;
    let both = if bool1 == 1 { 10 } else { 20 };
    let not = if bool1 == 0 { c } else { c ^ 1 };
    let odd = if bool1 == 2 { 1 } else { 3u64 };
    let least = (b as i64).min(3) as u64;
    let most = c.max(200) as u64 + d.min(300) as u64;
    let float = if x < 1.0 { x } else { 1.0 };
    let less = if c < 0x80 { d } else { d.wrapping_add(0xff00) };
    let same = ((c as i8) < -3) as u64 + ((d as i16) >= -256) as u64 * 2 + (c <= 0) as u64 * 4 + (d >= 1) as u64 * 8;
    [small, inverse as u64, keep, both, not as u64, odd, least, most, float.to_bits(), less as u64, same, (c - c / 2) as u64 * (d | 1) as u64]
}

fn main() {
    let extra: Vec<u64> = (0..300u64).map(|i| i.wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(i as u32)).collect();
    println!("{:x} {:x} {:x} {:x}", u64s(&extra), i64s(&extra), u32s(&extra), i32s(&extra));
    println!("{:x} {:x} {:x} {:x}", u16s(&extra), i16s(&extra), u8s(&extra), i8s(&extra));
    let some = |x| std::num::NonZeroU64::new(x);
    println!("{}", options(&[some(1), None, some(5), some(u64::MAX >> 8), None], &[Kind::A(3), Kind::B, Kind::C(4), Kind::A(3), Kind::A(3), Kind::B]));
    for (a, b, c, d, x) in [(0, 0, 0, 0, 0.5), (7, 5, 1, 1, 1.5), (1, -4, 0x80, 0xff00, f64::NAN), (u64::MAX, i32::MIN, 255, 0x8000, -1.0), (9, 4, 0x7f, 301, 0.0)] {
        println!("{:?}", choose(black_box(a), b, c, d, x));
    }
}
