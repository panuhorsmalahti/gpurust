// The float types without hardware support, and casts between floats and 128-bit integers.
#![feature(f16, f128)]
use std::hint::black_box as bb;

macro_rules! casts { ($($f:ty, $bits:ty: $($i:ty)*;)*) => { $( $({
    for x in [0.0, 1.5, -1.5, 254.9, 255.0, 256.0, -129.0, 32767.5, 65504.0, 2147483648.0, 1e10, 1.8e19, -1.8e19, 1e38] {
        let x = bb(x as $f);
        print!("{} ", x as $i);
    }
    for x in [<$f>::NAN, <$f>::INFINITY, <$f>::NEG_INFINITY, <$f>::MAX, <$f>::MIN, <$f>::MIN_POSITIVE] { print!("{} ", bb(x) as $i); }
    for i in [0, 1, 100, <$i>::MAX, <$i>::MIN, <$i>::MAX / 3 * 2 + 1, <$i>::MAX - 1] { print!("{:x} ", (bb(i) as $f).to_bits()); }
    println!("{} {}", stringify!($f), stringify!($i));
})* )* } }

macro_rules! arith { ($($f:ty: $rem:expr;)*) => { $({
    let v: [$f; 9] = [0.0, -0.0, 1.0, 1.5, -2.25, 1000.125, <$f>::MAX, <$f>::NAN, <$f>::INFINITY];
    for a in bb(v) {
        for b in bb(v) {
            let bits = |x: $f| if x.is_nan() { 1 } else { x.to_bits() };
            print!("{:x} {:x} {:x} {:x} {:x} ", bits(a + b), bits(a - b), bits(a * b), bits(a / b), bits($rem(a, b)));
            print!("{}{}{}{}{}{} ", (a == b) as u8, (a != b) as u8, (a < b) as u8, (a <= b) as u8, (a > b) as u8, (a >= b) as u8);
        }
        println!("{:x} {:x} {:x}", (-a).to_bits(), a.abs().to_bits(), a.max(3.0).min(2.0).to_bits());
    }
})* } }

#[inline(never)]
fn pass(a: f16, b: f128, c: i32, d: f16, e: f128) -> (f16, f128) { (a + d * c as f16, b * e) }
#[inline(never)]
extern "C" fn pass_c(a: f16, b: f128, c: i32, d: f16) -> f128 { a as f128 + b + c as f128 + d as f128 }
#[repr(C)]
#[derive(Clone, Copy)]
struct Mixed(u8, f16, f16, u8);
#[inline(never)]
fn halves(a: [f16; 3]) -> Mixed { Mixed(1, a[0] + a[2], a[1], 2) }

fn main() {
    casts! { f32, u32: i128 u128; f64, u64: i128 u128; f16, u16: i8 u8 i16 u16 i32 u32 i64 u64 i128 u128; f128, u128: i8 u8 i16 u16 i32 u32 i64 u64 i128 u128; }
    // LLVM's remainder of two f128 values does not link everywhere.
    arith! { f16: |a, b| a % b; f128: |a, b| a - b; }
    let x = bb(1.1f64);
    println!("{:x} {:x} {:x} {:x}", (x as f16).to_bits(), (x as f32 as f16).to_bits(), (x as f128).to_bits(), (x as f32 as f128).to_bits());
    let y = bb(1.1f128);
    println!("{:x} {:x} {:x} {:x}", (y as f16).to_bits(), (y as f32).to_bits(), (y as f64).to_bits(), (bb(1.1f16) as f128).to_bits());
    println!("{:x} {:x}", (bb(1.1f16) as f32).to_bits(), (bb(1.1f16) as f64).to_bits());
    let (p, q) = pass(bb(1.5), bb(2.5), 3, 0.5, 4.0);
    println!("{:?} {:x} {:?}", p, q.to_bits(), pass_c(1.0, 2.0, 3, 4.0) as f64);
    let m = halves(bb([1.0, 2.0, 3.0]));
    println!("{} {:?} {:?} {}", m.0, m.1, m.2, m.3);
}
