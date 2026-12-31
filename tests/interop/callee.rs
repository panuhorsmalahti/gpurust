//! Functions with awkward signatures. tests/interop.sh links this crate and its caller in every
//! combination of LLVM and GPU code, so any disagreement about calling conventions shows up.
#![crate_type = "lib"]
#![feature(repr_simd)]
#![allow(internal_features)]
#![allow(improper_ctypes_definitions)]
use std::arch::x86_64::*;

macro_rules! structs { ($($n:ident { $($f:ident: $t:ty),* })*) => { $(
    #[repr(C)] #[derive(Debug, Clone, Copy, PartialEq)] pub struct $n { $(pub $f: $t),* }
)* } }
structs! {
    Ints { a: i32, b: i32 }
    Bytes3 { a: u8, b: u8, c: u8 }
    Mixed { a: f64, b: u8, c: u32 }
    MixedRev { a: i64, b: f32 }
    Floats { a: f32, b: f32, c: f32 }
    Doubles { a: f64, b: f64 }
    Long2 { a: u64, b: u64 }
    Big { a: u64, b: f64, c: [u16; 5] }
    Huge { a: [u64; 40] }
}
#[repr(C, align(32))] #[derive(Debug, Clone, Copy, PartialEq)] pub struct Aligned { pub a: u64 }

#[repr(simd)] pub struct Simd<T, const N: usize>(pub [T; N]);
impl<T: Copy, const N: usize> Copy for Simd<T, N> {}
impl<T: Copy, const N: usize> Clone for Simd<T, N> { fn clone(&self) -> Self { *self } }
impl<T: Copy, const N: usize> Simd<T, N> { pub fn get(self) -> [T; N] { unsafe { std::mem::transmute_copy(&self) } } }

// Functions with a fixed convention, called on either platform. The callbacks check that registers
// are preserved: optimized callers keep values in them.
macro_rules! fixed { ($($abi:literal $f:ident $call:ident;)*) => { $(
    #[inline(never)]
    pub extern $abi fn $f(a: u64, b: f64, c: Pair, d: u8, e: i128, f: u64, g: f32, h: u64) -> Pair { Pair((a + c.0 as u64 + d as u64 + f) as u32, b as u64 + c.1 + e as u64 + g as u64 + h) }
    #[inline(never)]
    pub fn $call(f: extern $abi fn(u64, f64) -> f64, x: &[f64; 12]) -> f64 {
        let y: [f64; 12] = std::array::from_fn(|i| x[i] * 1.5 + i as f64);
        let mut n = [x.len() as u64; 6];
        for (i, n) in n.iter_mut().enumerate() { *n = *n * 3 + i as u64; }
        let r = f(n[0], y[0]);
        y.iter().sum::<f64>() + r + n.iter().sum::<u64>() as f64
    }
)* } }
#[repr(C)] #[derive(Debug, Clone, Copy)] pub struct Pair(pub u32, pub u64);
fixed! { "win64" win call_win; "sysv64" sysv call_sysv; }

macro_rules! both { ($($c:ident $r:ident ($($a:ident: $t:ty),*) -> $ret:ty $b:block)*) => { $(
    #[inline(never)] pub extern "C" fn $c($($a: $t),*) -> $ret $b
    #[inline(never)] pub fn $r($($a: $t),*) -> $ret $b
)* } }
both! {
    c_small r_small(x: Ints, y: Bytes3, z: Floats) -> Bytes3 { Bytes3 { a: (x.a + x.b) as u8, b: y.c, c: (z.a + z.b * z.c) as u8 } }
    c_mixed r_mixed(x: Mixed, y: MixedRev, z: Doubles, w: Mixed) -> Mixed { Mixed { a: x.a + y.b as f64 + z.a * z.b, b: x.b ^ w.b, c: x.c.wrapping_add(y.a as u32).wrapping_add(w.c) } }
    c_rev r_rev(x: Mixed) -> MixedRev { MixedRev { a: x.c as i64 - 9, b: x.a as f32 } }
    c_floats r_floats(x: Floats, k: f32) -> Floats { Floats { a: x.c * k, b: x.a * k, c: x.b * k } }
    c_doubles r_doubles(x: Doubles) -> Doubles { Doubles { a: x.b, b: x.a } }
    c_big r_big(a: u8, x: Big, b: i16, h: Huge, c: f32) -> Big { Big { a: x.a + a as u64 + h.a[39], b: x.b + c as f64, c: [x.c[4], x.c[3], b as u16, x.c[1], h.a[0] as u16] } }
    c_huge r_huge(h: Huge) -> Huge { let mut r = h; r.a.reverse(); r }
    // The struct does not fit in the one register left, so it moves to the stack as a whole.
    c_spill r_spill(a: u64, b: u64, c: u64, d: u64, e: u64, x: Long2, f: u64, g: u64) -> Long2 { Long2 { a: a + 2 * b + 3 * c + 4 * d + x.a, b: 5 * e + 6 * f + 7 * g + x.b } }
    c_wide r_wide(a: u64, b: u64, c: u64, d: u64, e: u64, x: u128, f: u64, g: u8, y: i128) -> u128 { x.rotate_left(3) ^ (y as u128) ^ ((a + b * c + d * e + f * g as u64) as u128) }
    c_many r_many(a: i8, b: f32, c: i16, d: f64, e: i32, f: f32, g: i64, h: f64, i: u8, j: f32, k: bool, l: f64, m: char, n: f32, o: i8, p: f64, q: f64) -> f64 {
        a as f64 + b as f64 * 2. + c as f64 * 3. + d * 4. + e as f64 * 5. + f as f64 * 6. + g as f64 * 7. + h * 8. + i as f64 * 9. + j as f64 * 10.
            + k as u8 as f64 * 11. + l * 12. + m as u32 as f64 * 13. + n as f64 * 14. + o as f64 * 15. + p * 16. + q * 17.
    }
    c_vec r_vec(a: __m128i, n: u64, b: __m128i) -> __m128i { unsafe { _mm_add_epi64(_mm_xor_si128(a, b), _mm_set1_epi64x(n as i64)) } }
    c_vec2 r_vec2(k: u8, a: Simd<u8, 2>, b: Simd<f32, 2>, c: Simd<u16, 4>) -> Simd<u16, 4> { Simd([a.get()[0] as u16 + k as u16, a.get()[1] as u16, b.get()[1] as u16, c.get()[3]]) }
    c_vec1 r_vec1(a: Simd<u64, 1>, k: u8, b: Simd<f32, 1>, c: Simd<u32, 3>, d: Simd<u8, 1>) -> Simd<u64, 1> { Simd([a.get()[0] + k as u64 + b.get()[0] as u64 + c.get()[2] as u64 + d.get()[0] as u64]) }
    c_vecs r_vecs(a: Simd<u32, 2>, b: Simd<u32, 2>, c: Simd<u32, 2>, d: Simd<u32, 2>, e: Simd<u32, 2>, f: Simd<u32, 2>, g: Simd<u32, 2>, h: Simd<u32, 2>, i: Simd<u32, 2>, j: Simd<u32, 2>) -> Simd<u32, 2> {
        let s = |k: usize| [a, b, c, d, e, f, g, h, i, j].iter().enumerate().map(|(n, v)| v.get()[k] * (n as u32 + 1)).sum(); Simd([s(0), s(1)])
    }
    c_aligned r_aligned(n: u8, x: Aligned, m: u8, y: Aligned) -> u64 { (&raw const x as u64 % 32) + (&raw const y as u64 % 32) + x.a * 100 + y.a * 10 + (n + m) as u64 }
}
#[inline(never)] pub fn pairs(a: &str, b: Option<u32>, c: (f64, f64), d: &[u8], e: Option<i128>, f: &dyn Fn(u8) -> String, g: &str) -> (usize, String) {
    (a.len() + d.len(), format!("{a} {b:?} {c:?} {d:?} {e:?} {} {g}", f(7)))
}
#[inline(never)] pub fn call_back(f: extern "C" fn(Big, u128, Mixed) -> Big, x: Big) -> Big { f(x, 1 << 77, Mixed { a: 1.5, b: 2, c: 3 }) }
#[inline(never)] pub fn deep(n: u32, x: &mut [u8; 20000]) -> u32 { let mut y = [n as u8; 20000]; y[n as usize] = x[0]; if n == 0 { y[1] as u32 } else { deep(n - 1, &mut y) + y[9999] as u32 } }

// Thread-locals defined outside std are not supported on Windows yet.
#[cfg(target_os = "linux")]
thread_local!(pub static COUNT: std::cell::Cell<u32> = const { std::cell::Cell::new(5) });
#[cfg(target_os = "linux")]
#[inline(never)] pub fn bump() -> u32 { COUNT.with(|c| { c.set(c.get() + 1); c.get() }) }

pub struct Noisy(pub &'static str);
impl Drop for Noisy { fn drop(&mut self) { println!("drop {}", self.0); } }
/// Unwinds through this crate from a closure in the caller, or from here.
#[inline(never)] pub fn unwinding(n: u32, f: &dyn Fn(u32) -> u32) -> u32 {
    let _a = Noisy("callee a");
    let r = f(n);
    let _b = Noisy("callee b");
    if r == 9 { std::panic::panic_any(r) }
    r
}
