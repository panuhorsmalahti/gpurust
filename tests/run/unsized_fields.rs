// Offsets and sizes of unsized tails depend on the runtime alignment, capped by `packed`.
use std::fmt::Debug;
use std::mem::{align_of_val, size_of_val};

#[repr(C, packed(2))] struct Packed2<T: ?Sized>(u8, std::mem::ManuallyDrop<T>);
#[repr(C, packed)] struct Packed1<T: ?Sized>(u32, std::mem::ManuallyDrop<T>);
#[repr(C)] struct Plain<T: ?Sized>(u8, u16, T);
#[repr(C, align(16))] struct Over<T: ?Sized>(u8, T);
#[repr(C, align(64))] #[derive(Debug)] struct Big(u8);

macro_rules! show { ($t:ident, $f:tt, $v:expr, $tr:ty) => {{
    let s = $t!(new $v); let d: &$t<$tr> = &s;
    let off = |p: *const u8| p as usize - &raw const *d as *const u8 as usize;
    println!("{} {} {} | {} {}", size_of_val(d), align_of_val(d), off((&raw const d.$f).cast()), size_of_val(&s), off((&raw const s.$f).cast()));
}} }
macro_rules! Packed2 { (new $v:expr) => { Packed2(1, std::mem::ManuallyDrop::new($v)) } }
macro_rules! Packed1 { (new $v:expr) => { Packed1(1, std::mem::ManuallyDrop::new($v)) } }
macro_rules! Plain { (new $v:expr) => { Plain(1, 2, $v) } }
macro_rules! Over { (new $v:expr) => { Over(1, $v) } }

fn main() {
    show!(Packed2, 1, 7u64, dyn Debug); show!(Packed2, 1, 7u8, dyn Debug); show!(Packed2, 1, [1u32, 2, 3], [u32]);
    show!(Packed1, 1, 7u128, dyn Debug); show!(Packed1, 1, Big(1), dyn Debug);
    show!(Plain, 2, 7u64, dyn Debug); show!(Plain, 2, Big(3), dyn Debug); show!(Plain, 2, [1u64, 2], [u64]); show!(Plain, 2, (), dyn Debug);
    show!(Over, 1, 7u8, dyn Debug); show!(Over, 1, Big(9), dyn Debug); show!(Over, 1, Plain(1, 2, 3u64), Plain<dyn Debug>);
}
