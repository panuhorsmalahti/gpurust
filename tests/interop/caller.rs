use callee::*;
use std::arch::x86_64::*;
use std::hint::black_box as bb;

extern "C" fn back(x: Big, w: u128, m: Mixed) -> Big { Big { a: x.a + (w >> 70) as u64, b: x.b + m.a, c: [m.b as u16, m.c as u16, x.c[0], 0, 9] } }
#[cfg_attr(windows, link(name = "legacy_stdio_definitions"))]
unsafe extern "C" { fn snprintf(buf: *mut u8, n: usize, fmt: *const u8, ...) -> i32; }

fn main() {
    let (i, b3) = (bb(Ints { a: 40, b: 2 }), bb(Bytes3 { a: 1, b: 2, c: 3 }));
    let (m, mr) = (bb(Mixed { a: 1.25, b: 0xF0, c: 77 }), bb(MixedRev { a: -5, b: 0.5 }));
    let (f, d) = (bb(Floats { a: 1.5, b: 2.5, c: 4.0 }), bb(Doubles { a: 3.0, b: -7.5 }));
    let big = bb(Big { a: 1 << 40, b: 2.75, c: [1, 2, 3, 4, 5] });
    let h = bb(Huge { a: std::array::from_fn(|i| i as u64 * 3 + 1) });
    println!("{:?} {:?}", c_small(i, b3, f), r_small(i, b3, f));
    println!("{:?} {:?}", c_mixed(m, mr, d, m), r_mixed(m, mr, d, m));
    println!("{:?} {:?}", c_rev(m), r_rev(m));
    println!("{:?} {:?} {:?} {:?}", c_floats(f, 2.0), r_floats(f, 2.0), c_doubles(d), r_doubles(d));
    println!("{:?} {:?}", c_big(3, big, -4, h, 0.5), r_big(3, big, -4, h, 0.5));
    println!("{:?} {:?}", c_huge(h), r_huge(h));
    let l = bb(Long2 { a: 1000, b: 2000 });
    println!("{:?} {:?}", c_spill(1, 2, 3, 4, 5, l, 6, 7), r_spill(1, 2, 3, 4, 5, l, 6, 7));
    println!("{:x} {:x}", c_wide(1, 2, 3, 4, 5, bb(3 << 90), 6, 7, -9), r_wide(1, 2, 3, 4, 5, bb(3 << 90), 6, 7, -9));
    println!("{} {}", c_many(-1, 1.5, -2, 2.5, -3, 3.5, -4, 4.5, 200, 5.5, true, 6.5, 'x', 7.5, -8, 8.5, 9.5), r_many(-1, 1.5, -2, 2.5, -3, 3.5, -4, 4.5, 200, 5.5, true, 6.5, 'x', 7.5, -8, 8.5, 9.5));
    let v = unsafe { (_mm_set_epi64x(1, bb(2)), _mm_set_epi64x(bb(30), 40)) };
    println!("{:?} {:?}", c_vec(v.0, 5, v.1), r_vec(v.0, 5, v.1));
    let (a, b, c) = (bb(Simd([1u8, 2])), bb(Simd([3f32, 4.])), bb(Simd([5u16, 6, 7, 8])));
    println!("{:?} {:?}", c_vec2(9, a, b, c).get(), r_vec2(9, a, b, c).get());
    let (a, b, c, d) = (bb(Simd([1u64 << 40])), bb(Simd([3f32])), bb(Simd([5u32, 6, 7])), bb(Simd([8u8])));
    println!("{:?} {:?}", c_vec1(a, 9, b, c, d).get(), r_vec1(a, 9, b, c, d).get());
    let v = |i: u32| bb(Simd([i, 100 * i]));
    println!("{:?} {:?}", c_vecs(v(1), v(2), v(3), v(4), v(5), v(6), v(7), v(8), v(9), v(10)).get(), r_vecs(v(1), v(2), v(3), v(4), v(5), v(6), v(7), v(8), v(9), v(10)).get());
    println!("{:?} {:?}", win(1, 2.5, Pair(3, 4), 5, 6, 7, 8.5, 9), sysv(1, 2.5, Pair(3, 4), 5, 6, 7, 8.5, 9));
    extern "win64" fn w(a: u64, b: f64) -> f64 { let v: Vec<f64> = (0..20).map(|i| (i as f64 + b).sqrt() * a as f64).collect(); v.iter().sum() }
    extern "sysv64" fn s(a: u64, b: f64) -> f64 { let v: Vec<f64> = (0..20).map(|i| (i as f64 + b).sqrt() * a as f64).collect(); v.iter().sum() }
    let x = bb([1., 2., 3., 4., 5., 6., 7., 8., 9., 10., 11., 12.]);
    println!("{} {}", call_win(w, &x), call_sysv(s, &x));
    println!("{} {}", c_aligned(1, bb(Aligned { a: 3 }), 2, Aligned { a: 4 }), r_aligned(1, bb(Aligned { a: 3 }), 2, Aligned { a: 4 }));
    let k = bb(10u8);
    println!("{:?}", pairs("abc", Some(4), (0.5, 1.5), &[9, 8], Some(-1 << 80), &|x| format!("<{}>", x + k), "end"));
    println!("{:?} {:?}", call_back(back, big), bb(c_big as extern "C" fn(u8, Big, i16, Huge, f32) -> Big)(1, big, 2, h, 3.0));
    println!("{}", deep(30, &mut [7; 20000]));
    #[cfg(target_os = "linux")]
    {
        let t = std::thread::spawn(|| (bump(), bump())).join().unwrap();
        println!("{} {t:?} {}", bump(), COUNT.with(|c| c.get()));
    }
    #[cfg(panic = "unwind")]
    for n in 0..3 {
        let r = std::panic::catch_unwind(|| {
            let _c = Noisy("caller");
            unwinding(n, &|x| { let _d = Noisy("closure"); if x == 1 { std::panic::panic_any("from the caller") } else { x * x + 5 } })
        });
        println!("{:?}", r.map_err(|e| (e.downcast_ref::<&str>().copied(), e.downcast_ref::<u32>().copied())));
    }
    let mut s = [0u8; 64];
    let n = unsafe { snprintf(s.as_mut_ptr(), 64, c"%d %.2f %s %.3f %lld".as_ptr().cast(), bb(-3i32), bb(2.5f64), c"str".as_ptr(), 0.125f64, 1i64 << 40) };
    println!("{n} {:?}", std::str::from_utf8(&s[..n as usize]));
}
