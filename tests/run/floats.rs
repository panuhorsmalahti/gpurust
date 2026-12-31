use std::hint::black_box as bb;

fn main() {
    let v = [0.0f64, -0.0, 1.5, -2.25, 1e300, -1e300, f64::INFINITY, f64::NEG_INFINITY, f64::NAN, 1e-310,
        255.9, 256.0, -128.9, 9.3e18, 1.9e19, 4294967296.5];
    for &a in &v {
        let a = bb(a);
        println!("{a:?}: {:?} {} {} {} {} {} {} {} {}", -a, a as u8, a as i8, a as i32, a as u32, a as i64, a as u64, a as f32, a.is_nan());
        println!("  f32: {} {} {}", a as f32 as u64, a as f32 as i16, (a as f32) as f64);
        for &b in &v {
            let b = bb(b);
            println!("  {:?} {:?} {:?} {:?} {:?} {} {} {} {} {} {}", a + b, a - b, a * b, a / b, a % b,
                a == b, a != b, a < b, a <= b, a > b, a >= b);
            println!("  {:?} {:?}", a.partial_cmp(&b), (a as f32) * (b as f32));
        }
    }
    for i in [0u64, 1, u64::MAX, u64::MAX - 1, 1 << 63, (1 << 63) + 1025, (1 << 53) + 1] {
        let i = bb(i);
        println!("{i}: {:?} {:?} {:?} {:?}", i as f64, i as f32, i as i64 as f64, i as u32 as f32);
    }
    println!("{:?} {:.3} {:e}", bb(2.0f64).sqrt(), bb(10.0f32).sqrt(), bb(12345.678f64));
}
