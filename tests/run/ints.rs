// Integer semantics, checked by comparing against an LLVM build of the same program.
use std::hint::black_box as bb;

macro_rules! ops {
    ($($t:ident)*) => { $({
        let vals: [$t; 7] = [0, 1, 2, 7, $t::MAX, $t::MIN, $t::MAX / 3];
        for &a in &vals {
            let a = bb(a);
            println!("{} {a}: {} {} {} {} {} {}", stringify!($t), a.leading_zeros(), a.trailing_zeros(),
                a.count_ones(), a.swap_bytes(), a.reverse_bits(), !a);
            for &b in &vals {
                let b = bb(b);
                println!("  {b}: {:?} {:?} {:?} {:?} {:?}", a.overflowing_add(b), a.overflowing_sub(b),
                    a.overflowing_mul(b), a.checked_div(b), a.checked_rem(b));
                println!("  {} {} {} {:?} {} {}", a & b, a | b, a ^ b, a.cmp(&b), a.min(b), a.max(b));
                println!("  {} {}", a.saturating_add(b), a.saturating_sub(b));
            }
            for s in [0u32, 1, 5, $t::BITS - 1, $t::BITS + 3] {
                let s = bb(s);
                println!("  s{s}: {} {} {} {}", a.wrapping_shl(s), a.wrapping_shr(s), a.rotate_left(s), a.rotate_right(s));
            }
        }
    })* };
}

fn main() {
    ops!(u8 i8 u16 i16 u32 i32 u64 i64 usize isize u128 i128);
    let x = bb(-5i32);
    println!("{} {} {} {}", x as u8, x as i64, x as u64, x as i128);
    println!("{} {}", bb(300u32) as u8 as char, bb('é') as u32);
}
