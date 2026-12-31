// Calls that cross register/stack boundaries, including into precompiled std.
use std::arch::x86_64::*;
use std::hint::black_box as bb;

#[inline(never)] fn wide(a: u128, b: u8, c: i128, d: u128) -> u128 { (a ^ (c as u128)).wrapping_add(b as u128) ^ d }
#[inline(never)] fn wide_opt(a: Option<i128>) -> Option<i128> { a.map(|x| x * 3) }
#[inline(never)] fn vec(a: __m128i, x: f32, b: __m128i) -> __m128i { unsafe { _mm_or_si128(_mm_sub_epi8(a, b), _mm_set1_epi8(x as i8)) } }
#[inline(never)] fn small(a: [u8; 3], b: (u16, u8), c: [u16; 5], d: (f32, f32)) -> ([u8; 3], (f32, u32), [u16; 5]) {
    ([a[2], a[1], a[0]], (d.0 - d.1, b.0 as u32 + b.1 as u32), [c[4], c[3], c[2], c[1], c[0]])
}
#[repr(C)] #[derive(Debug, Clone, Copy)] struct P { x: i32, y: i32 }
#[repr(C)] #[derive(Debug, Clone, Copy)] struct Q { x: f64, y: u8, z: i64 }
extern "C" fn c_abi(p: P, q: Q, a: i128, f: f32) -> Q { Q { x: q.x + f as f64, y: q.y + p.x as u8, z: q.z + a as i64 + p.y as i64 } }
extern "C" fn c_small(p: P) -> P { P { x: p.y, y: p.x } }
#[inline(never)] #[track_caller] fn here() -> u32 { std::panic::Location::caller().line() }

fn main() {
    println!("{:x}", wide(bb(1 << 100), 7, bb(-3), 1 << 64));
    println!("{:?} {:?}", wide_opt(bb(Some(-(1 << 90)))), wide_opt(None));
    let v = unsafe { vec(_mm_set1_epi8(bb(9)), 64.0, _mm_set1_epi8(4)) };
    println!("{v:?} {}", unsafe { _mm_movemask_epi8(_mm_cmpgt_epi8(v, _mm_setr_epi8(0, 99, 0, 99, 0, 0, 99, 0, 0, 0, 0, 0, 0, 99, 0, 99))) });
    println!("{:?}", small([1, 2, 3], (500, 6), [1, 2, 3, 4, 5], (1.5, 0.25)));
    let f: extern "C" fn(P, Q, i128, f32) -> Q = bb(c_abi);
    println!("{:?} {:?}", f(P { x: 1, y: -2 }, Q { x: 0.5, y: 9, z: 1 << 40 }, 1000, 2.5), c_small(bb(P { x: 3, y: 4 })));
    println!("{} {}", here(), "340282366920938463463374607431768211455".parse::<u128>().unwrap() / bb(10));
}
