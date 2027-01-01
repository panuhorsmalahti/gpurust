// What is removed by cfg, for tests/macros.sh: the calls that say wrong must not be expanded. It only has to compile.
#![allow(unused, unexpected_cfgs)]
macro_rules! m { ($($t:tt)*) => { 1 }; }
macro_rules! when { ($e:expr, $m:meta) => { #[cfg($e)] fn when() { m!(right 30); } #[cfg(not($e))] fn when() { m!(wrong 30); } #[$m] const M: u8 = m!(wrong 31); }; }
when!(all(not(foo), target_pointer_width = "64"), cfg(any(foo, bar)));
#[cfg(windows)] macro_rules! os { () => { 10 }; }
#[cfg(not(windows))] macro_rules! os { () => { 20 }; }
#[cfg(any())] macro_rules! os { () => { 30 }; }
/// doc
#[allow(dead_code)] #[cfg(all(not(windows), not(unix)))] #[inline] fn a() -> u8 { m!(wrong 1) }
#[cfg(all(target_endian = "little", any(target_os = "windows", target_os = "linux"),))] fn a() -> u8 { m!(right 1) }
struct S { #[cfg(foo)] a: [u8; m!(wrong 2)], b: [u8; m!(right 2)], #[cfg(foo)] pub(crate) c: std::collections::HashMap<u8, [u8; m!(wrong 3)]> }
struct T(#[cfg(foo)] pub [u8; m!(wrong 4)], u8);
enum E { A, #[cfg(foo)] B([u8; m!(wrong 5)]), #[cfg(not(foo))] C = m!(right 5), #[cfg(foo)] D = 1 + m!(wrong 6) }
#[cfg(foo)] mod gone { fn x() { m!(wrong 7); } macro_rules! y { () => {} } }
mod inner { #![cfg(foo)] fn x() { m!(wrong 8); } fn y() { m!(wrong 8); } }
macro_rules! made_by_cfg { () => { #[cfg(foo)] fn made() { m!(wrong 9); } #[cfg(not(foo))] fn made() { m!(right 9); } }; }
made_by_cfg!();
#[doc = m!(wrong 32)] #[cfg(foo)] fn documented() {}
fn f(#[cfg(foo)] x: [u8; m!(wrong 10)], y: u8) {}
fn main() {
    #[cfg(foo)] let x = m!(wrong 11);
    #[cfg(foo)] { m!(wrong 12); }
    #[cfg(foo)] if true { m!(wrong 13); } else { m!(wrong 13); }
    #[cfg(foo)] m!(wrong 14);
    #[cfg(foo)] m! { wrong 15 }
    #[cfg(feature = "x")] f(m!(wrong 16));
    #[cfg(true)] m!(right 16);
    #[cfg(false)] m!(wrong 17);
    let y = match 1 { #[cfg(foo)] 1 if m!(wrong 18) == 1 => { m!(wrong 18) } #[cfg(foo)] 2 => m!(wrong 19), _ => m!(right 19) };
    let z = [#[cfg(foo)] m!(wrong 20), #[cfg(not(foo))] m!(right 20), #[cfg(foo)] { m!(wrong 21) }];
    f(#[cfg(foo)] m!(wrong 22), 1);
    let s = S { #[cfg(foo)] a: m!(wrong 23), b: [0; m!(right 23)] };
    os!();
}
